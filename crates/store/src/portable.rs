//! The file a listener can take to another computer. Never serialize Settings here:
//! it contains private data and its forgiving reader would repair a damaged copy.
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{
    Accent, AccentColour, BarVisualizer, CardSize, ColourTheme, Equalizer, Loudness, LyricsSize,
    ReduceMotion, Settings, SidebarKind, SkipSilence, StreamingQuality, ThemeMode, atomic,
};

const FORMAT: &str = "featherplay-settings";
const VERSION: u32 = 1;
const LIMIT: usize = 64 * 1024;

// Keep the wire types, the two directions and the coverage check on one list.
// No defaults: every field of this version must be present.
macro_rules! portable {
    ($($key:ident: $ty:ty,)+) => {
        #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
        struct Values {
            $($key: $ty,)+
        }

        impl Values {
            fn from_settings(s: &Settings) -> Self {
                Self { $($key: s.$key.clone(),)+ }
            }
        }

        impl Edit {
            fn apply_changes(&self, s: &mut Settings) {
                $(if self.before.$key != self.after.$key && s.$key == self.before.$key {
                    s.$key = self.after.$key.clone();
                })+
            }
        }

        #[cfg(test)]
        #[test]
        fn every_setting_is_either_portable_or_explicitly_local() {
            let Settings {
                $($key: _,)+
                // This installation, desktop, hardware and window/session state.
                schema: _, close_action: _, tray_notice_shown: _, notifications: _,
                hotkeys: _, quick_search: _, quick_search_key: _, output_device: _,
                volume: _, queue_open: _, custom_theme: _, sign_in_browser: _,
                desktop_lyrics: _, mini_lyrics: _, mini_large: _, mini_place: _, mini_corner: _,
                tray_click_opens_window: _, start_in_tray: _, renderer: _, system_title_bar: _,
                backdrop: _, main_window: _,
                // Identity, collection, history, sharing and permission to record.
                identity: _, play_history: _, pins: _, shortcut_suggestions: _,
                keep_listening_stats: _, listening_stats_unknown: _,
                // Services and their options, endpoints, credentials and permissions.
                find_speakers: _, scrobbling: _, lastfm_enabled: _, listenbrainz_enabled: _,
                scrobble_other_media: _, alternative_titles: _, alternative_artists: _,
                sponsorblock: _, discord: _, discord_options: _, lyrics: _, lyrics_lrclib: _,
                lyrics_word_timed: _, lyrics_translation: _, lyrics_translation_target: _,
                lyrics_romanization: _, check_for_updates: _, install_updates: _,
                local_api: _, local_api_port: _, amuse: _, listen_together_relay: _,
                listen_together_name: _, listen_together_everyone: _,
                listen_together_skip_unplayable: _, dns_over_https: _, proxy: _,
                use_saved_proxy_auth: _,
            } = Settings::default();
        }
    };
}

portable! {
    language: String,
    theme: ThemeMode,
    colour_theme: ColourTheme,
    accent: Accent,
    custom_accent: AccentColour,
    theme_accent: bool,
    frosted_glass: bool,
    reduce_motion: ReduceMotion,
    zoom: u8,
    card_size: CardSize,
    library_list_view: bool,
    sidebar_collapsed: bool,
    sidebar_short: bool,
    sidebar_kind: SidebarKind,
    nowplaying_side_open: bool,
    bar_visualizer: BarVisualizer,
    shortcuts: bool,
    continue_listening: bool,
    settings_in_suggestions: bool,
    tooltips: bool,
    lyrics_size: LyricsSize,
    lyrics_effects: bool,
    prefer_song_versions: bool,
    skip_non_music_in_radio: bool,
    skip_disliked: bool,
    skip_explicit: bool,
    autoplay: bool,
    streaming_quality: StreamingQuality,
    playback_speed: u8,
    pitch_follows_speed: bool,
    skip_silence: SkipSilence,
    crossfade: u8,
    fade_on_skip: bool,
    sleep_timer: bool,
    sleep_fade: u8,
    keep_playing_on_output_device_change: bool,
    keep_awake_on_speaker: bool,
    volume_step: u8,
    equalizer: Equalizer,
    equalizer_bands: [i8; 5],
    loudness: Loudness,
    match_volumes: bool,
    mono: bool,
    balance: i8,
}

fn known_language(code: &str) -> bool {
    matches!(code, "system" | "en")
        || featherplay_core::i18n::languages()
            .iter()
            .any(|l| l.code == code)
}

impl Values {
    fn valid(&self) -> bool {
        known_language(&self.language)
            && Settings::VOLUME_STEPS.contains(&self.volume_step)
            && Settings::ZOOMS.contains(&self.zoom)
            && Settings::SPEEDS.contains(&self.playback_speed)
            && Settings::CROSSFADES.contains(&self.crossfade)
            && Settings::SLEEP_FADES.contains(&self.sleep_fade)
            && self.balance.unsigned_abs() <= Settings::BALANCE_MAX as u8
            && self
                .equalizer_bands
                .iter()
                .all(|db| db.unsigned_abs() <= Equalizer::MAX_DB as u8)
    }
}

