//! Main-window input through Rune, recording requests before the offline filter.
use featherplay_controller::controller::{
    AccountAction, Action, Change, Speaker, SpeakerAction, SpeakerOutput, SpeakersState, UiEvent,
};
use featherplay_core::model::RepeatMode;
use featherplay_store::ReduceMotion;
use rune::{Key, KeyEvent, Mods, Runtime, tooling::HeadlessScopeGuard};

use super::interactions::press;
use crate::{Page, State};

fn window(page: &str) -> Runtime<State> {
    let s = super::start(page, true).unwrap();
    super::mount(s, (1440., 1080.))
}

fn actions(rt: &mut Runtime<State>, run: impl FnOnce(&mut Runtime<State>)) -> Vec<Action> {
    let mut received = rt.state.transport.capture_actions();
    run(rt);
    rt.state.transport.restore_actions();
    // A visible list may settle while the keys are pressed.
    std::iter::from_fn(|| received.try_recv().ok())
        .filter(|action| !matches!(action, Action::Prepare(_)))
        .collect()
}

fn command(c: char) -> KeyEvent {
    KeyEvent {
        key: Key::Command(c),
        mods: Mods::CMD,
    }
}

#[cfg(any(windows, target_os = "linux"))]
mod native {
    use super::*;
    use crate::probe::{reduced, start};
    use rune_window::event::ElementState;
    use rune_window::keyboard::{
        Key as Logical, KeyCode, KeyEvent as NativeKey, KeyLocation, ModifiersState as Held,
        PhysicalKey,
    };

    // Keep the layout's base key, shifted character and physical code separate.
    // A Ctrl chord may generate no WM_CHAR at all. Route it as the host does.
    fn chord(rt: &mut Runtime<State>, held: Held, code: KeyCode, base: &str, typed: &str) {
        for state in [ElementState::Pressed, ElementState::Released] {
            let event = NativeKey {
                physical_key: PhysicalKey::Code(code),
                logical_key: Logical::Character(typed.into()),
                key_without_modifiers: Logical::Character(base.into()),
                location: KeyLocation::Standard,
                state,
                repeat: false,
                text: None,
                text_with_all_modifiers: None,
            };
            let (core, mut app) = rt.split_mut();
            rune_host::input::host_events::keyboard(core, &mut app, &event, held, None, false);
        }
        rt.frame(1. / 60.);
    }

