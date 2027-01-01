use std::fs;

use proptest::prelude::*;
use serde_json::{Value, json};

use super::*;
use crate::{DesktopLyrics, DiscordStatusText, DiscordTime, Paths};

fn different() -> Settings {
    Settings {
        language: "en".into(),
        theme: ThemeMode::Light,
        colour_theme: ColourTheme::Nord,
        accent: Accent::Custom,
        custom_accent: AccentColour(0x5050fc),
        theme_accent: false,
        frosted_glass: false,
        reduce_motion: ReduceMotion::On,
        zoom: 130,
        card_size: CardSize::Large,
        library_list_view: true,
        sidebar_collapsed: true,
        sidebar_short: true,
        sidebar_kind: SidebarKind::Artists,
        nowplaying_side_open: false,
        bar_visualizer: BarVisualizer::Line,
        shortcuts: false,
        continue_listening: false,
        settings_in_suggestions: false,
        tooltips: false,
        lyrics_size: LyricsSize::Small,
        lyrics_effects: false,
        prefer_song_versions: false,
        skip_non_music_in_radio: false,
        skip_disliked: false,
        skip_explicit: true,
        autoplay: false,
        streaming_quality: StreamingQuality::Standard,
        playback_speed: 125,
        pitch_follows_speed: true,
        skip_silence: SkipSilence::Everywhere,
        crossfade: 8,
        fade_on_skip: true,
        sleep_timer: true,
        sleep_fade: 30,
        keep_playing_on_output_device_change: true,
        keep_awake_on_speaker: false,
        volume_step: 2,
        equalizer: Equalizer::Custom,
        equalizer_bands: [-12, 4, 0, 3, 12],
        loudness: Loudness::Strong,
        match_volumes: false,
        mono: true,
        balance: -10,
        close_action: CloseAction::Tray,
        tray_click_opens_window: true,
        start_in_tray: true,
        notifications: true,
        hotkeys: Some(Hotkeys {
            play_pause: "Ctrl+Alt+Space".into(),
            next: "Ctrl+Alt+Right".into(),
            previous: "Ctrl+Alt+Left".into(),
        }),
        quick_search: true,
        quick_search_key: "Alt+Shift+Q".into(),
        find_speakers: false,
        scrobbling: false,
        lastfm_enabled: true,
        listenbrainz_enabled: true,
        scrobble_other_media: false,
        alternative_titles: false,
        alternative_artists: false,
        sponsorblock: false,
        discord: true,
        discord_options: DiscordOptions {
            auto_reconnect: false,
            clear_on_pause: false,
            clear_after_minutes: 20,
            time: DiscordTime::Off,
            status_text: DiscordStatusText::Artist,
            links: false,
            play_button: false,
            live_lyrics: true,
            lyric_status: true,
            romanize_lyrics: true,
            lyric_format: "♫ {lyrics}".into(),
            lyric_offset_ms: -1234,
            custom_app_id: "123456789012345678".into(),
        },
        lyrics: false,
        lyrics_lrclib: false,
        lyrics_word_timed: true,
        lyrics_translation: true,
        lyrics_translation_target: "en".into(),
        lyrics_romanization: true,
        mini_lyrics: true,
        mini_large: true,
        mini_corner: MiniCorner::TopLeft,
        desktop_lyrics: DesktopLyrics {
            on: true,
            locked: true,
            size: StripSize::Large,
            ..DesktopLyrics::default()
        },
        play_history: false,
        keep_listening_stats: false,
        shortcut_suggestions: false,
        check_for_updates: false,
        install_updates: false,
        listen_together_everyone: true,
        listen_together_skip_unplayable: true,
        renderer: Renderer::Software,
        system_title_bar: true,
        backdrop: Backdrop::Mica,
        ..Settings::default()
    }
}

