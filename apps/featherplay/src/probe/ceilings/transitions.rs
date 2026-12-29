//! Check 2: a movement is built where it starts, turns and rests. Whether
//! every change comes to rest is checked in `probe::switches`.
use featherplay_store::ReduceMotion;
use rune::{Key, Runtime, tooling::HeadlessScopeGuard};

use super::super::switches::{Popup, frames_to_rest};
use super::{STEP, counting_window};
use crate::State;

/// Its name, what starts it, the window, and whether the song and Up next are
/// there from the start.
type Movement = (&'static str, &'static str, (f32, f32), bool, bool);

/// A movement builds the view for the press, where it turns and where it rests,
/// however many frames it takes, and once more where the sidebar's labels come
/// or go. Each is opened, closed, opened and turned round halfway.
#[allow(
    clippy::print_stderr,
    reason = "report measured counts to the test runner"
)]
fn commit_only_where_they_start_turn_and_rest(movements: &[Movement]) {
    const MOST: u64 = 5;
    let _scope = HeadlessScopeGuard::enter();
    let mut over = Vec::new();
    for &(label, key, size, on_song, docked) in movements {
        let page = if label == "Up next for labels" {
            "still-library"
        } else {
            "still-home"
        };
        let mut state = super::super::start(page, true).unwrap();
        state.settings.reduce_motion = ReduceMotion::Off;
        state.settings.queue_open = docked;
        state.settings.nowplaying_side_open = docked;
        state.player.as_mut().unwrap().playing = false;
        let mut rt = counting_window(state, size, true, 1.);
        if on_song {
            Popup::press(&mut rt, "bar-cover", false);
            frames_to_rest(&mut rt, "open song", false);
        }
        let press = |rt: &mut Runtime<State>, open: bool| {
            if key == "bar-cover" && !open {
                rt.key(Key::Escape.into());
                rt.key_up(Key::Escape.into());
            } else {
                Popup::press(rt, key, false);
            }
        };
        // The covers it shows load once.
        for open in [true, false] {
            press(&mut rt, open);
            frames_to_rest(&mut rt, label, false);
        }
        for (way, open, turned) in [
            ("open", true, None),
            ("close", false, None),
            ("open, turned", true, Some(7)),
        ] {
            let (commits, builds) = (rt.stats.commits, rt.state.scene.builds.get());
            press(&mut rt, open);
            if let Some(frames) = turned {
                for _ in 0..frames {
                    rt.step_headless(STEP);
                }
                assert!(
                    crate::probe::travels(&rt.state),
                    "{label} {way}: rested early"
                );
                press(&mut rt, !open);
            }
            let frames = frames_to_rest(&mut rt, label, false);
            // Only the sidebar over the page is as quick as 18 frames.
            let least = if label.ends_with("over the page") {
                15
            } else {
                20
            };
            assert!(frames > least, "{label} {way}: at rest after {frames}");
            let commits = rt.stats.commits - commits;
            let builds = rt.state.scene.builds.get() - builds;
            eprintln!("movement {label} {way}: {commits} commits, {builds} library builds");
            if commits > MOST {
                over.push(format!("{label} {way}: {commits} commits"));
            }
        }
    }
    assert!(over.is_empty(), "built from frame to frame: {over:#?}");
}

#[test]
fn resizing_with_a_long_queue_paints_the_song_on_the_first_frame() {
    let _scope = HeadlessScopeGuard::enter();
    let mut state = super::long_queue();
    state.settings.queue_open = false;
    state.settings.nowplaying_side_open = true;
    state.navigate(crate::Page::NowPlaying);
    let mut rt = counting_window(state, (1280., 800.), true, 1.5);
    let light = |rt: &Runtime<State>| {
        rt.core()
            .tree
            .nodes
            .iter()
            .find(|node| node.key.as_deref() == Some("now-light"))
            .and_then(|node| node.vis.pixels.as_ref())
            .expect("song background")
            .size()
    };
    let before = light(&rt);
    rt.set_viewport((1920., 1080.), 1.5);
    rt.frame(STEP);
    let first = light(&rt);
    super::settle(&mut rt);
    assert_ne!(before, light(&rt));
    assert_eq!(
        first,
        light(&rt),
        "background on the first frame after resize"
    );
}

