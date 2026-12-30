//! featherplay's on-disk and OS-store state: paths, settings, the saved session, secrets,
//! the Library's cache, the songs' silences, the play record.

mod atomic;
pub mod desktop_lyrics;
pub mod episodes;
pub mod filters;
pub mod folders;
pub mod headphones;
pub mod library_cache;
pub mod lyrics_choices;
pub mod mini_place;
pub mod paths;
pub mod portable;
pub mod secrets;
pub mod session;
pub mod settings;
pub mod silence_cache;
pub mod stats;
pub mod window_place;

pub use atomic::{
    is_held, on_held, read_cache, read_or_set_aside, read_sealed, remove as remove_file,
    remove_leftovers, set_aside, write as write_atomic, write_cache, write_json, write_sealed,
};

/// Where a JSON file stops parsing, without its contents, for the log.
pub fn json_where(e: &serde_json::Error) -> String {
    format!("not valid JSON at line {}, column {}", e.line(), e.column())
}
pub use desktop_lyrics::{DesktopLyrics, StripPlace, StripSize};
pub use filters::BlockedArtists;
pub use headphones::{HeadphoneProfiles, SavedHeadphoneProfile};
pub use library_cache::{LibraryCache, LibraryList};
pub use lyrics_choices::{LyricsChoice, LyricsChoices, LyricsPick};
pub use mini_place::{MiniCorner, MiniPlace};
pub use paths::Paths;
pub use secrets::{SecretKey, StoreError, delete_secret, get_secret, read_secret, set_secret};
pub use session::{
    PlayedFrom, SavedSession, load_client_version, load_session, replace_held_session,
    save_client_version, save_session, save_session_position, save_session_with_owner,
};
pub use settings::{
    Accent, AccentColour, Backdrop, BarVisualizer, CardSize, CloseAction, ColourTheme,
    DiscordOptions, DiscordStatusText, DiscordTime, Equalizer, Hotkeys, Loudness, LyricsSize,
    ReduceMotion, Renderer, Settings, SidebarKind, SkipSilence, StreamingQuality,
    TRANSLATION_FOLLOWS_APP, ThemeMode,
};
pub use silence_cache::{SilenceCache, SongSilences};
pub use window_place::WindowPlace;
