//! What a small window and a large zoom leave in sight.

use rune::Pick;

use super::editor::Field;
use super::safety::{connected, to_row};
use super::*;

/// The window a player may be made as small as, at this zoom.
fn small(zoom: u8, set: impl FnOnce(&mut State)) -> Runtime<State> {
    let mut s = crate::probe::start("still-settings", true).unwrap();
    s.settings.reduce_motion = ReduceMotion::On;
    set(&mut s);
    s.settings.zoom = zoom;
    let mut rt = crate::browse::tests::window(s, (480., 600.));
    settle(&mut rt);
    covers_landed(&mut rt);
    settle(&mut rt);
    rt
}

fn at(rt: &Runtime<State>, key: &str) -> [f32; 4] {
    let there = rt.presented(key);
    there.unwrap_or_else(|| panic!("{key} is not there")).0
}

/// It lies between the head and the player bar.
fn in_sight(rt: &Runtime<State>, key: &str) -> bool {
    let ([_, y, _, h], [_, top, _, head]) = (at(rt, key), at(rt, "preferences-head"));
    y >= top + head - 0.5 && y + h <= at(rt, "player-bar")[1] + 0.5
}

#[test]
fn repeated_zoom_steps_stay_on_the_button_as_reset_comes_and_goes() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = small(100, |s| s.preferences.tab = Tab::Look);
    look_for(&mut rt, "Zoom");
    for (key, values) in [
        ("pref-Zoom-more", [110, 120]),
        ("pref-Zoom-less", [110, 100]),
    ] {
        rt.update(move |_, tx| tx.focus(key, true));
        settle(&mut rt);
        for zoom in values {
            press(&mut rt, Key::Enter);
            assert_eq!(rt.state.settings.zoom, zoom);
            assert_eq!(rt.presented_focus_key(), Some(key));
            assert!(in_sight(&rt, key));
        }
    }
    rt.update(|s, _| s.settings.zoom = 150);
    settle(&mut rt);
    rt.update(|_, tx| tx.focus("pref-reset-Zoom", true));
    settle(&mut rt);
    press(&mut rt, Key::Enter);
    assert_eq!(rt.presented_focus_key(), Some("pref-zoom-value"));
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.settings.zoom, 100);
    assert_eq!(rt.state.preferences.search.text, "Zoom");
}

#[test]
fn stepper_groups_translate_labels_and_keep_stable_keys() {
    use rune::rune_a11y::Role;

    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|s| {
        s.settings.language = "pt-BR".into();
        crate::i18n::Language::new(&s.settings);
        s.settings.discord = true;
        s.settings.discord_options.clear_on_pause = true;
        s.preferences.tab = Tab::Discord;
    });
    assert!(rt.find("pref-Minutes-less").is_some());
    assert!(rt.find("pref-Minutes-more").is_some());
    let tree = rt.accessibility_tree();
    assert!(
        tree.nodes
            .iter()
            .any(|(_, n)| n.role() == Role::Group && n.label() == Some("Minutos")),
        "Discord Minutes stepper group should use the translated label"
    );

    rt.update(|s, _| {
        s.settings.language = "qps-ploc".into();
        crate::i18n::Language::new(&s.settings);
        s.preferences.tab = Tab::Look;
    });
    settle(&mut rt);
    assert!(
        rt.find("pref-Zoom-less").is_some() && rt.find("pref-Zoom-more").is_some(),
        "Zoom stepper button keys should not depend on the UI language"
    );
    let tree = rt.accessibility_tree();
    assert!(
        tree.nodes
            .iter()
            .any(|(_, n)| n.role() == Role::Group && n.label() == Some("[Zoom]")),
        "Zoom stepper group should use the translated label"
    );
}