#[test]
fn fresh_home_gets_only_portable_settings_and_undo_survives_restart() {
    let root = std::env::var_os("FEATHERPLAY_HOME")
        .map_or_else(
            || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp"),
            std::path::PathBuf::from,
        )
        .join(format!("portable-{}", std::process::id()));
    let original = Paths::from_home(&root.join("original"));
    let fresh = Paths::from_home(&root.join("fresh"));
    let file = root.join("featherplay-settings.json");
    let source = Settings {
        output_device: Some("private-device".into()),
        proxy: "http://proxy-user:proxy-password@private-host".into(),
        identity: Some("private-channel".into()),
        listen_together_name: "private-name".into(),
        listen_together_relay: "wss://private-room".into(),
        custom_theme: Some("private-file".into()),
        pins: [("private-account".into(), vec!["private-song".into()])].into(),
        local_api: true,
        amuse: true,
        dns_over_https: true,
        volume: 0.1,
        local_api_port: 15151,
        sign_in_browser: Some("private-browser".into()),
        desktop_lyrics: DesktopLyrics {
            hinted: true,
            place: Some(crate::StripPlace {
                x: 54321,
                bottom: 1,
                screen: [0, 0, 100, 100],
            }),
            ..different().desktop_lyrics
        },
        ..different()
    };
    source.save(&original).unwrap();
    // Plant synthetic credentials without touching the OS keyring. Even if
    // present in the local config, extra keys must not travel with it.
    let secrets = [
        "cookies",
        "lastfm_session",
        "lastfm_user",
        "lastfm_api_key",
        "lastfm_api_secret",
        "listenbrainz_token",
        "listenbrainz_user",
        "local_api_token",
        "proxy_auth",
        "history",
        "search",
        "played",
    ];
    let local = original.config.join("settings.toml");
    let mut planted = String::new();
    for key in secrets {
        planted.push_str(&format!("{key} = 'planted-{key}'\n"));
    }
    planted.push_str(&fs::read_to_string(&local).unwrap());
    fs::write(local, planted).unwrap();
    File::capture(&Settings::load(&original))
        .write(&file)
        .unwrap();
    let bytes = fs::read(&file).unwrap();
    for needle in [
        "private-",
        "proxy-user",
        "proxy-password",
        "54321",
        "planted-",
        "proxy",
        "local_api",
        "listen_together_relay",
        "dns_over_https",
        "cookies",
    ] {
        assert!(
            !bytes.windows(needle.len()).any(|w| w == needle.as_bytes()),
            "{needle}"
        );
    }
    let fields = serde_json::from_slice::<Value>(&bytes).unwrap();
    let default = serde_json::to_value(File::capture(&Settings::default()).document).unwrap();
    for (name, value) in fields["settings"].as_object().unwrap() {
        assert_ne!(
            value, &default["settings"][name],
            "unchanged fixture {name}"
        );
    }
    assert_eq!(
        fields["settings"]["discord_options"]["custom_app_id"],
        "123456789012345678"
    );
    assert_eq!(
        fields["settings"]["discord_options"]["lyric_format"],
        "♫ {lyrics}"
    );
    let saved = File::read(&file).unwrap();
    assert!(saved.omitted() && !saved.unknown);
    let mut settings = Settings::load(&fresh);
    let edit = saved.edit(&settings).unwrap();
    edit.apply(&mut settings);
    settings.save(&fresh).unwrap();
    let mut loaded = Settings::load(&fresh);
    assert_eq!(loaded, different());
    assert!(File::read(&file).unwrap().edit(&loaded).is_none());
    edit.reversed().apply(&mut loaded);
    loaded.save(&fresh).unwrap();
    assert_eq!(Settings::load(&fresh), Settings::default());
    fs::write(&file, vec![b' '; LIMIT + 1]).unwrap();
    assert!(matches!(File::read(&file), Err(Error::TooLarge)));
    fs::remove_dir_all(root).unwrap();
}

fn document() -> Value {
    serde_json::to_value(File::capture(&different()).document).unwrap()
}

#[test]
fn additional_keys_are_reported_but_never_applied_or_written_back() {
    let mut raw = document();
    raw["open"] = json!("https://example.invalid/");
    for key in ["local_api", "amuse", "output_device", "dns_over_https"] {
        raw["settings"][key] = json!(true);
    }
    raw["settings"]["proxy"] = json!("http://example.invalid");
    raw["settings"]["listen_together_relay"] = json!("wss://example.invalid");
    let file = File::decode(&serde_json::to_vec(&raw).unwrap()).unwrap();
    assert!(file.unknown);
    assert_eq!(serde_json::to_value(&file.document).unwrap(), document());
    let mut local = Settings::default();
    let edit = file.edit(&local).unwrap();
    edit.apply(&mut local);
    assert_eq!(local, different());
    local.zoom = 80;
    edit.reversed().apply(&mut local);
    assert_eq!(
        local,
        Settings {
            zoom: 80,
            ..Settings::default()
        }
    );
}

