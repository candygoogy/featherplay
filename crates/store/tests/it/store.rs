use std::ffi::OsString;
use std::fs;
use std::time::Duration;

use featherplay_core::model::{
    AlbumId, AlbumRef, ArtistId, ArtistRef, LikeStatus, RepeatMode, Session, SessionPosition,
    Track, TrackId, VideoType,
};
use featherplay_core::player::{Input, PlaybackPrefs, Player, Status};
use featherplay_store::settings::SCHEMA;
use featherplay_store::{
    Accent, AccentColour, Backdrop, BarVisualizer, CardSize, CloseAction, ColourTheme,
    DesktopLyrics, DiscordOptions, DiscordStatusText, DiscordTime, Equalizer, Hotkeys, Loudness,
    LyricsSize, MiniCorner, MiniPlace, Paths, Renderer, Settings, SidebarKind, SkipSilence,
    StreamingQuality, StripPlace, StripSize, TRANSLATION_FOLLOWS_APP, ThemeMode, WindowPlace,
    load_client_version, load_session, read_sealed, save_client_version, save_session,
    save_session_position, write_atomic, write_sealed,
};

use crate::home::{self, TestHome};

const EPISODES_012: &[u8] = br#"[{"owner":"signed-out","id":"audio000001","position_ms":32100},{"owner":"2","id":"audio000001","position_ms":73001}]"#;

#[test]
fn episode_files_from_012_open_unchanged() {
    let paths = TestHome::new("episodes-upgrade");
    let paths = paths.paths();
    fs::create_dir_all(&paths.config).unwrap();
    let file = paths.config.join("episodes.json");
    fs::write(&file, EPISODES_012).unwrap();
    let marks = featherplay_store::episodes::load(&paths);
    assert_eq!(fs::read(&file).unwrap(), EPISODES_012);
    assert_eq!(serde_json::to_vec(&marks).unwrap(), EPISODES_012);
}

#[test]
fn damaged_episode_rows_and_cards_leave_other_positions_readable() {
    use featherplay_store::episodes;
    use serde_json::json;

    let home = TestHome::new("episodes-damage");
    let paths = home.paths();
    fs::create_dir_all(&paths.config).unwrap();
    let file = paths.config.join("episodes.json");
    let mut card = song("a", "One");
    card.video_type = VideoType::Episode;
    let mut rows = json!([
        {"owner":"signed-out","id":"a","position_ms":11000,"card":card},
        {"owner":"2","id":"b","position_ms":"?"},
        {"owner":"2","id":"c","position_ms":22000,"card":false},
        {"owner":"2","id":"d","position_ms":0,"played":true}
    ]);
    rows[0]["card"]["episode"] = json!({"show":{}});
    let bytes = serde_json::to_vec(&rows).unwrap();
    fs::write(&file, &bytes).unwrap();
    let marks = episodes::load(&paths);
    let guest = marks.progress("signed-out");
    assert_eq!(guest.position(&card.id), Some(Duration::from_secs(11)));
    assert_eq!(guest.recent[0].title, "One");
    let other = marks.progress("2");
    assert_eq!(other.position(&TrackId("b".into())), None);
    assert_eq!(
        other.position(&TrackId("c".into())),
        Some(Duration::from_secs(22))
    );
    assert!(other.played(&TrackId("d".into())));
    assert_eq!(fs::read(&file).unwrap(), bytes);
    episodes::save(&marks, &paths).unwrap();
    assert_eq!(episodes::load(&paths), marks);
}

#[test]
fn signing_out_removes_damaged_episode_copies_even_without_a_current_file() {
    use featherplay_store::episodes;
    let home = TestHome::new("episodes-sign-out");
    let p = home.paths();
    fs::create_dir_all(&p.config).unwrap();
    let file = p.config.join("episodes.json");
    let copy = p.config.join("episodes.json.broken-20261228-100000");
    let other = p.config.join("session.json.broken-20261228-100000");
    fs::write(&other, "keep").unwrap();
    for current in [true, false] {
        fs::write(&copy, EPISODES_012).unwrap();
        if current {
            fs::write(&file, EPISODES_012).unwrap();
        } else {
            assert!(!file.exists());
        }
        episodes::invalidate(&p).unwrap();
        assert!(home::named(&p.config, "episodes.json.broken-").is_empty());
        assert_eq!(fs::read_to_string(&other).unwrap(), "keep");
        if current {
            let marks = episodes::load(&p);
            let id = TrackId("audio000001".into());
            assert_eq!(marks.progress("2").position(&id), None);
            assert_eq!(
                marks.progress("signed-out").position(&id),
                Some(Duration::from_millis(32100))
            );
            assert_eq!(
                fs::read(&file).unwrap(),
                serde_json::to_vec(&marks).unwrap()
            );
            assert!(!p.config.join("episodes.invalid").exists());
            fs::remove_file(&file).unwrap();
        }
    }
}

#[cfg(windows)]
#[test]
fn a_locked_episode_copy_is_reported_and_removed_on_the_next_load() {
    use featherplay_store::episodes;
    use std::os::windows::fs::OpenOptionsExt;

    let home = TestHome::new("episodes-locked");
    let p = home.paths();
    fs::create_dir_all(&p.config).unwrap();
    let copy = p.config.join("episodes.json.broken-20261228-010101");
    fs::write(&copy, br#"[{"title":"Private episode"}"#).unwrap();
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&copy)
        .unwrap();
    let result = episodes::invalidate(&p);
    episodes::save(&Default::default(), &p).unwrap();
    assert!(copy.exists());
    drop(held);
    assert_eq!(episodes::load(&p), Default::default());
    assert!(!copy.exists(), "an old copy survived the next load");
    assert!(
        result.is_err(),
        "sign-out reported success while the file was in use"
    );
}

#[test]
fn episode_files_written_here_keep_offsets_for_012() {
    // v0.12.0's Mark and its position check. Unknown fields were ignored.
    #[derive(serde::Deserialize, serde::Serialize)]
    struct OldMark {
        owner: String,
        id: TrackId,
        position_ms: u64,
    }
    let home = TestHome::new("episodes-downgrade");
    let paths = home.paths();
    fs::create_dir_all(&paths.config).unwrap();
    let file = paths.config.join("episodes.json");
    fs::write(&file, EPISODES_012).unwrap();
    let mut rows: Vec<serde_json::Value> =
        serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    rows.push(serde_json::json!({"owner":"2","id":"audio000002","position_ms":0,"played":true}));
    rows.push(serde_json::json!({"owner":"2","id":"audio000003","position_ms":0}));
    let marks = serde_json::from_value(serde_json::Value::Array(rows)).unwrap();
    featherplay_store::episodes::save(&marks, &paths).unwrap();
    let mut old: Vec<OldMark> = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    assert_eq!(old.len(), 3, "only explicitly finished zeroes survive");
    old.retain(|m| (1..=7 * 24 * 60 * 60 * 1000).contains(&m.position_ms));
    assert_eq!(serde_json::to_vec(&old).unwrap(), EPISODES_012);
}

#[test]
fn episode_show_speeds_are_bounded_and_do_not_spend_012_offsets() {
    use featherplay_core::model::PlaylistId;
    let home = TestHome::new("episodes-show-speeds");
    let paths = home.paths();
    let mut rows: Vec<serde_json::Value> = serde_json::from_slice(EPISODES_012).unwrap();
    for i in 0..80 {
        rows.push(serde_json::json!({"owner":"2","id":format!("MPSPPL{i}"),"position_ms":0,"show_speed":150}));
    }
    for (id, speed) in [
        ("MPSPPL79", 125),
        ("MPSPPL79", 999),
        ("bad", 125),
        ("MPSP", 100),
    ] {
        rows.push(serde_json::json!({"owner":"2","id":id,"position_ms":0,"show_speed":speed}));
    }
    let marks = serde_json::from_value(serde_json::Value::Array(rows)).unwrap();
    featherplay_store::episodes::save(&marks, &paths).unwrap();
    let saved = featherplay_store::episodes::load(&paths);
    let view = saved.progress("2");
    assert_eq!(view.speeds.len(), 64);
    assert_eq!(view.speeds.get(&PlaylistId("MPSPPL79".into())), Some(&125));
    assert_eq!(view.position(&TrackId("MPSPPL79".into())), None);
    let bytes = fs::read(paths.config.join("episodes.json")).unwrap();
    let mut old: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
    old.retain(|row| row["position_ms"].as_u64().unwrap() > 0);
    assert_eq!(
        old,
        serde_json::from_slice::<Vec<serde_json::Value>>(EPISODES_012).unwrap()
    );
}

#[test]
fn escaped_episode_keys_fit_without_evicting_any_offsets() {
    let home = TestHome::new("episodes-escaped");
    let paths = home.paths();
    let owner = "\0".repeat(64);
    let id = |i| format!("{}{:04}", "\r".repeat(124), i);
    let rows: Vec<_> = (0..1300)
        .map(|i| {
            serde_json::json!({
                "owner":owner,"id":id(i),"position_ms":if i<256 {1234} else {0},"played":i>=256
            })
        })
        .collect();
    let marks = serde_json::from_value(serde_json::Value::Array(rows)).unwrap();
    featherplay_store::episodes::save(&marks, &paths).unwrap();
    let file = paths.config.join("episodes.json");
    assert!(fs::metadata(&file).unwrap().len() <= 512 * 1024);
    let entries: Vec<serde_json::Value> =
        serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(
        entries.iter().filter(|r| r["position_ms"] == 1234).count(),
        256
    );
    assert_eq!(entries.last().unwrap()["id"], id(1299));
    assert!(entries[256]["played"].as_bool().unwrap());
    assert_ne!(entries[256]["id"], id(300));
}

