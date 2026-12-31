//! Every setting by hand: what is pressed, and what is different then. This list
//! is not made from the page's own one, which would agree with any mistake in it.

use featherplay_controller::controller::{AccountAction, Action, QueueAction, TogetherAction};
use featherplay_integrations::together::Control;
use featherplay_store::{
    Accent, Backdrop, BarVisualizer, CardSize, CloseAction, DiscordStatusText, MiniCorner,
    Renderer, SkipSilence, StreamingQuality, ThemeMode,
};
use tokio::sync::mpsc::UnboundedReceiver;

use super::safety::sent;
use super::*;

type Edit = fn(&mut Settings);

macro_rules! turns {
    ($($name:expr => $($field:ident).+;)*) => {
        &[$(($name, |p| p.$($field).+ = !p.$($field).+)),*]
    };
}

/// Switches.
const SWITCHES: &[(&str, Edit)] = turns! {
    "Prefer song versions" => prefer_song_versions;
    "Autoplay similar songs when a list ends" => autoplay;
    "SponsorBlock" => sponsorblock;
    "Skip non-music in radio" => skip_non_music_in_radio;
    "Skip songs marked “Not for me”" => skip_disliked;
    "Skip explicit songs" => skip_explicit;
    "Fade on skip" => fade_on_skip;
    "Pitch follows speed" => pitch_follows_speed;
    "Sleep timer" => sleep_timer;
    "Skip songs most guests can't hear" => listen_together_skip_unplayable;
    "Match song volumes" => match_volumes;
    "Mono" => mono;
    "Keep playing when the output device changes" => keep_playing_on_output_device_change;
    "Find speakers on the network" => find_speakers;
    "Keep the PC awake while playing on a speaker" => keep_awake_on_speaker;
    "Show lyrics" => lyrics;
    "Look up synced lyrics on LRCLIB" => lyrics_lrclib;
    "Lyrics timed by the word" => lyrics_word_timed;
    "Translate" => lyrics_translation;
    "Romanize" => lyrics_romanization;
    "Lyrics glow and depth" => lyrics_effects;
    "Mini player lyrics" => mini_lyrics;
    "Desktop lyrics" => desktop_lyrics.on;
    "Lock desktop lyrics" => desktop_lyrics.locked;
    "Scrobble" => scrobbling;
    "Scrobble other media" => scrobble_other_media;
    "Use alternative titles" => alternative_titles;
    "Use alternative artists" => alternative_artists;
    "Scrobble to Last.fm" => lastfm_enabled;
    "Scrobble to ListenBrainz" => listenbrainz_enabled;
    "Listening stats" => keep_listening_stats;
    "Discord status" => discord;
    "Reconnect automatically" => discord_options.auto_reconnect;
    "Links" => discord_options.links;
    "Play song button" => discord_options.play_button;
    "Live lyrics" => discord_options.live_lyrics;
    "Romanize lyrics" => discord_options.romanize_lyrics;
    "Clear after a pause" => discord_options.clear_on_pause;
    "Frosted glass" => frosted_glass;
    "Show library as a list" => library_list_view;
    "Shortcuts" => shortcuts;
    "Continue listening" => continue_listening;
    "Suggest from what you play" => shortcut_suggestions;
    "Collapse sidebar" => sidebar_collapsed;
    "Now playing side panel" => nowplaying_side_open;
    "Start in the tray" => start_in_tray;
    "Turn off the mini player" => tray_click_opens_window;
    "Song notifications" => notifications;
    "Show tooltips" => tooltips;
    "Show settings in search suggestions" => settings_in_suggestions;
    "Quick search from anywhere" => quick_search;
    "Look up YouTube directly" => dns_over_https;
    "API server" => local_api;
    "Amuse" => amuse;
    "Add what I play to my history" => play_history;
    "Check for updates" => check_for_updates;
    "Download updates automatically" => install_updates;
};

/// Switches of more than one value.
const PAIRS: &[(&str, Edit)] = &[
    ("High contrast", |p| {
        p.colour_theme = if p.colour_theme == ColourTheme::Default {
            ColourTheme::HighContrastDark
        } else {
            ColourTheme::Default
        };
    }),
    ("Global hotkeys", |p| {
        p.hotkeys = match p.hotkeys {
            Some(_) => None,
            None => Some(featherplay_store::Hotkeys {
                play_pause: "Ctrl+Alt+Space".into(),
                next: "Ctrl+Alt+Right".into(),
                previous: "Ctrl+Alt+Left".into(),
            }),
        };
    }),
];

