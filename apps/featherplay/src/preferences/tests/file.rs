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
    wait(&mut rt, |s| {
        s.settings == saved && matches!(s.preferences.file, Transfer::Idle)
    });
    for _ in 0..50 {
        rt.frame(1. / 60.);
    }
    rt.click("notice-undo");
    wait(&mut rt, |s| {
        s.settings == changed && matches!(s.preferences.file, Transfer::Idle)
    });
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
    wait(&mut rt, |s| {
        s.settings.discord && matches!(s.preferences.file, Transfer::Idle)
    });
    assert!(rt.state.settings.keep_listening_stats && rt.state.settings.sponsorblock);
    assert!(!rt.state.settings.local_api && rt.state.settings.proxy.is_empty());
    for _ in 0..50 {
        rt.frame(1. / 60.);
    }
    rt.click("notice-undo");
    wait(&mut rt, |s| {
        s.settings == before && matches!(s.preferences.file, Transfer::Idle)
    });
    read(&mut rt, r#""play_history":false"#);
    assert_eq!(question(&mut rt), "Apply these settings?");
}

#[test]
fn concurrent_edits_while_applying_stay_in_sync_on_success_and_failure() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = sized(480., |s| {
        s.preferences.tab = Tab::General;
        s.settings.tooltips = true;
        s.settings.zoom = 100;
        s.settings.mono = false;
    });
    let home = std::env::var_os("FEATHERPLAY_HOME").unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let dir = tempfile::TempDir::new_in(home).unwrap();
    let path = dir.path().join("race.json");
    let open_and_review = |rt: &mut Runtime<State>, fields: &str| {
        let json = format!(
            r#"{{"format":"featherplay-settings","version":1,"device_settings_omitted":false,"settings":{{{fields}}}}}"#
        );
        std::fs::write(&path, json).unwrap();
        rt.click("pref-Settings file");
        rt.resolve_file_dialog(Some(path.clone())).unwrap();
        wait(rt, |s| matches!(s.preferences.file, Transfer::Review(..)));
    };

    // 1. Success path: toggling tooltips while Applying is in flight stays in sync with FIFO controller.
    open_and_review(&mut rt, r#""tooltips":false"#);
    let mut actions = rt.state.transport.capture_actions();
    rt.click("pref-apply-file");
    rt.frame(0.);
    assert!(matches!(rt.state.preferences.file, Transfer::Applying(..)));
    assert!(!rt.state.settings.tooltips);
    rt.update(|s, _| {
        assert!(save(s, Change::Tooltips(true)));
        assert!(save(s, Change::Tooltips(false)));
        assert!(save(s, Change::Tooltips(true)));
    });
    let mut controller = Settings {
        tooltips: true,
        ..Settings::default()
    };
    while let Ok(action) = actions.try_recv() {
        match action {
            Action::Account(AccountAction::ApplySettings(edit)) => edit.apply(&mut controller),
            Action::Account(AccountAction::Set(change)) => change.apply(&mut controller),
            _ => {}
        }
    }
    rt.update(|s, _| s.event(UiEvent::SettingsApplied(true)));
    rt.frame(0.);
    assert_eq!(rt.state.settings.tooltips, controller.tooltips);
    assert!(rt.state.settings.tooltips);

    // 2. Failure path: only still-untouched fields roll back; concurrent edits stay.
    open_and_review(&mut rt, r#""tooltips":false,"zoom":120"#);
    rt.click("pref-apply-file");
    rt.frame(0.);
    assert!(!rt.state.settings.tooltips);
    assert_eq!(rt.state.settings.zoom, 120);
    rt.update(|s, _| {
        assert!(save(s, Change::Tooltips(true)));
        assert!(save(s, Change::Mono(true)));
    });
    while actions.try_recv().is_ok() {}
    rt.update(|s, _| s.event(UiEvent::SettingsApplied(false)));
    rt.frame(0.);
    assert_eq!(rt.state.settings.zoom, 100);
    assert!(rt.state.settings.tooltips);
    assert!(rt.state.settings.mono);
}

#[test]
fn renderer_changes_go_through_renderer_request_not_apply_settings() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = sized(480., |s| {
        s.preferences.tab = Tab::General;
        s.settings.renderer = featherplay_store::Renderer::Gpu;
        s.settings.zoom = 100;
    });
    let home = std::env::var_os("FEATHERPLAY_HOME").unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let dir = tempfile::TempDir::new_in(home).unwrap();
    let path = dir.path().join("renderer.json");
    let open_and_review = |rt: &mut Runtime<State>, fields: &str| {
        let json = format!(
            r#"{{"format":"featherplay-settings","version":1,"device_settings_omitted":false,"settings":{{{fields}}}}}"#
        );
        std::fs::write(&path, json).unwrap();
        rt.click("pref-Settings file");
        rt.resolve_file_dialog(Some(path.clone())).unwrap();
        wait(rt, |s| matches!(s.preferences.file, Transfer::Review(..)));
    };

    // 1. Combined file: ApplySettings must not include renderer, and a failed save must not switch it.
    open_and_review(&mut rt, r#""renderer":"software","zoom":120"#);
    let mut actions = rt.state.transport.capture_actions();
    rt.click("pref-apply-file");
    rt.frame(0.);
    let mut applied_settings = rt.state.settings.clone();
    applied_settings.renderer = featherplay_store::Renderer::Gpu;
    let mut saw_apply = false;
    let mut saw_renderer_change = false;
    while let Ok(action) = actions.try_recv() {
        match action {
            Action::Account(AccountAction::ApplySettings(edit)) => {
                saw_apply = true;
                edit.apply(&mut applied_settings);
            }
            Action::Account(AccountAction::Set(Change::Renderer(_))) => {
                saw_renderer_change = true;
            }
            _ => {}
        }
    }
    assert!(saw_apply);
    assert_eq!(applied_settings.renderer, featherplay_store::Renderer::Gpu);
    assert!(!saw_renderer_change);
    assert_eq!(rt.state.settings.renderer, featherplay_store::Renderer::Gpu);
    rt.update(|s, _| s.event(UiEvent::SettingsApplied(false)));
    rt.frame(0.);
    assert_eq!(rt.state.settings.renderer, featherplay_store::Renderer::Gpu);
    assert_eq!(rt.state.settings.zoom, 100);
    assert!(actions.try_recv().is_err());

    // 2. Renderer-only file: goes straight through renderer::request and Undo switches back.
    open_and_review(&mut rt, r#""renderer":"software""#);
    rt.click("pref-apply-file");
    rt.frame(0.);
    let mut renderer_changes = Vec::new();
    let mut saw_apply = false;
    while let Ok(action) = actions.try_recv() {
        match action {
            Action::Account(AccountAction::ApplySettings(_)) => saw_apply = true,
            Action::Account(AccountAction::Set(Change::Renderer(r))) => renderer_changes.push(r),
            _ => {}
        }
    }
    assert!(!saw_apply);
    assert_eq!(renderer_changes, [featherplay_store::Renderer::Software]);
    assert_eq!(
        rt.state.settings.renderer,
        featherplay_store::Renderer::Software
    );
    for _ in 0..50 {
        rt.frame(1. / 60.);
    }
    rt.click("notice-undo");
    rt.frame(0.);
    assert_eq!(rt.state.settings.renderer, featherplay_store::Renderer::Gpu);
    let mut undo_renderer_changes = Vec::new();
    while let Ok(action) = actions.try_recv() {
        if let Action::Account(AccountAction::Set(Change::Renderer(r))) = action {
            undo_renderer_changes.push(r);
        }
    }
    assert_eq!(undo_renderer_changes, [featherplay_store::Renderer::Gpu]);
}

#[test]
fn confirm_rechecks_shortcuts_and_undo_keeps_manual_edits_without_collisions() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = sized(480., |s| {
        // Shortcuts work on Windows and X11.
        s.preferences.wayland = Some(false);
        s.preferences.tab = Tab::General;
        s.settings.zoom = 100;
        s.settings.mono = false;
        s.settings.quick_search = true;
        s.settings.quick_search_key = "Ctrl+Alt+K".into();
        s.settings.hotkeys = Some(featherplay_store::Hotkeys {
            play_pause: "Ctrl+Alt+P".into(),
            next: "Ctrl+Alt+N".into(),
            previous: "Ctrl+Alt+B".into(),
        });
    });
    let home = std::env::var_os("FEATHERPLAY_HOME").unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let dir = tempfile::TempDir::new_in(home).unwrap();
    let path = dir.path().join("shortcuts.json");
    let open_and_review = |rt: &mut Runtime<State>, fields: &str| {
        let json = format!(
            r#"{{"format":"featherplay-settings","version":1,"device_settings_omitted":false,"settings":{{{fields}}}}}"#
        );
        std::fs::write(&path, json).unwrap();
        rt.click("pref-Settings file");
        rt.resolve_file_dialog(Some(path.clone())).unwrap();
        wait(rt, |s| matches!(s.preferences.file, Transfer::Review(..)));
    };

    // 1. A shortcut conflict introduced while Review is open is rejected on confirm.
    open_and_review(
        &mut rt,
        r#""hotkeys":{"play_pause":"Ctrl+Alt+M","next":"Ctrl+Alt+N","previous":"Ctrl+Alt+B"}"#,
    );
    rt.update(|s, _| {
        assert!(save(s, Change::QuickSearchKey("Ctrl+Alt+M".into())));
    });
    rt.click("pref-apply-file");
    rt.frame(0.);
    assert!(matches!(rt.state.preferences.file, Transfer::Idle));
    assert_eq!(
        rt.state
            .settings
            .hotkeys
            .as_ref()
            .unwrap()
            .play_pause
            .as_str(),
        "Ctrl+Alt+P"
    );
    assert!(rt.state.tells_of(crate::messages::Topic::SettingsFile));

    // Reset quick_search_key and test Undo:
    // - zoom changed manually while Review was open -> Apply skips zoom -> Undo must keep 120.
    // - quick_search_key changed after Apply to old play_pause ("Ctrl+Alt+P") -> Undo must
    //   leave play_pause out of Undo while still restoring non-colliding next ("Ctrl+Alt+N") and mono.
    rt.update(|s, _| {
        assert!(save(s, Change::QuickSearchKey("Ctrl+Alt+K".into())));
    });
    open_and_review(
        &mut rt,
        r#""zoom":110,"mono":true,"hotkeys":{"play_pause":"Ctrl+Alt+X","next":"Ctrl+Alt+Y","previous":"Ctrl+Alt+B"}"#,
    );
    rt.update(|s, _| {
        assert!(save(s, Change::Zoom(120)));
    });
    rt.click("pref-apply-file");
    wait(&mut rt, |s| {
        s.settings.mono && matches!(s.preferences.file, Transfer::Idle)
    });
    assert_eq!(rt.state.settings.zoom, 120);
    assert_eq!(
        rt.state
            .settings
            .hotkeys
            .as_ref()
            .unwrap()
            .play_pause
            .as_str(),
        "Ctrl+Alt+X"
    );
    rt.update(|s, _| {
        assert!(save(s, Change::QuickSearchKey("Ctrl+Alt+P".into())));
    });
    for _ in 0..50 {
        rt.frame(1. / 60.);
    }
    rt.click("notice-undo");
    wait(&mut rt, |s| {
        !s.settings.mono && matches!(s.preferences.file, Transfer::Idle)
    });
    assert_eq!(rt.state.settings.zoom, 120);
    let hotkeys = rt.state.settings.hotkeys.as_ref().unwrap();
    assert_eq!(hotkeys.play_pause, "Ctrl+Alt+X");
    assert_eq!(hotkeys.next, "Ctrl+Alt+N");
    assert_eq!(hotkeys.previous, "Ctrl+Alt+B");
    assert_eq!(rt.state.settings.quick_search_key, "Ctrl+Alt+P");
}

#[test]
fn applying_sidebar_and_shortcut_settings_refreshes_sidebar_and_home() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|s| {
        s.preferences.tab = Tab::General;
        s.settings.sidebar_kind = featherplay_store::SidebarKind::Playlists;
        s.settings.sidebar_short = false;
        s.settings.shortcuts = true;
        s.settings.shortcut_suggestions = true;
    });
    // First visit warms Playlists and sets sidebar_started, matching a running session.
    rt.update(|s, _| s.navigate(crate::Page::Explore));
    wait(&mut rt, |s| s.home.shortcut_tile_count() > 0);
    rt.update(|s, _| {
        s.navigate(crate::Page::Settings);
        s.preferences.tab = Tab::General;
    });
    settle(&mut rt);
    assert!(rt.state.home.sidebar_albums().is_empty());

    let home = std::env::var_os("FEATHERPLAY_HOME").unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let dir = tempfile::TempDir::new_in(home).unwrap();
    let path = dir.path().join("sidebar.json");
    std::fs::write(
        &path,
        r#"{"format":"featherplay-settings","version":1,"device_settings_omitted":false,"settings":{"sidebar_kind":"albums","shortcut_suggestions":false}}"#,
    )
    .unwrap();
    rt.click("pref-Settings file");
    rt.resolve_file_dialog(Some(path)).unwrap();
    wait(&mut rt, |s| {
        matches!(s.preferences.file, Transfer::Review(..))
    });
    rt.click("pref-apply-file");
    wait(&mut rt, |s| {
        matches!(s.preferences.file, Transfer::Idle) && !s.home.sidebar_albums().is_empty()
    });
    assert_eq!(
        rt.state.settings.sidebar_kind,
        featherplay_store::SidebarKind::Albums
    );
    assert!(!rt.state.settings.shortcut_suggestions);
    assert_eq!(rt.state.home.shortcut_tile_count(), 0);
    // Navigate to Explore (not Home) so the music sidebar renders without calling shortcuts::visit.
    rt.update(|s, _| s.navigate(crate::Page::Explore));
    settle(&mut rt);
    let first_album = crate::home::sidebar_key(&rt.state, 1, 0);
    assert!(!first_album.is_empty());
    assert!(rt.find(&first_album).is_some());

    for _ in 0..50 {
        rt.frame(1. / 60.);
    }
    rt.click("notice-undo");
    wait(&mut rt, |s| {
        matches!(s.preferences.file, Transfer::Idle)
            && s.settings.sidebar_kind == featherplay_store::SidebarKind::Playlists
    });
    assert!(rt.state.settings.shortcut_suggestions);
    assert!(rt.state.home.shortcut_tile_count() > 0);
}

