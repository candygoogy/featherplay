use super::*;
use featherplay_audio::ActiveOutput;
use featherplay_controller::controller::{
    HeadphoneAction, HeadphoneEdit as Edit, HeadphoneSelection, HeadphoneState, HeadphoneStatus,
};
use featherplay_controller::headphones::HeadphoneCatalogue;

const MODEL: &str = "pref-Tuned for your headphones";

pub(super) fn local(choice: Option<HeadphoneSelection>) -> UiEvent {
    UiEvent::Headphones(Box::new(HeadphoneState {
        newer_file: false,
        output: ActiveOutput::Local {
            key: "usb".into(),
            name: "USB DAC".into(),
            sample_rate: 48000,
            fallback: false,
        },
        selection: choice,
        at_limit: false,
    }))
}

// The offline controller can still report its initial output after sign-in and
// volume have settled. When scripting an output, take over replies as well as
// actions so that late report can't replace the device under test.
pub(super) fn scripted_output(
    s: &mut State,
) -> (
    tokio::sync::mpsc::UnboundedReceiver<Action>,
    std::sync::mpsc::Sender<UiEvent>,
) {
    let (send, events) = std::sync::mpsc::channel();
    s.transport.events = events;
    (s.transport.capture_actions(), send)
}

fn remembered() -> HeadphoneSelection {
    profile("Beyerdynamic", "DT 900 Pro X")
}

fn profile(vendor: &str, model: &str) -> HeadphoneSelection {
    let curve = HeadphoneCatalogue::open_blocking()
        .unwrap()
        .resolve_default(vendor, model)
        .unwrap();
    HeadphoneSelection {
        vendor: curve.vendor,
        model: curve.model,
        curve_id: curve.info.curve_id,
        author: curve.info.author,
        details: curve.info.details,
        curve_count: curve.curve_count,
        enabled: true,
        comparing: false,
        strength: 100,
        status: HeadphoneStatus::Active,
    }
}

fn actions(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>) -> Vec<HeadphoneAction> {
    std::iter::from_fn(|| rx.try_recv().ok())
        .filter_map(|a| match a {
            Action::Headphones(edit) => Some(edit),
            _ => None,
        })
        .collect()
}

fn edits(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>) -> Vec<Edit> {
    actions(rx)
        .into_iter()
        .map(|action| {
            let HeadphoneAction::Edit { output, edit } = action else {
                panic!("expected an edit")
            };
            assert_eq!(output, "usb");
            edit
        })
        .collect()
}

fn wait_for(rt: &mut Runtime<State>, key: &str) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while rt.find(key).is_none() {
        assert!(std::time::Instant::now() < until, "never saw {key}");
        std::thread::park_timeout(std::time::Duration::from_millis(5));
        rt.frame(1. / 60.);
    }
}

#[test]
fn an_output_reply_only_redraws_sound_and_its_search_results() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|_| {});
    let (_actions, send) = scripted_output(&mut rt.state);
    let speaker = UiEvent::Headphones(Box::new(HeadphoneState {
        newer_file: false,
        output: ActiveOutput::NetworkSpeaker,
        selection: None,
        at_limit: false,
    }));
    assert!(quiet_sound_update(&rt.state, &local(None)));
    rt.state.event(local(None));
    look_for(&mut rt, "headphones");
    assert!(rt.find(MODEL).is_some(), "kept the reply from Playback");
    assert!(quiet_sound_update(&rt.state, &local(None)));
    assert!(!quiet_sound_update(&rt.state, &speaker));
    look_for(&mut rt, "mono");
    assert!(rt.find("pref-row-Mono").is_some());
    assert!(quiet_sound_update(&rt.state, &speaker));
    look_for(&mut rt, "lyrics offset");
    assert!(quiet_sound_update(&rt.state, &speaker));
    look_for(&mut rt, "");
    open(&mut rt, Tab::Sound);
    assert!(!quiet_sound_update(&rt.state, &speaker));
    rt.state.show(crate::Page::Home);
    send.send(speaker).unwrap();
    assert!(!rt.state.drain());
    // A quiet reply in the same batch must not hide another change.
    send.send(UiEvent::Toast("Ready")).unwrap();
    send.send(local(None)).unwrap();
    assert!(rt.state.drain());
}

