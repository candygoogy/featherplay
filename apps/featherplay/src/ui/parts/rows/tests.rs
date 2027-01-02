use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use rune::{Env, Key, Pick, Runtime, tooling::HeadlessScopeGuard};

use crate::State;

type Rt = Runtime<State>;

struct Menu {
    page: &'static str,
    size: (f32, f32),
    open: fn(&mut Rt),
    /// What it is called, its ground, and what gets the focus back.
    keys: [&'static str; 3],
    /// How far somebody scrolls it on its way, and after how many frames.
    wheel: (f32, u32),
}

fn song(rt: &mut Rt, x: f32, y: f32) {
    rt.update(|s, tx| {
        let song = s.player.as_ref().unwrap().upcoming[1].clone();
        crate::menus::open(s, song, s.source());
        crate::menus::anchor_at(s, tx, rune::PointerPress { x, y });
    });
    rt.frame(0.);
}

fn click(rt: &mut Rt, (x, y): (f32, f32)) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.);
}

fn press(rt: &mut Rt, key: &str) {
    let at = rt.find(key).unwrap();
    click(rt, at);
}

const MENUS: [Menu; 5] = [
    Menu {
        page: "still-queue",
        size: (1100., 760.),
        open: |rt| press(rt, "more"),
        keys: ["bar-popup", "bar-popup-ground", "more"],
        wheel: (0., 5),
    },
    Menu {
        page: "still-queue",
        size: (1100., 420.),
        open: |rt| song(rt, 200., 60.),
        keys: ["actions-", "actions-ground", ""],
        wheel: (-40., 2),
    },
    Menu {
        page: "still-queue",
        size: (1100., 600.),
        open: |rt| {
            rt.update(|s, _| crate::controls::play_on(s));
            rt.frame(0.);
        },
        keys: ["bar-popup", "bar-popup-ground", ""],
        wheel: (144., 4),
    },
    Menu {
        page: "explore",
        size: (1100., 760.),
        open: |rt| press(rt, "chart-country"),
        keys: [
            "chart-country-menu",
            "chart-country-menu-ground",
            "chart-country",
        ],
        wheel: (-144., 3),
    },
    Menu {
        page: "still-lyrics",
        size: (480., 600.),
        open: |rt| press(rt, "lyrics-menu"),
        keys: ["lyrics-settings", "lyrics-settings-ground", "lyrics-menu"],
        wheel: (0., 5),
    },
];

fn window(page: &str, size: (f32, f32)) -> Rt {
    let mut s = crate::probe::start(page, true).unwrap();
    s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    s.settings.find_speakers = false;
    let names: Vec<_> = (1..=16).map(|n| format!("Studio {n:02}")).collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    crate::preferences::plugged(&mut s, &names);
    s.settings.output_device = Some("Studio 16".into());
    let mut rt = crate::shell::app(s).headless_runtime(size, Env::new(true, 1.));
    rt.frame(0.);
    if page == "explore" {
        rt.click("tab-charts");
        let until = Instant::now() + Duration::from_secs(20);
        while rt.state.home.loading() || rt.find("chart-country").is_none() {
            assert!(Instant::now() < until, "no charts");
            std::thread::park_timeout(Duration::from_millis(5));
            rt.frame(0.005);
        }
    }
    crate::probe::ceilings::settle(&mut rt);
    rt
}

/// Its rows, whether it comes or goes: where each is, how much of it no list and no mask
/// cuts off, and how far it can be seen.
type Seen = BTreeMap<String, ([f32; 4], [f32; 4], f32)>;

fn rows(rt: &Rt, menu: &Menu) -> (Option<[f32; 4]>, Seen) {
    let [name, ground, _] = menu.keys;
    let (mut under, mut rows) = (None, Seen::new());
    let all = rt.elements();
    // A menu shows its rows only inside this, which takes no part in clips.
    const INSIDE: &str = "/menu-inside/";
    let masks: Vec<_> = all
        .iter()
        .filter(|e| e.key.as_deref() == Some("menu-seen"))
        .filter_map(|e| Some((e.path.split_once(INSIDE)?.0.to_owned(), e.rect)))
        .collect();
    for mut e in all {
        let menu = e.path.split_once(INSIDE).map(|(menu, _)| menu);
        if let Some((_, [_, top, _, high])) = masks.iter().find(|(of, _)| Some(&**of) == menu) {
            let end = (e.visible[1] + e.visible[3]).min(top + high);
            e.visible[1] = e.visible[1].max(*top);
            e.visible[3] = (end - e.visible[1]).max(0.);
        }
        let Some(key) = e.key.map(|key| key.replace("-leaves", "")) else {
            continue;
        };
        let seen = e.opacity * e.layer_opacity;
        if key == ground && seen > 0. {
            assert!(under.replace(e.rect).is_none(), "two of {ground}");
        }
        let entry = e.role.starts_with("menuitem") || e.role == "option" || e.role == "button";
        if entry && e.path.contains(name) && e.visible[3] > 1. {
            rows.insert(key, (e.rect, e.visible, seen));
        }
    }
    (under, rows)
}