    #[test]
    fn recorder_keeps_keypad_and_number_row_separate() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = start("settings/Keyboard", true).unwrap();
        s.preferences.wayland = Some(false);
        s.settings.hotkeys = Some(featherplay_store::Hotkeys {
            play_pause: "Ctrl+Alt+Space".into(),
            next: "Ctrl+Alt+Right".into(),
            previous: "Ctrl+1".into(),
        });
        let mut rt = reduced(s, (1280., 800.));
        rt.update(|_, tx| tx.focus("pref-Next", true));
        rt.frame(0.5);
        press(&mut rt, Key::Enter);
        chord(&mut rt, Held::CONTROL, KeyCode::Digit1, "1", "1");
        assert_eq!(
            rt.state.settings.hotkeys.as_ref().unwrap().next,
            "Ctrl+Alt+Right"
        );
        chord(&mut rt, Held::CONTROL, KeyCode::Numpad1, "1", "1");
        let keys = rt.state.settings.hotkeys.as_ref().unwrap();
        assert_eq!(keys.next, "Ctrl+Numpad1");
        assert_eq!(keys.previous, "Ctrl+1");
        rt.click("preferences-tab-0");
        rt.frame(0.5);
        rt.click("preferences-tab-7");
        rt.frame(0.5);
        // The key caps share one text run, including the modifier.
        let all = rt.elements();
        for (button, binding) in [("pref-Next", "Ctrl+Numpad1"), ("pref-Previous", "Ctrl+1")] {
            let key = all
                .iter()
                .find(|e| {
                    !e.exiting
                        && e.path.split('/').any(|p| p == button)
                        && e.text.as_deref() == Some(binding)
                })
                .unwrap_or_else(|| panic!("no {binding} on {button}"));
            assert!(!key.text_cut && key.opacity > 0., "{binding}");
            assert_eq!(key.visible, key.rect, "{binding}");
        }
    }

    #[test]
    fn uk_zoom_keys_go_through_the_window_mapper() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = reduced(start("still-home", true).unwrap(), (1100., 800.));
        let keys = Held::CONTROL | Held::SHIFT;
        chord(&mut rt, keys, KeyCode::Equal, "=", "+");
        assert_eq!(rt.state.settings.zoom, 110);
        rt.click("home-now-more");
        assert!(crate::menus::song_open(&rt.state));
        chord(&mut rt, keys, KeyCode::Digit0, "0", ")");
        assert_eq!(rt.state.settings.zoom, 100);
        assert!(!crate::menus::song_open(&rt.state));
        chord(&mut rt, keys, KeyCode::Minus, "-", "_");
        assert_eq!(rt.state.settings.zoom, 90);
    }

    #[test]
    #[cfg(windows)]
    fn windows_can_reset_zoom_in_settings_when_zero_is_reserved() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = window("settings");
        press(&mut rt, command('f'));
        press(&mut rt, Key::Text("zoom".into()));
        assert_eq!(rt.presented_focus_key(), Some("preferences-search"));
        let keys = Held::CONTROL | Held::SHIFT;
        chord(&mut rt, keys, KeyCode::Equal, "=", "+");
        assert_eq!(rt.state.settings.zoom, 110);
        let sent = actions(&mut rt, |rt| chord(rt, keys, KeyCode::KeyR, "r", "R"));
        assert_eq!(rt.state.settings.zoom, 100);
        assert!(matches!(
            sent.as_slice(),
            [Action::Account(AccountAction::Set(Change::Zoom(100)))]
        ));
    }

    #[test]
    fn window_mapper_keeps_zoom_independent_of_shifted_symbols() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = reduced(start("still-home", true).unwrap(), (1100., 800.));
        let keys = Held::CONTROL | Held::SHIFT;
        // German and Italian type an asterisk above plus, and = above 0.
        chord(&mut rt, keys, KeyCode::BracketRight, "+", "*");
        assert_eq!(rt.state.settings.zoom, 110);
        chord(&mut rt, keys, KeyCode::Digit9, "9", ")");
        assert_eq!(rt.state.settings.zoom, 110, "Shift+9 is not Shift+0");
        rt.click("home-now-more");
        assert!(crate::menus::song_open(&rt.state));
        chord(&mut rt, keys, KeyCode::Digit0, "0", "=");
        assert_eq!(rt.state.settings.zoom, 100);
        assert!(!crate::menus::song_open(&rt.state));
        rt.click("more");
        rt.click("more-play-on");
        assert!(rt.find("play-local").is_some());
        chord(&mut rt, keys, KeyCode::BracketRight, "+", "*");
        assert_eq!(rt.state.settings.zoom, 110);
        assert!(rt.find("bar-popup").is_none());
        for (code, base, typed, zoom) in [
            (KeyCode::Slash, "-", "_", 100),
            // French has minus on 6 and needs Shift for the number row.
            (KeyCode::Digit6, "-", "6", 90),
            (KeyCode::Digit0, "à", "0", 100),
        ] {
            chord(&mut rt, keys, code, base, typed);
            assert_eq!(rt.state.settings.zoom, zoom, "{code:?}");
        }
    }

    #[test]
    fn unshifted_size_keys_still_belong_to_visible_lyrics() {
        use featherplay_store::LyricsSize::{Large, Medium, Small};
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = window("still-lyrics");
        for (code, key, size) in [
            (KeyCode::BracketRight, "+", Large),
            (KeyCode::Slash, "-", Medium),
            (KeyCode::Digit6, "-", Small),
            (KeyCode::Digit0, "à", Medium),
        ] {
            chord(&mut rt, Held::CONTROL, code, key, key);
            assert_eq!(rt.state.settings.lyrics_size, size, "{code:?}");
            assert_eq!(rt.state.settings.zoom, 100);
        }
    }

    #[test]
    fn shifted_letter_and_slash_reach_their_own_shortcuts() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = reduced(start("still-home", true).unwrap(), (1100., 800.));
        let keys = Held::CONTROL | Held::SHIFT;
        let sent = actions(&mut rt, |rt| chord(rt, keys, KeyCode::KeyL, "l", "L"));
        assert!(matches!(
            sent.as_slice(),
            [Action::Account(AccountAction::Set(Change::DesktopLyrics(d)))] if d.on
        ));
        chord(&mut rt, keys, KeyCode::Digit7, "7", "/");
        assert!(rt.find("shortcut-list").is_some());
        chord(&mut rt, keys, KeyCode::Minus, "'", "?");
        assert!(rt.find("shortcut-list").is_none());
        assert_eq!(rt.state.settings.zoom, 100);
    }

    #[test]
    fn settings_sections_follow_the_number_row_on_azerty() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = reduced(start("still-settings", true).unwrap(), (1280., 800.));
        for (code, symbol, tab) in [
            (KeyCode::Digit2, "é", "preferences-tab-1"),
            (KeyCode::Digit6, "-", "preferences-tab-5"),
            (KeyCode::Digit0, "à", "preferences-tab-9"),
            (KeyCode::Minus, ")", "preferences-tab-10"),
            (KeyCode::Digit1, "&", "preferences-tab-0"),
            // Italian and German have a separate minus key.
            (KeyCode::Slash, "-", "preferences-tab-10"),
        ] {
            chord(&mut rt, Held::ALT, code, symbol, symbol);
            assert_eq!(rt.presented_focus_key(), Some(tab), "{code:?}");
        }
    }
}

#[test]
fn zoom_closes_the_song_menu_and_play_on_and_stops_discovery() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = super::start("still-home", true).unwrap();
    s.settings.find_speakers = true;
    let mut rt = super::reduced(s, (1100., 800.));
    let zoom = |rt: &mut Runtime<State>, key| {
        press(
            rt,
            KeyEvent {
                key: Key::Command(key),
                mods: Mods::CMD | Mods::SHIFT,
            },
        );
    };
    rt.click("home-now-more");
    assert!(crate::menus::song_open(&rt.state));
    let sent = actions(&mut rt, |rt| zoom(rt, '='));
    assert!(matches!(
        sent.as_slice(),
        [Action::Account(AccountAction::Set(Change::Zoom(110)))]
    ));
    assert_eq!(rt.state.settings.zoom, 110);
    assert!(rt.find("actions-panel").is_none());
    assert_eq!(rt.presented_focus_key(), Some("home-now-more"));

    rt.click("more");
    let sent = actions(&mut rt, |rt| {
        rt.click("more-play-on");
        assert!(rt.find("play-local").is_some());
        zoom(rt, '0');
    });
    assert_eq!(rt.state.settings.zoom, 100);
    assert!(
        matches!(
            sent.as_slice(),
            [
                Action::Speakers(SpeakerAction::StartDiscovery),
                Action::Account(AccountAction::Set(Change::Zoom(100))),
                Action::Speakers(SpeakerAction::StopDiscovery),
            ]
        ),
        "{sent:?}"
    );
    assert!(rt.find("bar-popup").is_none());
    assert_eq!(rt.presented_focus_key(), Some("more"));
}

