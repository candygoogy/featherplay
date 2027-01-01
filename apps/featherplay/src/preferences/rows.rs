//! What each setting of the table holds.

use featherplay_controller::controller::Change;
use featherplay_integrations::together::Control;
use featherplay_store::{
    BarVisualizer, CloseAction, DesktopLyrics, Loudness, LyricsSize, MiniCorner, ReduceMotion,
    Settings, SkipSilence, StripSize,
};

use super::aside::Side;
use super::editor::{Field, Keys, default_keys};
use super::form::{Answer, Form, Row};
use super::table::{
    AWAKE, CORNER, DEVICE_CHANGE, DISLIKED, Entry, LOGIN, ROOM_CONTROL, ROOM_SKIP, floats,
    hears_keys,
};
use super::{Open, State, about, equalizer, playback, save, services, startup_apps, window};
use crate::Page;

const SIZES: [&str; 3] = ["Small", "Medium", "Large"];

pub(super) fn row(f: &Form<'_>, e: &Entry) -> Row {
    // Picked first and called once, so that each stays a function of its own.
    // Built into this one, they take much more of the exe.
    let own: fn(&Form<'_>, &Entry) -> Row = match e.name {
        "Blocked artists" => playback::blocked,
        "Equalizer" => equalizer::equalizer,
        "Balance" => playback::balance,
        "Output device" => playback::output,
        "Streaming quality" => playback::quality,
        "Tuned for your headphones" => super::headphones::row,
        "Sound path" => super::headphones::path_row,
        "Scrobble to Last.fm" => services::lastfm,
        "Last.fm API settings" => services::lastfm_keys,
        "Scrobble to ListenBrainz" => services::brainz,
        "Discord status" => services::discord,
        "Appearance" => window::appearance,
        "Theme" => window::theme,
        "Accent" => window::accent,
        "Zoom" => window::zoom,
        "Card size" => window::cards,
        "High contrast" => window::high_contrast,
        "Now playing side panel" => window::side_panel,
        "Settings file" => super::file::row,
        LOGIN => startup_apps::login,
        "Show in the app menu" => startup_apps::menu,
        "Title bar" => window::title_bar,
        "Background" => window::background,
        "Draw with" => window::draw_with,
        "Look up YouTube directly" => services::direct,
        "Proxy credentials" => services::proxy_login,
        "API server" => services::api,
        "Amuse" => services::amuse,
        "Add what I play to my history" => services::history,
        "Desktop lyrics" if !floats(f.s) => services::wayland,
        "Quick search from anywhere" if !hears_keys(f.s) => services::wayland,
        "Reconnect automatically"
        | "Live lyrics"
        | "Romanize lyrics"
        | "Lyric format"
        | "Lyrics offset"
        | "Play song button"
        | "Links"
        | "Time"
        | "Status text"
        | "Clear activity"
        | "Clear after a pause"
        | "Minutes" => services::discord_row,
        "Past listens" => |f, _| services::past(f),
        "Access token" => |f, _| services::token(f),
        "Updates" => |f, _| about::updates(f),
        "Logs and bug reports" => |f, _| about::logs(f),
        _ => plain,
    };
    own(f, e)
}

