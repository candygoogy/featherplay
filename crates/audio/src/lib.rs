//! Audio playback for featherplay: an `AudioEngine` on its own thread, built on rodio 0.23
//! (cpal output, symphonia AAC/MP4 decode).
//!
//! HTTP streams are fetched in 1 MiB `Range` requests into a temp file (`download.rs`),
//! because a plain GET is throttled to about 2x realtime. `file://` URLs play directly.
//! Decoding starts on the first fragment, before the download is done (`decoder.rs`), and
//! `prefetch` keeps the first 256 KB of streams that may play soon in memory (`head.rs`); a
//! stream loaded while that is on its way takes its request over. For a stream that isn't
//! resolved yet, `connect` opens the connection its first request will go over.
//! Each track gets a decoder thread that does all blocking I/O and decodes about 1.5 s ahead,
//! so the audio callback never waits on the network.
//!
//! Events, in the order a track produces them:
//! - `Started` once per `load`, when its first audio reaches the device after `play()`.
//! - `Buffering(true)` when the output has been starved for 150 ms (a stalled download, a
//!   seek past the downloaded data), then `Buffering(false)` when audio resumes.
//! - `Skipped` each time playback reaches silence that skip silence dropped: the position
//!   jumped ahead.
//! - `Silences` while skip silence is on, once the scan of the whole downloaded track has
//!   found where it's silent (`scan.rs`).
//! - `Ended` when the track played to its end. A seek after that plays again.
//! - `Joined` instead of `Ended` when the track `join_next` named went on from the end with
//!   no gap: it's the current track now, from its start, and its `Started` follows.
//! - `RefusedAhead { url, at_byte }` when the server refused (HTTP 403) a request of the
//!   track's download from `at_byte` while the bytes before it still play: the app can get
//!   a new URL meanwhile. `Refused` follows once the decoder reaches the gap.
//! - `Refused { url, at_byte }` when the decoder reached the end of the bytes it got because
//!   the server refused a request from `at_byte` (0: the stream's first, an expired URL), or
//!   a seek reached a refused part; the sound stops once the ring (~1.5 s) runs dry, and no
//!   `Ended` follows. The playhead then (a refused seek's position) is where a new stream
//!   goes on from.
//! - `Error(failure)` when the stream can't be opened, decoded or downloaded for any other
//!   reason. Its kind tells the player when to stay on this track. No `Ended` follows.
//!
//! At most one `Refused` or `Error` comes per load. A preloaded stream's refusal, at any
//! byte, comes as `PreloadRefused` as it happens, and the preloaded voice is dropped.
//! - `DeviceLost` when the output device disappeared (or, on Windows, the system default
//!   that the output followed changed): playback is paused and moved to the
//!   default device (or back to the same one if it reappeared). With
//!   `AudioEngine::set_keep_playing_on_output_device_change` on, a loss while playing
//!   instead reopens the fallback device and playback goes on, with no event; `DeviceLost`
//!   still comes when playback was already paused, or no device could be opened.
//! - `NoDevice` when `play()` finds no output device at all (the speakers are off): the
//!   engine stays paused, and the next `play()` looks again. No `Error` follows.
#![cfg_attr(
    test,
    allow(
        clippy::print_stderr,
        clippy::print_stdout,
        reason = "tests report skips and measurements"
    )
)]

use std::time::Duration;

use featherplay_core::failure::Failure;

mod decoder;
mod devices;
mod download;
mod dsp;
mod engine;
mod glitches;
mod head;
mod http;
mod media;
mod mix;
mod opus;
mod remote;
mod resample;
mod scan;
mod scope;
mod silence;
#[cfg(test)]
mod stream_tests;
mod stretch;
mod tail;
mod task;
#[cfg(test)]
mod timing;
mod tmp;
#[cfg(test)]
mod under_load;
mod voice;
mod volume;

pub use devices::{ActiveOutput, OutputDevice, output_devices};
pub use dsp::{
    Compressor, FilterKind, HeadphoneCorrection, HeadphoneError, HeadphoneFilter, HeadphoneMode,
    LimiterReading, MAX_HEADPHONE_FILTERS,
};
pub use engine::AudioEngine;
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub use engine::FirstSound;
pub use remote::{REMOTE_CHANNELS, REMOTE_RATE, RemoteOut};
pub use scan::SCAN_THREAD;
pub use scope::{Scope, set_scope};
pub use silence::{Silences, SkipSilence};
pub use tmp::clear_stale_temp;
pub use voice::{DECODER_THREAD, LiveSource};
pub use volume::{loudness_gain, perceptual_gain};

