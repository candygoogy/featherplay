//! Runs `core::player` effects: owns the music API, the stream resolver, the audio engine
//! and the settings. Background work (resolves, radio fetches, audio events) reports back
//! over one channel as `Msg`, and every answer reaches the player as an `Input` on the
//! controller's loop, so the player is only ever touched from one place.
//!
//! The controller runs on its own thread (the UI owns the main one). Commands from the
//! media card, taskbar, tray and hotkeys arrive as `UiCommand`s, and the window's requests
//! as `Action`s; what's playing goes back as `UiEvent::Player` through `UiLink::events`.
//!
//! SponsorBlock segments are fetched when a music video starts and skipped from the tick
//! handler; Discord presence follows what the UI is shown, and so does the local API
//! (`local_api.rs`), whose controls arrive as `UiCommand`s too.
//!
//! `queue.rs` (Up next) and `account.rs` (sign-in, Last.fm, settings) hold their own
//! actions, so those areas extend the controller in their own files. `interface.rs` has the
//! types the window and the controller share; `startup.rs`, `effects.rs` and `messages.rs`
//! the start, the player's effects and the results of background work.

mod account;
mod aside;
mod attempts;
mod effects;
mod filters;
mod headphones;
mod history;
mod interface;
mod keyring;
#[cfg(all(test, feature = "test-support"))]
mod late_answers;
mod local_api;
mod messages;
mod notice;
mod outside;
mod playlist_tools;
mod plays;
mod queue;
mod ratings;
mod reconnect;
mod recovery;
mod resolver;
mod room_songs;
mod session_file;
mod silences;
mod sleep;
mod song_versions;
mod speakers;
mod startup;
mod streams;
mod together;
mod tuning;

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use featherplay_audio::{AudioEngine, Compressor, StreamSource};
use featherplay_core::model::{LikeStatus, Track, TrackId};
use featherplay_core::player::{
    Effect, Input, ListEnd, PlaybackPrefs, Player, SLOW_TICK, Status, StreamInfo, TICK,
};
use featherplay_core::scrobble::Alternates;
use featherplay_core::tr;
use featherplay_integrations::sponsorblock::{self, Segment};
use featherplay_integrations::{NowPlaying, UiCommand};
use featherplay_store::{Loudness, Paths, Settings, SkipSilence};
use featherplay_streams::ResolvedStream;
use featherplay_ytm::{Added, YtMusic};
use tokio::sync::mpsc;

pub use account::{
    AccountAction, AccountEvent, ApiKeys, Change, Cookies, LastfmStatus, ListenBrainzStatus, Token,
};
pub use aside::Aside;
pub use headphones::{
    HeadphoneAction, HeadphoneEdit, HeadphoneSelection, HeadphoneState, HeadphoneStatus, SoundPath,
    SoundPathDevice, SoundPathFormat, SoundPathHeadphones, SoundPathLoudness, SoundPathSong,
};
pub use interface::{
    Action, Asked, FileProblem, Options, PastListens, PlayerState, SharedTracks, UiEvent, UiLink,
};
pub use local_api::{LocalApiNotice, LocalApiStatus};
pub use playlist_tools::{
    PendingRemovalState, PlaylistAction, PlaylistEvent, REMOVAL_HOLD, default_queue_playlist_name,
    queue_track_ids,
};
pub use queue::{
    Gap, PlayingFrom, QueueAction, QueueInfo, add_input, back_to_inputs, playing_from, queue_edit,
    queue_info, with_likes,
};
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub use resolver::{ResolveFuture, TestResolver};
pub use silences::Mark;
pub use sleep::{SleepAction, SleepKind, SleepState};
pub use speakers::{LostWhy, Speaker, SpeakerAction, SpeakerOutput, SpeakersState};
pub use together::{Phase as TogetherPhase, SitOut, TogetherAction, TogetherNotice, TogetherView};

use messages::Msg;
use queue::{liked, shown_upcoming};
use startup::cookie_header;

use crate::presence::Presence;
use crate::scrobbler::{Scrobblers, Service};
use room_songs::Word;

/// How often the offline scrobble queue is retried (the first run is at startup).
const FLUSH_SCROBBLES: Duration = Duration::from_secs(5 * 60);
/// The longest quit waits for the saves still queued: a few small files, fsynced.
const QUIT_WRITES: Duration = Duration::from_secs(3);
/// How long a quit asked for elsewhere waits for the window, which has changes of its own to
/// hand over first.
const QUIT_WINDOW: Duration = Duration::from_secs(3);

/// The rows on screen resolved ahead of a click at most (`Action::Prepare`), the top first.
pub const PREPARE_ROWS: usize = 12;

/// Time since the process started; the first call starts the clock.
pub use crate::diagnostics::uptime;

pub struct Controller {
    player: Player,
    api: Option<YtMusic>,
    resolver: resolver::Resolver,
    audio: AudioEngine,
    /// Last.fm and ListenBrainz, each `None` inside when off.
    scrobblers: Scrobblers,
    /// `None` when Discord is off.
    presence: Option<Presence>,
    /// The current track's SponsorBlock segments not skipped yet.
    segments: Option<(TrackId, Vec<Segment>)>,
    /// The current track started for a guest in a room, whose skips are the host's: its
    /// segments are looked up only if it plays on after the room.
    segments_later: bool,
    /// What the catalogue says of the songs of Listen together rooms.
    room_songs: room_songs::RoomSongs,
    settings: Settings,
    paths: Paths,
    volume: Option<f32>,
    /// The last one the window asked for (`Action::SetVolume`).
    volume_asked: u64,
    preview_speed: Option<u8>,
    /// The performance harness's stand-in stream (`Options::fixture_stream`).
    fixture_stream: Option<fn() -> Option<ResolvedStream>>,
    /// Inputs to feed once the loop runs: the restored session or the `--play` radio.
    initial: Vec<Input>,
    /// Resolved streams and the resolves running (`streams.rs`).
    streams: streams::Streams,
    /// Music videos' song versions looked up (`song_versions.rs`).
    song_versions: song_versions::SongVersions,
    tx: mpsc::UnboundedSender<Msg>,
    rx: mpsc::UnboundedReceiver<Msg>,
    last_state: Option<(Status, Option<TrackId>)>,
    last_tick: Instant,
    ui: UiLink,
    /// The last `NowPlaying` shown (Discord), and whether the sound had started then.
    shown: Option<(NowPlaying, bool)>,
    /// The last state sent to the window.
    shown_state: Option<PlayerState>,
    /// The last Up next sent (`PlayerState::upcoming`), shared with the window's copy and
    /// sent again while it's the same, uncopied. Kept when `shown_state` is cleared.
    shown_upcoming: SharedTracks,
    /// `(queue.revision(), current_index, likes_rev)` when `shown_upcoming` was built, so
    /// `push_state` is O(1) while neither the queue nor likes changed.
    shown_upcoming_key: Option<(u64, usize, u64)>,
    /// The last edit of the queue that is through (`Asked::number`).
    answered: u64,
    /// The last edit that can be undone (`Queue::undoable`), and its number.
    undoes: Option<(u64, u64)>,
    tune: Option<tuning::Request>,
    /// The last edit that was refused (`QueueInfo::refused`).
    refused: Option<u64>,
    /// The engine's output is starved (`AudioEvent::Buffering`): the position stands still.
    buffering: bool,
    /// The crossfade the current track came in by, while it's on (`PlayerState::crossfade`):
    /// the track faded in and the fade's length. Set by `Effect::Crossfade`; a load, a seek
    /// or a pause ends it.
    crossfade: Option<(TrackId, Duration)>,
    /// A song listened to beside the queue (`aside.rs`), and how many there have been.
    aside: Option<aside::Voice>,
    asides: u64,
    /// Likes changed this session. The queue takes them (`Input::SetLike`), and so do the
    /// tracks that come into it later (`with_likes`).
    likes: HashMap<TrackId, LikeStatus>,
    ratings: ratings::Ratings,
    /// Incremented whenever `likes` changes (`record_like`, `clear_ratings`).
    likes_rev: u64,
    /// Where the queue came from, for the Up next panel and Now playing's header.
    playing_from: PlayingFrom,
    playlist_rows: queue::PlaylistRows,
    /// Sign-in and Last.fm state.
    account: account::AccountState,
    /// Startup watch for a late-starting Secret Service; dropped after the window or arrival.
    late_keyring: Option<keyring::LateKeyring>,
    /// The stored session couldn't connect (network or parse failure): the reconnects.
    unreachable: Option<reconnect::Reconnect>,
    /// One system network change can bring back a song that stopped by itself.
    recovery: Option<recovery::Recovery>,
    /// `api` is the stored session resumed at startup, and its sign-in behind the start
    /// hasn't answered yet (`reconnect::stored_session`, `refresh_session`).
    resumed: bool,
    /// The link for the "may need an update" toast, looked up once a session (`notice.rs`).
    lookup: notice::Lookup,
    /// The local API's server, when it's on.
    local_api: local_api::ApiServer,
    /// When the daily `yt-dlp -U` was last asked for: at startup, then when a song starts
    /// playing a day later (`update_daily`). No timer.
    daily_update: Instant,
    /// When the helpers' download was last started in the background: at startup, then
    /// when a song starts while they're still missing (`retry_helpers`). No timer.
    helpers_tried: Instant,
    /// The current track's silences, once scanned (`silences.rs`).
    silences: Option<silences::TrackSilences>,
    /// The songs scanned before, read on first use.
    silence_cache: Option<silences::SilenceStore>,
    /// The blocked artists (`filters.rs`), read at the start.
    blocked: Option<featherplay_store::BlockedArtists>,
    /// The seek bar's marks last sent.
    shown_marks: Option<Vec<Mark>>,
    /// The refused songs' toast has said the network's DNS is why (`refused_toast`).
    network_told: bool,
    /// Invalidates pending radio replies when a new selection, account or room takes over.
    plays_asked: u64,
    /// The sleep timer (`sleep.rs`).
    sleep: sleep::SleepTimer,
    /// Pending playlist removal waiting for its Undo window (`playlist_tools.rs`).
    playlist_removals: playlist_tools::PendingRemovals,
    /// Writes the session off this loop (`session_file.rs`).
    session_file: session_file::SessionSaves,
    episode_file: session_file::EpisodeFile,
    /// Writes the settings off this loop (`session_file.rs`).
    settings_file: session_file::SettingsFile,
    /// Writes per-output headphone choices off this loop (`session_file.rs`).
    headphone_file: session_file::HeadphoneFile,
    /// Per-output headphone correction state and Sound path view (`headphones.rs`).
    headphones: headphones::Headphones,
    proxy_saves: account::ProxySaves,
    /// The play record (`plays.rs`).
    play_log: plays::PlayLog,
    /// Listen together's room (`together.rs`).
    together: together::Together,
    /// Play on speakers (`speakers.rs`).
    speakers: speakers::Speakers,
}

/// A future boxed in this crate.
type Boxed<T> = Pin<Box<dyn Future<Output = T>>>;

/// Simulated default and available `(key, name)` local outputs for tests.
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub type TestOutputsSpec = ((String, String), Vec<(String, String)>);