/// One of several answers, by its place.
const ANSWERS: &[(&str, &str, Edit)] = &[
    ("Skip silence", "2", |p| {
        p.skip_silence = SkipSilence::Everywhere;
    }),
    ("Crossfade", "3", |p| p.crossfade = 8),
    ("Playback speed", "3", |p| p.playback_speed = 125),
    ("Volume step", "3", |p| p.volume_step = 10),
    ("Fade out", "1", |p| p.sleep_fade = 10),
    ("Who can pause and skip in your rooms", "1", |p| {
        p.listen_together_everyone = true;
    }),
    ("Even out loudness", "2", |p| p.loudness = Loudness::Strong),
    ("Streaming quality", "1", |p| {
        p.streaming_quality = StreamingQuality::Standard;
    }),
    ("Translation language", "1", |p| {
        p.lyrics_translation_target = "en".into();
    }),
    ("Text size", "2", |p| p.lyrics_size = LyricsSize::Large),
    ("Desktop lyrics size", "2", |p| {
        p.desktop_lyrics.size = StripSize::Large;
    }),
    ("Status text", "0", |p| {
        p.discord_options.status_text = DiscordStatusText::App;
    }),
    ("Time", "1", |p| {
        p.discord_options.time = DiscordTime::Elapsed;
    }),
    ("Minutes", "more", |p| {
        p.discord_options.clear_after_minutes = 15;
    }),
    ("Appearance", "1", |p| p.theme = ThemeMode::Light),
    ("Theme", "4", |p| p.colour_theme = ColourTheme::Nord),
    ("Accent", "1", |p| p.accent = Accent::Red),
    ("Background", "1", |p| p.backdrop = Backdrop::Mica),
    ("Zoom", "more", |p| p.zoom = 110),
    ("Card size", "2", |p| p.card_size = CardSize::Large),
    ("Reduce motion", "0", |p| {
        p.reduce_motion = ReduceMotion::System;
    }),
    ("Player bar visualizer", "1", |p| {
        p.bar_visualizer = BarVisualizer::Blocks;
    }),
    ("Language", "1", |p| p.language = "en".into()),
    ("When I close the window", "2", |p| {
        p.close_action = CloseAction::Tray;
    }),
    ("Mini player opens at", "1", |p| {
        p.mini_corner = MiniCorner::TopLeft
    }),
    ("Title bar", "1", |p| p.system_title_bar = true),
    ("Draw with", "1", |p| p.renderer = Renderer::Software),
];

/// These are typed, moved, recorded, asked about or lead somewhere, which the
/// other tests do, or belong to the desktop.
const OTHERS: &[&str] = &[
    "Settings file",
    "Blocked artists",
    "Listen together",
    "Equalizer",
    "Balance",
    "Output device",
    "Tuned for your headphones",
    "Sound path",
    "Reset lyrics settings",
    "Last.fm API settings",
    "Stats",
    "Past listens",
    "Clear listening stats",
    "Clear activity",
    "Custom app ID",
    "Lyric format",
    "Lyrics offset",
    "Forget suggestions",
    LOGIN,
    "Show in the app menu",
    "Keyboard shortcuts",
    "Play or pause",
    "Next",
    "Previous",
    "Quick search",
    "Proxy",
    "Proxy credentials",
    "Port",
    "Access token",
    "Regenerate access token",
    "Music account",
    "Updates",
    "Logs and bug reports",
    "Licences",
];

/// The settings as the player has them after what was sent.
fn told(was: &Settings, actions: &mut UnboundedReceiver<Action>) -> Settings {
    let mut now = was.clone();
    while let Ok(action) = actions.try_recv() {
        match action {
            Action::Account(AccountAction::Set(change)) => change.apply(&mut now),
            Action::Queue(QueueAction::SidePanelOpen(open)) => now.nowplaying_side_open = open,
            Action::Together(TogetherAction::Settings(room)) => {
                now.listen_together_everyone = room.control == Control::Everyone;
                now.listen_together_skip_unplayable = room.skip_unplayable;
            }
            _ => {}
        }
    }
    now
}

struct Player {
    rt: Runtime<State>,
    actions: UnboundedReceiver<Action>,
}

impl Player {
    fn press(&mut self, key: &str) {
        self.rt.update(|_, tx| tx.scroll_key_to(key, 200.));
        self.rt.frame(1. / 60.);
        self.rt.click(key);
    }

