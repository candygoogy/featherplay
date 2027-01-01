//! Presses made while a page rises and its covers arrive. Each acts once, on
//! what was under the pointer when it went down. `art::Held` picks the frame
//! the covers land in, so no case waits for a loader or repeats for luck.
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use featherplay_controller::controller::{Action, QueueAction};
use featherplay_core::model::Track;
use rune::{Env, Runtime, tooling::HeadlessScopeGuard};

use crate::{Page, State, art, browse, home, shell};

const FRAME: f64 = 1. / 60.;
/// Frames after the page opens: it has ten of its twelve points left to
/// rise, then under four, then less than one.
const RISING: [usize; 3] = [1, 4, 8];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Between {
    /// Covers land while the button is down.
    CoversWhileDown,
    /// Covers land in the frame that delivers the release.
    CoversOnRelease,
    /// Something else rebuilds the view at both of those moments.
    Commits,
}
use Between::*;

struct Target {
    page: &'static str,
    key: &'static str,
    /// Where to press, from the top left corner. The centre if none.
    at: Option<[f32; 2]>,
    /// How far the hand trembles before it lets go.
    tremble: f32,
    /// How often it did what it is there for, from the requests it sent and
    /// what it changed since the visit it was pressed in.
    acted: fn(&State, &[Action], u64) -> usize,
}

const MENU: Target = Target {
    page: "album",
    key: "album-tools",
    at: None,
    tremble: 0.,
    acted: |s, _, _| usize::from(crate::home::menu_open(s)),
};
const PLAY: Target = Target {
    page: "playlist",
    key: "browse-play-0",
    at: None,
    tremble: 0.,
    acted: |s, sent, _| {
        let list = browse::playlist(s).unwrap();
        for action in sent {
            let Action::QueueFrom(QueueAction::PlayFrom { tracks, start, .. }, ..) = action else {
                panic!("asked for something else than the playlist");
            };
            let ids = |tracks: &[Track]| tracks.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
            assert_eq!((ids(tracks), *start), (ids(&list.tracks), 0));
        }
        sent.len()
    },
};
/// Four points above the next row, which rises towards the pointer meanwhile:
/// under three before the button is down, and it must not go on after that.
const ROW: Target = Target {
    page: "playlist",
    key: "playlist-pick-1",
    at: Some([420., 52.]),
    tremble: 1.,
    acted: |s, _, _| {
        assert!(!crate::playlists::selected(s, 2), "picked the row below");
        usize::from(crate::playlists::selected(s, 1))
    },
};
const CARD: Target = Target {
    page: "explore",
    key: "home-card-0-1",
    at: None,
    tremble: 0.,
    acted: |s, _, visit| {
        if s.page != Page::List {
            return 0;
        }
        let card = home::card(s, 0, 1);
        assert!(browse::showing_place(s, &card), "opened another card");
        (s.browse.visit - visit) as usize
    },
};

fn open(page: &str, width: f32) -> (Runtime<State>, art::Held) {
    let covers = art::Held::new();
    let s = super::start(page, true).unwrap();
    let mut rt = shell::app(s).headless_runtime((width, 900.), Env::new(true, 1.));
    rt.step_headless(0.);
    // The page and the sidebar load before they ask for all their covers. What
    // comes later changes what can be pressed. No time passes meanwhile.
    let deadline = Instant::now() + Duration::from_secs(10);
    while art::perf_ready(&rt.state) || !home::settled(&rt.state) || rt.state.stats.waiting() {
        assert!(
            Instant::now() < deadline,
            "{page} did not load, or asked for no covers"
        );
        std::thread::park_timeout(Duration::from_millis(2));
        rt.step_headless(0.);
    }
    (rt, covers)
}