impl Controller {
    /// Read the effective preferences after startup, before handing the
    /// controller to its event loop. Changes still go through account actions.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Loads the settings (unless already loaded: then their proxy is applied too, with
    /// `apply_startup_proxy`) and the session; `run` then plays. Both are
    /// boxed here so the loop's code is compiled once, in this crate: a future is compiled in
    /// each crate that polls it, and the app's copies of the loop and its tasks cost ~150 KB
    /// of the exe.
    #[inline(never)]
    pub fn start(
        opts: Options,
        ui: UiLink,
        settings: Option<Settings>,
    ) -> Boxed<Result<Controller, String>> {
        Box::pin(Self::start_here(opts, ui, settings))
    }

    /// Starts a controller wired to a null audio sink and `resolver`, without touching the
    /// network, credential store, or sidecar downloads. For offline integration tests.
    #[cfg(feature = "test-support")]
    #[doc(hidden)]
    pub fn start_with_test_resolver(
        paths: Paths,
        ui: UiLink,
        settings: Settings,
        resolver: std::sync::Arc<dyn TestResolver>,
    ) -> Boxed<Result<Controller, String>> {
        Box::pin(Self::start_for_test(paths, ui, settings, resolver))
    }

    /// Simulated default and available `(key, name)` local outputs for tests.
    #[cfg(feature = "test-support")]
    #[doc(hidden)]
    pub fn start_with_test_headphones(
        paths: Paths,
        ui: UiLink,
        settings: Settings,
        resolver: std::sync::Arc<dyn TestResolver>,
        test_outputs: Option<TestOutputsSpec>,
        catalogue_override: Option<Arc<crate::headphones::HeadphoneCatalogue>>,
    ) -> Boxed<Result<Controller, String>> {
        Box::pin(Self::start_for_test_with_headphones(
            paths,
            ui,
            settings,
            resolver,
            test_outputs,
            catalogue_override,
        ))
    }

    /// Exposes the underlying `AudioEngine` for cross-crate integration tests (e.g. inspecting
    /// active headphone correction or simulating output device loss).
    #[cfg(feature = "test-support")]
    #[doc(hidden)]
    pub fn audio_for_test(&self) -> &AudioEngine {
        &self.audio
    }

    /// Runs until the window quits, then saves the session. Boxed as `start` is.
    #[inline(never)]
    pub fn run(self) -> Boxed<()> {
        Box::pin(self.run_here())
    }

    async fn run_here(mut self) {
        self.audio.set_volume(self.engine_volume());
        self.sound_like_settings(&self.audio);
        // Only this player. Import's separate preview keeps its pitch.
        self.audio
            .set_pitch_follows_speed(self.settings.pitch_follows_speed);
        self.audio.set_skip_silences(self.effective_skip_silences());
        self.audio.set_crossfade(self.settings.crossfade > 0);
        if let Some(old) = Settings::put_aside(&self.paths) {
            (self.ui.events)(UiEvent::FilesHeld(FileProblem::DamagedSettings(old)));
        }
        // Settings, queue and scrobbles are loaded by now, the lyrics' choices later.
        let tx = self.tx.clone();
        featherplay_store::on_held(move || {
            let _ = tx.send(Msg::FileHeld);
        });
        self.tell_failed_saves();
        let paths = self.paths.clone();
        crate::task::blocking_detached(&tokio::runtime::Handle::current(), move || {
            let removed = featherplay_store::remove_leftovers(&paths);
            if removed > 0 {
                log!("removed {removed} file(s) of saves cut short");
            }
        });
        self.recover_listen();
        for service in [Service::Lastfm, Service::ListenBrainz] {
            self.ask_scrobbler_user(service);
        }
        self.restore_streams();
        self.ui
            .episode_cleanup(self.episode_file.restore(&mut self.player));
        self.restore_filters();
        if self.scrobblers.untold() {
            self.refusal_notice();
            (self.ui.events)(UiEvent::LastfmKeyRefused);
        }
        self.check_identity();
        self.refresh_session();
        crate::presence::note_options(&self.settings.discord_options);
        if self.presence.is_none() {
            (self.ui.events)(UiEvent::Discord(crate::presence::off_status_for(
                &self.settings.discord_options,
            )));
        }
        for input in std::mem::take(&mut self.initial) {
            self.input(input);
        }
        self.prepare_restored();
        self.audio.prepare_output();
        // The volume, even with nothing to play.
        self.push_state();
        if self.settings.local_api {
            self.start_local_api();
        }
        if self.settings.amuse {
            self.start_amuse();
        }
        let mut ticking = false;
        // Fires at once if offline queues are already non-empty at startup; gated off
        // otherwise so an idle app never wakes every 5 minutes when queues are empty.
        let mut flush = tokio::time::interval(FLUSH_SCROBBLES);
        flush.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut flushing = self.scrobblers.has_pending() || self.scrobblers.needs_user();
        let ctrl_c = tokio::signal::ctrl_c();
        tokio::pin!(ctrl_c);
        // A handler that couldn't be installed reports it once; it mustn't read as Ctrl+C
        // (a release build has no console to press it in).
        let mut ctrl_c_live = true;
        let mut leave_by = None;
        loop {
            // Account, room and entry transitions share the existing loop.
            // No progress timer and no extra event on a position tick.
            self.sync_episode_owner();
            if let Some(progress) = self.player.changed_episode_progress() {
                self.sync_show_speed();
                (self.ui.events)(UiEvent::EpisodeProgress(
                    Box::new(progress),
                    Arc::new(self.ui.catalog.source()),
                ));
            }
            // Paused, idle or stopped, nothing wakes this loop but its inputs.
            let wanted = self.player.needs_ticks();
            if wanted && !ticking {
                self.last_tick = Instant::now();
            }
            ticking = wanted;
            let tick_at = (self.last_tick + self.next_tick()).into();
            let pending_scrobbles = self.scrobblers.has_pending() || self.scrobblers.needs_user();
            if pending_scrobbles && !flushing {
                flush.reset();
            }
            flushing = pending_scrobbles;
            // The next automatic reconnect; no timer otherwise.
            let reconnect_due = self
                .unreachable
                .as_ref()
                .and_then(reconnect::Reconnect::due);
            let reconnect_at = reconnect_due.map_or_else(tokio::time::Instant::now, Into::into);
            // The sleep timer's next minute, fade step or end; no timer otherwise.
            let sleep_due = self.sleep_wake();
            let sleep_at = sleep_due.map_or_else(tokio::time::Instant::now, Into::into);
            // A held playlist removal's Undo deadline; no timer otherwise.
            let removal_due = self.playlist_removal_due();
            let removal_at = removal_due.map_or_else(tokio::time::Instant::now, Into::into);
            // A search while the Play on menu is open, a speaker's state while on one.
            let speakers_due = self.speakers.due();
            let speakers_at = speakers_due.map_or_else(tokio::time::Instant::now, Into::into);
            // A room's held-back check (a host's change within its send gap, a guest's load
            // within its load gap); no timer otherwise.
            let together_due = self.together.due();
            let together_at = together_due.map_or_else(tokio::time::Instant::now, Into::into);
            // What a room's songs wait for from a catalog that couldn't be reached; no timer
            // otherwise.
            let words_due = self.room_songs.due(wanted);
            let words_at = words_due.map_or_else(tokio::time::Instant::now, Into::into);
            // Unsaved stream addresses or refusals; one wake at the five-minute mark,
            // no timer while clean.
            let streams_due = self.streams.save_due();
            let streams_at = streams_due.unwrap_or_else(tokio::time::Instant::now);
            tokio::select! {
                pressed = &mut ctrl_c, if ctrl_c_live => {
                    ctrl_c_live = false;
                    if let Err(e) = pressed {
                        log!("Ctrl+C handler: {e}");
                    } else {
                        log!("Ctrl+C");
                        leave_by = Some(self.ask_window_to_quit());
                    }
                }
                _ = tokio::time::sleep_until(leave_by.unwrap_or_else(tokio::time::Instant::now)),
                    if leave_by.is_some() =>
                {
                    log!("quit: the window didn't answer");
                    break;
                }
                _ = tokio::time::sleep_until(tick_at), if ticking => {
                    self.timer_tick();
                }
                _ = flush.tick(), if flushing => {
                    for service in [Service::Lastfm, Service::ListenBrainz] {
                        self.retry_scrobbler(service);
                    }
                    self.scrobblers.flush();
                }
                result = self.proxy_saves.finish(), if self.proxy_saves.pending() => self.proxy_saved(result),
                appeared = keyring::arrived(&mut self.late_keyring), if self.late_keyring.is_some() => {
                    self.keyring_appeared(appeared);
                }
                _ = tokio::time::sleep_until(reconnect_at), if reconnect_due.is_some() => {
                    self.reconnect();
                }
                online = recovery::changed(&mut self.recovery), if self.recovery.is_some() => {
                    self.connection_changed(online);
                }
                // `sleep_check` below does the work.
                _ = tokio::time::sleep_until(sleep_at), if sleep_due.is_some() => {}
                _ = tokio::time::sleep_until(removal_at), if removal_due.is_some() => {
                    self.flush_due_playlist_removal();
                }
                _ = tokio::time::sleep_until(speakers_at), if speakers_due.is_some() => {
                    self.speakers_due();
                }
                _ = tokio::time::sleep_until(together_at), if together_due.is_some() => {
                    self.together_due();
                }
                _ = tokio::time::sleep_until(words_at), if words_due.is_some() => {
                    self.together_fill();
                }
                _ = tokio::time::sleep_until(streams_at), if streams_due.is_some() => {
                    self.save_streams(false);
                }
                Some(msg) = self.rx.recv() => self.message(msg),
                cmd = self.ui.commands.recv() => {
                    // `None`: every sender is gone, so the UI has shut down.
                    let Some(cmd) = cmd else {
                        log!("the window is gone");
                        break;
                    };
                    log!("ui command {cmd:?}");
                    match cmd {
                        UiCommand::Show => (self.ui.events)(UiEvent::ShowWindow),
                        UiCommand::Quit if leave_by.is_some() => {}
                        UiCommand::Quit => leave_by = Some(self.ask_window_to_quit()),
                        other => self.api_command(other),
                    }
                }
                Some(action) = self.ui.actions.recv() => {
                    if matches!(action, Action::Quit) {
                        log!("quit from the window");
                        break;
                    }
                    self.action(action);
                }
            }
            self.sleep_check();
        }
        self.quit().await;
    }

    fn ask_window_to_quit(&self) -> tokio::time::Instant {
        (self.ui.events)(UiEvent::Quit);
        tokio::time::Instant::now() + QUIT_WINDOW
    }