fn plain(f: &Form<'_>, e: &Entry) -> Row {
    let s = f.s;
    let p = &s.settings;
    match e.name {
        "Prefer song versions" => {
            f.toggle(e, |p| p.prefer_song_versions, Change::PreferSongVersions)
        }
        "Autoplay similar songs when a list ends" => f.toggle(e, |p| p.autoplay, Change::Autoplay),
        "Skip non-music in radio" => f.toggle(
            e,
            |p| p.skip_non_music_in_radio,
            Change::SkipNonMusicInRadio,
        ),
        "SponsorBlock" => f.toggle(e, |p| p.sponsorblock, Change::Sponsorblock),
        DISLIKED => f.toggle(e, |p| p.skip_disliked, Change::SkipDisliked),
        "Skip explicit songs" => f.toggle(e, |p| p.skip_explicit, Change::SkipExplicit),
        "Skip silence" => f.pick(
            e,
            p.skip_silence,
            [
                (SkipSilence::Off, "Off"),
                (SkipSilence::StartAndEnd, "Start and end"),
                (SkipSilence::Everywhere, "Everywhere"),
            ],
            |_, v| Change::SkipSilence(v),
        ),
        "Crossfade" => f.pick(
            e,
            p.crossfade,
            Settings::CROSSFADES
                .into_iter()
                .zip(["Off", "2 s", "5 s", "8 s", "12 s"]),
            |_, v| Change::Crossfade(v),
        ),
        "Fade on skip" => f.toggle(e, |p| p.fade_on_skip, Change::FadeOnSkip),
        "Playback speed" => {
            let mut speeds = Settings::SPEEDS.to_vec();
            if let Err(i) = speeds.binary_search(&p.playback_speed) {
                speeds.insert(i, p.playback_speed);
            }
            let answers = speeds
                .into_iter()
                .map(|v| Answer::new(v, crate::controls::speed_label(v)))
                .collect();
            f.answers(e, Some(p.playback_speed), None, answers, |s, v| {
                save(s, Change::PlaybackSpeed(v));
            })
        }
        "Pitch follows speed" => f.toggle(e, |p| p.pitch_follows_speed, Change::PitchFollowsSpeed),
        "Volume step" => f.pick(
            e,
            p.volume_step,
            Settings::VOLUME_STEPS
                .into_iter()
                .zip(["1%", "2%", "5%", "10%"]),
            |_, v| Change::VolumeStep(v),
        ),
        "Sleep timer" => f.toggle(e, |p| p.sleep_timer, Change::SleepTimer),
        "Fade out" => f.pick(
            e,
            p.sleep_fade,
            Settings::SLEEP_FADES
                .into_iter()
                .zip(["No fade", "10 s", "20 s", "30 s"]),
            |_, v| Change::SleepFade(v),
        ),
        "Listen together" => go(f, e, /* tr */ "Open", Page::Room),
        ROOM_CONTROL => f.answers(
            e,
            Some(p.listen_together_everyone),
            None,
            vec![
                Answer::new(false, f.tr("Only me")),
                Answer::new(true, f.tr("Everyone")),
            ],
            |s, all| {
                crate::rooms::set_defaults(s, |room| {
                    room.control = if all {
                        Control::Everyone
                    } else {
                        Control::Host
                    };
                });
            },
        ),
        ROOM_SKIP => f.switch(e, p.listen_together_skip_unplayable, |s: &mut State| {
            crate::rooms::set_defaults(s, |room| room.skip_unplayable = !room.skip_unplayable);
        }),

        "Match song volumes" => f.toggle(e, |p| p.match_volumes, Change::MatchVolumes),
        "Even out loudness" => f.pick(
            e,
            p.loudness,
            [
                (Loudness::Off, "Off"),
                (Loudness::Light, "Light"),
                (Loudness::Strong, "Strong"),
            ],
            |_, v| Change::Loudness(v),
        ),
        "Mono" => f.toggle(e, |p| p.mono, Change::Mono),
        DEVICE_CHANGE => f.toggle(
            e,
            |p| p.keep_playing_on_output_device_change,
            Change::KeepPlayingOnOutputDeviceChange,
        ),
        "Find speakers on the network" => f.toggle(e, |p| p.find_speakers, Change::FindSpeakers),
        AWAKE => f.toggle(e, |p| p.keep_awake_on_speaker, Change::KeepAwakeOnSpeaker),

        "Show lyrics" => f.toggle(e, |p| p.lyrics, Change::Lyrics),
        "Look up synced lyrics on LRCLIB" => f.toggle(e, |p| p.lyrics_lrclib, Change::LyricsLrclib),
        "Lyrics timed by the word" => f.toggle(e, |p| p.lyrics_word_timed, Change::LyricsWordTimed),
        "Translate" => f.toggle(e, |p| p.lyrics_translation, Change::LyricsTranslation),
        "Translation language" => window::languages(f, e, true),
        "Romanize" => f.toggle(e, |p| p.lyrics_romanization, Change::LyricsRomanization),
        "Text size" => f.pick(
            e,
            p.lyrics_size,
            LyricsSize::ALL.into_iter().zip(SIZES),
            |_, v| Change::LyricsSize(v),
        ),
        "Lyrics glow and depth" => {
            let row = f.toggle(e, |p| p.lyrics_effects, Change::LyricsEffects);
            if !p.lyrics_effects || crate::lyrics::effects(s) {
                row
            } else if s.theme.high_contrast {
                row.text(f.tr(/* tr */ "Off for now: high contrast is on."))
            } else {
                row.text(f.tr(/* tr */ "Off for now: it needs the graphics card."))
            }
        }
        "Mini player lyrics" => f.toggle(e, |p| p.mini_lyrics, Change::MiniLyrics),
        "Desktop lyrics" => f.switch(e, p.desktop_lyrics.on, |s: &mut State| {
            let mut strip = s.settings.desktop_lyrics.clone();
            strip.on = !strip.on;
            save(s, Change::DesktopLyrics(strip));
        }),
        "Lock desktop lyrics" => f.switch(e, p.desktop_lyrics.locked, |s: &mut State| {
            let mut strip = s.settings.desktop_lyrics.clone();
            strip.locked = !strip.locked;
            save(s, Change::DesktopLyrics(strip));
        }),
        "Desktop lyrics size" => f.pick(
            e,
            p.desktop_lyrics.size,
            StripSize::ALL.into_iter().zip(SIZES),
            |p, v| {
                let mut strip = p.desktop_lyrics.clone();
                strip.size = v;
                Change::DesktopLyrics(strip)
            },
        ),
        "Reset lyrics settings" => services::asked(
            f,
            e,
            Open::ResetLyrics,
            /* tr */ "Reset…",
            /* tr */ "Reset lyrics settings?",
            "Reset",
            reset_lyrics,
        ),

        "Scrobble" => f.toggle(e, |p| p.scrobbling, Change::Scrobbling),
        "Scrobble other media" => {
            f.toggle(e, |p| p.scrobble_other_media, Change::ScrobbleOtherMedia)
        }
        "Use alternative titles" => {
            f.toggle(e, |p| p.alternative_titles, Change::AlternativeTitles)
        }
        "Use alternative artists" => {
            f.toggle(e, |p| p.alternative_artists, Change::AlternativeArtists)
        }
        "Listening stats" => f.switch(e, p.keep_listening_stats, crate::stats::toggle),
        "Clear listening stats" if crate::stats::busy(s) => f.quiet(&f.tr("Unavailable")),
        "Clear listening stats" => services::asked(
            f,
            e,
            Open::ClearStats,
            "Clear…",
            "Clear every play kept on this PC? This can't be undone.",
            "Clear",
            crate::stats::clear,
        ),
        "Stats" => go(f, e, /* tr */ "Open", Page::Stats),

        "Custom app ID" => {
            let empty = f.tr("Default (featherplay)");
            f.typed(e, Field::DiscordId, 230., &empty)
        }

        "Language" => window::languages(f, e, false),
        "Show library as a list" => f.toggle(e, |p| p.library_list_view, Change::LibraryListView),
        "Reduce motion" => f.pick(
            e,
            p.reduce_motion,
            ReduceMotion::ALL.into_iter().zip(["System", "On", "Off"]),
            |_, v| Change::ReduceMotion(v),
        ),
        "Continue listening" => f.toggle(e, |p| p.continue_listening, Change::ContinueListening),
        "Shortcuts" => f.toggle(e, |p| p.shortcuts, Change::Shortcuts),
        "Suggest from what you play" => {
            f.toggle(e, |p| p.shortcut_suggestions, Change::ShortcutSuggestions)
        }
        "Forget suggestions" if !crate::home::can_forget(s) => f.quiet(&f.tr("Unavailable")),
        "Forget suggestions" => services::asked(
            f,
            e,
            Open::Forget,
            /* tr */ "Forget…",
            /* tr */ "Forget what Shortcuts learned? Your pins stay.",
            /* tr */ "Forget",
            crate::home::forget,
        ),
        "Player bar visualizer" => f.pick(
            e,
            p.bar_visualizer,
            BarVisualizer::ALL.into_iter().zip(["Off", "Bars", "Line"]),
            |_, v| Change::BarVisualizer(v),
        ),
        "Collapse sidebar" => f.toggle(e, |p| p.sidebar_collapsed, Change::SidebarCollapsed),

        "Start in the tray" => {
            let row = f.toggle(e, |p| p.start_in_tray, Change::StartInTray);
            if crate::desktop::can_hide(s) {
                row
            } else {
                row.text(f.tr("Starts minimised. Open featherplay from your dock or taskbar."))
            }
        }
        "When I close the window" => f.pick(
            e,
            p.close_action,
            [
                (CloseAction::Ask, "Ask"),
                (CloseAction::Quit, "Close featherplay"),
                (CloseAction::Tray, "Keep playing in the tray"),
            ],
            |_, v| Change::CloseAction(v),
        ),
        "Turn off the mini player" => f.toggle(
            e,
            |p| p.tray_click_opens_window,
            Change::TrayClickOpensWindow,
        ),
        CORNER => f.pick(
            e,
            p.mini_corner,
            MiniCorner::ALL.into_iter().zip([
                /* tr */ "Next to the tray",
                /* tr */ "Top left",
                /* tr */ "Top right",
                /* tr */ "Bottom left",
                /* tr */ "Bottom right",
            ]),
            |_, v| Change::MiniCorner(v),
        ),
        "Song notifications" => f.toggle(e, |p| p.notifications, Change::Notifications),
        "Show tooltips" => f.toggle(e, |p| p.tooltips, Change::Tooltips),
        "Show settings in search suggestions" => f.toggle(
            e,
            |p| p.settings_in_suggestions,
            Change::SettingsInSuggestions,
        ),
        "Keyboard shortcuts" => {
            let show = |s: &mut State| s.menus.shortcuts = true;
            let mut row = f.way(
                "pref-Keyboard shortcuts",
                /* tr */ "Show shortcuts",
                show,
            );
            let caps = crate::ui::parts::keys::caps(
                f.look,
                "Ctrl+/",
                crate::ui::tokens::Type::Time,
                f.look.ink,
            );
            row.controls.insert(0, caps.a11y_hidden());
            if f.side == Side::Keys {
                row.text = Some(String::new());
            }
            row
        }
        "Global hotkeys" => f.switch(e, p.hotkeys.is_some(), |s: &mut State| {
            s.preferences.stop_hearing();
            let keys = s.settings.hotkeys.is_none().then(default_keys);
            save(s, Change::Hotkeys(keys));
        }),
        "Play or pause" => f.keys(e, Keys::PlayPause),
        "Next" => f.keys(e, Keys::Next),
        "Previous" => f.keys(e, Keys::Previous),
        "Quick search from anywhere" => f.toggle(e, |p| p.quick_search, Change::QuickSearch),
        "Quick search" => f.keys(e, Keys::QuickSearch),
        "Frosted glass" => f.toggle(e, |p| p.frosted_glass, Change::FrostedGlass),

        "Proxy" => {
            let empty = f.tr("System proxy");
            f.typed(e, Field::Proxy, 300., &empty)
        }
        "Port" => f.typed(e, Field::Port, 92., ""),
        "Regenerate access token" => services::asked(
            f,
            e,
            Open::Regenerate,
            /* tr */ "Regenerate…",
            "Apps using your current token will be disconnected.",
            "Regenerate",
            services::regenerate,
        ),

        "Music account" => {
            let row = go(
                f,
                e,
                if s.signed_in {
                    /* tr */
                    "Open"
                } else {
                    "Sign in"
                },
                Page::Account,
            );
            row.text(f.tr(if s.signed_in {
                "Your accounts, and signing out."
            } else {
                "Not signed in. You can still search and listen to radio."
            }))
        }

        "Check for updates" => f.toggle(e, |p| p.check_for_updates, Change::CheckForUpdates),
        "Download updates automatically" => {
            f.toggle(e, |p| p.install_updates, Change::InstallUpdates)
        }
        _ => Row::default(),
    }
}

fn go(f: &Form<'_>, e: &Entry, label: &'static str, page: Page) -> Row {
    let key = format!("pref-{}", e.name);
    f.way(&key, label, move |s: &mut State| s.navigate(page))
}

/// The text size, the strip over other apps and what was chosen for songs. What
/// is on stays on, and so does who is asked for lyrics.
fn reset_lyrics(s: &mut State) {
    #[cfg(not(feature = "probe"))]
    crate::lyrics::flush_place(s);
    let p = &s.settings;
    let strip = DesktopLyrics {
        on: p.desktop_lyrics.on,
        hinted: p.desktop_lyrics.hinted,
        ..DesktopLyrics::default()
    };
    if strip != p.desktop_lyrics {
        save(s, Change::DesktopLyrics(strip));
    }
    if s.settings.lyrics_size != LyricsSize::default() {
        save(s, Change::LyricsSize(LyricsSize::default()));
    }
    crate::lyrics::forget_choices(s);
}