#[test]
fn keyboard_reveals_the_whole_curve_before_the_first_enter() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-settings", true).unwrap();
    s.settings.reduce_motion = ReduceMotion::On;
    let (mut rx, _events) = scripted_output(&mut s);
    let mut rt = crate::browse::tests::window(s, (480., 640.));
    let hd = profile("Sennheiser", "HD 600");
    let end = format!("headphone-curve-{}", hd.curve_count - 1);
    rt.update(|s, _| {
        page::go(s, Tab::Sound);
        s.event(local(Some(hd.clone())));
    });
    settle(&mut rt);
    actions(&mut rx);
    rt.click(MODEL);
    wait_for(&mut rt, "headphone-curves");
    rt.click("headphone-curves");
    settle(&mut rt);
    for (key, row) in [
        (Key::End, end.as_str()),
        (Key::Down, "headphone-curve-0"),
        (Key::Up, &end),
        (Key::Home, "headphone-curve-0"),
        (Key::End, &end),
    ] {
        crate::probe::press(&mut rt, key);
        inside(&rt, "headphone-alternatives", row);
        settle(&mut rt);
        assert_eq!(rt.presented_focus_key(), Some(row));
        inside(&rt, "headphone-alternatives", row);
    }
    press(&mut rt, Key::Enter);
    assert!(matches!(edits(&mut rx).as_slice(), [Edit::Choose { .. }]));
}

fn inside(rt: &Runtime<State>, list: &str, row: &str) {
    let [_, top, _, high] = rt.presented(list).unwrap().0;
    let [_, y, _, h] = rt.presented(row).unwrap().0;
    assert!(
        y >= top - 0.5 && y + h <= top + high + 0.5,
        "{row} at {y}+{h} outside {list} at {top}+{high}"
    );
}

#[test]
fn the_credit_stays_below_the_curves_as_the_picker_changes_height() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = sized(480., |s| s.settings.reduce_motion = ReduceMotion::Off);
    let (_rx, _events) = scripted_output(&mut rt.state);
    rt.update(|s, _| {
        page::go(s, Tab::Sound);
        s.event(local(Some(profile("Sennheiser", "HD 600"))));
    });
    for _ in 0..30 {
        rt.frame(1. / 60.);
    }
    rt.click(MODEL);
    wait_for(&mut rt, "headphone-curves");
    for _ in 0..24 {
        rt.frame(1. / 60.);
    }
    for (button, list) in [
        ("headphone-curves", "headphone-alternatives"),
        ("headphone-back", "headphone-saved-rows"),
    ] {
        rt.click(button);
        for frame in 0..24 {
            rt.frame(1. / 60.);
            let [_, y, _, h] = rt.presented(list).unwrap().0;
            let [_, credit, _, _] = rt.presented("headphone-opra").unwrap().0;
            assert!(
                credit >= y + h,
                "{list} at {y}+{h}, credit {credit} on frame {frame}"
            );
        }
    }
}

#[test]
fn a_long_output_list_reveals_its_last_device_by_keyboard() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = sized(480., |s| plugged(s, &["Output"; 32]));
    let _rx = rt.state.transport.capture_actions();
    rt.update(|s, _| page::go(s, Tab::Sound));
    settle(&mut rt);
    rt.click("pref-Output device");
    settle(&mut rt);
    press(&mut rt, Key::End);
    let last = "pref-Output device-32";
    assert_eq!(rt.presented_focus_key(), Some(last));
    inside(&rt, "preferences-options-rows", last);
}