#[test]
fn zooming_out_near_the_heading_keeps_the_pressed_button_in_view() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = small(100, |s| s.preferences.tab = Tab::Look);
    let button = "pref-Zoom-less";
    let visible = |rt: &Runtime<State>| {
        let [_, y, _, h] = at(rt, frame::PICKER);
        assert!(
            at(rt, button)[1] >= y + h + 24.,
            "button in the scroll fade"
        );
        assert!(in_sight(rt, button));
    };
    rt.update(|_, tx| {
        tx.focus(button, true);
        tx.scroll_key_to(button, 58.);
    });
    settle(&mut rt);
    assert!(in_sight(&rt, button));
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.settings.zoom, 90);
    visible(&rt);
    press(
        &mut rt,
        KeyEvent {
            key: Key::Command('-'),
            mods: Mods::CMD | Mods::SHIFT,
        },
    );
    assert_eq!(rt.state.settings.zoom, 80);
    assert_eq!(rt.presented_focus_key(), Some(button));
    visible(&rt);
}

#[test]
fn losing_a_tray_setting_does_not_hand_enter_to_start_minimised() {
    let _scope = HeadlessScopeGuard::enter();
    for name in ["When I close the window", "Turn off the mini player"] {
        let mut rt = small(150, |s| s.desktop.has_tray = true);
        let _actions = rt.state.transport.capture_actions();
        let before = rt.state.settings.clone();
        let (tab, entry) = table::find(name).unwrap();
        rt.update(|s, _| page::land(s, tab, entry));
        settle(&mut rt);
        let key = format!("pref-{name}");
        rt.update(|_, tx| tx.focus(key.clone(), true));
        settle(&mut rt);
        assert_eq!(rt.presented_focus_key(), Some(key.as_str()));

        rt.state.post().send(|s| s.desktop.has_tray = false);
        rt.frame(0.);
        assert!(rt.find(&key).is_none());
        assert_eq!(rt.presented_focus_key(), Some("preferences-search"));
        press(&mut rt, Key::Enter);
        assert!(rt.state.settings == before);
    }
}

#[test]
fn every_answer_is_in_its_row_and_can_be_pressed_in_every_language() {
    let _scope = HeadlessScopeGuard::enter();
    // Install the catalogue before asking it for the languages to visit.
    crate::i18n::Language::new(&Settings::default());
    let bundled = featherplay_core::i18n::languages().iter().map(|l| l.code);
    assert!(bundled.len() > 0);
    let mut lists = 0;
    for code in std::iter::once("en").chain(bundled) {
        for zoom in [100, 110, 150] {
            let mut rt = small(zoom, |s| {
                connected(s);
                s.settings.language = code.into();
                crate::i18n::Language::new(&s.settings);
                s.preferences.curves = vec![[5, 4, 3, 2, 1]];
            });
            let mut seen = 0;
            for section in &SECTIONS {
                rt.update(|s, _| page::go(s, section.tab));
                settle(&mut rt);
                let entries = table::all().filter(|(tab, _)| *tab == section.tab);
                for (_, e) in entries {
                    let mut keys: Vec<_> = (0..12)
                        .map(|i| format!("pref-{}-{i}", e.name))
                        .take_while(|key| rt.find(key).is_some())
                        .collect();
                    // Theme previews are a grid of cards, with a target on each.
                    if let Some(first) = keys.first().filter(|_| e.name != "Theme") {
                        let top = rt.find(first).unwrap().1;
                        for key in &keys {
                            assert_eq!(
                                rt.find(key).unwrap().1,
                                top,
                                "{key} wraps in {code} at {zoom}"
                            );
                        }
                    } else if e.name == "Equalizer" && section.tab == Tab::Sound {
                        keys.push("pref-Equalizer".into());
                        lists += 1;
                    }
                    if e.name == "Equalizer" {
                        keys.extend(["pref-reset-eq".into(), "pref-eq-back".into()]);
                    }
                    for key in keys {
                        rt.update(|_, tx| tx.scroll_into_view(key.as_str()));
                        settle(&mut rt);
                        let what = format!("{key} in {code} at {zoom}");
                        assert!(in_sight(&rt, &key), "{what} is out of sight");
                        let ([x, y, w, h], [left, _, wide, _]) =
                            (at(&rt, &key), at(&rt, &row(e.name)));
                        assert!(
                            x >= left && x + w <= left + wide,
                            "{what}: {x} to {}, the row {left} to {}",
                            x + w,
                            left + wide
                        );
                        let pick = Pick::new().interactive(true);
                        let hit = rt
                            .core()
                            .element_at_with(x + w * 0.5, y + h * 0.5, pick)
                            .map(|hit| hit.path.as_str().to_owned());
                        assert!(hit.is_some_and(|path| path.contains(&key)), "{what}");
                        seen += 1;
                    }
                }
            }
            assert!(seen > 25, "only {seen} in {code} at {zoom}");
            // A group that waits for a setting says so beside its name.
            rt.update(|s, _| (s.settings.discord, s.settings.lyrics) = (false, false));
            let mut notes = 0;
            for section in &SECTIONS {
                rt.update(|s, _| page::go(s, section.tab));
                settle(&mut rt);
                for group in section.groups {
                    let key = format!("pref-needs-{}", group.name);
                    let Some(([x, _, w, _], _)) = rt.presented(&key) else {
                        continue;
                    };
                    let [left, _, wide, _] = at(&rt, &row(group.rows[0].name));
                    assert!(
                        x >= left - 0.5 && w > 20. && x + w <= left + wide + 0.5,
                        "{key} in {code} at {zoom}: {x} and {w} wide, in {left} and {wide}"
                    );
                    notes += 1;
                }
            }
            assert!(notes >= 4, "only {notes} notes in {code} at {zoom}");
        }
    }
    assert!(lists > 0, "the equalizer never changed to a list");
}