#[test]
fn unreadable_episode_data_is_replaced_without_keeping_a_private_copy() {
    let home = TestHome::new("episodes-bounds");
    let paths = home.paths();
    let file = paths.config.join("episodes.json");
    fs::create_dir_all(&paths.config).unwrap();
    for data in [
        br#"[{"title":"Private episode"}"#.to_vec(),
        vec![0; 512 * 1024 + 1],
    ] {
        fs::write(&file, data).unwrap();
        let marks = featherplay_store::episodes::load(&paths);
        assert_eq!(marks, Default::default());
        assert!(home::named(&paths.config, "episodes.json.broken-").is_empty());
        assert_eq!(fs::read(&file).unwrap(), b"[]");
        featherplay_store::episodes::save(&marks, &paths).unwrap();
        assert!(file.metadata().unwrap().len() < 512 * 1024);
    }
}

#[test]
fn settings_defaults_when_missing() {
    let home = TestHome::new("settings-defaults");
    let s = Settings::load(&home.paths());
    assert_eq!(
        s,
        Settings {
            schema: SCHEMA,
            close_action: CloseAction::Ask,
            tray_notice_shown: false,
            notifications: false,
            hotkeys: None,
            quick_search: false,
            quick_search_key: "Ctrl+Alt+K".into(),
            output_device: None,
            keep_playing_on_output_device_change: false,
            find_speakers: true,
            keep_awake_on_speaker: true,
            volume: 0.7,
            queue_open: false,
            nowplaying_side_open: true,
            sidebar_collapsed: false,
            sidebar_short: false,
            sidebar_kind: SidebarKind::Playlists,
            bar_visualizer: BarVisualizer::Off,
            scrobbling: true,
            lastfm_enabled: false,
            listenbrainz_enabled: false,
            scrobble_other_media: true,
            alternative_titles: true,
            alternative_artists: true,
            sponsorblock: true,
            discord: false,
            prefer_song_versions: true,
            skip_non_music_in_radio: true,
            accent: Accent::Cover,
            custom_accent: AccentColour::default(),
            theme_accent: true,
            theme: ThemeMode::Dark,
            colour_theme: ColourTheme::Default,
            custom_theme: None,
            discord_options: DiscordOptions {
                auto_reconnect: true,
                clear_on_pause: true,
                clear_after_minutes: 1,
                time: DiscordTime::Bar,
                status_text: DiscordStatusText::Title,
                links: true,
                play_button: true,
                live_lyrics: false,
                lyric_status: false,
                romanize_lyrics: false,
                lyric_format: String::new(),
                lyric_offset_ms: 0,
                custom_app_id: String::new(),
            },
            identity: None,
            play_history: true,
            sign_in_browser: None,
            lyrics: true,
            lyrics_lrclib: true,
            lyrics_word_timed: false,
            lyrics_translation: false,
            lyrics_translation_target: TRANSLATION_FOLLOWS_APP.into(),
            lyrics_romanization: false,
            desktop_lyrics: DesktopLyrics::default(),
            mini_lyrics: false,
            mini_large: false,
            mini_place: None,
            mini_corner: MiniCorner::Tray,
            library_list_view: false,
            autoplay: true,
            pins: Default::default(),
            check_for_updates: true,
            install_updates: true,
            local_api: false,
            local_api_port: 26538,
            amuse: false,
            listen_together_relay: Settings::LISTEN_TOGETHER_RELAY.into(),
            listen_together_name: String::new(),
            listen_together_everyone: false,
            listen_together_skip_unplayable: false,
            language: "system".into(),
            volume_step: 5,
            skip_disliked: true,
            skip_explicit: false,
            streaming_quality: StreamingQuality::High,
            tray_click_opens_window: false,
            start_in_tray: false,
            renderer: Renderer::Gpu,
            equalizer: Equalizer::Off,
            equalizer_bands: [0; 5],
            loudness: Loudness::Off,
            match_volumes: true,
            skip_silence: SkipSilence::Off,
            crossfade: 0,
            fade_on_skip: false,
            playback_speed: 100,
            pitch_follows_speed: false,
            sleep_timer: false,
            sleep_fade: 20,
            tooltips: true,
            system_title_bar: false,
            backdrop: Backdrop::Solid,
            frosted_glass: true,
            lyrics_effects: true,
            dns_over_https: false,
            proxy: String::new(),
            use_saved_proxy_auth: true,
            settings_in_suggestions: true,
            shortcuts: true,
            continue_listening: true,
            shortcut_suggestions: true,
            keep_listening_stats: true,
            listening_stats_unknown: false,
            lyrics_size: LyricsSize::Medium,
            card_size: CardSize::Standard,
            zoom: 100,
            reduce_motion: featherplay_store::ReduceMotion::System,
            mono: false,
            balance: 0,
            main_window: None,
        }
    );
    assert_eq!(s, Settings::default());

    s.save(&home.paths()).unwrap();
    let text = settings_text(&home.paths());
    assert!(!text.contains("pins"), "{text}");
}

/// Settings with every key changed from its default.
fn every_setting_changed() -> Settings {
    Settings {
        schema: SCHEMA,
        close_action: CloseAction::Tray,
        tray_notice_shown: true,
        notifications: true,
        hotkeys: Some(Hotkeys {
            play_pause: "Ctrl+Alt+Space".into(),
            next: "Ctrl+Alt+Right".into(),
            previous: "Ctrl+Alt+Left".into(),
        }),
        quick_search: true,
        quick_search_key: "Ctrl+Shift+Space".into(),
        output_device: Some("Speakers (Realtek(R) Audio) ♪".into()),
        keep_playing_on_output_device_change: true,
        find_speakers: false,
        keep_awake_on_speaker: false,
        volume: 0.25,
        queue_open: true,
        nowplaying_side_open: false,
        sidebar_collapsed: true,
        sidebar_short: true,
        sidebar_kind: SidebarKind::Artists,
        bar_visualizer: BarVisualizer::Line,
        scrobbling: false,
        lastfm_enabled: true,
        listenbrainz_enabled: true,
        scrobble_other_media: false,
        alternative_titles: false,
        alternative_artists: false,
        sponsorblock: false,
        discord: true,
        prefer_song_versions: false,
        skip_non_music_in_radio: false,
        accent: Accent::Teal,
        custom_accent: AccentColour(0x3A7BFF),
        theme_accent: false,
        theme: ThemeMode::Light,
        colour_theme: ColourTheme::CatppuccinMocha,
        custom_theme: Some("pink".into()),
        discord_options: DiscordOptions {
            auto_reconnect: false,
            clear_on_pause: false,
            clear_after_minutes: 25,
            time: DiscordTime::Elapsed,
            status_text: DiscordStatusText::Artist,
            links: false,
            play_button: false,
            live_lyrics: true,
            lyric_status: true,
            romanize_lyrics: true,
            lyric_format: "🎧 {lyrics} • {artist}".into(),
            lyric_offset_ms: -350,
            custom_app_id: "123456789012345678".into(),
        },
        identity: Some("0/100000000000000000002".into()),
        sign_in_browser: Some("brave".into()),
        lyrics: false,
        lyrics_lrclib: false,
        lyrics_word_timed: true,
        lyrics_translation: true,
        lyrics_translation_target: "pt-BR".into(),
        lyrics_romanization: true,
        desktop_lyrics: DesktopLyrics {
            on: true,
            locked: true,
            size: StripSize::Small,
            place: Some(StripPlace {
                x: -960,
                bottom: 1000,
                screen: [-1920, 0, 0, 1032],
            }),
            hinted: true,
        },
        mini_lyrics: true,
        mini_large: true,
        mini_place: Some(MiniPlace {
            top: true,
            left: false,
            gaps: [120.5, 8.0],
            high: 210.0,
            screen: r"\\.\DISPLAY2".into(),
            bounds: [-1920, 0, 1920, 1080],
        }),
        mini_corner: MiniCorner::TopLeft,
        library_list_view: true,
        autoplay: false,
        // Per identity, the cookies' own ("") included.
        pins: [
            (
                String::new(),
                vec!["album:MPREb_x".into(), "playlist:PLa".into()],
            ),
            ("0/123".into(), vec!["artist:UCx".into()]),
        ]
        .into(),
        play_history: false,
        check_for_updates: false,
        install_updates: false,
        local_api: true,
        local_api_port: 31000,
        amuse: true,
        listen_together_relay: "http://127.0.0.1:8787".into(),
        listen_together_name: "Ana".into(),
        listen_together_everyone: true,
        listen_together_skip_unplayable: true,
        language: "de".into(),
        volume_step: 2,
        skip_disliked: false,
        skip_explicit: true,
        streaming_quality: StreamingQuality::Standard,
        tray_click_opens_window: true,
        start_in_tray: true,
        renderer: Renderer::Software,
        equalizer: Equalizer::Custom,
        equalizer_bands: [6, -2, 0, 3, 12],
        loudness: Loudness::Light,
        match_volumes: false,
        skip_silence: SkipSilence::Everywhere,
        crossfade: 12,
        fade_on_skip: true,
        playback_speed: 125,
        pitch_follows_speed: true,
        sleep_timer: true,
        sleep_fade: 0,
        tooltips: false,
        system_title_bar: true,
        backdrop: Backdrop::MicaAlt,
        frosted_glass: false,
        lyrics_effects: false,
        dns_over_https: true,
        proxy: "socks5://127.0.0.1:1080".into(),
        use_saved_proxy_auth: false,
        settings_in_suggestions: false,
        shortcuts: false,
        continue_listening: false,
        shortcut_suggestions: false,
        keep_listening_stats: false,
        listening_stats_unknown: false,
        lyrics_size: LyricsSize::Large,
        card_size: CardSize::Compact,
        zoom: 130,
        reduce_motion: featherplay_store::ReduceMotion::On,
        mono: true,
        balance: -3,
        main_window: Some(WindowPlace {
            width: 1101.33,
            height: 744.67,
            position: Some([-1890.5, 12.0]),
            scale: 1.5,
            maximised: true,
            monitor: Some([-2880, 0, 0, 1620]),
        }),
    }
}