#[test]
fn folder_import_asks_again_after_undo_changes_the_merge() {
    use crate::folders;
    let _scope = HeadlessScopeGuard::enter();
    // The second undo changes which folder is new, even though both counts match.
    for (old_name, added) in [("Old", 2), ("Long drives", 1)] {
        let mut rt = sized(480., folders::preview);
        look_for(&mut rt, "backup");
        rt.click("pref-show-Settings file");
        settle(&mut rt);
        let home = std::env::var_os("FEATHERPLAY_HOME").unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let dir = tempfile::TempDir::new_in(home).unwrap();
        let path = dir.path().join("settings.json");
        rt.update(|s, _| {
            s.folders.include_in_file = true;
            folders::capture(s).write(&path).unwrap();
            let drives = folders::list(s)[0].id.clone();
            let sunday = folders::list(s)[2].id.clone();
            folders::delete(s, &drives).unwrap();
            folders::rename(s, &sunday, old_name).unwrap();
            folders::rename(s, &sunday, "Sunday").unwrap();
        });
        settle(&mut rt);
        rt.click("pref-Settings file");
        rt.resolve_file_dialog(Some(path)).unwrap();
        wait(&mut rt, |s| {
            matches!(s.preferences.file, Transfer::Review(..))
        });
        let check = |s: &State, count: &str| {
            let Transfer::Review(_, _, question, _) = &s.preferences.file else {
                panic!("expected another review before changing folders");
            };
            assert!(question.contains(count), "{question}");
            assert_eq!(folders::list(s).len(), 2);
        };
        check(&rt.state, "Create 1 folder");
        crate::browse::tests::type_key(&mut rt, Key::Command('z'), Mods::CMD);
        assert_eq!(folders::list(&rt.state)[1].name, old_name);
        rt.click("pref-apply-file");
        settle(&mut rt);
        check(
            &rt.state,
            if added == 2 {
                "Create 2 folders"
            } else {
                "Create 1 folder"
            },
        );
        assert_eq!(rt.presented_focus_key(), Some("pref-no"));
        rt.click("pref-apply-file");
        wait(&mut rt, |s| matches!(s.preferences.file, Transfer::Idle));
        assert_eq!(folders::list(&rt.state).len(), 2 + added);
        assert_eq!(folders::list(&rt.state).last().unwrap().name, "Sunday");
    }
}