/// A menu stands still on its way in, on its way out and wherever it turns round, and a row
/// can only be seen on the ground that is under it, also when somebody scrolls. What was
/// closed is nobody's to press, and the focus is back at once.
#[test]
fn a_menu_stands_still_while_its_ground_comes_and_goes() {
    let wrong: Vec<_> = std::thread::scope(|all| {
        let all = MENUS.map(|menu| all.spawn(move || stands(&menu)));
        all.into_iter()
            .flat_map(|one| one.join().unwrap())
            .collect()
    });
    assert!(wrong.is_empty(), "{}: {wrong:#?}", wrong.len());
}

/// What moves or shows beside its ground.
fn stands(menu: &Menu) -> Vec<String> {
    let _scope = HeadlessScopeGuard::enter();
    let mut wrong = Vec::new();
    let (by, early) = menu.wheel;
    for (rate, early) in [(60, early), (120, 2 * early + 1)] {
        let what = format!("{}, {rate}", menu.keys[1]);
        let (tick, long) = (1. / f64::from(rate), rate / 2);
        let mut rt = window(menu.page, menu.size);
        let walk = |rt: &mut Rt, frames: u32, wheel: Option<u32>, how: &str| {
            let mut found = Vec::new();
            let mut last = rows(rt, menu).1;
            for frame in 0..frames {
                let scrolls = wheel.is_some_and(|at| frame >= at);
                if wheel == Some(frame) {
                    let row = last.values().find(|(_, _, seen)| *seen > 0.);
                    let [x, y, w, h] = row.unwrap().1;
                    rt.wheel(x + w * 0.5, y + h * 0.5, by);
                }
                rt.frame(tick);
                let (ground, now) = rows(rt, menu);
                let [_, top, _, high] = ground.unwrap_or_default();
                for (key, (at, shows, seen)) in &now {
                    let on = (shows[1] + shows[3]).min(top + high) - shows[1].max(top);
                    let most = if on <= 0. {
                        0.05
                    } else if on < shows[3] - 1. {
                        0.95
                    } else {
                        1.
                    };
                    if *seen > most {
                        let share = on / shows[3];
                        found.push(format!("{how} {frame}: {key} {seen} on {share}"));
                    }
                    let was = last.get(key).filter(|(.., was)| was.min(*seen) > 0.02);
                    if let Some((was, ..)) = was.filter(|(was, ..)| was != at)
                        && !scrolls
                    {
                        found.push(format!("{how} {frame}: {key} {was:?} to {at:?}"));
                    }
                }
                last = now;
            }
            found.truncate(3);
            found
        };
        let close = |rt: &mut Rt| {
            rt.key(Key::Escape.into());
            rt.key_up(Key::Escape.into());
        };

        // Scrolled on its way, and closed once it is there.
        (menu.open)(&mut rt);
        let wheel = (by != 0.).then_some(early);
        wrong.extend(walk(&mut rt, long, wheel, &format!("{what}, comes")));
        let (_, there) = rows(&rt, menu);
        let whole = there.values().all(|(.., seen)| *seen == 1.);
        assert!(there.len() > 3 && whole, "{what}: {there:?}");
        close(&mut rt);
        wrong.extend(walk(&mut rt, 2, None, &format!("{what}, goes")));
        let tree = format!("{:?}", rt.accessibility_tree());
        for (key, (_, [x, y, w, h], _)) in rows(&rt, menu).1 {
            let (x, y) = (x + w * 0.5, y + h * 0.5);
            let hit = rt
                .core()
                .element_at_with(x, y, Pick::new().interactive(true));
            assert!(!hit.is_some_and(|e| e.path.contains(menu.keys[0])), "{key}");
        }
        if tree.contains(menu.keys[0]) {
            wrong.push(format!("{what} is read"));
        }
        let back = menu.keys[2];
        assert!(back.is_empty() || rt.presented_focus_key() == Some(back));
        wrong.extend(walk(&mut rt, long, None, &format!("{what}, goes")));
        assert!(rows(&rt, menu).1.is_empty(), "{what} stays");
        let views = rt.stats.rebuilds;
        wrong.extend(walk(&mut rt, 20, None, &what));
        assert_eq!(rt.stats.rebuilds, views, "{what}");

        // Closed and opened again before it is there.
        (menu.open)(&mut rt);
        for (frames, how) in [(early, "comes"), (early / 2, "turns")] {
            let how = format!("{what}, {how} again");
            wrong.extend(walk(&mut rt, frames + 2, None, &how));
            let last = rows(&rt, menu).1;
            if how.contains("comes") {
                close(&mut rt);
            } else {
                (menu.open)(&mut rt);
            }
            let now = rows(&rt, menu).1;
            for (key, (at, _, seen)) in &last {
                let next = now.get(key).filter(|_| *seen > 0.1);
                if next.is_some_and(|(next, ..)| next != at) {
                    wrong.push(format!("{how}: {key} {at:?} to {next:?}"));
                }
            }
        }
        wrong.extend(walk(&mut rt, long, None, &format!("{what}, is back")));
        let (_, back) = rows(&rt, menu);
        assert!(back.values().all(|(.., seen)| *seen == 1.), "{back:?}");
    }
    wrong
}