#[test]
fn navigation_keys_never_move_settings_behind_a_card() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = sized(480., |_| {});
    let _rx = rt.state.transport.capture_actions();
    rt.update(|s, _| page::go(s, Tab::Sound));
    settle(&mut rt);
    for button in [
        "info-Output device",
        "pref-Sound path",
        "pref-Output device",
    ] {
        rt.click(button);
        settle(&mut rt);
        let before = offset(&rt, LIST);
        for key in [
            Key::End,
            Key::Home,
            Key::PageDown,
            Key::PageUp,
            Key::End,
            Key::Escape,
        ] {
            crate::probe::tap(&mut rt, key.clone());
            for _ in 0..5 {
                rt.frame(1. / 60.);
                assert_eq!(offset(&rt, LIST), before, "{button} after {key:?}");
            }
        }
    }
}

#[test]
fn forgetting_a_search_result_keeps_the_row_until_the_query_changes() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|_| {});
    let (_rx, _events) = scripted_output(&mut rt.state);
    rt.update(|s, _| s.event(local(Some(remembered()))));
    look_for(&mut rt, "DT 900");
    rt.click(MODEL);
    wait_for(&mut rt, "headphone-forget");
    rt.click("headphone-forget");
    rt.update(|s, _| s.event(local(None)));
    settle(&mut rt);
    assert!(rt.find(MODEL).is_some());
    assert!(rt.find("pref-strength").is_none());
    look_for(&mut rt, "DT 900 Pro");
    assert!(rt.find(MODEL).is_none());
}

#[test]
fn zero_strength_skips_compare_and_returns_its_focus_to_strength() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|_| {});
    let (_rx, _events) = scripted_output(&mut rt.state);
    rt.update(|s, _| {
        page::go(s, Tab::Sound);
        s.event(local(Some(remembered())));
    });
    settle(&mut rt);
    rt.update(|_, tx| tx.focus("pref-strength", true));
    press(&mut rt, Key::Home);
    press(&mut rt, Key::Tab);
    assert_eq!(rt.presented_focus_key(), Some("info-Equalizer"));
    let mut zero = remembered();
    zero.strength = 0;
    zero.status = HeadphoneStatus::ZeroStrength;
    rt.update(|s, tx| {
        s.event(local(Some(zero.clone())));
        s.event(local(Some(remembered())));
        tx.focus_when_shown("pref-compare", true);
    });
    settle(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("pref-compare"));
    rt.update(|s, _| s.event(local(Some(zero))));
    settle(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("pref-strength"));
}

#[test]
fn newer_headphone_settings_offer_no_edits() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = sized(480., |_| {});
    let (_actions, _events) = scripted_output(&mut rt.state);
    let UiEvent::Headphones(mut state) = local(None) else {
        unreachable!()
    };
    state.newer_file = true;
    rt.update(|s, _| {
        page::go(s, Tab::Sound);
        s.event(UiEvent::Headphones(state));
    });
    settle(&mut rt);
    assert!(rt.find(MODEL).is_none());
    assert!(rt.find("pref-strength").is_none());
    assert!(rt.find("pref-compare").is_none());
}