#[test]
fn folders_are_opt_in_for_one_save_and_share_the_review_and_undo() {
    use crate::folders;
    use featherplay_store::portable::File;

    let _scope = HeadlessScopeGuard::enter();
    let mut rt = sized(480., folders::preview);
    look_for(&mut rt, "backup");
    rt.click("pref-show-Settings file");
    settle(&mut rt);
    let home = std::env::var_os("FEATHERPLAY_HOME").unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let dir = tempfile::TempDir::new_in(home).unwrap();
    let path = dir.path().join("settings.json");

    for include in [false, true] {
        if include {
            rt.click("pref-file-folders");
            settle(&mut rt);
        }
        rt.click("pref-Settings file-save");
        rt.resolve_file_dialog(Some(path.clone())).unwrap();
        wait(&mut rt, |s| matches!(s.preferences.file, Transfer::Idle));
        let file = File::read(&path).unwrap();
        assert_eq!(file.folders().len(), if include { 3 } else { 0 });
        assert!(!rt.state.folders.include_in_file);
    }
    let id = folders::list(&rt.state)[0].id.clone();
    rt.update(|s, _| {
        folders::delete(s, &id).unwrap();
    });

    for combined in [false, true] {
        if combined {
            rt.update(|s, _| {
                assert!(save(s, Change::Mono(true)));
                crate::home::library(&mut s.home, &[], featherplay_store::LibraryList::Playlists);
            });
        }
        settle(&mut rt);
        let before = rt.state.settings.clone();
        rt.click("pref-Settings file");
        rt.resolve_file_dialog(Some(path.clone())).unwrap();
        wait(&mut rt, |s| {
            matches!(s.preferences.file, Transfer::Review(..))
        });
        assert_eq!(rt.presented_focus_key(), Some("pref-no"));
        assert_eq!(folders::list(&rt.state).len(), 2);
        let Transfer::Review(_, _, question, _) = &rt.state.preferences.file else {
            unreachable!()
        };
        let detail = if combined {
            "Found 0 of 3 playlists"
        } else {
            "Missing playlists won’t appear."
        };
        assert!(
            question.contains("Create 1 folder")
                && question.contains("3 playlists")
                && question.contains(detail),
            "{question}"
        );
        rt.click("pref-apply-file");
        wait(&mut rt, |s| matches!(s.preferences.file, Transfer::Idle));
        assert_eq!(folders::list(&rt.state).len(), 3);
        assert!(folders::folder_of(&rt.state, "PLfolder0").is_some());
        assert_eq!(before != rt.state.settings, combined);
        // Let the previous notice finish leaving before aiming at the new one.
        for _ in 0..50 {
            rt.frame(1. / 60.);
        }
        assert!(rt.find("notice-undo").is_some(), "{:?}", rt.state.said());
        rt.click("notice-undo");
        wait(&mut rt, |s| matches!(s.preferences.file, Transfer::Idle));
        assert_eq!(
            folders::list(&rt.state).len(),
            2,
            "combined {combined}, {:?}",
            rt.state.said()
        );
        assert_eq!(rt.state.settings, before);
    }

    rt.click("pref-Settings file");
    rt.resolve_file_dialog(Some(path)).unwrap();
    wait(&mut rt, |s| {
        matches!(s.preferences.file, Transfer::Review(..))
    });
    rt.update(|s, _| {
        s.event(featherplay_controller::controller::UiEvent::Account { signed_in: false });
    });
    settle(&mut rt);
    assert!(matches!(rt.state.preferences.file, Transfer::Idle));
    assert!(rt.find("pref-apply-file").is_none());
    assert!(folders::list(&rt.state).is_empty());
}