/// Press at `after` frames, hold for four, release `away` from there, and
/// report how often the target acted.
fn press(target: &Target, after: usize, between: Between, away: [f32; 2]) -> usize {
    let (mut rt, covers) = open(target.page, 1280.);
    let mut covers = Some(covers);
    for _ in 0..after {
        rt.step_headless(FRAME);
    }
    let mut received = rt.state.transport.capture_actions();
    let [x, y, w, h] = rt.presented(target.key).unwrap().0;
    let [dx, dy] = target.at.unwrap_or([w / 2., h / 2.]);
    let (x, y) = (x + dx, y + dy);
    let rebuild = |rt: &Runtime<State>| rt.state.post().send(|_: &mut State| ());

    rt.pointer_move(x, y);
    rt.step_headless(FRAME);
    rt.pointer_down(x, y);
    match between {
        CoversWhileDown => covers.take().unwrap().land(&rt.state),
        Commits => rebuild(&rt),
        CoversOnRelease => {}
    }
    let visit = rt.state.browse.visit;
    let commits = rt.stats.commits;
    for _ in 0..4 {
        rt.step_headless(FRAME);
    }
    assert!(between == CoversOnRelease || rt.stats.commits > commits);

    let (x, y) = (x + away[0], y + away[1]);
    if away != [0.; 2] {
        rt.pointer_move(x, y);
    }
    let origin =
        (target.key == CARD.key && away == [0.; 2]).then(|| rt.presented(target.key).unwrap().0);
    rt.pointer_up(x, y);
    match between {
        CoversOnRelease => covers.take().unwrap().land(&rt.state),
        Commits => rebuild(&rt),
        CoversWhileDown => {}
    }
    rt.step_headless(FRAME);
    if let Some([x, y, side, _]) = origin {
        let Some(([left, top, width, _], _)) = rt.presented("page-flight") else {
            panic!("no flying cover after {after} frames, {between:?}");
        };
        assert!(
            (left - x).abs() < 1. && (top - y).abs() < 1. && (width - side).abs() < 1.,
            "from {x} {y} {side} to {left} {top} {width}, {between:?}"
        );
    }
    rt.step_headless(FRAME);
    // Pointing at a song prepares it, whether or not it is pressed.
    let sent: Vec<_> = std::iter::from_fn(|| received.try_recv().ok())
        .filter(|a| !matches!(a, Action::Prepare(_) | Action::Prefetch { .. }))
        .collect();
    (target.acted)(&rt.state, &sent, visit)
}

fn acts_once(target: &Target) {
    let _scope = HeadlessScopeGuard::enter();
    let mut wrong = Vec::new();
    for after in RISING {
        for between in [CoversWhileDown, CoversOnRelease, Commits] {
            let n = press(target, after, between, [0., target.tremble]);
            if n != 1 {
                wrong.push((after, between, n));
            }
        }
    }
    assert!(wrong.is_empty(), "{}: {wrong:?}", target.key);
}

#[test]
fn an_album_menu_opens_while_covers_arrive() {
    acts_once(&MENU);
}

#[test]
fn a_playlist_plays_while_covers_arrive() {
    acts_once(&PLAY);
}

#[test]
fn a_row_is_picked_while_covers_arrive() {
    acts_once(&ROW);
}

#[test]
fn a_card_opens_while_covers_arrive() {
    acts_once(&CARD);
}

#[test]
fn a_press_that_leaves_does_nothing_while_covers_arrive() {
    let _scope = HeadlessScopeGuard::enter();
    for target in [&MENU, &PLAY, &CARD] {
        for between in [CoversWhileDown, CoversOnRelease] {
            let n = press(target, 1, between, [0., 260.]);
            assert_eq!(n, 0, "{} {between:?}", target.key);
        }
    }
}

/// Rune finds the thing a waiting press belongs to by its path. A cover may
/// add a layer beside a button, but must not move the button's own path.
fn keeps_paths(pages: &[&str]) {
    let _scope = HeadlessScopeGuard::enter();
    let targets = |rt: &Runtime<State>| -> BTreeSet<String> {
        let nodes = rt.core().tree.nodes.iter();
        nodes
            .filter(|n| {
                let h = &n.handlers;
                h.on_press.is_some()
                    || h.on_double_press.is_some()
                    || h.on_secondary_press.is_some()
                    || h.on_drag.is_some()
            })
            .map(|n| n.path.to_string())
            .collect()
    };
    for page in pages {
        for width in [1280., 700.] {
            let (mut rt, covers) = open(page, width);
            let before = targets(&rt);
            covers.land(&rt.state);
            rt.step_headless(0.);
            rt.step_headless(0.);
            assert!(art::perf_ready(&rt.state));
            let after = targets(&rt);
            let moved: Vec<_> = before.difference(&after).collect();
            assert!(moved.is_empty(), "{page} at {width}: {moved:#?}");
        }
    }
}

#[test]
fn covers_keep_press_targets_on_collections() {
    keeps_paths(&["still-album", "still-playlist", "artist"]);
}

#[test]
fn covers_keep_press_targets_on_shelves() {
    keeps_paths(&["still-home", "home", "explore", "still-queue"]);
}

#[test]
fn covers_keep_press_targets_in_lists() {
    keeps_paths(&["library", "search", "history", "stats"]);
}

#[test]
fn covers_keep_press_targets_beside_the_song() {
    keeps_paths(&[
        "still-now-playing",
        "still-lyrics",
        "still-settings-discord",
        "mini-player",
    ]);
}