#[test]
fn a_word_with_two_meanings_has_the_one_of_its_setting() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|s| {
        s.settings.language = "pt-BR".into();
        crate::i18n::Language::new(&s.settings);
    });
    for (name, words) in [
        ("Appearance", vec!["Clara"]),
        ("Even out loudness", vec!["Leve"]),
        ("Balance", vec!["E", "D"]),
    ] {
        to_row(&mut rt, name);
        let all = rt.elements();
        let inside = all.iter().filter(|e| e.path.contains(&row(name)));
        let said: Vec<_> = inside.filter_map(|e| e.text.as_deref()).collect();
        for word in words {
            assert!(said.contains(&word), "{word} for {name}: {said:?}");
        }
    }
}

#[test]
fn opening_an_editor_reveals_its_buttons_or_at_least_the_first_field() {
    let _scope = HeadlessScopeGuard::enter();
    for open in [Open::Token, Open::LastfmKeys, Open::ProxyLogin] {
        let (tab, _) = table::find(open.of()).unwrap();
        for (width, height, zoom, queue) in [
            (480., 600., 100, false),
            (480., 600., 200, false),
            (960., 600., 200, false),
            (1280., 800., 100, true),
            (1280., 800., 150, false),
            (1280., 450., 100, false),
            (1280., 800., 100, false),
            (1280., 600., 200, false),
        ] {
            let mut rt = sized(width, |s| {
                open_all(s);
                s.preferences.tab = tab;
                s.settings.zoom = zoom;
            });
            rt.set_viewport((width, height), 1.);
            if queue {
                rt.update(|s, _| s.toggle_queue());
            }
            settle(&mut rt);
            let name = open.of();
            let button = format!("pref-{name}");
            let room = at(&rt, "player-bar")[1] - at(&rt, LIST)[1];
            for up in [50., 250.].into_iter().filter(|up| *up < room) {
                rt.update(|_, tx| tx.scroll_key_to(&button, room - up));
                settle(&mut rt);
                rt.click(&button);
                settle(&mut rt);
                let field = open.fields()[0].key();
                assert_eq!(rt.presented_focus_key(), Some(field.as_str()), "{name}");
                assert!(
                    in_sight(&rt, &field),
                    "{name} at {zoom}%: {:?}",
                    at(&rt, &field)
                );
                assert!(
                    in_sight(&rt, "pref-save"),
                    "{name} at {width} x {height}, {zoom}%, {up}"
                );
                rt.click("pref-cancel");
                settle(&mut rt);
                if zoom == 100 && up == 50. && width == 1280. && height == 800. {
                    let before = offset(&rt, LIST);
                    rt.click(&button);
                    settle(&mut rt);
                    assert_eq!(offset(&rt, LIST), before, "{name}");
                    rt.click("pref-cancel");
                    settle(&mut rt);
                }
            }
        }
    }
}