    async fn quit(&mut self) {
        self.catch_up();
        // Quitting leaves the room (a host's ends): the relay's word is waited for below.
        self.together_leave(true);
        let left_by = Instant::now() + together::LEAVE_WAIT;
        self.audio.pause();
        self.finish_ratings(left_by).await;
        self.speakers_quit().await;
        if let Some(listen) = self.player.leave() {
            self.listened(listen, true);
        }
        self.together_fill_last(left_by).await;
        self.persist_now();
        self.episode_file.finish(&mut self.player);
        // One wait for all that is asked of the credential store.
        let secrets_by = tokio::time::Instant::now() + QUIT_WRITES;
        let accounts = self.account.secrets_done();
        let api_token = self.local_api.secret_done();
        if self.proxy_saves.pending() {
            match tokio::time::timeout_at(secrets_by, self.proxy_saves.finish()).await {
                Ok(result) => self.proxy_saved(result),
                Err(_) => log!("quit: proxy credentials still pending, leaving saved auth off"),
            }
        }
        self.settings_file.flush();
        self.headphone_file.flush();
        self.save_streams(true);
        // The saves still queued on the saves' thread (filters, plays, silences): the
        // process ends when this returns.
        let (saved, secrets) = tokio::join!(
            crate::task::writes_done(QUIT_WRITES),
            tokio::time::timeout_at(secrets_by, async {
                tokio::join!(accounts, api_token);
            }),
        );
        if !saved {
            log!("quit: saves still running after {QUIT_WRITES:?}; not waiting longer");
        }
        if secrets.is_err() {
            log!(
                "quit: the credential store is still busy; a token or key just replaced or removed may be back at the next start"
            );
        }
        self.together_left(left_by).await;
        // After the saves: a dead network holds this up to its cap, and a system shutdown
        // may not wait that long.
        self.flush_playlist_removal_now().await;
        if let Some(presence) = self.presence.take() {
            presence.quit();
        }
    }

    /// How every voice sounds.
    fn sound_like_settings(&self, audio: &AudioEngine) {
        let settings = &self.settings;
        audio.set_equalizer(equalizer_bands(settings));
        audio.set_compressor(compressor(settings.loudness));
        audio.set_match_volumes(settings.match_volumes);
        audio.set_stereo(settings.mono, balance(settings));
        audio.set_keep_playing_on_output_device_change(
            settings.keep_playing_on_output_device_change,
        );
        audio.set_speed(playback_speed(settings));
    }

    fn action(&mut self, action: Action) {
        self.catch_up();
        if (matches!(action, Action::Next) && !self.player.can_next())
            || (matches!(action, Action::Previous) && !self.player.can_previous())
        {
            return;
        }
        if action.selects_playback()
            || matches!(
                action,
                Action::Toggle | Action::SeekTo(_) | Action::Listen(_)
            )
        {
            self.recovery = None;
        }
        if self.aside.is_some() {
            match action {
                Action::Toggle => return self.listened_enough(),
                Action::SeekTo(to) => return self.aside_seek(to),
                _ if action.selects_playback() => self.aside_over(),
                _ => {}
            }
        }
        if self.player.live().is_some() && matches!(action, Action::SeekTo(_)) {
            return;
        }
        if matches!(action, Action::Previous | Action::SeekTo(_))
            && *self.player.status() == Status::Loading
        {
            // Moves where a stream being resolved starts: a reload at 0.0 s after a refusal
            // (2026-12-14) had no other trace.
            log!("{action:?} while loading ({})", self.time_left());
        }
        let press = match &action {
            Action::Toggle => Some(together::Press::Toggle),
            Action::Next => Some(together::Press::Next),
            Action::Previous => Some(together::Press::Previous),
            Action::SeekTo(to) => Some(together::Press::Seek(*to)),
            Action::Queue(
                QueueAction::PanelOpen(_)
                | QueueAction::SidePanelOpen(_)
                | QueueAction::ForgetUndo(_)
                | QueueAction::ForgetPicks(_),
            ) => None,
            // A background page from a list started before joining is not a new pick.
            Action::Queue(QueueAction::Extend { .. }) => {
                if self.together.guest_in_room() {
                    return;
                }
                None
            }
            // Stale Undo must not reach the room or cancel a pending selection.
            Action::BackTo { source, .. } if !self.ui.catalog.accepts_write(source) => return,
            Action::Play { .. }
            | Action::Radio { .. }
            | Action::BackTo { .. }
            | Action::Queue(_)
            | Action::PlayNext(_)
            | Action::AddToQueue(_)
            | Action::SetShuffle(_)
            | Action::SetRepeat(_) => Some(together::Press::Other),
            _ => None,
        };
        if press.is_some_and(|p| self.together_press(p)) {
            return;
        }
        if action.selects_playback() {
            self.plays_asked += 1;
        }
        match action {
            Action::DiscordLyric(line) => {
                if let Some(presence) = &self.presence
                    && line.as_ref().is_none_or(|sheet| {
                        self.settings.lyrics
                            && self.settings.discord_options.live_lyrics
                            && self.player.queue().current().is_some_and(|track| {
                                track.id.0 == sheet.track_id
                                    && !track.is_live()
                                    && track.video_type != featherplay_core::model::VideoType::Room
                            })
                    })
                {
                    presence.lyric(line);
                }
            }
            Action::Toggle => self.input(Input::Toggle),
            Action::Next => self.input(Input::Next),
            Action::Previous => self.input(Input::Previous),
            Action::Play {
                tracks,
                start,
                radio,
            } => {
                log!("play {} tracks from {start}", tracks.len());
                // Search and Home ask for song radio on a single pick.
                let radio = radio
                    && !matches!(tracks.as_slice(), [t] if t.is_live() || t.video_type == featherplay_core::model::VideoType::Episode);
                self.playing_from = playing_from(&tracks, start, radio);
                self.input(Input::PlayTracks {
                    tracks,
                    start,
                    radio,
                });
            }
            Action::Radio {
                seed,
                request,
                origin,
            } => {
                if !self.ui.catalog.still_wanted(request) || !self.ui.catalog.accepts_write(&origin)
                {
                    return;
                }
                log!("fetch radio for {}", seed.0);
                let tx = self.tx.clone();
                let asked = self.plays_asked;
                crate::task::spawn_detached(async move {
                    let result = origin.radio_page(&seed).await;
                    let _ = tx.send(Msg::Radio(seed, asked, request, result));
                });
            }
            Action::SeekTo(to) => self.input(Input::SeekTo(to)),
            Action::BackTo { track, at, .. } => {
                let inputs = back_to_inputs(self.player.queue(), &track, at);
                self.inputs(inputs);
            }
            Action::Listen(track) => self.listen(track),
            Action::ListenedEnough => self.listened_enough(),
            Action::SetVolume { value, save, asked } => {
                self.volume_asked = asked;
                self.set_volume(value, save);
            }
            Action::PreviewSpeed(entry, speed) => {
                if self.player.queue().current_id() == entry && !self.together.at_room_pace() {
                    self.preview_speed = speed;
                    self.sync_show_speed();
                }
            }
            Action::ShowSpeed(entry, id, value, source) => {
                self.preview_speed = None;
                if self.ui.catalog.accepts_write(&source)
                    && !self.together.in_room()
                    && self.player.queue().current_id() == Some(entry)
                    && self.player.set_show_speed(&id, value)
                {
                    self.save_episode_marks();
                }
                self.sync_show_speed();
            }
            Action::EpisodeCards(tracks, source) => {
                if self.ui.catalog.accepts_write(&source) && !self.together.in_room() {
                    self.player.supply_episode_cards(&tracks);
                }
            }
            Action::MarkEpisode(id, played, source) => {
                if self.ui.catalog.accepts_write(&source)
                    && !self.together.in_room()
                    && let Some(edit) = self.player.mark_episode(id, played)
                {
                    self.save_episode_marks();
                    (self.ui.events)(UiEvent::EpisodeMarked(played, edit, source));
                }
            }
            Action::UndoEpisode(edit, source) => {
                if self.ui.catalog.accepts_write(&source)
                    && !self.together.in_room()
                    && self.player.undo_episode(edit)
                {
                    self.save_episode_marks();
                }
            }
            Action::RateFrom(id, status, source) => {
                if source.signed_in()
                    && self.ui.catalog.accepts_write(&source)
                    && let Some(rating) = self.ratings.song(source, id, status)
                {
                    self.send_rating(rating);
                }
            }
            Action::Rate(id, status) => {
                let Some(api) = self.api.clone() else {
                    log!("rate: signed out");
                    (self.ui.events)(UiEvent::RatingResult(id, None));
                    self.shown_state = None;
                    self.push_state();
                    return;
                };
                log!("rate {} {status:?}", id.0);
                let source = std::sync::Arc::new(crate::catalog::Source::Live(api));
                self.action(Action::RateFrom(id, status, source));
            }
            Action::PlaylistChanged(id, title, source) => {
                if self.ui.catalog.accepts_write(&source)
                    && self.playing_from.playlist_changed(&id, title.as_deref())
                {
                    self.persist();
                    self.push_state();
                }
            }
            Action::AlbumFound(id, album, source) => {
                let (queue, _) = self.player.queue().all();
                if self.ui.catalog.accepts_write(&source)
                    && let Some(track) = queue.iter().find(|t| t.id == id)
                {
                    let track = Track {
                        album: Some(album),
                        ..track.clone()
                    };
                    self.input(Input::FillDetails {
                        tracks: vec![track],
                        from_host: false,
                    });
                }
            }
            Action::BlockArtist(artist, on) => self.block_artist(artist, on),
            Action::RateAlbum(ids, status, source) => {
                if source.signed_in() && self.ui.catalog.accepts_write(&source) {
                    for rating in self.ratings.album(source, ids, status) {
                        self.send_rating(rating);
                    }
                }
            }
            // The song menu's Play next and Add to queue are the Up next panel's edits.
            Action::PlayNext(_) | Action::AddToQueue(_) => {
                if let Some(edit) = queue_edit(action) {
                    self.queue_action(edit);
                }
            }
            Action::AddToPlaylist { playlist, tracks } => {
                if tracks.is_empty() {
                    return;
                }
                let source = self.ui.catalog.source();
                log!("add {} track(s) to a playlist", tracks.len());
                crate::task::spawn_detached(async move {
                    match source.add_to_playlist(&playlist, &tracks).await {
                        Ok(Added::Entries(_)) => log!("added to the playlist"),
                        Ok(Added::There) => log!("the playlist has some of them"),
                        Err(e) => log!("add to the playlist failed: {e}"),
                    }
                });
            }
            Action::SetShuffle(on) => self.input(Input::SetShuffle(on)),
            Action::SetRepeat(mode) => self.input(Input::SetRepeat(mode)),
            Action::QueueFrom(QueueAction::Tune { station, choice }, source, asked) => {
                if self.ui.catalog.accepts_write(&source)
                    && !self.together_press(together::Press::Other)
                {
                    self.request_tune(station, choice, asked.number, source);
                }
            }
            Action::QueueFrom(edit, source, asked) => {
                let undoable = self.player.queue().undoable();
                if self.ui.catalog.accepts_write(&source) && self.has_place(&edit, &asked.shown) {
                    let before = self.player.queue().next_entry();
                    self.action(Action::Queue(edit));
                    self.playlist_rows.record(
                        before,
                        self.player.queue().next_entry(),
                        asked.playlist,
                    );
                } else {
                    self.refused = Some(asked.number);
                }
                let now = self.player.queue().undoable();
                if now != undoable {
                    self.undoes = now.map(|edit| (edit, asked.number));
                }
                // Said once all of it is known, also when it led to nothing: the window
                // waits for that.
                self.answered = self.answered.max(asked.number);
                self.push_state();
            }
            Action::Queue(a) => self.queue_action(a),
            Action::ShowPage { last, reading } => self.input(Input::ShowPage { last, reading }),
            Action::Account(a) => self.account_action(a),
            Action::Reconnect => self.reconnect(),
            Action::Together(a) => self.together_action(a),
            Action::Headphones(a) => self.headphone_action(a),
            Action::HeadphoneCatalogue(_) => {}
            // Seeing a row or resting the pointer on it needn't involve the account.
            Action::Prefetch { .. } | Action::Prepare(_) if self.streams.using_premium() => {}
            Action::Prefetch { id, track } => match track {
                Some(t) => {
                    self.look_up_song_version(&t);
                    if !self.waiting_for_song_version(&t) {
                        self.hint(std::slice::from_ref(&t));
                    }
                }
                None => self.hint_id(id),
            },
            Action::Prepare(rows) => self.prepare(rows),
            Action::WakeOutput => self.audio.wake(),
            Action::Sleep(a) => self.sleep_action(a),
            Action::SleepChapter(entry, starts) => self.sleep_chapter(entry, starts),
            Action::Playlist(a) => self.playlist_action(a, None),
            Action::PlaylistFrom(a, source) => {
                if self.ui.catalog.accepts_write(&source) {
                    self.playlist_action(a, Some(source));
                }
            }
            Action::Speakers(a) => self.speaker_action(a),
            Action::PastListens(go) => self.past_listens(go),
            Action::ClearStats => self.clear_stats(true),
            Action::TrimMemory => {
                self.song_versions.prune_expired(Instant::now());
                crate::stats::trim_cache();
                if !self.player.wants_play() {
                    self.audio.clear_head_cache();
                }
            }
            // `run` stops for it before it gets here.
            Action::Quit => {}
        }
    }

