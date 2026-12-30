use super::*;
use featherplay_audio::ActiveOutput;
use featherplay_controller::controller::{
    HeadphoneAction as Edit, HeadphoneSelection, HeadphoneState, HeadphoneStatus,
};
use featherplay_controller::headphones::HeadphoneCatalogue;

const MODEL: &str = "pref-Tuned for your headphones";

pub(super) fn local(choice: Option<HeadphoneSelection>) -> UiEvent {
    UiEvent::Headphones(Box::new(HeadphoneState {
        output: ActiveOutput::Local {
            key: "usb".into(),
            name: "USB DAC".into(),
            sample_rate: 48000,
            fallback: false,
        },
        selection: choice,
    }))
}

fn remembered() -> HeadphoneSelection {
    let curve = HeadphoneCatalogue::open_blocking()
        .unwrap()
        .resolve_default("Beyerdynamic", "DT 900 Pro X")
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

fn actions(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Action>) -> Vec<Edit> {
    std::iter::from_fn(|| rx.try_recv().ok())
        .filter_map(|a| match a {
            Action::Headphones(edit) => Some(edit),
            _ => None,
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
    let _actions = rt.state.transport.capture_actions();
    let (send, events) = std::sync::mpsc::channel();
    rt.state.transport.events = events;
    let speaker = UiEvent::Headphones(Box::new(HeadphoneState {
        output: ActiveOutput::NetworkSpeaker,
        selection: None,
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
fn choose_by_keyboard_and_drop_the_list_when_the_output_changes() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = sized(480., |_| {});
    let mut rx = rt.state.transport.capture_actions();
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
        actions(&mut rx),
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
        matches!(&actions(&mut rx)[..], [Edit::Choose { curve_id: Some(id), .. }] if *id == second)
    );
    rt.click(MODEL);
    wait_for(&mut rt, "headphone-curves");
    rt.click("headphone-change");
    settle(&mut rt);
    press(&mut rt, Key::Text("Juniper 42XZ".into()));
    assert!(rt.find("headphone-hit-0").is_none());
    press(&mut rt, Key::Enter);
    assert!(actions(&mut rx).is_empty());
    press(&mut rt, Key::Escape);
    assert!(rt.state.preferences.sound.picker.is_none());
    rt.click(MODEL);
    settle(&mut rt);
    rt.click("headphone-forget");
    assert_eq!(actions(&mut rx), [Edit::Forget]);
    settle(&mut rt);
    rt.click(MODEL);
    settle(&mut rt);
    rt.update(|s, _| {
        s.event(UiEvent::Headphones(Box::new(HeadphoneState {
            output: ActiveOutput::NetworkSpeaker,
            selection: None,
        })))
    });
    settle(&mut rt);
    assert!(rt.state.preferences.sound.picker.is_none());
    assert!(rt.find(MODEL).is_none() && rt.find("pref-strength").is_none());
    assert!(rt.find("info-Tuned for your headphones").is_some());
}

#[test]
fn one_switch_stays_under_the_hand_and_rests_at_zero_without_editing_eq() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|s| s.settings.equalizer_bands = [2, 1, -1, 0, 2]);
    let mut rx = rt.state.transport.capture_actions();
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
        actions(&mut rx),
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
    let mut rx = rt.state.transport.capture_actions();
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
        assert_eq!(actions(&mut rx), [Edit::SetCompare(i % 2 == 0)]);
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
        assert_eq!(actions(&mut rx), [Edit::WatchSoundPath(true)]);
        assert!(!quiet_sound_update(&rt.state, &reply));
        rt.state.event(reply.clone());
        assert!(quiet_sound_update(&rt.state, &reply), "same reading");
        for _ in 0..50 {
            rt.frame(1. / 60.);
        }
        assert_eq!(actions(&mut rx), [Edit::RequestSoundPath]);
        if hide {
            rt.update(|s, _| s.desktop.hidden = true);
        } else {
            press(&mut rt, Key::Escape);
        }
        settle(&mut rt);
        assert_eq!(actions(&mut rx), [Edit::WatchSoundPath(false)]);
        assert!(quiet_sound_update(&rt.state, &reply), "late reply");
        for _ in 0..60 {
            rt.frame(1. / 60.);
        }
        assert!(actions(&mut rx).is_empty());
    }
}