/// The form above folds up while the next one is measured.
#[test]
fn an_editor_opened_from_another_one_shows_its_first_field() {
    let _scope = HeadlessScopeGuard::enter();
    let (from, to) = (Open::LastfmKeys, Open::Token);
    let (tab, _) = table::find(to.of()).unwrap();
    for (height, zoom) in [(500., 100), (800., 150), (720., 200)] {
        let mut rt = window(|s| {
            open_all(s);
            s.preferences.tab = tab;
            s.settings.zoom = zoom;
            s.settings.reduce_motion = ReduceMotion::Off;
        });
        rt.set_viewport((1280., height), 1.);
        let still = |rt: &mut Runtime<State>| {
            for _ in 0..60 {
                rt.frame(1. / 60.);
            }
        };
        still(&mut rt);
        let room = at(&rt, "player-bar")[1] - at(&rt, LIST)[1];
        for up in [60., 140.] {
            for open in [from, to] {
                let button = format!("pref-{}", open.of());
                rt.update(|_, tx| tx.scroll_key_to(&button, room - up));
                still(&mut rt);
                rt.click(&button);
                still(&mut rt);
                let field = open.fields()[0].key();
                assert_eq!(rt.presented_focus_key(), Some(field.as_str()));
                assert!(
                    in_sight(&rt, &field),
                    "{open:?} at {height}, {zoom}%, {up}: {:?}",
                    at(&rt, &field)
                );
            }
            rt.click("pref-cancel");
            still(&mut rt);
        }
    }
}

#[test]
fn what_has_the_focus_is_in_sight_after_a_change_of_size() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(connected);
    to_row(&mut rt, "Port");
    let port = Field::Port.key();
    rt.update(|_, tx| {
        tx.scroll_key_to(port.as_str(), 560.);
        tx.focus(port.as_str(), true);
    });
    settle(&mut rt);
    rt.set_viewport((1280., 480.), 1.);
    settle(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some(port.as_str()));
    assert!(in_sight(&rt, &port));

    rt.set_viewport((1280., 800.), 1.);
    look_for(&mut rt, "mono");
    rt.update(|_, tx| tx.focus("preferences-clear", true));
    settle(&mut rt);
    for width in [720., 1280.] {
        rt.set_viewport((width, 800.), 1.);
        settle(&mut rt);
        assert_eq!(rt.presented_focus_key(), Some("preferences-clear"));
    }

    // The way to a setting that is taller than what is left of the page.
    let mut rt = small(150, |s| s.settings.colour_theme = ColourTheme::Nord);
    rt.update(|s, _| search(s, s.tr("Theme")));
    for _ in 0..2 {
        settle(&mut rt);
    }
    let focus = rt.presented_focus_key().unwrap().to_owned();
    assert!(focus.starts_with("pref-Theme-"), "{focus}");
    assert!(
        in_sight(&rt, &focus),
        "{focus} at {:?}, the bar at {:?}, the row at {:?}",
        at(&rt, &focus),
        at(&rt, "player-bar"),
        at(&rt, &row("Theme"))
    );
}

