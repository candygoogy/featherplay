//! Immersive mode owns one native fullscreen request and one idle deadline.
use crate::{State, controls, menus};
use rune::{El, Key, KeyEvent, Mods, Tx, WakeKey, el};

use super::menu::{FULL, TRIGGER};
use super::{exit_immersive, immersive, karaoke, options};

const IDLE: WakeKey = WakeKey::new(u64::from_be_bytes(*b"lyr-idle"));
const DELAY: f64 = 3.;

pub(super) fn toggle(s: &mut State) {
    if !exit_immersive(s) && s.page.is_stage() && s.settings.lyrics {
        s.lyrics.small = s.song.width() < 800.;
        s.lyrics.immersive = true;
        super::menu::close(s);
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
pub(super) enum Controls {
    #[default]
    Windowed,
    Held,
    Until(f64),
    Hidden,
}

pub(crate) fn controls_visible(s: &State) -> bool {
    !immersive(s) || s.lyrics.controls != Controls::Hidden
}

/// The three groups share the idle deadline. Outside full screen their
/// parent already takes them with it.
pub(crate) fn controls_ink(s: &State, group: El) -> El {
    if immersive(s) {
        crate::ui::motion::ink(group)
    } else {
        group
    }
}

/// How many changes to or from full screen are asked for and not over. Turns run
/// in the middle of one, as Windows tells of each of its steps.
#[cfg(all(windows, not(feature = "probe")))]
static CHANGES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Whether the window is on its way to full screen or back.
#[cfg(all(windows, not(feature = "probe")))]
pub(crate) fn full_screen_changes() -> bool {
    CHANGES.load(std::sync::atomic::Ordering::Relaxed) > 0
}

fn full_screen(_s: &State, tx: &mut Tx, on: bool) {
    #[cfg(all(windows, not(feature = "probe")))]
    if let Some(handle) = &_s.desktop.window
        && let Some(window) = handle.native_window()
    {
        use featherplay_platform::window::{Handle, leave_full_screen};
        use rune_window::{
            platform::windows::WindowExtWindows, raw_window_handle::HasWindowHandle,
        };
        use std::sync::atomic::Ordering::Relaxed;

        // Rune buffers resize events during the current turn. Run the native
        // transition between turns so its proposed size can be drawn in time.
        let target = std::sync::Arc::downgrade(&window);
        let handle = handle.clone();
        CHANGES.fetch_add(1, Relaxed);
        if window.post_win32_deferred_action(Box::new(move |live| {
            if live && let Some(window) = target.upgrade() {
                let switch = || rune_host::window::chrome::set_full_screen(&window, on);
                if !on
                    && let Ok(raw) = window.window_handle()
                    && let Some(h) = Handle::from_raw(raw.as_raw())
                {
                    leave_full_screen(h, switch);
                } else {
                    switch();
                }
                handle.reapply_win32_styles_base(&window);
                handle.reapply_win32_opacity(&window);
            }
            CHANGES.fetch_sub(1, Relaxed);
        })) {
            return;
        }
        CHANGES.fetch_sub(1, Relaxed);
    }
    tx.set_full_screen(on);
}

// Navigation, sign-out and tray actions can leave immersive mode without
// passing through a button handler. Apply both transitions here.
pub(crate) fn poll_immersive(s: &mut State, tx: &mut Tx) -> bool {
    let before = s.lyrics.controls;
    if s.desktop.hidden {
        exit_immersive(s);
    }
    if !super::requested(s) {
        if before == Controls::Windowed {
            return false;
        }
        full_screen(s, tx, false);
        tx.cancel_wake(IDLE);
        s.lyrics.controls = Controls::Windowed;
        return true;
    }
    if before == Controls::Windowed {
        full_screen(s, tx, true);
    }
    let hold = s.lyrics.menu
        || s.lyrics.fit
        || s.lyrics.picker.open
        || s.lyrics.taps.is_some()
        || s.asking()
        || menus::visible(s)
        || controls::busy(s)
        || tx.system_screen_reader()
        || (tx.focus_visible() && tx.focused().is_some());
    s.lyrics.controls = if hold {
        Controls::Held
    } else {
        match before {
            Controls::Windowed | Controls::Held => Controls::Until(tx.clock() + DELAY),
            Controls::Until(end) if tx.clock() >= end => Controls::Hidden,
            other => other,
        }
    };
    match s.lyrics.controls {
        Controls::Until(end) => tx.wake_at_key(IDLE, end),
        _ if matches!(before, Controls::Until(_)) => tx.cancel_wake(IDLE),
        _ => {}
    }
    let changed = (before == Controls::Hidden) != (s.lyrics.controls == Controls::Hidden);
    if changed {
        // The idle deadline fires without input. Give its exit the same
        // transition as a wake by pointer or keyboard.
        tx.animated();
    }
    changed
}

fn reveal(s: &mut State, tx: &mut Tx) {
    if immersive(s) && s.lyrics.controls != Controls::Windowed {
        s.lyrics.controls = Controls::Until(tx.clock() + DELAY);
    }
}

pub(crate) fn immersive_surface(s: &State, root: El, width: f32, height: f32) -> El {
    let root = root.on_pointer_move_local(|s: &mut State, _, tx| {
        if s.wheel.held() {
            tx.live_only();
            return;
        }
        if controls_visible(s) {
            tx.live_only();
        }
        reveal(s, tx);
    });
    if controls_visible(s) {
        return root;
    }
    // The first tap wakes the controls without also seeking to a lyric.
    root.child(
        el().key("lyrics-reveal")
            .absolute(0., 0.)
            .size(width, height)
            .hit()
            .wheel_passes_below()
            .on_press(reveal),
    )
}

/// Whether something of the page's own lies over the words. Its shortcuts wait.
fn under(s: &State) -> bool {
    s.lyrics.menu || s.queue_sheet_open() && !immersive(s)
}

/// The keys without Ctrl: the song's page, the words alone, and a translation.
fn letter_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let Key::Text(k) = &event.key else {
        return false;
    };
    if !event.mods.is_empty()
        || tx.text_focused()
        || controls::busy(s)
        || s.lyrics.picker.open
        || under(s)
    {
        return false;
    }
    let act: fn(&mut State) = match k.to_ascii_lowercase().as_str() {
        "f" if s.page.is_stage() => |s| s.back(),
        "f" if s.current().is_some() => |s| {
            let page = super::destination(s);
            s.navigate(page);
        },
        "w" if s.page.is_stage() && s.settings.lyrics && s.lyrics.karaoke_ready() => |s| {
            let alone = karaoke(s);
            super::menu::set_look(s, true, !alone);
        },
        "t" if s.page.is_stage() && s.settings.lyrics && !crate::browse::listening::episode(s) => {
            super::menu::translate
        }
        _ => return false,
    };
    if !tx.key_repeat() {
        act(s);
    }
    true
}

pub(crate) fn immersive_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if letter_key(s, event, tx) {
        return true;
    }
    if !s.settings.lyrics
        || controls::busy(s)
        || (!s.page.is_stage() && !crate::queue::side_lyrics(s))
    {
        return false;
    }
    if s.lyrics.picker.open {
        if event.key == Key::Escape && event.mods.is_empty() {
            if !tx.key_repeat() {
                options::dismiss(s, tx);
            }
            return true;
        }
        return false;
    }
    if !crate::browse::listening::episode(s)
        && !under(s)
        && !tx.text_focused()
        && options::size_key(s, event, tx)
    {
        return true;
    }
    if !s.page.is_stage() || under(s) && event.key != Key::Escape {
        return false;
    }
    if event.key == Key::Function(11) && event.mods.is_empty() {
        if !tx.key_repeat() {
            toggle(s);
        }
        return true;
    }
    if s.lyrics.taps.is_some() && event.key == Key::Enter && event.mods.is_empty() {
        if !tx.key_repeat() {
            super::press_next(s);
        }
        return true;
    }
    if event.key == Key::Escape && event.mods.is_empty() {
        if !s.lyrics.menu && under(s) {
            return false;
        }
        if tx.key_repeat() {
            return true;
        }
        if s.lyrics.menu {
            let asked = s.lyrics.asked.take();
            let language = s.lyrics.language;
            super::menu::close(s);
            match asked {
                None if language => tx.focus(super::menu::LANGUAGE, true),
                Some((_, line)) => tx.focus(line.key, true),
                None => tx.focus(TRIGGER, true),
            }
        } else if s.lyrics.fit || s.lyrics.taps.is_some() {
            s.lyrics.fit = false;
            super::finish_taps(s);
            tx.focus(TRIGGER, true);
        } else if super::back_from_full_screen(s) {
            // A narrow window has no button for full screen.
            let button = if s.lyrics.small { TRIGGER } else { FULL };
            tx.focus(button, tx.focus_visible());
        } else if !super::leave_alone(s) {
            return false;
        }
        return true;
    }
    if event.key == Key::Tab
        && !controls_visible(s)
        && matches!(event.mods, Mods::NONE | Mods::SHIFT)
    {
        reveal(s, tx);
        tx.focus(FULL, true);
        return true;
    }
    false
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use super::super::regressions::press;
    use super::*;
    use crate::Page;
    use rune::{Runtime, el::FullScreenRequest::Set, tooling::HeadlessScopeGuard};

    fn stage(size: (f32, f32)) -> Runtime<State> {
        let mut s = crate::probe::start("lyrics", true).unwrap();
        crate::lyrics::motion::long_sheet(&mut s);
        crate::probe::mount(s, size)
    }

    #[test]
    fn search_uncovers_the_field_while_the_host_leaves_full_screen() {
        let _scope = HeadlessScopeGuard::enter();
        let s = crate::probe::start("still-lyrics", true).unwrap();
        s.lyrics.native_full.set(Some(false));
        let mut rt = crate::probe::mount(s, (1100., 760.));
        press(&mut rt, Key::Function(11));
        assert_eq!(rt.take_full_screen_request(), Some(Set(true)));
        rt.set_full_screen(true);
        rt.set_viewport((1920., 1080.), 1.);
        rt.frame(0.1);
        press(
            &mut rt,
            KeyEvent {
                key: Key::Command('k'),
                mods: Mods::CMD,
            },
        );
        assert_eq!(rt.take_full_screen_request(), Some(Set(false)));
        rt.set_full_screen(false);
        rt.set_viewport((1100., 760.), 1.);
        rt.frame(0.1);
        rt.settle_all();
        assert_eq!(rt.presented_focus_key(), Some("search"));
        assert_eq!(rt.state.page, Page::Home);
    }

    #[test]
    fn back_leaves_full_screen_before_leaving_the_song() {
        use rune::{PointerButton, WindowEvent};
        let _scope = HeadlessScopeGuard::enter();
        for way in [
            "song-back",
            "Enter",
            "bar-cover",
            "Esc",
            "F",
            "Alt+Left",
            "mouse",
        ] {
            let mut s = crate::probe::start("still-lyrics", true).unwrap();
            s.settings.nowplaying_side_open = false;
            s.lyrics.native_full.set(Some(false));
            crate::lyrics::preview_words(&mut s, "original");
            let mut rt = crate::probe::mount(s, (1100., 760.));
            rt.set_system_reduced_motion(way == "bar-cover");
            let back = |rt: &mut Runtime<State>| match way {
                "Enter" => press(rt, Key::Enter),
                "Esc" => press(rt, Key::Escape),
                "F" => press(rt, Key::Text("f".into())),
                "Alt+Left" => press(
                    rt,
                    KeyEvent {
                        key: Key::Left,
                        mods: Mods::ALT,
                    },
                ),
                "mouse" => {
                    for pressed in [true, false] {
                        let event = WindowEvent::PointerButton {
                            button: PointerButton::Back,
                            pressed,
                            position: None,
                            mods: Mods::NONE,
                        };
                        rt.update(|s, tx| assert!(crate::wheel::anchor::event(s, &event, tx)));
                    }
                }
                key => rt.click(key),
            };
            let named = |rt: &Runtime<State>, key, label| {
                rt.elements().iter().any(|e| {
                    e.key.as_deref() == Some(key) && e.accessible_name.as_deref() == Some(label)
                })
            };
            press(&mut rt, Key::Function(11));
            assert_eq!(rt.take_full_screen_request(), Some(Set(true)));
            assert!(named(&rt, "song-back", "Back"));
            rt.set_full_screen(true);
            rt.set_viewport((1920., 1080.), 1.);
            rt.frame(0.1);
            assert!(named(&rt, "song-back", "Exit full screen"));
            if way == "Enter" {
                rt.update(|_, tx| tx.focus("song-back", true));
                rt.frame(0.);
            }
            back(&mut rt);
            rt.frame(0.01);
            assert_eq!(rt.take_full_screen_request(), Some(Set(false)), "{way}");
            // A second press on the old picture must not close the song.
            back(&mut rt);
            rt.frame(0.01);
            assert_eq!(rt.state.page, Page::Lyrics, "{way}");
            assert_eq!(rt.take_full_screen_request(), None);
            assert!(named(&rt, "song-back", "Exit full screen"));
            assert!(named(&rt, "bar-current", "Exit full screen"));
            rt.set_full_screen(false);
            rt.set_viewport((1100., 760.), 1.);
            rt.frame(0.1);
            assert!(named(&rt, "song-back", "Back"));
            if way == "Enter" {
                assert_eq!(rt.presented_focus_key(), Some("song-back"));
            }
            assert!(super::super::on_page(&rt.state), "{way}");
            assert_eq!(rt.take_full_screen_request(), None);
            back(&mut rt);
            rt.frame(0.01);
            assert_eq!(rt.state.page, Page::Home, "{way}");
            assert_eq!(rt.take_full_screen_request(), None);
        }
    }

    #[test]
    fn arrows_change_the_picture_and_leave_the_other_menu_items_in_reach() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = stage((1100., 760.));
        rt.click(TRIGGER);
        rt.update(|_, tx| tx.focus("lyrics-look-both", true));
        rt.frame(0.);
        press(&mut rt, Key::Right);
        assert!(karaoke(&rt.state));
        assert_eq!(rt.presented_focus_key(), Some("lyrics-look-alone"));
        press(&mut rt, Key::Down);
        assert_eq!(rt.presented_focus_key(), Some("lyrics-size-Small"));
        press(&mut rt, Key::Up);
        assert_eq!(rt.presented_focus_key(), Some("lyrics-look-alone"));
        press(&mut rt, Key::Up);
        assert_eq!(rt.presented_focus_key(), Some("now-menu"));
        press(&mut rt, Key::Down);
        assert_eq!(rt.presented_focus_key(), Some("lyrics-look-alone"));
        press(&mut rt, Key::End);
        assert_eq!(rt.presented_focus_key(), Some("now-menu"));
        press(&mut rt, Key::Home);
        assert_eq!(rt.presented_focus_key(), Some("lyrics-look-alone"));
    }

    #[test]
    fn escape_leaves_the_menu_the_strip_full_screen_the_words_and_then_the_page() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = stage((1100., 760.));
        press(&mut rt, Key::Function(11));
        assert_eq!(rt.take_full_screen_request(), Some(Set(true)));
        rt.click(TRIGGER);
        rt.click("lyrics-look-alone");
        assert!(karaoke(&rt.state) && immersive(&rt.state));
        rt.click("lyrics-timing-open");
        assert!(rt.find("lyrics-timing").is_some());
        rt.click(TRIGGER);
        // The open menu holds the controls.
        rt.frame(4.);
        assert!(rt.find("lyrics-settings").is_some() && rt.find("player-bar").is_some());
        press(&mut rt, Key::Escape);
        assert!(rt.find("lyrics-settings").is_none());
        assert_eq!(rt.presented_focus_key(), Some(TRIGGER));
        press(&mut rt, Key::Escape);
        assert!(!rt.state.lyrics.fit && immersive(&rt.state));
        assert_eq!(rt.take_full_screen_request(), None);
        press(&mut rt, Key::Escape);
        assert_eq!(rt.take_full_screen_request(), Some(Set(false)));
        assert!(karaoke(&rt.state));
        press(&mut rt, Key::Escape);
        assert!(!karaoke(&rt.state) && rt.state.page == Page::Lyrics);
        press(&mut rt, Key::Escape);
        assert!(!rt.state.page.is_stage());

        // The words lose their times: the cover comes back beside them.
        rt.update(|s, _| s.navigate(Page::Lyrics));
        rt.frame(0.);
        rt.frame(1.);
        rt.click(TRIGGER);
        rt.click("lyrics-look-alone");
        rt.update(|s, _| {
            let mut plain = crate::lyrics::Sheet::default();
            plain.plain.push("Untimed".into());
            crate::lyrics::install(s, plain.into(), true);
        });
        rt.frame(0.);
        assert!(!karaoke(&rt.state) && crate::lyrics::showing(&rt.state));
        press(&mut rt, Key::Escape);
        rt.frame(1.);

        // Up next has the place of the words here, so none lies over the button.
        // The tray ends full screen from outside.
        rt.click(FULL);
        rt.frame(0.01);
        assert_eq!(rt.take_full_screen_request(), Some(Set(true)));
        rt.state.desktop.hidden = true;
        rt.frame(0.01);
        assert_eq!(rt.take_full_screen_request(), Some(Set(false)));
    }

    /// Under 800 the button has no room, and the menu has it.
    #[test]
    fn a_narrow_window_goes_full_screen_from_the_menu() {
        let _scope = HeadlessScopeGuard::enter();
        for width in [480., 799.] {
            let mut rt = stage((width, 760.));
            rt.click(TRIGGER);
            rt.frame(1. / 60.);
            assert!(rt.find(FULL).is_some(), "{width}: no way in");
            rt.click(FULL);
            rt.frame(1. / 60.);
            assert_eq!(rt.take_full_screen_request(), Some(Set(true)), "{width}");
            press(&mut rt, Key::Escape);
            assert_eq!(rt.take_full_screen_request(), Some(Set(false)), "{width}");
            rt.frame(1. / 60.);
            assert_eq!(rt.presented_focus_key(), Some(TRIGGER), "{width}");
            assert!(rt.state.page == Page::Lyrics);
        }
    }

    #[test]
    fn idle_fades_the_controls_and_one_tap_only_wakes_them() {
        use featherplay_store::ReduceMotion;
        let _scope = HeadlessScopeGuard::enter();
        for motion in [ReduceMotion::Off, ReduceMotion::On] {
            let mut s = crate::probe::start("still-lyrics", true).unwrap();
            s.settings.reduce_motion = motion;
            s.lyrics.native_full.set(Some(false));
            crate::lyrics::motion::long_sheet(&mut s);
            let mut rt = crate::probe::mount(s, (1280., 800.));
            press(&mut rt, Key::Function(11));
            assert_eq!(rt.take_full_screen_request(), Some(Set(true)));
            rt.set_full_screen(true);
            rt.frame(2.94);
            const GROUP: [&str; 3] = ["song-back", "now-tools", "player-bar"];
            let ink = |rt: &Runtime<State>| {
                let all = rt.elements();
                GROUP.map(|key| {
                    all.iter()
                        .filter(|e| e.key.as_deref() == Some(key))
                        .map(|e| e.opacity * e.layer_opacity)
                        .sum::<f32>()
                })
            };
            assert_eq!(ink(&rt), [1.; 3]);
            let (x, y) = rt.find("player-bar").unwrap();
            for _ in 0..15 {
                rt.frame(1. / 120.);
                if !controls_visible(&rt.state) {
                    break;
                }
            }
            for waking in [false, true] {
                if waking {
                    let before = rt.state.position_ms;
                    rt.pointer_down(x, y);
                    rt.pointer_up(x, y);
                    rt.frame(0.);
                    assert_eq!(rt.state.position_ms, before);
                    assert!(controls_visible(&rt.state));
                } else {
                    assert!(rt.find("lyrics-reveal").is_some());
                    assert!(rt.find("player-bar").is_none());
                }
                let mut last = ink(&rt);
                let mut steps = [0; 3];
                for _ in 0..42 {
                    rt.frame(1. / 120.);
                    let now = ink(&rt);
                    for i in 0..3 {
                        let delta = if waking {
                            now[i] - last[i]
                        } else {
                            last[i] - now[i]
                        };
                        assert!(delta >= -0.001, "{GROUP:?} {last:?} to {now:?}");
                        steps[i] += usize::from(delta > 0.001 && now[i] > 0. && now[i] < 1.);
                    }
                    last = now;
                }
                assert!(steps.iter().all(|n| *n >= 4), "{waking} {steps:?} {last:?}");
                assert_eq!(last, [f32::from(waking); 3]);
            }
            // Reverse the exit while the old controls are still visible.
            rt.frame(2.59);
            for _ in 0..15 {
                rt.frame(1. / 120.);
                if !controls_visible(&rt.state) {
                    break;
                }
            }
            // The host gives fades a different duration under Reduce motion.
            for _ in 0..15 {
                rt.frame(1. / 120.);
                if ink(&rt)[0] <= 0.6 {
                    break;
                }
            }
            let before = ink(&rt);
            assert!(
                before.iter().all(|v| (0.05..0.95).contains(v)),
                "{before:?}"
            );
            crate::probe::tap(&mut rt, Key::Tab);
            rt.frame(0.);
            let turned = ink(&rt);
            assert_eq!(rt.presented_focus_key(), Some(FULL));
            for i in 0..3 {
                assert!(
                    (before[i] - turned[i]).abs() < 0.02,
                    "{before:?} to {turned:?}"
                );
            }
            for _ in 0..48 {
                rt.frame(1. / 120.);
                assert!(ink(&rt).iter().all(|&v| v <= 1.));
            }
            assert_eq!(ink(&rt), [1.; 3]);
        }
    }

    #[test]
    fn idle_hides_controls_and_pointer_or_tab_recovers_them() {
        let _scope = HeadlessScopeGuard::enter();
        // This test supplies its own player state. A late reply to the
        // live fixture's startup seek can otherwise pause the visualizer.
        let mut s = crate::probe::start("still-lyrics", true).unwrap();
        crate::lyrics::motion::long_sheet(&mut s);
        let mut rt = crate::probe::mount(s, (1280., 800.));
        rt.update(|s, _| {
            s.settings.bar_visualizer = featherplay_store::BarVisualizer::Blocks;
            s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
            let p = s.player.as_mut().unwrap();
            (p.playing, p.audible, p.loading, p.volume) = (true, true, false, 0.5);
        });
        rt.frame(0.01);
        rt.click(FULL);
        rt.take_full_screen_request();
        rt.frame(0.01);
        let foot = |rt: &Runtime<State>| rt.presented("bar-visualizer").map(|at| at.0);
        let place = foot(&rt);
        assert!(place.is_some());
        rt.frame(2.9);
        assert!(rt.find("player-bar").is_some());
        rt.frame(0.2);
        assert!(rt.find("player-bar").is_none() && rt.find(FULL).is_none());
        assert!(rt.find("song-back").is_none());
        // The visualizer keeps its place. The words alone have a wide one in the middle.
        assert_eq!(foot(&rt), place);
        rt.update(|s, _| s.lyrics.karaoke = true);
        rt.frame(0.01);
        let [x, _, wide, _] = foot(&rt).unwrap();
        assert!(wide > place.unwrap()[2] && (x + wide * 0.5 - 640.).abs() < 1.);
        rt.update(|s, _| s.lyrics.karaoke = false);
        rt.frame(0.01);
        assert_eq!(foot(&rt), place);
        // It sinks when nothing plays, and is gone.
        rt.update(|s, _| s.player.as_mut().unwrap().playing = false);
        rt.frame(0.01);
        assert_eq!(foot(&rt), place);
        for _ in 0..12 {
            rt.frame(1. / 30.);
        }
        assert_eq!(foot(&rt), None);
        rt.pointer_move(643., 400.);
        rt.frame(0.01);
        assert!(rt.find("song-back").is_some());
        rt.pointer_move(644., 400.);
        rt.frame(0.01);
        assert!(rt.find("player-bar").is_some());

        // The first tap wakes the controls and goes to no line.
        rt.frame(3.1);
        assert!(rt.find("lyrics-reveal").is_some());
        let position = rt.state.position_ms;
        rt.pointer_down(640., 400.);
        rt.pointer_up(640., 400.);
        rt.frame(0.01);
        assert!(rt.find(TRIGGER).is_some());
        assert_eq!(rt.state.position_ms, position);

        rt.frame(3.1);
        assert!(rt.find("player-bar").is_none());
        press(&mut rt, Key::Tab);
        rt.frame(3.1);
        assert!(rt.find("player-bar").is_some());
        assert_eq!(rt.presented_focus_key(), Some(FULL));
    }
}