    /// The volume, 0..1. `save` (the slider let go, the local API) also stores it in the
    /// settings and shows it.
    fn set_volume(&mut self, value: f32, save: bool) {
        let value = if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        };
        // On a speaker the slider is the speaker's own volume (`speakers.rs`).
        if self.speakers.active() {
            self.set_speaker_volume(value);
            if save {
                self.push_state();
            }
            return;
        }
        self.audio.set_volume(value);
        self.aside_volume(value);
        self.volume = Some(value);
        if save {
            // The slider replaces a `--volume` override from here on.
            self.volume = None;
            self.settings.volume = value;
            self.save_settings();
            self.push_state();
        }
    }

    /// Media keys, tray and local API controls go through the window's room policy too.
    fn api_command(&mut self, cmd: UiCommand) {
        self.catch_up();
        // A media key can ask for Pause even while the bar already shows Play.
        if matches!(cmd, UiCommand::Pause) {
            self.recovery = None;
        }
        if (matches!(cmd, UiCommand::Next) && !self.player.can_next())
            || (matches!(cmd, UiCommand::Previous) && !self.player.can_previous())
        {
            return;
        }
        if matches!(cmd, UiCommand::Next | UiCommand::Previous) {
            // External controls bypass Ctx::send and can arrive while a card is loading.
            self.ui.catalog.request_play();
        }
        if self.aside.is_some() {
            // Outside, what was playing before is shown, and it is paused.
            match cmd {
                UiCommand::Play | UiCommand::Pause => self.aside_over(),
                UiCommand::SeekTo(_) | UiCommand::SeekBack(_) | UiCommand::SeekForward(_) => {
                    return;
                }
                _ => {}
            }
        }
        let position = self.player.position();
        let length = self.player.queue().current().and_then(|t| t.duration);
        match cmd {
            UiCommand::PlayPause => self.action(Action::Toggle),
            UiCommand::Next => self.action(Action::Next),
            UiCommand::Previous => self.action(Action::Previous),
            UiCommand::Play if !self.player.wants_play() => self.action(Action::Toggle),
            UiCommand::Pause if self.player.wants_play() => self.action(Action::Toggle),
            UiCommand::SeekTo(to) => {
                self.action(Action::SeekTo(length.map_or(to, |end| to.min(end))))
            }
            UiCommand::SeekBack(by) => {
                self.action(Action::SeekTo(local_api::skip(position, length, by, false)))
            }
            UiCommand::SeekForward(by) => {
                self.action(Action::SeekTo(local_api::skip(position, length, by, true)))
            }
            UiCommand::SetVolume(v) => self.set_volume(f32::from(v.min(100)) / 100.0, true),
            UiCommand::ToggleShuffle => self.action(Action::SetShuffle(!self.player.shuffle())),
            UiCommand::CycleRepeat(n) => {
                let mode =
                    local_api::cycle_repeat(self.player.repeat(), n, self.player.live().is_some());
                self.action(Action::SetRepeat(mode));
            }
            // Play while playing, pause while paused, and the commands `run` handles.
            _ => {}
        }
    }

    /// The volume slider's value for this run.
    fn slider_volume(&self) -> f32 {
        self.volume.unwrap_or(self.settings.volume)
    }

    /// The volume the engine plays at: the slider's, or full on a speaker, whose own volume
    /// the slider is then (each output keeps its own).
    fn engine_volume(&self) -> f32 {
        if self.speakers.active() {
            1.0
        } else {
            self.slider_volume()
        }
    }

    /// Feeds `first` to the player and runs the effects, including any inputs they produce.
    /// Without the tick timer, a tick before brings the player's clock up to date (stream
    /// expiry, scrobble time), and a tick after reads the engine's position and saves a
    /// changed session: a pause gets its final tick here. With it, `catch_up` does the
    /// same, so whatever pauses the song (a lost output, the sleep timer) does it at the
    /// position it's at.
    fn input(&mut self, first: Input) {
        if matches!(first, Input::DeviceLost) {
            // The preview may still be loading when the main output goes away.
            self.aside_over();
        }
        if !self.player.needs_ticks() {
            self.tick();
        } else if !matches!(
            first,
            Input::AudioStarted
                | Input::AudioEnded
                | Input::AudioJoined
                | Input::AudioFailed { .. }
        ) {
            // On those, the engine may be in another song already, or in none.
            self.catch_up();
        }
        self.feed(first);
        if !self.player.needs_ticks() {
            self.tick();
        }
    }

    /// As `input`, for inputs that go in together: no tick between them reads the engine's
    /// position back over a seek they made.
    fn inputs(&mut self, inputs: Vec<Input>) {
        if inputs.is_empty() {
            return;
        }
        if !self.player.needs_ticks() {
            self.tick();
        } else {
            self.catch_up();
        }
        for input in inputs {
            self.feed(input);
        }
        if !self.player.needs_ticks() {
            self.tick();
        }
    }

    /// How long after the last tick the next one is due, while the player `needs_ticks()`:
    /// `Player::next_tick`, or `TICK` while something here follows the position closely.
    fn next_tick(&mut self) -> Duration {
        let near_skip = self.segments.as_ref().is_some_and(|(_, segments)| {
            // Removing silence can jump straight into a segment. Otherwise
            // follow closely from two slow ticks before it, as for a fade.
            if self.effective_skip_silences() != featherplay_audio::SkipSilence::Off {
                return !segments.is_empty();
            }
            let at = self.player.position();
            let soon = at.saturating_add((2 * SLOW_TICK).mul_f32(self.effective_speed()));
            segments.iter().any(|s| s.start <= soon && at < s.end)
        });
        if near_skip
            || self.segments_later
            || self.together.in_room()
            || self.sleep_follows_closely()
        {
            TICK
        } else {
            self.player.next_tick()
        }
    }

    /// Before an action, a command, a result or an input: what it does finds the position and
    /// the time heard at most `TICK` old, however slow the ticks are. A new way into the loop
    /// that tells the window something without one of these starts with it too.
    fn catch_up(&mut self) {
        if self.player.needs_ticks() && self.last_tick.elapsed() >= TICK {
            self.timer_tick();
        }
    }

    fn timer_tick(&mut self) {
        #[cfg(target_os = "linux")]
        self.headphones.follow_default(&self.audio);
        let position = self.tick();
        // A guest's skips come as the host's position jumping.
        if !self.together.guest_in_room() {
            self.skip_segment(position);
        }
        self.together_tick();
    }

    /// One `Tick` with the engine's position; returns that position.
    fn tick(&mut self) -> Duration {
        self.last_tick = Instant::now();
        let head = self.audio.playhead();
        self.feed(Input::Tick {
            position: head.position,
            now: SystemTime::now(),
            music_end: head.music_end,
        });
        head.position
    }

    fn save_episode_marks(&mut self) {
        if let Some(marks) = self.player.changed_episode_marks() {
            self.episode_file.save_later(marks);
        }
    }

    fn sync_episode_owner(&mut self) {
        if self.together.in_room() {
            self.player.set_episode_owner(None);
        } else if self.unreachable.is_some() || self.resumed {
            // A cached sign-in still being checked isn't a visitor.
            self.player.wait_for_episode_login();
        } else if let Some(api) = &self.api {
            let owner = if api.identity().is_default() {
                // A malformed saved identity falls back to this session's own.
                Some("")
            } else {
                self.settings.identity.as_deref()
            };
            self.player.set_episode_owner(owner);
        } else {
            self.player
                .set_episode_owner(Some(featherplay_core::player::SIGNED_OUT));
        }
    }

    /// `first`, then the inputs its effects give, in order. The queue is only allocated when
    /// an effect gives one: a tick usually gives none.
    fn feed(&mut self, first: Input) {
        let mut inputs = VecDeque::new();
        let mut direction = None;
        let mut next = Some(first);
        while let Some(input) = next.take().or_else(|| inputs.pop_front()) {
            let input = if self.settings.prefer_song_versions {
                song_versions::with_song_versions(input, &self.song_versions)
            } else {
                input
            };
            let restore = matches!(input, Input::Restore(_));
            match input {
                Input::AuthExpired | Input::ClearQueueAccountData => self.cancel_recovery(),
                Input::DeviceLost | Input::Restore(_) => self.recovery = None,
                _ => {}
            }
            if matches!(
                input,
                Input::PlayTracks { .. } | Input::PlayRadio(..) | Input::Restore(_)
            ) {
                self.playlist_rows = Default::default();
            }
            if matches!(input, Input::AuthExpired) {
                self.player.set_episode_owner(None);
            } else {
                self.sync_episode_owner();
            }
            let may_switch = matches!(
                input,
                Input::UndoUpcoming | Input::TuneRadio(..) | Input::ClearQueueAccountData
            );
            let before = may_switch.then(|| self.player.queue().tuning().cloned());
            let previous_entry = self.player.queue().current_id();
            let seek = matches!(input, Input::SeekTo(_) | Input::Previous);
            // A missing URL on Load gives StreamExpired in this same batch.
            // Keep the reason we reached the song through that retry.
            if !matches!(input, Input::StreamExpired) {
                direction = streams::Direction::for_input(&input);
            }
            let rules = self.player.rules();
            let effects = self.player.handle(with_likes(input, &self.likes));
            let moved = previous_entry != self.player.queue().current_id();
            // A filter can drop the last preload without a StateChanged effect.
            if !effects.is_empty() || rules != self.player.rules() {
                self.streams.prune_player(&self.player, moved);
            }
            if seek {
                self.sleep_after_seek();
            }
            if moved {
                self.preview_speed = None;
                self.sync_show_speed();
            }
            if before.is_some_and(|t| t.as_ref() != self.player.queue().tuning()) {
                self.song_versions.begin_continuation();
            }
            if self.player.queue().tuning().is_none()
                || self
                    .tune
                    .is_some_and(|r| r.station != self.player.queue().station())
            {
                self.tune = None;
            }
            self.save_episode_marks();
            if restore {
                self.session_file.restored(&self.player);
            }
            run_effects(effects, &mut inputs, |effect| {
                if let (Some(direction), Effect::Resolve(id)) = (direction, &effect)
                    && let Some(reply) = self.unavailable_on_move(id, direction)
                {
                    return Some(reply);
                }
                self.effect(effect)
            });
            // A refusal or filter can change the show's next read without
            // changing the queue or producing a StateChanged effect.
            if rules != self.player.rules()
                && self
                    .shown_state
                    .as_ref()
                    .is_some_and(|s| s.queue.show_order.is_some())
            {
                self.push_state();
            }
        }
    }

    /// Looks up the non-music segments of a music video that just started.
    fn fetch_segments(&mut self, t: &Track) {
        self.segments = None;
        self.segments_later = false;
        if !self.settings.sponsorblock || !sponsorblock::applies(t.video_type) {
            return;
        }
        if self.together.guest_in_room() {
            self.segments_later = true;
            return;
        }
        let (id, tx) = (t.id.clone(), self.tx.clone());
        crate::task::spawn_detached(async move {
            let result = sponsorblock::fetch_segments(&id).await;
            let _ = tx.send(Msg::Segments(id, result));
        });
    }

    /// Seeks past the segment `position` is in, once per segment.
    fn skip_segment(&mut self, position: Duration) {
        if self.segments_later
            && let Some(t) = self.player.queue().current().cloned()
        {
            self.fetch_segments(&t);
        }
        let Some((id, segments)) = &mut self.segments else {
            return;
        };
        if self.player.queue().current().map(|t| &t.id) != Some(&*id)
            || !matches!(self.player.status(), Status::Playing)
        {
            return;
        }
        let Some(target) = sponsorblock::skip_target(segments, position) else {
            return;
        };
        segments.retain(|s| s.end != target);
        log!(
            "sponsorblock: skipping {:.1}s to {:.1}s",
            position.as_secs_f64(),
            target.as_secs_f64()
        );
        self.input(Input::SeekTo(target));
    }

    /// The video's own title and first tag from `id`'s stream, for the scrobblers.
    fn alternates(&self, id: &TrackId) -> Alternates {
        self.streams
            .get(id)
            .map(|s| Alternates::new(s.video_title.as_deref(), s.first_tag.as_deref()))
            .unwrap_or_default()
    }

    /// The stream to load, preload or join on for `id`: not one from a client turned off
    /// (`Streams::usable_stream`), so the player resolves the track again instead.
    fn source(&mut self, id: &TrackId) -> Option<StreamSource> {
        // A client turned off since the last look: its streams go first.
        self.check_health_later();
        self.streams.usable_stream(id).map(source)
    }

    /// The last session's streams that are still good (`Streams::restore`), so a click on
    /// a song played or resolved ahead then needs no resolve (nor its ads' wait).
    fn restore_streams(&mut self) {
        self.restore_quality();
        let path = self.paths.cache.join(streams::SAVED_STREAMS);
        // At most 200 stream URLs and 300 short refusal messages.
        if let Ok(bytes) = featherplay_store::read_cache(&path, 8 * 1024 * 1024)
            && let Ok(text) = std::str::from_utf8(&bytes)
        {
            self.streams.restore(text, SystemTime::now());
        }
        self.restore_refused();
    }

    /// The first save of the settings or the queue that fails is said, once a run.
    fn tell_failed_saves(&self) {
        let (tx, told) = (self.tx.clone(), AtomicBool::new(false));
        let tell: session_file::Tell = Arc::new(move || {
            if !told.swap(true, Ordering::Relaxed) {
                let _ = tx.send(Msg::SaveFailed);
            }
        });
        self.settings_file.on_failure(tell.clone());
        self.headphone_file.on_failure(tell.clone());
        self.session_file.on_failure(tell);
    }

    /// Saves the settings in the background: this loop only copies them.
    fn save_settings(&self) {
        self.settings_file.save_later(self.settings.clone());
    }

    /// Saves the settings before returning, for a reader of the file that follows at once
    /// (the window's Library reads the identity from it).
    fn save_settings_now(&self) {
        self.settings_file.save_now(&self.settings);
    }

    /// Saves the session in the background, sharing the entries of a changed queue.
    fn persist(&mut self) {
        if self.player.queue().current().is_some() {
            self.session_file
                .set_playing_from(self.playing_from.saved());
            self.session_file.save_later(&self.player);
        }
    }

    /// Saves the whole session before returning, after any save on its way (at quit).
    fn persist_now(&mut self) {
        if self.player.queue().current().is_some() {
            self.session_file
                .set_playing_from(self.playing_from.saved());
            self.session_file.save_now(&self.player);
        } else {
            // The queue was emptied, and saving that may have failed.
            self.session_file.flush();
        }
    }

    fn log_state(&mut self) {
        let state = (
            self.player.status().clone(),
            self.player.queue().current().map(|t| t.id.clone()),
        );
        if self.last_state.as_ref() != Some(&state) {
            log!(
                "state {:?}, current {}, {} up next",
                state.0,
                state.1.as_ref().map_or("-", |id| id.0.as_str()),
                self.player.queue().upcoming().len()
            );
            self.last_state = Some(state);
        }
    }

    /// Sends the current track and state to the UI, and to Discord, when they changed.
    /// Discord never gets a room host's words: it waits for the catalogue's.
    fn push_now_playing(&mut self) {
        self.push_state();
        let Some(track) = self.player.queue().current() else {
            if self.settings.discord_options.live_lyrics
                && self.shown.take().is_some()
                && let Some(p) = &self.presence
            {
                p.unsaid();
            }
            return;
        };
        // Loading with the intent to play shows playing, so the play/pause buttons offer
        // pause. Sent again when the sound starts: Discord's timer runs on from the last
        // update.
        let np = NowPlaying {
            speed: self.effective_speed(),
            ..now_playing(
                self.room_songs.named(track),
                self.player.wants_play(),
                self.player.position(),
            )
        };
        // While the sound stalls, Discord's lyrics wait as on screen.
        let audible = matches!(self.player.status(), Status::Playing) && !self.buffering;
        if self
            .shown
            .as_ref()
            .is_none_or(|(last, heard)| last != &np || *heard != audible)
        {
            if let Some(presence) = &self.presence {
                match self.room_songs.word(track) {
                    Word::Say(_) => presence.show(&np, np.playing && !audible),
                    Word::Never => presence.unsaid(),
                    // It may take long: not the last song meanwhile.
                    Word::Wait
                        if self.settings.discord_options.live_lyrics
                            || self.room_songs.missed(&track.id) =>
                    {
                        presence.unsaid()
                    }
                    Word::Wait => {}
                }
            }
            self.shown = Some((np, audible));
        }
    }

    /// Records a rating made this session and bumps `likes_rev` for `shown_upcoming`.
    pub(super) fn record_like(&mut self, id: TrackId, status: LikeStatus) {
        if self.likes.insert(id, status) != Some(status) {
            self.likes_rev += 1;
        }
    }

    /// A window account reset also closes its pending song and album feedback.
    fn end_rating_session(&mut self) {
        for rating in self.ratings.account_changed() {
            self.send_rating(rating);
        }
    }

    /// Drop the previous account's overrides before publishing the corrected queue.
    fn clear_ratings(&mut self) {
        self.end_rating_session();
        if !self.likes.is_empty() {
            self.likes.clear();
            self.likes_rev += 1;
        }
        self.song_versions.clear_ratings();
        self.feed(Input::ClearQueueAccountData);
    }

    /// Sends the whole player state to the window when it changed. The window derives the
    /// media card and taskbar state from it (`bar.rs`).
    fn push_state(&mut self) {
        let queue = self.player.queue();
        let (_, current_idx) = queue.all();
        let upcoming_key = (queue.revision(), current_idx, self.likes_rev);
        if self.shown_upcoming_key != Some(upcoming_key) {
            let upcoming = queue.upcoming();
            self.shown_upcoming = match self.shown_upcoming_key {
                // Neither the tracks nor likes changed: a forward advance is a tail slice in O(1).
                Some((rev, idx, likes_rev))
                    if rev == upcoming_key.0
                        && likes_rev == upcoming_key.2
                        && current_idx >= idx
                        && upcoming.len() <= self.shown_upcoming.len() =>
                {
                    if upcoming.is_empty() {
                        SharedTracks::default()
                    } else {
                        self.shown_upcoming.tail(upcoming.len())
                    }
                }
                _ => {
                    let (all, from) = queue.shared();
                    let entries = (all, queue.entry_ids(), from);
                    shown_upcoming(&self.shown_upcoming, entries, &self.likes)
                }
            };
            self.shown_upcoming_key = Some(upcoming_key);
        }
        let state = PlayerState {
            current: queue.current().map(|t| liked(t, &self.likes)),
            format: self.playing_format(),
            upcoming: self.shown_upcoming.clone(),
            playing: self.player.wants_play(),
            audible: matches!(self.player.status(), Status::Playing) && !self.buffering,
            loading: matches!(self.player.status(), Status::Loading) && self.player.wants_play(),
            position: self.player.position(),
            shuffle: self.player.shuffle(),
            repeat: self
                .player
                .repeat()
                .for_playback(self.player.live().is_some()),
            radio: queue.is_radio(),
            volume: self
                .speakers
                .slider()
                .unwrap_or_else(|| self.slider_volume()),
            volume_asked: self.volume_asked,
            queue: self.queue_info(),
            speed: self.effective_speed(),
            crossfade: self
                .crossfade
                .as_ref()
                .filter(|(id, _)| queue.current().is_some_and(|t| plays_as(t, id)))
                .map(|&(_, fade)| fade),
        };
        // Every time, not only on a change: the API takes the position's progress too.
        self.publish_api(&state);
        // Cheap: the tracks up next are shared, and compared as one when they are.
        if self.shown_state.as_ref() != Some(&state) {
            self.shown_state = Some(state.clone());
            (self.ui.events)(UiEvent::Player(Box::new(state)));
        }
        // A new track's clear the last one's.
        self.push_marks();
        self.together_host_check();
        self.together_fill();
    }

    /// "at 180.2s of 200s" for the current track, for the log.
    fn time_left(&self) -> String {
        let at = self.player.position().as_secs_f64();
        match self.player.queue().current().and_then(|t| t.duration) {
            Some(d) => format!(
                "current at {at:.1}s of {}s, {:.1}s left",
                d.as_secs(),
                d.as_secs_f64() - at
            ),
            None => format!("current at {at:.1}s"),
        }
    }
}