#[test]
fn choose_by_keyboard_and_drop_the_list_when_the_output_changes() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = sized(480., |_| {});
    let (mut rx, _events) = scripted_output(&mut rt.state);
    rt.update(|s, _| {
        page::go(s, Tab::Sound);
        s.event(local(None));
    });
    settle(&mut rt);
    actions(&mut rx);
    rt.click(MODEL);
    wait_for(&mut rt, "headphone-hit-4");
    assert_eq!(rt.presented_focus_key(), Some("headphone-search"));
    assert!(rt.find("headphone-hit-5").is_none());
    press(&mut rt, Key::Text("DT900".into()));
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Up);
    press(&mut rt, Key::Enter);
    assert_eq!(
        edits(&mut rx),
        [Edit::Choose {
            vendor: "Beyerdynamic".into(),
            model: "DT 900 Pro X".into(),
            curve_id: None,
        }]
    );
    assert!(rt.state.preferences.sound.picker.is_none());
    rt.update(|s, _| s.event(local(Some(remembered()))));
    settle(&mut rt);
    rt.click(MODEL);
    wait_for(&mut rt, "headphone-curves");
    rt.click("headphone-curves");
    settle(&mut rt);
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    let list = HeadphoneCatalogue::open_blocking().unwrap();
    let second = list.curves_for_name("Beyerdynamic", "DT 900 Pro X")[1]
        .curve_id
        .clone();
    assert!(
        matches!(&edits(&mut rx)[..], [Edit::Choose { curve_id: Some(id), .. }] if *id == second)
    );
    rt.click(MODEL);
    wait_for(&mut rt, "headphone-curves");
    rt.click("headphone-change");
    settle(&mut rt);
    press(&mut rt, Key::Text("Juniper 42XZ".into()));
    assert!(rt.find("headphone-hit-0").is_none());
    press(&mut rt, Key::Enter);
    assert!(edits(&mut rx).is_empty());
    press(&mut rt, Key::Escape);
    assert!(rt.state.preferences.sound.picker.is_none());
    rt.click(MODEL);
    settle(&mut rt);
    rt.click("headphone-forget");
    assert_eq!(edits(&mut rx), [Edit::Forget]);
    settle(&mut rt);
    rt.click(MODEL);
    settle(&mut rt);
    rt.update(|s, _| {
        s.event(UiEvent::Headphones(Box::new(HeadphoneState {
            newer_file: false,
            output: ActiveOutput::NetworkSpeaker,
            selection: None,
            at_limit: false,
        })))
    });
    settle(&mut rt);
    assert!(rt.state.preferences.sound.picker.is_none());
    assert!(rt.find(MODEL).is_none() && rt.find("pref-strength").is_none());
    assert!(rt.find("info-Tuned for your headphones").is_some());
}

#[test]
fn a_comparison_press_belongs_to_one_output_and_curve() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|_| {});
    let (mut rx, _events) = scripted_output(&mut rt.state);
    rt.update(|s, _| {
        page::go(s, Tab::Sound);
        s.event(local(Some(remembered())));
    });
    settle(&mut rt);
    rt.update(|_, tx| tx.scroll_key_to(row("Tuned for your headphones"), 200.));
    settle(&mut rt);
    actions(&mut rx);
    for (choice, wait) in [
        (remembered(), false),
        (profile("Sennheiser", "HD 600"), true),
    ] {
        let (x, y) = rt.find("pref-compare").unwrap();
        rt.pointer_down(x, y);
        if wait {
            settle(&mut rt);
        }
        let UiEvent::Headphones(mut next) = local(Some(choice)) else {
            unreachable!()
        };
        let ActiveOutput::Local { key, .. } = &mut next.output else {
            unreachable!()
        };
        *key = "next".into();
        rt.update(|s, _| s.event(UiEvent::Headphones(next)));
        settle(&mut rt);
        rt.pointer_up(x, y);
        settle(&mut rt);
        assert_eq!(actions(&mut rx), []);
    }
    rt.click("pref-compare");
    assert_eq!(
        actions(&mut rx),
        [HeadphoneAction::Edit {
            output: "next".into(),
            edit: Edit::SetCompare(true),
        }]
    );
}

#[test]
fn cancelling_a_strength_drag_through_zero_restores_original() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|_| {});
    let (mut rx, _events) = scripted_output(&mut rt.state);
    let mut choice = remembered();
    choice.comparing = true;
    choice.status = HeadphoneStatus::Comparing;
    rt.update(|s, _| {
        page::go(s, Tab::Sound);
        s.event(local(Some(choice.clone())));
    });
    settle(&mut rt);
    rt.update(|_, tx| tx.scroll_key_to(row("Tuned for your headphones"), 200.));
    settle(&mut rt);
    actions(&mut rx);
    let [x, y, w, h] = rt.presented("pref-strength").unwrap().0;
    let y = y + h / 2.;
    rt.pointer_down(x + w - 1., y);
    rt.pointer_move(x, y);
    settle(&mut rt);
    assert_eq!(edits(&mut rx), [Edit::SetStrength(0)]);
    choice.strength = 0;
    choice.comparing = false;
    choice.status = HeadphoneStatus::ZeroStrength;
    rt.update(|s, _| s.event(local(Some(choice))));
    press(&mut rt, Key::Escape);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(
        edits(&mut rx),
        [Edit::SetStrength(100), Edit::SetCompare(true)]
    );
}