#[test]
fn play_on_respects_discovery_and_distinguishes_speakers_with_the_same_name() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = super::start("still-home", true).unwrap();
    s.settings.find_speakers = false;
    let kitchen = |id: &str| Speaker {
        id: id.into(),
        name: "Kitchen".into(),
    };
    s.event(UiEvent::Speakers(SpeakersState {
        searching: false,
        speakers: vec![kitchen("uuid:one"), kitchen("uuid:two")],
        output: SpeakerOutput::Playing {
            id: "uuid:two".into(),
            name: "Kitchen".into(),
            volume: None,
        },
    }));
    let mut rt = super::reduced(s, (1440., 1080.));
    // The word is back once the message of the change has gone.
    assert!(rt.state.said().unwrap().contains("Kitchen"));
    rt.update(|s, _| s.dismiss_notice());
    rt.frame(0.);
    let label = rt.state.tr("Play on");
    let word = "On Kitchen";
    assert!(rt.find_by_role_in("player-bar", "button", word).is_ok());
    rt.focus_by_role_in("player-bar", "button", word);
    let sent = actions(&mut rt, |rt| press(rt, Key::Enter));
    assert!(sent.is_empty(), "{sent:?}");
    assert!(rt.find_by_role("dialog", &label).is_ok());
    assert!(rt.find_all_by_role("menuitemradio", "Kitchen").is_empty());
    press(&mut rt, Key::Escape);
    assert!(rt.find("bar-popup").is_none());
    assert_eq!(rt.presented_focus_key(), Some("word-out"));

    rt.state.settings.find_speakers = true;
    let sent = actions(&mut rt, |rt| {
        press(rt, Key::Enter);
        assert_eq!(rt.find_all_by_role("menuitemradio", "Kitchen").len(), 2);
        rt.click("play-speaker-uuid:two");
    });
    assert!(
        matches!(
            sent.as_slice(),
            [
                Action::Speakers(SpeakerAction::StartDiscovery),
                Action::Speakers(SpeakerAction::StopDiscovery),
            ]
        ),
        "reconnected to the current output: {sent:?}"
    );
    assert!(rt.find("bar-popup").is_none());
    let sent = actions(&mut rt, |rt| {
        rt.click("word-out");
        rt.click("play-speaker-uuid:one");
    });
    let [
        Action::Speakers(SpeakerAction::StartDiscovery),
        Action::Speakers(SpeakerAction::Connect(id)),
        Action::Speakers(SpeakerAction::StopDiscovery),
    ] = sent.as_slice()
    else {
        panic!("expected exactly one speaker pick between opening and closing: {sent:?}");
    };
    assert_eq!(id, "uuid:one");
    assert!(rt.find("bar-popup").is_none());
}

#[test]
fn long_speaker_list_scrolls_above_the_bar_without_moving_home() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = super::start("still-home", true).unwrap();
    s.settings.find_speakers = true;
    s.event(UiEvent::Speakers(SpeakersState {
        searching: false,
        speakers: (0..12)
            .map(|i| Speaker {
                id: format!("uuid:{i}"),
                name: format!("Room {i}"),
            })
            .collect(),
        output: SpeakerOutput::ThisPc,
    }));
    let mut rt = super::reduced(s, (480., 600.));
    rt.click("more");
    rt.click("more-play-on");
    rt.frame(0.);
    let [_, top, _, height] = rt.presented("bar-popup").unwrap().0;
    let bar = rt.presented("player-bar").unwrap().0;
    assert!(top >= 0. && top + height <= bar[1]);
    let feed = rt.scroll_offset_f64("home-feed").unwrap().1;
    let (x, y) = rt.find("bar-popup-content").unwrap();
    rt.wheel_event(
        rune::WheelEvent::new(0., -60.)
            .notch(true)
            .ticks(Some(-1.))
            .at(x, y),
    );
    rt.frame(0.);
    assert!(rt.find("bar-popup").is_some());
    assert!(rt.scroll_offset_f64("bar-popup-content").unwrap().1 > 0.);
    assert_eq!(rt.scroll_offset_f64("home-feed").unwrap().1, feed);
}

#[test]
fn idle_shortcuts_navigate_and_toggle_the_mini_player_without_starting_playback() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window("home");
    assert!(rt.state.current().is_none());
    let sent = actions(&mut rt, |rt| {
        press(rt, Key::Text(" ".into()));
        press(rt, command('s'));
        press(rt, command('r'));
        rt.click("settings");
        assert_eq!(rt.state.page, Page::Settings);
        for (key, page) in [(Key::Left, Page::Home), (Key::Right, Page::Settings)] {
            press(
                rt,
                KeyEvent {
                    key,
                    mods: Mods::ALT,
                },
            );
            assert_eq!(rt.state.page, page);
        }
        press(rt, command('m'));
        assert!(crate::mini::is_open(&rt.state));
        press(rt, command('m'));
        assert!(!crate::mini::is_open(&rt.state));
    });
    assert!(
        !sent.iter().any(|a| matches!(
            a,
            Action::Toggle | Action::Play { .. } | Action::SetRepeat(_) | Action::SetShuffle(_)
        )),
        "{sent:?}"
    );
    press(&mut rt, command('q'));
    assert_eq!(rt.state.quit, cfg!(target_os = "linux"));
}