fn config_names(p: &Paths) -> Vec<OsString> {
    fs::read_dir(&p.config)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect()
}

#[test]
fn settings_roundtrip() {
    let home = TestHome::new("settings-roundtrip");
    let p = home.paths();
    let s = every_setting_changed();
    s.save(&p).unwrap();
    assert!(p.config.join("settings.toml").is_file());
    assert_eq!(Settings::load(&p), s);

    // Saving again replaces the file and leaves no temp files behind.
    let s2 = Settings {
        volume: 1.0,
        hotkeys: None,
        ..s
    };
    s2.save(&p).unwrap();
    assert_eq!(Settings::load(&p), s2);
    assert_eq!(config_names(&p), ["settings.toml"]);
}

/// Writes `text` as the settings file and loads it.
#[track_caller]
fn load_text(p: &Paths, text: &str) -> Settings {
    fs::create_dir_all(&p.config).unwrap();
    fs::write(p.config.join("settings.toml"), text).unwrap();
    Settings::load(p)
}

/// A file from before the sidebar's list was remembered has the whole one, and
/// a kind that this build does not know is the first.
#[test]
fn an_older_file_has_the_whole_list_in_the_sidebar() {
    let home = TestHome::new("settings-sidebar-list");
    let p = home.paths();
    let old = load_text(&p, "schema = 3\nsidebar_collapsed = true\n");
    assert!(old.sidebar_collapsed && !old.sidebar_short);
    assert_eq!(old.sidebar_kind, SidebarKind::Playlists);
    let odd = load_text(&p, "sidebar_short = true\nsidebar_kind = \"shows\"\n");
    assert!(odd.sidebar_short);
    assert_eq!(odd.sidebar_kind, SidebarKind::Playlists);
}

/// Catppuccin's Macchiato and Frappé were dropped before a release: a file naming one reads
/// as Mocha, and the visualizer's setting reads back as written. A test build's accent
/// "theme" reads as from the cover, the theme's own accent being `theme_accent`.
#[test]
fn a_dropped_theme_reads_as_mocha() {
    let home = TestHome::new("settings-dropped-theme");
    let paths = home.paths();
    for old in [
        "catppuccin-macchiato",
        "catppuccin-frappe",
        "catppuccin-mocha",
    ] {
        let s = load_text(
            &paths,
            &format!(
                "colour_theme = \"{old}\"
bar_visualizer = \"line\"
"
            ),
        );
        assert_eq!(s.colour_theme, ColourTheme::CatppuccinMocha, "{old}");
        assert_eq!(s.bar_visualizer, BarVisualizer::Line);
        assert_eq!(s.accent, Accent::Cover);
        assert!(s.theme_accent, "on unless the file says otherwise");
    }
}

/// 0.9.1's keys (the theme, its file, the visualizer, the theme's accent) came with schema 2,
/// and `use_saved_proxy_auth` with schema 4: to 0.9.0 and 0.11.1, which write schemas 1 and 3,
/// this build's file is a newer one, and their `save` keeps the keys they don't know (`saving_over_a_newer_file_keeps_its_schema_and_unknown_keys`
/// is that path).
#[test]
fn an_older_build_keeps_the_keys_it_does_not_know() {
    let home = TestHome::new("settings-schema-2-older-save");
    let paths = home.paths();
    let ours = Settings {
        colour_theme: ColourTheme::Nord,
        custom_theme: Some("pink".into()),
        bar_visualizer: BarVisualizer::Line,
        theme_accent: false,
        use_saved_proxy_auth: false,
        mini_place: Some(MiniPlace {
            top: false,
            left: true,
            gaps: [40.0, 8.0],
            high: 210.0,
            screen: "DP-1".into(),
            bounds: [0, 0, 1920, 1080],
        }),
        mini_corner: MiniCorner::BottomLeft,
        ..Settings::default()
    };
    ours.save(&paths).expect("save");
    let file = settings_file(&paths);
    // An older `save` keeps a file's unknown keys only when its schema is above its own.
    assert_eq!(file["schema"].as_integer(), Some(i64::from(SCHEMA)));
    assert!(
        file["schema"].as_integer() > Some(3),
        "0.11.1 would drop the keys"
    );
    for key in [
        "colour_theme",
        "custom_theme",
        "bar_visualizer",
        "theme_accent",
        "mini_place",
        "mini_corner",
        "use_saved_proxy_auth",
    ] {
        assert!(file.contains_key(key), "{key} isn't written");
    }
}

/// A value this build can't use (a hand edit, a newer featherplay's) takes that key's
/// default, and the rest of the file loads: each file below starts `volume = 0.5`.
///
/// Where the key's default is its type's, `salvage` alone would give the same; the rows
/// that pin the `lenient` readers are the quick search key (its type's default, "", not
/// the setting's) and the numbers checked against their choices (port, volume step,
/// equalizer bands, crossfade, speed, sleep fade).
#[test]
fn a_bad_value_takes_its_keys_default_and_the_rest_loads() {
    let home = TestHome::new("settings-bad-values");
    let p = home.paths();
    let d = Settings::default;
    let mut cases: Vec<(String, Settings)> = vec![
        (
            "quick_search = \"yes\"\nquick_search_key = { keys = [\"Ctrl\", \"K\"] }".into(),
            Settings {
                quick_search_key: String::new(),
                ..d()
            },
        ),
        (
            "discord = true".into(),
            Settings {
                discord: true,
                ..d()
            },
        ),
        (
            "discord = true

[discord_options]
time = \"sideways\"
status_text = \"artist\"
clear_after_minutes = 3"
                .into(),
            Settings {
                discord: true,
                discord_options: DiscordOptions {
                    status_text: DiscordStatusText::Artist,
                    clear_after_minutes: 3,
                    ..DiscordOptions::default()
                },
                ..d()
            },
        ),
        ("close_action = \"minimize\"".into(), d()),
        ("accent = \"plaid\"".into(), d()),
        (
            "accent = \"custom\"\ncustom_accent = \"blue\"".into(),
            Settings {
                accent: Accent::Custom,
                ..d()
            },
        ),
        ("skip_silence = \"always\"".into(), d()),
        ("crossfade = 7".into(), d()),
        ("playback_speed = 25".into(), d()),
        ("pitch_follows_speed = 1".into(), d()),
    ];
    for bad in ["80", "70000", "-1", "\"high\""] {
        cases.push((
            format!("local_api = true\nlocal_api_port = {bad}"),
            Settings {
                local_api: true,
                ..d()
            },
        ));
    }
    for bad in ["0", "3", "-1", "300", "2.5", "\"ten\""] {
        cases.push((format!("volume_step = {bad}"), d()));
    }
    for bad in ["\"lossless\"", "\"High\"", "3", "true"] {
        cases.push((format!("streaming_quality = {bad}"), d()));
    }
    // Out of range bands load clamped; anything but five numbers loads flat. An unknown
    // choice loads as Off.
    for (bands, want) in [
        ("[20, -30, 1, 2, 3]", [12, -12, 1, 2, 3]),
        ("[1, 2, 3]", [0; 5]),
        ("\"loud\"", [0; 5]),
        ("[1, 2, \"x\", 4, 5]", [0; 5]),
    ] {
        cases.push((
            format!("equalizer = \"party\"\nequalizer_bands = {bands}\nloudness = 3"),
            Settings {
                equalizer_bands: want,
                ..d()
            },
        ));
    }
    // A fade no build offers, a negative one, one too large for a byte, the wrong types.
    for (timer, fade) in [
        ("true", "15"),
        ("true", "-10"),
        ("true", "100000"),
        ("\"yes\"", "\"20 s\""),
        ("3", "[30]"),
    ] {
        cases.push((
            format!("sleep_timer = {timer}\nsleep_fade = {fade}"),
            Settings {
                sleep_timer: timer == "true",
                ..d()
            },
        ));
    }
    for bad in ["\"huge\"", "7", "true"] {
        cases.push((format!("lyrics_size = {bad}"), d()));
    }
    for bad in ["\"tiny\"", "\"Standard\"", "2", "true"] {
        cases.push((format!("card_size = {bad}"), d()));
    }
    for bad in ["\"yes\"", "1", "[true]"] {
        cases.push((format!("start_in_tray = {bad}"), d()));
    }
    for bad in ["\"vulkan\"", "1", "true"] {
        cases.push((format!("renderer = {bad}"), d()));
    }
    for bad in ["\"glass\"", "\"mica_alt\"", "2", "true"] {
        cases.push((format!("backdrop = {bad}"), d()));
    }
    for bad in ["\"yes\"", "1", "[false]"] {
        cases.push((format!("frosted_glass = {bad}"), d()));
        cases.push((format!("lyrics_effects = {bad}"), d()));
        cases.push((
            format!("keep_listening_stats = {bad}"),
            Settings {
                keep_listening_stats: false,
                listening_stats_unknown: true,
                ..d()
            },
        ));
    }
    for (text, want) in cases {
        let want = Settings {
            volume: 0.5,
            ..want
        };
        assert_eq!(
            load_text(&p, &format!("volume = 0.5\n{text}\n")),
            want,
            "{text}"
        );
    }
}

#[test]
fn settings_unknown_keys_ignored_and_bad_file_falls_back_to_defaults() {
    let home = TestHome::new("settings-bad");
    let p = home.paths();
    let text = "volume = 0.3\nfuture_key = \"x\"\n\n[future_table]\na = 1\n";
    assert_eq!(
        load_text(&p, text),
        Settings {
            volume: 0.3,
            ..Settings::default()
        }
    );

    for bad in ["this is = = not toml [", "", " \r\n\t\n"] {
        assert_eq!(load_text(&p, bad), quiet_settings(), "{bad:?}");
    }
    assert_eq!(load_text(&p, "volume = \"loud\"\n"), Settings::default());
}

