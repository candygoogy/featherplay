//! End-to-end headphone correction tests through the real `Controller` and null audio
//! device: per-output choices, output switching, unplug/fallback without leaking tuning,
//! restart persistence (Compare never saved as off), a catalogue with a removed curve,
//! network speaker bypass, and the seven-stage Sound path view.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use featherplay_audio::{ActiveOutput, AudioEngine, HeadphoneCorrection, HeadphoneMode, RemoteOut};
use featherplay_controller::catalog::Catalog;
use featherplay_controller::controller::{
    AccountAction, Action, Change, Controller, HeadphoneAction, HeadphoneEdit, HeadphoneState,
    HeadphoneStatus, ResolveFuture, SoundPath, SoundPathDevice, SoundPathHeadphones, TestResolver,
    UiEvent, UiLink,
};
use featherplay_controller::headphones::HeadphoneCatalogue;
use featherplay_core::model::TrackId;
use featherplay_store::{Paths, Settings};
use featherplay_streams::{ResolvedStream, Via};
use tokio::sync::mpsc;

struct Resolver;

impl TestResolver for Resolver {
    fn resolve(&self, id: &TrackId) -> ResolveFuture<'_> {
        if id.0 != "a" {
            return Box::pin(std::future::pending());
        }
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../audio/tests/fixtures/silence-ends.m4a");
        Box::pin(async move {
            Ok(ResolvedStream {
                hls: None,
                url: format!(
                    "file:///{}",
                    file.to_string_lossy()
                        .replace('\\', "/")
                        .trim_start_matches('/')
                ),
                mime: "audio/mp4".into(),
                itag: 140,
                bitrate_kbps: 128,
                content_length: None,
                expires_at: std::time::SystemTime::now() + Duration::from_secs(3600),
                duration: Some(Duration::from_secs(6)),
                available_at: None,
                video_title: None,
                first_tag: None,
                loudness_db: Some(6.0),
                via: Via::NativeTv,
            })
        })
    }
    fn refused(&self, _id: &TrackId, _url: &str, _at_byte: u64) {}
    fn usable(&self, _url: &str) -> bool {
        true
    }
    fn health_epoch(&self) -> u64 {
        0
    }
}

struct Running {
    actions: mpsc::UnboundedSender<Action>,
    hp_states: Arc<Mutex<Vec<HeadphoneState>>>,
    paths_seen: Arc<Mutex<Vec<SoundPath>>>,
    thread: std::thread::JoinHandle<()>,
}

impl Running {
    fn edit(&self, output: &str, edit: HeadphoneEdit) {
        self.actions
            .send(Action::Headphones(HeadphoneAction::Edit {
                output: output.into(),
                edit,
            }))
            .unwrap();
    }

    fn quit(self) {
        self.actions.send(Action::Quit).unwrap();
        self.thread.join().unwrap();
    }
}