/// What to play: an `https://` stream URL (from the resolver) or a `file://` URL.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StreamSource {
    /// Master playlist from the same answer, opened only after a file refusal.
    pub hls: Option<String>,
    pub url: String,
    /// Picks the demuxer, e.g. `audio/mp4`.
    pub mime: String,
    /// Used when the server doesn't report the total size.
    pub content_length: Option<u64>,
    /// The stream's length, when known. While crossfade is on, the decoder reads the last
    /// 20 s from here to find where the music ends (`AudioEngine::playhead`).
    pub duration: Option<Duration>,
    /// How many dB YouTube measured the song above its reference level (`loudnessDb`), when
    /// known. While "Match song volumes" is on, a louder song plays turned down by that much
    /// (`loudness_gain`, `AudioEngine::set_match_volumes`).
    pub loudness_db: Option<f32>,
}

impl StreamSource {
    fn can_prefetch(&self) -> bool {
        self.mime != featherplay_core::model::HLS_MIME
            && (self.url.starts_with("https://") || self.url.starts_with("http://"))
    }
}

/// Where playback stands in the current track.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Playhead {
    pub position: Duration,
    /// Where the track's music ends, before any trailing silence, once the decoder has
    /// read its last 20 s (only while crossfade is on; `AudioEngine::set_crossfade`).
    pub music_end: Option<Duration>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioEvent {
    Live(featherplay_core::live::LiveState),
    Started,
    /// Silence was skipped (`AudioEngine::set_skip_silences`): `position()` jumped ahead,
    /// as after a seek.
    Skipped,
    Ended,
    /// The current track played to its end and the preloaded one `AudioEngine::join_next`
    /// named went on from its last sample: that one is current now, as after a `load` and
    /// `play`, and `Started` follows for it. No `Ended` comes for the track left.
    Joined,
    Buffering(bool),
    /// The active output device opened or changed (real OS endpoint, fallback, network
    /// speaker, or none).
    OutputChanged(ActiveOutput),
    /// The output in use went away. The engine is paused, on another one if there is one.
    DeviceLost,
    /// As `DeviceLost`, but the output that was in use is still there: the system's default
    /// changed to another one (headphones put on). Told a moment after the pause.
    OutputSwitched,
    NoDevice,
    /// The output device didn't open (on a play, a device change or back from a speaker on
    /// the network): a device problem, not the track's. The engine is paused, as for
    /// `NoDevice`; the next play tries to open one again.
    OutputFailed(String),
    /// The current track's stream failed for a reason other than a refusal (`Refused`).
    Error(Failure),
    /// Drop the refused file's visitor. The voice has a playlist to try before a new resolve.
    SwitchingToHls {
        url: String,
        at_byte: u64,
    },
    /// The decoder has audio from the backup for this file.
    PlayingHls {
        url: String,
    },
    /// The current track's stream URL was refused (HTTP 403) on a request from `at_byte`
    /// while the bytes before it still play: the sound goes on to there, and `Refused`
    /// follows. Once per load, as the download stops, so the app can resolve the track
    /// again before the sound does.
    RefusedAhead {
        url: String,
        at_byte: u64,
    },
    /// The current track's stream URL was refused (HTTP 403) on a request from `at_byte`
    /// (0: its first), and its decoder reached the end of the bytes before it (or a seek
    /// went past them): the sound stops once its ring (~1.5 s) runs dry. `position()` is
    /// where a new stream goes on from: where the sound is, or the refused seek's position.
    /// Instead of an `Error`, once per load.
    Refused {
        url: String,
        at_byte: u64,
    },
    /// The URL of a stream `preload` or `prefetch` was given was refused (HTTP 403) on a
    /// request from `at_byte`: its first (0), or any later one of a preloaded voice, told
    /// as the download stops (a preloaded voice doesn't play, so it may never reach the
    /// gap). The preloaded voice is dropped. Other preload failures stay quiet: a later
    /// `load` of the URL tries again and reports.
    PreloadRefused {
        url: String,
        at_byte: u64,
    },
    /// While skip silence is on, the current track's silent runs, found by a scan of the
    /// whole stream once its download is complete (`Silences::spans` gives what a mode
    /// drops). Once per track, unless `AudioEngine::silences_known` was told its URL.
    Silences {
        url: String,
        silences: Silences,
    },
}