/// Whether `t` plays as `id`: itself, or its song version.
fn plays_as(t: &Track, id: &TrackId) -> bool {
    t.id == *id || t.song_version().is_some_and(|s| s.id == *id)
}

fn output_changed() -> &'static str {
    tr!("Sound output changed. Check volume, then press Play.")
}

/// The toast for Play with no output device (`AudioEvent::NoDevice`).
pub fn no_sound_output() -> &'static str {
    tr!("No sound output found. Connect speakers or headphones.")
}

/// The toast for an output device that didn't open (`AudioEvent::OutputFailed`).
pub fn sound_output_failed() -> &'static str {
    tr!(
        "The sound output didn't open. Press play to try again, or pick another output device in Settings."
    )
}

/// The integrations' view of a track (media card, taskbar, tray, Discord, toasts).
pub fn now_playing(t: &Track, playing: bool, position: Duration) -> NowPlaying {
    NowPlaying {
        track_id: Some(t.id.0.clone()),
        title: t.display_title().into_owned(),
        artist_id: t
            .artists
            .first()
            .and_then(|a| a.id.as_ref())
            .map(|id| id.0.clone()),
        artist: t
            .artists
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        album: t.album.as_ref().map(|a| a.title.clone()),
        album_id: t.album.as_ref().map(|a| a.id.0.clone()),
        art_url: t.square_thumbnail().map(str::to_owned),
        playing,
        position: if t.is_live() {
            Duration::ZERO
        } else {
            position
        },
        duration: t.duration.filter(|_| !t.is_live()),
        speed: 1.0,
    }
}