/// Enter takes what has the focus, so that is in view, also when the one before was scrolled
/// away from it and is still leaving.
#[test]
fn a_menu_opened_again_shows_what_has_the_focus() {
    let _scope = HeadlessScopeGuard::enter();
    for (page, size, opener) in [
        ("still-queue", (480., 600.), "more"),
        ("explore", (1100., 760.), "chart-country"),
    ] {
        let mut rt = window(page, size);
        rt.update(|s, _| s.settings.sleep_timer = true);
        press(&mut rt, opener);
        let wait = |rt: &mut Rt, frames: u32| (0..frames).for_each(|_| _ = rt.frame(1. / 60.));
        let key = |rt: &mut Rt, key: Key| {
            rt.key(key.clone().into());
            rt.key_up(key.into());
        };
        wait(&mut rt, 30);
        let first = rt.presented_focus_key().map(str::to_owned);
        key(&mut rt, Key::Up);
        wait(&mut rt, 60);
        assert_ne!(rt.presented_focus_key(), first.as_deref());
        key(&mut rt, Key::Escape);
        wait(&mut rt, 3);
        key(&mut rt, Key::Enter);
        wait(&mut rt, 30);
        let row = rt.elements().into_iter().find(|e| e.focused).unwrap();
        assert_ne!(row.key.as_deref(), Some(opener));
        let shows = row.visible;
        assert_eq!(
            shows[3], row.rect[3],
            "{opener}: {:?} at {:?}",
            row.key, row.rect
        );
    }
}

#[test]
fn turning_from_more_keeps_ink_on_the_ground_and_only_one_live_list() {
    let _scope = HeadlessScopeGuard::enter();
    let menu = &MENUS[0];
    let mut rt = window("still-queue", (480., 900.));
    press(&mut rt, "more");
    crate::probe::ceilings::settle(&mut rt);
    let [_, y, _, h] = rows(&rt, menu).0.unwrap();
    for (from, to) in [
        ("more-speed", "bar-popup-back"),
        ("bar-popup-back", "more-speed"),
    ] {
        press(&mut rt, from);
        for frame in 1..=48 {
            rt.frame(1. / 120.);
            let (ground, items) = rows(&rt, menu);
            let [_, top, _, high] = ground.unwrap();
            assert!((top + high - y - h).abs() < 1., "moving foot at {frame}");
            assert!(
                items.values().any(|(.., seen)| *seen > 0.2),
                "empty after {from}, frame {frame}"
            );
            assert!(rt.find(from).is_none());
            assert!(rt.find(to).is_some());
        }
    }
}

