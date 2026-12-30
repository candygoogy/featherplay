//! Check 3: at most two backdrop blurs drawn in any frame at rest or on the way:
//! the bar or what took its glass, and a menu or what comes in its place.
use std::time::{Duration, Instant};

use rune::{Key, KeyEvent, Mods, Runtime, WheelEvent, tooling::HeadlessScopeGuard};

use super::super::switches::{self, GROWN, POPUPS, Popup};
use super::{STEP, backdrop_blurs, frosted_window, settle};
use crate::State;
use crate::probe::tap;

const WIDE: (f32, f32) = (1280., 800.);
/// The sidebar is a drawer.
const DRAWER: (f32, f32) = (960., 700.);
/// Up next is a sheet too.
const SHEET: (f32, f32) = (900., 700.);

fn window(page: &str, size: (f32, f32)) -> Runtime<State> {
    frosted_window(super::super::start(page, true).unwrap(), size, true)
}

/// These have no button to grow out of, so they fade where they are.
const FADE: [&str; 3] = ["confirm-quit", "actions-panel", "playlist-selection"];
/// The frames that may take each way: a tenth of a second.
const HALF: usize = 6;

/// Whether something other than the bar is blurred, and whether one of those
/// is half there. Fails when three are blurred.
fn blurred(rt: &Runtime<State>, what: &str) -> [bool; 2] {
    let mut half = false;
    let n = backdrop_blurs(rt);
    let all = rt.elements().into_iter();
    let found: Vec<_> = all
        .filter(|e| e.backdrop_blur > 0.)
        .inspect(|e| {
            // Half there, the page would be read through it. One that grows
            // has the size of its button by then, and one that fades is quick.
            let [.., w, h] = e.rect;
            let seen = e.opacity * e.layer_opacity;
            let small = w * h < 80. * 80.;
            // The search's list has nothing left to show when it fades.
            let rolled = e.exiting && e.key.as_deref() == Some("search-panel");
            let fades = FADE.iter().any(|key| e.path.contains(key));
            let whole = seen == 1. || seen == 0. || small || rolled;
            half |= !whole;
            assert!(whole || fades, "{what}: {:?} at {seen}", e.key);
        })
        .map(|e| {
            format!(
                "{:?} {} {} {} {:?}",
                e.key, e.exiting, e.opacity, e.layer_opacity, e.rect
            )
        })
        .collect();
    // Where one menu takes another one's place, that is a picture for a moment.
    let left = found.iter().filter(|key| key.contains("-leaves")).count();
    assert!(
        n - left < 3 && left < 2,
        "{what}: {n} blurs in one frame: {found:?}"
    );
    [found.iter().any(|key| !key.contains("player-bar")), half]
}

/// Whether any of these frames has one.
fn step(rt: &mut Runtime<State>, frames: usize, what: &str) -> bool {
    let (mut seen, mut half) = (false, 0);
    for _ in 0..frames {
        rt.frame(STEP);
        let [other, fades] = blurred(rt, what);
        seen |= other;
        half += usize::from(fades);
    }
    assert!(half <= HALF, "{what}: half there for {half} frames");
    seen
}

#[test]
fn main_views_blur_only_under_the_bar() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window("still-queue", WIDE);
    // Up next is glass by itself.
    rt.update(|s, _| {
        s.settings.queue_open = false;
        s.settings.nowplaying_side_open = false;
    });
    for page in switches::PAGES {
        switches::visit(&mut rt, page);
        settle(&mut rt);
        assert!(!rt.instances().is_empty(), "{page:?}: nothing drawn");
        // The song's own page ends in the bar.
        let bar = usize::from(!page.is_stage());
        assert_eq!(backdrop_blurs(&rt), bar, "{page:?}");
    }
}

fn check_popups(popups: &[Popup]) {
    let _scope = HeadlessScopeGuard::enter();
    for popup in popups {
        let mut rt = window(popup.page, WIDE);
        blurred(&rt, popup.test);
        popup.open(&mut rt, false);
        let seen = step(&mut rt, 16, popup.test);
        assert!(rt.presented(popup.key).is_some(), "no {}", popup.test);
        // A notice is solid.
        assert!(seen || popup.key == "notice", "{} has no blur", popup.test);
        popup.close(&mut rt, false);
        step(&mut rt, 16, popup.test);
    }
}

#[test]
fn menus_draw_at_most_two_backdrop_blurs() {
    check_popups(&POPUPS[..5]);
    check_popups(GROWN);
}

#[test]
fn dialogs_and_notes_draw_at_most_two_backdrop_blurs() {
    check_popups(&POPUPS[5..]);
}