#[test]
fn a_strength_drag_ends_when_the_output_changes() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|_| {});
    let (mut rx, _events) = scripted_output(&mut rt.state);
    let profile = remembered();
    rt.update(|s, _| {
        page::go(s, Tab::Sound);
        s.event(local(Some(profile.clone())));
    });
    settle(&mut rt);
    rt.update(|_, tx| tx.scroll_key_to(row("Tuned for your headphones"), 200.));
    settle(&mut rt);
    actions(&mut rx);
    let [x, y, w, h] = rt.presented("pref-strength").unwrap().0;
    let y = y + h / 2.;
    rt.pointer_move(x + w - 1., y);
    rt.pointer_down(x + w - 1., y);
    rt.pointer_move(x + w * 0.25, y);
    settle(&mut rt);
    let moved = edits(&mut rx);
    assert!(
        matches!(moved.last(), Some(Edit::SetStrength(20..=30))),
        "{moved:?}"
    );
    let UiEvent::Headphones(mut next) = local(Some(profile)) else {
        unreachable!()
    };
    let ActiveOutput::Local { key, .. } = &mut next.output else {
        unreachable!()
    };
    *key = "other".into();
    rt.update(|s, _| s.event(UiEvent::Headphones(next)));
    settle(&mut rt);
    rt.pointer_move(x + w * 0.75, y);
    rt.pointer_up(x + w * 0.75, y);
    settle(&mut rt);
    assert!(actions(&mut rx).is_empty());
}

#[test]
fn one_switch_stays_under_the_hand_and_rests_at_zero_without_editing_eq() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|s| s.settings.equalizer_bands = [2, 1, -1, 0, 2]);
    let (mut rx, _events) = scripted_output(&mut rt.state);
    rt.update(|s, _| {
        page::go(s, Tab::Sound);
        s.event(local(Some(remembered())));
    });
    settle(&mut rt);
    actions(&mut rx);
    let switch = "pref-compare";
    let at = rt.find(switch).unwrap();
    rt.click(switch);
    settle(&mut rt);
    assert_eq!(rt.find(switch), Some(at));
    rt.update(|_, tx| tx.focus(switch, true));
    press(&mut rt, Key::Text(" ".into()));
    rt.update(|_, tx| tx.focus("pref-strength", true));
    press(&mut rt, Key::Home);
    rt.click(switch);
    settle(&mut rt);
    assert_eq!(
        edits(&mut rx),
        [
            Edit::SetCompare(true),
            Edit::SetCompare(false),
            Edit::SetStrength(0)
        ]
    );
    assert_eq!(rt.state.settings.equalizer_bands, [2, 1, -1, 0, 2]);
}

#[test]
fn a_quick_comparison_reverses_in_place_before_the_knob_has_settled() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = sized(480., |s| {
        s.settings.reduce_motion = ReduceMotion::Off;
    });
    let (mut rx, _events) = scripted_output(&mut rt.state);
    rt.update(|s, _| {
        page::go(s, Tab::Sound);
        s.event(local(Some(remembered())));
    });
    for _ in 0..60 {
        rt.frame(1. / 60.);
    }
    actions(&mut rx);
    let switch = "pref-compare";
    let at = rt.presented(switch).unwrap().0;
    let [x, y, w, h] = at;
    // Both halves of this one target work even while the highlight travels.
    for (i, fraction) in [0.25, 0.25, 0.75, 0.75].into_iter().enumerate() {
        let (x, y) = (x + w * fraction, y + h / 2.);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        assert_eq!(rt.presented(switch).unwrap().0, at);
        assert_eq!(edits(&mut rx), [Edit::SetCompare(i % 2 == 0)]);
    }
}