/// The lists of Settings share a name. One that opens while another goes comes out of its own
/// button, and not out of where that was.
#[test]
fn a_list_does_not_go_on_from_another_one() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window("settings/playback", (1100., 1060.));
    let ground = |rt: &Rt| {
        let all = rt.elements().into_iter();
        let own = |key: Option<&str>| key == Some("preferences-options-ground");
        let mut all = all.filter(|e| own(e.key.as_deref()) && !e.path.contains("-leaves"));
        all.next().filter(|e| e.opacity > 0.1).map(|e| e.rect)
    };
    press(&mut rt, "pref-Skip silence");
    (0..30).for_each(|_| _ = rt.frame(1. / 60.));
    let first = ground(&rt).unwrap();
    rt.key(Key::Escape.into());
    rt.key_up(Key::Escape.into());
    (0..2).for_each(|_| _ = rt.frame(1. / 60.));
    press(&mut rt, "pref-Crossfade");
    let mut way = vec![ground(&rt)];
    way.extend((0..30).map(|_| {
        rt.frame(1. / 60.);
        ground(&rt)
    }));
    let last = way.last().unwrap().unwrap();
    assert!((first[1] - last[1]).abs() > 20., "{first:?} {last:?}");
    for [_, y, _, h] in way.iter().flatten() {
        let within = *y > last[1] - 1. && y + h < last[1] + last[3] + 1.;
        assert!(within, "{way:?}");
    }
}

/// Only what will be the menu takes presses. Its ground sets out from the pointer, which can
/// lie beside that.
#[test]
fn a_press_beside_a_menu_on_its_way_closes_it() {
    let _scope = HeadlessScopeGuard::enter();
    for (size, from, beside) in [
        ((480., 600.), (350., 284.), (355., 286.)),
        ((1100., 760.), (975., 400.), (979., 377.)),
    ] {
        for frames in [0, 3, 26] {
            let mut rt = window("still-queue", size);
            song(&mut rt, from.0, from.1);
            (0..frames).for_each(|_| _ = rt.frame(1. / 60.));
            assert!(crate::menus::popup_open(&rt.state));
            click(&mut rt, beside);
            (0..3).for_each(|_| _ = rt.frame(1. / 60.));
            let open = crate::menus::popup_open(&rt.state);
            assert!(!open, "{size:?} after {frames} frames");
        }
    }
}

/// A key can also turn a menu round while its last picture is leaving.
#[test]
fn keyboard_menus_have_their_rows_in_the_first_frame() {
    let _scope = HeadlessScopeGuard::enter();
    for glass in [false, true] {
        for (page, button, key, row) in [
            ("playlist", "browse-sort", Key::Enter, "order-Title"),
            ("home", "liked-songs", Key::ContextMenu, "sidebar-play"),
            (
                "settings/playback",
                "pref-Skip silence",
                Key::Enter,
                "pref-Skip silence-0",
            ),
            ("still-queue", "upcoming-1", Key::ContextMenu, "song-next"),
        ] {
            let mut rt = window(page, (1280., 1060.));
            rt.set_renderer_kind(rune::RendererKind::Gpu);
            rt.set_render_tier(Some(rune::RenderTier::HardwareGpu));
            rt.update(|s, tx| {
                s.settings.frosted_glass = glass;
                tx.focus(button, true);
            });
            rt.frame(0.);
            assert_eq!(rt.state.frosted.get(), glass);
            for again in [false, true] {
                crate::probe::press(&mut rt, key.clone());
                let ink = rt.presented(row).map(|(_, ink)| ink);
                assert!(
                    ink.is_some_and(|ink| ink > 0.99) && rt.find(row).is_some(),
                    "{row}, glass {glass}, reopened {again}: {ink:?}"
                );
                if row == "song-next" {
                    rt.update(|_, tx| tx.focus("song-add", true));
                    rt.frame(0.);
                    crate::probe::press(&mut rt, Key::Right);
                    assert!(rt.presented("aside-new").unwrap().1 > 0.99);
                    assert!(rt.find("aside-new").is_some());
                    crate::probe::press(&mut rt, Key::Left);
                }
                crate::probe::press(&mut rt, Key::Escape);
                rt.frame(1. / 60.);
            }
        }
    }
}

