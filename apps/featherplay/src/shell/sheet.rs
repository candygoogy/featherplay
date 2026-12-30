//! The page's ground: a sheet on the frame that the sidebar and the top row make.
use rune::{Color, El, el};

use super::sidebar::{TRAVEL, under};
use crate::{State, appearance, chrome};

const CORNER: f32 = 14.;

/// From `left`, where the sidebar's edge comes to rest, to the window's right edge
/// and foot. It is wider by what that edge travels, so it has no end on the way.
pub(super) fn view(s: &State, left: f32, (width, height): (f32, f32)) -> El {
    let (corner, side) = if left > 0. { (CORNER, 1.) } else { (0., 0.) };
    el().key("page-sheet")
        .absolute(left, chrome::HEIGHT)
        .size(width - left + TRAVEL, height - chrome::HEIGHT)
        .corners([corner, 0., 0., 0.])
        .fill(ground(s))
        .border_sides([1., 0., 0., side], s.look.hair)
        .a11y_hidden()
}

fn ground(s: &State) -> Color {
    let frame = under(s);
    if frame.a == 1. {
        s.look.ground
    } else {
        through(appearance::mica_page(s.theme.dark), frame)
    }
}

/// `page` as it looks on the window's material alone, with the frame between them.
/// Two things are out of reach. A page weaker than the frame would have to take some
/// of it away: then the frame alone is there. And no ink is lighter than white or
/// darker than black: the light page is about three levels darker than asked for.
fn through(page: Color, frame: Color) -> Color {
    let a = 1. - (1. - page.a) / (1. - frame.a);
    if a <= 0. {
        return Color::TRANSPARENT;
    }
    let [of, under] = [page, frame].map(|c| c.alpha(1.).premul_srgb(1.));
    let [r, g, b] = std::array::from_fn(|i| {
        let ink = (of[i] * page.a - under[i] * frame.a * (1. - a)) / a;
        (ink * 255.).round().clamp(0., 255.) as u8
    });
    Color::srgb_u8(r, g, b).alpha(a)
}

/// A page at one of its moments, what it begins with, and what the line of a title has
/// over its letters. Then the column that has this in a wider window, and what the list
/// beside it begins with.
#[cfg(all(test, feature = "probe"))]
type Begins = (
    &'static str,
    &'static str,
    f32,
    Option<(&'static str, &'static str)>,
);
#[cfg(all(test, feature = "probe"))]
const BEGINS: [Begins; 16] = [
    ("home", "home-feature", 0., None),
    ("home, bad offline", "home-name", 6., None),
    ("home, guest", "Start with a song", 6., None),
    ("explore", "Explore", 6., None),
    ("history", "History", 6., None),
    ("library", "Library", 6., None),
    ("stats", "Stats", 6., None),
    ("room", "Listen together", 6., None),
    ("account", "Account", 6., None),
    ("home, import start", "Import playlists", 6., None),
    ("home, import which", "Which playlists?", 6., None),
    (
        "search",
        "header-cover",
        0.,
        Some(("browse-head", "search-all")),
    ),
    (
        "artist",
        "header-cover",
        0.,
        Some(("browse-head", "Top songs")),
    ),
    ("album", "header-cover", 0., Some(("browse-head", "1 song"))),
    (
        "playlist",
        "header-cover",
        0.,
        Some(("browse-head", "playlist-find")),
    ),
    (
        "home, import done",
        "import-cover",
        0.,
        Some(("import-head", "import-tab-0")),
    ),
];