#[test]
fn sound_path_reads_peaks_only_until_escape_or_hide() {
    use featherplay_controller::controller::{
        SoundPath, SoundPathDevice, SoundPathHeadphones, SoundPathLoudness,
    };

    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|_| {});
    let mut rx = rt.state.transport.capture_actions();
    open(&mut rt, Tab::Sound);
    actions(&mut rx);
    let reply = UiEvent::SoundPath(Box::new(SoundPath {
        song: None,
        headphones: SoundPathHeadphones::None,
        equalizer: Default::default(),
        equalizer_bands: None,
        loudness: SoundPathLoudness {
            match_volumes: false,
            song_gain_db: None,
            compressor: Loudness::Off,
        },
        volume_percent: 60,
        limiter: Default::default(),
        device: SoundPathDevice::None,
    }));
    for hide in [false, true] {
        rt.click("pref-Sound path");
        settle(&mut rt);
        assert_eq!(actions(&mut rx), [HeadphoneAction::WatchSoundPath(true)]);
        assert!(!quiet_sound_update(&rt.state, &reply));
        rt.state.event(reply.clone());
        assert!(quiet_sound_update(&rt.state, &reply), "same reading");
        for _ in 0..50 {
            rt.frame(1. / 60.);
        }
        assert_eq!(actions(&mut rx), [HeadphoneAction::RequestSoundPath]);
        if hide {
            rt.update(|s, _| s.desktop.hidden = true);
        } else {
            press(&mut rt, Key::Escape);
        }
        settle(&mut rt);
        assert_eq!(actions(&mut rx), [HeadphoneAction::WatchSoundPath(false)]);
        assert!(quiet_sound_update(&rt.state, &reply), "late reply");
        for _ in 0..60 {
            rt.frame(1. / 60.);
        }
        assert!(actions(&mut rx).is_empty());
    }
}

#[test]
fn a_new_settings_search_asks_for_the_output_once_before_sound_matches() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|_| {});
    let mut rx = rt.state.transport.capture_actions();
    look_for(&mut rt, "900 Pro");
    look_for(&mut rt, "900 Pro X");
    assert_eq!(actions(&mut rx), [HeadphoneAction::RefreshOutput]);
}

#[test]
fn a_late_model_reply_can_create_the_first_search_result() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|_| {});
    let (_rx, send) = scripted_output(&mut rt.state);
    rt.state.event(local(None));
    look_for(&mut rt, "900 Pro X");
    assert!(rt.find(MODEL).is_none());
    let saved = local(Some(remembered()));
    send.send(saved.clone()).unwrap();
    (rt.state.wake())();
    settle(&mut rt);
    assert!(rt.find(MODEL).is_some());
    assert!(quiet_sound_update(&rt.state, &saved));
}

#[test]
fn a_held_result_cannot_choose_its_replacement() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = sized(480., |_| {});
    let (mut rx, _events) = scripted_output(&mut rt.state);
    rt.update(|s, _| {
        page::go(s, Tab::Sound);
        s.event(local(None));
    });
    settle(&mut rt);
    actions(&mut rx);
    rt.click(MODEL);
    wait_for(&mut rt, "headphone-hit-4");
    let [x, y, w, h] = rt.presented("headphone-hit-0").unwrap().0;
    let (x, y) = (x + w / 2., y + h / 2.);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    press(&mut rt, Key::Text("HD600".into()));
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(edits(&mut rx), []);
    assert_eq!(rt.presented_focus_key(), Some("headphone-search"));
    press(&mut rt, Key::Enter);
    assert!(matches!(&edits(&mut rx)[..], [Edit::Choose { model, .. }] if model == "HD 600"));
}