#[test]
fn a_local_palette_cannot_select_another_machines_theme() {
    let local = Settings::default();
    assert!(!File::capture(&local).omitted());
    let source = Settings {
        theme: ThemeMode::Light,
        colour_theme: ColourTheme::Custom,
        custom_theme: Some("private-file".into()),
        ..Settings::default()
    };
    let file = File::capture(&source);
    assert!(file.omitted());
    assert!(
        !serde_json::to_string(&file.document)
            .unwrap()
            .contains("private-file")
    );
    assert!(file.edit(&local).is_none());
}

#[test]
fn undo_recognises_system_contrast_even_after_a_desktop_change() {
    let mut here = Settings::default();
    let from = Settings {
        theme: ThemeMode::System,
        colour_theme: ColourTheme::HighContrastDark,
        ..Settings::default()
    };
    let edit = File::capture(&from).edit(&here).unwrap();
    edit.apply(&mut here);
    // The window follows this desktop. The stored choice still says dark.
    here.colour_theme = ColourTheme::HighContrastLight;
    edit.reversed().apply(&mut here);
    assert_eq!(here, Settings::default());
}

#[test]
fn malformed_numbers_types_and_duplicate_keys_are_rejected() {
    for speed in [json!(49), json!(201), json!(null)] {
        let mut raw = document();
        raw["settings"]["playback_speed"] = json!(100);
        raw["fine_speed"] = speed;
        assert!(matches!(
            File::decode(&serde_json::to_vec(&raw).unwrap()),
            Err(Error::Broken)
        ));
    }
    for (key, value) in [
        ("zoom", json!(99)),
        ("crossfade", json!(3)),
        ("sleep_fade", json!(50)),
        ("playback_speed", json!(0)),
        ("volume_step", json!(255)),
        ("balance", json!(-128)),
        ("equalizer_bands", json!([0, 0, 0, 0, 13])),
        ("theme", json!({"dark": null})),
        ("language", json!("../../elsewhere")),
        ("custom_accent", json!("oops")),
        (
            "lyrics_translation_target",
            json!("https://example.invalid"),
        ),
        ("lyrics_translation", json!("on")),
        ("discord_options", json!({"custom_app_id":"abc"})),
        ("discord_options", json!({"clear_after_minutes":1441})),
        ("discord_options", json!({"lyric_format":"invalid"})),
        ("discord_options", json!({"lyric_offset_ms":10001})),
        ("discord_options", json!({"time":"tomorrow"})),
        ("desktop_lyrics", json!({"on":"on"})),
        ("hotkeys", json!({"next":"Ctrl+K"})),
    ] {
        let mut raw = document();
        raw["settings"][key] = value;
        assert!(
            matches!(
                File::decode(&serde_json::to_vec(&raw).unwrap()),
                Err(Error::Broken)
            ),
            "{key}"
        );
    }
    let mut raw = document();
    let repeated = raw
        .to_string()
        .replace("\"zoom\":", "\"zoom\":120,\"zoom\":");
    assert!(matches!(
        File::decode(repeated.as_bytes()),
        Err(Error::Broken)
    ));
    raw["settings"] = json!(null);
    assert!(matches!(
        File::decode(&serde_json::to_vec(&raw).unwrap()),
        Err(Error::Broken)
    ));
}

#[test]
fn older_files_change_only_present_fields_and_never_accept_a_desktop_location() {
    let mut raw = document();
    raw["settings"] = json!({
        "mono": true,
        "desktop_lyrics": {"place":{"x":14}, "on":true},
        "discord_options": {"future":true, "links":true}
    });
    let mut here = Settings {
        mono: false,
        ..different()
    };
    let before = here.clone();
    let file = File::decode(&serde_json::to_vec(&raw).unwrap()).unwrap();
    assert!(file.unknown);
    let edit = file.edit(&here).unwrap();
    edit.apply(&mut here);
    let mut expected = before.clone();
    expected.mono = true;
    expected.discord_options.links = true;
    assert_eq!(here, expected);
    edit.reversed().apply(&mut here);
    assert_eq!(here, before);
}

#[test]
fn the_offline_controller_never_imports_services_or_credentials() {
    let mut here = Settings::default();
    let mut edit = File::capture(&different()).edit(&here).unwrap();
    edit.restrict_to_playback();
    edit.apply(&mut here);
    assert!(here.mono);
    assert!(!here.discord && !here.lastfm_enabled && !here.listenbrainz_enabled);
    assert_eq!(here.discord_options, DiscordOptions::default());
}

