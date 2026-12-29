use std::time::{Duration, Instant};

use rune::FileDialogKind;

use super::super::file::Transfer;
use super::*;

/// Let the file worker, controller and their replies run without using up
/// the listener's time to undo the change.
fn wait(rt: &mut Runtime<State>, until: impl Fn(&State) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        rt.frame(0.);
        if until(&rt.state) {
            settle(rt);
            return;
        }
        assert!(
            Instant::now() < deadline,
            "file operation timed out: {:?}",
            rt.state.said()
        );
        std::thread::park_timeout(Duration::from_millis(2));
    }
}

#[test]
fn settings_file_uses_the_desktop_choosers_and_applies_only_after_review() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = sized(480., |_| {});
    look_for(&mut rt, "backup");
    rt.click("pref-show-Settings file");
    settle(&mut rt);
    assert_eq!(rt.state.preferences.tab, Tab::General);
    let home = std::env::var_os("FEATHERPLAY_HOME").unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let dir = tempfile::TempDir::new_in(home).unwrap();
    let path = dir.path().join("settings.json");
    let load = "pref-Settings file";
    rt.click("pref-Settings file-save");
    let (kind, options) = rt.file_dialog().expect("Save");
    assert_eq!(kind, FileDialogKind::Save);
    assert_eq!(
        options.file_name.as_deref(),
        Some("featherplay-settings.json")
    );
    assert!(!options.add_to_recent);
    rt.resolve_file_dialog(Some(path.clone())).unwrap();
    wait(&mut rt, |s| {
        path.is_file() && matches!(s.preferences.file, Transfer::Idle)
    });
    let saved = rt.state.settings.clone();
    rt.click(load);
    assert_eq!(rt.file_dialog().expect("Open").0, FileDialogKind::Open);
    rt.resolve_file_dialog(None).unwrap();
    settle(&mut rt);
    assert_eq!(rt.state.settings, saved);

    rt.click(load);
    rt.resolve_file_dialog(Some(path.clone())).unwrap();
    wait(&mut rt, |s| {
        s.said()
            .is_some_and(|line| line.starts_with(&s.tr("Settings already match")))
    });
    assert!(rt.find("pref-apply-file").is_none());
    assert_eq!(rt.state.settings, saved);

    rt.update(|s, _| {
        assert!(save(s, Change::Mono(true)));
        assert!(save(s, Change::Zoom(110)));
    });
    settle(&mut rt);
    let changed = rt.state.settings.clone();
    for apply in [false, true] {
        rt.click(load);
        rt.resolve_file_dialog(Some(path.clone())).unwrap();
        wait(&mut rt, |s| {
            matches!(s.preferences.file, Transfer::Review(..))
        });
        assert_eq!(rt.state.settings, changed);
        assert_eq!(rt.presented_focus_key(), Some("pref-no"));
        if !apply {
            press(&mut rt, Key::Escape);
            assert_eq!(rt.state.settings, changed);
            assert_eq!(rt.presented_focus_key(), Some(load));
        }
    }
    rt.click("pref-apply-file");
    wait(&mut rt, |s| s.settings == saved);
    for _ in 0..50 {
        rt.frame(1. / 60.);
    }
    rt.click("notice-undo");
    wait(&mut rt, |s| s.settings == changed);
    assert!(rt.find("notice-undo").is_none());

    std::fs::write(&path, "{").unwrap();
    rt.click(load);
    rt.resolve_file_dialog(Some(path)).unwrap();
    wait(&mut rt, |s| {
        s.tells_of(crate::messages::Topic::SettingsFile)
    });
    assert!(rt.find("pref-apply-file").is_none());
    assert_eq!(rt.state.settings, changed);
}

#[test]
fn another_computers_file_names_new_sharing_before_apply_and_cannot_import_addresses() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = sized(480., |s| {
        s.preferences.tab = Tab::General;
        s.settings.discord = false;
        s.settings.sponsorblock = false;
        s.settings.scrobbling = false;
        s.settings.lastfm_enabled = true;
        s.settings.keep_listening_stats = false;
        s.settings.play_history = true;
        s.settings.lyrics = true;
        s.settings.lyrics_translation = false;
    });
    let before = rt.state.settings.clone();
    let home = std::env::var_os("FEATHERPLAY_HOME").unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let dir = tempfile::TempDir::new_in(home).unwrap();
    let path = dir.path().join("another.json");
    let read = |rt: &mut Runtime<State>, fields: &str| {
        let json = format!(
            r#"{{"format":"featherplay-settings","version":1,"device_settings_omitted":false,"settings":{{{fields}}}}}"#
        );
        std::fs::write(&path, json).unwrap();
        rt.click("pref-Settings file");
        rt.resolve_file_dialog(Some(path.clone())).unwrap();
        wait(rt, |s| !matches!(s.preferences.file, Transfer::Reading));
    };
    read(&mut rt, r#""discord":true,"quick_search_key":"Alt+F4""#);
    assert!(rt.find("pref-apply-file").is_none());
    assert_eq!(rt.state.settings, before);
    read(
        &mut rt,
        r#""discord":true,"discord_options":{"live_lyrics":true},"sponsorblock":true,
        "keep_listening_stats":true,"scrobbling":true,"play_history":false,
        "lyrics_translation":true,"local_api":true,"proxy":"http://example.invalid""#,
    );
    let question = |rt: &mut Runtime<State>| {
        let tree = rt.accessibility_tree();
        let (_, button) = tree
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some("pref-apply-file"))
            .unwrap();
        button.description().unwrap_or_default().to_owned()
    };
    let said = question(&mut rt);
    for service in [
        "Discord status",
        "live lyrics on Discord",
        "SponsorBlock",
        "Last.fm",
        "listening stats",
        "Google Translate",
    ] {
        assert!(said.contains(service), "{said}");
    }
    assert!(!said.contains("account play history") && !said.contains("ListenBrainz"));
    assert_eq!(rt.state.settings, before);
    rt.click("pref-apply-file");
    wait(&mut rt, |s| s.settings.discord);
    assert!(rt.state.settings.keep_listening_stats && rt.state.settings.sponsorblock);
    assert!(!rt.state.settings.local_api && rt.state.settings.proxy.is_empty());
    for _ in 0..50 {
        rt.frame(1. / 60.);
    }
    rt.click("notice-undo");
    wait(&mut rt, |s| s.settings == before);
    read(&mut rt, r#""play_history":false"#);
    assert_eq!(question(&mut rt), "Apply these settings?");
}