#[test]
fn a_covered_sound_path_releases_the_meter_until_visible() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|_| {});
    let mut rx = rt.state.transport.capture_actions();
    open(&mut rt, Tab::Sound);
    actions(&mut rx);
    rt.click("pref-Sound path");
    settle(&mut rt);
    assert_eq!(actions(&mut rx), [HeadphoneAction::WatchSoundPath(true)]);
    rt.set_live_visible(false);
    settle(&mut rt);
    let until = rt.clock() + 3.;
    for _ in 0..16 {
        let Some(at) = rt.wake_deadline().filter(|at| *at <= until) else {
            break;
        };
        rt.frame((at - rt.clock()).max(0.) + 1e-6);
    }
    assert_eq!(actions(&mut rx), [HeadphoneAction::WatchSoundPath(false)]);
    assert!(rt.wake_deadline().is_none_or(|at| at > until));
    rt.set_live_visible(true);
    settle(&mut rt);
    assert!(rt.find("sound-path").is_some());
    assert_eq!(actions(&mut rx), [HeadphoneAction::WatchSoundPath(true)]);
    rt.frame(0.76);
    assert_eq!(actions(&mut rx), [HeadphoneAction::RequestSoundPath]);
    press(&mut rt, Key::Escape);
    assert_eq!(actions(&mut rx), [HeadphoneAction::WatchSoundPath(false)]);
}

#[test]
fn late_strength_replies_do_not_undo_more_recent_steps() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|_| {});
    let (mut rx, _events) = scripted_output(&mut rt.state);
    let mut choice = remembered();
    rt.update(|s, tx| {
        page::go(s, Tab::Sound);
        s.event(local(Some(choice.clone())));
        tx.focus_when_shown("pref-strength", true);
    });
    settle(&mut rt);
    actions(&mut rx);
    press(&mut rt, Key::Left);
    press(&mut rt, Key::Left);
    choice.strength = 99;
    rt.update(|s, _| s.event(local(Some(choice.clone()))));
    press(&mut rt, Key::Left);
    assert_eq!(
        edits(&mut rx),
        [
            Edit::SetStrength(99),
            Edit::SetStrength(98),
            Edit::SetStrength(97)
        ]
    );
    for level in [98, 97, 80] {
        choice.strength = level;
        rt.update(|s, _| s.event(local(Some(choice.clone()))));
    }
    press(&mut rt, Key::Left);
    assert_eq!(edits(&mut rx), [Edit::SetStrength(79)]);
}

#[test]
fn late_comparison_replies_do_not_reverse_the_switch() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|_| {});
    let (mut rx, _events) = scripted_output(&mut rt.state);
    let mut choice = remembered();
    rt.update(|s, _| {
        page::go(s, Tab::Sound);
        s.event(local(Some(choice.clone())));
    });
    settle(&mut rt);
    actions(&mut rx);
    rt.click("pref-compare");
    rt.click("pref-compare");
    choice.comparing = true;
    choice.status = HeadphoneStatus::Comparing;
    rt.update(|s, _| s.event(local(Some(choice))));
    settle(&mut rt);
    rt.click("pref-compare");
    assert_eq!(
        edits(&mut rx),
        [
            Edit::SetCompare(true),
            Edit::SetCompare(false),
            Edit::SetCompare(true)
        ]
    );
}

#[test]
fn unreadable_queries_never_choose_the_first_featured_model() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = sized(480., |_| {});
    let (mut rx, _events) = scripted_output(&mut rt.state);
    rt.update(|s, _| {
        page::go(s, Tab::Sound);
        s.event(local(None));
    });
    settle(&mut rt);
    actions(&mut rx);
    rt.click(MODEL);
    wait_for(&mut rt, "headphone-hit-4");
    for query in ["ソニー", "?!..."] {
        press(&mut rt, Key::Text(query.into()));
        press(&mut rt, Key::Enter);
        assert_eq!(actions(&mut rx), [], "{query}");
        assert!(rt.find("headphone-hit-0").is_none());
        assert_eq!(rt.presented_focus_key(), Some("headphone-search"));
        rt.click("headphone-clear");
        settle(&mut rt);
        assert!(rt.find("headphone-hit-4").is_some());
    }
}
