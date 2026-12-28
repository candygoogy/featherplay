//! What changes without a press. Rune applies that at once unless the poll says
//! that it moves, so each of these is posted as the app gets it. A film or an
//! `update` in a test would hide the difference.
use featherplay_controller::controller::{PlayerState, UiEvent};
use rune::{Env, Runtime, tooling::HeadlessScopeGuard};

use super::switches::rest;
use crate::{State, account, browse, lyrics, preferences, shell};

/// What is seen on the way in a frame soon after the news.
#[derive(Clone, Copy)]
enum Sees {
    /// Its ink comes.
    Ink(&'static str),
    /// It is between the two places.
    Way(&'static str),
    /// It stays where it was throughout.
    Still(&'static str),
}

use Sees::{Ink, Still, Way};

type News = fn(&mut State);

fn player(s: &mut State, change: impl FnOnce(&mut PlayerState)) {
    let mut player = s.player.clone().unwrap();
    change(&mut player);
    s.event(UiEvent::Player(player));
}

const NONE: News = |_| ();

const CASES: &[(&str, &str, News, News, &[Sees])] = &[
    (
        "the song stops",
        "still-home",
        |s| player(s, |p| p.playing = false),
        |s| {
            s.event(UiEvent::Stopped {
                text: "It stopped",
                help: None,
                network_song: None,
            });
        },
        &[Ink("bar-trouble")],
    ),
    (
        "nothing plays any more",
        "still-home",
        NONE,
        |s| player(s, |p| p.current = None),
        &[Ink("home-pick")],
    ),
    (
        "the lyrics can't be had",
        "still-now-playing",
        |s| lyrics::preview_words(s, "looking"),
        |s| lyrics::preview_words(s, "failed"),
        &[Still("now-cover"), Still("now-tools"), Still("lyrics-menu")],
    ),
    (
        "the next song has no lyrics yet",
        "still-now-playing",
        NONE,
        |s| lyrics::preview_words(s, "looking"),
        &[Still("now-tools"), Still("lyrics-menu")],
    ),
    (
        "Up next ends",
        "still-queue",
        NONE,
        |s| player(s, |p| p.upcoming = Vec::new().into()),
        &[Ink("queue-nothing")],
    ),
    (
        "a playlist was deleted elsewhere",
        "library",
        NONE,
        |s| {
            browse::synced(s, |items| {
                items.remove(1);
            });
        },
        &[Way("head-1")],
    ),
    (
        "the account says who it is",
        "still-home",
        |s| s.account.unnamed = true,
        |s| s.account.unnamed = false,
        &[Ink("account-face-Listener"), Ink("account-name-Listener")],
    ),
    (
        "the session ends",
        "still-home",
        NONE,
        |s| s.event(UiEvent::Account { signed_in: false }),
        &[Ink("home-offer")],
    ),
    (
        "the session ends in the library",
        "library",
        NONE,
        |s| s.event(UiEvent::Account { signed_in: false }),
        &[],
    ),
    (
        "Last.fm answers",
        "settings/Scrobbling",
        |s| preferences::connected(s, false),
        |s| preferences::connected(s, true),
        &[Ink("pref-lastfm-disconnect")],
    ),
    (
        "the browsers are found",
        "account",
        |s| account::preview(s, "looking"),
        |s| account::preview(s, "ways"),
        &[Ink("account-end")],
    ),
];

/// Its place and its ink, unless it is not there or goes.
fn look(rt: &Runtime<State>, key: &str) -> Option<([f32; 4], f32)> {
    let mut all = rt.elements().into_iter().filter(|e| !e.exiting);
    let found = all.find(|e| e.key.as_deref() == Some(key))?;
    Some((found.rect, found.opacity))
}

fn frames(rt: &mut Runtime<State>, n: usize) {
    for _ in 0..n {
        rt.frame(1. / 60.);
    }
}

/// It moves, and with reduced motion it is there at once.
fn comes(case: usize) {
    let _scope = HeadlessScopeGuard::enter();
    let (name, page, ready, news, sees) = CASES[case];
    for reduced in [false, true] {
        let s = super::start(page, true).unwrap();
        let mut rt = shell::app(s).headless_runtime((1100., 760.), Env::new(true, 1.));
        rt.set_system_reduced_motion(reduced);
        frames(&mut rt, 1);
        rt.state.post().send(ready);
        frames(&mut rt, 1);
        rest(&mut rt);
        let all = |rt: &Runtime<State>| -> Vec<_> {
            let key = |see: &Sees| match *see {
                Ink(key) | Way(key) | Still(key) => look(rt, key),
            };
            sees.iter().map(key).collect()
        };
        let was = all(&rt);
        rt.state.post().send(news);
        frames(&mut rt, 3);
        let mid = all(&rt);
        // Nothing keeps drawing after it.
        rest(&mut rt);
        let end = all(&rt);
        if page == "still-queue" {
            let tree = rt.elements();
            let left = |key: &str| {
                tree.iter()
                    .find(|e| e.path.contains(key) && e.text.is_some() && !e.exiting)
                    .unwrap()
                    .rect[0]
            };
            assert_eq!(left("/current/"), left("/queue-nothing/"));
        }
        for (i, see) in sees.iter().enumerate() {
            let (rect, ink) = mid[i].unwrap_or_else(|| panic!("{name}: {i} is not there"));
            let (last, full) = end[i].unwrap();
            let on = |way: fn([f32; 4]) -> f32| {
                let first = way(was[i].unwrap().0);
                [(way(rect) - first).abs(), (way(rect) - way(last)).abs()]
            };
            let far = match see {
                Ink(_) => [ink, full - ink],
                Way(_) => on(|r| r[0] + r[1]),
                Still(key) => {
                    assert_eq!(rect, was[i].unwrap().0, "{name}: {key}");
                    assert_eq!(rect, last, "{name}: {key}");
                    continue;
                }
            };
            if reduced {
                assert!(far[1].abs() < 0.01, "{name}: {i} still moves, {far:?}");
            } else {
                let least = if matches!(see, Ink(_)) { 0.02 } else { 0.5 };
                assert!(
                    far[0] > least && far[1] > least,
                    "{name}: {i} jumps, {far:?}"
                );
            }
        }
    }
}

macro_rules! arrivals {
    ($($name:ident $at:literal)*) => {
        #[test]
        fn each_line_has_its_test() {
            assert_eq!([$($at),*].as_slice(), (0..CASES.len()).collect::<Vec<_>>());
        }

        $(
            #[test]
            fn $name() {
                comes($at);
            }
        )*
    };
}

arrivals! {
    stop 0 nothing_plays 1 lyrics_fail 2 next_song 3 queue_ends 4 playlist_gone 5
    account_named 6 session_ends_at_home 7 session_ends_in_the_library 8 lastfm 9 browsers 10
}