#[test]
fn discord_lyrics_are_private_on_upgrade_and_keep_the_file_format() {
    let home = TestHome::new("discord-lyrics-upgrade");
    let p = home.paths();
    let mut settings = load_text(
        &p,
        "schema = 4\ndiscord = true\n[discord_options]\nstatus_text = 'artist'\n",
    );
    let o = &mut settings.discord_options;
    assert!(!o.live_lyrics && !o.romanize_lyrics && !o.lyric_status);
    assert_eq!(o.status_text, DiscordStatusText::Artist);
    o.live_lyrics = true;
    o.lyric_status = true;
    settings.save(&p).unwrap();
    let saved = settings_file(&p);
    // 0.12 saving over a higher number would bring back a cleared account and pins.
    assert_eq!(saved["schema"].as_integer(), Some(4));
    let options = &saved["discord_options"];
    assert_eq!(options["status_text"].as_str(), Some("artist"));
    assert_eq!(options["lyric_status"].as_bool(), Some(true));
    assert_eq!(Settings::load(&p), settings);
}

#[test]
fn discord_pause_timeout_is_clamped() {
    let mut o = DiscordOptions::default();
    assert_eq!(o.clear_after(), Some(Duration::from_secs(60)));
    o.clear_after_minutes = 0;
    assert_eq!(o.clear_after(), Some(Duration::ZERO), "right away");
    o.clear_after_minutes = u32::MAX;
    assert_eq!(o.clear_after(), Some(Duration::from_secs(24 * 3600)));
    o.clear_on_pause = false;
    assert_eq!(o.clear_after(), None);
}

/// Only a pre-schema-3 file's ten-minute default moves to the new one minute.
#[test]
fn discord_pause_timeout_defaults_to_a_minute_and_keeps_a_saved_value() {
    let home = TestHome::new("settings-discord-pause");
    let p = home.paths();
    for (text, want) in [
        ("discord = true", 1),
        ("[discord_options]\nclear_on_pause = true", 1),
        ("[discord_options]\nclear_after_minutes = 0", 0),
        ("[discord_options]\nclear_after_minutes = 25", 25),
        ("schema = 2\n[discord_options]\nclear_after_minutes = 10", 1),
        (
            "schema = 2\n[discord_options]\nclear_after_minutes = 30",
            30,
        ),
        (
            "schema = 3\n[discord_options]\nclear_after_minutes = 10",
            10,
        ),
    ] {
        let s = load_text(&p, text);
        assert_eq!(s.discord_options.clear_after_minutes, want, "{text}");
    }

    let right_away = Settings {
        discord_options: DiscordOptions {
            clear_after_minutes: 0,
            ..DiscordOptions::default()
        },
        ..Settings::default()
    };
    right_away.save(&p).unwrap();
    assert_eq!(Settings::load(&p), right_away);
}

/// Each choice's spelling in the file, both ways: the text loads as the value, and the value
/// saves as the text. A renamed variant breaks it, which `settings_roundtrip` can't see, as
/// both of its sides change with the name.
#[test]
fn each_choice_is_spelled_the_same_in_the_file() {
    let home = TestHome::new("settings-spellings");
    let p = home.paths();
    let d = Settings::default;
    let mut cases: Vec<(String, Settings)> = vec![
        (
            "accent = \"custom\"\ncustom_accent = \"#3A7BFF\"".into(),
            Settings {
                accent: Accent::Custom,
                custom_accent: AccentColour(0x3A7BFF),
                ..d()
            },
        ),
        (
            "equalizer = \"vocal\"\nequalizer_bands = [-12, 0, 4, 0, 1]\nloudness = \"strong\""
                .into(),
            Settings {
                equalizer: Equalizer::Vocal,
                equalizer_bands: [-12, 0, 4, 0, 1],
                loudness: Loudness::Strong,
                ..d()
            },
        ),
        (
            "skip_silence = \"start_and_end\"".into(),
            Settings {
                skip_silence: SkipSilence::StartAndEnd,
                ..d()
            },
        ),
        (
            "crossfade = 8\nfade_on_skip = true".into(),
            Settings {
                crossfade: 8,
                fade_on_skip: true,
                ..d()
            },
        ),
        (
            "playback_speed = 150".into(),
            Settings {
                playback_speed: 150,
                ..d()
            },
        ),
        (
            "lyrics_size = \"large\"".into(),
            Settings {
                lyrics_size: LyricsSize::Large,
                ..d()
            },
        ),
        (
            "start_in_tray = true".into(),
            Settings {
                start_in_tray: true,
                ..d()
            },
        ),
        (
            "renderer = \"software\"".into(),
            Settings {
                renderer: Renderer::Software,
                ..d()
            },
        ),
        (
            "backdrop = \"mica-alt\"".into(),
            Settings {
                backdrop: Backdrop::MicaAlt,
                ..d()
            },
        ),
    ];
    for (name, close_action) in [
        ("ask", CloseAction::Ask),
        ("quit", CloseAction::Quit),
        ("tray", CloseAction::Tray),
    ] {
        let s = Settings {
            close_action,
            ..d()
        };
        cases.push((format!("close_action = \"{name}\""), s));
    }
    let accents = [
        ("cover", Accent::Cover),
        ("red", Accent::Red),
        ("rose", Accent::Rose),
        ("amber", Accent::Amber),
        ("teal", Accent::Teal),
        ("violet", Accent::Violet),
        ("custom", Accent::Custom),
    ];
    assert_eq!(accents.map(|(_, a)| a), Accent::ALL, "a row per accent");
    for (name, accent) in accents {
        cases.push((format!("accent = \"{name}\""), Settings { accent, ..d() }));
    }
    for (name, theme) in [
        ("dark", ThemeMode::Dark),
        ("light", ThemeMode::Light),
        ("system", ThemeMode::System),
    ] {
        cases.push((format!("theme = \"{name}\""), Settings { theme, ..d() }));
    }
    for (name, streaming_quality) in [
        ("premium", StreamingQuality::Premium),
        ("high", StreamingQuality::High),
        ("standard", StreamingQuality::Standard),
    ] {
        let s = Settings {
            streaming_quality,
            ..d()
        };
        cases.push((format!("streaming_quality = \"{name}\""), s));
    }
    for (name, card_size) in [
        ("compact", CardSize::Compact),
        ("standard", CardSize::Standard),
        ("large", CardSize::Large),
    ] {
        cases.push((
            format!("card_size = \"{name}\""),
            Settings { card_size, ..d() },
        ));
    }
    for volume_step in Settings::VOLUME_STEPS {
        let s = Settings { volume_step, ..d() };
        cases.push((format!("volume_step = {volume_step}"), s));
    }
    for (text, want) in cases {
        assert_eq!(load_text(&p, &text), want, "{text}: loaded");
        want.save(&p).unwrap();
        let saved = settings_file(&p);
        let lines: toml::Table = toml::from_str(&text).unwrap();
        for (key, value) in &lines {
            assert_eq!(saved.get(key), Some(value), "{text}: saved as");
        }
        assert_eq!(Settings::load(&p), want, "{text}: saved and loaded");
    }
    // Acrylic, which test builds offered, loads as Mica Alt and is saved so.
    let s = load_text(&p, "backdrop = \"acrylic\"");
    assert_eq!(s.backdrop, Backdrop::MicaAlt);
    s.save(&p).unwrap();
    assert_eq!(
        settings_file(&p).get("backdrop"),
        Some(&toml::Value::from("mica-alt"))
    );
}

#[test]
fn accent_colours_parse_as_typed() {
    let parse = AccentColour::parse;
    assert_eq!(parse("#3A7BFF"), Some(AccentColour(0x3A7BFF)));
    assert_eq!(parse(" 3a7bff "), Some(AccentColour(0x3A7BFF)));
    assert_eq!(parse("#3AF"), Some(AccentColour(0x33AAFF)));
    for bad in ["", "#", "#3A7BF", "#3A7BFFF", "#GGGGGG", "blue", "#+3A7BF"] {
        assert_eq!(parse(bad), None, "{bad:?}");
    }
    assert_eq!(AccentColour(0x0A0B0C).to_string(), "#0A0B0C");
}

fn song(id: &str, title: &str) -> Track {
    Track {
        id: TrackId(id.into()),
        title: title.into(),
        artists: Vec::new(),
        album: None,
        duration: None,
        video_type: VideoType::Song,
        thumbnail: None,
        like: LikeStatus::Indifferent,
        like_known: false,
        episode: None,
        counterpart: None,
        explicit: false,
        library: None,
    }
}

#[test]
fn damaged_optional_episode_data_keeps_the_queue_and_its_positions() {
    use serde_json::json;
    let home = TestHome::new("session-damage");
    let p = home.paths();
    let mut s = queued(&["a", "b", "c"]);
    s.continued = vec![2];
    s.picked = vec![1];
    s.promised = vec![1];
    s.queued = vec![1, 0, 2];
    save_session(&s, 9, &p).unwrap();
    let file = p.config.join("session.json");
    let mut raw: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    raw["queue"][0]["video_type"] = json!("Episode");
    raw["queue"][0]["episode"] = json!({"show":{}, "date":"Today"});
    raw["queue"][1]["episode"] = json!(false);
    let bytes = serde_json::to_vec(&raw).unwrap();
    fs::write(&file, &bytes).unwrap();
    s.index = 1;
    s.position_ms = 47000;
    save_session_position(&s.position(), 9, &p).unwrap();
    let saved = load_session(&p).unwrap();
    assert_eq!(saved.queue_tag, Some(9));
    let first = &mut std::sync::Arc::make_mut(&mut s.queue)[0];
    first.video_type = VideoType::Episode;
    first.episode = Some(
        featherplay_core::model::EpisodeRef {
            show: None,
            date: Some("Today".into()),
        }
        .into(),
    );
    assert_eq!(saved.session, s);
    assert_eq!(fs::read(&file).unwrap(), bytes);

    // Without a usable ID, skipping a row could attach a position to a different song.
    raw["queue"][1]["id"] = json!({});
    fs::write(&file, serde_json::to_vec(&raw).unwrap()).unwrap();
    assert!(load_session(&p).is_none());
    assert!(!file.exists());
}