#[test]
fn opening_more_by_pointer_builds_home_once() {
    let _scope = HeadlessScopeGuard::enter();
    let mut state = super::super::start("still-home", true).unwrap();
    state.player.as_mut().unwrap().playing = false;
    state.settings.reduce_motion = ReduceMotion::Off;
    let mut rt = counting_window(state, (1568., 980.), true, 1.);
    let builds = rt.state.scene.builds.get();
    Popup::press(&mut rt, "more", false);
    rt.frame(STEP);
    assert!(rt.presented("bar-popup").is_some());
    let views = rt.state.scene.builds.get() - builds;
    assert_eq!(views, 1, "Home builds to open More");
}

#[test]
fn opening_more_by_keyboard_fits_its_ground_in_one_view() {
    let _scope = HeadlessScopeGuard::enter();
    let mut state = super::super::start("still-home", true).unwrap();
    state.player.as_mut().unwrap().playing = false;
    state.settings.reduce_motion = ReduceMotion::Off;
    let mut rt = counting_window(state, (1568., 980.), true, 1.);
    rt.update(|_, tx| tx.focus("more", true));
    rt.frame(STEP);
    let builds = rt.state.scene.builds.get();
    rt.key(Key::Enter.into());
    rt.key_up(Key::Enter.into());
    rt.frame(STEP);
    let (ground, alpha) = rt.presented("bar-popup-ground").unwrap();
    assert!(alpha > 0.99);
    assert_eq!(ground, rt.presented("bar-popup").unwrap().0);
    assert_eq!(
        rt.state.scene.builds.get() - builds,
        1,
        "Home builds for the keyboard"
    );
}

#[test]
fn changing_lists_in_more_by_pointer_builds_home_once_per_press() {
    let _scope = HeadlessScopeGuard::enter();
    let mut state = super::super::start("still-home", true).unwrap();
    state.player.as_mut().unwrap().playing = false;
    state.settings.reduce_motion = ReduceMotion::Off;
    state.settings.sleep_timer = true;
    let mut rt = counting_window(state, (1100., 760.), true, 1.);
    Popup::press(&mut rt, "more", false);
    frames_to_rest(&mut rt, "More", false);
    for row in ["more-sleep", "more-speed"] {
        let builds = rt.state.scene.builds.get();
        Popup::press(&mut rt, row, false);
        rt.frame(STEP);
        assert!(rt.find("bar-popup-back").is_some());
        assert_eq!(rt.state.scene.builds.get() - builds, 1, "{row}");
        frames_to_rest(&mut rt, row, false);
        let builds = rt.state.scene.builds.get();
        Popup::press(&mut rt, "bar-popup-back", false);
        rt.frame(STEP);
        assert!(rt.find(row).is_some());
        assert_eq!(rt.state.scene.builds.get() - builds, 1, "back from {row}");
        frames_to_rest(&mut rt, "back to More", false);
    }
}

#[test]
fn the_song_commits_only_where_it_starts_turns_and_rests() {
    commit_only_where_they_start_turn_and_rest(&[
        ("song", "bar-cover", (1280., 800.), false, false),
        ("song with Up next", "bar-cover", (1280., 800.), false, true),
        ("lyrics", "bar-lyrics", (1280., 800.), true, false),
        ("Up next as card", "queue", (1280., 800.), true, false),
    ]);
}

#[test]
fn up_next_and_the_sidebar_commit_only_where_they_start_turn_and_rest() {
    commit_only_where_they_start_turn_and_rest(&[
        ("Up next beside", "queue", (1600., 900.), false, false),
        // The sidebar makes room for it.
        ("Up next for labels", "queue", (1100., 760.), false, false),
        (
            "Up next over the shelves",
            "queue",
            (1100., 760.),
            false,
            false,
        ),
        ("Up next as sheet", "queue", (900., 700.), false, false),
        ("sidebar", "sidebar", (1280., 800.), false, false),
        (
            "sidebar over the page",
            "sidebar",
            (960., 700.),
            false,
            false,
        ),
    ]);
}