#[derive(Serialize, Deserialize)]
struct Document {
    format: String,
    version: u32,
    device_settings_omitted: bool,
    settings: Values,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Read,
    TooLarge,
    Foreign,
    Broken,
    Newer,
}

/// No paths, user-entered strings or unrecognised values survive decoding.
pub struct File {
    document: Document,
    pub unknown: bool,
}

impl File {
    pub fn capture(s: &Settings) -> Self {
        let mut settings = Values::from_settings(s);
        // Even a manually edited language must never export arbitrary text.
        if !known_language(&settings.language) {
            settings.language = "system".into();
        }
        let defaults = Settings::default();
        let device_settings_omitted = s.output_device.is_some()
            || s.main_window.is_some()
            || s.mini_place.is_some()
            || s.mini_corner != defaults.mini_corner
            || s.mini_large
            || s.mini_lyrics
            || s.desktop_lyrics != defaults.desktop_lyrics
            || s.colour_theme == ColourTheme::Custom
            || s.custom_theme.is_some()
            || s.hotkeys.is_some()
            || s.quick_search
            || s.quick_search_key != defaults.quick_search_key
            || s.close_action != defaults.close_action
            || s.notifications
            || s.tray_click_opens_window
            || s.start_in_tray
            || s.sign_in_browser.is_some()
            || s.renderer != defaults.renderer
            || s.system_title_bar
            || s.backdrop != defaults.backdrop
            || s.local_api_port != Settings::LOCAL_API_PORT;
        Self {
            document: Document {
                format: FORMAT.into(),
                version: VERSION,
                device_settings_omitted,
                settings,
            },
            unknown: false,
        }
    }

    pub fn omitted(&self) -> bool {
        self.document.device_settings_omitted
            || self.document.settings.colour_theme == ColourTheme::Custom
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        if !self.document.settings.valid() || atomic::is_held(path) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let bytes = serde_json::to_vec_pretty(&self.document)?;
        atomic::write(path, &bytes)
    }

    pub fn read(path: &Path) -> Result<Self, Error> {
        if !path.is_file() {
            return Err(Error::Read);
        }
        let bytes = atomic::read_cache(path, LIMIT).map_err(|e| match e.kind() {
            io::ErrorKind::InvalidData => Error::TooLarge,
            _ => Error::Read,
        })?;
        Self::decode(&bytes)
    }

    fn decode(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > LIMIT {
            return Err(Error::TooLarge);
        }
        // Check the header before asking for this version's fields. Decode
        // again from the bytes so duplicate known keys fail too.
        let raw: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| Error::Broken)?;
        if raw["format"] != FORMAT {
            return Err(Error::Foreign);
        }
        if raw["version"]
            .as_u64()
            .is_some_and(|v| v > u64::from(VERSION))
        {
            return Err(Error::Newer);
        }
        let document: Document = serde_json::from_slice(bytes).map_err(|_| Error::Broken)?;
        if document.version != VERSION || !document.settings.valid() {
            return Err(Error::Broken);
        }
        // Reject noncanonical types (e.g. an object in place of a unit enum).
        // The extra keys are only counted, never merged into local settings.
        let fields = raw["settings"].as_object().ok_or(Error::Broken)?;
        let known = serde_json::to_value(&document.settings).map_err(|_| Error::Broken)?;
        let known = known.as_object().ok_or(Error::Broken)?;
        if known
            .iter()
            .any(|(key, value)| fields.get(key) != Some(value))
        {
            return Err(Error::Broken);
        }
        let unknown = fields.len() != known.len() || raw.as_object().is_some_and(|o| o.len() > 4);
        Ok(Self { document, unknown })
    }

    pub fn edit(self, current: &Settings) -> Option<Edit> {
        let before = Values::from_settings(current);
        let mut after = self.document.settings;
        // A custom palette refers to a local file. Never select one by name,
        // or activate an unrelated custom theme on the receiving computer.
        if after.colour_theme == ColourTheme::Custom {
            after.colour_theme = before.colour_theme;
            after.theme = before.theme;
        }
        (before != after).then_some(Edit { before, after })
    }
}

#[derive(Clone, Debug)]
pub struct Edit {
    before: Values,
    after: Values,
}

impl Edit {
    /// Preserve unrelated settings, including edits made while the disk
    /// was busy or while the Undo button was on screen.
    pub fn apply(&self, s: &mut Settings) {
        // The window derives the light/dark variant from the current desktop.
        // Both variants represent the same high contrast choice.
        if self.before.colour_theme != self.after.colour_theme
            && self.before.colour_theme.high_contrast()
            && s.colour_theme.high_contrast()
            && s.theme == self.before.theme
        {
            s.colour_theme = self.before.colour_theme;
        }
        self.apply_changes(s);
    }

    pub fn reversed(&self) -> Self {
        Self {
            before: self.after.clone(),
            after: self.before.clone(),
        }
    }
}

#[cfg(test)]
mod tests;