    /// Press it, and only this is different: here, in the player and in the
    /// file it is kept in. Then it is as it was.
    fn check(&mut self, name: &str, key: &str, edit: Edit) {
        while self.actions.try_recv().is_ok() {}
        let was = self.rt.state.settings.clone();
        let mut then = was.clone();
        edit(&mut then);
        assert_ne!(then, was, "{name} is there already");
        if self.rt.find(key).is_none() {
            self.press(&format!("pref-{name}"));
            settle(&mut self.rt);
            // Two presses in one place at the same moment are a double click.
            self.rt.frame(0.3);
        }
        self.press(key);
        assert_eq!(self.rt.state.settings, then, "{name}");
        // The probe keeps no plays.
        if name != "Listening stats" {
            assert_eq!(told(&was, &mut self.actions), then, "{name} was not sent");
        }
        let kept = toml::to_string(&then).unwrap();
        assert_eq!(toml::from_str::<Settings>(&kept).unwrap(), then, "{name}");
        self.rt.update(|s, _| {
            s.settings = was;
            s.update_theme();
        });
        self.rt.frame(1. / 60.);
    }
}

#[test]
fn every_setting_works_in_its_section_and_where_a_search_finds_it() {
    let _scope = HeadlessScopeGuard::enter();
    let known = || {
        let switches = SWITCHES.iter().chain(PAIRS).map(|(name, _)| *name);
        let answers = ANSWERS.iter().map(|(name, ..)| *name);
        switches.chain(answers).chain(OTHERS.iter().copied())
    };
    let mut listed: Vec<_> = known().collect();
    let mut there: Vec<_> = table::all().map(|(_, e)| e.name).collect();
    listed.sort_unstable();
    there.sort_unstable();
    assert_eq!(listed, there);

    let mut rt = window(|s| {
        safety::connected(s);
        s.signed_in = true;
        // Wayland leaves some of them out, which has a test of its own.
        s.preferences.wayland = Some(false);
        let p = &mut s.settings;
        // A proxy would find the servers itself.
        p.proxy.clear();
        p.colour_theme = ColourTheme::Default;
        p.theme = ThemeMode::Dark;
        p.zoom = 100;
        p.hotkeys = Some(editor::default_keys());
        p.discord_options.clear_after_minutes = 10;
        s.update_theme();
    });
    let actions = rt.state.transport.capture_actions();
    let mut player = Player { rt, actions };
    let mut frame = None;
    for section in &SECTIONS {
        let rt = &mut player.rt;
        open(rt, section.tab);
        let body = format!("preferences-body-{}", section.tab as usize);
        let [x, y, w, _] = rt.presented(&body).unwrap().0;
        let was = *frame.get_or_insert([x, y, w]);
        assert_eq!([x, y, w], was, "{} moves the page", section.name);
        let entries = section.groups.iter().flat_map(|group| group.rows);
        for e in entries {
            if !e.available(&player.rt.state) {
                continue;
            }
            assert!(
                player.rt.find(&row(e.name)).is_some(),
                "{} has no row",
                e.name
            );
            let key = format!("pref-{}", e.name);
            let mut switches = SWITCHES.iter().chain(PAIRS);
            let switch = switches.find(|(name, _)| *name == e.name);
            if let Some((name, edit)) = switch {
                player.check(name, &key, *edit);
            }
            if let Some((name, at, edit)) = ANSWERS.iter().find(|(name, ..)| *name == e.name) {
                player.check(name, &format!("{key}-{at}"), *edit);
            }
        }
        // What was found stays open from one search to the next.
        let mut led = false;
        for e in section.groups.iter().flat_map(|group| group.rows) {
            if !e.available(&player.rt.state) || e.name == "Licences" {
                continue;
            }
            let key = format!("pref-{}", e.name);
            let mut switches = SWITCHES.iter().chain(PAIRS);
            let switch = switches.find(|(name, _)| *name == e.name);
            // The switches above brought the saved filters, which block nobody.
            if e.name == "Blocked artists" {
                player.rt.state.filters.artists = vec![ArtistRef {
                    name: "Somebody".into(),
                    id: None,
                }];
            }
            let label = e.label(&player.rt.state);
            player.rt.update(|s, _| {
                s.preferences.search = TextEdit::new(label.clone());
                page::searched(s);
            });
            for _ in 0..2 {
                player.rt.frame(1. / 60.);
            }
            assert!(
                player.rt.find(&row(e.name)).is_some(),
                "{label} is not found"
            );
            if let Some((name, edit)) = switch {
                player.check(name, &key, *edit);
            }
            // Its name leads there, and that is all it does. Where each way ends
            // is for the test of the ways.
            if std::mem::replace(&mut led, true) {
                continue;
            }
            sent(&mut player.actions);
            let was = player.rt.state.settings.clone();
            player.press(&format!("pref-show-{}", e.name));
            settle(&mut player.rt);
            landed(&player.rt, section.tab, e);
            assert_eq!(player.rt.state.settings, was, "{label}");
            assert_eq!(sent(&mut player.actions), [""; 0], "{label}");
        }
    }
}