/// Runs one `Player::handle` batch of effects, queueing any follow-up inputs.
/// If a `Load` or `Crossfade` misses the stream cache (`Input::StreamExpired`), any
/// `Effect::Play` later in the same batch is skipped so it cannot unpause the previous
/// track still sitting in the audio engine.
fn run_effects(
    effects: impl IntoIterator<Item = Effect>,
    inputs: &mut VecDeque<Input>,
    mut run: impl FnMut(Effect) -> Option<Input>,
) {
    let mut load_missed = false;
    for effect in effects {
        if load_missed && matches!(effect, Effect::Play) {
            continue;
        }
        let was_load = matches!(effect, Effect::Load { .. } | Effect::Crossfade { .. });
        let next = run(effect);
        if was_load {
            load_missed = matches!(next, Some(Input::StreamExpired));
        }
        inputs.extend(next);
    }
}

fn source(s: &ResolvedStream) -> StreamSource {
    StreamSource {
        hls: s.hls.clone(),
        url: s.url.clone(),
        mime: s.mime.clone(),
        content_length: s.content_length,
        duration: s.duration,
        loudness_db: s.loudness_db,
    }
}

fn stream_info(s: &ResolvedStream) -> StreamInfo {
    StreamInfo {
        expires_at: s.expires_at,
        duration: s.duration,
    }
}

/// The innertube client a stream URL came from (`c=`), for the log.
fn client(url: &str) -> &str {
    url.split(['?', '&'])
        .find_map(|p| p.strip_prefix("c="))
        .unwrap_or("?")
}

fn prefs(s: &Settings) -> PlaybackPrefs {
    PlaybackPrefs {
        prefer_song_versions: s.prefer_song_versions,
        skip_non_music_in_radio: s.skip_non_music_in_radio,
        scrobble_other_media: s.scrobble_other_media,
        list_end: if s.autoplay {
            ListEnd::Autoplay
        } else {
            ListEnd::Restart
        },
        skip_disliked: s.skip_disliked,
        crossfade: (s.crossfade > 0).then(|| Duration::from_secs(u64::from(s.crossfade))),
        fade_on_skip: s.fade_on_skip,
        speed_percent: u16::from(s.playback_speed),
    }
}

/// The Playback speed setting as the engine and the integrations take it (1.0 is normal).
fn playback_speed(s: &Settings) -> f32 {
    f32::from(s.playback_speed) / 100.0
}

/// The bands the audio bus plays for the Equalizer setting, in dB; `None` when off.
fn equalizer_bands(s: &Settings) -> Option<[f32; 5]> {
    s.equalizer
        .bands(s.equalizer_bands)
        .map(|b| b.map(f32::from))
}

/// What the audio engine drops for the "Skip silence" setting.
/// The balance setting (tenths) as the bus's -1.0..=1.0.
pub(crate) fn balance(s: &Settings) -> f32 {
    f32::from(s.balance) / f32::from(Settings::BALANCE_MAX)
}

fn skip_silences(s: SkipSilence) -> featherplay_audio::SkipSilence {
    match s {
        SkipSilence::Off => featherplay_audio::SkipSilence::Off,
        SkipSilence::StartAndEnd => featherplay_audio::SkipSilence::StartAndEnd,
        SkipSilence::Everywhere => featherplay_audio::SkipSilence::Everywhere,
    }
}

/// The audio bus's compressor for the "Even out loudness" setting.
fn compressor(l: Loudness) -> Compressor {
    match l {
        Loudness::Off => Compressor::Off,
        Loudness::Light => Compressor::Light,
        Loudness::Strong => Compressor::Strong,
    }
}

#[cfg(test)]
mod tests {
    use featherplay_core::model::VideoType;

    use super::*;