#[test]
fn session_roundtrip() {
    let home = TestHome::new("session");
    let p = home.paths();
    assert_eq!(load_session(&p), None);

    let first = Track {
        episode: None,
        id: TrackId("aaa".into()),
        title: "First".into(),
        artists: vec![
            ArtistRef {
                id: Some(ArtistId("UCartist".into())),
                name: "宇多田ヒカル".into(),
            },
            ArtistRef {
                id: None,
                name: "فيروز".into(),
            },
        ],
        album: Some(AlbumRef {
            id: AlbumId("MPREb_x".into()),
            title: "Album 🎧".into(),
        }),
        duration: Some(Duration::from_millis(215_500)),
        video_type: VideoType::MusicVideo,
        thumbnail: Some("https://example.invalid/t.jpg".into()),
        like: LikeStatus::Like,
        like_known: true,
        counterpart: Some(Box::new(song("atv123", "Song"))),
        library: None,
        explicit: true,
    };
    let second = Track {
        video_type: VideoType::Episode,
        episode: Some(
            featherplay_core::model::EpisodeRef {
                show: Some(
                    featherplay_core::model::ShowRef {
                        id: featherplay_core::model::PlaylistId("MPSPPLtest".into()),
                        title: "The crossing".into(),
                        thumbnail: Some("https://i.ytimg.com/cover.jpg".into()),
                    }
                    .into(),
                ),
                date: Some("Dec 12".into()),
            }
            .into(),
        ),
        artists: first.artists.clone(),
        ..song("bbb", &"long ".repeat(60))
    };
    let s = Session {
        tuning: None,
        queue: vec![first, second].into(),
        continued: vec![1],
        picked: vec![0],
        promised: vec![0],
        queued: vec![1, 0],
        index: 1,
        position_ms: 61_234,
        radio: true,
        shuffle: true,
        repeat: RepeatMode::All,
    };
    save_session(&s, 1, &p).unwrap();
    assert_eq!(load_session(&p).map(|l| l.session), Some(s.clone()));

    // No marks: none written, so the file is as before they were saved.
    let plain = Session {
        continued: Vec::new(),
        picked: Vec::new(),
        promised: Vec::new(),
        queued: Vec::new(),
        ..s
    };
    save_session(&plain, 1, &p).unwrap();
    let text = fs::read_to_string(p.config.join("session.json")).unwrap();
    for mark in ["continued", "picked", "promised", "queued"] {
        assert!(!text.contains(mark), "{text}");
    }
    assert_eq!(load_session(&p).map(|l| l.session), Some(plain));

    // Saved by 0.1.2 and before: a music video's song version as a bare id.
    let old = r#"{"queue":[{"id":"v","title":"T","artists":[],"album":null,"duration":null,
        "video_type":"MusicVideo","thumbnail":null,"like":"Indifferent","song_version":"atv123"}],
        "index":0,"position_ms":0,"radio":true,"shuffle":false,"repeat":"Off"}"#;
    fs::write(p.config.join("session.json"), old).unwrap();
    let restored = load_session(&p).expect("an older session still loads");
    assert_eq!(restored.session.queue[0].counterpart, None);

    // Marks that cannot be read are none, and the queue is there.
    for broken in ["null", "false", "[-1]", "[1,2.4]"] {
        for marks in [
            format!(r#""picked":{broken},"promised":{broken},"queued":{broken},"index""#),
            format!(r#""continued":{broken},"index""#),
        ] {
            let text = old.replace(r#""index""#, &marks);
            fs::write(p.config.join("session.json"), text).unwrap();
            let read = load_session(&p).map(|l| l.session);
            assert_eq!(read.as_ref(), Some(&restored.session), "{marks}");
        }
    }

    fs::write(p.config.join("session.json"), "{\"queue\": [").unwrap();
    assert_eq!(load_session(&p), None);
}

/// A Listen together room's songs are saved as what 0.11.1 and before can read, their kind
/// beside them: going back to one keeps the queue, and this version knows them again. With
/// the marks broken they're songs like any other.
#[test]
fn a_rooms_songs_are_saved_so_that_an_older_version_reads_them() {
    #[derive(serde::Deserialize)]
    #[allow(dead_code)]
    enum OldType {
        Song,
        MusicVideo,
        UserVideo,
        Episode,
        Other,
    }
    #[derive(serde::Deserialize)]
    #[allow(dead_code)]
    struct OldTrack {
        id: TrackId,
        video_type: OldType,
    }
    #[derive(serde::Deserialize)]
    struct OldSession {
        queue: Vec<OldTrack>,
    }

    let home = TestHome::new("session-room");
    let p = home.paths();
    let of = |id: &str, video_type| Track {
        id: TrackId(id.into()),
        video_type,
        ..song(id, id)
    };
    let s = Session {
        tuning: None,
        queue: vec![
            of("own", VideoType::MusicVideo),
            of("a", VideoType::Room),
            of("song", VideoType::Song),
            of("b", VideoType::Room),
        ]
        .into(),
        continued: Vec::new(),
        picked: Vec::new(),
        promised: Vec::new(),
        queued: Vec::new(),
        index: 1,
        position_ms: 0,
        radio: false,
        shuffle: false,
        repeat: RepeatMode::Off,
    };
    let file = p.config.join("session.json");
    for owner in [None, Some([7; 32])] {
        featherplay_store::save_session_with_owner(&s, 1, owner, None, &p).unwrap();
        let text = fs::read_to_string(&file).unwrap();
        let old: OldSession = serde_json::from_str(&text).expect("read by an older version");
        assert_eq!(old.queue.len(), 4);
        assert_eq!(load_session(&p).map(|l| l.session), Some(s.clone()));

        for broken in ["\"room\":\"x\"", "\"room\":[9]"] {
            fs::write(&file, text.replace("\"room\":[1,3]", broken)).unwrap();
            let read = load_session(&p).expect("the queue is worth more").session;
            assert!(read.queue.iter().all(|t| t.video_type != VideoType::Room));
        }
    }
}

/// A saved session whose index is past the end of its queue (a hand edit, a file from
/// another build) loads, and restores on its last track rather than on none.
#[test]
fn a_session_index_past_its_queue_restores_on_the_last_track() {
    let home = TestHome::new("session-index-past-end");
    let p = home.paths();
    fs::create_dir_all(&p.config).unwrap();
    let track = |id: &str| {
        format!(
            r#"{{"id":"{id}","title":"T","artists":[],"album":null,"duration":null,
            "video_type":"Song","thumbnail":null,"like":"Indifferent"}}"#
        )
    };
    let text = format!(
        r#"{{"queue":[{},{}],"index":7,"position_ms":5000,"radio":false,"shuffle":false,
        "repeat":"Off"}}"#,
        track("a"),
        track("b")
    );
    fs::write(p.config.join("session.json"), text).unwrap();
    let session = load_session(&p).expect("the session loads").session;
    assert_eq!(session.index, 7);

    let mut player = Player::new(PlaybackPrefs {
        prefer_song_versions: true,
        skip_non_music_in_radio: true,
        scrobble_other_media: true,
        list_end: Default::default(),
        skip_disliked: true,
        crossfade: None,
        fade_on_skip: false,
        speed_percent: 100,
    });
    player.handle(Input::Restore(session));
    assert_eq!(player.queue().current().map(|t| t.id.0.as_str()), Some("b"));
    assert_eq!(player.status(), &Status::Paused);
    assert_eq!(player.session().index, 1);
}

/// A session save that can't replace the file (here another program holds it open without
/// letting it be replaced) fails whole: the saved session stays as it was, and no temp file
/// is left behind.
#[cfg(windows)]
#[test]
fn a_session_save_that_fails_leaves_the_saved_one() {
    use std::os::windows::fs::OpenOptionsExt;

    let home = TestHome::new("session-held");
    let p = home.paths();
    let mut s = queued(&[]);
    save_session(&s, 1, &p).unwrap();
    // FILE_SHARE_READ only: no rename over it while it's open.
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(p.config.join("session.json"))
        .unwrap();
    s.position_ms = 2_000;
    assert!(save_session(&s, 1, &p).is_err());
    drop(held);
    assert_eq!(load_session(&p).map(|l| l.session.position_ms), Some(1_000));
    assert_eq!(config_names(&p), ["session.json"]);
}

/// A session held as this run started is left alone, until the queue is cleared.
#[cfg(windows)]
#[test]
fn a_cleared_queue_replaces_a_session_that_was_held() {
    use std::os::windows::fs::OpenOptionsExt;

    let home = TestHome::new("session-held-cleared");
    let p = home.paths();
    let s = queued(&[]);
    save_session(&s, 1, &p).unwrap();
    let mut open = fs::OpenOptions::new();
    let held = open
        .read(true)
        .share_mode(0)
        .open(p.config.join("session.json"));
    assert!(load_session(&p).is_none());
    drop(held.unwrap());
    let saved = || fs::read_to_string(p.config.join("session.json")).unwrap();
    let before = saved();
    let none = Session {
        tuning: None,
        queue: Default::default(),
        ..s
    };
    save_session(&none, 2, &p).unwrap();
    assert_eq!(saved(), before);
    featherplay_store::replace_held_session(&p);
    save_session(&none, 3, &p).unwrap();
    assert_ne!(saved(), before);
}

/// The copies kept of damaged queues hold songs too: they go when it's cleared, and no other
/// file does.
#[test]
fn clearing_the_queue_removes_its_damaged_copies() {
    let home = TestHome::new("session-damaged-cleared");
    let p = home.paths();
    fs::create_dir_all(&p.config).unwrap();
    for file in ["session.json", "session.json.broken-20260101-000000"] {
        fs::write(p.config.join(file), "{").unwrap();
    }
    let other = "settings.toml.broken-20260101-000000";
    fs::write(p.config.join(other), "{").unwrap();
    assert!(load_session(&p).is_none());
    let files = || {
        let entries = fs::read_dir(&p.config).unwrap();
        let names = entries.map(|e| e.unwrap().file_name().into_string().unwrap());
        names.collect::<Vec<_>>()
    };
    assert_eq!(files().len(), 3);
    featherplay_store::replace_held_session(&p);
    assert_eq!(files(), [other]);
}

