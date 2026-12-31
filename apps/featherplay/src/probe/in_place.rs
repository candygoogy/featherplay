//! Something else comes where the pointer is down. The release is not for it.
use std::time::{Duration, Instant};

use featherplay_controller::controller::{Action, QueueAction, UiEvent};
use rune::{Env, Key, Runtime, tooling::HeadlessScopeGuard};

use crate::browse::tests::{self as lists, nth};
use crate::{State, controls, home, lyrics, menus, playlists, preferences, queue, shell};

struct Place {
    page: &'static str,
    ready: fn(&mut State),
    /// What is pressed on the way there.
    way: &'static [&'static str],
    /// The first of these, by how their keys begin.
    keys: &'static [&'static str],
    swap: fn(&mut State),
    /// Whether the press was still for the first one. A row that is keyed by what it is takes
    /// the press along, also when it is no longer under the pointer.
    stayed: fn(&State) -> bool,
}

const NOTHING: fn(&mut State) = |_| ();
const NEVER: fn(&State) -> bool = |_| false;

const HOME: [Place; 5] = [
    Place {
        page: "still-home",
        ready: |s| upcoming(s, 0),
        way: &[],
        keys: &["home-related-"],
        // The first of them is put into the queue.
        swap: |s| {
            let first = queue::home_rows(s).unwrap()[0].clone();
            let mut p = s.player.clone().unwrap();
            p.upcoming = vec![first].into();
            s.event(UiEvent::Player(p));
        },
        stayed: NEVER,
    },
    Place {
        page: "home",
        ready: NOTHING,
        way: &[],
        keys: &["home-card-2-0", "home-play-2-0", "home-all-", "home-menu-"],
        swap: home::turned,
        stayed: NEVER,
    },
    Place {
        page: "home-returning",
        ready: NOTHING,
        way: &[],
        keys: &["home-shortcut-1", "home-shortcut-play-1"],
        swap: home::turned,
        stayed: NEVER,
    },
    Place {
        page: "explore",
        ready: home::with_moods,
        way: &["tab-moods"],
        keys: &["mood-0-0"],
        swap: home::turned,
        stayed: NEVER,
    },
    Place {
        page: "explore",
        ready: NOTHING,
        way: &["tab-charts", "chart-country"],
        keys: &["chart-country-1"],
        swap: home::turned,
        stayed: NEVER,
    },
];

const ROWS: [Place; 1] = [Place {
    page: "recorded-playlist",
    ready: NOTHING,
    way: &[],
    keys: &[
        "browse-track-0-1",
        "browse-add-0-1",
        "browse-menu-0-1",
        "playlist-pick-1",
    ],
    swap: lists::moved_up,
    stayed: NEVER,
}];

const LISTS: [Place; 2] = [
    Place {
        page: "still-library",
        ready: NOTHING,
        way: &[],
        keys: &["last-added", "last-added-play", "last-added-1"],
        swap: lists::turned,
        stayed: NEVER,
    },
    Place {
        page: "recorded-playlist",
        ready: NOTHING,
        way: &[],
        keys: &["playlist-artist-"],
        swap: lists::turned,
        stayed: |s| lists::words(s) == "Daft Punk",
    },
];

const REST: [Place; 3] = [
    Place {
        page: "still-now-playing",
        // The first line is sung, so it is in sight.
        ready: |s| {
            let mut p = s.player.clone().unwrap();
            p.position = Duration::from_secs(23);
            s.event(UiEvent::Player(p));
        },
        way: &["queue-tab-lyrics"],
        keys: &["lyric-0"],
        swap: lyrics::regressions::turned,
        stayed: NEVER,
    },
    Place {
        page: "still-lyrics",
        ready: |s| {
            s.settings.lyrics_lrclib = true;
            lyrics::sync(s);
        },
        way: &["lyrics-menu", "lyrics-choose"],
        keys: &["lyrics-match-1"],
        swap: lyrics::regressions::turned,
        stayed: NEVER,
    },
    Place {
        page: "still-home",
        ready: |s| {
            preferences::plugged(s, &["Desk", "Headphones"]);
            controls::play_on(s);
        },
        way: &[],
        keys: &["play-device-"],
        swap: |s| preferences::plugged(s, &["Amplifier", "Desk", "Headphones"]),
        stayed: |s| s.settings.output_device.as_deref() == Some("Desk"),
    },
];

fn upcoming(s: &mut State, songs: usize) {
    let mut p = s.player.clone().unwrap();
    let songs = p.upcoming.iter().cycle().take(songs).cloned();
    p.upcoming = songs.collect::<Vec<_>>().into();
    s.event(UiEvent::Player(p));
}

fn wait(rt: &mut Runtime<State>, key: &str) -> String {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        rt.frame(0.02);
        if let Some(key) = nth(rt, key, 0).filter(|_| !rt.state.home.loading()) {
            rt.frame(0.5);
            return key;
        }
        assert!(Instant::now() < until, "missing {key}");
        std::thread::park_timeout(Duration::from_millis(5));
    }
}