async fn start_controller(
    paths: Paths,
    settings: Settings,
    default: (&str, &str),
    available: Vec<(&str, &str)>,
    catalogue_override: Option<Arc<HeadphoneCatalogue>>,
) -> Running {
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let (act_tx, act_rx) = mpsc::unbounded_channel();
    let hp_states = Arc::new(Mutex::new(Vec::new()));
    let paths_seen = Arc::new(Mutex::new(Vec::new()));
    let hp_sink = hp_states.clone();
    let sp_sink = paths_seen.clone();
    let rt = tokio::runtime::Handle::current();
    let link = UiLink {
        commands: cmd_rx,
        controls: cmd_tx.downgrade(),
        actions: act_rx,
        events: Box::new(move |ev| match ev {
            UiEvent::Headphones(st) => hp_sink.lock().unwrap().push(*st),
            UiEvent::SoundPath(sp) => sp_sink.lock().unwrap().push(*sp),
            _ => {}
        }),
        catalog: Catalog::new(rt.clone()).unwrap(),
    };
    let test_outputs = Some((
        (default.0.to_owned(), default.1.to_owned()),
        available
            .into_iter()
            .map(|(k, n)| (k.to_owned(), n.to_owned()))
            .collect(),
    ));
    let controller = Controller::start_with_test_headphones(
        paths,
        link,
        settings,
        Arc::new(Resolver),
        test_outputs,
        catalogue_override,
    )
    .await
    .expect("start test controller");

    // Direct playback opens the device before the controller loop starts.
    controller.audio_for_test().prepare_output();
    tokio::time::timeout(Duration::from_secs(3), async {
        while controller.audio_for_test().active_output() == ActiveOutput::None {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("prepare output");
    let thread = std::thread::Builder::new()
        .name("test-ctrl-headphones".into())
        .spawn(move || {
            let _keep = cmd_tx;
            rt.block_on(controller.run());
        })
        .expect("spawn controller thread");
    Running {
        actions: act_tx,
        hp_states,
        paths_seen,
        thread,
    }
}

async fn wait_hp<F>(
    states: &Arc<Mutex<Vec<HeadphoneState>>>,
    label: &str,
    pred: F,
) -> HeadphoneState
where
    F: Fn(&HeadphoneState) -> bool,
{
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(last) = states.lock().unwrap().last().cloned()
            && pred(&last)
        {
            return last;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!(
        "timed out waiting for headphone state ({label}); last = {:?}",
        states.lock().unwrap().last()
    );
}

async fn wait_path<F>(paths: &Arc<Mutex<Vec<SoundPath>>>, label: &str, pred: F) -> SoundPath
where
    F: Fn(&SoundPath) -> bool,
{
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(last) = paths.lock().unwrap().last().cloned()
            && pred(&last)
        {
            return last;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!(
        "timed out waiting for sound path ({label}); last = {:?}",
        paths.lock().unwrap().last()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_full_list_only_blocks_outputs_without_a_saved_model() {
    use featherplay_store::{HeadphoneProfiles, SavedHeadphoneProfile, headphones::MAX_OUTPUTS};

    let home = crate::test_home("headphones-limit");
    let paths = Paths::from_home(&home);
    let mut profiles = HeadphoneProfiles::empty(&paths);
    for i in 0..MAX_OUTPUTS {
        assert!(profiles.set(
            format!("dac-{i}"),
            SavedHeadphoneProfile {
                vendor: "Beyerdynamic".into(),
                model: "DT 900 Pro X".into(),
                author: "AutoEQ".into(),
                details: String::new(),
                curve_id: "saved".into(),
                strength: 75,
                enabled: true,
            }
        ));
    }
    profiles.save().unwrap();
    let new = ("new", "New output");
    let run = start_controller(
        paths.clone(),
        Settings::default(),
        new,
        vec![new, ("dac-0", "USB DAC")],
        None,
    )
    .await;
    let fresh = wait_hp(&run.hp_states, "new", |s| {
        s.output.local_key() == Some("new")
    })
    .await;
    assert!(fresh.at_limit);
    run.actions
        .send(Action::Account(AccountAction::Set(Change::OutputDevice(
            Some("dac-0".into()),
        ))))
        .unwrap();
    let saved = wait_hp(&run.hp_states, "saved", |s| {
        s.output.local_key() == Some("dac-0")
    })
    .await;
    assert!(!saved.at_limit);
    assert_eq!(saved.selection.unwrap().strength, 75);
    run.quit();
    assert_eq!(HeadphoneProfiles::load(&paths).outputs, profiles.outputs);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn delayed_headphone_edits_leave_the_next_output_alone() {
    let home = crate::test_home("headphone-edit");
    let paths = Paths::from_home(&home);
    let settings = Settings {
        scrobbling: false,
        output_device: Some("A".into()),
        ..Settings::default()
    };
    let run = start_controller(
        paths.clone(),
        settings,
        ("A", "DAC"),
        vec![("A", "DAC"), ("B", "Second")],
        None,
    )
    .await;
    let choose = || HeadphoneEdit::Choose {
        vendor: "Beyerdynamic".into(),
        model: "DT 900 Pro X".into(),
        curve_id: None,
    };
    let switch = |key: &str| {
        run.actions
            .send(Action::Account(AccountAction::Set(Change::OutputDevice(
                Some(key.into()),
            ))))
            .unwrap()
    };
    for key in ["A", "B"] {
        if key == "B" {
            switch(key);
        }
        wait_hp(&run.hp_states, key, |s| s.output.local_key() == Some(key)).await;
        run.edit(key, choose());
        wait_hp(&run.hp_states, key, |s| {
            s.output.local_key() == Some(key) && s.selection.is_some()
        })
        .await;
    }
    switch("A");
    let displayed = wait_hp(&run.hp_states, "A", |s| s.output.local_key() == Some("A")).await;
    let delayed = [
        HeadphoneEdit::SetStrength(42),
        HeadphoneEdit::SetCompare(true),
        HeadphoneEdit::SetEnabled(false),
        HeadphoneEdit::Choose {
            vendor: "Sennheiser".into(),
            model: "HD 600".into(),
            curve_id: None,
        },
        HeadphoneEdit::Forget,
    ];
    switch("B");
    let active = wait_hp(&run.hp_states, "B", |s| s.output.local_key() == Some("B")).await;
    run.hp_states.lock().unwrap().clear();
    for edit in delayed {
        run.edit(displayed.output.local_key().unwrap(), edit);
    }
    run.actions
        .send(Action::Headphones(HeadphoneAction::RequestSoundPath))
        .unwrap();
    wait_path(&run.paths_seen, "after delayed actions", |_| true).await;
    {
        let states = run.hp_states.lock().unwrap();
        assert!(!states.is_empty());
        assert!(states.iter().all(|s| *s == active));
    }
    run.quit();
    let saved = featherplay_store::HeadphoneProfiles::load(&paths);
    assert!(saved.get("A").is_some() && saved.get("B").is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn newer_headphone_settings_are_read_only_even_for_a_queued_edit() {
    let home = crate::test_home("headphone-newer");
    let paths = Paths::from_home(&home);
    std::fs::create_dir_all(&paths.config).unwrap();
    let file = paths.config.join("headphones.json");
    let future = r#"{"version":2,"outputs":["untouched"]}"#;
    std::fs::write(&file, future).unwrap();
    let run = start_controller(
        paths,
        Settings {
            scrobbling: false,
            ..Settings::default()
        },
        ("A", "DAC"),
        vec![("A", "DAC")],
        None,
    )
    .await;
    let active = wait_hp(&run.hp_states, "A", |s| s.output.local_key() == Some("A")).await;
    assert!(active.newer_file && active.selection.is_none());
    run.hp_states.lock().unwrap().clear();
    run.edit(
        "A",
        HeadphoneEdit::Choose {
            vendor: "Sennheiser".into(),
            model: "HD 600".into(),
            curve_id: None,
        },
    );
    let after = wait_hp(&run.hp_states, "rejected edit", |_| true).await;
    assert_eq!(after, active);
    run.quit();
    assert_eq!(std::fs::read_to_string(file).unwrap(), future);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sound_path_never_borrows_a_previous_songs_figures() {
    let home = crate::test_home("headphone-path");
    let settings = Settings {
        match_volumes: true,
        autoplay: false,
        scrobbling: false,
        local_api: false,
        play_history: false,
        amuse: false,
        check_for_updates: false,
        keep_listening_stats: false,
        sponsorblock: false,
        discord: false,
        lyrics: false,
        find_speakers: false,
        ..Settings::default()
    };
    let run = start_controller(
        Paths::from_home(&home),
        settings,
        ("A", "DAC"),
        vec![("A", "DAC")],
        None,
    )
    .await;
    let request = || {
        run.actions
            .send(Action::Headphones(HeadphoneAction::RequestSoundPath))
            .unwrap();
    };
    let mut figures = Vec::new();
    for id in ["a", "b", "live"] {
        let mut t = super::midstream_refusal::track(id);
        if id == "live" {
            t.video_type = featherplay_core::model::VideoType::Live;
            t.duration = None;
        }
        let title = t.title.clone();
        run.actions
            .send(Action::Play {
                tracks: vec![t],
                start: 0,
                radio: false,
            })
            .unwrap();
        request();
        let p = wait_path(&run.paths_seen, id, |p| {
            if id == "a" && p.song.as_ref().is_none_or(|s| s.sample_rate_hz.is_none()) {
                request();
                return false;
            }
            p.song.as_ref().is_some_and(|s| s.title == title)
        })
        .await;
        let song = p.song.unwrap();
        assert_eq!(
            song.format.map(|f| (f.quality, f.itag, f.kbps)),
            (id == "a").then_some((featherplay_store::StreamingQuality::High, 140, 128))
        );
        figures.push((song.sample_rate_hz, p.loudness.song_gain_db));
    }
    run.quit();
    assert_eq!(
        figures,
        [(Some(44100), Some(-6.0)), (None, None), (None, None)]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn per_output_choices_survive_switching_fallback_restart_and_detect_removed_curve() {
    let home = crate::test_home("headphones-e2e");
    let paths = Paths::from_home(&home);
    let devices = vec![
        ("dac-1", "USB DAC"),
        ("spk-1", "Desk Speakers"),
        ("builtin-1", "Built-in Speakers"),
    ];

    // 1. First run on USB DAC: nothing chosen at start.
    let settings = Settings {
        output_device: Some("dac-1".into()),
        ..Settings::default()
    };
    let run1 = start_controller(
        paths.clone(),
        settings.clone(),
        ("builtin-1", "Built-in Speakers"),
        devices.clone(),
        None,
    )
    .await;

    let initial = wait_hp(&run1.hp_states, "initial dac-1", |s| {
        s.output.local_key() == Some("dac-1")
    })
    .await;
    assert!(initial.selection.is_none());
    // Someone with no saved choice never pays to inflate the catalogue.
    assert!(
        !HeadphoneCatalogue::is_loaded(),
        "catalogue must remain unloaded at startup when nothing is saved"
    );

    // Choose Beyerdynamic DT 900 Pro X (default curve), set strength to 75%, then enter Compare.
    run1.edit(
        "dac-1",
        HeadphoneEdit::Choose {
            vendor: "Beyerdynamic".into(),
            model: "DT 900 Pro X".into(),
            curve_id: None,
        },
    );
    let chosen = wait_hp(&run1.hp_states, "chosen DT 900 Pro X", |s| {
        s.selection
            .as_ref()
            .is_some_and(|sel| sel.model == "DT 900 Pro X" && sel.status == HeadphoneStatus::Active)
    })
    .await;
    let sel = chosen.selection.as_ref().unwrap();
    assert_eq!(sel.author, "oratory1990");
    assert_eq!(sel.details, "Harman Target");
    assert_eq!(sel.strength, 100);
    assert!(sel.enabled);
    assert_eq!(sel.curve_count, 5);
    let saved_curve_id = sel.curve_id.clone();

    // At 0% strength, Compare must rest (cannot activate).
    run1.edit("dac-1", HeadphoneEdit::SetStrength(0));
    wait_hp(&run1.hp_states, "zero strength", |s| {
        s.selection
            .as_ref()
            .is_some_and(|sel| sel.strength == 0 && sel.status == HeadphoneStatus::ZeroStrength)
    })
    .await;
    run1.edit("dac-1", HeadphoneEdit::SetCompare(true));
    run1.edit("dac-1", HeadphoneEdit::SetStrength(75));
    let at_75 = wait_hp(&run1.hp_states, "strength 75", |s| {
        s.selection.as_ref().is_some_and(|sel| sel.strength == 75)
    })
    .await;
    assert_eq!(
        at_75.selection.as_ref().unwrap().status,
        HeadphoneStatus::Active
    );

    run1.edit("dac-1", HeadphoneEdit::SetCompare(true));
    wait_hp(&run1.hp_states, "comparing", |s| {
        s.selection
            .as_ref()
            .is_some_and(|sel| sel.comparing && sel.status == HeadphoneStatus::Comparing)
    })
    .await;

    // Open Sound path and verify all 7 stages report real values.
    run1.actions
        .send(Action::Headphones(HeadphoneAction::WatchSoundPath(true)))
        .unwrap();
    let sp = wait_path(&run1.paths_seen, "sound path comparing", |p| {
        matches!(
            &p.headphones,
            SoundPathHeadphones::Comparing { strength: 75, .. }
        )
    })
    .await;
    assert_eq!(
        sp.device,
        SoundPathDevice::Local {
            name: "USB DAC".into(),
            sample_rate_hz: 44_100,
            fallback: false,
        }
    );
    run1.actions
        .send(Action::Headphones(HeadphoneAction::WatchSoundPath(false)))
        .unwrap();

    // Switch to Desk Speakers: must have NO selection (USB DAC choice must not bleed over).
    run1.actions
        .send(Action::Account(AccountAction::Set(Change::OutputDevice(
            Some("spk-1".into()),
        ))))
        .unwrap();
    let on_spk = wait_hp(&run1.hp_states, "switched to spk-1", |s| {
        s.output.local_key() == Some("spk-1")
    })
    .await;
    assert!(on_spk.selection.is_none());

    // Switch back to USB DAC: remembered at 75% and Active (Compare did NOT stick across switch).
    run1.actions
        .send(Action::Account(AccountAction::Set(Change::OutputDevice(
            Some("dac-1".into()),
        ))))
        .unwrap();
    let back_on_dac = wait_hp(&run1.hp_states, "back on dac-1", |s| {
        s.output.local_key() == Some("dac-1")
    })
    .await;
    let back_sel = back_on_dac.selection.as_ref().unwrap();
    assert_eq!(back_sel.model, "DT 900 Pro X");
    assert_eq!(back_sel.strength, 75);
    assert!(!back_sel.comparing);
    assert_eq!(back_sel.status, HeadphoneStatus::Active);

    // Re-enter Compare right before quit to prove Compare is NEVER saved as off.
    run1.edit("dac-1", HeadphoneEdit::SetCompare(true));
    wait_hp(&run1.hp_states, "compare before quit", |s| {
        s.selection.as_ref().is_some_and(|sel| sel.comparing)
    })
    .await;

    run1.quit();

    // 2. Restart on USB DAC: saved choice comes back Active at 75% (not Comparing, not Disabled).
    let run2 = start_controller(
        paths.clone(),
        settings.clone(),
        ("builtin-1", "Built-in Speakers"),
        devices.clone(),
        None,
    )
    .await;
    let restored = wait_hp(&run2.hp_states, "restored dac-1", |s| {
        s.output.local_key() == Some("dac-1")
    })
    .await;
    let rsel = restored.selection.as_ref().unwrap();
    assert_eq!(rsel.curve_id, saved_curve_id);
    assert_eq!(rsel.strength, 75);
    assert!(rsel.enabled);
    assert!(!rsel.comparing);
    assert_eq!(rsel.status, HeadphoneStatus::Active);

    run2.actions
        .send(Action::Headphones(HeadphoneAction::RequestSoundPath))
        .unwrap();
    let path = wait_path(&run2.paths_seen, "restored sound path", |_| true).await;
    assert!(matches!(
        path.headphones,
        SoundPathHeadphones::Active {
            effective_preamp_db: Some(_),
            ..
        }
    ));

    // Persistent off toggle survives restart (unlike Compare).
    run2.edit("dac-1", HeadphoneEdit::SetEnabled(false));
    wait_hp(&run2.hp_states, "disabled", |s| {
        s.selection
            .as_ref()
            .is_some_and(|sel| !sel.enabled && sel.status == HeadphoneStatus::Disabled)
    })
    .await;
    run2.quit();

    let run2b = start_controller(
        paths.clone(),
        settings.clone(),
        ("builtin-1", "Built-in Speakers"),
        devices.clone(),
        None,
    )
    .await;
    let still_off = wait_hp(&run2b.hp_states, "restored disabled", |s| {
        s.output.local_key() == Some("dac-1")
    })
    .await;
    assert_eq!(
        still_off.selection.as_ref().unwrap().status,
        HeadphoneStatus::Disabled
    );
    // Re-enable for the remaining checks.
    run2b.edit("dac-1", HeadphoneEdit::SetEnabled(true));
    wait_hp(&run2b.hp_states, "re-enabled", |s| {
        s.selection
            .as_ref()
            .is_some_and(|sel| sel.enabled && sel.status == HeadphoneStatus::Active)
    })
    .await;
    run2b.quit();

    // 3. Restart when USB DAC is missing (unplugged): falls back to Built-in Speakers with
    //    fallback=true and NO selection (USB DAC's choice does NOT apply to Built-in Speakers).
    let without_dac = vec![
        ("spk-1", "Desk Speakers"),
        ("builtin-1", "Built-in Speakers"),
    ];
    let run3 = start_controller(
        paths.clone(),
        settings.clone(),
        ("builtin-1", "Built-in Speakers"),
        without_dac,
        None,
    )
    .await;
    let fell_back = wait_hp(&run3.hp_states, "fallback to builtin-1", |s| {
        matches!(
            &s.output,
            ActiveOutput::Local {
                key,
                fallback: true,
                ..
            } if key == "builtin-1"
        )
    })
    .await;
    assert!(
        fell_back.selection.is_none(),
        "missing DAC's choice must never apply to fallback output"
    );
    run3.quit();

    // 4. Restart with a newer catalogue where the saved curve was removed:
    //    correction is off, and HeadphoneStatus::MissingCurve tells the interface why.
    let full_cat = HeadphoneCatalogue::open_blocking().unwrap();
    let trimmed_cat =
        Arc::new(full_cat.without_curve("Beyerdynamic", "DT 900 Pro X", &saved_curve_id));
    drop(full_cat);

    let run4 = start_controller(
        paths.clone(),
        settings.clone(),
        ("builtin-1", "Built-in Speakers"),
        devices.clone(),
        Some(trimmed_cat),
    )
    .await;
    let missing = wait_hp(&run4.hp_states, "missing curve", |s| {
        s.output.local_key() == Some("dac-1")
    })
    .await;
    let msel = missing.selection.as_ref().unwrap();
    assert_eq!(msel.model, "DT 900 Pro X");
    assert_eq!(msel.status, HeadphoneStatus::MissingCurve);

    // Forget removes the saved choice and deletes headphones.json when empty.
    run4.edit("dac-1", HeadphoneEdit::Forget);
    wait_hp(&run4.hp_states, "forgotten", |s| s.selection.is_none()).await;
    run4.quit();
    assert!(
        !paths.config.join("headphones.json").exists(),
        "forgetting the last model should remove headphones.json"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn audio_engine_applies_right_curve_immediately_on_device_change_unplug_and_remote() {
    let home = crate::test_home("headphones-engine-switch");
    let cat = HeadphoneCatalogue::open_blocking().unwrap();
    let dt900 = cat
        .resolve_default("Beyerdynamic", "DT 900 Pro X")
        .unwrap()
        .to_correction(100, HeadphoneMode::On)
        .unwrap();
    let hd600 = cat
        .resolve_default("Sennheiser", "HD 600")
        .unwrap()
        .to_correction(80, HeadphoneMode::On)
        .unwrap();
    drop(cat);

    let outputs = Arc::new(Mutex::new(Vec::<ActiveOutput>::new()));
    let sink = outputs.clone();
    let engine = AudioEngine::new_null_for_session(
        Some("dac-1"),
        home.join("tmp"),
        tokio::runtime::Handle::current(),
        move |_, ev| {
            if let featherplay_audio::AudioEvent::OutputChanged(out) = ev {
                sink.lock().unwrap().push(out);
            }
        },
    );
    engine.set_test_outputs(
        ("builtin-1", "Built-in Speakers"),
        vec![
            ("dac-1", "USB DAC"),
            ("bt-1", "Bluetooth Headphones"),
            ("builtin-1", "Built-in Speakers"),
        ],
    );
    let mut profiles = std::collections::HashMap::new();
    profiles.insert("dac-1".to_owned(), dt900);
    profiles.insert("bt-1".to_owned(), hd600);
    engine.set_headphone_profiles(profiles);
    engine.prepare_output();

    let wait_out = |want: ActiveOutput| {
        let outputs = outputs.clone();
        async move {
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                if outputs.lock().unwrap().last() == Some(&want) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!(
                "timed out waiting for {want:?}; last = {:?}",
                outputs.lock().unwrap().last()
            );
        }
    };

    wait_out(ActiveOutput::Local {
        key: "dac-1".into(),
        name: "USB DAC".into(),
        sample_rate: 44_100,
        fallback: false,
    })
    .await;
    assert_eq!(engine.active_headphone_correction(), dt900);

    // Switch to Bluetooth -> HD 600 at 80%.
    engine.set_device(Some("bt-1"));
    wait_out(ActiveOutput::Local {
        key: "bt-1".into(),
        name: "Bluetooth Headphones".into(),
        sample_rate: 44_100,
        fallback: false,
    })
    .await;
    assert_eq!(engine.active_headphone_correction(), hd600);

    // Switch to a network speaker -> ActiveOutput::NetworkSpeaker (Bus::new_remote skips HP).
    engine.play_to(Some(RemoteOut::new()), false);
    wait_out(ActiveOutput::NetworkSpeaker).await;
    assert_eq!(
        engine.active_headphone_correction(),
        HeadphoneCorrection::off()
    );

    // Return to local Bluetooth -> HD 600 at 80% resumes immediately.
    engine.play_to(None, false);
    wait_out(ActiveOutput::Local {
        key: "bt-1".into(),
        name: "Bluetooth Headphones".into(),
        sample_rate: 44_100,
        fallback: false,
    })
    .await;
    assert_eq!(engine.active_headphone_correction(), hd600);

    // Unplug Bluetooth -> falls back to builtin-1 with fallback=true and HeadphoneCorrection::off().
    engine.set_test_outputs(
        ("builtin-1", "Built-in Speakers"),
        vec![("dac-1", "USB DAC"), ("builtin-1", "Built-in Speakers")],
    );
    engine.simulate_output_lost();
    wait_out(ActiveOutput::Local {
        key: "builtin-1".into(),
        name: "Built-in Speakers".into(),
        sample_rate: 44_100,
        fallback: true,
    })
    .await;
    assert_eq!(
        engine.active_headphone_correction(),
        HeadphoneCorrection::off()
    );

    // Silent default changes also reach a fallback. Identical names need distinct keys.
    for (key, expected) in [("dac-1", dt900), ("dac-2", HeadphoneCorrection::off())] {
        engine.set_test_outputs((key, "USB DAC"), vec![]);
        engine.refresh_output();
        wait_out(ActiveOutput::Local {
            key: key.into(),
            name: "USB DAC".into(),
            sample_rate: 44_100,
            fallback: true,
        })
        .await;
        assert_eq!(engine.active_headphone_correction(), expected);
    }
}

#[tokio::test]
async fn choose_with_carried_catalogue_unpacks_once_and_releases_after() {
    let home = crate::test_home("hp-b3-single-unpack");
    let paths = Paths::from_home(&home);
    let run = start_controller(
        paths,
        Settings {
            scrobbling: false,
            autoplay: false,
            ..Settings::default()
        },
        ("dac-1", "USB DAC"),
        vec![("dac-1", "USB DAC")],
        None,
    )
    .await;

    wait_hp(&run.hp_states, "initial dac-1", |s| {
        s.output.local_key() == Some("dac-1")
    })
    .await;
    assert!(!HeadphoneCatalogue::is_loaded());

    // Open once (as the picker does), then queue Choose followed by the catalogue hold.
    let cat = HeadphoneCatalogue::open_blocking().expect("open");
    let unpacks = HeadphoneCatalogue::unpack_count();
    run.edit(
        "dac-1",
        HeadphoneEdit::Choose {
            vendor: "Beyerdynamic".into(),
            model: "DT 900 Pro X".into(),
            curve_id: None,
        },
    );
    run.actions.send(Action::HeadphoneCatalogue(cat)).unwrap();

    wait_hp(&run.hp_states, "chosen DT 900 Pro X", |s| {
        s.selection
            .as_ref()
            .is_some_and(|sel| sel.model == "DT 900 Pro X" && sel.status == HeadphoneStatus::Active)
    })
    .await;
    assert_eq!(
        HeadphoneCatalogue::unpack_count(),
        unpacks,
        "controller must reuse the carried catalogue without unpacking a second time"
    );

    // Wait for the trailing HeadphoneCatalogue action to be popped and dropped.
    let deadline = Instant::now() + Duration::from_secs(3);
    while HeadphoneCatalogue::is_loaded() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        !HeadphoneCatalogue::is_loaded(),
        "catalogue must be released after the choice completes"
    );

    run.quit();
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
#[allow(clippy::print_stderr)]
fn catalogue_open_and_search_latency_over_all_models() {
    let mut open_us = Vec::new();
    for _ in 0..5 {
        let t0 = Instant::now();
        let cat = HeadphoneCatalogue::open_blocking().expect("open");
        open_us.push(t0.elapsed().as_micros());
        assert_eq!(cat.model_count(), 6_063);
        drop(cat);
    }
    open_us.sort_unstable();
    let cat = HeadphoneCatalogue::open_blocking().expect("open");
    let queries = [
        "",
        "DT900",
        "dt 900 pro x",
        "Sennhieser HD600",
        "wh1000xm4",
        "airpods pro 2",
        "hd6xx",
        "capsule 3 pro+",
        "sony xm4",
        "Juniper 42XZ",
    ];
    let mut worst_median_us = 0u128;
    for q in queries {
        let mut times = Vec::with_capacity(50);
        for _ in 0..50 {
            let t0 = Instant::now();
            let hits = cat.search(q);
            times.push(t0.elapsed().as_micros());
            std::hint::black_box(hits);
        }
        times.sort_unstable();
        let med = times[times.len() / 2];
        worst_median_us = worst_median_us.max(med);
        eprintln!(
            "search {q:?}: min={} us, median={} us, max={} us",
            times[0],
            med,
            times[times.len() - 1]
        );
    }
    eprintln!(
        "catalogue open (5 runs): min={} us, median={} us, max={} us",
        open_us[0],
        open_us[open_us.len() / 2],
        open_us[open_us.len() - 1]
    );
    assert!(
        worst_median_us < 50_000,
        "search too slow: worst median {worst_median_us} us"
    );
}