#[test]
fn playback_changes_leave_the_close_targets_in_place() {
    let _scope = HeadlessScopeGuard::enter();
    let mut state = super::start("still-home", true).unwrap();
    state.settings.language = "pt-BR".into();
    crate::i18n::Language::new(&state.settings);
    state.settings.zoom = 200;
    let mut rt = super::reduced(state, (960., 600.));
    rt.update(|s, _| {
        s.player.as_mut().unwrap().audible = true;
        s.ask_close();
    });
    let targets = |rt: &mut Runtime<State>| {
        rt.frame(0.);
        ["confirm-quit", "quit", "hide", "remember-close"].map(|key| rt.presented(key).unwrap().0)
    };
    let labels = |rt: &Runtime<State>| {
        let tree = rt.accessibility_tree();
        ["confirm-quit", "quit", "hide"].map(|key| {
            let node = tree
                .nodes
                .iter()
                .find(|(_, n)| n.author_id() == Some(key))
                .unwrap();
            node.1
                .label()
                .filter(|name| !name.is_empty())
                .unwrap()
                .to_owned()
        })
    };
    let playing = targets(&mut rt);
    let [_, y, _, h] = rt.presented("confirm-quit-says").unwrap().0;
    for e in rt
        .elements()
        .iter()
        .filter(|e| e.path.contains("confirm-quit-says/"))
    {
        assert!(e.rect[1] + e.rect[3] <= y + h + 0.5, "hidden: {}", e.path);
    }
    let heard = labels(&rt);
    rt.update(|s, _| {
        let song = s.player.as_mut().unwrap().current.as_mut().unwrap();
        song.title = "A song ".repeat(100);
        song.thumbnail = None;
        song.id.0.clear();
    });
    assert_eq!(playing, targets(&mut rt));
    rt.update(|s, _| s.player.as_mut().unwrap().playing = false);
    assert_eq!(playing, targets(&mut rt));
    assert_eq!(labels(&rt), heard);
    press(&mut rt, Key::Escape);
    rt.update(|s, _| s.ask_close());
    let paused = targets(&mut rt);
    let idle = labels(&rt);
    assert_ne!(heard[0], idle[0]);
    assert_ne!(heard[2], idle[2]);
    rt.update(|s, _| s.player.as_mut().unwrap().current = None);
    assert_eq!(paused, targets(&mut rt));
    assert_eq!(labels(&rt), idle);
    rt.update(|s, _| s.desktop.has_tray = false);
    rt.frame(0.);
    assert!(rt.find("hide").is_none() && rt.find("quit").is_some());
}

#[test]
fn the_close_question_fits_above_the_answers_at_high_zoom() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = super::start("still-home", true).unwrap();
    s.settings.language = "pt-BR".into();
    crate::i18n::Language::new(&s.settings);
    s.settings.zoom = 150;
    let mut rt = super::reduced(s, (480., 600.));
    rt.update(|s, _| s.ask_close());
    for tray in [true, false] {
        rt.update(|s, _| s.desktop.has_tray = tray);
        rt.frame(0.);
        rt.frame(0.25);
        let [_, y, _, h] = rt.presented("confirm-quit-says").unwrap().0;
        let elements = rt.elements();
        let title = elements
            .iter()
            .find(|e| !e.exiting && e.path.contains("close-heading") && e.text.is_some())
            .unwrap();
        assert!(!title.text_cut, "{:?}", title.text);
        assert!(title.rect[1] >= y + 3.5 && title.rect[1] + title.rect[3] <= y + h + 0.5);
        let [_, quit, _, high] = rt.presented("quit").unwrap().0;
        if tray {
            let [_, hide, _, tall] = rt.presented("hide").unwrap().0;
            assert!(hide + tall <= quit);
        }
        let [_, switch, _, hit] = rt.presented("remember-close").unwrap().0;
        let [_, panel, _, total] = rt.presented("confirm-quit").unwrap().0;
        assert!(quit + high <= switch && switch + hit <= panel + total);
        assert!(
            !elements
                .iter()
                .any(|e| e.path.contains("confirm-quit/") && e.text_cut)
        );
    }
}

#[test]
fn the_close_question_keeps_the_artist_and_both_answers_in_view() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = super::start("still-home", true).unwrap();
    s.settings.language = "pt-BR".into();
    crate::i18n::Language::new(&s.settings);
    let mut rt = super::reduced(s, (480., 600.));
    rt.update(|s, _| {
        let player = s.player.as_mut().unwrap();
        player.audible = true;
        player.current.as_mut().unwrap().title = "A song ".repeat(100);
        s.ask_close();
    });
    rt.frame(0.);
    let track = rt.state.close_song.as_ref().unwrap();
    let artist = crate::controls::artists(track);
    let elements = rt.elements();
    let line = |text: &str| {
        elements
            .iter()
            .find(|e| e.path.contains("confirm-quit-says/") && e.text.as_deref() == Some(text))
            .unwrap()
    };
    let title = line(&track.display_title());
    let by = line(&artist);
    assert!(title.text_cut && !by.text_cut);
    assert!(title.rect[1] + title.rect[3] <= by.rect[1] + 0.5);
    let [[edge, switch, hit, _], [x, y, w, h], [right, top, wide, _]] =
        ["remember-close", "quit", "hide"].map(|key| rt.presented(key).unwrap().0);
    assert!(y + h <= switch && y == top && wide > w);
    let reach = crate::ui::parts::dialog::APART;
    assert!((x - edge - reach).abs() < 0.5);
    assert!((edge + hit - reach - (right + wide)).abs() < 0.5);
    assert!(
        !elements
            .iter()
            .any(|e| e.path.contains("confirm-quit/") && e.text_cut && e.rect[1] >= y)
    );
}