/// Settings that can't be read, whatever the reason (here a folder in their place), are waited
/// for and then left where they are, and the run tells nobody anything.
#[test]
fn settings_that_cant_be_read_are_left_in_place() {
    let home = TestHome::new("unreadable-settings");
    let p = home.paths();
    let folder = p.config.join("settings.toml");
    fs::create_dir_all(&folder).unwrap();
    let started = std::time::Instant::now();
    let s = Settings::load(&p);
    assert!(Settings::held(&p) && folder.is_dir());
    assert!(started.elapsed() >= Duration::from_secs(5));
    assert_eq!(s, quiet_settings());
    s.save(&p).unwrap();
    assert_eq!(config_names(&p), ["settings.toml"]);
}

/// Any other file that can't be read for a reason of its own is put aside at once, as a broken
/// one is, so it's kept again. One that can't even be put aside is left alone.
#[test]
fn an_unreadable_file_is_put_aside_unless_that_fails_too() {
    let home = TestHome::new("unreadable");
    let p = home.paths();
    let folder = p.config.join("session.json");
    fs::create_dir_all(&folder).unwrap();
    assert!(load_session(&p).is_none());
    save_session(&queued(&["a"]), 1, &p).unwrap();
    assert!(load_session(&p).is_some());
    let aside = |n: &OsString| n.to_string_lossy().starts_with("session.json.broken-");
    assert_eq!(config_names(&p).iter().filter(|n| aside(n)).count(), 1);

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;

        let home = TestHome::new("unreadable-for-good");
        let p = home.paths();
        let folder = p.config.join("session.json");
        fs::create_dir_all(&folder).unwrap();
        // A folder with an open file in it can't be renamed.
        let _open = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(folder.join("open"))
            .unwrap();
        assert!(load_session(&p).is_none());
        save_session(&queued(&["a"]), 1, &p).unwrap();
        assert!(featherplay_store::is_held(&folder) && folder.is_dir());
        assert_eq!(config_names(&p), ["session.json"]);
    }
}

/// What a run starts with when the person's settings are there but unknown.
fn quiet_settings() -> Settings {
    Settings {
        play_history: false,
        keep_listening_stats: false,
        listening_stats_unknown: true,
        scrobbling: false,
        discord: false,
        sponsorblock: false,
        check_for_updates: false,
        ..Settings::default()
    }
}

/// Files a backup or an antivirus has open when they're loaded: one let go in time loads, and
/// the others are never written over in this run, nor put aside, and that's told once. Without
/// its settings the run has no proxy and tells nobody anything.
#[cfg(windows)]
#[test]
fn files_another_program_holds_are_waited_for_then_left_alone() {
    use std::os::windows::fs::OpenOptionsExt;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use featherplay_store::{BlockedArtists, LyricsChoice, LyricsChoices, episodes};

    let hold = |p: &Paths, name: &std::ffi::OsStr| {
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(p.config.join(name))
            .unwrap()
    };
    let quiet = Settings {
        volume: 0.3,
        proxy: "http://proxy.example:8080".into(),
        ..Settings::default()
    };
    let let_go = |held: fs::File, after: u64| {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(after));
            drop(held);
        })
    };

    let home = TestHome::new("held-for-a-moment");
    let p = home.paths();
    quiet.save(&p).unwrap();
    // Longer than any other file is waited for.
    let waiting = let_go(hold(&p, "settings.toml".as_ref()), 1_500);
    assert_eq!(Settings::load(&p), quiet);
    waiting.join().unwrap();

    let told = Arc::new(AtomicUsize::new(0));
    let count = told.clone();
    featherplay_store::on_held(move || {
        count.fetch_add(1, Ordering::Relaxed);
    });
    let home = TestHome::new("held-at-the-start");
    let p = home.paths();
    quiet.save(&p).unwrap();
    let mut lyrics = LyricsChoices::load(&p);
    let choice = LyricsChoice {
        nudge_ms: 500,
        ..LyricsChoice::default()
    };
    lyrics.set("a", choice.clone());
    lyrics.save().unwrap();
    let artist = |name: &str| ArtistRef {
        id: None,
        name: name.into(),
    };
    let mut blocked = BlockedArtists::load(&p);
    blocked.artists = vec![artist("A")];
    blocked.save().unwrap();
    save_session(&queued(&["a", "b"]), 1, &p).unwrap();
    episodes::save(&Default::default(), &p).unwrap();
    let names = config_names(&p);
    let bytes = || -> Vec<_> {
        names
            .iter()
            .map(|n| fs::read(p.config.join(n)).unwrap())
            .collect()
    };
    let before = bytes();

    let held: Vec<_> = names.iter().map(|n| hold(&p, n)).collect();
    let started = std::time::Instant::now();
    let (mut settings, (mut lyrics, mut blocked, session, marks)) = std::thread::scope(|s| {
        let settings = s.spawn(|| Settings::load(&p));
        let others = (
            LyricsChoices::load(&p),
            BlockedArtists::load(&p),
            load_session(&p),
            episodes::load(&p),
        );
        assert!(started.elapsed() < Duration::from_secs(5), "a second each");
        (settings.join().unwrap(), others)
    });
    assert!(Settings::held(&p));
    let again = std::time::Instant::now();
    assert_eq!(Settings::load(&p), settings);
    assert!(again.elapsed() < Duration::from_secs(1), "waited for once");
    assert_eq!(settings, quiet_settings());
    assert!(lyrics.is_empty() && blocked.artists.is_empty());
    assert!(session.is_none());
    drop(held);
    assert_eq!(Settings::load(&p), settings, "one state for the whole run");

    // Those waits used up, the next file still gets its own.
    let home = TestHome::new("held-after-the-others");
    let next = home.paths();
    save_session(&queued(&["a"]), 1, &next).unwrap();
    let waiting = let_go(hold(&next, "session.json".as_ref()), 200);
    assert!(load_session(&next).is_some());
    waiting.join().unwrap();

    settings.volume = 0.9;
    settings.save(&p).unwrap();
    lyrics.save().unwrap();
    lyrics.set("b", choice);
    lyrics.save().unwrap();
    blocked.save().unwrap();
    blocked.artists = vec![artist("B")];
    blocked.save().unwrap();
    save_session(&queued(&["c"]), 2, &p).unwrap();
    save_session_position(&queued(&["c"]).position(), 2, &p).unwrap();
    episodes::save(&marks, &p).unwrap();
    assert!(bytes() == before);
    assert_eq!(config_names(&p), names, "nothing put aside or left behind");
    assert_eq!(told.load(Ordering::Relaxed), 1);
}

fn queued(ids: &[&str]) -> Session {
    Session {
        tuning: None,
        queue: ids.iter().map(|id| song(id, id)).collect::<Vec<_>>().into(),
        continued: Vec::new(),
        picked: Vec::new(),
        promised: Vec::new(),
        queued: Vec::new(),
        index: 0,
        position_ms: 1_000,
        radio: false,
        shuffle: false,
        repeat: RepeatMode::Off,
    }
}

#[test]
fn a_large_session_flushes_its_last_partial_buffer() {
    let home = TestHome::new("session-buffered");
    let paths = home.paths();
    let mut session = queued(&["曲"; 1_025]);
    session.index = 1_024;
    save_session(&session, 42, &paths).unwrap();
    let loaded = load_session(&paths).unwrap();
    assert_eq!(loaded.queue_tag, Some(42));
    assert_eq!(loaded.session, session);

    // A length no song has comes back unknown; the song and the others stay.
    let (known, endless) = (Duration::from_secs(7 * 24 * 3600), Duration::MAX);
    let queue = std::sync::Arc::make_mut(&mut session.queue);
    queue[0].duration = Some(known);
    queue[1].duration = Some(endless);
    save_session(&session, 43, &paths).unwrap();
    std::sync::Arc::make_mut(&mut session.queue)[1].duration = None;
    assert_eq!(load_session(&paths).unwrap().session, session);
}

/// The position saved after `session.json`, for its queue, is read over its own; and
/// 0.7.0, which reads `session.json` alone as a `Session`, still reads it.
#[test]
fn the_position_saved_for_the_queue_is_read_over_the_session() {
    let home = TestHome::new("session-position");
    let p = home.paths();
    let s = queued(&["a", "b", "c"]);
    save_session(&s, 9, &p).unwrap();
    let position = SessionPosition {
        index: 2,
        position_ms: 99_000,
        radio: true,
        shuffle: true,
        repeat: RepeatMode::One,
    };
    save_session_position(&position, 9, &p).unwrap();
    let loaded = load_session(&p).unwrap();
    assert_eq!(loaded.queue_tag, Some(9));
    assert_eq!(loaded.session.queue, s.queue);
    assert_eq!(loaded.session.position(), position);

    let by_0_7_0: Session =
        serde_json::from_slice(&fs::read(p.config.join("session.json")).unwrap()).unwrap();
    assert_eq!(by_0_7_0, s, "session.json alone, with its own position");
}