#[test]
fn playback_speed_loads_whole_percents_and_exports_a_known_fallback() {
    for (value, want) in [
        (49, 100),
        (50, 50),
        (93, 93),
        (107, 107),
        (200, 200),
        (201, 100),
    ] {
        let s: Settings = toml::from_str(&format!("playback_speed = {value}")).unwrap();
        assert_eq!(s.playback_speed, want, "{value}");
        let raw = serde_json::to_value(File::capture(&s).document).unwrap();
        assert!(
            Settings::SPEEDS
                .iter()
                .any(|&v| raw["settings"]["playback_speed"] == v)
        );
    }
}

proptest! {
    #[test]
    fn portable_choices_round_trip_and_reverse(
        bands in prop::array::uniform5(-12i8..=12),
        balance in -10i8..=10,
        zoom in prop::sample::select(Settings::ZOOMS.to_vec()),
        speed in 50u8..=200,
        streaming_quality in prop::sample::select(vec![StreamingQuality::Premium, StreamingQuality::High, StreamingQuality::Standard]),
        rgb in 0..=0xffffffu32,
        private in "private-.{0,40}",
    ) {
        let mut original = Settings { proxy: private.clone(), ..Settings::default() };
        let source = Settings {
            equalizer_bands: bands, balance, zoom, playback_speed: speed, streaming_quality,
            custom_accent: AccentColour(rgb), language: private, ..different()
        };
        let bytes = serde_json::to_vec(&File::capture(&source).document).unwrap();
        let edit = File::decode(&bytes).unwrap().edit(&original).unwrap();
        let start = original.clone();
        edit.apply(&mut original);
        prop_assert_eq!(&original, &Settings { language: "system".into(), proxy: start.proxy.clone(), ..source });
        edit.reversed().apply(&mut original);
        prop_assert_eq!(original, start);
    }

    #[test]
    fn rejected_files_cannot_yield_even_a_partial_edit(
        offset in any::<usize>(), version in 2u32.., junk in prop::collection::vec(any::<u8>(), 1..512),
        odd in prop_oneof![any::<i64>().prop_map(|n| json!([n])), any::<bool>().prop_map(|b| json!(b)), (-1e12f64..0.).prop_map(|n| json!(n))],
    ) {
        let mut raw = document();
        let bytes = serde_json::to_vec(&raw).unwrap();
        prop_assert!(File::decode(&bytes[..offset % bytes.len()]).is_err());
        prop_assert!(File::decode(&junk).is_err());
        prop_assert!(matches!(File::decode(&vec![0; LIMIT + junk.len()]), Err(Error::TooLarge)));
        raw["settings"]["balance"] = odd;
        prop_assert!(matches!(File::decode(&serde_json::to_vec(&raw).unwrap()), Err(Error::Broken)));
        raw["version"] = json!(version);
        prop_assert!(matches!(File::decode(&serde_json::to_vec(&raw).unwrap()), Err(Error::Newer)));
        raw["format"] = json!("other");
        prop_assert!(matches!(File::decode(&serde_json::to_vec(&raw).unwrap()), Err(Error::Foreign)));
    }
}