#[test]
fn dismissing_the_close_question_keeps_the_window_and_saves_nothing() {
    use featherplay_store::CloseAction;
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = super::reduced(super::start("still-home", true).unwrap(), (1100., 760.));
    rt.state.settings.close_action = CloseAction::Ask;
    let sent = actions(&mut rt, |rt| {
        for outside in [false, true] {
            assert!(matches!(rt.request_close(), rune::CloseResponse::Defer));
            rt.frame(0.);
            assert!(rt.state.remember_close);
            let check_switch = |rt: &Runtime<State>, value: &str, note: &str| {
                let tree = rt.accessibility_tree();
                let (_, switch) = tree
                    .nodes
                    .iter()
                    .find(|(_, n)| n.author_id() == Some("remember-close"))
                    .unwrap();
                let name = rt.state.tr("Remember my choice");
                assert_eq!(switch.label(), Some(name.as_str()));
                assert_eq!(format!("{:?}", switch.role()), "Switch");
                assert_eq!(format!("{:?}", switch.toggled()), value);
                assert_eq!(switch.description(), Some(note));
                assert!(
                    !rt.elements()
                        .iter()
                        .any(|e| e.text.as_deref() == Some(note))
                );
            };
            check_switch(
                rt,
                "Some(True)",
                &rt.state
                    .tr("You can change this later in Settings > General."),
            );
            if outside {
                rt.pointer_down(4., 150.);
                rt.pointer_up(4., 150.);
            } else {
                rt.click("remember-close");
                assert!(!rt.state.remember_close);
                rt.frame(0.);
                check_switch(
                    rt,
                    "Some(False)",
                    &rt.state.tr("featherplay will ask again next time."),
                );
                press(rt, Key::Escape);
            }
            rt.frame(0.);
            assert!(!rt.state.confirm_close && !rt.state.quit && !rt.state.desktop.hidden);
            assert_eq!(rt.state.settings.close_action, CloseAction::Ask);
        }
        rt.state.desktop.has_tray = false;
        assert!(matches!(rt.request_close(), rune::CloseResponse::Close));
        assert!(!rt.state.confirm_close);
    });
    assert!(!sent.iter().any(|a| matches!(
        a,
        Action::Account(AccountAction::Set(Change::CloseAction(_)))
    )));
}

#[test]
fn losing_the_tray_does_not_turn_hide_into_quit() {
    use featherplay_store::CloseAction;
    let _scope = HeadlessScopeGuard::enter();
    for ring in [false, true] {
        let mut rt = window("still-home");
        rt.state.settings.close_action = CloseAction::Ask;
        let sent = actions(&mut rt, |rt| {
            assert!(matches!(rt.request_close(), rune::CloseResponse::Defer));
            rt.frame(0.);
            rt.update(|_, tx| tx.focus("hide", ring));
            rt.frame(0.1);
            assert_eq!(rt.presented_focus_key(), Some("hide"));

            rt.state.post().send(|s| s.desktop.has_tray = false);
            rt.frame(0.1);
            assert!(rt.find("hide").is_none());
            press(rt, Key::Enter);
            assert!(rt.state.confirm_close && !rt.state.quit);
            assert_eq!(rt.presented_focus_key(), Some("close-heading"));
            assert!(rt.state.remember_close);
            assert_eq!(rt.state.settings.close_action, CloseAction::Ask);
            press(rt, Key::Tab);
            assert_eq!(rt.presented_focus_key(), Some("remember-close"));
            press(rt, Key::Tab);
            assert_eq!(rt.presented_focus_key(), Some("quit"));
            press(rt, Key::Escape);
            assert!(!rt.state.confirm_close && !rt.state.quit);
        });
        assert!(!sent.iter().any(|a| matches!(
            a,
            Action::Account(AccountAction::Set(Change::CloseAction(_)))
        )));
    }
}

#[test]
fn a_returning_tray_does_not_move_the_focus_to_quit() {
    use featherplay_store::CloseAction;
    let _scope = HeadlessScopeGuard::enter();
    let mut s = super::start("still-home", true).unwrap();
    s.settings.close_action = CloseAction::Ask;
    s.desktop.has_tray = true;
    let player = s.player.as_mut().unwrap();
    (player.playing, player.audible, player.current) = (false, false, None);
    // Too narrow for the logo, so the words are all there is beside it.
    let mut rt = super::reduced(s, (320., 480.));
    assert!(matches!(rt.request_close(), rune::CloseResponse::Defer));
    for tray in [true, false, true] {
        rt.update(move |s, _| s.desktop.has_tray = tray);
        rt.frame(0.1);
        rt.frame(0.1);
    }
    assert_eq!(rt.presented_focus_key(), Some("close-heading"));
    press(&mut rt, Key::Enter);
    assert!(rt.state.confirm_close && !rt.state.quit);
}

#[test]
fn closing_remembers_only_the_checked_choice_and_asks_again_after_cancel() {
    use featherplay_store::CloseAction;
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window("home");
    let ask = |rt: &mut Runtime<State>| {
        assert!(matches!(rt.request_close(), rune::CloseResponse::Defer));
        rt.frame(0.);
        assert!(rt.find("remember-close").is_some());
    };
    // The question leaves first.
    let hides = |rt: &mut Runtime<State>| {
        assert!((0..12).any(|_| {
            rt.frame(1. / 60.);
            rt.state.desktop.hidden
        }));
        assert!(!rt.state.quit);
    };
    rt.state.settings.close_action = CloseAction::Ask;
    let sent = actions(&mut rt, |rt| {
        ask(rt);
        press(rt, Key::Escape);
        assert!(rt.find("confirm-quit").is_none());
        ask(rt);
        press(rt, Key::Tab);
        press(rt, Key::Text(" ".into()));
        rt.click("hide");
        hides(rt);
        assert_eq!(rt.state.settings.close_action, CloseAction::Ask);
        rt.state.desktop.hidden = false;
        ask(rt);
        // The first focus is where the music goes on.
        press(rt, Key::Enter);
        hides(rt);
        assert_eq!(rt.state.settings.close_action, CloseAction::Tray);
        rt.state.desktop.hidden = false;
        rt.state.settings.close_action = CloseAction::Ask;
        ask(rt);
        press(rt, Key::Tab);
        press(rt, Key::Tab);
        press(rt, Key::Enter);
        assert!(rt.state.quit);
    });
    let choices: Vec<_> = sent
        .iter()
        .filter_map(|a| match a {
            Action::Account(AccountAction::Set(Change::CloseAction(v))) => Some(*v),
            _ => None,
        })
        .collect();
    assert_eq!(choices, [CloseAction::Tray, CloseAction::Quit]);
}