#[cfg(all(test, feature = "probe"))]
fn page_examples(mut measure: impl FnMut(&str, &mut rune::Runtime<crate::State>)) {
    use crate::{account, browse, home, imports, probe};
    for (page, variants, states) in [
        ("home", "", "|waits|empty|offline|failed"),
        ("home", "guest", ""),
        ("explore", "|charts|moods|mood", "|waits|empty|failed"),
        ("history", "", "|waits|empty|out|offline"),
        ("stats", "", "|waits|failed|off"),
        (
            "library",
            "all|albums|artists|playlists|songs|liked|podcasts",
            "|waits|empty",
        ),
        ("library", "all", "out|failed|offline"),
        (
            "search",
            "|plain|Songs|Albums|Artists|Playlists|Videos",
            "|waits|empty",
        ),
        ("search", "", "failed|offline"),
        ("album", "", "|waits|failed"),
        ("playlist", "|own", "|waits|offline"),
        (
            "recorded-playlist",
            "releases|LM|MPSPPLLIpuogIsAZQ",
            "|waits",
        ),
        ("artist", "", "|waits|failed"),
        ("room", "|host|guest|looking|connecting|waiting|lost", ""),
        (
            "account",
            "|account|ways|looking|wait|offline|browser|window|paste|choose|blocked|none",
            "",
        ),
        ("import", "start|reads|which|begins|run|done|failed", ""),
        (
            "settings",
            "Playback|Sound|Lyrics|Scrobbling|Discord|Look|General|Keyboard|Network|Account|About",
            "",
        ),
    ] {
        for kind in variants.split('|') {
            for state in states.split('|') {
                let name = format!("{page}:{kind}:{state}");
                let start = if page == "import" { "home" } else { page };
                let mut s = probe::start(&format!("still-{start}"), true).unwrap();
                match page {
                    "home" | "explore" | "history" => {
                        home::page_sample(&mut s, kind, state);
                        if page == "home" && state.is_empty() {
                            home::lengthen(&mut s);
                        }
                    }
                    "library" | "album" | "playlist" | "recorded-playlist" | "artist"
                    | "search" => {
                        if !kind.is_empty() {
                            browse::tests::page_sample(&mut s, kind);
                        }
                        if !state.is_empty() {
                            browse::preview(&mut s, state).unwrap();
                        }
                    }
                    "settings" => assert!(crate::preferences::preview_section(&mut s, kind)),
                    "account" if !kind.is_empty() => account::preview(&mut s, kind),
                    "room" if !kind.is_empty() => crate::rooms::moment(&mut s, kind).unwrap(),
                    "stats" if state == "off" => s.settings.keep_listening_stats = false,
                    "stats" if !state.is_empty() => s.stats.hold_count(state == "waits"),
                    _ => (),
                }
                let mut rt = probe::reduced(s, (1568., 960.));
                if page == "import" {
                    rt.update(|s, tx| imports::preview(s, kind, tx).unwrap());
                }
                measure(&name, &mut rt);
            }
        }
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn every_page_begins_as_far_below_the_edge() {
    use rune::{Env, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    // At 2560 a page with its own centring drifts from its neighbours.
    // At 800 the same detail page stacks its cover above the list.
    page_examples(|name, rt| {
        let detail = matches!(rt.state.library(), crate::Page::List | crate::Page::Search);
        for (width, left, top) in [(2560., 272., 80.), (3840., 272., 80.), (800., 24., 72.)] {
            if width == 800. && !detail {
                continue;
            }
            rt.set_viewport((width, 960.), 1.);
            rt.update(|s, _| {
                if !s.queue_visible() {
                    s.toggle_queue();
                }
            });
            rt.step_headless(0.);
            rt.step_headless(0.25);
            let elements = rt.elements();
            let page = elements
                .iter()
                .filter(|e| !e.exiting && e.path.contains("/page-content/"));
            // Every shelf with page arrows reaches the sheet, apart from
            // Shortcuts (a pager) and the offer beside a signed-out feed.
            let right = rt.presented("page-content").unwrap().0;
            let right = right[0] + right[2];
            if width >= 2560. && matches!(name, "album::" | "playlist::") {
                let list = crate::scene::list(&rt.state);
                let span = rt.presented(&list).unwrap().0[2];
                assert_eq!(
                    span - 2. * rt.state.class().inset(),
                    crate::ui::size::SONG_COLUMN,
                    "{name} at {width}"
                );
            }
            let next = rt.state.tr("Scroll right");
            let arrows = page.clone().filter(|e| e.label.as_ref() == Some(&next));
            if name == "home::" && width == 2560. {
                assert!(arrows.clone().any(|e| !e.path.contains("/home-shortcuts/")));
            }
            for arrow in arrows {
                let key = arrow.key.as_deref().unwrap();
                if arrow.path.contains("/home-shortcuts/") {
                    continue;
                }
                let right = if name == "home:guest:" {
                    let [x, _, w, _] = rt.presented("home-offer").unwrap().0;
                    assert_eq!(x + w, right - rt.state.class().inset());
                    x - 20.
                } else {
                    right
                };
                let window = if key.starts_with("shelf-next-") {
                    let (at, _) = arrow.path.split_once("/shelf-arrows/").unwrap();
                    page.clone().find(|e| {
                        e.path.starts_with(at) && e.key.as_deref() == Some("shelf-window")
                    })
                } else {
                    let id = key.strip_suffix("-1").unwrap();
                    page.clone().find(|e| e.key.as_deref() == Some(id))
                }
                .unwrap_or_else(|| panic!("no shelf window for {key} on {name}"));
                assert!(
                    (window.rect[0] + window.rect[2] - right).abs() < 0.1,
                    "{name} {key} at {width}"
                );
            }
            // An empty square reserves the cover while its information loads.
            let first = page
                .clone()
                .find(|e| {
                    matches!(
                        e.key.as_deref(),
                        Some(
                            "home-feature"
                                | "header-cover"
                                | "search-all"
                                | "import-cover"
                                | "browse-failed"
                        )
                    ) || e.role == "heading" && e.text.is_some()
                        || name.ends_with(":waits") && e.rect[2] == e.rect[3] && e.rect[2] >= 80.
                })
                .unwrap_or_else(|| panic!("no start for {name} at {width}"));
            let [x, y, _, h] = first.rect;
            let left = if rt.state.library() == crate::Page::Settings {
                rt.presented("preferences-field").unwrap().0[0]
            } else {
                left
            };
            let titled = first.role == "heading";
            assert_eq!(
                [x, y],
                [left, top - if titled { 6. } else { 0. }],
                "{name} at {width}"
            );
            if titled {
                assert_eq!(h, 34., "{name} at {width}");
                if let Some(tab) = page.clone().find(|e| {
                    matches!(
                        e.key.as_deref(),
                        Some("tab-releases" | "stats-periods" | "release-0" | "library-all")
                    )
                }) {
                    assert_eq!(tab.rect[1] - y - h, 14., "{name} at {width}");
                }
            }
        }
    });
    for (moment, first, over, beside) in BEGINS {
        let (page, what) = moment.split_once(", ").unwrap_or((moment, ""));
        let mut s = crate::probe::start(&format!("still-{page}"), true).unwrap();
        match what.split_once(' ') {
            Some(("bad", what)) => crate::home::preview(&mut s, what).unwrap(),
            None if what == "guest" => s.signed_in = false,
            _ => (),
        }
        let mut rt = super::app(s).headless_runtime((480., 800.), Env::new(true, 1.));
        rt.set_system_reduced_motion(true);
        if let Some(what) = what.strip_prefix("import ") {
            rt.update(|s, tx| crate::imports::preview(s, what, tx).unwrap());
        }
        for (width, lead, side) in [
            (480., 20., 20.),
            (799., 20., 20.),
            (800., 24., 24.),
            (1039., 24., 24.),
            (1040., 24., 40.),
            (1440., 32., 40.),
        ] {
            rt.set_viewport((width, 800.), 1.);
            for _ in 0..20 {
                rt.frame(1. / 60.);
            }
            let all = rt.elements();
            let [sheet, edge, ..] = rt.presented("page-sheet").unwrap().0;
            let [_, y, _, h] = rt.presented("page-header").unwrap().0;
            assert_eq!(
                [y, h, edge],
                [0., chrome::HEIGHT, chrome::HEIGHT],
                "{moment} at {width}"
            );
            // Where a column begins, and what is there.
            let begins = |column: &str| {
                let inside = all.iter().filter(|e| {
                    let shows = e.visible[2] > 0. && e.visible[3] > 0.;
                    shows && e.path.split('/').rev().skip(1).any(|part| part == column)
                });
                let inside: Vec<_> = inside.collect();
                let top = inside.iter().map(|e| e.visible[1]).reduce(f32::min)?;
                let there = inside.into_iter().filter(|e| e.rect[1] <= top + 24.);
                Some((top - chrome::HEIGHT, there.collect::<Vec<_>>()))
            };
            let list = crate::scene::list(&rt.state);
            let mut columns = vec![(list.as_str(), first)];
            if let Some((head, second)) = beside.filter(|_| width >= 799.) {
                columns = vec![(head, first), (list.as_str(), second)];
            }
            for (at, (column, first)) in columns.into_iter().enumerate() {
                let place = format!("{column} of {moment} at {width}");
                let (top, there) = begins(column).unwrap_or_else(|| panic!("no {place}"));
                assert_eq!(top, lead - over, "{place}");
                let is = |name: &Option<String>| name.as_deref() == Some(first);
                let mut there = there.iter();
                let it = there.find(|e| is(&e.key) || is(&e.label) || is(&e.text));
                let it = it.unwrap_or_else(|| panic!("no {first} in {place}"));
                if at == 0 {
                    assert_eq!(it.rect[0] - sheet, side, "{place}");
                    if page == "explore" {
                        let [tab, y, ..] = rt.presented("tab-releases").unwrap().0;
                        assert_eq!(tab + crate::ui::tokens::space::TAB_REACH, it.rect[0]);
                        assert!(y > it.rect[1] + it.rect[3]);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[test]
fn a_page_over_the_frame_comes_as_near_as_it_can() {
    // The first channel, over a material that has this one.
    let on = |ground: Color, back: f32| {
        let [ink, .., a] = ground.premul_srgb(1.);
        ink * 255. + back * (1. - a)
    };
    let frame = [Color::BLACK.alpha(0.43), Color::BLACK.alpha(0.035)];
    for (dark, back, darker) in [(true, 32., 0.), (false, 243., 3.)] {
        let page = appearance::mica_page(dark);
        let frame = frame[usize::from(!dark)];
        let between = through(page, frame);
        let missing = on(page, back) - on(between, on(frame, back));
        assert!((missing - darker).abs() < 1., "{dark}: {missing}");
    }
    // Neither lighter than white nor darker than black.
    let white = through(Color::WHITE.alpha(0.65), frame[1]);
    assert_eq!(white.alpha(1.), Color::WHITE);
    let black = through(Color::BLACK.alpha(0.5), Color::WHITE.alpha(0.3));
    assert_eq!(black.alpha(1.), Color::BLACK);
    // A page as weak as the frame, or weaker, leaves the frame alone there.
    for page in [0., 0.2, 0.43] {
        let page = through(Color::WHITE.alpha(page), frame[0]);
        assert_eq!(page, Color::TRANSPARENT);
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn settings_keeps_the_top_row_and_sheet_in_every_section() {
    use rune::{Env, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-settings", true).unwrap();
    let mut rt = super::app(s).headless_runtime((1568., 960.), Env::new(true, 1.));
    rt.set_system_reduced_motion(true);
    for (width, folded) in [
        (1568., false),
        (480., false),
        (760., false),
        (800., false),
        (1100., false),
        (2560., false),
        (1568., true),
    ] {
        rt.update(|s, _| s.settings.sidebar_collapsed = folded);
        rt.set_viewport((width, 960.), 1.);
        for section in [
            "Playback",
            "Sound",
            "Lyrics",
            "Scrobbling",
            "Discord",
            "Look",
            "General",
            "Keyboard",
            "Network",
            "Account",
            "About",
        ] {
            rt.update(move |s, _| assert!(crate::preferences::preview_section(s, section)));
            rt.frame(1. / 60.);
            let rect = |key| {
                rt.presented(key)
                    .unwrap_or_else(|| panic!("no {key} in {section} at {width}"))
                    .0
            };
            let [x, y, ..] = rect("page-sheet");
            let [left, top, ..] = rect("preferences-top");
            assert_eq!(
                [left, top, y],
                [x, 0., chrome::HEIGHT],
                "{section} at {width}"
            );
            // A section list starts below the window buttons on the left.
            let buttons = rt.chrome_insets().leading;
            let start = if left > 0. && buttons > 0. {
                chrome::HEIGHT
            } else {
                0.
            };
            let [back_x, back, back_w, back_h] = rect("back");
            assert!(
                back >= start && back + back_h <= start + y,
                "back at {back}, {width}"
            );
            let [x, y, w, h] = rect("preferences-field");
            let [title, top, ..] = rect("preferences-title");
            let from = if left == 0. && buttons > 0. {
                buttons + 12.
            } else {
                title
            };
            let field = if left == 0. {
                assert_eq!(back_x, from, "Back starts the row at {width}");
                assert_eq!(back + back_h * 0.5, y + h * 0.5);
                back_x + back_w + 8.
            } else {
                from
            };
            assert_eq!(
                [x, y, h],
                [field, crate::search::TOP, 36.],
                "{section} at {width}"
            );
            assert!(
                x >= 0. && x + w <= width && (200. ..=460.).contains(&w),
                "search at {width}"
            );
            assert!(top >= chrome::HEIGHT, "{section} at {width}");
        }
    }
}

/// Over the window's material a second ground would make another shade.
#[cfg(all(test, feature = "probe"))]
#[test]
fn the_sidebar_and_the_top_row_are_one_frame() {
    use rune::{Env, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-home", true).unwrap();
    let mut rt = super::app(s).headless_runtime((1100., 760.), Env::new(true, 1.));
    rt.frame(1. / 60.);
    let all = rt.elements();
    let fill = |key: &str| {
        let e = all.iter().find(|e| e.key.as_deref() == Some(key));
        e.unwrap_or_else(|| panic!("no {key}")).fill
    };
    assert_eq!(fill("featherplay"), under(&rt.state));
    assert_eq!([fill("sidebar-panel").a, fill("sidebar-top").a], [0., 0.]);
}
