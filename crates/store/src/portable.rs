//! The file a listener can take to another computer. Never serialize Settings here:
//! it contains private data and its forgiving reader would repair a damaged copy.
use std::collections::BTreeSet;
use std::io;
use std::path::Path;

use featherplay_core::player::SPEED_RANGE;
use serde::{Deserialize, Serialize};

use crate::folders::{AccountFolders, PortableFolder, validate_portable};
use crate::{
    Accent, AccentColour, Backdrop, BarVisualizer, CardSize, CloseAction, ColourTheme,
    DiscordOptions, Equalizer, Hotkeys, Loudness, LyricsSize, MiniCorner, ReduceMotion, Renderer,
    Settings, SidebarKind, SkipSilence, StreamingQuality, StripSize, TRANSLATION_FOLLOWS_APP,
    ThemeMode, atomic,
};

const FORMAT: &str = "featherplay-settings";
const VERSION: u32 = 1;
const LIMIT: usize = 64 * 1024;

// Keep the wire types, the two directions and the coverage check on one list.
// Derive a separate wire type for the strip so a screen or place can never travel.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Strip {
    on: bool,
    locked: bool,
    size: StripSize,
}

macro_rules! portable {
    ($($key:ident: $ty:ty,)+ ; $($group:ident: $kind:ident { $($part:ident,)+ })+) => {
        #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(default)]
        struct Values {
            $($key: $ty,)+
            $($group: $kind,)+
        }

        impl Default for Values {
            fn default() -> Self {
                Self::from_settings(&Settings::default())
            }
        }

        impl Values {
            fn from_settings(s: &Settings) -> Self {
                Self {
                    $($key: s.$key.clone(),)+
                    $($group: $kind { $($part: s.$group.$part.clone(),)+ },)+
                }
            }

            // Defaults are just for decoding. A field absent in an older copy
            // always keeps the value from the receiving installation.
            fn keep_missing(&mut self, before: &Self, missing: &BTreeSet<String>) {
                $(if missing.contains(stringify!($key)) {
                    self.$key = before.$key.clone();
                })+
                $($(if missing.contains(stringify!($group)) ||
                    missing.contains(concat!(stringify!($group), ".", stringify!($part))) {
                    self.$group.$part = before.$group.$part.clone();
                })+)+
            }
        }

        impl Edit {
            fn apply_changes(&self, s: &mut Settings) {
                $(if self.before.$key != self.after.$key && s.$key == self.before.$key {
                    s.$key = self.after.$key.clone();
                })+
                $($(if self.before.$group.$part != self.after.$group.$part
                    && s.$group.$part == self.before.$group.$part {
                    s.$group.$part = self.after.$group.$part.clone();
                })+)+
            }
        }

        #[cfg(test)]
        #[test]
        fn every_setting_is_either_portable_or_explicitly_local() {
            let Settings {
                $($key: _,)+
                $($group: _,)+
                schema: _, tray_notice_shown: _, output_device: _, volume: _,
                queue_open: _, custom_theme: _, sign_in_browser: _, mini_place: _,
                main_window: _, identity: _, pins: _, listening_stats_unknown: _,
                local_api: _, local_api_port: _, amuse: _, listen_together_relay: _,
                listen_together_name: _, dns_over_https: _, proxy: _, use_saved_proxy_auth: _,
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
    close_action: CloseAction,
    tray_click_opens_window: bool,
    start_in_tray: bool,
    notifications: bool,
    hotkeys: Option<Hotkeys>,
    quick_search: bool,
    quick_search_key: String,
    find_speakers: bool,
    scrobbling: bool,
    lastfm_enabled: bool,
    listenbrainz_enabled: bool,
    scrobble_other_media: bool,
    alternative_titles: bool,
    alternative_artists: bool,
    sponsorblock: bool,
    discord: bool,
    lyrics: bool,
    lyrics_lrclib: bool,
    lyrics_word_timed: bool,
    lyrics_translation: bool,
    lyrics_translation_target: String,
    lyrics_romanization: bool,
    mini_lyrics: bool,
    mini_large: bool,
    mini_corner: MiniCorner,
    play_history: bool,
    keep_listening_stats: bool,
    shortcut_suggestions: bool,
    check_for_updates: bool,
    install_updates: bool,
    listen_together_everyone: bool,
    listen_together_skip_unplayable: bool,
    renderer: Renderer,
    system_title_bar: bool,
    backdrop: Backdrop,
    ;
    desktop_lyrics: Strip { on, locked, size, }
    discord_options: DiscordOptions {
        auto_reconnect, clear_on_pause, clear_after_minutes, time, status_text, links,
        play_button, live_lyrics, lyric_status, romanize_lyrics, lyric_format,
        lyric_offset_ms, custom_app_id,
    }
}

fn known_language(code: &str) -> bool {
    matches!(code, "system" | "en")
        || featherplay_core::i18n::languages()
            .iter()
            .any(|l| l.code == code)
}

fn valid_translation_target(target: &str) -> bool {
    target == TRANSLATION_FOLLOWS_APP
        || (!matches!(target, "system" | "qps-ploc") && known_language(target))
}

impl Values {
    fn valid(&self) -> bool {
        let d = &self.discord_options;
        let key = |k: &str| k.len() <= 128 && !k.chars().any(char::is_control);
        known_language(&self.language)
            && valid_translation_target(&self.lyrics_translation_target)
            && crate::settings::is_valid_discord_app_id(&d.custom_app_id)
            && d.custom_app_id == d.custom_app_id.trim()
            && DiscordOptions::valid_lyric_format(&d.lyric_format)
            && d.lyric_offset_ms.unsigned_abs() <= DiscordOptions::MAX_LYRIC_OFFSET_MS as u32
            && d.clear_after_minutes <= DiscordOptions::MAX_MINUTES
            && key(&self.quick_search_key)
            && self
                .hotkeys
                .as_ref()
                .is_none_or(|keys| key(&keys.play_pause) && key(&keys.next) && key(&keys.previous))
            && Settings::VOLUME_STEPS.contains(&self.volume_step)
            && Settings::ZOOMS.contains(&self.zoom)
            && SPEED_RANGE.contains(&self.playback_speed)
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
    // Older readers reject the whole file for a non-preset in settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fine_speed: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    playlist_folders: Option<Vec<PortableFolder>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Read,
    TooLarge,
    Foreign,
    Broken,
    Newer,
}

/// Only recognised fields survive decoding. Missing names are kept until
/// the receiving window has its current settings to hand.
pub struct File {
    document: Document,
    pub unknown: bool,
    missing: BTreeSet<String>,
}

impl File {
    pub fn capture(s: &Settings) -> Self {
        let mut settings = Values::from_settings(s);
        // Bring lenient values to what the app really uses so saving never fails
        // on a settings.toml that loaded cleanly.
        if !known_language(&settings.language) {
            settings.language = "system".into();
        }
        if !valid_translation_target(&settings.lyrics_translation_target) {
            settings.lyrics_translation_target = TRANSLATION_FOLLOWS_APP.into();
        }
        let d = &mut settings.discord_options;
        d.custom_app_id = s
            .discord_options
            .valid_custom_app_id()
            .unwrap_or_default()
            .to_owned();
        d.clear_after_minutes = d.clear_after_minutes.min(DiscordOptions::MAX_MINUTES);
        let lyric_format = d.lyric_format.trim();
        d.lyric_format = if DiscordOptions::valid_lyric_format(lyric_format) {
            lyric_format.to_owned()
        } else {
            String::new()
        };
        d.lyric_offset_ms = d.lyric_offset_ms.clamp(
            -DiscordOptions::MAX_LYRIC_OFFSET_MS,
            DiscordOptions::MAX_LYRIC_OFFSET_MS,
        );
        if !Settings::VOLUME_STEPS.contains(&settings.volume_step) {
            settings.volume_step = Settings::VOLUME_STEP;
        }
        if !Settings::ZOOMS.contains(&settings.zoom) {
            settings.zoom = Settings::ZOOM;
        }
        let fine_speed = if Settings::SPEEDS.contains(&settings.playback_speed) {
            None
        } else {
            let speed = std::mem::replace(&mut settings.playback_speed, Settings::NORMAL_SPEED);
            SPEED_RANGE.contains(&speed).then_some(speed)
        };
        if !Settings::CROSSFADES.contains(&settings.crossfade) {
            settings.crossfade = 0;
        }
        if !Settings::SLEEP_FADES.contains(&settings.sleep_fade) {
            settings.sleep_fade = Settings::SLEEP_FADE;
        }
        if settings.balance.unsigned_abs() > Settings::BALANCE_MAX as u8 {
            settings.balance = 0;
        }
        for db in &mut settings.equalizer_bands {
            *db = (*db).clamp(-Equalizer::MAX_DB, Equalizer::MAX_DB);
        }
        let device_settings_omitted = s.output_device.is_some()
            || s.main_window.is_some()
            || s.mini_place.is_some()
            || s.desktop_lyrics.place.is_some()
            || s.colour_theme == ColourTheme::Custom
            || s.custom_theme.is_some()
            || s.sign_in_browser.is_some()
            || s.local_api_port != Settings::LOCAL_API_PORT;
        Self {
            document: Document {
                format: FORMAT.into(),
                version: VERSION,
                device_settings_omitted,
                fine_speed,
                settings,
                playlist_folders: None,
            },
            unknown: false,
            missing: BTreeSet::new(),
        }
    }

    /// Opt-in capture that also includes folder names and bare playlist IDs.
    /// Never includes account names, account IDs, local folder IDs or open state.
    pub fn capture_with_folders(s: &Settings, folders: &AccountFolders) -> Self {
        let mut file = Self::capture(s);
        let portable = folders.to_portable();
        if !portable.is_empty() {
            file.document.playlist_folders = Some(portable);
        }
        file
    }

    /// Playlist folders carried by this settings file (empty when none were included).
    pub fn folders(&self) -> &[PortableFolder] {
        self.document.playlist_folders.as_deref().unwrap_or(&[])
    }

    pub fn omitted(&self) -> bool {
        self.document.device_settings_omitted
            || self.document.settings.colour_theme == ColourTheme::Custom
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        if !self.document.settings.valid() || atomic::is_held(path) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        if let Some(folders) = &self.document.playlist_folders
            && validate_portable(folders).is_err()
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let bytes = serde_json::to_vec_pretty(&self.document)?;
        if bytes.len() > LIMIT {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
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
        // Compare supplied values with their canonical wire representation.
        // This rejects both malformed enum shapes and anything the forgiving
        // local Discord reader would have silently repaired.
        let mut missing = BTreeSet::new();
        let known_top = [
            "format",
            "version",
            "device_settings_omitted",
            "fine_speed",
            "settings",
            "playlist_folders",
        ];
        let mut unknown = raw
            .as_object()
            .is_some_and(|o| o.keys().any(|key| !known_top.contains(&key.as_str())));
        let known = serde_json::to_value(&document.settings).map_err(|_| Error::Broken)?;
        compare(&known, &raw["settings"], "", &mut missing, &mut unknown)?;
        if raw.get("fine_speed").is_some()
            && (!document
                .fine_speed
                .is_some_and(|v| SPEED_RANGE.contains(&v))
                || raw["settings"]["playback_speed"] != Settings::NORMAL_SPEED)
        {
            return Err(Error::Broken);
        }
        if let Some(folders) = &document.playlist_folders {
            validate_portable(folders).map_err(|_| Error::Broken)?;
            let known_folders = serde_json::to_value(folders).map_err(|_| Error::Broken)?;
            if raw.get("playlist_folders") != Some(&known_folders) {
                return Err(Error::Broken);
            }
        } else if raw
            .as_object()
            .is_some_and(|o| o.contains_key("playlist_folders"))
        {
            return Err(Error::Broken);
        }
        Ok(Self {
            document,
            unknown,
            missing,
        })
    }

    pub fn edit(self, current: &Settings) -> Option<Edit> {
        let before = Values::from_settings(current);
        let mut after = self.document.settings;
        if let Some(speed) = self.document.fine_speed {
            after.playback_speed = speed;
        }
        after.keep_missing(&before, &self.missing);
        // A custom palette refers to a local file. Never select one by name,
        // or activate an unrelated custom theme on the receiving computer.
        if after.colour_theme == ColourTheme::Custom {
            after.colour_theme = before.colour_theme;
            after.theme = before.theme;
        }
        (before != after).then_some(Edit { before, after })
    }
}

fn compare(
    known: &serde_json::Value,
    supplied: &serde_json::Value,
    prefix: &str,
    missing: &mut BTreeSet<String>,
    unknown: &mut bool,
) -> Result<(), Error> {
    let known = known.as_object().ok_or(Error::Broken)?;
    let fields = supplied.as_object().ok_or(Error::Broken)?;
    *unknown |= fields.keys().any(|key| !known.contains_key(key));
    for (name, value) in known {
        match fields.get(name) {
            None => {
                missing.insert(format!("{prefix}{name}"));
            }
            Some(actual) if value.is_object() => {
                compare(value, actual, &format!("{prefix}{name}."), missing, unknown)?;
            }
            Some(actual) if value != actual => return Err(Error::Broken),
            _ => {}
        }
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct Edit {
    before: Values,
    after: Values,
}

impl Edit {
    /// Fixture players share the OS credential store. Accept only the
    /// playback changes allowed through the offline action filter.
    pub fn restrict_to_playback(&mut self) {
        let mut allowed = self.before.clone();
        let a = &self.after;
        allowed.autoplay = a.autoplay;
        allowed.skip_explicit = a.skip_explicit;
        allowed.skip_disliked = a.skip_disliked;
        allowed.skip_silence = a.skip_silence;
        allowed.match_volumes = a.match_volumes;
        allowed.equalizer = a.equalizer;
        allowed.equalizer_bands = a.equalizer_bands;
        allowed.loudness = a.loudness;
        allowed.mono = a.mono;
        allowed.balance = a.balance;
        allowed.crossfade = a.crossfade;
        allowed.fade_on_skip = a.fade_on_skip;
        allowed.playback_speed = a.playback_speed;
        allowed.pitch_follows_speed = a.pitch_follows_speed;
        allowed.streaming_quality = a.streaming_quality;
        allowed.sleep_timer = a.sleep_timer;
        allowed.sleep_fade = a.sleep_fade;
        self.after = allowed;
    }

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

    /// Undo can restore individual shortcuts when the listener kept media
    /// keys enabled. The window checks the resulting set for conflicts.
    pub fn undo_candidate(&self, current: &Settings) -> Settings {
        let mut next = current.clone();
        self.apply(&mut next);
        if let (Some(from), Some(to), Some(keys)) =
            (&self.before.hotkeys, &self.after.hotkeys, &mut next.hotkeys)
        {
            if keys.play_pause == from.play_pause {
                keys.play_pause.clone_from(&to.play_pause);
            }
            if keys.next == from.next {
                keys.next.clone_from(&to.next);
            }
            if keys.previous == from.previous {
                keys.previous.clone_from(&to.previous);
            }
        }
        next
    }

    /// Apply only the changes supported by the receiving desktop.
    pub fn between(before: &Settings, after: &Settings) -> Option<Self> {
        let before = Values::from_settings(before);
        let after = Values::from_settings(after);
        (before != after).then_some(Self { before, after })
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
