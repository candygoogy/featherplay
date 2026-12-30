//! Discord presence for the controller. The IPC is blocking pipe I/O, so it runs on a
//! thread of its own; the controller hands it the latest `NowPlaying`, the options and
//! the user's requests, and hears back the connection [`Status`].
//!
//! - Connecting: one attempt when the worker starts. With auto reconnect on, a lost
//!   connection is retried at once, then with backoff (5 s doubling to 5 min), but only
//!   while there's something to show: paused or idle, nothing wakes the thread but the
//!   pause timeout. "Connect" and opening Settings try again at once.
//! - The activity: see `discord::card`. A paused track stays up, without its time, until
//!   the pause timeout (if on) clears it; one that was never shown waits for play.
//! - The pace: Discord takes `LIMIT` updates in `LIMIT_TIME` and answers late, or not at all,
//!   past that. After a quiet time a song goes out at once, else once it has stayed a second
//!   or two, so skipping through songs sends the first and the last. The last update of the
//!   limit is kept for a pause, the Play after one, or a gap in the singing.
//! - An activity without an answer is sent again on the same connection after `ANSWER_REST`,
//!   sooner to take a line away.
//!   Only `TRIES` in a row without one end the connection.
//! - A clear never waits: past the limit, or without an answer, the connection is closed,
//!   which takes the activity off the profile.
//! - "Clear activity" hides the track until the next one starts or playback resumes.
//! - Quitting clears the activity. The client ID (a user's custom app ID, or the compiled-in
//!   `DISCORD_CLIENT_ID`) is never logged.
//!
//! The decisions take the time as an argument and the connection behind [`Connect`], so
//! the tests drive them with a fake Discord and a fake clock.

mod lyrics;
pub use lyrics::TimedLyrics;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use featherplay_integrations::discord::{
    Card, CoverCheck, SendError, add_lyric, art_url, card, check_external_asset, fallback_art,
    is_private_art,
};
use featherplay_integrations::{Discord, NowPlaying};
use featherplay_store::{DiscordOptions, Settings};

/// The first wait before connecting again; it doubles after each failure.
const FIRST_RETRY: Duration = Duration::from_secs(5);
/// The longest wait between two attempts.
const MAX_RETRY: Duration = Duration::from_secs(300);
/// Use the Gateway's game status limit for all RPC activity writes, too.
/// https://docs.discord.com/developers/events/gateway-events#activity-object
const LIMIT: usize = 5;
const LIMIT_TIME: Duration = Duration::from_secs(20);
/// Keep room for a song change or a pause, even during a long fast verse.
const LYRIC_LIMIT: usize = LIMIT - 1;
const LYRIC_GAP: Duration =
    Duration::from_millis((LIMIT_TIME.as_millis() as u64).div_ceil(LYRIC_LIMIT as u64));
/// A line that began longer ago than `LINE_FRESH`, or a breath between two lines, waits for
/// what follows within `LINE_HOLD`. Sent halfway, it would stand there late for a whole
/// `LYRIC_GAP`.
const LINE_FRESH: Duration = Duration::from_millis(750);
const LINE_HOLD: Duration = Duration::from_secs(2);
/// A pause this long may use the last update, so no line stands in it for more than a
/// `LYRIC_GAP`.
const LONG_PAUSE: Duration =
    Duration::from_millis((LYRIC_GAP.as_millis() + LINE_HOLD.as_millis()) as u64);
/// How long a change rests before it's sent when another went out within `LIMIT_TIME`; twice
/// that when two did.
const REST: Duration = Duration::from_secs(1);
/// The usual wait after an activity without an answer.
const ANSWER_REST: Duration = Duration::from_secs(10);
const TRIES: u32 = 3;
/// How long quitting waits for the activity to be cleared.
const QUIT_WAIT: Duration = Duration::from_secs(1);
/// How far the progress bar may drift before it's sent again. Absorbs the jitter of
/// reading the position, so only a seek moves it.
const BAR_SLACK_MS: i64 = 1000;
/// Wait before one quiet second check when Discord's picture server answer is inconclusive.
const COVER_RETRY_WAIT: Duration = Duration::from_secs(10);
/// Bounded per-session cache of checked canonical cover URLs.
const COVER_CACHE_LIMIT: usize = 128;

/// The connection to Discord, for the Settings page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Presence is off in the settings.
    Off,
    /// This build has no Discord client ID.
    Unavailable,
    Connecting,
    Connected,
    /// Discord isn't running, or the connection was lost.
    NotConnected,
}

/// Whether the saved `DiscordOptions` currently has a valid custom app ID, so callers of
/// `off_status()` without `&DiscordOptions` reflect availability on builds with no
/// compiled-in ID. Never stores or logs the ID itself.
static HAS_CUSTOM_APP_ID: AtomicBool = AtomicBool::new(false);

/// The compiled-in Discord client ID, if this build has one.
fn client_id() -> Option<&'static str> {
    option_env!("DISCORD_CLIENT_ID").filter(|id| !id.is_empty())
}

/// The Discord application ID to connect with: the user's valid custom app ID when set,
/// otherwise the compiled-in `DISCORD_CLIENT_ID`. Never logged.
pub(crate) fn effective_client_id(options: &DiscordOptions) -> Option<String> {
    effective_client_id_with(options, client_id())
}

fn effective_client_id_with(options: &DiscordOptions, builtin: Option<&str>) -> Option<String> {
    if let Some(custom) = options.valid_custom_app_id() {
        return Some(custom.to_owned());
    }
    builtin.filter(|id| !id.is_empty()).map(str::to_owned)
}

/// Records whether `options` provides a valid custom app ID for `off_status()`.
pub(crate) fn note_options(options: &DiscordOptions) {
    HAS_CUSTOM_APP_ID.store(options.valid_custom_app_id().is_some(), Ordering::Relaxed);
}

/// What the Settings page shows while presence is off, given `options`.
pub(crate) fn off_status_for(options: &DiscordOptions) -> Status {
    off_status_for_with(options, client_id())
}

fn off_status_for_with(options: &DiscordOptions, builtin: Option<&str>) -> Status {
    if effective_client_id_with(options, builtin).is_some() {
        Status::Off
    } else {
        Status::Unavailable
    }
}

/// What the Settings page shows while presence is off.
pub(crate) fn off_status() -> Status {
    if client_id().is_some() || HAS_CUSTOM_APP_ID.load(Ordering::Relaxed) {
        Status::Off
    } else {
        Status::Unavailable
    }
}

enum Msg {
    Show(NowPlaying),
    Lyric(Option<Arc<TimedLyrics>>),
    /// `Show` for a song without its sound yet: another follows when it starts.
    Loading(NowPlaying),
    Options(DiscordOptions),
    /// Off-pipe-thread result of checking Discord's public picture server for a cover.
    CoverChecked {
        ticket: u64,
        cover: String,
        mp_path: String,
        attempt: u8,
        outcome: CoverCheck,
    },
    /// A song that isn't to be named plays: nothing to show.
    Unsaid,
    /// "Clear activity".
    Clear,
    /// "Connect": try now, whatever the backoff says.
    Connect,
    /// Settings opened: check the connection, or try once if auto reconnect is on.
    Check,
    Quit,
}

pub(crate) struct Presence {
    tx: Arc<Sender<(Msg, Instant, SystemTime)>>,
    thread: Option<JoinHandle<()>>,
}

impl Presence {
    /// `None`, with the reason logged, when neither a custom app ID nor a compiled-in client
    /// ID is configured, or Discord is off in the settings. `on_status` hears every change
    /// of the connection; it must not block.
    pub fn new(
        settings: &Settings,
        on_status: impl Fn(Status) + Send + 'static,
    ) -> Option<Presence> {
        let Some(id) = effective_client_id(&settings.discord_options) else {
            log!("Discord off: no client ID configured");
            return None;
        };
        if !settings.discord {
            log!("Discord off: disabled in the settings");
            return None;
        }
        let options = settings.discord_options.clone();
        let (tx, rx) = mpsc::channel();
        let tx = Arc::new(tx);
        let self_tx = Arc::downgrade(&tx);
        let rt = tokio::runtime::Handle::try_current().ok();
        let thread = std::thread::Builder::new()
            .name("featherplay-discord".into())
            .spawn(move || {
                Worker::new(
                    Ipc {
                        client_id: id.clone(),
                        rt,
                    },
                    id,
                    client_id(),
                    options,
                    Box::new(on_status),
                    self_tx,
                )
                .run(rx)
            });
        match thread {
            Ok(h) => Some(Presence {
                tx,
                thread: Some(h),
            }),
            Err(e) => {
                log!("Discord off: thread: {e}");
                None
            }
        }
    }

    fn post(&self, msg: Msg) {
        let _ = self.tx.send((msg, Instant::now(), SystemTime::now()));
    }

    /// `loading`: the sound is still to start, and then this is called again. Never blocks.
    pub fn show(&self, np: &NowPlaying, loading: bool) {
        let np = np.clone();
        self.post(if loading {
            Msg::Loading(np)
        } else {
            Msg::Show(np)
        });
    }

    pub fn lyric(&self, line: Option<Arc<TimedLyrics>>) {
        self.post(Msg::Lyric(line));
    }

    pub fn set_options(&self, options: &DiscordOptions) {
        self.post(Msg::Options(options.clone()));
    }

    pub fn unsaid(&self) {
        self.post(Msg::Unsaid);
    }

    pub fn clear(&self) {
        self.post(Msg::Clear);
    }

    pub fn connect(&self) {
        self.post(Msg::Connect);
    }

    pub fn check(&self) {
        self.post(Msg::Check);
    }

    /// Clears the activity, waiting at most a second for Discord.
    pub fn quit(mut self) {
        self.post(Msg::Quit);
        let Some(h) = self.thread.take() else { return };
        let deadline = Instant::now() + QUIT_WAIT;
        while !h.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        if h.is_finished() {
            let _ = h.join();
        } else {
            log!("Discord didn't answer in time; not waiting");
        }
    }
}

/// An open connection.
trait Link {
    fn set(&mut self, card: &Card) -> Result<Option<String>, SendError>;
    fn clear(&mut self) -> Result<(), SendError>;
}

impl Link for Discord {
    fn set(&mut self, card: &Card) -> Result<Option<String>, SendError> {
        Discord::set(self, card)
    }
    fn clear(&mut self) -> Result<(), SendError> {
        Discord::clear(self)
    }
}

/// Opens connections: Discord's pipe, or a fake in the tests.
trait Connect {
    type Link: Link;
    fn connect(&mut self) -> Option<Self::Link>;
    fn set_client_id(&mut self, id: String);
    /// Checks a validated `external/...` media proxy path off the pipe thread. Dropping
    /// the returned sender cancels the check. `None` when no check was started.
    fn check_cover(
        &self,
        path: String,
        on_done: Box<dyn FnOnce(CoverCheck) + Send>,
    ) -> Option<tokio::sync::oneshot::Sender<()>>;
}

struct Ipc {
    client_id: String,
    rt: Option<tokio::runtime::Handle>,
}

impl Connect for Ipc {
    type Link = Discord;
    fn connect(&mut self) -> Option<Discord> {
        Discord::connect(&self.client_id)
    }
    fn set_client_id(&mut self, id: String) {
        self.client_id = id;
    }
    fn check_cover(
        &self,
        path: String,
        on_done: Box<dyn FnOnce(CoverCheck) + Send>,
    ) -> Option<tokio::sync::oneshot::Sender<()>> {
        let rt = self.rt.as_ref()?;
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
        rt.spawn(async move {
            tokio::select! {
                _ = cancel_rx => {}
                outcome = check_external_asset(&path) => on_done(outcome),
            }
        });
        Some(cancel_tx)
    }
}

/// The same activity: every field matches, and the times are within `BAR_SLACK_MS`.
fn same(a: &Card, b: &Card) -> bool {
    let near = |x: Option<i64>, y: Option<i64>| match (x, y) {
        (None, None) => true,
        (Some(x), Some(y)) => (x - y).abs() <= BAR_SLACK_MS,
        _ => false,
    };
    let untimed = |c: &Card| Card {
        start: None,
        end: None,
        ..c.clone()
    };
    near(a.start, b.start) && near(a.end, b.end) && untimed(a) == untimed(b)
}

#[derive(Clone, PartialEq)]
struct SongClock {
    track_id: Option<String>,
    playing: bool,
    sampled: Instant,
    position: Duration,
    speed: f32,
}

impl SongClock {
    fn position_at(&self, at: Instant) -> Duration {
        if !self.playing {
            return self.position;
        }
        let elapsed = at.saturating_duration_since(self.sampled);
        let speed = if self.speed.is_finite() && self.speed > 0.0 {
            self.speed
        } else {
            1.0
        };
        self.position + elapsed.mul_f32(speed)
    }
}

fn same_clock(a: Option<&SongClock>, b: Option<&SongClock>, at: Instant) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.track_id == b.track_id
                && a.playing == b.playing
                && a.position_at(at).abs_diff(b.position_at(at))
                    <= Duration::from_millis(BAR_SLACK_MS as u64)
        }
        _ => false,
    }
}

// A newly enabled worker can overlap one still clearing its activity.
// Only Discord threads take this lock. The clock of a fake never advances during I/O.
static ACTIVITY: LazyLock<Arc<Mutex<Budget>>> = LazyLock::new(|| {
    Arc::new(Mutex::new(Budget {
        live: true,
        ..Default::default()
    }))
});

#[derive(Default)]
struct Budget {
    sent: VecDeque<Instant>,
    live: bool,
}

impl Budget {
    fn recent(&mut self, now: Instant) -> usize {
        while self.sent.front().is_some_and(|t| now >= *t + LIMIT_TIME) {
            self.sent.pop_front();
        }
        self.sent.len()
    }

    fn slot(&mut self, most: usize, now: Instant) -> Instant {
        self.recent(now)
            .checked_sub(most)
            .map_or(now, |i| self.sent[i] + LIMIT_TIME)
    }

    // Every SET_ACTIVITY, including a failed send or a clear, comes through here.
    // Charge at completion so time inside a blocked write never shortens the window.
    fn send(
        &mut self,
        now: Instant,
        most: usize,
        link: &mut impl Link,
        card: Option<&Card>,
    ) -> Result<Result<Option<String>, SendError>, Instant> {
        // Re-read the clock under the lock if another worker held it during a slow clear.
        let now = if self.live { Instant::now() } else { now };
        let due = self.slot(most, now);
        if due > now {
            return Err(due);
        }
        let result = match card {
            Some(c) => link.set(c),
            None => link.clear().map(|()| None),
        };
        self.sent
            .push_back(if self.live { Instant::now() } else { now });
        Ok(result)
    }
}

/// When what the profile should show may be sent.
#[derive(Default)]
struct Pace {
    budget: Arc<Mutex<Budget>>,
    /// What the profile should show, its playback clock, and since when.
    asked: Option<(Option<Card>, Option<SongClock>, Instant)>,
}

impl Pace {
    fn budget(&self) -> std::sync::MutexGuard<'_, Budget> {
        self.budget.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn recent(&self, now: Instant) -> usize {
        self.budget().recent(now)
    }

    fn lyric_slot(&self, now: Instant) -> Instant {
        let slot = self.budget().slot(LYRIC_LIMIT, now);
        slot.max(self.spaced(now))
    }