/// A position file of another queue (a stale tag), one past this queue's end, a damaged
/// one, or one beside a `session.json` 0.7.0 wrote (no tag) leaves the session's position;
/// a folder with only 0.7.0's `session.json` loads as it did.
#[test]
fn a_stale_damaged_or_untied_position_file_leaves_the_sessions_position() {
    let home = TestHome::new("session-position-stale");
    let p = home.paths();
    let s = queued(&["a", "b"]);
    let whole = p.config.join("session.json");
    let position_file = p.config.join("session-position.json");
    let at = |index| SessionPosition {
        index,
        position_ms: 50_000,
        ..s.position()
    };
    let loaded = || load_session(&p).unwrap().session;

    save_session(&s, 9, &p).unwrap();
    save_session_position(&at(1), 8, &p).unwrap();
    assert_eq!(loaded(), s, "another queue's position");
    save_session_position(&at(2), 9, &p).unwrap();
    assert_eq!(loaded(), s, "a position past the queue");
    fs::write(&position_file, "{\"queue_tag\":9,\"index\":").unwrap();
    assert_eq!(loaded(), s, "a damaged position file");

    // Damage to the tag in the queue should lose only the separate position.
    save_session_position(&at(1), 9, &p).unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&whole).unwrap()).unwrap();
    for bad in [r#""9""#, "9.0", "-1", "true", "[9]", "{}"] {
        json["queue_tag"] = serde_json::from_str(bad).unwrap();
        fs::write(&whole, json.to_string()).unwrap();
        let kept = load_session(&p).expect("a damaged tag should leave the queue playable");
        assert_eq!(kept.queue_tag, None, "{bad}");
        assert_eq!(kept.session, s, "{bad}");
    }

    // As 0.7.0 writes it: no tag, so no position file of any run goes with it.
    fs::write(&whole, serde_json::to_vec(&s).unwrap()).unwrap();
    save_session_position(&at(1), 0, &p).unwrap();
    let old = load_session(&p).unwrap();
    assert_eq!((old.session, old.queue_tag), (s.clone(), None));
    fs::remove_file(&position_file).unwrap();
    assert_eq!(loaded(), s, "0.7.0's folder");
}

#[test]
fn the_client_version_is_kept_for_the_next_start() {
    let home = TestHome::new("client-version");
    let p = home.paths();
    assert_eq!(load_client_version(&p), None);
    save_client_version(&p, "1.20261106.01.00").unwrap();
    assert_eq!(load_client_version(&p).as_deref(), Some("1.20261106.01.00"));
    save_client_version(&p, "1.20261107.01.00").unwrap();
    assert_eq!(load_client_version(&p).as_deref(), Some("1.20261107.01.00"));
}

#[test]
fn paths_honour_featherplay_home() {
    let base = home::base();
    let home = base.join(format!("test-paths-{}", std::process::id()));
    let previous = std::env::var_os("FEATHERPLAY_HOME");
    // SAFETY: this is the only test in this binary that changes the environment (the
    // others read it once, through `home::base`, which ran above), and on Windows std
    // serializes environment access behind its own lock, so there is no concurrent
    // unsynchronized read.
    unsafe { std::env::set_var("FEATHERPLAY_HOME", &home) };
    let p = Paths::resolve();
    match previous {
        // SAFETY: as above.
        Some(v) => unsafe { std::env::set_var("FEATHERPLAY_HOME", v) },
        // SAFETY: as above.
        None => unsafe { std::env::remove_var("FEATHERPLAY_HOME") },
    }

    assert_eq!(p.config, home.join("config"));
    assert_eq!(p.cache, home.join("cache"));
    assert_eq!(p.state, home.join("cache"));
    assert_eq!(p, Paths::from_home(&home));
    // Resolving paths does not create anything.
    assert!(!home.exists());
}

#[test]
fn obsolete_switches_load_but_are_not_written_again() {
    for (key, kept, want) in [
        ("mini_pinned", "volume_step = 2", (2, false)),
        ("lyrics_blur", "lyrics_translation = true", (5, true)),
    ] {
        let home = TestHome::new(key);
        let p = home.paths();
        let old = load_text(&p, &format!("{key} = true\n{kept}\n"));
        assert_eq!((old.volume_step, old.lyrics_translation), want, "{key}");
        old.save(&p).expect(key);
        let saved = settings_text(&p);
        assert!(!saved.contains(key), "{key} survived: {saved}");
    }
}

#[test]
fn lyrics_translation_target_survives_restart_independently_of_the_switch() {
    let home = TestHome::new("settings-lyrics-target");
    let paths = home.paths();
    // Missing, it follows the app; a value that isn't text loads as "" (the app reads it as
    // following too); a code loads as it is, even one this build doesn't bundle.
    for (field, want) in [
        ("", TRANSLATION_FOLLOWS_APP),
        ("lyrics_translation_target = 7", ""),
        ("lyrics_translation_target = 'xx'", "xx"),
    ] {
        let legacy = load_text(&paths, &format!("lyrics_translation = true\n{field}"));
        assert!(legacy.lyrics_translation);
        assert_eq!(legacy.lyrics_translation_target, want, "{field}");
    }
    let prefs = Settings {
        lyrics_translation_target: "pt-BR".into(),
        ..Settings::default()
    };
    prefs.save(&paths).unwrap();
    assert_eq!(
        settings_file(&paths)["lyrics_translation_target"].as_str(),
        Some("pt-BR")
    );
    assert_eq!(Settings::load(&paths), prefs);
}

fn settings_text(p: &Paths) -> String {
    fs::read_to_string(p.config.join("settings.toml")).unwrap()
}

/// The settings file as TOML, to check what was written rather than what loads back.
fn settings_file(p: &Paths) -> toml::Table {
    toml::from_str(&settings_text(p)).unwrap()
}

/// A file from before the window's place was kept opens the window as before; a table this
/// build can't read is dropped whole (a place without its size is no place), and the rest of
/// the file counts. Where the desktop doesn't say where windows are (Wayland), the place has
/// no position, and saves and loads that way.
#[test]
fn the_main_windows_place_is_none_in_older_files_and_round_trips_without_a_position() {
    let home = TestHome::new("settings-main-window");
    let p = home.paths();
    let old = load_text(&p, "schema = 1\nvolume = 0.4\n");
    assert_eq!(old.main_window, None);

    let s = load_text(
        &p,
        "volume = 0.4
[main_window]
position = [10.0, 20.0]
maximised = true
",
    );
    assert_eq!((s.main_window, s.volume), (None, 0.4));

    let s = Settings {
        main_window: Some(WindowPlace {
            width: 900.0,
            height: 640.0,
            position: None,
            scale: 2.0,
            maximised: false,
            monitor: None,
        }),
        ..Settings::default()
    };
    s.save(&p).unwrap();
    assert_eq!(Settings::load(&p), s);
}

#[test]
fn a_0_1_0_file_is_saved_with_the_current_schema() {
    let home = TestHome::new("settings-schema-0-save");
    let p = home.paths();
    load_text(&p, "volume = 0.4\n").save(&p).unwrap();

    let file = settings_file(&p);
    assert_eq!(file["schema"].as_integer(), Some(i64::from(SCHEMA)));
    assert_eq!(file["volume"].as_float(), Some(0.4));
}

/// A file from a later featherplay: a higher schema, a key and a table this build doesn't
/// know, and an unknown key inside a table it does.
const NEWER: &str = "schema = 99
volume = 0.3
future_key = \"x\"

[discord_options]
links = false
future_option = 1

[future_table]
a = 1
";

#[test]
fn saving_over_a_newer_file_keeps_its_schema_and_unknown_keys() {
    // A bad value takes its default without disturbing the rest of the file.
    for (name, extra, volume) in [
        ("settings-schema-newer-save", "", 0.9),
        ("settings-salvage-newer", "notifications = 3\n", 0.3),
    ] {
        let home = TestHome::new(name);
        let p = home.paths();
        let mut s = load_text(&p, &format!("{extra}{NEWER}"));
        assert_eq!((s.volume, s.discord_options.links), (0.3, false));
        if extra.is_empty() {
            s.volume = 0.9;
        }
        s.save(&p).unwrap();

        let file = settings_file(&p);
        assert_eq!(file["schema"].as_integer(), Some(99));
        assert_eq!(file["future_key"].as_str(), Some("x"));
        assert_eq!(file["future_table"]["a"].as_integer(), Some(1));
        assert_eq!(
            file["discord_options"]["future_option"].as_integer(),
            Some(1)
        );
        assert_eq!(file["volume"].as_float(), Some(volume));
        assert_eq!(file["discord_options"]["links"].as_bool(), Some(false));
        assert_eq!(file["notifications"].as_bool(), Some(false));
    }
}

/// A value of the wrong type for a key read strictly (a hand edit) takes the default, the
/// struct's own (`notifications` is off, `discord_options.links` on), and every other
/// setting, in a table or not, loads as it was.
#[test]
fn a_value_of_the_wrong_type_takes_its_default_and_keeps_the_rest() {
    let home = TestHome::new("settings-salvage");
    let p = home.paths();
    let mut s = every_setting_changed();
    s.pins.insert(
        String::new(),
        vec!["playlist:PL1".into(), "album:MPRE1".into()],
    );
    s.save(&p).unwrap();
    let mut file = settings_file(&p);
    file.insert("volume".into(), toml::Value::String("loud".into()));
    file.insert("notifications".into(), toml::Value::Integer(3));
    file.get_mut("discord_options")
        .and_then(toml::Value::as_table_mut)
        .unwrap()
        .insert("links".into(), toml::Value::String("x".into()));
    let loaded = load_text(&p, &toml::to_string(&file).unwrap());

    let defaults = Settings::default();
    assert_eq!(
        loaded,
        Settings {
            volume: defaults.volume,
            notifications: defaults.notifications,
            discord_options: DiscordOptions {
                links: defaults.discord_options.links,
                ..s.discord_options.clone()
            },
            ..s
        }
    );
}