#[test]
fn capture_normalizes_lenient_settings_loaded_from_disk() {
    let root = std::env::var_os("FEATHERPLAY_HOME")
        .map_or_else(
            || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp"),
            std::path::PathBuf::from,
        )
        .join(format!("portable-lenient-{}", std::process::id()));
    let paths = Paths::from_home(&root);
    fs::create_dir_all(&paths.config).unwrap();
    let toml = concat!(
        "language = \"xx\"\n",
        "lyrics_translation_target = \"de\"\n",
        "[discord_options]\n",
        "custom_app_id = \" 123456789012345678 \"\n",
        "clear_after_minutes = 2000\n",
        "lyric_format = \"not-a-template\"\n",
        "lyric_offset_ms = 99999\n",
    );
    fs::write(paths.config.join("settings.toml"), toml).unwrap();
    let loaded = Settings::load(&paths);
    let out = root.join("lenient.json");
    File::capture(&loaded).write(&out).unwrap();
    let mut imported = Settings::default();
    File::read(&out)
        .unwrap()
        .edit(&imported)
        .unwrap()
        .apply(&mut imported);
    assert_eq!(imported.language, "system");
    assert_eq!(imported.lyrics_translation_target, TRANSLATION_FOLLOWS_APP);
    assert_eq!(imported.discord_options.custom_app_id, "123456789012345678");
    assert_eq!(
        imported.discord_options.clear_after_minutes,
        DiscordOptions::MAX_MINUTES
    );
    assert!(imported.discord_options.lyric_format.is_empty());
    assert_eq!(
        imported.discord_options.lyric_offset_ms,
        DiscordOptions::MAX_LYRIC_OFFSET_MS
    );

    // Invalid custom_app_id and pseudo-locale translation target normalize to defaults too.
    let bad = Settings {
        lyrics_translation_target: "qps-ploc".into(),
        discord_options: DiscordOptions {
            custom_app_id: "not-digits".into(),
            ..DiscordOptions::default()
        },
        ..Settings::default()
    };
    File::capture(&bad).write(&out).unwrap();
    assert!(
        File::read(&out)
            .unwrap()
            .edit(&Settings::default())
            .is_none()
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn portable_folders_are_off_by_default_omit_account_data_and_merge_with_undo() {
    let root = std::env::var_os("FEATHERPLAY_HOME")
        .map_or_else(
            || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp"),
            std::path::PathBuf::from,
        )
        .join(format!("portable-folders-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let default_out = root.join("default.json");
    let opted_out = root.join("with-folders.json");

    let source_settings = Settings {
        identity: Some("0/100000000000000000002".into()),
        ..different()
    };
    let mut source_folders = AccountFolders::default();
    let work = source_folders.create("Work", None).unwrap();
    source_folders.put_playlist(&work, "PLalpha", None).unwrap();
    source_folders.set_open(&work, false).unwrap();

    // Off by default: capture() writes no playlist_folders key.
    File::capture(&source_settings).write(&default_out).unwrap();
    let default_bytes = fs::read(&default_out).unwrap();
    let default_json: Value = serde_json::from_slice(&default_bytes).unwrap();
    assert!(default_json.get("playlist_folders").is_none());
    assert!(File::read(&default_out).unwrap().folders().is_empty());

    // Opt-in: only folder names and bare playlist IDs travel, never account/owner/open/id.
    File::capture_with_folders(&source_settings, &source_folders)
        .write(&opted_out)
        .unwrap();
    let opted_bytes = fs::read(&opted_out).unwrap();
    let opted_text = String::from_utf8(opted_bytes).unwrap();
    for forbidden in [
        "owner_secret_hash",
        "100000000000000000002",
        "\"open\"",
        "\"f1\"",
    ] {
        assert!(!opted_text.contains(forbidden), "{forbidden}");
    }
    let loaded = File::read(&opted_out).unwrap();
    assert!(!loaded.unknown);
    assert_eq!(
        loaded.folders(),
        &[PortableFolder {
            name: "Work".into(),
            playlists: vec!["PLalpha".into()],
        }]
    );

    // Loading merges without deleting existing local folders or playlists, and can be undone.
    let mut local = AccountFolders::default();
    let keep = local.create("Keep", None).unwrap();
    local.put_playlist(&keep, "PLlocal", None).unwrap();
    let before = local.clone();
    let plan = local.plan_import(loaded.folders()).unwrap().unwrap();
    assert_eq!((plan.added_folders, plan.added_playlists), (1, 1));
    assert!(local.apply_import(plan).unwrap());
    assert_eq!(local.len(), 2);
    assert_eq!(local.folder(&keep).unwrap().playlists, ["PLlocal"]);
    assert_eq!(local.folders()[1].name, "Work");
    assert_eq!(local.folders()[1].playlists, ["PLalpha"]);
    local = before.clone();
    assert_eq!(local, before);

    // Reject malformed portable folder sections cleanly.
    for bad_folders in [
        json!(null),
        json!([{"name": "A", "playlists": ["PL1"], "account": "me"}]),
        json!([{"name": "  ", "playlists": []}]),
        json!([{"name": "A", "playlists": ["LM"]}]),
        json!([
            {"name": "A", "playlists": ["PLdup"]},
            {"name": "B", "playlists": ["PLdup"]}
        ]),
    ] {
        let mut raw = document();
        raw["playlist_folders"] = bad_folders;
        assert!(matches!(
            File::decode(&serde_json::to_vec(&raw).unwrap()),
            Err(Error::Broken)
        ));
    }

    // Oversized opt-in export is refused with FileTooLarge, never cut short.
    let mut huge = AccountFolders::default();
    let seed = vec![PortableFolder {
        name: "Huge".into(),
        playlists: (0..600usize).map(|i| format!("PL{i:0120}")).collect(),
    }];
    let plan = huge.plan_import(&seed).unwrap().unwrap();
    assert!(huge.apply_import(plan).unwrap());
    let big_file = File::capture_with_folders(&different(), &huge);
    let err = big_file.write(&root.join("too-big.json")).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::FileTooLarge);
    assert!(!root.join("too-big.json").exists());
    fs::remove_dir_all(root).unwrap();
}