    /// `now`, or a `LYRIC_GAP` after the last update.
    fn spaced(&self, now: Instant) -> Instant {
        let last = self.budget().sent.back().copied();
        last.map_or(now, |last| now.max(last + LYRIC_GAP))
    }

    /// When `want` may go out, if it's one of at most `most` updates in `LIMIT_TIME`.
    #[allow(clippy::too_many_arguments)]
    fn ready(
        &mut self,
        want: &Option<Card>,
        clock: Option<&SongClock>,
        track_clock: bool,
        rests: bool,
        loading: bool,
        most: usize,
        now: Instant,
    ) -> Instant {
        let since = match &self.asked {
            Some((asked, asked_clock, since))
                if same_shown(asked, want)
                    && (!track_clock || same_clock(asked_clock.as_ref(), clock, now)) =>
            {
                *since
            }
            _ => {
                self.asked = Some((want.clone(), clock.cloned(), now));
                now
            }
        };
        let recent = self.recent(now);
        let rested = since
            + match recent {
                _ if !rests => Duration::ZERO,
                0 if !loading => Duration::ZERO,
                0 | 1 => REST,
                _ => REST * 2,
            };
        rested.max(self.budget().slot(most, now))
    }
}

fn same_shown(a: &Option<Card>, b: &Option<Card>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => same(a, b),
        (a, b) => a.is_none() && b.is_none(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CoverOutcome {
    /// Confirmed reachable as an image (or left in place after an inconclusive retry).
    Good,
    /// Definite failure (4xx other than 429, or 2xx non-image).
    Bad,
}

#[derive(Default)]
struct CoverCache {
    entries: VecDeque<(String, CoverOutcome)>,
}

impl CoverCache {
    fn get(&self, url: &str) -> Option<CoverOutcome> {
        self.entries
            .iter()
            .rev()
            .find(|(k, _)| k == url)
            .map(|(_, v)| *v)
    }

    fn insert(&mut self, url: String, outcome: CoverOutcome) {
        if let Some(pos) = self.entries.iter().position(|(k, _)| k == &url) {
            self.entries.remove(pos);
        } else if self.entries.len() >= COVER_CACHE_LIMIT {
            self.entries.pop_front();
        }
        self.entries.push_back((url, outcome));
    }
}

struct CoverRetry {
    ticket: u64,
    cover: String,
    mp_path: String,
    at: Instant,
}

/// An activity (or a clear) Discord gave no answer to: it may show it yet.
struct Unanswered {
    sent: Option<Card>,
    song: Option<Card>,
    clock: Option<SongClock>,
    lyric: bool,
    /// When to send again.
    until: Instant,
}

struct Worker<C: Connect> {
    connector: C,
    /// Active effective Discord client ID. Never logged.
    client_id: String,
    /// Compiled-in fallback client ID (`None` in builds without `DISCORD_CLIENT_ID`).
    builtin_id: Option<&'static str>,
    options: DiscordOptions,
    on_status: Box<dyn Fn(Status) + Send>,
    self_tx: Weak<Sender<(Msg, Instant, SystemTime)>>,
    status: Option<Status>,
    link: Option<C::Link>,
    /// The latest state, and when it arrived (its position was read then).
    latest: Option<(NowPlaying, SystemTime)>,
    /// The latest state is a `Msg::Loading`, before the song's sound.
    loading: bool,
    /// The latest state is a `Msg::Loading` in the middle of a song: its line stays.
    stalled: bool,
    /// Remembered per-session cover outcomes (bounded).
    covers: CoverCache,
    /// Active off-pipe-thread cover check cancellation handle and metadata.
    check_gen: u64,
    checking_cover: Option<String>,
    pending_check: Option<tokio::sync::oneshot::Sender<()>>,
    cover_retry: Option<CoverRetry>,
    paused_since: Option<Instant>,
    /// What the profile shows now.
    shown: Option<Card>,
    /// The same card before adding a lyric. Fast lines never restart the song's debounce.
    shown_song: Option<Card>,
    /// Playback position the shown activity (or lyric) was sent for.
    shown_clock: Option<SongClock>,
    /// A refused cover's replacement waiting only for the next open slot (no extra debounce).
    cover_fallback: bool,
    lyric: Option<Arc<TimedLyrics>>,
    sampled: Option<Instant>,
    shown_lyric: bool,
    /// `shown` is a song playing.
    shown_playing: bool,
    pace: Pace,
    /// When to send what the pace, or an answer that didn't come, holds back.
    due: Option<Instant>,
    unanswered: Option<Unanswered>,
    /// How many in a row had no answer.
    silent: u32,
    /// The last rejected activity. Suppress duplicates without treating it as visible.
    refused: Option<Card>,
    /// "Clear activity": hidden until the next track or a resume.
    hidden: bool,
    /// No automatic attempt before this.
    retry_at: Option<Instant>,
    /// The wait after the next failed attempt.
    backoff: Duration,
}

impl<C: Connect> Worker<C> {
    fn new(
        connector: C,
        client_id: String,
        builtin_id: Option<&'static str>,
        options: DiscordOptions,
        on_status: Box<dyn Fn(Status) + Send>,
        self_tx: Weak<Sender<(Msg, Instant, SystemTime)>>,
    ) -> Worker<C> {
        Worker {
            connector,
            client_id,
            builtin_id,
            options,
            on_status,
            self_tx,
            status: None,
            link: None,
            latest: None,
            loading: false,
            stalled: false,
            covers: CoverCache::default(),
            check_gen: 0,
            checking_cover: None,
            pending_check: None,
            cover_retry: None,
            paused_since: None,
            shown: None,
            shown_song: None,
            shown_clock: None,
            cover_fallback: false,
            lyric: None,
            sampled: None,
            shown_lyric: false,
            shown_playing: false,
            pace: Pace::default(),
            due: None,
            unanswered: None,
            silent: 0,
            refused: None,
            hidden: false,
            retry_at: None,
            backoff: FIRST_RETRY,
        }
    }

    fn run(mut self, rx: Receiver<(Msg, Instant, SystemTime)>) {
        self.pace.budget = ACTIVITY.clone();
        // Once at the start, so Settings can say whether Discord is there.
        self.attempt(Instant::now());
        loop {
            let msg = match self.deadline(Instant::now()) {
                Some(at) => rx.recv_timeout(at.saturating_duration_since(Instant::now())),
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match msg {
                Ok((Msg::Quit, ..)) | Err(RecvTimeoutError::Disconnected) => break,
                Ok((msg, sampled, wall)) => self.handle(msg, sampled, wall),
                Err(RecvTimeoutError::Timeout) => {}
            }
            // A blocked write can outlast several skips or a pause. Catch up
            // before sampling a line, keeping the original playhead timestamp.
            for (msg, sampled, wall) in rx.try_iter().take(64) {
                if matches!(msg, Msg::Quit) {
                    self.finish(Instant::now());
                    return;
                }
                self.handle(msg, sampled, wall);
            }
            self.sync(Instant::now());
        }
        self.finish(Instant::now());
    }

    fn report(&mut self, status: Status) {
        if self.status != Some(status) {
            self.status = Some(status);
            (self.on_status)(status);
        }
    }

    fn handle(&mut self, msg: Msg, now: Instant, wall: SystemTime) {
        if let Msg::Show(np) | Msg::Loading(np) = &msg {
            let waits = matches!(msg, Msg::Loading(_));
            let was = self.latest.as_ref().map(|(was, _)| was);
            self.stalled = waits
                && !self.loading
                && was.is_some_and(|was| was.playing && was.track_id == np.track_id);
            self.loading = waits && !self.stalled;
        }
        match msg {
            Msg::Show(np) | Msg::Loading(np) => {
                let was = self.latest.as_ref().map(|(np, _)| np);
                let new_track = was.is_none_or(|w| w.track_id != np.track_id);
                let canonical = |t: &NowPlaying| t.art_url.as_deref().and_then(art_url);
                let art_changed = was.is_some_and(|w| canonical(w) != canonical(&np));
                let resumed = np.playing && was.is_some_and(|w| !w.playing);
                if new_track || art_changed {
                    self.refused = None;
                    self.cover_fallback = false;
                    self.cancel_cover_check();
                } else if !np.playing {
                    // Only retry an inconclusive check while the same song keeps playing.
                    self.cover_retry = None;
                    if self.pending_check.is_none() {
                        self.checking_cover = None;
                    }
                }
                self.sampled = Some(now);
                if new_track {
                    self.lyric = None;
                }
                if new_track || resumed {
                    self.hidden = false;
                }
                self.paused_since = match (np.playing, self.paused_since) {
                    (true, _) => None,
                    (false, Some(t)) => Some(t),
                    (false, None) => Some(now),
                };
                self.latest = Some((np, wall));
            }
            Msg::CoverChecked {
                ticket,
                cover,
                mp_path,
                attempt,
                outcome,
            } => {
                if ticket != self.check_gen {
                    return;
                }
                self.pending_check = None;
                self.checking_cover = None;
                match outcome {
                    CoverCheck::Ok => {
                        self.covers.insert(cover, CoverOutcome::Good);
                    }
                    CoverCheck::Failed => {
                        self.covers.insert(cover, CoverOutcome::Bad);
                        let has_fallback = self
                            .latest
                            .as_ref()
                            .and_then(|(np, _)| self.cover_for(np))
                            .is_some();
                        if has_fallback {
                            log!("Discord: cover check failed, trying the video thumbnail once");
                        } else {
                            log!("Discord: cover check failed, sending without cover");
                        }
                    }
                    CoverCheck::Uncertain => {
                        let same_playing = self.latest.as_ref().is_some_and(|(np, _)| np.playing)
                            && self.shown.as_ref().and_then(|c| c.image.as_deref())
                                == Some(cover.as_str());
                        if attempt == 0 && same_playing {
                            log!("Discord: cover check inconclusive, checking once more in 10s");
                            self.cover_retry = Some(CoverRetry {
                                ticket,
                                cover,
                                mp_path,
                                at: now + COVER_RETRY_WAIT,
                            });
                        } else if attempt > 0 {
                            log!("Discord: cover check still inconclusive, keeping current cover");
                            self.covers.insert(cover, CoverOutcome::Good);
                        }
                    }
                }
            }
            Msg::Lyric(None) => self.lyric = None,
            Msg::Lyric(Some(sheet)) => {
                if self.options.live_lyrics
                    && self
                        .latest
                        .as_ref()
                        .is_some_and(|(np, _)| Some(&sheet.track_id) == np.track_id.as_ref())
                {
                    self.lyric = Some(sheet);
                }
            }
            Msg::Options(o) => {
                if !o.live_lyrics || o.romanize_lyrics != self.options.romanize_lyrics {
                    self.lyric = None;
                }
                if o.auto_reconnect && !self.options.auto_reconnect {
                    self.retry_at = None;
                    self.backoff = FIRST_RETRY;
                }
                let next_id = effective_client_id_with(&o, self.builtin_id);
                self.options = o;
                if let Some(new_id) = next_id
                    && new_id != self.client_id
                {
                    log!("Discord: app ID changed, reconnecting");
                    self.finish(now);
                    self.shown_song = self.shown.take();
                    self.shown_clock = None;
                    self.shown_lyric = false;
                    self.cover_fallback = false;
                    if let Some(sheet) = &self.lyric {
                        sheet.acknowledge(0);
                    }
                    self.link = None;
                    self.unanswered = None;
                    self.refused = None;
                    self.cancel_cover_check();
                    self.retry_at = None;
                    self.backoff = FIRST_RETRY;
                    self.client_id = new_id.clone();
                    self.connector.set_client_id(new_id);
                    self.attempt(now);
                }
            }
            Msg::Unsaid => {
                self.cancel_cover_check();
                self.cover_fallback = false;
                self.lyric = None;
                self.latest = None;
                self.paused_since = None;
            }
            Msg::Clear => {
                log!("Discord: activity cleared by the user");
                self.cancel_cover_check();
                self.cover_fallback = false;
                self.hidden = true;
                if let Some(lyrics) = &self.lyric {
                    lyrics.acknowledge(0);
                }
            }
            Msg::Connect => {
                if self.link.is_none() {
                    self.backoff = FIRST_RETRY;
                    self.attempt(now);
                }
            }
            Msg::Check => {
                if self.shown_lyric {
                    // Verification must never replay a line from before a seek.
                    return;
                }
                if self.link.is_some() {
                    self.verify(now);
                } else if self.options.auto_reconnect {
                    self.backoff = FIRST_RETRY;
                    self.attempt(now);
                }
            }
            Msg::Quit => {}
        }
    }

    /// One connection attempt; a failure sets the next automatic one.
    fn attempt(&mut self, now: Instant) {
        self.report(Status::Connecting);
        match self.connector.connect() {
            Some(link) => {
                log!("Discord: connected");
                self.link = Some(link);
                self.retry_at = None;
                self.backoff = FIRST_RETRY;
                self.report(Status::Connected);
            }
            None => {
                self.retry_at = Some(now + self.backoff);
                if self.options.auto_reconnect {
                    log!(
                        "Discord: not running, trying again in {}s while music plays",
                        self.backoff.as_secs()
                    );
                } else {
                    log!("Discord: not running");
                }
                self.backoff = (self.backoff * 2).min(MAX_RETRY);
                self.report(Status::NotConnected);
            }
        }
    }

    /// The connection is gone; Discord drops the activity with it.
    fn lose(&mut self, why: &str) {
        log!("Discord: {why}");
        self.cancel_cover_check();
        self.link = None;
        self.shown = None;
        self.shown_song = None;
        self.shown_clock = None;
        self.shown_lyric = false;
        if let Some(lyrics) = &self.lyric {
            lyrics.acknowledge(0);
        }
        self.unanswered = None;
        // The first attempt after a loss is immediate: Discord may be back already.
        self.retry_at = None;
        self.backoff = FIRST_RETRY;
        self.report(Status::NotConnected);
    }

    /// Settings opened: sends what's shown again (or a clear), so a Discord that quit
    /// while nothing was sent is noticed. Not with the pace holding something back: Discord
    /// was there a moment ago.
    fn verify(&mut self, now: Instant) {
        if self.due.is_some() || self.pace.recent(now) >= LIMIT - 1 {
            return;
        }
        let Some(link) = &mut self.link else { return };
        let Ok(sent) = self
            .pace
            .budget()
            .send(now, LIMIT - 1, link, self.shown.as_ref())
        else {
            return;
        };
        match sent {
            Err(SendError::Gone(e)) => {
                self.lose(&format!("connection lost ({e})"));
                if self.options.auto_reconnect {
                    self.attempt(now);
                }
            }
            Err(SendError::NoAnswer) => self.no_answer(
                self.shown.clone(),
                self.shown_song.clone().or_else(|| self.shown.clone()),
                self.shown_clock.clone(),
                self.shown_lyric,
                now,
            ),
            _ => self.silent = 0,
        }
    }

    fn cancel_cover_check(&mut self) {
        self.check_gen = self.check_gen.wrapping_add(1);
        self.pending_check = None;
        self.checking_cover = None;
        self.cover_retry = None;
    }

    fn start_cover_check(&mut self, cover: String, mp_path: String, attempt: u8) {
        if self.covers.get(&cover).is_some() {
            return;
        }
        if attempt == 0
            && (self.checking_cover.as_deref() == Some(cover.as_str())
                || self.cover_retry.as_ref().is_some_and(|r| r.cover == cover))
        {
            return;
        }
        self.check_gen = self.check_gen.wrapping_add(1);
        let ticket = self.check_gen;
        self.cover_retry = None;
        self.checking_cover = Some(cover.clone());
        let weak_tx = self.self_tx.clone();
        let cover_cb = cover;
        let path_cb = mp_path.clone();
        self.pending_check = self.connector.check_cover(
            mp_path,
            Box::new(move |outcome| {
                if let Some(tx) = weak_tx.upgrade() {
                    let _ = tx.send((
                        Msg::CoverChecked {
                            ticket,
                            cover: cover_cb,
                            mp_path: path_cb,
                            attempt,
                            outcome,
                        },
                        Instant::now(),
                        SystemTime::now(),
                    ));
                }
            }),
        );
        if self.pending_check.is_none() {
            self.checking_cover = None;
        }
    }

    fn cover_for(&self, np: &NowPlaying) -> Option<String> {
        if np.art_url.as_deref().is_some_and(is_private_art) {
            return None;
        }
        if let Some(primary) = np.art_url.as_deref().and_then(art_url)
            && self.covers.get(&primary) != Some(CoverOutcome::Bad)
        {
            return Some(primary);
        }
        fallback_art(np.track_id.as_deref())
            .filter(|url| self.covers.get(url) != Some(CoverOutcome::Bad))
    }

    /// Discord took `sent` and didn't answer. Connecting again would take the song off the
    /// profile and not get past its limit, so it's sent again later; a Discord that never
    /// answers is left alone for longer and longer.
    fn no_answer(
        &mut self,
        sent: Option<Card>,
        song: Option<Card>,
        clock: Option<SongClock>,
        lyric: bool,
        now: Instant,
    ) {
        self.silent += 1;
        if sent.is_none() {
            self.lose("no answer to the clear, connection closed");
            if self.silent >= 2 {
                let wait = LIMIT_TIME * 2_u32.saturating_pow((self.silent - 2).min(8));
                self.retry_at = Some(now + wait.min(MAX_RETRY));
                self.backoff = (wait * 2).min(MAX_RETRY);
            }
        } else if self.silent < TRIES {
            // Give a missed return to the ordinary card one early retry.
            let wait = if self.silent == 1 && self.shown_lyric && !lyric {
                REST
            } else {
                ANSWER_REST
            };
            log!("Discord: no answer, retry in {}s", wait.as_secs());
            self.unanswered = Some(Unanswered {
                sent,
                song,
                clock,
                lyric,
                until: now + wait,
            });
        } else {
            self.lose("no answer again, connection closed");
            let wait = LIMIT_TIME * 2_u32.saturating_pow((self.silent - TRIES).min(8));
            self.retry_at = Some(now + wait.min(MAX_RETRY));
            self.backoff = (wait * 2).min(MAX_RETRY);
        }
    }

    fn current_clock(&self) -> Option<SongClock> {
        let ((np, _), sampled) = (self.latest.as_ref()?, self.sampled?);
        Some(SongClock {
            track_id: np.track_id.clone(),
            playing: np.playing,
            sampled,
            position: np.position,
            speed: np.speed,
        })
    }

    /// What the profile should show now, if anything.
    fn wanted(&self, now: Instant) -> Option<Card> {
        let (np, read_at) = self.latest.as_ref().filter(|_| self.wants_card(now))?;
        let mut wanted = card(np, *read_at, &self.options);
        wanted.image = self.cover_for(np);
        Some(wanted)
    }

    /// Whether the profile should show something now (`wanted`, without making the card).
    fn wants_card(&self, now: Instant) -> bool {
        let Some((np, _)) = &self.latest else {
            return false;
        };
        if self.hidden {
            return false;
        }
        if !np.playing {
            // A paused track stays until the timeout; one never shown waits for play.
            if self.shown.is_none() {
                return false;
            }
            if let (Some(since), Some(after)) = (self.paused_since, self.options.clear_after())
                && now >= since + after
            {
                return false;
            }
        }
        true
    }

    /// When the loop must wake up without a message: to clear a paused track, to send what
    /// was held back, or to retry connecting while there's something to show.
    fn deadline(&self, now: Instant) -> Option<Instant> {
        let paused = self.latest.as_ref().is_some_and(|(np, _)| !np.playing);
        let clear = match (paused, &self.shown, self.paused_since) {
            // One without an answer is sent again when `due`.
            (true, Some(_), Some(since)) if self.unanswered.is_none() => {
                self.options.clear_after().map(|a| since + a)
            }
            _ => None,
        };
        let retry = self
            .retry_at
            .filter(|_| self.link.is_none() && self.options.auto_reconnect)
            .filter(|_| self.wants_card(now));
        let cover_retry = self.cover_retry.as_ref().map(|r| r.at);
        [clear, self.due, retry, cover_retry]
            .into_iter()
            .flatten()
            .min()
    }

    fn cue(&self, now: Instant) -> Option<(usize, Option<Instant>)> {
        let (np, _) = self.latest.as_ref()?;
        if self.hidden || self.loading || !np.playing {
            return None;
        }
        let since = self.sampled?;
        let at = if self.stalled { since } else { now };
        let offset = self.options.lyric_offset_ms;
        let lead = if self.stalled {
            Duration::ZERO
        } else {
            lyrics::LEAD
        };
        let (index, next) = self.lyric.as_ref()?.sample(np, since, offset, lead, at);
        Some((index, next.filter(|_| !self.stalled)))
    }

    /// When to send instead, if the current line is too far gone to be worth an update.
    fn better_line(&self, now: Instant) -> Option<Instant> {
        let sheet = self.lyric.as_ref()?;
        let (index, _) = self.cue(now)?;
        let ((np, _), since) = (self.latest.as_ref()?, self.sampled?);
        let offset = self.options.lyric_offset_ms;
        let next = sheet
            .next_worth(np, since, offset, now, LONG_PAUSE, true)
            .filter(|at| !self.stalled && *at <= now + LINE_HOLD)?;
        let fresh = sheet.line(index).is_some() && sheet.began(np, since, offset, now, LINE_FRESH);
        (!fresh).then_some(next)
    }

    fn next_line(&mut self, slot: Instant, index: usize) {
        let Some(sheet) = &self.lyric else { return };
        sheet.acknowledge(index);
        if let Some((then, next)) = self.cue(slot) {
            self.due = if then != index && sheet.line(index) != sheet.line(then) {
                Some(self.better_line(slot).unwrap_or(slot))
            } else {
                next
            };
        }
    }

    fn line_may_show(&self) -> bool {
        self.shown_lyric || self.unanswered.as_ref().is_some_and(|u| u.lyric)
    }

    /// Brings the profile in line with the latest state. A connection lost on the way is
    /// tried again at once, once.
    fn sync(&mut self, now: Instant) {
        if let Some(retry) = self.cover_retry.take() {
            if now >= retry.at {
                if retry.ticket == self.check_gen
                    && self.latest.as_ref().is_some_and(|(np, _)| np.playing)
                {
                    self.start_cover_check(retry.cover, retry.mp_path, 1);
                }
            } else {
                self.cover_retry = Some(retry);
            }
        }
        let retrying = self.retry_at.is_some();
        let delay = self.backoff;
        if self.sync_once(now) && (retrying || self.sync_once(now)) {
            // Discord can answer the handshake but never answer SET_ACTIVITY.
            // After a second lost pipe, keep a retry scheduled even without a seek.
            self.retry_at = Some(now + delay);
            self.backoff = (delay * 2).min(MAX_RETRY);
        }
        // Even while a new sheet or cover waits, wake in time to take the line away.
        if self.line_may_show()
            && !self.stalled
            && let (Some(sheet), Some((np, _)), Some(since)) =
                (&self.lyric, &self.latest, self.sampled)
            && np.playing
        {
            let offset = self.options.lyric_offset_ms;
            let mut quiet = sheet.next_worth(np, since, offset, now, LONG_PAUSE, false);
            if self.unanswered.is_none() {
                quiet = quiet.map(|at| self.pace.spaced(at));
            }
            self.due = self.due.into_iter().chain(quiet).min();
        }
    }

    /// `true` when the connection was lost and another try makes sense.
    fn sync_once(&mut self, now: Instant) -> bool {
        self.due = None;
        let mut want = self.wanted(now);
        let want_clock = want.is_some().then(|| self.current_clock()).flatten();
        let clock_at = if self.stalled {
            self.sampled.unwrap_or(now)
        } else {
            now
        };
        let playing = self.latest.as_ref().is_some_and(|(np, _)| np.playing);
        let pauses = !playing && self.shown_playing && self.shown.is_some();
        let resumes = playing && !self.shown_playing && self.shown.is_some();
        let cue = self.cue(now);
        let (base_card, base_clock) = if self.shown.is_some() {
            (
                if self.shown_song.is_some() {
                    &self.shown_song
                } else {
                    &self.shown
                },
                self.shown_clock.as_ref(),
            )
        } else if let Some(u) = &self.unanswered {
            (&u.song, u.clock.as_ref())
        } else {
            (&None, None)
        };
        let only_line = cue.is_some()
            && base_card.is_some()
            && same_shown(&want, base_card)
            && same_clock(want_clock.as_ref(), base_clock, clock_at);
        let index = cue.map_or(0, |(i, _)| i);
        let quiet = index == 0
            || self
                .lyric
                .as_ref()
                .zip(self.latest.as_ref())
                .is_some_and(|(sheet, (np, _))| sheet.quiet(index, np.speed, LONG_PAUSE));
        let urgent = pauses || (self.line_may_show() && quiet);
        // The next song's lyrics can arrive in the same moment as the song.
        let replace_line = self.line_may_show() && !only_line;
        let moved = resumes || replace_line;
        // Those may use the last update, but a line needs one left to take it away.
        let (most, index) = if urgent
            || self.cover_fallback
            || want.is_none()
            || (moved && self.pace.recent(now) >= LYRIC_LIMIT)
        {
            (LIMIT, 0)
        } else {
            (LYRIC_LIMIT, index)
        };
        let reconnecting = self.shown.is_none() && self.shown_song.is_some();
        let mut ready = self.pace.ready(
            &want,
            want_clock.as_ref(),
            self.lyric.is_some() || self.line_may_show(),
            !urgent && !reconnecting && !self.cover_fallback,
            self.loading,
            most,
            clock_at,
        );
        let base_want = want.clone();
        let mut song = self.lyric.is_some().then(|| want.clone()).flatten();
        let mut has_line = false;
        if let (Some(card), Some((np, _)), Some(sheet)) = (&mut want, &self.latest, &self.lyric)
            && let Some(line) = sheet.line(index)
        {
            add_lyric(card, np, &self.options, &line);
            has_line = true;
        }
        if only_line && !(urgent && self.unanswered.is_some()) {
            ready = ready.max(self.pace.spaced(now));
        }
        if self.unanswered.is_none() && same_shown(&want, &self.shown) {
            self.shown_clock = want_clock;
            if self.lyric.is_some() {
                self.next_line(self.pace.lyric_slot(now), index);
            }
            return false;
        }
        if self.link.is_none() {
            let may = self.options.auto_reconnect && self.retry_at.is_none_or(|t| now >= t);
            if want.is_none() || !may {
                return false;
            }
            self.attempt(now);
        }
        let better = (only_line && !urgent && self.unanswered.is_none())
            .then(|| self.better_line(now))
            .flatten();
        let Some(link) = &mut self.link else {
            return false;
        };
        if let (Some(card), Some(refused)) = (song.as_ref().or(want.as_ref()), &self.refused)
            && same(card, refused)
        {
            return false;
        }
        if want.is_none() && (self.unanswered.is_some() || self.pace.recent(now) >= LIMIT) {
            // Discord wouldn't answer yet, and what is hidden goes at once.
            self.lose("cleared by closing the connection");
            return false;
        }
        let due = match &self.unanswered {
            Some(u) if !(urgent || replace_line) || same_shown(&u.sent, &want) => {
                ready.max(u.until)
            }
            _ if want.is_none() => now,
            _ => ready,
        };
        if due > now {
            if only_line && !self.shown_lyric && self.unanswered.is_none() {
                // A short first verse may be over before the first free slot.
                self.next_line(due, 0);
            } else {
                self.due = Some(due);
            }
            return false;
        }
        if better.is_some() {
            self.due = better;
            return false;
        }
        self.unanswered = None;
        let start = Instant::now();
        let attempted = self.pace.budget().send(now, most, link, want.as_ref());
        let result = match attempted {
            Ok(sent) => sent,
            Err(_) if want.is_none() => {
                self.lose("cleared by closing the connection");
                return false;
            }
            Err(due) => {
                self.due = Some(due);
                return false;
            }
        };
        let sent = match &mut want {
            Some(card) => {
                if let Err(SendError::Refused(field)) = &result
                    && field == "large_image"
                    && let Some((np, _)) = &self.latest
                    && !np.art_url.as_deref().is_some_and(is_private_art)
                    && let Some(other) = fallback_art(np.track_id.as_deref())
                    && card.image.as_deref() != Some(other.as_str())
                {
                    log!("Discord: cover refused, trying the video thumbnail once");
                    if let Some(bad) = card.image.clone() {
                        self.covers.insert(bad, CoverOutcome::Bad);
                    }
                    card.image = Some(other);
                    if let Some(song) = &mut song {
                        song.image.clone_from(&card.image);
                    }
                    let fallback_most = if has_line { most } else { LIMIT };
                    let fallback = self
                        .pace
                        .budget()
                        .send(now, fallback_most, link, Some(card));
                    match fallback {
                        Ok(sent) => sent,
                        Err(at) => {
                            let next_asked = song.as_ref().unwrap_or(card).clone();
                            if let Some((asked, _, _)) = &mut self.pace.asked {
                                *asked = Some(next_asked);
                            }
                            self.cover_fallback = true;
                            if self.line_may_show() && self.options.auto_reconnect {
                                self.lose("cleared stale lyric after refused cover");
                                return true;
                            }
                            self.due = Some(at);
                            return false;
                        }
                    }
                } else {
                    result
                }
            }
            None => result,
        };
        if !matches!(sent, Err(SendError::NoAnswer)) {
            self.silent = 0;
        }
        match sent {
            Ok(mp_path) => {
                let check_target = want.as_ref().and_then(|c| c.image.clone()).zip(mp_path);
                match &want {
                    Some(c) => {
                        let time = match (c.start, c.end) {
                            (Some(_), Some(_)) => ", with the bar",
                            (Some(_), None) => ", with the time elapsed",
                            _ => "",
                        };
                        let latest = self.latest.as_ref().map(|(np, _)| np);
                        let id = latest.and_then(|np| np.track_id.as_deref());
                        let source = latest.and_then(|np| np.art_url.as_deref());
                        let image = c.image.as_deref().unwrap_or_default();
                        let kind = if image.is_empty() {
                            "none"
                        } else if image.starts_with("https://i.ytimg.com/") {
                            "ytimg"
                        } else if image.starts_with("https://lh3.googleusercontent.com/")
                            || image.starts_with("https://yt3.googleusercontent.com/")
                            || image.starts_with("https://yt3.ggpht.com/")
                        {
                            "googleusercontent"
                        } else {
                            "other"
                        };
                        let bytes = image.len();
                        let choice = if image.is_empty() {
                            "none"
                        } else if source.and_then(art_url).as_deref() != Some(image) {
                            "fallback"
                        } else if source == Some(image) {
                            "original"
                        } else {
                            "normalized"
                        };
                        let ms = start.elapsed().as_millis();
                        log!(
                            "Discord: set {}{time}, cover {kind} {bytes} B ({choice}), reply in {ms} ms",
                            id.unwrap_or("a song")
                        );
                    }
                    None => log!("Discord: cleared"),
                }
                self.shown_lyric = has_line;
                self.shown = want;
                self.shown_song = song;
                self.shown_clock = want_clock;
                self.cover_fallback = false;
                if let Some((cover, path)) = check_target {
                    self.start_cover_check(cover, path, 0);
                }
                if self.lyric.is_some() {
                    self.next_line(self.pace.lyric_slot(now), index);
                }
                self.shown_playing = playing;
                self.refused = None;
                false
            }
            Err(SendError::Refused(e)) => {
                log!("Discord refused the activity: {e}");
                if want.is_none() {
                    // Dropping the pipe removes an activity Discord wouldn't clear.
                    self.lose("clear refused");
                    return false;
                }
                if has_line {
                    // A rejected line need not take down a working song card.
                    // Drop the sheet instead of trying every subsequent line.
                    if let Some(sheet) = self.lyric.take() {
                        sheet.acknowledge(0);
                    }
                    if same_shown(&song, &self.shown) {
                        return false;
                    }
                    self.due = Some(now + ANSWER_REST);
                } else {
                    self.refused = want;
                }
                // A failed SET leaves the preceding song on the profile. A lost
                // pipe drops that activity, but reconnecting must not resend this one.
                self.shown_song = None;
                self.shown_lyric = false;
                self.cover_fallback = false;
                if self.shown.take().is_some() {
                    self.shown_clock = None;
                    let cleared = self.pace.budget().send(now, LIMIT, link, None);
                    if !matches!(cleared, Ok(Ok(_))) {
                        self.lose("failed to clear a refused replacement");
                        return self.options.auto_reconnect;
                    }
                }
                false
            }
            Err(SendError::NoAnswer) => {
                self.no_answer(want, base_want, want_clock, has_line, now);
                self.due = self.unanswered.as_ref().map(|u| u.until);
                false
            }
            Err(SendError::Gone(e)) => {
                self.lose(&format!("connection lost ({e})"));
                self.options.auto_reconnect
            }
        }
    }

    fn finish(&mut self, now: Instant) {
        self.cancel_cover_check();
        if (self.shown.is_some() || self.unanswered.is_some())
            && let Some(link) = &mut self.link
        {
            let Ok(sent) = self.pace.budget().send(now, LIMIT, link, None) else {
                self.link = None;
                return;
            };
            match sent {
                Ok(_) => log!("Discord: cleared"),
                Err(e) => log!("Discord: clear failed: {e}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use featherplay_store::DiscordTime;

    use super::*;

    /// What the fake Discord saw, and whether it's running.
    #[derive(Default)]
    struct Seen {
        running: bool,
        attempts: usize,
        client_id: String,
        connected_ids: Vec<String>,
        sets: Vec<Card>,
        clears: usize,
        lose_on_clear: bool,
        silent: bool,
        refuse: Option<&'static str>,
        /// Refuse only cards whose `image` equals this URL (for cover fallback tests).
        refuse_image: Option<String>,
        /// Mimic arRPC-like bridges that omit `mp:external/...` from accepted replies.
        bridge_no_mp: bool,
        /// Optional local picture server `(base_url, timeout)` for real HTTP cover checks.
        media_server: Option<(String, Duration)>,
        /// Optional manual hold for proving cancellation on song change.
        hold_checks: bool,
        held_cancels: Vec<tokio::sync::oneshot::Receiver<()>>,
        /// The clock, and when the updates came: past Discord's limit there is no answer.
        now: Option<Instant>,
        updates: Vec<Instant>,
    }

    impl Seen {
        fn answers(&mut self) -> bool {
            if let Some(now) = self.now {
                self.updates.push(now);
                let recent = |t: &&Instant| now < **t + LIMIT_TIME;
                return !self.silent && self.updates.iter().filter(recent).count() <= LIMIT;
            }
            !self.silent
        }
    }

    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<Seen>>);

    impl Fake {
        fn seen(&self) -> std::sync::MutexGuard<'_, Seen> {
            self.0.lock().unwrap()
        }
    }

    impl Link for Fake {
        fn set(&mut self, card: &Card) -> Result<Option<String>, SendError> {
            let mut s = self.seen();
            if !s.running {
                return Err(SendError::Gone("pipe closed".into()));
            }
            s.sets.push(card.clone());
            if !s.answers() {
                return Err(SendError::NoAnswer);
            }
            if let Some(reason) = s.refuse {
                return Err(SendError::Refused(reason.into()));
            }
            if let Some(bad) = &s.refuse_image
                && card.image.as_deref() == Some(bad.as_str())
            {
                return Err(SendError::Refused("large_image".into()));
            }
            let Some(url) = card.image.as_deref() else {
                return Ok(None);
            };
            if s.bridge_no_mp {
                return Ok(None);
            }
            // Real Discord returns `mp:external/...` for every cover, broken ones too.
            let tail = url.strip_prefix("https://").unwrap_or(url);
            Ok(Some(format!("external/hash/https/{tail}")))
        }
        fn clear(&mut self) -> Result<(), SendError> {
            let mut s = self.seen();
            if !s.running {
                return Err(SendError::Gone("pipe closed".into()));
            }
            s.clears += 1;
            if !s.answers() {
                return Err(SendError::NoAnswer);
            }
            if s.lose_on_clear {
                s.running = false;
                return Err(SendError::Gone("pipe closed during clear".into()));
            }
            Ok(())
        }
    }

    impl Connect for Fake {
        type Link = Fake;
        fn connect(&mut self) -> Option<Fake> {
            let mut s = self.seen();
            s.attempts += 1;
            let id = s.client_id.clone();
            s.connected_ids.push(id);
            s.running.then(|| self.clone())
        }
        fn set_client_id(&mut self, id: String) {
            self.seen().client_id = id;
        }
        fn check_cover(
            &self,
            path: String,
            on_done: Box<dyn FnOnce(CoverCheck) + Send>,
        ) -> Option<tokio::sync::oneshot::Sender<()>> {
            let (hold, server) = {
                let s = self.seen();
                (s.hold_checks, s.media_server.clone())
            };
            if hold {
                let (tx, rx) = tokio::sync::oneshot::channel();
                self.seen().held_cancels.push(rx);
                drop(on_done);
                return Some(tx);
            }
            let (base, timeout) = server?;
            let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
            std::thread::spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                rt.block_on(async move {
                    let client = reqwest::Client::builder()
                        .no_proxy()
                        .redirect(reqwest::redirect::Policy::none())
                        .build()
                        .unwrap();
                    tokio::select! {
                        _ = cancel_rx => {}
                        outcome = featherplay_integrations::discord::check_external_asset_at(
                            &client, &base, &path, timeout,
                        ) => on_done(outcome),
                    }
                });
            });
            Some(cancel_tx)
        }
    }

    struct Rig {
        w: Worker<Fake>,
        fake: Fake,
        _tx: Arc<Sender<(Msg, Instant, SystemTime)>>,
        rx: Receiver<(Msg, Instant, SystemTime)>,
        statuses: Arc<Mutex<Vec<Status>>>,
        t0: Instant,
        wakes: usize,
    }

    const BUILTIN_ID: &str = "111111111111111111";

    fn rig(running: bool, options: DiscordOptions) -> Rig {
        rig_with(running, options, Some(BUILTIN_ID))
    }

    fn rig_with(running: bool, options: DiscordOptions, builtin: Option<&'static str>) -> Rig {
        let initial_id = effective_client_id_with(&options, builtin).expect("initial client id");
        let fake = Fake::default();
        {
            let mut s = fake.seen();
            s.running = running;
            s.client_id = initial_id.clone();
        }
        let statuses = Arc::new(Mutex::new(Vec::new()));
        let s = statuses.clone();
        let (tx, rx) = mpsc::channel();
        let tx = Arc::new(tx);
        let mut w = Worker::new(
            fake.clone(),
            initial_id,
            builtin,
            options,
            Box::new(move |st| s.lock().unwrap().push(st)),
            Arc::downgrade(&tx),
        );
        let t0 = Instant::now();
        w.attempt(t0);
        Rig {
            w,
            fake,
            _tx: tx,
            rx,
            statuses,
            t0,
            wakes: 0,
        }
    }

    fn np(id: &str, playing: bool) -> NowPlaying {
        NowPlaying {
            track_id: Some(id.into()),
            title: format!("Song {id}"),
            artist: "Artist".into(),
            playing,
            position: Duration::from_secs(30),
            duration: Some(Duration::from_secs(200)),
            ..Default::default()
        }
    }

    impl Rig {
        fn at(&self, secs: u64) -> Instant {
            self.t0 + Duration::from_secs(secs)
        }
        /// For what doesn't depend on the pace: nothing was sent lately.
        fn send(&mut self, msg: Msg, secs: u64) {
            let now = self.at(secs);
            self.w.pace = Pace::default();
            self.w.handle(msg, now, SystemTime::now());
            self.w.sync(now);
        }
        /// The worker's loop at the pace: `msg` at `ms`, then its own wake-ups until `until`.
        fn paced(&mut self, msg: Msg, ms: u64, until: u64) {
            let at = |ms| self.t0 + Duration::from_millis(ms);
            let (now, until) = (at(ms), at(until));
            self.fake.seen().now = Some(now);
            self.w
                .handle(msg, now, SystemTime::UNIX_EPOCH + (now - self.t0));
            self.w.sync(now);
            self.advance(now, until);
        }
        fn advance(&mut self, mut now: Instant, until: Instant) {
            let mut wakes = 0;
            while let Some(due) = self.w.deadline(now).filter(|t| *t < until) {
                wakes += 1;
                assert!(wakes < 1000, "deadline loop");
                assert!(due > now, "a wake-up for nothing");
                now = due;
                self.fake.seen().now = Some(now);
                self.w.sync(now);
            }
            self.wakes += wakes;
        }
        fn profile(&self) -> &str {
            self.w.shown.as_ref().map_or("", |c| &c.details)
        }
        fn wake(&mut self, secs: u64) {
            self.w.sync(self.at(secs));
        }
        fn sets(&self) -> usize {
            self.fake.seen().sets.len()
        }
        fn clears(&self) -> usize {
            self.fake.seen().clears
        }
    }

    fn live() -> DiscordOptions {
        DiscordOptions {
            live_lyrics: true,
            ..Default::default()
        }
    }

    fn verse(song: &str) -> Arc<TimedLyrics> {
        let cues = (0..1000)
            .map(|i| (i * 250, format!("{song} {i}")))
            .collect();
        Arc::new(TimedLyrics::new(song.into(), cues))
    }

    fn check_limit(r: &Rig) {
        let seen = r.fake.seen();
        for window in seen.updates.windows(LIMIT + 1) {
            assert!(window[LIMIT] - window[0] >= LIMIT_TIME, "{window:?}");
        }
    }

    #[test]
    fn discord_fast_lines_wake_only_to_send_and_leave_a_slot() {
        let mut r = rig(true, live());
        let sheet = verse("a");
        r.paced(Msg::Show(np("a", true)), 0, 0);
        r.paced(Msg::Lyric(Some(sheet.clone())), 1, 60_000);
        assert_eq!((r.wakes, r.sets()), (11, 12));
        assert_eq!(sheet.preview().unwrap().text, "a 341");
        assert_eq!(r.w.pace.recent(r.at(59)), LYRIC_LIMIT);
        r.paced(Msg::Show(np("b", true)), 60_000, 60_010);
        r.paced(Msg::Lyric(Some(verse("a"))), 60_010, 62_100);
        assert_eq!(r.profile(), "Song b");
        r.paced(Msg::Show(np("b", false)), 62_100, 62_110);
        assert!(!r.w.shown_playing);
        check_limit(&r);
    }

    /// Lines three to four seconds apart rarely line up with the limit. One in its last two
    /// seconds waits for the next.
    #[test]
    fn discord_sends_a_line_as_it_starts_unless_it_lasts() {
        for (apart, speed, count) in [
            (3_000, 1, 16),
            (3_500, 1, 14),
            (4_000, 1, 16),
            (4_000, 2, 16),
        ] {
            let mut r = rig(true, live());
            let step = apart * speed;
            let start = 30_000 + 2_000 * speed;
            let cues = (0..40)
                .map(|i| (start + i * step, format!("line {i}")))
                .collect();
            let mut song = np("a", true);
            song.speed = speed as f32;
            r.paced(Msg::Show(song), 0, 1);
            let sheet = Arc::new(TimedLyrics::new("a".into(), cues));
            r.paced(Msg::Lyric(Some(sheet)), 1, 100_000);
            assert!(
                r.wakes < r.sets(),
                "woke {} times for {}",
                r.wakes,
                r.sets()
            );
            let seen = r.fake.seen();
            let sent = seen.updates.iter().skip(1).map(|at| {
                let ms = at.saturating_duration_since(r.t0) + lyrics::LEAD;
                (ms.as_millis() as u64 + apart - 2_000) % apart
            });
            let sent: Vec<_> = sent.collect();
            assert_eq!(sent.len(), count, "{apart} ms: {sent:?}");
            assert!(sent.iter().all(|late| *late <= 2_000), "{speed}: {sent:?}");
        }
        let mut r = rig(true, live());
        let cues = vec![(31_000, "short".into()), (36_500, "long".into())];
        r.paced(Msg::Show(np("a", true)), 0, 1);
        let sheet = Arc::new(TimedLyrics::new("a".into(), cues));
        r.paced(Msg::Lyric(Some(sheet.clone())), 1, 6_000);
        assert!(sheet.preview().is_none(), "the next line is close");
        r.paced(Msg::Lyric(Some(sheet.clone())), 6_000, 7_000);
        assert_eq!(sheet.preview().unwrap().text, "long");
        check_limit(&r);
    }

    #[test]
    fn discord_takes_an_old_line_away_when_the_singing_pauses() {
        let mut r = rig(true, live());
        let cues = vec![
            (37_000, "before".into()),
            (40_000, String::new()),
            (47_500, "after".into()),
        ];
        r.paced(Msg::Show(np("a", true)), 0, 1);
        let sheet = Arc::new(TimedLyrics::new("a".into(), cues));
        r.paced(Msg::Lyric(Some(sheet.clone())), 1, 7_000);
        assert_eq!(sheet.preview().unwrap().text, "before");
        r.paced(Msg::Lyric(Some(sheet.clone())), 7_000, 12_000);
        assert!(sheet.preview().is_none() && !r.w.shown_lyric);
        r.paced(Msg::Lyric(Some(sheet.clone())), 12_000, 30_000);
        assert_eq!(sheet.preview().unwrap().text, "after");
        check_limit(&r);

        // Even after three songs in a row, which leave one update.
        let mut r = rig(true, live());
        for (i, song) in ["c", "b", "a"].into_iter().enumerate() {
            let at = i as u64 * 1_500;
            r.paced(Msg::Show(np(song, true)), at, at + 1_500);
        }
        let cues = vec![(34_000, "last".into()), (43_000, String::new())];
        let sheet = Arc::new(TimedLyrics::new("a".into(), cues));
        r.paced(Msg::Lyric(Some(sheet.clone())), 4_500, 15_500);
        assert_eq!(
            (r.sets(), sheet.preview().unwrap().text),
            (4, "last".into())
        );
        r.paced(Msg::Lyric(Some(sheet.clone())), 15_500, 16_000);
        assert!(sheet.preview().is_none() && !r.w.shown_lyric);
        check_limit(&r);
    }

    fn after_skips(skips: usize) -> (Rig, u64) {
        let mut r = rig(true, live());
        let times = [0, 1_000, 3_000, 6_000];
        for (i, id) in ["d", "c", "b"].into_iter().take(skips).enumerate() {
            r.paced(Msg::Show(np(id, true)), times[i], times[i + 1]);
        }
        let start = times[skips];
        r.paced(Msg::Show(np("a", true)), start, start + 1);
        (r, start)
    }

    fn last_line(text: &str, until: u64) -> Msg {
        Msg::Lyric(Some(Arc::new(TimedLyrics::new(
            "a".into(),
            vec![(31_000, text.into()), (30_000 + until, String::new())],
        ))))
    }

    #[test]
    fn discord_keeps_the_last_update_for_a_gap_after_a_change() {
        for change in ["sheet", "cover", "seek", "intro"] {
            let (mut r, start) = after_skips(3);
            r.paced(last_line("last", 4_000), start + 1, 8_500);
            assert!(r.w.shown_lyric && r.sets() == 4);
            match change {
                "sheet" => r.paced(last_line("romanized", 4_000), 8_500, 15_000),
                "cover" => {
                    let cover = r.w.shown.as_ref().unwrap().image.clone().unwrap();
                    r.paced(
                        Msg::CoverChecked {
                            ticket: r.w.check_gen,
                            cover,
                            mp_path: String::new(),
                            attempt: 0,
                            outcome: CoverCheck::Failed,
                        },
                        8_500,
                        15_000,
                    );
                }
                _ => {
                    let mut song = np("a", true);
                    song.position = if change == "intro" {
                        Duration::ZERO
                    } else {
                        Duration::from_secs(45)
                    };
                    r.paced(Msg::Show(song), 9_000, 14_000);
                }
            }
            check_limit(&r);
            assert_eq!(r.profile(), "Song a", "{change}");
            assert_eq!((r.sets(), r.fake.seen().attempts), (5, 1));
        }
    }

    #[test]
    fn discord_leaves_the_last_song_at_once_even_when_the_next_has_lyrics() {
        let video = NowPlaying {
            title: "Song a".into(),
            ..np("b", true)
        };
        let again = NowPlaying {
            position: Duration::ZERO,
            ..np("a", true)
        };
        for next in [np("b", true), video, again] {
            let id = next.track_id.clone().unwrap();
            let mut r = rig(true, live());
            r.paced(Msg::Show(np("a", true)), 0, 1);
            r.paced(Msg::Lyric(Some(verse("a"))), 1, 16_000);
            assert_eq!((r.sets(), r.w.shown_lyric), (LYRIC_LIMIT, true));
            // Both wait while the worker is busy.
            let wall = SystemTime::UNIX_EPOCH + Duration::from_secs(16);
            r.w.handle(Msg::Show(next.clone()), r.at(16), wall);
            r.paced(Msg::Lyric(Some(verse(&id))), 16_000, 18_001);
            assert_eq!((r.sets(), r.profile()), (LIMIT, next.title.as_str()));
            assert!(!r.w.shown_lyric);
            r.paced(Msg::Unsaid, 60_000, 60_001);
            check_limit(&r);
        }
    }

    #[test]
    fn discord_resumes_with_the_song_when_only_one_update_is_left() {
        let (mut r, start) = after_skips(1);
        r.advance(r.at(1), r.at(3));
        r.paced(last_line("last", 9_000), start + 2_000, 7_500);
        assert!(r.w.shown_lyric);
        r.paced(Msg::Show(np("a", false)), 7_500, 8_000);
        assert!(!r.w.shown_playing);
        let mut song = np("a", true);
        song.position = Duration::from_secs(36);
        r.paced(Msg::Show(song), 8_000, 10_001);
        assert!(r.w.shown_playing && r.sets() == 5);
        assert_eq!(r.profile(), "Song a");
        assert!(r.w.lyric.as_ref().unwrap().preview().is_none());
        check_limit(&r);
    }

    #[test]
    fn discord_retries_a_missing_lyric_or_gap_on_the_same_connection() {
        for quiet in [11, 7] {
            let mut r = rig(true, live());
            r.paced(Msg::Show(np("a", true)), 0, 1);
            let mut cues = vec![
                (35_000, "first".into()),
                (30_000 + quiet * 1_000, String::new()),
            ];
            if quiet == 11 {
                cues.push((40_000, "last".into()));
            }
            let sheet = Arc::new(TimedLyrics::new("a".into(), cues));
            r.paced(Msg::Lyric(Some(sheet.clone())), 1, 10_000);
            assert_eq!(sheet.preview().unwrap().text, "first");
            r.fake.seen().silent = true;
            r.advance(r.at(9), r.at(10) + Duration::from_millis(1));
            assert_eq!(r.w.silent, 1);
            r.fake.seen().silent = false;
            r.advance(r.at(10), r.at(quiet) + LYRIC_GAP);
            check_limit(&r);
            assert_eq!((r.fake.seen().attempts, r.profile()), (1, "Song a"));
            assert!(sheet.preview().is_none());
        }
    }

    proptest::proptest! {
        /// Whatever the song, Discord's limit holds, a long pause clears the old line within
        /// one `LYRIC_GAP`, and no line outlasts its own time by more than the gap and the hold.
        #[test]
        fn discord_never_leaves_an_old_line_standing(
            lines in proptest::collection::vec((300u64..12_000, proptest::bool::weighted(0.25)), 1..40),
            speed in 0.5f32..2.,
            skips in 0usize..=3,
            after in 2_000u64..20_000,
            left in 0u64..8_000,
            change in 0..3,
        ) {
            let mut r = rig(true, live());
            let mut song = np("a", true);
            song.speed = speed;
            // Song time to real time: the song is at 30 s when it starts here.
            let real = |ms: u64| ((ms - 30_000) as f64 / f64::from(speed)) as u64;
            let mut at = 31_000;
            let mut cues = Vec::new();
            for (i, (long, pause)) in lines.iter().enumerate() {
                cues.push((at, if *pause { String::new() } else { format!("<{i}>") }));
                at += long;
            }
            cues.push((at, String::new()));
            let until = real(at) + 20_000;
            r.paced(Msg::Show(song), 0, 1);
            r.paced(
                Msg::Lyric(Some(Arc::new(TimedLyrics::new("a".into(), cues.clone())))),
                1,
                until,
            );
            check_limit(&r);
            let seen = r.fake.seen();
            proptest::prop_assert_eq!(seen.sets.len(), seen.updates.len());
            let when = |i: usize| {
                let end = seen.updates.get(i).map(|t| (*t - r.t0).as_millis() as u64);
                end.unwrap_or(until)
            };
            let gap = LYRIC_GAP.as_millis() as u64 + 50;
            let long = LONG_PAUSE.as_millis() as u64 + 50;
            for (i, (over, _)) in cues.iter().enumerate().filter(|(_, c)| c.1.is_empty()) {
                let sung = cues[i..].iter().find(|(_, l)| !l.is_empty());
                if sung.is_none_or(|(next, _)| real(*next) >= real(*over) + long) {
                    let on = (0..seen.sets.len()).rfind(|i| when(*i) <= real(*over) + gap);
                    let card = format!("{:?}", on.map(|i| &seen.sets[i]));
                    proptest::prop_assert!(!card.contains('<'), "sung into pause {i}");
                }
            }
            for (i, card) in seen.sets.iter().enumerate() {
                let text = format!("{card:?}");
                let Some(line) = cues.iter().position(|(_, l)| !l.is_empty() && text.contains(l))
                else {
                    continue;
                };
                let over = cues[line + 1].0;
                // A short pause counts as part of the singing.
                let sung = cues[line + 1..].iter().find(|(_, l)| !l.is_empty());
                let silent = sung.is_none_or(|(next, _)| real(*next) >= real(over) + long);
                let most = if silent { gap } else { gap + LINE_HOLD.as_millis() as u64 };
                let late = when(i + 1).saturating_sub(real(over));
                proptest::prop_assert!(
                    late <= most,
                    "line {line} stayed {late} ms too long"
                );
            }

            // Interrupt the last line after quick song changes.
            let (mut r, start) = after_skips(skips);
            let at = start + after;
            let end = at + left + gap;
            r.paced(last_line("last", after + left), start + 1, at);
            match change {
                0 => r.paced(last_line("new sheet", after + left), at, end),
                1 => {
                    let mut song = np("a", true);
                    song.position += Duration::from_millis(after + left);
                    r.paced(Msg::Show(song), at, at + gap);
                }
                _ => {
                    r.paced(Msg::Show(np("a", false)), at, at + 500);
                    let mut song = np("a", true);
                    song.position += Duration::from_millis(after);
                    r.paced(Msg::Show(song), at + 500, end + 500);
                }
            }
            check_limit(&r);
            proptest::prop_assert!(r.w.link.is_some() && !r.w.shown_lyric);
        }
    }

    #[test]
    fn discord_skips_a_verse_that_ends_before_a_slot_opens() {
        let mut r = rig(true, live());
        let cues = vec![(30_000, "brief".into()), (31_000, String::new())];
        r.paced(Msg::Show(np("a", true)), 0, 1);
        r.paced(
            Msg::Lyric(Some(Arc::new(TimedLyrics::new("a".into(), cues)))),
            1,
            60_000,
        );
        assert_eq!((r.wakes, r.sets()), (0, 1));
    }

    #[test]
    fn discord_uses_the_playhead_after_a_seek_loop_sleep_or_restart() {
        let mut r = rig(true, live());
        let mut song = np("a", true);
        song.speed = 2.;
        let sheet = verse("a");
        r.paced(Msg::Show(song.clone()), 0, 1);
        r.paced(Msg::Lyric(Some(sheet.clone())), 1, 5_100);
        assert_eq!(sheet.preview().unwrap().text, "a 162");
        // No intervening ticks during sleep.
        r.fake.seen().now = Some(r.at(35));
        r.wake(35);
        assert_eq!(sheet.preview().unwrap().text, "a 402");
        r.fake.seen().running = false;
        r.paced(Msg::Show(song.clone()), 36_000, 39_000);
        assert!(sheet.preview().is_none());
        r.fake.seen().running = true;
        r.fake.seen().now = Some(r.at(43));
        r.wake(43);
        assert_eq!(sheet.preview().unwrap().text, "a 178");
        song.position = Duration::ZERO;
        r.paced(Msg::Show(song), 45_000, 47_100);
        assert_eq!(sheet.preview().unwrap().text, "a 18");
        r.paced(Msg::Show(np("a", false)), 47_100, 47_200);
        assert!(sheet.preview().is_none());
        assert_eq!(r.profile(), "Song a");
        r.paced(Msg::Unsaid, 47_200, 80_000);
        assert!(r.w.shown.is_none() && r.w.deadline(r.at(80)).is_none());
        check_limit(&r);
    }

    #[test]
    fn discord_gaps_offsets_and_turning_off_restore_the_ordinary_song() {
        let mut r = rig(
            true,
            DiscordOptions {
                lyric_offset_ms: -500,
                ..live()
            },
        );
        let sheet = Arc::new(TimedLyrics::new(
            "a".into(),
            vec![
                (30_000, "one".into()),
                (40_000, String::new()),
                (50_000, "two".into()),
            ],
        ));
        r.paced(Msg::Show(np("a", true)), 0, 1);
        r.paced(Msg::Lyric(Some(sheet.clone())), 1, 7_000);
        assert_eq!(sheet.preview().unwrap().text, "one");
        assert_eq!(r.w.due, Some(r.t0 + Duration::from_millis(10_250)));
        r.paced(Msg::Options(live()), 7_000, 19_000);
        assert!(sheet.preview().is_none());
        assert_eq!(r.profile(), "Song a");
        r.paced(
            Msg::Options(DiscordOptions {
                lyric_offset_ms: 500,
                ..live()
            }),
            19_000,
            21_000,
        );
        assert_eq!(sheet.preview().unwrap().text, "two");
        r.paced(Msg::Options(DiscordOptions::default()), 21_000, 21_010);
        assert_eq!(r.profile(), "Song a");
        assert!(r.w.lyric.is_none());
        r.paced(Msg::Clear, 21_010, 21_100);
        r.paced(Msg::Lyric(Some(sheet)), 21_100, 80_000);
        assert!(r.w.shown.is_none());
        check_limit(&r);
    }

    #[test]
    fn discord_a_refused_line_does_not_retry_or_remove_a_working_card() {
        let mut r = rig(true, live());
        r.paced(Msg::Show(np("a", true)), 0, 1);
        r.fake.seen().refuse = Some("code 4000");
        r.paced(Msg::Lyric(Some(verse("a"))), 1, 60_000);
        assert_eq!((r.sets(), r.clears()), (2, 0));
        assert_eq!(r.profile(), "Song a");
        assert!(r.w.deadline(r.at(60)).is_none());
    }

    #[test]
    fn discord_changing_ids_cannot_refresh_the_budget() {
        let mut r = rig(true, DiscordOptions::default());
        r.paced(Msg::Show(np("a", true)), 0, 100);
        for i in 1..=7 {
            let custom_app_id = format!("2222222222222222{i}");
            let options = DiscordOptions {
                custom_app_id,
                ..Default::default()
            };
            r.paced(Msg::Options(options), i * 500, i * 500 + 100);
        }
        r.w.finish(r.at(4));
        check_limit(&r);
    }

    #[test]
    fn discord_all_activity_writes_share_the_limit_even_during_failure_and_quit() {
        let mut r = rig(true, live());
        for i in 0..160 {
            let at = i * 850;
            let name = (i / 9).to_string();
            let mut song = np(&name, i % 7 != 6);
            song.position = Duration::from_secs(if i % 2 == 0 { 5 } else { 60 });
            song.art_url = Some("https://lh3.googleusercontent.com/cover=w544-h544".into());
            r.fake.seen().refuse = (i % 19 == 3).then_some("large_image");
            r.fake.seen().silent = (40..60).contains(&i);
            r.paced(Msg::Show(song), at, at + 10);
            let change = match i % 9 {
                0 => Msg::Lyric(Some(verse(&name))),
                1 => Msg::Check,
                2 => Msg::Options(DiscordOptions {
                    custom_app_id: "222222222222222222".into(),
                    ..live()
                }),
                4 => Msg::Options(DiscordOptions::default()),
                5 => Msg::Options(live()),
                8 => Msg::Clear,
                _ => Msg::Lyric(Some(verse(&name))),
            };
            r.paced(change, at + 10, at + 850);
        }
        r.fake.seen().now = Some(r.at(136));
        r.w.finish(r.at(136));
        assert!(r.sets() > 5 && r.clears() > 1);
        check_limit(&r);
    }

    #[test]
    fn a_paused_track_is_cleared_after_the_timeout_and_nothing_wakes_after() {
        let mut r = rig(true, DiscordOptions::default());
        r.send(Msg::Show(np("a", true)), 0);
        assert_eq!(r.sets(), 1);
        assert_eq!(r.w.deadline(r.at(0)), None, "no timer while playing");

        r.send(Msg::Show(np("a", false)), 5);
        assert_eq!(r.sets(), 2, "paused: sent again without the time");
        assert_eq!(r.fake.seen().sets[1].start, None);
        // The only timer while paused: the one minute timeout.
        assert_eq!(r.w.deadline(r.at(5)), Some(r.at(5 + 60)));

        r.wake(5 + 59);
        assert_eq!(r.clears(), 0);
        r.wake(5 + 60);
        assert_eq!(r.clears(), 1);
        assert!(r.w.shown.is_none());
        assert_eq!(r.w.deadline(r.at(700)), None, "cleared: no timers at all");

        // Playing again shows it again.
        r.send(Msg::Show(np("a", true)), 800);
        assert_eq!(r.sets(), 3);
    }

    #[test]
    fn right_away_clears_on_the_pause_and_a_resume_shows_it_again() {
        let right_away = DiscordOptions {
            clear_after_minutes: 0,
            ..Default::default()
        };
        let mut r = rig(true, right_away);
        r.send(Msg::Show(np("a", true)), 0);
        assert_eq!(r.sets(), 1);

        r.send(Msg::Show(np("a", false)), 5);
        assert_eq!(r.sets(), 1, "no paused card goes out first");
        assert_eq!(r.clears(), 1);
        assert!(r.w.shown.is_none());
        assert_eq!(r.w.deadline(r.at(5)), None, "cleared: no timers at all");

        r.send(Msg::Show(np("a", true)), 30);
        assert_eq!(r.sets(), 2);
        let card = r.fake.seen().sets[1].clone();
        assert_eq!(card.details, "Song a");
        assert!(card.start.is_some(), "with its time again");
    }

    #[test]
    fn the_timeout_follows_the_minutes_and_can_be_off() {
        let short = DiscordOptions {
            clear_after_minutes: 2,
            ..Default::default()
        };
        let mut r = rig(true, short);
        r.send(Msg::Show(np("a", true)), 0);
        r.send(Msg::Show(np("a", false)), 10);
        assert_eq!(r.w.deadline(r.at(10)), Some(r.at(130)));

        let off = DiscordOptions {
            clear_on_pause: false,
            ..Default::default()
        };
        r.send(Msg::Options(off), 20);
        assert_eq!(r.w.deadline(r.at(20)), None);
        r.wake(10_000);
        assert_eq!(r.clears(), 0, "kept while paused");
        assert!(r.w.shown.is_some());
    }

    #[test]
    fn a_track_never_shown_waits_for_play() {
        let mut r = rig(true, DiscordOptions::default());
        r.send(Msg::Show(np("a", false)), 0);
        assert_eq!(r.sets(), 0);
        assert_eq!(r.w.deadline(r.at(0)), None);
    }

    #[test]
    fn clear_hides_until_the_next_track_or_a_resume() {
        let mut r = rig(true, DiscordOptions::default());
        r.send(Msg::Show(np("a", true)), 0);
        r.send(Msg::Clear, 1);
        assert_eq!(r.clears(), 1);
        // Same track, still playing (a seek): stays hidden.
        let mut seeked = np("a", true);
        seeked.position = Duration::from_secs(90);
        r.send(Msg::Show(seeked), 2);
        assert_eq!(r.sets(), 1);
        // The next track shows.
        r.send(Msg::Show(np("b", true)), 3);
        assert_eq!(r.sets(), 2);
        // Cleared while paused, then resumed: shows.
        r.send(Msg::Show(np("b", false)), 4);
        r.send(Msg::Clear, 5);
        r.send(Msg::Show(np("b", true)), 6);
        assert_eq!(r.fake.seen().sets.last().unwrap().details, "Song b");
        assert!(r.w.shown.is_some());
    }

    #[test]
    fn options_apply_to_the_shown_track() {
        let mut r = rig(true, DiscordOptions::default());
        r.send(Msg::Show(np("a", true)), 0);
        assert!(r.fake.seen().sets[0].end.is_some());
        let no_time = DiscordOptions {
            time: DiscordTime::Off,
            ..Default::default()
        };
        r.send(Msg::Options(no_time), 1);
        assert_eq!(r.sets(), 2);
        let last = r.fake.seen().sets[1].clone();
        assert_eq!((last.start, last.end), (None, None));
    }

    #[test]
    fn not_running_retries_with_backoff_only_while_playing() {
        let mut r = rig(false, DiscordOptions::default());
        assert_eq!(
            *r.statuses.lock().unwrap(),
            [Status::Connecting, Status::NotConnected]
        );
        // Idle: no timer.
        assert_eq!(r.w.deadline(r.at(0)), None);

        r.send(Msg::Show(np("a", true)), 1);
        assert_eq!(
            r.fake.seen().attempts,
            1,
            "the start's attempt holds for 5 s"
        );
        assert_eq!(r.w.deadline(r.at(1)), Some(r.at(5)));
        r.wake(5);
        assert_eq!(r.fake.seen().attempts, 2);
        assert_eq!(r.w.deadline(r.at(5)), Some(r.at(15)), "then 10 s");
        r.wake(15);
        assert_eq!(r.w.deadline(r.at(15)), Some(r.at(35)), "then 20 s");

        // Paused: nothing wakes the thread.
        r.send(Msg::Show(np("a", false)), 20);
        assert_eq!(r.w.deadline(r.at(20)), None);

        // Discord starts; playing again connects at the next retry and shows the track.
        r.fake.seen().running = true;
        r.send(Msg::Show(np("a", true)), 40);
        assert_eq!(r.sets(), 1);
        assert_eq!(r.w.status, Some(Status::Connected));
    }

    #[test]
    fn the_backoff_stops_at_five_minutes() {
        let mut r = rig(false, DiscordOptions::default());
        r.send(Msg::Show(np("a", true)), 0);
        let mut t = 0;
        for _ in 0..12 {
            t =
                r.w.deadline(r.at(t))
                    .unwrap()
                    .duration_since(r.t0)
                    .as_secs();
            r.wake(t);
        }
        let next = r.w.deadline(r.at(t)).unwrap().duration_since(r.at(t));
        assert_eq!(next, MAX_RETRY);
    }

    #[test]
    fn a_lost_connection_is_retried_at_once_then_after_the_backoff() {
        let mut r = rig(true, DiscordOptions::default());
        r.send(Msg::Show(np("a", true)), 0);
        // Discord quits: the next write fails and one attempt follows at once.
        r.fake.seen().running = false;
        r.send(Msg::Show(np("b", true)), 10);
        assert_eq!(r.w.status, Some(Status::NotConnected));
        assert_eq!(r.fake.seen().attempts, 2);
        assert_eq!(r.w.deadline(r.at(10)), Some(r.at(15)));
        // Discord is back: the retry connects and shows the current track.
        r.fake.seen().running = true;
        r.wake(15);
        assert_eq!(r.w.status, Some(Status::Connected));
        assert_eq!(r.fake.seen().sets.last().unwrap().details, "Song b");
    }

    #[test]
    fn a_silent_activity_pipe_backs_off_and_recovers_the_latest_track() {
        let mut r = rig(true, DiscordOptions::default());
        r.fake.seen().silent = true;
        r.send(Msg::Show(np("a", true)), 0);
        assert_eq!(r.w.deadline(r.at(0)), Some(r.at(10)));
        r.send(Msg::Show(np("b", true)), 1);
        assert_eq!(r.sets(), 1);
        r.wake(10);
        assert_eq!((r.sets(), r.fake.seen().attempts), (2, 1), "the same pipe");
        assert_eq!(r.w.status, Some(Status::Connected));
        r.wake(20);
        assert_eq!(r.w.status, Some(Status::NotConnected));
        assert_eq!(r.w.deadline(r.at(20)), Some(r.at(40)));
        r.wake(40);
        assert_eq!((r.sets(), r.fake.seen().attempts), (4, 2));
        assert_eq!(r.w.deadline(r.at(40)), Some(r.at(80)), "then 40 s");
        r.fake.seen().silent = false;
        r.wake(80);
        assert_eq!(r.fake.seen().sets.last().unwrap().details, "Song b");
        assert_eq!(r.w.deadline(r.at(80)), None);
    }

    #[test]
    fn a_stalled_song_keeps_its_line_until_the_sound_is_back() {
        for stall in [500, 8_000] {
            let at = |ms: u64| NowPlaying {
                position: Duration::from_millis(30_000 + ms),
                ..np("a", true)
            };
            let mut r = rig(true, live());
            r.paced(Msg::Show(at(0)), 0, 1);
            // The stall is at 38 s, so "two" is right until the sound is back.
            // "three" is so close that only the lead could bring it in early.
            let cues = [
                (30_000, "one".into()),
                (37_000, "two".into()),
                (38_100, "three".into()),
            ];
            let sheet = Arc::new(TimedLyrics::new("a".into(), cues.into()));
            let shows = |r: &Rig, line| format!("{:?}", r.w.shown).contains(line);
            r.paced(Msg::Lyric(Some(sheet)), 1, 8_000);
            let sets = r.sets();
            r.paced(Msg::Loading(at(8_000)), 8_000, 8_000 + stall);
            assert!(r.sets() <= sets + 1 && !shows(&r, "three"), "{stall} ms");
            assert!(shows(&r, "one") || shows(&r, "two"), "{stall} ms");
            r.paced(Msg::Show(at(8_000)), 8_000 + stall, 40_000 + stall);
            assert!(shows(&r, "three"), "{stall} ms");
        }
    }

    /// Twenty songs at each of these paces, each shown while it loads and as it starts. The
    /// slowest take 30 s, so more than one `LIMIT_TIME`.
    #[test]
    fn skipping_through_songs_keeps_the_connection_and_ends_on_the_last() {
        for (apart, most) in [(300, 2), (500, 2), (900, 2), (1_500, 5)] {
            let mut r = rig(true, DiscordOptions::default());
            r.paced(Msg::Show(np("start", true)), 0, 60_000);
            for i in 1..=20 {
                let (id, ms) = (i.to_string(), 60_000 + i * apart);
                let stays = if i == 20 { 2_100 } else { apart };
                r.paced(Msg::Loading(np(&id, true)), ms, ms + 10);
                r.paced(Msg::Show(np(&id, true)), ms + 10, ms + stays);
            }
            assert_eq!(r.profile(), "Song 20", "{apart} ms apart");
            assert_eq!(r.fake.seen().attempts, 1);
            assert_eq!(r.w.silent, 0);
            assert!(r.sets() - 1 <= most, "{} at {apart} ms", r.sets() - 1);
        }
    }

    /// However songs change and pause, Discord's limit holds, and a pause waits only for that.
    #[test]
    fn a_pause_and_a_clear_are_sent_at_once_within_the_limit() {
        let mut r = rig(true, DiscordOptions::default());
        let mut ms = 0;
        for i in 0..40 {
            let id = i.to_string();
            r.paced(Msg::Show(np(&id, true)), ms, ms + 2_600);
            let was = r.w.shown_playing;
            let at = r.t0 + Duration::from_millis(ms + 2_600);
            let full = r.w.pace.recent(at) >= LIMIT;
            r.paced(Msg::Show(np(&id, false)), ms + 2_600, ms + 2_601);
            if !full {
                assert!(!was || r.profile() == format!("Song {id}"), "pause {i}");
                assert!(!r.w.shown_playing);
            }
            ms += 3_100;
        }
        assert_eq!((r.w.silent, r.fake.seen().attempts), (0, 1));
        r.paced(Msg::Show(np("a", true)), ms + 60_000, ms + 60_100);
        r.paced(Msg::Clear, ms + 60_100, ms + 60_101);
        assert_eq!(r.profile(), "");
    }

    /// Past the limit Discord doesn't answer a clear: closing the pipe hides the song at once.
    #[test]
    fn a_clear_past_the_limit_hides_the_song_at_once() {
        for paused in [true, false] {
            let mut r = rig(true, DiscordOptions::default());
            for (i, ms) in [0, 1_500, 4_000, 6_500].into_iter().enumerate() {
                r.paced(Msg::Show(np(&i.to_string(), true)), ms, ms + 2_100);
            }
            if paused {
                r.paced(Msg::Show(np("3", false)), 9_000, 9_100);
            } else {
                // Another program's update: the clear is the sixth, and isn't answered.
                let now = r.t0 + Duration::from_millis(9_000);
                r.fake.seen().updates.push(now);
            }
            assert_eq!(r.profile(), "Song 3");
            r.paced(Msg::Clear, 9_500, 9_501);
            assert_eq!(r.profile(), "");
            assert!(
                r.w.link.is_none(),
                "Discord may show it as long as it's connected"
            );
            r.paced(Msg::Show(np("4", true)), 40_000, 40_001);
            assert_eq!(r.profile(), "Song 4");
        }
    }

    #[test]
    fn the_play_after_a_pause_can_use_the_kept_update() {
        let mut r = rig(true, DiscordOptions::default());
        for (playing, ms, until) in [
            (true, 0, 2_000),
            (false, 2_000, 2_500),
            (true, 2_500, 5_000),
            (false, 5_000, 5_500),
            (true, 5_500, 7_600),
        ] {
            r.paced(Msg::Show(np("a", playing)), ms, until);
        }
        assert_eq!((r.sets(), r.w.shown_playing), (5, true));
        // Five went out: the next pause waits for the limit, and nothing goes unanswered.
        r.paced(Msg::Show(np("a", false)), 8_000, 20_001);
        assert!(!r.w.shown_playing);
        assert_eq!(r.w.silent, 0);
    }

    #[test]
    fn a_song_shows_again_after_one_that_is_not_named() {
        let mut r = rig(true, DiscordOptions::default());
        r.paced(Msg::Show(np("a", true)), 0, 30_000);
        r.paced(Msg::Unsaid, 30_000, 60_000);
        assert_eq!(r.profile(), "");
        r.paced(Msg::Show(np("a", true)), 60_000, 60_001);
        assert_eq!(r.profile(), "Song a");
    }

    /// The limit reached all the same (another program's updates count too): the same
    /// connection shows the song once Discord answers again.
    #[test]
    fn past_the_limit_the_connection_stays() {
        let mut r = rig(true, DiscordOptions::default());
        let t0 = r.t0;
        r.fake.seen().updates = vec![t0; LIMIT];
        r.paced(Msg::Show(np("a", true)), 1_000, 5_000);
        assert_eq!((r.sets(), r.profile()), (1, ""));
        r.paced(Msg::Show(np("b", true)), 5_000, 30_000);
        assert_eq!(r.profile(), "Song b");
        assert_eq!((r.sets(), r.fake.seen().attempts), (3, 1));
    }

    #[test]
    fn a_song_that_loads_is_sent_once_when_its_sound_starts() {
        let mut r = rig(true, DiscordOptions::default());
        let mut song = np("a", true);
        song.duration = None;
        r.paced(Msg::Loading(song.clone()), 0, 600);
        assert_eq!(r.sets(), 0);
        r.paced(Msg::Show(np("a", true)), 600, 10_000);
        assert_eq!(r.sets(), 1);
        assert!(r.fake.seen().sets[0].end.is_some());

        // One that takes long is named meanwhile.
        song.track_id = Some("b".into());
        song.title = "Song b".into();
        r.paced(Msg::Loading(song), 60_000, 61_100);
        assert_eq!(r.profile(), "Song b");
    }

    #[test]
    fn without_auto_reconnect_only_connect_tries() {
        let manual = DiscordOptions {
            auto_reconnect: false,
            ..Default::default()
        };
        let mut r = rig(false, manual);
        r.send(Msg::Show(np("a", true)), 0);
        assert_eq!(r.w.deadline(r.at(0)), None);
        r.wake(1000);
        r.send(Msg::Check, 1001);
        assert_eq!(r.fake.seen().attempts, 1);

        r.fake.seen().running = true;
        r.send(Msg::Connect, 1002);
        assert_eq!(r.fake.seen().attempts, 2);
        assert_eq!(r.sets(), 1);
        assert_eq!(r.w.status, Some(Status::Connected));
    }

    #[test]
    fn check_notices_a_discord_that_quit_while_idle() {
        let mut r = rig(true, DiscordOptions::default());
        r.fake.seen().running = false;
        r.send(Msg::Check, 1);
        assert_eq!(r.w.status, Some(Status::NotConnected));
        assert_eq!(r.fake.seen().attempts, 2, "and tried once more");
    }

    #[test]
    fn a_refused_activity_is_not_sent_again() {
        let mut r = rig(true, DiscordOptions::default());
        r.fake.seen().refuse = Some("bad");
        r.send(Msg::Show(np("a", true)), 0);
        r.wake(1);
        r.wake(2);
        assert_eq!(r.sets(), 1);
        assert_eq!(r.w.status, Some(Status::Connected));
    }

    #[test]
    fn a_refused_replacement_clears_the_previous_track_once_even_if_the_pipe_dies() {
        for lose_on_clear in [false, true] {
            let mut r = rig(true, DiscordOptions::default());
            r.send(Msg::Show(np("a", true)), 0);
            assert_eq!(r.w.shown.as_ref().unwrap().details, "Song a");
            let mut song = np("b", true);
            song.art_url = Some("https://lh3.googleusercontent.com/cover=w544-h544".into());
            r.fake.seen().refuse = Some("large_image");
            r.fake.seen().lose_on_clear = lose_on_clear;
            r.send(Msg::Show(song.clone()), 1);
            assert!(r.w.shown.is_none());
            assert_eq!(r.sets(), 3, "A, B and B's alternate");
            assert_eq!(r.clears(), 1);
            if lose_on_clear {
                assert_eq!(r.w.status, Some(Status::NotConnected));
                assert_eq!(r.w.deadline(r.at(1)), Some(r.at(6)));
                r.fake.seen().running = true;
                r.wake(6);
            }
            r.send(Msg::Show(song), 7);
            r.wake(8);
            assert_eq!(r.w.status, Some(Status::Connected));
            assert_eq!(r.w.deadline(r.at(8)), None);
            assert_eq!((r.sets(), r.clears()), (3, 1));
            r.fake.seen().refuse = None;
            r.send(Msg::Show(np("c", true)), 9);
            assert_eq!(r.w.shown.as_ref().unwrap().details, "Song c");
        }
    }

    #[test]
    fn a_refused_cover_gets_one_alternate_until_new_art_arrives() {
        let mut r = rig(true, DiscordOptions::default());
        let mut song = np("a", true);
        song.art_url = Some("https://lh3.googleusercontent.com/first=w544-h544".into());
        r.fake.seen().refuse = Some("large_image");
        r.send(Msg::Show(song.clone()), 0);
        r.send(Msg::Show(song.clone()), 1);
        assert_eq!(r.sets(), 2, "even if the alternate is refused too");
        assert_eq!(
            r.fake.seen().sets[1].image.as_deref(),
            Some("https://i.ytimg.com/vi/a/hqdefault.jpg")
        );
        r.fake.seen().refuse = None;
        song.art_url = Some("https://lh3.googleusercontent.com/second=w544-h544".into());
        r.send(Msg::Show(song.clone()), 2);
        r.send(Msg::Show(song.clone()), 3);
        assert_eq!(r.sets(), 3);
        assert_eq!(
            r.fake.seen().sets[2].image.as_deref(),
            Some("https://lh3.googleusercontent.com/second=w544-h544-l90-rj")
        );
    }

    #[test]
    fn a_late_cover_replaces_the_fallback_once_and_does_not_follow_the_next_song() {
        let mut r = rig(true, DiscordOptions::default());
        let mut song = np("a", true);
        r.send(Msg::Show(song.clone()), 0);
        song.art_url = Some("https://lh3.googleusercontent.com/cover=w544-h544".into());
        r.send(Msg::Show(song.clone()), 1);
        r.send(Msg::Show(song.clone()), 2);
        r.send(Msg::Show(np("b", true)), 3);
        let seen = r.fake.seen();
        assert_eq!(seen.sets.len(), 3);
        assert_eq!(
            seen.sets[1].image.as_deref(),
            Some("https://lh3.googleusercontent.com/cover=w544-h544-l90-rj")
        );
        assert_eq!(
            seen.sets[2].image.as_deref(),
            Some("https://i.ytimg.com/vi/b/hqdefault.jpg")
        );
    }

    /// Local HTTP picture server for stand-in cover tests (`200`, `404`, non-image, timeout).
    struct PictureServer {
        base: String,
        requests: Arc<Mutex<Vec<String>>>,
        stop: Option<tokio::sync::oneshot::Sender<()>>,
    }

    impl PictureServer {
        fn start(
            respond: impl Fn(&str, usize) -> Option<&'static str> + Send + Sync + 'static,
        ) -> Self {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let requests = Arc::new(Mutex::new(Vec::new()));
            let reqs = requests.clone();
            let respond = Arc::new(respond);
            let (addr_tx, addr_rx) = mpsc::channel();
            let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
            std::thread::spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                rt.block_on(async move {
                    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                    let _ = addr_tx.send(format!("http://{}", listener.local_addr().unwrap()));
                    tokio::select! {
                        _ = stop_rx => {}
                        _ = async {
                            while let Ok((mut stream, _)) = listener.accept().await {
                                let reqs = reqs.clone();
                                let respond = respond.clone();
                                tokio::spawn(async move {
                                    let mut buf = [0u8; 1024];
                                    let n = stream.read(&mut buf).await.unwrap_or(0);
                                    let path = std::str::from_utf8(&buf[..n])
                                        .unwrap_or("")
                                        .lines()
                                        .next()
                                        .unwrap_or("")
                                        .split_whitespace()
                                        .nth(1)
                                        .unwrap_or("")
                                        .to_string();
                                    let count = {
                                        let mut guard = reqs.lock().unwrap();
                                        guard.push(path.clone());
                                        guard.iter().filter(|p| *p == &path).count()
                                    };
                                    match respond(&path, count) {
                                        Some(raw) => {
                                            let _ = stream.write_all(raw.as_bytes()).await;
                                        }
                                        None => {
                                            tokio::time::sleep(Duration::from_millis(250)).await;
                                        }
                                    }
                                });
                            }
                        } => {}
                    }
                });
            });
            let base = addr_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            Self {
                base,
                requests,
                stop: Some(stop_tx),
            }
        }

        fn count(&self, needle: &str) -> usize {
            self.requests
                .lock()
                .unwrap()
                .iter()
                .filter(|p| p.contains(needle))
                .count()
        }
    }

    impl Drop for PictureServer {
        fn drop(&mut self) {
            if let Some(tx) = self.stop.take() {
                let _ = tx.send(());
            }
        }
    }

    impl Rig {
        fn wait_cover_check(&mut self, secs: u64) {
            let (msg, _, wall) = self
                .rx
                .recv_timeout(Duration::from_secs(2))
                .expect("expected CoverChecked message");
            let now = self.at(secs);
            self.w.pace = Pace::default();
            self.w.handle(msg, now, wall);
            self.w.sync(now);
        }
    }

    const HTTP_200_JPEG: &str = "HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: 4\r\nConnection: close\r\n\r\nJFIF";
    const HTTP_404_JSON: &str = "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
    const HTTP_200_HTML: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";

    #[test]
    fn a_broken_cover_on_discords_proxy_falls_back_to_video_still_then_none() {
        let srv = PictureServer::start(|path, _| {
            if path.contains("goodVid/hqdefault.jpg") {
                Some(HTTP_200_JPEG)
            } else if path.contains("notImg") {
                Some(HTTP_200_HTML)
            } else {
                Some(HTTP_404_JSON)
            }
        });
        let mut r = rig(true, DiscordOptions::default());
        r.fake.seen().media_server = Some((srv.base.clone(), Duration::from_secs(1)));

        // Song 1: broken lh3 (404) switches to working video still (200 image/jpeg).
        let mut song1 = np("goodVid", true);
        song1.art_url = Some("https://yt3.googleusercontent.com/broken1=w544-h544-l90-rj".into());
        r.send(Msg::Show(song1), 0);
        assert_eq!(r.sets(), 1);
        r.wait_cover_check(1);
        assert_eq!(r.sets(), 2);
        assert_eq!(
            r.fake.seen().sets[1].image.as_deref(),
            Some("https://i.ytimg.com/vi/goodVid/hqdefault.jpg")
        );
        r.wait_cover_check(2);
        assert_eq!(r.sets(), 2, "working video still stays");

        // Song 2: non-image 200 primary + 404 video still -> sends no picture.
        let mut song2 = np("badVid", true);
        song2.art_url = Some("https://lh3.googleusercontent.com/notImg=w544-h544-l90-rj".into());
        r.send(Msg::Show(song2), 3);
        r.wait_cover_check(4);
        assert_eq!(
            r.fake.seen().sets.last().unwrap().image.as_deref(),
            Some("https://i.ytimg.com/vi/badVid/hqdefault.jpg")
        );
        r.wait_cover_check(5);
        assert_eq!(r.fake.seen().sets.last().unwrap().image, None);
    }

    #[test]
    fn an_inconclusive_proxy_check_retries_once_after_ten_seconds_then_keeps_cover() {
        let srv = PictureServer::start(|path, count| {
            if path.contains("flaky") {
                if count == 1 {
                    None // timeout on first look
                } else {
                    Some(HTTP_404_JSON)
                }
            } else {
                None // always times out
            }
        });
        let mut r = rig(true, DiscordOptions::default());
        r.fake.seen().media_server = Some((srv.base.clone(), Duration::from_millis(60)));

        // Persistent timeout: one retry at +10s, then cover stays as-is with no more timers.
        let mut song = np("a", true);
        song.art_url = Some("https://lh3.googleusercontent.com/slowA=w544-h544-l90-rj".into());
        r.send(Msg::Show(song.clone()), 0);
        r.wait_cover_check(1);
        assert_eq!(r.sets(), 1, "timeout is not proof, cover kept");
        assert_eq!(r.w.deadline(r.at(1)), Some(r.at(11)));
        r.wake(11);
        r.wait_cover_check(12);
        assert_eq!(r.sets(), 1, "still inconclusive: leave cover as-is");
        assert_eq!(r.w.deadline(r.at(12)), None);
        assert_eq!(srv.count("slowA"), 2);

        // Pausing cancels a pending 10s retry (no extra wake timer while paused).
        let mut flaky = np("b", true);
        flaky.art_url = Some("https://lh3.googleusercontent.com/flakyB=w544-h544-l90-rj".into());
        r.send(Msg::Show(flaky.clone()), 20);
        r.wait_cover_check(21);
        assert_eq!(r.w.deadline(r.at(21)), Some(r.at(31)));
        flaky.playing = false;
        r.send(Msg::Show(flaky.clone()), 22);
        assert_eq!(r.w.deadline(r.at(22)), Some(r.at(82)), "only pause timeout");
        assert_eq!(srv.count("flakyB"), 1);

        // When still playing at +10s and second look returns 404, switches to video still.
        let mut flaky2 = np("c", true);
        flaky2.art_url = Some("https://lh3.googleusercontent.com/flakyC=w544-h544-l90-rj".into());
        r.send(Msg::Show(flaky2), 90);
        r.wait_cover_check(91);
        r.wake(101);
        r.wait_cover_check(102);
        assert_eq!(
            r.fake.seen().sets.last().unwrap().image.as_deref(),
            Some("https://i.ytimg.com/vi/c/hqdefault.jpg")
        );
    }

    #[test]
    fn cover_outcome_is_remembered_across_lyrics_pause_seek_and_repeat() {
        let srv = PictureServer::start(|_, _| Some(HTTP_200_JPEG));
        let mut r = rig(true, live());
        r.fake.seen().media_server = Some((srv.base.clone(), Duration::from_secs(1)));

        let mut song_a = np("a", true);
        song_a.art_url = Some("https://yt3.googleusercontent.com/cachedA=w120-h120-l90-rj".into());
        r.send(Msg::Show(song_a.clone()), 0);
        r.wait_cover_check(1);
        assert_eq!(srv.count("cachedA"), 1);

        // Lyrics, pause, resume, seek, another raw URL variant, and repeating the song ask nothing again.
        r.send(Msg::Lyric(Some(verse("a"))), 2);
        song_a.playing = false;
        r.send(Msg::Show(song_a.clone()), 3);
        song_a.playing = true;
        song_a.position = Duration::from_secs(90);
        song_a.art_url =
            Some("https://lh3.googleusercontent.com/cachedA=w544-h544-p-l90-rj".into());
        r.send(Msg::Show(song_a.clone()), 4);
        let mut song_b = np("b", true);
        song_b.art_url = Some("https://lh3.googleusercontent.com/cachedB=w544-h544-l90-rj".into());
        r.send(Msg::Show(song_b), 5);
        r.wait_cover_check(6);
        r.send(Msg::Show(song_a), 7);
        assert_eq!(srv.count("cachedA"), 1);
        assert_eq!(srv.count("cachedB"), 1);
    }

    #[test]
    fn a_song_change_cancels_the_pending_cover_check_and_ignores_its_result() {
        let mut r = rig(true, DiscordOptions::default());
        r.fake.seen().hold_checks = true;

        let mut song_a = np("a", true);
        song_a.art_url = Some("https://lh3.googleusercontent.com/coverA=w544-h544-l90-rj".into());
        r.send(Msg::Show(song_a), 0);
        let stale_gen = r.w.check_gen;
        assert_eq!(r.fake.seen().held_cancels.len(), 1);

        // Song B replaces Song A before A's check returns -> A's oneshot is cancelled.
        let mut song_b = np("b", true);
        song_b.art_url = Some("https://lh3.googleusercontent.com/coverB=w544-h544-l90-rj".into());
        r.send(Msg::Show(song_b), 1);
        assert!(
            matches!(
                r.fake.seen().held_cancels[0].try_recv(),
                Err(tokio::sync::oneshot::error::TryRecvError::Closed)
            ),
            "dropping cancel sender must cancel A's pending check"
        );

        // A stale failure for Song A is ignored and leaves Song B's cover untouched.
        r.send(
            Msg::CoverChecked {
                ticket: stale_gen,
                cover: "https://lh3.googleusercontent.com/coverA=w544-h544-l90-rj".into(),
                mp_path: "external/hash/https/lh3.googleusercontent.com/coverA=w544-h544-l90-rj"
                    .into(),
                attempt: 0,
                outcome: CoverCheck::Failed,
            },
            2,
        );
        assert_eq!(r.sets(), 2);
        assert_eq!(
            r.w.shown.as_ref().and_then(|c| c.image.as_deref()),
            Some("https://lh3.googleusercontent.com/coverB=w544-h544-l90-rj")
        );
        assert_eq!(
            r.w.covers
                .get("https://lh3.googleusercontent.com/coverA=w544-h544-l90-rj"),
            None
        );
    }

    #[test]
    fn bridge_without_mp_and_private_upload_skip_cover_checks() {
        let srv = PictureServer::start(|_, _| Some(HTTP_404_JSON));
        let mut r = rig(true, DiscordOptions::default());
        r.fake.seen().media_server = Some((srv.base.clone(), Duration::from_secs(1)));
        r.fake.seen().bridge_no_mp = true;

        let mut song = np("a", true);
        song.art_url = Some("https://yt3.googleusercontent.com/bridge=w544-h544-l90-rj".into());
        r.send(Msg::Show(song), 0);
        assert_eq!(r.sets(), 1);
        assert_eq!(srv.count("bridge"), 0);

        r.fake.seen().bridge_no_mp = false;
        let mut upload = np("7gSxluH1wuc", true);
        upload.art_url =
            Some("https://i9.ytimg.com/vi_locker/7gSxluH1wuc/locker.png?sqp=abc&rs=xyz".into());
        r.send(Msg::Show(upload), 1);
        assert_eq!(r.sets(), 2);
        assert_eq!(r.fake.seen().sets[1].image, None);
        assert_eq!(srv.count("7gSxluH1wuc"), 0);
    }

    #[test]
    fn normal_six_second_position_updates_do_not_resend_but_a_seek_does() {
        let mut r = rig(true, DiscordOptions::default());
        let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
        for seconds in [0, 6, 12, 18, 24] {
            let mut song = np("a", true);
            let elapsed = Duration::from_secs(seconds);
            song.position += elapsed;
            if seconds == 24 {
                song.position += Duration::from_secs(5);
            }
            r.w.handle(Msg::Show(song), r.at(seconds), start + elapsed);
            r.w.sync(r.at(seconds));
            assert_eq!(r.sets(), if seconds == 24 { 2 } else { 1 });
        }
    }

    #[test]
    fn small_position_jitter_is_not_sent() {
        let a = card(
            &np("a", true),
            SystemTime::UNIX_EPOCH + Duration::from_secs(1000),
            &DiscordOptions::default(),
        );
        let mut b = a.clone();
        b.start = b.start.map(|s| s + 400);
        b.end = b.end.map(|e| e + 400);
        assert!(same(&a, &b));
        b.start = b.start.map(|s| s + 5000);
        assert!(!same(&a, &b));
    }

    #[test]
    fn effective_client_id_prefers_valid_custom_over_builtin() {
        let default = DiscordOptions::default();
        assert_eq!(
            effective_client_id_with(&default, Some(BUILTIN_ID)).as_deref(),
            Some(BUILTIN_ID)
        );
        assert_eq!(effective_client_id_with(&default, None), None);
        assert_eq!(off_status_for_with(&default, None), Status::Unavailable);
        assert_eq!(off_status_for_with(&default, Some(BUILTIN_ID)), Status::Off);

        let custom = DiscordOptions {
            custom_app_id: " 222222222222222222 ".into(),
            ..Default::default()
        };
        assert_eq!(
            effective_client_id_with(&custom, Some(BUILTIN_ID)).as_deref(),
            Some("222222222222222222")
        );
        assert_eq!(
            effective_client_id_with(&custom, None).as_deref(),
            Some("222222222222222222")
        );
        assert_eq!(off_status_for_with(&custom, None), Status::Off);

        // An invalid custom app ID falls back to the built-in ID (or None without one).
        let invalid = DiscordOptions {
            custom_app_id: "not-a-snowflake".into(),
            ..Default::default()
        };
        assert_eq!(
            effective_client_id_with(&invalid, Some(BUILTIN_ID)).as_deref(),
            Some(BUILTIN_ID)
        );
        assert_eq!(effective_client_id_with(&invalid, None), None);
        assert_eq!(off_status_for_with(&invalid, None), Status::Unavailable);
    }

    #[test]
    fn changing_custom_app_id_clears_old_and_reconnects_with_new_id() {
        let mut r = rig(true, DiscordOptions::default());
        r.send(Msg::Show(np("a", true)), 0);
        assert_eq!(r.fake.seen().connected_ids, [BUILTIN_ID]);
        assert_eq!(r.sets(), 1);
        assert_eq!(r.clears(), 0);

        let custom = DiscordOptions {
            custom_app_id: "222222222222222222".into(),
            ..Default::default()
        };
        r.send(Msg::Options(custom), 5);
        assert_eq!(r.clears(), 1, "cleared activity on the old connection");
        assert_eq!(
            r.fake.seen().connected_ids,
            [BUILTIN_ID, "222222222222222222"]
        );
        assert_eq!(r.sets(), 2, "re-sent current track on the new connection");
        assert_eq!(r.w.status, Some(Status::Connected));

        // Clearing back to default reconnects with the compiled-in ID.
        r.send(Msg::Options(DiscordOptions::default()), 10);
        assert_eq!(r.clears(), 2);
        assert_eq!(
            r.fake.seen().connected_ids,
            [BUILTIN_ID, "222222222222222222", BUILTIN_ID]
        );
        assert_eq!(r.sets(), 3);
    }

    #[test]
    fn custom_app_id_works_without_compiled_in_client_id() {
        let custom = DiscordOptions {
            custom_app_id: "333333333333333333".into(),
            ..Default::default()
        };
        let mut r = rig_with(true, custom, None);
        r.send(Msg::Show(np("a", true)), 0);
        assert_eq!(r.fake.seen().connected_ids, ["333333333333333333"]);
        assert_eq!(r.sets(), 1);
        assert_eq!(r.w.status, Some(Status::Connected));

        // Switching to another custom ID without a built-in ID still reconnects cleanly.
        let other = DiscordOptions {
            custom_app_id: "444444444444444444".into(),
            ..Default::default()
        };
        r.send(Msg::Options(other), 5);
        assert_eq!(r.clears(), 1);
        assert_eq!(
            r.fake.seen().connected_ids,
            ["333333333333333333", "444444444444444444"]
        );
        assert_eq!(r.sets(), 2);
    }

    #[test]
    fn discord_replaces_an_old_line_after_a_seek_without_timestamps() {
        for (options, duration) in [
            (
                DiscordOptions {
                    time: DiscordTime::Off,
                    ..live()
                },
                Some(Duration::from_secs(200)),
            ),
            (live(), None),
        ] {
            let mut r = rig(true, options);
            let mut song = np("a", true);
            song.duration = duration;
            r.paced(Msg::Show(song.clone()), 0, 1);
            r.paced(Msg::Lyric(Some(verse("a"))), 1, 16_000);
            assert_eq!((r.sets(), r.w.shown_lyric), (LYRIC_LIMIT, true));
            let mut seeked = song;
            seeked.position = Duration::ZERO;
            let wall = SystemTime::UNIX_EPOCH + Duration::from_secs(16);
            r.w.handle(Msg::Show(seeked), r.at(16), wall);
            r.paced(Msg::Lyric(Some(verse("a"))), 16_000, 18_001);
            assert_eq!((r.sets(), r.profile()), (LIMIT, "Song a"));
            assert!(!r.w.shown_lyric);
            check_limit(&r);
        }

        // Without lyrics and No time, seeking must still not waste an update.
        let mut r = rig(
            true,
            DiscordOptions {
                time: DiscordTime::Off,
                ..Default::default()
            },
        );
        r.paced(Msg::Show(np("a", true)), 0, 1);
        let mut seeked = np("a", true);
        seeked.position = Duration::from_secs(90);
        r.paced(Msg::Show(seeked), 5_000, 10_000);
        assert_eq!(r.sets(), 1);
    }

    #[test]
    fn discord_moves_to_the_next_song_after_an_unanswered_first_lyric() {
        // Song A shown, then its first lyric goes unanswered, then Song B arrives with lyrics.
        let mut r = rig(true, live());
        r.paced(Msg::Show(np("a", true)), 0, 1);
        r.fake.seen().silent = true;
        r.paced(Msg::Lyric(Some(verse("a"))), 1, 5_100);
        assert_eq!((r.w.silent, r.w.shown_lyric), (1, false));
        assert!(r.w.unanswered.as_ref().is_some_and(|u| u.lyric));

        r.fake.seen().silent = false;
        let wall = SystemTime::UNIX_EPOCH + Duration::from_secs(6);
        r.w.handle(Msg::Show(np("b", true)), r.at(6), wall);
        r.paced(Msg::Lyric(Some(verse("b"))), 6_000, 8_100);
        assert!(
            r.profile().starts_with("Song b"),
            "expected Song b, got {:?}",
            r.profile()
        );
        assert_eq!(
            r.w.shown_song.as_ref().map(|c| c.details.as_str()),
            Some("Song b")
        );
        check_limit(&r);

        // Same song with another line still respects ANSWER_REST while unanswered.
        let mut r = rig(true, live());
        r.fake.seen().silent = true;
        let wall = SystemTime::UNIX_EPOCH;
        r.w.handle(Msg::Show(np("a", true)), r.at(0), wall);
        r.paced(Msg::Lyric(Some(verse("a"))), 0, 100);
        assert_eq!((r.sets(), r.w.silent), (1, 1));
        assert!(r.w.shown.is_none());
        r.fake.seen().silent = false;
        r.advance(r.at(0) + Duration::from_millis(100), r.at(5));
        assert_eq!(r.sets(), 1, "same song stays on ANSWER_REST");
        // Changing to Song B moves on well before ANSWER_REST (10 s) expires.
        let wall = SystemTime::UNIX_EPOCH + Duration::from_secs(5);
        r.w.handle(Msg::Show(np("b", true)), r.at(5), wall);
        r.paced(Msg::Lyric(Some(verse("b"))), 5_000, 6_100);
        assert!(
            r.profile().starts_with("Song b"),
            "expected Song b before ANSWER_REST, got {:?}",
            r.profile()
        );
        assert_eq!(
            r.w.shown_song.as_ref().map(|c| c.details.as_str()),
            Some("Song b")
        );
        check_limit(&r);
    }

    #[test]
    fn discord_refused_cover_replacement_uses_free_slot_and_does_not_re_debounce() {
        let bad = "https://lh3.googleusercontent.com/bad=w544-h544-l90-rj";
        let fallback = "https://i.ytimg.com/vi/b/hqdefault.jpg";

        // Fourth update's cover refused while the fifth slot is free (even without a lyric
        // making the update urgent): fallback uses the free 5th slot at once.
        let mut r = rig(true, DiscordOptions::default());
        r.paced(Msg::Show(np("a1", true)), 0, 1);
        r.paced(Msg::Show(np("a2", true)), 2_000, 3_100);
        r.paced(Msg::Show(np("a3", true)), 5_000, 7_100);
        assert_eq!(r.sets(), 3);
        r.fake.seen().refuse_image = Some(bad.into());
        let mut b = np("b", true);
        b.art_url = Some("https://lh3.googleusercontent.com/bad=w544-h544".into());
        r.paced(Msg::Show(b.clone()), 11_000, 13_100);
        assert_eq!(r.profile(), "Song b");
        assert_eq!(
            r.w.shown.as_ref().and_then(|c| c.image.as_deref()),
            Some(fallback)
        );
        check_limit(&r);

        // Fifth update's cover refused: stale lyric clears without a 6th update, and the
        // fallback goes out as soon as the 20 s budget opens (no extra REST*2 debounce).
        let mut r = rig(true, live());
        r.paced(Msg::Show(np("a", true)), 0, 1);
        r.paced(Msg::Lyric(Some(verse("a"))), 1, 16_000);
        assert_eq!((r.sets(), r.w.shown_lyric), (LYRIC_LIMIT, true));
        r.fake.seen().refuse_image = Some(bad.into());
        r.paced(Msg::Show(b), 16_000, 18_100);
        assert!(!r.w.shown_lyric, "stale lyric must not linger");
        assert_eq!(r.sets(), LIMIT);
        r.advance(
            r.t0 + Duration::from_millis(18_100),
            r.t0 + Duration::from_millis(20_001),
        );
        assert_eq!(r.profile(), "Song b");
        assert_eq!(
            r.w.shown.as_ref().and_then(|c| c.image.as_deref()),
            Some(fallback)
        );
        check_limit(&r);
    }

    #[test]
    fn discord_overlapping_workers_share_one_budget_and_silent_clears_back_off() {
        // Two overlapping workers sharing one budget must stay within Discord's 5/20s limit.
        let shared = Arc::new(Mutex::new(Budget::default()));
        let mut r1 = rig(true, live());
        r1.w.pace.budget = shared.clone();
        r1.paced(Msg::Show(np("a", true)), 0, 1);
        r1.paced(Msg::Lyric(Some(verse("a"))), 1, 16_000);
        assert_eq!(r1.sets(), LYRIC_LIMIT);

        let mut r2 = rig(true, live());
        r2.w.pace.budget = shared.clone();
        r2.fake = r1.fake.clone();
        r2.w.connector = r1.fake.clone();
        r2.w.link = Some(r1.fake.clone());
        r2.t0 = r1.t0;

        // Worker 1 quits and clears (5th update) while Worker 2 starts showing Song b.
        r1.fake.seen().now = Some(r1.at(16));
        r1.w.finish(r1.at(16));
        assert_eq!(r1.clears(), 1);
        r2.paced(Msg::Show(np("b", true)), 16_000, 19_000);
        assert_eq!(r2.sets(), LYRIC_LIMIT, "budget full until 20 s");
        // Worker 2 keeps the 5th slot in reserve until the 2nd update expires at 25 s.
        r2.advance(r2.at(19), r2.at(24));
        assert_eq!(r2.sets(), LYRIC_LIMIT);
        r2.advance(r2.at(24), r2.at(26));
        assert_eq!(r2.profile(), "Song b");
        check_limit(&r2);

        // Two unanswered clears in a row trigger backoff instead of spinning with retry_at = None.
        let mut r = rig(true, DiscordOptions::default());
        r.send(Msg::Show(np("a", true)), 0);
        r.fake.seen().silent = true;
        r.send(Msg::Clear, 1);
        assert!(r.w.link.is_none());
        assert_eq!(
            r.w.retry_at, None,
            "first unanswered clear allows immediate reconnect"
        );
        r.fake.seen().silent = false;
        r.send(Msg::Show(np("b", true)), 2);
        assert_eq!(r.w.silent, 0);
        // Now two unanswered clears in a row (e.g. via Check when idle).
        let mut r = rig(true, DiscordOptions::default());
        r.fake.seen().silent = true;
        r.send(Msg::Check, 1);
        assert_eq!((r.w.silent, r.w.retry_at), (1, None));
        r.send(Msg::Connect, 2);
        r.send(Msg::Check, 3);
        assert_eq!(r.w.silent, 2);
        assert_eq!(r.w.retry_at, Some(r.at(3) + LIMIT_TIME));
    }
}