#[test]
fn the_equalizer_keeps_focus_when_the_answers_change_form() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = small(150, |s| {
        s.settings.language = "pt-BR".into();
        crate::i18n::Language::new(&s.settings);
        s.preferences.tab = Tab::Sound;
        s.settings.equalizer = featherplay_store::Equalizer::Bass;
    });
    let (list, bass) = ("pref-Equalizer", "pref-Equalizer-1");
    rt.update(|_, tx| tx.focus("pref-Equalizer", true));
    settle(&mut rt);
    for open in [false, true] {
        assert_eq!(rt.presented_focus_key(), Some(list));
        if open {
            press(&mut rt, Key::Enter);
            assert!(rt.find(form::LIST).is_some());
        }
        rt.set_viewport((1568., 980.), 1.);
        settle(&mut rt);
        assert!(rt.state.preferences.dropdown.is_none());
        assert_eq!(rt.presented_focus_key(), Some(bass));
        rt.set_viewport((480., 600.), 1.);
        settle(&mut rt);
    }
    assert_eq!(rt.presented_focus_key(), Some(list));
}

#[test]
fn the_hand_keeps_its_band_until_the_sound_changes() {
    use featherplay_store::Equalizer;

    let _scope = HeadlessScopeGuard::enter();
    let mut rt = small(150, |s| {
        s.preferences.tab = Tab::Sound;
        s.settings.language = "pt-BR".into();
        crate::i18n::Language::new(&s.settings);
        s.settings.equalizer_bands = [2; 5];
    });
    rt.update(|_, tx| tx.scroll_key_to(row("Equalizer"), 4.));
    settle(&mut rt);
    let first = "pref-60 Hz";
    let [left, top, w, h] = at(&rt, first);
    let (x, y) = (left + w * 0.5, top + h * 0.5 + 6.);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    settle(&mut rt);
    assert_eq!(rt.state.settings.equalizer, Equalizer::Off);
    rt.pointer_move(x, y - h / 8.);
    settle(&mut rt);
    assert_eq!(rt.state.settings.equalizer_bands, [4, 0, 0, 0, 0]);
    assert_eq!(at(&rt, first)[1], top);
    for key in ["pref-12 kHz", "pref-eq-back", "pref-reset-eq"] {
        assert!(in_sight(&rt, key), "{key}");
    }
    rt.update(|s, _| s.settings.equalizer = Equalizer::Treble);
    rt.pointer_move(x, y + 36.);
    rt.pointer_up(x, y + 36.);
    settle(&mut rt);
    assert_eq!(rt.state.settings.equalizer, Equalizer::Treble);
    assert_eq!(rt.state.settings.equalizer_bands, [4, 0, 0, 0, 0]);
    rt.update(|s, tx| {
        s.settings.equalizer = Equalizer::Custom;
        tx.focus_when_shown("pref-reset-eq", true);
    });
    settle(&mut rt);
    press(&mut rt, Key::Enter);
    assert_eq!(rt.presented_focus_key(), Some("pref-Equalizer"));
}

/// Reset and Bring back come while a band is held, wherever the answers leave them.
#[test]
fn no_band_moves_from_under_the_hand_when_the_actions_come() {
    use featherplay_store::Equalizer;

    let _scope = HeadlessScopeGuard::enter();
    let band = "pref-1 kHz";
    for width in [640., 700., 740., 900., 960., 1000., 1280.] {
        let mut rt = sized(width, |s| {
            s.preferences.tab = Tab::Sound;
            s.settings.equalizer = Equalizer::Bass;
            s.settings.equalizer_bands = [5, 4, 3, 2, 1];
        });
        rt.update(move |_, tx| tx.scroll_into_view(band));
        settle(&mut rt);
        assert!(rt.presented("pref-reset-eq").is_none());
        let [left, top, w, h] = at(&rt, band);
        let (x, y) = (left + w * 0.5, top + h * 0.5);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_move(x, y - 30.);
        settle(&mut rt);
        assert_eq!(rt.state.settings.equalizer, Equalizer::Custom);
        for key in ["pref-reset-eq", "pref-eq-back"] {
            assert!(rt.presented(key).is_some(), "{key} at {width}");
        }
        assert_eq!(at(&rt, band)[1], top, "at {width}");
        rt.pointer_up(x, y - 30.);
    }
}