    #[cfg(feature = "test-support")]
    pub(super) async fn offline(paths: Paths) -> Controller {
        let (tx, commands) = mpsc::unbounded_channel();
        let ui = UiLink {
            commands,
            controls: tx.downgrade(),
            actions: mpsc::unbounded_channel().1,
            events: Box::new(|_| {}),
            catalog: crate::catalog::Catalog::new(tokio::runtime::Handle::current()).unwrap(),
        };
        let settings = Settings {
            scrobbling: false,
            autoplay: false,
            ..Settings::default()
        };
        let resolver = std::sync::Arc::new(resolver::Offline::default());
        Controller::start_with_test_resolver(paths, ui, settings, resolver)
            .await
            .unwrap()
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn station_media_controls_wait_for_a_song_and_restore_repeat() {
        use featherplay_core::{live::LiveState, model::RepeatMode};
        let home = crate::test_home("station-next");
        let mut c = offline(Paths::from_home(&home)).await;
        let mut station = track("station");
        station.video_type = VideoType::Live;
        station.duration = None;
        c.action(Action::SetRepeat(RepeatMode::One));
        c.action(Action::Play {
            tracks: vec![station.clone()],
            start: 0,
            radio: false,
        });
        let request = c.ui.catalog.request_play();
        for state in [LiveState::Connecting, LiveState::Paused] {
            if state == LiveState::Paused {
                c.api_command(UiCommand::Pause);
            }
            c.api_command(UiCommand::Next);
            c.api_command(UiCommand::Previous);
            let p = c.shown_state.as_ref().unwrap();
            assert_eq!(p.live(), Some(state));
            assert!(!p.can_next());
            assert!(!p.can_previous());
            assert_eq!(p.repeat, RepeatMode::Off);
            assert!(c.ui.catalog.still_wanted(request));
        }
        c.input(Input::Enqueue(vec![track("song")]));
        assert!(c.shown_state.as_ref().unwrap().can_next());
        c.api_command(UiCommand::Next);
        let p = c.shown_state.as_ref().unwrap();
        assert_eq!(p.current.as_ref().unwrap().id, id("song"));
        assert_eq!(p.repeat, RepeatMode::One);
        c.action(Action::Play {
            tracks: vec![track("before"), station],
            start: 1,
            radio: false,
        });
        assert!(c.shown_state.as_ref().unwrap().can_previous());
        c.api_command(UiCommand::Previous);
        assert_eq!(c.player.queue().current().unwrap().id, id("before"));
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn portable_settings_are_live_only_after_a_successful_save() {
        use featherplay_store::portable::File;

        let home = crate::test_home("portable-settings");
        let paths = Paths::from_home(&home);
        let mut c = offline(paths.clone()).await;
        let old = c.settings.clone();
        c.save_settings_now();
        let next = Settings {
            playback_speed: 125,
            skip_explicit: true,
            crossfade: 5,
            ..old.clone()
        };
        let edit = File::capture(&next).edit(&old).unwrap();
        let (send, received) = std::sync::mpsc::channel();
        c.ui.events = Box::new(move |event| {
            if let UiEvent::SettingsApplied(ok) = event {
                send.send(ok).unwrap();
            }
        });
        let apply = |c: &mut Controller, edit| {
            c.action(Action::Account(AccountAction::ApplySettings(Box::new(
                edit,
            ))));
            received.try_recv().expect("settings reply")
        };
        // Deny only the final rename. On Windows hold the old file open
        // without delete sharing. Elsewhere block its place with a directory.
        let target = paths.config.join("settings.toml");
        let bytes = std::fs::read(&target).unwrap();
        #[cfg(windows)]
        let held = {
            use std::os::windows::fs::OpenOptionsExt;
            std::fs::File::options()
                .read(true)
                .share_mode(1)
                .open(&target)
                .unwrap()
        };
        #[cfg(not(windows))]
        let original = {
            let original = paths.config.join("original.toml");
            std::fs::rename(&target, &original).unwrap();
            std::fs::create_dir(&target).unwrap();
            original
        };
        assert!(!apply(&mut c, edit.clone()));
        assert_eq!(c.settings, old);
        #[cfg(windows)]
        drop(held);
        #[cfg(not(windows))]
        {
            std::fs::remove_dir(&target).unwrap();
            std::fs::rename(original, &target).unwrap();
        }
        c.settings_file.flush();
        assert_eq!(std::fs::read(&target).unwrap(), bytes);
        assert_eq!(Settings::load(&paths), old);
        assert!(apply(&mut c, edit.clone()));
        assert_eq!(c.settings, next);
        assert_eq!(Settings::load(&paths), next);
        assert_eq!(c.effective_speed(), 1.25);
        assert!(c.listen_filters().skip_explicit && c.crossfades());
        assert!(apply(&mut c, edit.reversed()));
        assert_eq!(c.settings, old);
        assert_eq!(Settings::load(&paths), old);
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn disabling_sponsorblock_ignores_an_in_flight_reply() {
        let home = crate::test_home("late-segments");
        let mut c = offline(Paths::from_home(&home)).await;
        let mut video = track("video");
        video.video_type = VideoType::MusicVideo;
        c.player.handle(Input::Enqueue(vec![video]));
        c.settings.sponsorblock = true;
        let reply = || {
            Msg::Segments(
                id("video"),
                Ok(vec![Segment {
                    start: Duration::ZERO,
                    end: Duration::from_secs(8),
                }]),
            )
        };
        c.message(reply());
        assert!(c.segments.is_some());
        c.action(Action::Account(AccountAction::Set(Change::Sponsorblock(
            false,
        ))));
        assert!(c.segments.is_none());
        c.message(reply());
        assert!(c.segments.is_none(), "late reply restored disabled skips");
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn an_external_seek_updates_the_bar_before_the_first_play() {
        let home = crate::test_home("seek-before-play");
        let mut c = offline(Paths::from_home(&home)).await;
        c.player.handle(Input::Enqueue(vec![track("a")]));
        c.input(Input::Restore(c.player.session()));

        let to = Duration::from_secs(42);
        c.api_command(UiCommand::SeekTo(to));
        c.session_file.flush();
        assert_eq!(c.player.position(), to);
        assert_eq!(c.shown_state.as_ref().unwrap().position, to);
        assert!(!c.player.wants_play());
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn only_an_empty_queue_takes_its_source_from_an_added_episode() {
        use crate::fixtures::{FixtureSet, Fixtures};
        let (episode, _) = Fixtures::load_set(FixtureSet::Demo)
            .unwrap()
            .episode(&id("soundings00"))
            .unwrap();
        for edit in [
            QueueAction::PlayNext(episode.clone()),
            QueueAction::Enqueue(vec![episode.clone()]),
        ] {
            let home = crate::test_home("episode-added");
            let mut c = offline(Paths::from_home(&home)).await;
            c.queue_action(edit);
            assert_eq!(c.queue_info().playing_from.label, "Soundings");
            c.playing_from = PlayingFrom::named("My picks");
            c.queue_action(QueueAction::PlayNext(episode.clone()));
            assert_eq!(c.queue_info().playing_from.label, "My picks");
        }
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn a_late_refusal_updates_the_show_before_another_tick() {
        use featherplay_core::player::ShowNeed;

        let home = crate::test_home("show-refusal");
        let mut c = offline(Paths::from_home(&home)).await;
        c.playing_from = PlayingFrom::on_page(
            "Show",
            crate::place::Place::Playlist(featherplay_core::model::PlaylistId("MPSPPLshow".into())),
        );
        c.feed(Input::PlayTracks {
            tracks: ["a", "b", "c"]
                .map(|name| Track {
                    video_type: VideoType::Episode,
                    ..track(name)
                })
                .into(),
            start: 0,
            radio: false,
        });
        assert_eq!(
            c.shown_state.as_ref().unwrap().queue.show_need,
            ShowNeed::Enough
        );
        c.feed(Input::SetLike(id("c"), LikeStatus::Dislike));
        let before = c.shown_state.clone().unwrap();
        assert_eq!(before.queue.show_need, ShowNeed::Prefetch);
        c.feed(Input::SetRefused(id("b"), true));
        let after = c.shown_state.unwrap();
        assert_eq!(before.upcoming, after.upcoming);
        assert_eq!(after.queue.show_need, ShowNeed::Continue);
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn episode_chapter_selects_once_and_then_preserves_the_queue() {
        use featherplay_core::model::{EpisodeRef, PlaylistId, ShowRef};
        let home = crate::test_home("chapter");
        let mut c = offline(Paths::from_home(&home)).await;
        c.player.restore_episode_marks(
            serde_json::from_str(r#"[{"owner":"signed-out","id":"episode","position_ms":120000}]"#)
                .unwrap(),
        );
        c.player
            .set_episode_owner(Some(featherplay_core::player::SIGNED_OUT));
        let mut episode = track("episode");
        episode.video_type = VideoType::Episode;
        assert_eq!(PlayingFrom::episode(&episode), PlayingFrom::default());
        let show = ShowRef {
            id: PlaylistId("MPSPPLsea".into()),
            title: "Voyages".into(),
            thumbnail: None,
        };
        let from =
            PlayingFrom::on_page(&show.title, crate::place::Place::Playlist(show.id.clone()));
        episode.episode = Some(Arc::new(EpisodeRef {
            show: Some(Arc::new(show)),
            date: None,
        }));
        let chapter =
            |seconds| QueueAction::Chapter(Box::new(episode.clone()), Duration::from_secs(seconds));
        c.player.handle(Input::Enqueue(vec![track("other")]));
        c.queue_action(chapter(80));
        assert_eq!(c.player.queue().current().unwrap().id, episode.id);
        assert_eq!(c.player.position(), Duration::from_secs(80));
        assert_eq!(c.queue_info().playing_from, from);
        c.persist_now();
        let mut saved = session_file::SessionSaves::new(Paths::from_home(&home));
        assert_eq!(saved.load().unwrap().queue[0].episode, episode.episode);
        assert_eq!(saved.playing_from.map(PlayingFrom::from), Some(from));
        c.player.handle(Input::Enqueue(vec![track("next")]));
        c.playing_from = PlayingFrom::named("My picks");
        c.queue_action(chapter(0));
        assert!(c.player.position().is_zero());
        assert_eq!(c.queue_info().playing_from.label, "My picks");
        assert_eq!(c.player.queue().upcoming().last().unwrap().id, id("next"));
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn a_changed_output_explains_an_interrupted_play_once() {
        use featherplay_audio::AudioEvent;
        for event in [AudioEvent::DeviceLost, AudioEvent::OutputSwitched] {
            let home = crate::test_home("output-interrupted");
            let mut c = offline(Paths::from_home(&home)).await;
            let (send, mut recv) = mpsc::unbounded_channel();
            c.ui.events = Box::new(move |e| {
                if let UiEvent::ToastError(text) = e {
                    send.send(text).unwrap();
                }
            });
            c.player.handle(Input::Enqueue(vec![track("a")]));
            c.message(Msg::Audio(0, event.clone()));
            assert!(!c.player.wants_play());
            let text = recv.try_recv().expect("silent pause on output change");
            assert!(text.contains("Play"), "{text}");
            c.message(Msg::Audio(0, event));
            assert!(recv.try_recv().is_err(), "another message while paused");
        }
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn a_check_connection_notice_belongs_to_the_song_that_stopped() {
        use featherplay_core::{failure::StopCause, player::Stop};

        let home = crate::test_home("stopped-song");
        let mut c = offline(Paths::from_home(&home)).await;
        let (send, mut recv) = mpsc::unbounded_channel();
        c.ui.events = Box::new(move |e| {
            if let UiEvent::Stopped { network_song, .. } = e {
                send.send(network_song).unwrap();
            }
        });
        c.player.handle(Input::Enqueue(vec![track("a")]));
        for (cause, expected) in [
            (StopCause::Network, Some(id("a"))),
            (StopCause::Other, Some(id("a"))),
            (StopCause::StreamServer, Some(id("a"))),
            (StopCause::ProxyLogin, None),
        ] {
            c.stopped(Stop {
                cause,
                detail: String::new(),
                was_playing: true,
            });
            assert_eq!(recv.try_recv().unwrap(), expected, "{cause:?}");
        }
    }

    /// A working route can bring back a song stopped by the network. A second
    /// failure waits for Play, even if the operating system reports another change.
    #[cfg(feature = "test-support")]
    #[tokio::test(start_paused = true)]
    async fn a_recent_network_stop_tries_its_song_once_when_the_connection_returns() {
        use featherplay_core::failure::Failure;
        use featherplay_streams::ResolveError;

        let home = crate::test_home("back-online");
        let mut c = offline(Paths::from_home(&home)).await;
        let at = Duration::from_secs(37);
        c.player
            .handle(Input::Enqueue(vec![track("a"), track("b")]));
        c.player.handle(Input::SeekTo(at));
        c.input(Input::Resolved {
            id: id("a"),
            result: Err(Failure::network("offline")),
        });
        assert!(!c.player.wants_play());
        tokio::time::advance(Duration::from_secs(60)).await;
        c.connection_changed(true);
        assert!(
            c.player.wants_play(),
            "connection restored, playback still stopped"
        );
        assert_eq!(c.player.position(), at);
        assert_eq!(c.player.queue().upcoming()[0].id, id("b"));
        let n = c
            .streams
            .resolve_of(&id("a"))
            .expect("retry just this song");
        c.message(Msg::Resolved(
            id("a"),
            n,
            Err(ResolveError::Network("offline".into())),
        ));
        assert!(!c.streams.retry_due(&c.player, &id("a"), n));
        assert!(!c.player.wants_play());
        assert!(c.recovery.is_none());
        c.connection_changed(true);
        assert!(c.streams.resolve_of(&id("a")).is_none());
        c.session_file.flush();
    }

    /// Timing out or losing the account ends the automatic lookup. A late
    /// answer cannot stop the song again or count as the next manual Play.
    #[cfg(feature = "test-support")]
    #[tokio::test(start_paused = true)]
    async fn cancelling_recovery_leaves_play_free_to_start_again() {
        use featherplay_core::failure::Failure;
        use featherplay_core::model::RepeatMode;
        use featherplay_streams::ResolveError;

        for cancel in [
            None,
            Some(Input::AuthExpired),
            Some(Input::ClearQueueAccountData),
        ] {
            let home = crate::test_home("cancel-recovery");
            let mut c = offline(Paths::from_home(&home)).await;
            let at = Duration::from_secs(37);
            c.player.handle(Input::SetRepeat(RepeatMode::One));
            c.player.handle(Input::Enqueue(vec![track("a")]));
            c.player.handle(Input::SeekTo(at));
            c.input(Input::Resolved {
                id: id("a"),
                result: Err(Failure::network("offline")),
            });
            c.connection_changed(true);
            let old = c.streams.resolve_of(&id("a")).unwrap();
            if let Some(input) = cancel {
                c.input(input);
                assert!(!c.player.wants_play());
            } else {
                tokio::time::advance(Duration::from_secs(120)).await;
            }
            c.message(Msg::Resolved(
                id("a"),
                old,
                Err(ResolveError::Network("late".into())),
            ));
            assert_eq!(c.player.status(), &Status::Paused);
            assert!(c.streams.resolve_of(&id("a")).is_none());
            c.action(Action::Toggle);
            assert_ne!(c.streams.resolve_of(&id("a")).unwrap(), old);
            assert_eq!(c.player.position(), at);
            c.session_file.flush();
        }
    }

    /// Waiting for the connection to return would send more requests during the limit.
    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn a_rate_limited_resolve_stops_without_a_retry_timer() {
        let home = crate::test_home("limited-resolve");
        let mut c = offline(Paths::from_home(&home)).await;
        let (send, mut recv) = mpsc::unbounded_channel();
        c.ui.events = Box::new(move |e| {
            if let UiEvent::Stopped { text, .. } = e {
                send.send(text).unwrap();
            }
        });
        c.player.handle(Input::Enqueue(vec![track("a")]));
        let why =
            featherplay_streams::classify_failure(1, "ERROR: HTTP Error 429: Too Many Requests");
        c.message(Msg::Resolved(id("a"), 0, Err(why)));
        assert!(!c.streams.retry_due(&c.player, &id("a"), 0));
        assert!(!c.player.wants_play());
        assert_eq!(
            recv.try_recv().unwrap(),
            featherplay_core::failure::Notice::RateLimited.text()
        );
    }

    #[cfg(feature = "test-support")]
    fn start_for_ticks(c: &mut Controller, t: Track) {
        let id = t.id.clone();
        let duration = t.duration;
        c.player.handle(Input::PlayTracks {
            tracks: vec![t],
            start: 0,
            radio: false,
        });
        c.player.handle(Input::Resolved {
            id,
            result: Ok(StreamInfo {
                expires_at: SystemTime::now() + Duration::from_secs(3600),
                duration,
            }),
        });
        c.player.handle(Input::AudioStarted);
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn a_video_ticks_slowly_between_skips_but_catches_the_next_one_at_double_speed() {
        let home = crate::test_home("segment-ticks");
        let mut c = offline(Paths::from_home(&home)).await;
        let mut video = track("video");
        video.video_type = VideoType::MusicVideo;
        start_for_ticks(&mut c, video);
        c.settings.playback_speed = 200;
        c.player.update_speed(200);
        let secs = Duration::from_secs;
        let now = SystemTime::now();
        let tick = |c: &mut Controller, at| {
            c.player.handle(Input::Tick {
                position: secs(at),
                now: now + secs(at) / 2,
                music_end: None,
            });
        };
        tick(&mut c, 0);
        tick(&mut c, 2);
        c.segments = Some((
            id("video"),
            vec![Segment {
                start: secs(60),
                end: secs(70),
            }],
        ));
        assert_eq!(c.next_tick(), SLOW_TICK);
        c.settings.skip_silence = SkipSilence::Everywhere;
        assert_eq!(c.next_tick(), TICK, "the position can jump");
        c.settings.skip_silence = SkipSilence::Off;
        tick(&mut c, 56);
        assert_eq!(c.next_tick(), TICK, "two seconds before the segment");
        tick(&mut c, 60);
        assert_eq!(c.next_tick(), TICK);
        c.skip_segment(secs(60));
        assert_eq!(c.player.position(), secs(70));
        assert!(c.segments.unwrap().1.is_empty());
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn a_stalled_song_is_not_told_as_heard() {
        let home = crate::test_home("stalled-presence");
        let mut c = offline(Paths::from_home(&home)).await;
        start_for_ticks(&mut c, track("a"));
        for stalled in [false, true, false] {
            c.buffering = stalled;
            c.push_now_playing();
            let (np, heard) = c.shown.as_ref().unwrap();
            assert!(np.playing, "the buttons still offer pause");
            assert_eq!(*heard, !stalled);
        }
    }

    /// In the middle of a song the ticks come once a second: what is done between two of them
    /// finds the engine's position all the same.
    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn an_action_between_slow_ticks_finds_the_position_now() {
        let home = crate::test_home("slow-ticks");
        let mut c = offline(Paths::from_home(&home)).await;
        let stale = Duration::from_secs(50);
        let volume = || Action::SetVolume {
            value: 0.5,
            save: false,
            asked: 0,
        };
        let playing = |c: &mut Controller, ago: Duration| {
            start_for_ticks(c, track("a"));
            // The engine plays nothing: its position is 0.
            c.player.handle(Input::Tick {
                position: stale,
                now: SystemTime::now(),
                music_end: None,
            });
            assert_eq!(c.player.position(), stale);
            c.last_tick = Instant::now().checked_sub(ago).unwrap();
        };
        let late = TICK * 2;
        playing(&mut c, late);
        c.action(volume());
        assert_eq!(c.player.position(), Duration::ZERO, "an action");
        playing(&mut c, late);
        c.api_command(UiCommand::Play);
        assert_eq!(c.player.position(), Duration::ZERO, "a command");
        playing(&mut c, late);
        c.message(Msg::FileHeld);
        assert_eq!(c.player.position(), Duration::ZERO, "a result");
        // The engine may be in the next song already when it says how one ended.
        playing(&mut c, late);
        c.message(Msg::Audio(u64::MAX, featherplay_audio::AudioEvent::Ended));
        assert_eq!(c.player.position(), stale, "the engine's own word");

        // What pauses the song without a press tells the window where it stopped.
        let told = std::sync::Arc::new(std::sync::Mutex::new(None));
        let hears = told.clone();
        c.ui.events = Box::new(move |e| {
            if let UiEvent::Player(s) = e {
                *hears.lock().unwrap() = Some((s.playing, s.position));
            }
        });
        use featherplay_audio::AudioEvent;
        type Pause = fn(&mut Controller);
        let pauses: [(&str, Pause); 4] = [
            ("output lost", |c| {
                c.message(Msg::Audio(0, AudioEvent::DeviceLost))
            }),
            ("output switched", |c| {
                c.message(Msg::Audio(0, AudioEvent::OutputSwitched))
            }),
            ("output failed", |c| {
                c.message(Msg::Audio(0, AudioEvent::OutputFailed("x".into())))
            }),
            ("sleep timer", |c| c.sleep_action(SleepAction::Minutes(0))),
        ];
        for (what, pause) in pauses {
            playing(&mut c, late);
            pause(&mut c);
            let told = told.lock().unwrap().take();
            assert_eq!(told, Some((false, Duration::ZERO)), "{what}");
        }
    }

    fn id(s: &str) -> TrackId {
        TrackId(s.into())
    }

    pub(super) fn track(s: &str) -> Track {
        Track {
            id: id(s),
            title: format!("Title {s}"),
            artists: Vec::new(),
            album: None,
            duration: Some(Duration::from_secs(200)),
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
    fn transport_supersedes_radio_but_adding_a_song_does_not() {
        assert!(Action::Next.selects_playback());
        assert!(Action::Previous.selects_playback());
        assert!(
            Action::Queue(QueueAction::SkipTo(featherplay_core::queue::EntryId(0)))
                .selects_playback()
        );
        assert!(!Action::PlayNext(track("x")).selects_playback());
        assert!(!Action::AddToQueue(track("x")).selects_playback());
    }

    #[test]
    fn run_effects_skips_play_after_load_or_crossfade_cache_miss() {
        for miss in [
            Effect::Load {
                id: id("b"),
                start: Duration::ZERO,
            },
            Effect::Crossfade {
                id: id("b"),
                fade: Duration::from_secs(3),
            },
        ] {
            let mut ran = Vec::new();
            let mut inputs = VecDeque::new();
            run_effects(
                [
                    Effect::Pause,
                    miss.clone(),
                    Effect::Play,
                    Effect::StateChanged,
                ],
                &mut inputs,
                |effect| {
                    ran.push(effect.clone());
                    matches!(effect, Effect::Load { .. } | Effect::Crossfade { .. })
                        .then_some(Input::StreamExpired)
                },
            );
            assert_eq!(
                ran,
                [Effect::Pause, miss, Effect::StateChanged],
                "Play must be skipped after a cache miss"
            );
            assert!(matches!(inputs.pop_front(), Some(Input::StreamExpired)));
            assert!(inputs.is_empty());
        }

        // Normal load (cache hit): the following Play still runs.
        let mut ran = Vec::new();
        let mut inputs = VecDeque::new();
        run_effects(
            [
                Effect::Pause,
                Effect::Load {
                    id: id("b"),
                    start: Duration::ZERO,
                },
                Effect::Play,
            ],
            &mut inputs,
            |effect| {
                ran.push(effect);
                None
            },
        );
        assert!(ran.contains(&Effect::Play));
        assert!(inputs.is_empty());
    }

    #[test]
    fn evicted_preload_on_next_never_unpauses_old_audio() {
        let mut player = Player::new(prefs(&Settings::default()));
        let ok = |s: &str| Input::Resolved {
            id: id(s),
            result: Ok(StreamInfo {
                expires_at: SystemTime::now() + Duration::from_secs(3600),
                duration: Some(Duration::from_secs(200)),
            }),
        };
        player.handle(Input::PlayTracks {
            tracks: vec![track("a"), track("b")],
            start: 0,
            radio: false,
        });
        player.handle(ok("a"));
        player.handle(Input::AudioStarted);
        player.handle(ok("b"));

        // Drive Controller::feed's loop with "b" evicted from the stream cache.
        let mut audible = true;
        let mut resolved = Vec::new();
        let mut inputs = VecDeque::from([Input::Next]);
        while let Some(input) = inputs.pop_front() {
            let effects = player.handle(input);
            run_effects(effects, &mut inputs, |effect| match effect {
                Effect::Pause => {
                    audible = false;
                    None
                }
                Effect::Play => {
                    audible = true;
                    None
                }
                Effect::Load { id, .. } | Effect::Crossfade { id, .. } if id.0 == "b" => {
                    audible = false;
                    Some(Input::StreamExpired)
                }
                Effect::Resolve(id) => {
                    resolved.push(id.0);
                    None
                }
                _ => None,
            });
        }
        assert!(!audible, "evicted preload must not unpause the old track");
        assert_eq!(resolved, ["b"]);
        assert_eq!(player.status(), &Status::Loading);
    }

    /// A disk that takes no save is said once a run, whichever file it was.
    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn a_save_that_fails_is_said_once() {
        let home = crate::test_home("failed-saves");
        let paths = Paths::from_home(&home);
        // No folder can be made where a file is.
        std::fs::create_dir_all(paths.config.parent().unwrap()).unwrap();
        std::fs::write(&paths.config, "").unwrap();
        let mut c = offline(paths).await;
        c.tell_failed_saves();
        c.player.handle(Input::Enqueue(vec![track("a")]));
        for _ in 0..2 {
            c.save_settings();
            c.persist();
            assert!(crate::task::writes_done(Duration::from_secs(30)).await);
        }
        let said = std::iter::from_fn(|| c.rx.try_recv().ok())
            .filter(|m| matches!(m, Msg::SaveFailed))
            .count();
        assert_eq!(said, 1);
    }

    /// "Playing from" is the same after a restart, for a list its songs don't tell of.
    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn playing_from_is_kept_over_a_restart() {
        use crate::place::Place;
        use featherplay_core::model::PlaylistId;

        let home = crate::test_home("playing-from-kept");
        let paths = Paths::from_home(&home);
        let from = PlayingFrom::on_page("Late drive", Place::Playlist(PlaylistId("PL1".into())));
        let mut c = offline(paths.clone()).await;
        c.queue_action(QueueAction::PlayFrom {
            tracks: vec![track("a"), track("b")],
            start: 0,
            radio: false,
            from: from.clone(),
        });
        c.persist_now();
        let saved = || {
            let mut saves = session_file::SessionSaves::new(paths.clone());
            assert!(saves.load().is_some());
            saves.playing_from.map(PlayingFrom::from)
        };
        assert_eq!(saved().as_ref(), Some(&from));

        // A rename changes no tracks. Even the next background save must keep it.
        let mut from = from;
        from.label = "Night ride".into();
        let source = Arc::new(crate::catalog::Source::Fixtures(Arc::new(
            crate::fixtures::Fixtures::load_set(crate::fixtures::FixtureSet::Demo).unwrap(),
        )));
        c.ui.catalog.set((*source).clone());
        let rename = |id: &str| {
            Action::PlaylistChanged(
                PlaylistId(id.into()),
                Some(from.label.clone()),
                source.clone(),
            )
        };
        c.action(rename("PL2"));
        assert_eq!(c.playing_from.label, "Late drive");
        let mut radio = PlayingFrom::named("Late drive radio");
        assert!(!radio.playlist_changed(&PlaylistId("PL1".into()), Some("Night ride")));
        assert_eq!(radio.label, "Late drive radio");
        c.action(rename("VLPL1"));
        assert_eq!(c.queue_info().playing_from, from);
        assert!(crate::task::writes_done(Duration::from_secs(30)).await);
        assert_eq!(saved().as_ref(), Some(&from));

        // It stays and goes with the queue, which signing out keeps (without the ratings).
        c.session_file.set_owner(None);
        c.clear_ratings();
        c.persist_now();
        assert_eq!(saved(), Some(from.clone()));
        c.queue_action(QueueAction::PlayFrom {
            tracks: vec![track("c")],
            start: 0,
            radio: false,
            from: PlayingFrom::default(),
        });
        c.persist_now();
        assert_eq!(saved(), None);

        // A deletion changes the source alone. Check the file before any quit-time save.
        c.queue_action(QueueAction::PlayFrom {
            tracks: vec![track("a"), track("b")],
            start: 0,
            radio: false,
            from: from.clone(),
        });
        c.persist_now();
        let queue = c.player.session().queue;
        let delete =
            |id: &str| Action::PlaylistChanged(PlaylistId(id.into()), None, source.clone());
        c.action(delete("PL2"));
        assert_eq!(c.queue_info().playing_from, from);
        c.action(delete("VLPL1"));
        assert_eq!(c.queue_info().playing_from, PlayingFrom::default());
        assert!(crate::task::writes_done(Duration::from_secs(30)).await);
        assert_eq!(saved(), None);
        assert_eq!(
            featherplay_store::load_session(&paths)
                .unwrap()
                .session
                .queue,
            queue
        );
    }
}