fn window(place: &Place) -> Runtime<State> {
    let s = super::start(place.page, true).unwrap();
    let mut rt = shell::app(s).headless_runtime((2560., 1400.), Env::new(true, 1.));
    rt.set_system_reduced_motion(true);
    rt.frame(0.);
    rt.update(|s, _| (place.ready)(s));
    for key in place.way {
        let key = wait(&mut rt, key);
        rt.click(&key);
    }
    rt
}

/// What a press here can change, beside what it sends.
fn shown(rt: &Runtime<State>) -> impl PartialEq + use<> {
    let s = &rt.state;
    let open = [
        "lyrics-chooser",
        "chart-country-menu",
        "browse-find",
        "bar-popup",
    ];
    (
        (s.page, s.browse.visit, menus::visible(s)),
        (playlists::has_picks(s), playlists::dialog_open(s)),
        matches!(s.home.tab, home::Tab::Mood(_)),
        open.map(|key| rt.find(key).is_some()),
    )
}

fn check(places: &[Place]) {
    let _scope = HeadlessScopeGuard::enter();
    let mut wrong = Vec::new();
    for place in places {
        for &key in place.keys {
            let mut rt = window(place);
            let was = wait(&mut rt, key);
            let mut sent = rt.state.transport.capture_actions();
            let mut acts = || {
                let sent = std::iter::from_fn(|| sent.try_recv().ok());
                sent.filter(|a| !matches!(a, Action::Prepare(_) | Action::Prefetch { .. }))
                    .count()
                    > 0
            };
            for changes in [true, false] {
                let now = nth(&rt, key, 0).unwrap();
                let (x, y) = rt.find(&now).unwrap();
                rt.pointer_move(x, y);
                rt.frame(0.02);
                rt.pointer_down(x, y);
                rt.frame(0.02);
                if changes {
                    rt.update(|s, _| (place.swap)(s));
                    rt.frame(0.02);
                }
                let before = shown(&rt);
                acts();
                rt.pointer_up(x, y);
                rt.frame(0.02);
                rt.frame(0.3);
                let mut did = acts() || shown(&rt) != before;
                // A list to play is read first, on another thread.
                for _ in 0..if changes { 4 } else { 1000 } {
                    if did {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                    rt.frame(0.02);
                    did = acts() || shown(&rt) != before;
                }
                if changes && did {
                    if !(place.stayed)(&rt.state) {
                        wrong.push(format!("{was}: the release was for another"));
                    }
                    break;
                }
                if !changes && !did {
                    wrong.push(format!("{was}: no press of its own"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_release_on_home_is_never_for_what_came_under_the_pointer() {
    check(&HOME);
}

#[test]
fn a_release_on_a_list_is_never_for_what_came_under_the_pointer() {
    check(&LISTS);
}

#[test]
fn a_release_on_a_row_is_never_for_the_song_that_moved_there() {
    check(&ROWS);
}

#[test]
fn a_release_on_a_line_or_an_output_is_never_for_what_came_under_the_pointer() {
    check(&REST);
}

/// The focus stays on the third of the next songs, for the one that then stands there. The key
/// that is still held is not for that one, and the next press plays it.
#[test]
fn the_third_song_can_be_played_again_and_again_by_key() {
    let _scope = HeadlessScopeGuard::enter();
    let s = super::start("still-home", true).unwrap();
    let mut rt = shell::app(s).headless_runtime((2560., 1400.), Env::new(true, 1.));
    rt.update(|s, _| upcoming(s, 9));
    let row = wait(&mut rt, "home-next-2");
    rt.update(|_, tx| tx.focus("home-next-2", true));
    rt.frame(0.02);
    let mut sent = rt.state.transport.capture_actions();
    for _ in 0..2 {
        let third = rt.state.player.as_ref().unwrap().upcoming.ids()[2];
        rt.key(Key::Enter.into());
        rt.frame(0.02);
        rt.update(|s, _| {
            let mut p = s.player.clone().unwrap();
            p.current = Some(p.upcoming[2].clone());
            p.upcoming = p.upcoming[3..].to_vec().into();
            s.event(UiEvent::Player(p));
        });
        rt.frame(0.02);
        rt.repeat_key(Key::Enter.into());
        rt.key_up(Key::Enter.into());
        rt.frame(0.5);
        let sent = std::iter::from_fn(|| sent.try_recv().ok());
        let plays: Vec<_> = sent
            .filter_map(|a| match a {
                Action::QueueFrom(QueueAction::SkipTo(id), ..) => Some(id),
                _ => None,
            })
            .collect();
        assert_eq!(plays, [third]);
        assert_eq!(rt.presented_focus_key(), Some(row.as_str()));
        assert!(!rt.state.queue_visible());
    }
}