#[test]
fn mouse_navigation_consumes_both_edges_but_only_moves_on_release() {
    use rune::{PointerButton, WindowEvent};
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window("home");
    rt.click("settings");
    for (button, page) in [
        (PointerButton::Back, Page::Home),
        (PointerButton::Forward, Page::Settings),
    ] {
        let start = rt.state.page;
        for pressed in [true, false] {
            let event = WindowEvent::PointerButton {
                button,
                pressed,
                position: None,
                mods: Mods::default(),
            };
            rt.update(|s, tx| assert!(crate::wheel::anchor::event(s, &event, tx)));
            rt.frame(0.);
            assert_eq!(rt.state.page, if pressed { start } else { page });
        }
    }
}

#[test]
fn window_shortcuts_ignore_extra_modifiers_and_auto_repeat() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window("home");
    let extra = if cfg!(target_os = "macos") {
        Mods::CTRL
    } else {
        Mods::LOGO
    };
    for modifier in [Mods::ALT, Mods::SHIFT, extra] {
        for key in ['q', 'm', 'k', 'f'] {
            let mut chord = command(key);
            chord.mods |= modifier;
            press(&mut rt, chord);
            assert!(!rt.state.quit, "quit with {modifier:?}");
            assert!(!crate::mini::is_open(&rt.state), "opened with {modifier:?}");
            assert_ne!(rt.presented_focus_key(), Some("search"), "{modifier:?}");
        }
        if modifier != Mods::SHIFT {
            for key in ['/', 'l'] {
                let mut chord = command(key);
                chord.mods |= modifier;
                press(&mut rt, chord);
                assert!(rt.find("shortcut-list").is_none());
                assert_eq!(rt.state.page, Page::Home);
            }
        }
    }
    rt.repeat_key(command('q'));
    rt.key(command('m'));
    rt.repeat_key(command('m'));
    rt.key_up(command('m'));
    rt.frame(0.);
    assert!(!rt.state.quit);
    assert!(crate::mini::is_open(&rt.state));
    press(&mut rt, command('m'));
    assert!(!crate::mini::is_open(&rt.state));
}

#[test]
fn window_shortcuts_list_includes_sizing_playlist_and_escape_keys_at_maximum_zoom() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = super::start("home", true).unwrap();
    s.settings.zoom = 150;
    let mut rt = super::reduced(s, (720., 600.));
    press(&mut rt, command('/'));
    let elements = rt.elements();
    for binding in [
        "Ctrl+= / + / - / 0",
        &rt.state.tr("Ctrl+Shift+Plus / Minus"),
        "Ctrl+Shift+0",
        #[cfg(windows)]
        "Ctrl+Shift+R",
        "Ctrl+A",
        "Alt+↑ / ↓",
        "Alt+Home / End",
        &rt.state.tr("Esc"),
    ] {
        assert!(
            elements.iter().any(|e| e.path.contains("/shortcut-list/")
                && e.text.as_deref() == Some(binding)
                && !e.text_cut),
            "missing or clipped {binding}"
        );
    }
    let (x, y) = rt.find("shortcut-list").unwrap();
    rt.wheel_event(rune::WheelEvent::new(0., -600.).at(x, y));
    rt.frame(0.);
    assert!(rt.scroll_offset_f64("shortcut-list").unwrap().1 > 0.);
}

/// The keys that work in other apps, as they are set and only while they are on.
#[test]
fn the_shortcuts_list_has_the_keys_of_other_apps_as_they_are_set() {
    use featherplay_store::Hotkeys;

    let _scope = HeadlessScopeGuard::enter();
    let own = Hotkeys {
        play_pause: "Ctrl+Alt+Y".into(),
        next: "control+alt+ArrowRight".into(),
        previous: "Ctrl+Alt+J".into(),
    };
    let off = "Global hotkeys are off. Turn them on in Settings > Keyboard.";
    let quick = "Ctrl+Alt+U";
    let shown = |wayland, hotkeys: Option<Hotkeys>, search| {
        let mut rt = window("still-home");
        rt.state.preferences.wayland = Some(wayland);
        rt.state.settings.hotkeys = hotkeys;
        rt.state.settings.quick_search = search;
        rt.state.settings.quick_search_key = quick.into();
        press(&mut rt, command('/'));
        rt.update(|_, tx| tx.scroll_to_bottom_instant("shortcut-list"));
        rt.frame(1.);
        let texts = rt.elements().into_iter().filter_map(|e| e.text);
        texts.collect::<Vec<_>>()
    };
    let bound = ["Ctrl+Alt+Y", "Ctrl+Alt+→", "Ctrl+Alt+J"];
    for (wayland, keys, search, theirs, hint) in [
        (false, Some(own.clone()), true, true, false),
        (false, None, false, false, true),
        (true, Some(own), true, false, false),
    ] {
        let texts = shown(wayland, keys, search);
        let has = |text: &str| texts.iter().any(|t| t == text);
        assert!(has("Media keys"));
        for key in bound {
            assert_eq!(has(key), theirs, "{key}");
        }
        assert_eq!(has(quick), search && !wayland);
        assert_eq!(has(off), hint);
    }
}