/// Opened in a narrow window, and one in place of the other.
#[test]
fn the_drawer_and_the_sheet_draw_at_most_two_backdrop_blurs() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window("still-home", SHEET);
    for (first, second) in [("sidebar", "queue"), ("queue", "sidebar")] {
        Popup::press(&mut rt, first, false);
        assert!(step(&mut rt, 24, first), "{first} has no blur");
        tap(&mut rt, Key::Escape);
        step(&mut rt, 24, first);
        settle(&mut rt);
        Popup::press(&mut rt, first, false);
        step(&mut rt, 10, first);
        Popup::press(&mut rt, second, false);
        assert!(step(&mut rt, 24, second), "{second} has no blur");
        tap(&mut rt, Key::Escape);
        settle(&mut rt);
    }
    rt.update(|s, _| s.confirm_close = true);
    assert!(step(&mut rt, 16, "close dialog"));
}

fn scroll_volume(rt: &mut Runtime<State>) {
    let (x, y) = rt.find("mute").unwrap();
    let turn = WheelEvent::new(0., 60.).notch(true).ticks(Some(1.));
    rt.wheel_event(turn.at(x, y));
}

fn point_at_seek(rt: &mut Runtime<State>) {
    let (x, y) = rt.find("seek").unwrap();
    rt.pointer_move(x, y);
}

#[test]
fn search_and_tips_draw_at_most_two_backdrop_blurs() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window("home", WIDE);
    tap(
        &mut rt,
        KeyEvent {
            key: Key::Command('k'),
            mods: Mods::CMD,
        },
    );
    tap(&mut rt, Key::Text("d".into()));
    let deadline = Instant::now() + Duration::from_secs(10);
    while rt.presented("search-panel").is_none() {
        assert!(Instant::now() < deadline, "no search suggestions");
        std::thread::park_timeout(Duration::from_millis(1));
        step(&mut rt, 1, "search");
    }
    assert!(step(&mut rt, 16, "search"), "the suggestions have no blur");
    step(&mut rt, 60, "search");
    let glass = |key: &str| {
        let all = rt.elements().into_iter();
        let mut all = all.filter(|e| e.key.as_deref() == Some(key));
        let e = all.next().unwrap();
        e.backdrop_blur > 0. && e.fill.a < 1.
    };
    assert!(glass("search-panel") && !glass("player-bar"));
    tap(&mut rt, Key::Escape);
    step(&mut rt, 16, "search");

    // The volume reply includes the controller's current song. Give it
    // the same paused track as the window so Seek stays on the bar.
    let mut rt = window("now-playing", WIDE);
    point_at_seek(&mut rt);
    step(&mut rt, 16, "seek tip");
    rt.pointer_leave();
    step(&mut rt, 16, "seek tip");
    scroll_volume(&mut rt);
    step(&mut rt, 16, "volume tip");
    point_at_seek(&mut rt);
    step(&mut rt, 16, "both tips");
    assert!(rt.find("tip").is_some() && rt.find("volume-capsule").is_some());
    rt.pointer_leave();
    settle(&mut rt);
    rt.update(|s, _| s.notice("Test notice"));
    point_at_seek(&mut rt);
    step(&mut rt, 16, "seek tip and notice");
}

#[test]
fn a_notice_under_another_surface_draws_at_most_two_backdrop_blurs() {
    let _scope = HeadlessScopeGuard::enter();
    for (page, size, opener, key) in [
        ("still-home", WIDE, "more", "bar-popup"),
        ("still-home", DRAWER, "sidebar", "drawer"),
        ("still-home", SHEET, "queue", "queue-panel"),
        ("still-now-playing", WIDE, "now-menu", "dialog-layer"),
    ] {
        let mut rt = window(page, size);
        rt.update(|s, _| s.notice("Test notice"));
        step(&mut rt, 10, "notice");
        // Up next beside the song's page is glass by itself.
        let mut card = rt.elements();
        card.retain(|e| e.path.split('/').any(|part| part == "notice"));
        assert!(!card.is_empty(), "no notice");
        let blurs = card.iter().any(|e| e.backdrop_blur > 0.);
        assert!(!blurs, "the notice has a blur");
        if opener == "now-menu" {
            crate::lyrics::open_song_menu(&mut rt);
        } else {
            Popup::press(&mut rt, opener, false);
        }
        step(&mut rt, 16, opener);
        assert!(rt.presented(key).is_some(), "no {key}");
    }
    let mut rt = window("playlist", WIDE);
    Popup::press(&mut rt, "playlist-pick-0", false);
    assert!(step(&mut rt, 16, "selection"), "the selection has no blur");
    Popup::press(&mut rt, "more", false);
    step(&mut rt, 16, "selection and more");
    assert!(rt.presented("bar-popup").is_some());
}