/// Desktop lyrics' values a newer featherplay or a hand edit left: each key that isn't one
/// this build reads takes its default, and the strip's other keys and the rest of the file
/// count. A place far off any screen loads as it was; the app then finds no screen with that
/// work area and puts the strip above the taskbar.
#[test]
fn bad_desktop_lyrics_values_take_their_defaults_key_by_key() {
    let home = TestHome::new("settings-desktop-lyrics-bad");
    let p = home.paths();
    let text = "volume = 0.5

[desktop_lyrics]
on = true
locked = \"yes\"
size = \"huge\"
place = { x = \"left\", bottom = 990 }
hinted = 3
";
    let s = load_text(&p, text);
    assert_eq!(
        s.desktop_lyrics,
        DesktopLyrics {
            on: true,
            ..DesktopLyrics::default()
        }
    );
    assert_eq!(s.volume, 0.5);

    let far = "[desktop_lyrics]
locked = true
size = \"large\"
place = { x = 2000000000, bottom = -2000000000, screen = [0, 0, 1, 1] }
";
    let s = load_text(&p, far).desktop_lyrics;
    assert!(s.locked && s.size == StripSize::Large);
    assert_eq!(
        s.place.map(|p| (p.x, p.bottom)),
        Some((2_000_000_000, -2_000_000_000))
    );
}

/// Many writes of one file at once (saves from several threads) all succeed, each whole, and
/// the file ends with the last value written; no temp file is left behind.
#[test]
fn writes_of_one_file_at_once_all_succeed() {
    let home = TestHome::new("atomic-at-once");
    let p = home.paths();
    let file = p.config.join("lyrics.json");
    let values: Vec<String> = (0..16)
        .map(|t| format!("thread {t}: {}", "x".repeat(4096)))
        .collect();
    std::thread::scope(|s| {
        for value in &values {
            let file = &file;
            s.spawn(move || {
                for _ in 0..25 {
                    write_atomic(file, value.as_bytes()).expect("a write at once with others");
                }
            });
        }
    });
    let text = fs::read_to_string(&file).unwrap();
    assert!(values.contains(&text), "a write landed mixed with another");

    write_atomic(&file, b"last").unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "last");
    assert_eq!(config_names(&p), ["lyrics.json"]);
}

#[cfg(unix)]
#[test]
fn a_new_file_is_its_owners_alone_and_a_replaced_one_keeps_its_rights() {
    use std::os::unix::fs::PermissionsExt;

    let home = TestHome::new("atomic-mode");
    let file = home.0.join("settings.json");
    let mode = || fs::metadata(&file).unwrap().permissions().mode() & 0o777;
    write_atomic(&file, b"first").unwrap();
    assert_eq!(mode(), 0o600);
    write_atomic(&file, b"second").unwrap();
    assert_eq!(mode(), 0o600);
    fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
    write_atomic(&file, b"third").unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"third");
    assert_eq!(mode(), 0o640);
}

#[test]
fn cache_reads_stop_at_the_limit_without_accepting_a_truncated_prefix() {
    let home = TestHome::new("cache-bound");
    let file = home.0.join("cache.json");
    write_atomic(&file, b"[1]").unwrap();
    assert_eq!(featherplay_store::read_cache(&file, 3).unwrap(), b"[1]");
    std::fs::write(&file, b"[1]x").unwrap();
    assert_eq!(
        featherplay_store::read_cache(&file, 3).unwrap_err().kind(),
        std::io::ErrorKind::InvalidData
    );
}

/// A hand edit that broke the TOML (a duplicate key) isn't overwritten by the defaults that
/// load instead: it's kept aside, byte for byte. The person's choices are unknown, so those
/// defaults tell nobody anything, and they're the file from then on, however the run ends.
#[test]
fn a_settings_file_that_isnt_toml_is_kept_aside_before_the_defaults_save() {
    let home = TestHome::new("settings-broken");
    let p = home.paths();
    let broken = "volume = 0.5\nvolume = 0.6\nrelay = \"wss://relay.example\"\n";
    let s = load_text(&p, broken);
    assert_eq!(s, quiet_settings());
    assert!(Settings::saved(&p), "not left to the first save");
    let kept = home::named(&p.config, "settings.toml.broken-");
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(fs::read_to_string(&kept[0]).unwrap(), broken);
    assert_eq!(Settings::put_aside(&p).as_ref(), Some(&kept[0]));
    let restored = Settings::load(&p);
    assert_eq!(
        restored,
        Settings {
            listening_stats_unknown: false,
            ..s
        },
        "the replacement file now has a readable choice"
    );
}

/// A cache file written without forcing the disk reads back whole; cut short or zeroed by a
/// power loss, it reads as an error, never as a shorter file. Older, unsealed files still read.
#[test]
fn a_sealed_cache_file_cut_short_or_zeroed_reads_as_an_error() {
    let home = TestHome::new("cache-sealed");
    let file = home.0.join("cover.img");
    let body: Vec<u8> = (0..9000u32).map(|i| (i * 7 % 251) as u8).collect();
    write_sealed(&file, &body).unwrap();
    assert_eq!(read_sealed(&file, body.len()).unwrap(), body);
    assert!(read_sealed(&file, body.len() - 1).is_err());
    let whole = fs::read(&file).unwrap();
    for cut in [0, 2, 19, 20, 21, whole.len() / 2, whole.len() - 1] {
        fs::write(&file, &whole[..cut]).unwrap();
        assert!(read_sealed(&file, body.len()).is_err(), "cut at {cut}");
    }
    let mut zeroed = whole;
    zeroed[4096..].fill(0);
    fs::write(&file, &zeroed).unwrap();
    assert!(read_sealed(&file, body.len()).is_err(), "a zeroed tail");
    fs::write(&file, &body).unwrap();
    assert_eq!(read_sealed(&file, body.len()).unwrap(), body);
}

/// What saves cut short left behind goes; everything else in those folders stays.
#[test]
fn leftovers_of_saves_go_and_nothing_else() {
    // A process that has ended.
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--help")
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let gone = child.id();
    child.wait().unwrap();

    let home = TestHome::new("leftovers");
    let p = home.paths();
    let covers = p.cache.join("covers");
    let folders = [
        p.config.clone(),
        p.config.join("stats"),
        p.cache.clone(),
        p.cache.join("library"),
        covers.clone(),
    ];
    let mut stay = Vec::new();
    for dir in &folders {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join(format!("settings.toml.{gone}-3.tmp")), "x").unwrap();
        for name in [
            "settings.toml".to_string(),
            "notes.tmp".into(),
            format!("settings.toml.{gone}.tmp"),
            format!("settings.toml.{gone}-x.tmp"),
            format!("settings.toml.{gone}-3.tmp.bak"),
            format!(".{gone}-3.tmp"),
            // This one still runs: a save on its way.
            format!("settings.toml.{}-3.tmp", std::process::id()),
        ] {
            stay.push(dir.join(name));
            fs::write(stay.last().unwrap(), "x").unwrap();
        }
    }
    // A folder of that name, and another folder's files.
    stay.push(covers.join(format!("a.webp.{gone}-1.tmp")));
    fs::create_dir(stay.last().unwrap()).unwrap();
    let elsewhere = p.cache.join("sidecars");
    fs::create_dir(&elsewhere).unwrap();
    stay.push(elsewhere.join(format!("yt-dlp.{gone}-1.tmp")));
    fs::write(stay.last().unwrap(), "x").unwrap();

    assert_eq!(featherplay_store::remove_leftovers(&p), folders.len());
    for path in &stay {
        assert!(path.exists(), "{}", path.display());
    }
    assert_eq!(featherplay_store::remove_leftovers(&p), 0);
}

/// "Playing from" comes back with the queue; one this build can't read costs only itself.
#[test]
fn a_session_keeps_where_its_queue_came_from() {
    use featherplay_store::stats::{FromKind, Source};
    use featherplay_store::{PlayedFrom, save_session_with_owner};

    let home = TestHome::new("session-from");
    let p = home.paths();
    let from = PlayedFrom {
        label: "Late drive".into(),
        page: Some(Source {
            kind: FromKind::Playlist,
            id: Some("PL1".into()),
        }),
    };
    let s = queued(&["a", "b"]);
    save_session_with_owner(&s, 1, None, Some(&from), &p).unwrap();
    let loaded = load_session(&p).unwrap();
    assert_eq!(
        (loaded.session, loaded.playing_from),
        (s.clone(), Some(from))
    );

    let file = p.config.join("session.json");
    let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    json["playing_from"] = serde_json::json!([1, "x"]);
    fs::write(&file, json.to_string()).unwrap();
    let loaded = load_session(&p).unwrap();
    assert_eq!((loaded.session, loaded.playing_from), (s, None));
}

#[test]
fn tuning_is_optional_for_old_and_damaged_session_files() {
    use featherplay_core::radio::{RadioChoice, Tuning};
    let home = TestHome::new("session-tuning");
    let paths = home.paths();
    let mut session = queued(&["first", "next"]);
    session.tuning = Some(
        Tuning {
            choices: ["All", "Deep cuts"]
                .map(|name| RadioChoice {
                    label: name.into(),
                    playlist: "RDtest".into(),
                    params: name.replace(' ', ""),
                })
                .into(),
            original: 0,
            selected: 1,
            continuation: Some("page".into()),
        }
        .into(),
    );
    featherplay_store::save_session(&session, 1, &paths).unwrap();
    let file = paths.config.join("session.json");
    let raw = fs::read_to_string(&file).unwrap();
    #[derive(serde::Deserialize)]
    struct Previous {
        queue: Vec<Track>,
        index: usize,
        radio: bool,
        shuffle: bool,
        repeat: RepeatMode,
        position_ms: u64,
    }
    let old: Previous = serde_json::from_str(&raw).unwrap();
    assert_eq!(old.queue, *session.queue);
    assert_eq!(
        (
            old.index,
            old.radio,
            old.shuffle,
            old.repeat,
            old.position_ms
        ),
        (
            session.index,
            session.radio,
            session.shuffle,
            session.repeat,
            session.position_ms
        )
    );
    assert_eq!(load_session(&paths).unwrap().session, session);
    session.tuning = None;
    for broken in [
        raw.replace("\"selected\":1", "\"selected\":2"),
        raw.replace("\"page\"", &format!("\"{}\"", "x".repeat(16385))),
    ] {
        fs::write(&file, broken).unwrap();
        assert_eq!(load_session(&paths).unwrap().session, session);
    }
}