#[test]
fn desktop_lyrics_shortcut_matches_help_and_only_toggles_once() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window("home");
    let key = KeyEvent {
        key: Key::Command('l'),
        mods: Mods::CMD | Mods::SHIFT,
    };
    let sent = actions(&mut rt, |rt| {
        let mut alt = key.clone();
        alt.mods.alt = true;
        press(rt, alt);
        rt.key(key.clone());
        rt.repeat_key(key.clone());
        rt.key_up(key.clone());
        rt.frame(0.);
    });
    assert!(
        matches!(sent.as_slice(),
            [Action::Account(AccountAction::Set(Change::DesktopLyrics(d)))] if d.on && d.hinted
        ),
        "{sent:?}"
    );
    assert_eq!(rt.state.page, Page::Home);
    for offered in [true, false] {
        rt.state.settings.lyrics = offered;
        press(&mut rt, command('/'));
        let elements = rt.elements();
        for binding in ["Ctrl+Shift+L", "Ctrl+L", "Ctrl+= / + / - / 0"] {
            let listed = elements.iter().any(|e| e.text.as_deref() == Some(binding));
            assert_eq!(listed, offered, "{binding}");
        }
        press(&mut rt, Key::Escape);
    }
    let sent = actions(&mut rt, |rt| press(rt, key));
    assert!(sent.is_empty(), "{sent:?}");
    assert!(rt.state.settings.desktop_lyrics.on);
}

#[test]
fn sidebar_key_ignores_repeats_and_never_changes_the_setting_behind_now_playing() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window("still-home");
    let sent = actions(&mut rt, |rt| {
        let mut alt = command('b');
        alt.mods.alt = true;
        press(rt, alt);
        rt.key(command('b'));
        rt.repeat_key(command('b'));
        rt.key_up(command('b'));
        rt.frame(0.);
        rt.update(|s, _| s.navigate(Page::NowPlaying));
        rt.frame(0.);
        press(rt, command('b'));
    });
    assert!(
        matches!(
            sent.as_slice(),
            [Action::Account(AccountAction::Set(
                Change::SidebarCollapsed(true)
            ))]
        ),
        "{sent:?}"
    );
    assert!(rt.state.settings.sidebar_collapsed);
}

#[test]
fn search_focus_uses_the_settings_field_after_leaving_now_playing_and_on_quick_search() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window("still-settings");
    rt.update(|s, _| s.navigate(Page::NowPlaying));
    rt.frame(0.);
    press(&mut rt, command('k'));
    assert_eq!(rt.state.page, Page::Settings);
    assert_eq!(rt.presented_focus_key(), Some("preferences-search"));
    press(&mut rt, Key::Escape);
    assert_ne!(rt.presented_focus_key(), Some("preferences-search"));
    rt.state.focus_search = true;
    rt.frame(1. / 60.);
    assert_eq!(rt.presented_focus_key(), Some("preferences-search"));
}

/// Find belongs to the page only while that is what the person sees. A sheet
/// over it closes first.
#[test]
fn find_reaches_the_page_but_never_one_under_the_song() {
    let _scope = HeadlessScopeGuard::enter();
    for page in ["still-playlist", "still-library"] {
        let state = super::start(page, true).unwrap();
        let mut rt = super::mount(state, (900., 760.));
        rt.update(|s, _| s.toggle_queue());
        rt.frame(0.);
        assert!(rt.state.queue_sheet_open());
        press(&mut rt, command('f'));
        assert!(!rt.state.queue_sheet_open());
        assert_eq!(rt.presented_focus_key(), Some("browse-find"), "{page}");
        rt.update(|s, _| s.navigate(Page::NowPlaying));
        rt.frame(0.);
        press(&mut rt, command('f'));
        assert!(!rt.state.page.is_stage(), "{page}");
        assert_eq!(rt.presented_focus_key(), Some("search"), "{page}");
    }
}

#[test]
fn shortcut_list_toggles_with_slash_and_shifted_question_mark_but_not_while_typing() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window("album");
    let shifted = KeyEvent {
        key: Key::Command('?'),
        mods: Mods::CMD | Mods::SHIFT,
    };
    press(&mut rt, command('/'));
    assert!(rt.find("shortcut-list").is_some());
    press(&mut rt, command('k'));
    assert_ne!(rt.presented_focus_key(), Some("search"));
    press(&mut rt, command('/'));
    assert!(rt.find("shortcut-list").is_none());
    press(&mut rt, shifted.clone());
    assert!(rt.find("shortcut-list").is_some());
    press(&mut rt, Key::Escape);
    assert!(rt.find("shortcut-list").is_none());
    assert_eq!(rt.state.page, Page::List);

    press(&mut rt, command('k'));
    for chord in [command('/'), shifted] {
        press(&mut rt, chord);
        assert_eq!(rt.presented_focus_key(), Some("search"));
        assert!(rt.find("shortcut-list").is_none());
    }
}