#[test]
fn only_the_words_fade_with_reduced_motion_and_nothing_waits_while_hidden() {
    let _scope = HeadlessScopeGuard::enter();
    for hidden in [false, true] {
        let mut rt = window("still-queue", (1100., 760.));
        rt.update(|s, _| {
            if hidden {
                s.desktop.hidden = true;
            } else {
                s.settings.reduce_motion = featherplay_store::ReduceMotion::On;
            }
        });
        rt.frame(0.);
        press(&mut rt, "more");
        let ground = rt.presented("bar-popup-ground").unwrap();
        assert!(ground.1 > 0.99);
        assert_eq!(ground.0, rt.presented("bar-popup").unwrap().0);
        assert!(rt.find("more-speed").is_some());
        if !hidden {
            rt.frame(1. / 60.);
            let (_, ink) = rt.presented("more-speed").unwrap();
            assert!(ink > 0.01 && ink < 0.99, "no fade: {ink}");
            rt.frame(0.3);
            assert_eq!(rt.presented("bar-popup-ground"), Some(ground));
        }
        let (_, ink) = rt.presented("more-speed").unwrap();
        assert!(ink > 0.99, "hidden {hidden}: {ink}");
        crate::probe::press(&mut rt, Key::Escape);
        assert!(!crate::controls::opened(&rt.state));
        if hidden {
            // Poll skips view commits while hidden. Inspect the first picture
            // back without giving the close any animation time.
            rt.update(|s, _| s.desktop.hidden = false);
            rt.frame(0.);
        }
        assert!(rt.presented("bar-popup-ground").is_none());
        rt.update(|s, tx| {
            s.desktop.hidden = hidden;
            tx.focus("more", true);
        });
        rt.frame(0.);
        crate::probe::press(&mut rt, Key::Enter);
        assert!(rt.presented("more-speed").unwrap().1 > 0.99);
        assert_eq!(rt.presented("bar-popup-ground"), Some(ground));
    }
}

#[test]
fn more_and_the_lyrics_menus_never_show_an_empty_ground() {
    let _scope = HeadlessScopeGuard::enter();
    let languages = Menu {
        open: |rt| {
            rt.update(|s, _| crate::lyrics::preview_words(s, "original"));
            crate::probe::ceilings::settle(rt);
            press(rt, "lyrics-language");
        },
        keys: ["lyrics-languages", "lyrics-languages-ground", ""],
        ..MENUS[4]
    };
    for menu in [&MENUS[0], &MENUS[4], &languages] {
        let what = menu.keys[0];
        let mut rt = window(menu.page, menu.size);
        (menu.open)(&mut rt);
        for frame in 0..120 {
            if frame == 60 {
                crate::probe::press(&mut rt, Key::Escape);
            }
            rt.frame(1. / 120.);
            let (ground, items) = rows(&rt, menu);
            let [_, y, _, h] = ground.unwrap_or_default();
            if h > 60. {
                let ink = items.values().any(|(_, [_, top, _, high], seen)| {
                    *seen > 0.1 && top + high > y && *top < y + h
                });
                assert!(ink, "{what} is empty at frame {frame}, ground {ground:?}");
            }
        }
    }
}

/// At 240 Hz, menu rows ease in behind the expanding ground instead of popping in one frame,
/// both on normal open and when reversing mid-close.
#[test]
fn menu_rows_ease_in_without_single_frame_opacity_pop_at_240hz() {
    const FRAME: f64 = 1. / 240.;
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window("still-queue", (1100., 760.));

    let measure_max_jump = |rt: &mut Rt, reverse: bool| -> (f32, f32) {
        press(rt, "more");
        let mut prev = rt.presented("more-speed").map_or(0., |(_, o)| o);
        let mut max_up = 0.0_f32;
        for f in 1..=140 {
            if reverse && f == 10 {
                rt.key(Key::Escape.into());
                rt.key_up(Key::Escape.into());
            } else if reverse && f == 20 {
                press(rt, "more");
            }
            rt.frame(FRAME);
            let now = rt.presented("more-speed").map_or(0., |(_, o)| o);
            if now > prev {
                max_up = max_up.max(now - prev);
            }
            prev = now;
        }
        (max_up, prev)
    };

    let (open_jump, open_end) = measure_max_jump(&mut rt, false);
    assert!(
        open_jump < 0.15,
        "more-speed popped +{open_jump:.4} in one 240 Hz frame on open"
    );
    assert!(
        (open_end - 1.).abs() < 1e-3,
        "more-speed did not settle to 1: {open_end}"
    );

    rt.key(Key::Escape.into());
    rt.key_up(Key::Escape.into());
    for _ in 0..80 {
        rt.frame(FRAME);
    }

    let (rev_jump, rev_end) = measure_max_jump(&mut rt, true);
    assert!(
        rev_jump < 0.15,
        "more-speed popped +{rev_jump:.4} in one 240 Hz frame on reverse"
    );
    assert!(
        (rev_end - 1.).abs() < 1e-3,
        "more-speed did not settle to 1 after reverse: {rev_end}"
    );
}