#[test]
fn transport_keys_ignore_text_focus_and_act_once_per_press_after_escape() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window("still-home");
    let keys = [
        KeyEvent::from(Key::Text(" ".into())),
        KeyEvent {
            key: Key::Left,
            mods: Mods::CMD,
        },
        KeyEvent {
            key: Key::Right,
            mods: Mods::CMD,
        },
        command('s'),
        command('r'),
    ];
    press(&mut rt, command('k'));
    assert_eq!(rt.presented_focus_key(), Some("search"));
    let sent = actions(&mut rt, |rt| {
        for key in &keys {
            press(rt, key.clone());
        }
        for key in [Key::Up, Key::Down, Key::Left, Key::Right] {
            press(rt, key);
        }
    });
    assert!(sent.is_empty(), "{sent:?}");
    for _ in 0..3 {
        if !rt.has_focus() {
            break;
        }
        press(&mut rt, Key::Escape);
    }
    assert!(!rt.has_focus());
    let extra = if cfg!(target_os = "macos") {
        Mods::CTRL
    } else {
        Mods::LOGO
    };
    let sent = actions(&mut rt, |rt| {
        for modifier in [Mods::ALT, Mods::SHIFT, extra] {
            for mut key in keys.clone() {
                key.mods |= modifier;
                press(rt, key);
            }
        }
    });
    assert!(sent.is_empty(), "{sent:?}");
    let sent = actions(&mut rt, |rt| {
        for _ in 0..2 {
            for key in &keys {
                rt.key(key.clone());
                rt.repeat_key(key.clone());
                rt.key_up(key.clone());
                rt.frame(1. / 60.);
            }
        }
    });
    assert!(
        matches!(
            sent.as_slice(),
            [
                Action::Toggle,
                Action::Previous,
                Action::Next,
                Action::SetShuffle(true),
                Action::SetRepeat(RepeatMode::All),
                Action::Toggle,
                Action::Previous,
                Action::Next,
                Action::SetShuffle(false),
                Action::SetRepeat(RepeatMode::One),
            ]
        ),
        "{sent:?}"
    );
}

#[test]
fn plain_arrows_seek_five_seconds_and_save_only_the_last_volume_step() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window("still-home");
    rt.state.settings.volume_step = 5;
    rt.state.player.as_mut().unwrap().volume = 0.37;
    let start = rt.state.position_ms;
    let sent = actions(&mut rt, |rt| {
        press(rt, Key::Left);
        press(rt, Key::Right);
        press(rt, Key::Up);
        rt.click("next");
        rt.frame(0.);
        assert_eq!(rt.presented_focus_key(), Some("next"));
        press(rt, Key::Down);
        rt.frame(0.9);
    });
    let [
        Action::SeekTo(back),
        Action::SeekTo(forward),
        Action::SetVolume {
            value: up,
            save: false,
            ..
        },
        Action::Next,
        Action::SetVolume {
            value: down,
            save: false,
            ..
        },
    ] = sent.as_slice()
    else {
        panic!("expected two seeks and two volume previews: {sent:?}");
    };
    assert_eq!(back.as_millis() + 5000, u128::from(start));
    assert_eq!(forward.as_millis(), u128::from(start));
    assert!((*up - 0.40).abs() < 1e-6 && (*down - 0.35).abs() < 1e-6);
    let saved = actions(&mut rt, |rt| {
        rt.frame(1.);
    });
    let [
        Action::SetVolume {
            value, save: true, ..
        },
    ] = saved.as_slice()
    else {
        panic!("expected a single save after the keys rested: {saved:?}");
    };
    assert!((*value - 0.35).abs() < 1e-6);
}

#[test]
fn crossfade_arrows_seek_in_the_song_the_engine_is_playing() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window("still-home");
    // In the first half of a fade the old title is still visible, but
    // the engine already seeks in the new song. Hold its clock at 1 s.
    use std::time::Duration;
    let mut incoming = rt.state.player.clone().unwrap();
    incoming.current = Some(incoming.upcoming[0].clone());
    incoming.playing = true;
    incoming.audible = false;
    incoming.position = Duration::from_secs(1);
    incoming.crossfade = Some(Duration::from_secs(8));
    let song = incoming.current.clone();
    rt.state.event(UiEvent::Player(incoming));
    assert_ne!(rt.state.current(), song.as_ref());
    let sent = actions(&mut rt, |rt| press(rt, Key::Right));
    assert!(
        matches!(sent.as_slice(), [Action::SeekTo(at)] if *at == Duration::from_secs(6)),
        "{sent:?}"
    );
    assert_eq!(rt.state.current(), song.as_ref());
}

#[test]
fn accessibility_controls_and_zoom_keys_update_the_view_and_request_saves() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window("settings");
    press(&mut rt, command('f'));
    press(&mut rt, Key::Text("accessibility".into()));
    let sent = actions(&mut rt, |rt| {
        rt.click_by_role("switch", &rt.state.tr("Mono"));
        rt.focus_by_role("slider", &rt.state.tr("Balance"));
        press(rt, Key::Right);
        rt.click_by_role("radio", &rt.state.tr("On"));
        rt.click_by_role("button", &rt.state.tr("Zoom in"));
        assert_eq!(rt.state.settings.zoom, 110);
        for (c, expected) in [('=', 120), ('0', 100)] {
            press(
                rt,
                KeyEvent {
                    key: Key::Command(c),
                    mods: Mods::CMD | Mods::SHIFT,
                },
            );
            assert_eq!(rt.state.settings.zoom, expected);
            assert!((rt.state.art.scale.get() - f32::from(expected) / 100.).abs() < 1e-6);
        }
    });
    assert!(rt.state.settings.mono);
    assert_eq!(rt.state.settings.balance, 1);
    assert_eq!(rt.state.settings.reduce_motion, ReduceMotion::On);
    let changes: Vec<_> = sent
        .into_iter()
        .filter_map(|action| match action {
            Action::Account(AccountAction::Set(change)) => Some(change),
            _ => None,
        })
        .collect();
    assert!(
        matches!(
            changes.as_slice(),
            [
                Change::Mono(true),
                Change::Balance(1),
                Change::ReduceMotion(ReduceMotion::On),
                Change::Zoom(110),
                Change::Zoom(120),
                Change::Zoom(100),
            ]
        ),
        "{changes:?}"
    );
}
