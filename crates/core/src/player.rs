//! The player state machine. Pure: inputs in, effects out, no I/O and no clock
//! (`Input::Tick` brings the time). The app's controller runs the effects and feeds back
//! what happened.
//!
//! Track ids in `Resolve`, `Load` and `Preload` are the ids actually played: a music
//! video's song version when "prefer song versions" is on, so `Resolved` answers with that
//! id too.

mod episodes;
mod live;
use crate::live::LiveState;
use crate::radio::RadioPage;
pub use episodes::{EpisodeMarks, EpisodeProgress, PLAYBACK_SPEEDS, SIGNED_OUT, SPEED_RANGE};

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use crate::failure::{FailKind, Failure, RECENT_RATE_LIMIT, StopCause, stop_cause};
use crate::filters::ListenFilters;
pub use crate::model::ListEnd;
use crate::model::{LikeStatus, RepeatMode, Session, SessionPosition, Track, TrackId, VideoType};
use crate::queue::{BackAction, EntryId, Queue};
use crate::scrobble::{ScrobbleTracker, eligible, heard_threshold};

/// Playback stops after this many tracks in a row fail to resolve or play. Songs YouTube
/// refuses (`FailKind::Refused`) don't count: the player passes over them and plays on.
const MAX_FAILURES: usize = 3;
/// It stops after this many refused songs in a row, though: then YouTube likely refuses
/// every song for a while (as for a few minutes on 2026-11-11), and a radio would otherwise
/// fetch continuation after continuation of songs refused too.
const MAX_REFUSED: usize = 10;
/// A URL this close to its expiry is resolved again before it's loaded or resumed.
const EXPIRY_MARGIN: Duration = Duration::from_secs(30);
/// While playing or loading, a changed session is saved this often (from `Tick`). Paused
/// or stopped, a change is saved on the next tick.
const PERSIST_EVERY: Duration = Duration::from_secs(10);
/// How long another song or a seek rests before it's saved. Under two of the controller's
/// ticks, so the second tick after it saves it; Next pressed again and again, or a seek key
/// held, is one save at the end.
const CHOICE_RESTS: Duration = Duration::from_millis(200);
/// An expired URL is re-resolved at most this many times in a row before the track counts
/// as failed, so a URL that never works can't loop.
const MAX_EXPIRED_RETRIES: u32 = 2;
/// How often the controller ticks (`Player::next_tick`): while something waits for the
/// position, and through the middle of a song.
pub const TICK: Duration = Duration::from_millis(250);
pub const SLOW_TICK: Duration = Duration::from_secs(1);
/// Play time counted for one tick at most (ticks come every 250 ms or second), so a suspended
/// process or a clock jump doesn't count as listening.
const MAX_TICK_DELTA: Duration = Duration::from_secs(2);
/// "Fade on skip" fades over the crossfade's length, at most this long: a skip asks for the
/// next song now (`measurements/r74-crossfade-reference.md`).
const SKIP_FADE: Duration = Duration::from_secs(2);
/// The shortest crossfade, for one that starts late: after a seek into a song's last
/// seconds, or past where its music ends.
const MIN_FADE: Duration = Duration::from_secs(1);

/// The songs of a radio or of Autoplay that are not in the queue yet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum More {
    /// None are waited for.
    #[default]
    Nothing,
    Loading,
    /// They could not be had, or there were none. It is not asked again by itself.
    Failed,
}

/// How far to read ahead in a show, before Repeat could wrap the queue.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShowNeed {
    #[default]
    Enough,
    Prefetch,
    Continue,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    PlayRadio(RadioPage, usize),
    RadioLoaded(TrackId, RadioPage),
    TuneRadio(usize, RadioPage),
    PlayTracks {
        tracks: Vec<Track>,
        start: usize,
        radio: bool,
    },
    Toggle,
    Next,
    /// The room reports this song unplayable. A late report must respect a
    /// pause or stop, and an automatic skip keeps the host's failure count.
    SkipUnplayable,
    Previous,
    SeekTo(Duration),
    /// From the controller's timer (`Player::next_tick`): the engine's position and the wall
    /// clock. The timer runs only while `Player::needs_ticks()`; otherwise the controller sends one
    /// tick before and one after each other input, so the clock is current and a change
    /// (a pause, a seek while paused) is saved at once.
    Tick {
        position: Duration,
        now: SystemTime,
        /// Where the current song's music ends, when the engine has found out (its tail
        /// scan, while crossfade is on): a fade starts before that, not before trailing
        /// silence.
        music_end: Option<Duration>,
    },
    Resolved {
        id: TrackId,
        result: Result<StreamInfo, Failure>,
    },
    AudioStarted,
    Live(LiveState),
    AudioEnded,
    /// The current track played to its end and the engine went on into the one
    /// `Effect::JoinNext` named, with no gap.
    AudioJoined,
    /// The current stream's URL stopped working (HTTP 403): resolve again at the current
    /// position. Not counted as a failure, up to `MAX_EXPIRED_RETRIES` in a row.
    StreamExpired,
    /// Another format of this song is next, outside the expired address retry budget.
    FormatRefused,
    /// Forget the preload, spare and parked streams for these tracks and prepare
    /// the next one again. The current track plays on.
    StreamsDropped(Vec<TrackId>),
    /// As for StreamsDropped, but defer the next lookup until Play to avoid a loop.
    StreamRefusedAgain(TrackId),
    /// The current stream failed. Keep the final playhead for a retry on this track.
    AudioFailed {
        failure: Failure,
        position: Duration,
    },
    DeviceLost,
    /// Abandon a load without losing the position. Play starts a new lookup.
    CancelLoad,
    AuthExpired,
    /// Signed in again: the next `AuthExpired` prompts again.
    SignedIn,
    /// The answer to `FetchContinuation(seed)`: `(seed, tracks)`, empty on failure.
    /// Ignored unless `seed` is the request still pending.
    ContinuationLoaded(TrackId, Vec<Track>),
    Restore(Session),
    /// The bar's toggles. Shuffle reorders only what's upcoming; off restores the order.
    SetShuffle(bool),
    SetRepeat(RepeatMode),
    /// The playback settings changed.
    SetPrefs(PlaybackPrefs),
    /// Up next edits. Indices are into `Queue::upcoming()` and go up; out of range does
    /// nothing. The first of the moved ones ends up at `to` (`Queue::move_items`).
    MoveUpcoming {
        from: Vec<usize>,
        to: usize,
    },
    RemoveUpcoming(Vec<usize>),
    /// Play next on upcoming tracks: they move to the top and stop being autoplay
    /// tracks (`Queue::play_next_upcoming`).
    PlayNextUpcoming(Vec<usize>),
    ClearUpcoming,
    /// Asks again for the songs that go on after the queue, which could not be had
    /// (`More::Failed`).
    RetryContinuation,
    /// Takes back the last edit, if it added or removed songs, or moved several
    /// (`Queue::undo`).
    UndoUpcoming,
    /// Nobody can ask for that any more.
    ForgetUndo,
    /// The host's songs in place of all that is to come, for a guest of a room.
    FollowUpcoming(Vec<Track>),
    /// Right after the current track. On an empty queue it plays.
    PlayNext(Track),
    /// Play a previous occurrence now, keeping the entire upcoming queue.
    Replay(Track),
    /// A whole list, in order, following the last quick search pick if still upcoming.
    /// Otherwise right after the current track. On an empty queue the first one plays.
    PlayNextAll {
        tracks: Vec<Track>,
        after: Option<TrackId>,
    },
    /// At the end of the queue, before any autoplay tracks. On an empty queue the first one
    /// plays.
    Enqueue(Vec<Track>),
    /// Where the user put them: before the upcoming track at this index (`Queue::insert`), or
    /// where Add to queue puts them.
    Insert {
        tracks: Vec<Track>,
        row: Option<usize>,
    },
    /// More of the list that's playing, arrived after it started (`Queue::extend_list`):
    /// after its own upcoming tracks, or with `mix` (the list was shuffled) mixed in among
    /// them.
    ExtendList {
        tracks: Vec<Track>,
        mix: bool,
    },
    /// A page of the ordered show ending at this queue entry is on its way.
    ShowPage {
        last: EntryId,
        reading: bool,
    },
    /// Play the upcoming track at this index now; the ones before it go to history.
    SkipTo(usize),
    /// The account took a rating: every queue entry of the track gets it, so one disliked
    /// now is passed over when it comes round.
    SetLike(TrackId, LikeStatus),
    /// Forget ratings and library actions when the account changes.
    ClearQueueAccountData,
    /// Stop, and empty the whole queue: the song playing now and those played before too.
    /// Shuffle and repeat stay.
    Empty,
    /// Apply a host message's covers or a catalog reply as one queue update.
    /// No stream changes (`Queue::fill_details`).
    FillDetails {
        tracks: Vec<Track>,
        from_host: bool,
    },
    /// The song version of the music video `video`, found after it was queued: its entries
    /// still to come play the song (with "prefer song versions" on). The current one plays
    /// on as it started.
    SongVersion {
        video: TrackId,
        song: Track,
    },
    /// YouTube refuses to play this id (`true`, a `FailKind::Refused` the controller
    /// remembers), or played it after all (`false`). Moving on passes over the tracks it
    /// refuses, as over disliked ones: one the user starts directly is still tried.
    SetRefused(TrackId, bool),
    /// The listening filters changed (a blocked artist, "Skip explicit songs"). Moving on
    /// passes over the tracks they pick, as over disliked ones; one the user starts
    /// directly still plays.
    SetFilters(ListenFilters),
    /// The sleep timer: when the current song ends, move on to the next one paused instead
    /// of playing it, with no crossfade into it (`true`); once used, or `false`, songs play
    /// on as usual.
    PauseAtEnd(bool),
}

impl Input {
    /// Tracks entering the queue, excluding session restores and updates to existing entries.
    pub fn incoming_tracks_mut(&mut self) -> &mut [Track] {
        match self {
            Self::PlayTracks { tracks, .. }
            | Self::PlayNextAll { tracks, .. }
            | Self::Enqueue(tracks)
            | Self::Insert { tracks, .. }
            | Self::FollowUpcoming(tracks)
            | Self::ExtendList { tracks, .. }
            | Self::ContinuationLoaded(_, tracks) => tracks,
            Self::PlayRadio(page, _) | Self::RadioLoaded(_, page) | Self::TuneRadio(_, page) => {
                &mut page.tracks
            }
            Self::PlayNext(track) | Self::Replay(track) => std::slice::from_mut(track),
            _ => &mut [],
        }
    }
}

/// What core needs from a resolved stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamInfo {
    pub expires_at: SystemTime,
    pub duration: Option<Duration>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    StartLive(TrackId),
    Resolve(TrackId),
    /// Load the last stream resolved for `id` at `start`, paused.
    Load {
        id: TrackId,
        start: Duration,
    },
    /// Buffer the last stream resolved for `id`.
    Preload(TrackId),
    /// The preloaded `id` follows the current track with no gap (the album's next song):
    /// the engine goes on into it at the end and says so (`AudioJoined`) instead of
    /// ending. `None`: the current track ends as usual.
    JoinNext(Option<TrackId>),
    /// The engine went on into `id` with no gap (`AudioJoined`): it plays now, as after a
    /// `Load` and a `Play`, with nothing to send the engine.
    Joined(TrackId),
    /// Play the last stream resolved for `id` from its start without pausing: whatever
    /// still sounds fades out over `fade` while `id` fades in (equal power).
    Crossfade {
        id: TrackId,
        fade: Duration,
    },
    /// The track being left fades out over this, instead of pausing at once ("Fade on
    /// skip"); a `Crossfade` brings the next one in.
    FadeOut(Duration),
    Play,
    Pause,
    Seek(Duration),
    /// Fetch more radio tracks following `TrackId`; answer with `ContinuationLoaded` for
    /// the same id (empty on failure).
    FetchContinuation(TrackId),
    /// A queue entry became audible for the first time (also each Repeat One loop).
    TrackStarted(Track),
    /// The track, which started at the given time, has played past its scrobble threshold.
    /// Emitted once per `TrackStarted`, and only for tracks `scrobble::eligible` allows.
    Scrobble(Track, SystemTime),
    /// The track has played long enough to count as played (`scrobble::play_threshold`):
    /// once per `TrackStarted`, for any track.
    Played(Track),
    /// The track has really played (`scrobble::heard_threshold`): once per `TrackStarted`,
    /// for any track. The account's history learns from these.
    Heard(Track),
    /// A song heard at least `scrobble::heard_threshold` was left: the play record.
    Listened(Listen),
    /// Playback stopped after failures; the window says why in plain words.
    ShowError(Stop),
    ShowReauth,
    /// Moving on passed over songs YouTube refuses: the window says so, once a queue.
    SongsRefused,
    /// Settings ruled out every song on the final page.
    SongsSkipped,
    /// Save `Player::session()`.
    PersistSession,
    /// Status, current track or queue changed. Not sent for position updates.
    StateChanged,
}

/// How a song was left, for the play record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeftBy {
    /// It played to its end (also a crossfade, a gapless join, a Repeat One loop).
    Ended,
    Next,
    Previous,
    /// Another song or list was picked.
    Picked,
    /// It failed, or playback stopped.
    Stopped,
    /// The app quit (`Player::leave`).
    Quit,
}

/// One song's listen: from its start to when it was left.
#[derive(Clone, Debug, PartialEq)]
pub struct Listen {
    pub track: Track,
    pub started: SystemTime,
    /// The time spent listening: seeks, pauses and stalls not counted.
    pub heard: Duration,
    /// The song's time heard meanwhile: another than `heard` at another speed.
    pub song: Duration,
    pub left_by: LeftBy,
}

/// Why playback stopped: the cause, for the window's words, and the raw text of the last
/// failure, for the log only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stop {
    pub cause: StopCause,
    pub detail: String,
    /// False if a failure arrived after the listener had paused.
    pub was_playing: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Idle,
    Loading,
    Playing,
    Paused,
    Stopped(String),
}

/// From `Settings`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackPrefs {
    pub prefer_song_versions: bool,
    pub skip_non_music_in_radio: bool,
    pub scrobble_other_media: bool,
    /// What a list does when it runs out.
    pub list_end: ListEnd,
    /// Moving on (a track ends, Next, a continuation) passes over disliked tracks. One the
    /// user starts directly still plays, and Repeat One keeps playing it.
    pub skip_disliked: bool,
    /// How long the end of a song fades into the next; `None` is off. Never between songs
    /// of one album, with Repeat One, or at the end of the queue.
    pub crossfade: Option<Duration>,
    /// With crossfade on, Next, Previous and a click on another song fade too
    /// (`SKIP_FADE` at most) instead of cutting.
    pub fade_on_skip: bool,
    /// The playback speed in percent (100 is normal). Scrobbling counts the song's time
    /// heard, and a crossfade's length stays in listening time.
    pub speed_percent: u16,
}

impl PlaybackPrefs {
    /// How much of the song `listening` plays at the speed (exact at 100 %).
    fn song_time(&self, listening: Duration) -> Duration {
        listening * u32::from(self.speed_percent.max(1)) / 100
    }

    /// How long listening to `song` of the song takes at the speed.
    fn listening_time(&self, song: Duration) -> Duration {
        song * 100 / u32::from(self.speed_percent.max(1))
    }
}

/// Where the current track is in being made playable.
#[derive(Clone, Debug, PartialEq)]
enum Phase {
    /// Nothing loaded in the engine for the current track.
    Empty,
    /// The last track was left. Wait for more songs from the service or the listener.
    WaitingForContinuation,
    /// Waiting for `Resolved { id }`, then load at `start`.
    Resolving { id: TrackId, start: Duration },
    /// `Load` was emitted. `started` once the engine reported `Started` for that load.
    /// `crossfaded` when a `Crossfade` brought it in: until it starts, an `AudioEnded` is
    /// the previous track's.
    Loaded {
        id: TrackId,
        started: bool,
        crossfaded: bool,
    },
}

/// The next track's stream, resolved ahead of time.
#[derive(Clone, Debug, PartialEq)]
enum Preload {
    /// Not requested for the current track yet.
    Idle,
    /// No playable entry ahead. Another clock tick cannot change that.
    NoNext,
    Requested(TrackId),
    Ready(TrackId, StreamInfo),
    /// Requested for this id and failed, or it's the current track (Repeat One). Not
    /// retried while that id stays next.
    Done(TrackId),
}

/// A refusal belongs to the playback ID, even after it moves to another
/// place in the queue. A reply can arrive before the first clock tick.
struct Limit {
    at: Option<SystemTime>,
    failure: Failure,
}

impl Limit {
    fn recent(&self, now: SystemTime) -> bool {
        self.at.is_none_or(|at| {
            now.duration_since(at)
                .is_ok_and(|age| age < RECENT_RATE_LIMIT)
        })
    }
}

/// A page of skipped songs can change the last track id without giving
/// the listener anything to play. Don't keep asking after each new id.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FilteredTail {
    Ready,
    Asked,
    Explain,
    Told,
}

pub struct Player {
    prefs: PlaybackPrefs,
    episodes: episodes::Episodes,
    queue: Queue,
    status: Status,
    live: Option<LiveState>,
    position: Duration,
    /// The latest `Tick` time.
    now: Option<SystemTime>,
    /// Where the music of the song playing ends, from the latest `Tick`.
    music_end: Option<Duration>,
    phase: Phase,
    /// The stream loaded (or last loaded) for the current track.
    stream: Option<(TrackId, StreamInfo)>,
    /// The stream of the track played before the current one, so Previous back to it
    /// needs no resolve. One entry only.
    spare: Option<(TrackId, StreamInfo)>,
    /// Play once loaded; false when paused or while restoring.
    play_intent: bool,
    /// The next load of the current track fades it in over this ("Fade on skip"), instead
    /// of starting it with a cut.
    fade_in: Option<Duration>,
    /// `TrackStarted` was sent for the current queue entry.
    announced: bool,
    /// Oldest first, until a song plays through or is heard long enough (`Effect::Heard`).
    /// First sound alone would let short broken tracks take turns starting forever.
    failures: Vec<FailKind>,
    /// The play ids YouTube refuses (`Input::SetRefused`).
    refused: HashSet<TrackId>,
    /// `Input::SetFilters`.
    filters: ListenFilters,
    /// Moving on passed over a refused song, or one failed so (`Effect::SongsRefused`);
    /// `told_refused`: the window was told this queue.
    passed_refused: bool,
    told_refused: bool,
    expired_retries: u32,
    format_retries: u32,
    /// One fresh stream address per play, independent of expired URL retries.
    server_retried: bool,
    limits: HashMap<TrackId, Limit>,
    preload: Preload,
    /// The original wait token and the tail after any ordered extensions.
    show_page: Option<(EntryId, EntryId)>,
    /// The unshuffled queue tail when the last playable track ended naturally,
    /// so a show-page wait arriving just after `AudioEnded` still continues.
    show_ended: Option<EntryId>,
    /// A preloaded stream whose track stopped being next after a queue edit, kept in case
    /// it comes back (Repeat One and off again, an undone move). One entry only.
    parked: Option<(TrackId, StreamInfo)>,
    /// Shuffles so far, mixed into the seed so turning shuffle on again reorders anew.
    shuffles: u64,
    continuation_pending: bool,
    /// The last track a continuation was requested for, so an empty answer isn't re-asked.
    continuation_for: Option<TrackId>,
    filtered_tail: FilteredTail,
    shuffle: bool,
    repeat: RepeatMode,
    auth_expired: bool,
    last_persist: Option<SystemTime>,
    /// The session changed since the last `PersistSession`.
    unsaved: bool,
    /// Another song or a seek waits for its own save (`CHOICE_RESTS`).
    choice: Choice,
    scrobble: ScrobbleTracker,
    /// The same play time, counted to `scrobble::play_threshold`.
    plays: ScrobbleTracker,
    /// The same play time, counted to `scrobble::heard_threshold`.
    heard: ScrobbleTracker,
    /// The current song's listen, counted until it's left.
    listening: Option<Listen>,
    /// The current track started before any tick; `start` the tracker on the next one.
    scrobble_start_pending: bool,
    /// `Input::PauseAtEnd`: the current song's end pauses.
    pause_at_end: bool,
    /// The track the engine was last told to join on with no gap (`Effect::JoinNext`).
    join: Option<TrackId>,
    /// `Player::stall`.
    stalled: bool,
    /// `Player::rules`.
    rules: u64,
    /// Crossfade came on during this song and the fade's start hasn't been seen to lie ahead
    /// yet: past it, the song ends without one rather than with what's left of it.
    crossfade_late: bool,
}

impl Player {
    pub fn new(prefs: PlaybackPrefs) -> Player {
        let mut queue = Queue::new();
        queue.set_list_end(prefs.list_end);
        Player {
            prefs,
            episodes: episodes::Episodes::default(),
            queue,
            status: Status::Idle,
            live: None,
            position: Duration::ZERO,
            now: None,
            music_end: None,
            phase: Phase::Empty,
            stream: None,
            spare: None,
            play_intent: false,
            fade_in: None,
            announced: false,
            failures: Vec::new(),
            refused: HashSet::new(),
            filters: ListenFilters::default(),
            passed_refused: false,
            told_refused: false,
            expired_retries: 0,
            format_retries: 0,
            server_retried: false,
            limits: HashMap::new(),
            preload: Preload::Idle,
            show_page: None,
            show_ended: None,
            parked: None,
            shuffles: 0,
            continuation_pending: false,
            continuation_for: None,
            filtered_tail: FilteredTail::Ready,
            shuffle: false,
            repeat: RepeatMode::Off,
            auth_expired: false,
            last_persist: None,
            unsaved: false,
            choice: Choice::Saved,
            scrobble: ScrobbleTracker::default(),
            plays: ScrobbleTracker::plays(),
            heard: ScrobbleTracker::heard(),
            listening: None,
            scrobble_start_pending: false,
            pause_at_end: false,
            join: None,
            stalled: false,
            rules: 0,
            crossfade_late: false,
        }
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    pub fn queue(&self) -> &Queue {
        &self.queue
    }

    /// Next on a broadcast needs an actual successor, even with repeat
    /// or autoplay on. A song still follows the list's end policy.
    pub fn can_next(&self) -> bool {
        self.live.is_none() || !self.queue.upcoming().is_empty()
    }

    /// Previous can restart a song, but a broadcast has no beginning to seek to.
    pub fn can_previous(&self) -> bool {
        self.live.is_none() || self.queue.previous().is_some()
    }

    pub fn position(&self) -> Duration {
        self.position
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    pub fn repeat(&self) -> RepeatMode {
        self.repeat
    }

    /// Whether to show the player as playing: it's audible, or loading with the intent to
    /// play (after Next, Previous or a new queue). A pause during loading clears it.
    pub fn wants_play(&self) -> bool {
        match self.status {
            Status::Playing => true,
            Status::Loading => self.play_intent,
            _ => false,
        }
    }

    /// The track id the current slot is waiting on a stream resolve for, if any (even while
    /// paused during a resolve).
    pub fn resolving(&self) -> Option<&TrackId> {
        match &self.phase {
            Phase::Resolving { id, .. } => Some(id),
            _ => None,
        }
    }

    /// Hints and import previews also ask for streams while ticks are stopped.
    pub fn rate_limit(&self, id: &TrackId, now: SystemTime) -> Option<&Failure> {
        let limit = self.limits.get(id)?;
        limit.recent(now).then_some(&limit.failure)
    }

    /// A row or preview supplies the time even when playback ticks are stopped.
    /// Otherwise the player uses the last tick, or dates the reply at the next.
    pub fn note_rate_limit(&mut self, id: TrackId, at: Option<SystemTime>, failure: Failure) {
        if let Some(now) = at {
            self.expire_limits(now);
        }
        // Answering from this table must not restart the five seconds.
        self.limits.entry(id).or_insert(Limit {
            at: at.or(self.now),
            failure,
        });
    }

    fn expire_limits(&mut self, now: SystemTime) {
        self.limits.retain(|_, limit| {
            limit.at.get_or_insert(now);
            limit.recent(now)
        });
    }

    /// A lookup stays useful while this song is loading, while its preload is
    /// pending, or when Previous has put the song back at the front of Up next.
    pub fn wants_resolve(&self, id: &TrackId) -> bool {
        self.resolving() == Some(id)
            || matches!(&self.preload, Preload::Requested(next) if next == id)
            || (self.live.is_none()
                && self.phase != Phase::Empty
                && self
                    .next_track()
                    .is_some_and(|t| !t.is_live() && played_as(self.prefs, t) == id))
    }

    /// Whether the current track may still switch to its song version: it is still waiting on
    /// its initial resolve at the start, before anything has been announced or played. A
    /// mid-song re-resolve (after stream expiry or a seek) never switches.
    pub fn can_switch_current(&self, id: &TrackId) -> bool {
        !self.announced
            && self.position.is_zero()
            && self.listening.is_none()
            && matches!(&self.phase, Phase::Resolving { id: r, start } if r == id && start.is_zero())
    }

    /// The sound stands still while it should play (a download that hangs), or goes on:
    /// what nobody hears doesn't count as listened. Told right after a tick, which counts
    /// the time until then.
    pub fn stall(&mut self, on: bool) {
        self.stalled = on;
    }

    /// Whether the current song's end will pause (`Input::PauseAtEnd`), until it does.
    pub fn pauses_at_end(&self) -> bool {
        self.pause_at_end
    }

    /// Whether the controller's timer must keep sending `Tick`: the position advances, a
    /// track is being loaded, or the next one is still to be preloaded. Paused, idle or
    /// stopped, nothing changes between inputs, so no ticks are needed.
    pub fn needs_ticks(&self) -> bool {
        matches!(self.status, Status::Playing | Status::Loading)
    }

    /// How long after the last `Tick` the next one is due. In the middle of a song nothing
    /// waits for one but the save of its place, so they come slower there.
    pub fn next_tick(&self) -> Duration {
        if self.live.is_some() && !self.unsaved {
            return SLOW_TICK;
        }
        let steady = self.status == Status::Playing
            && matches!(self.phase, Phase::Loaded { started: true, .. })
            && !self.stalled
            && !self.scrobble_start_pending
            && matches!(self.choice, Choice::Saved)
            && self.preload != Preload::Idle
            && !self.near_the_end();
        let (true, Some(now), Some(saved)) = (steady, self.now, self.last_persist) else {
            return TICK;
        };
        PERSIST_EVERY
            .saturating_sub(now.duration_since(saved).unwrap_or(PERSIST_EVERY))
            .clamp(TICK, SLOW_TICK)
    }

    /// Whether the song ends, or fades into the next one, within two slow ticks, as far as
    /// its length is known.
    fn near_the_end(&self) -> bool {
        let Some(length) = self.stream.as_ref().and_then(|(_, info)| info.duration) else {
            return true;
        };
        let end = self.music_end.map_or(length, |m| m.min(length));
        let fade = self.prefs.crossfade.unwrap_or_default();
        self.position + self.prefs.song_time(fade + 2 * SLOW_TICK) >= end
    }

    /// The state to persist: the whole queue (history included), the position and modes.
    /// Shares the queue's entries until the next edit, just like the window.
    pub fn session(&self) -> Session {
        let p = self.session_position();
        // Songs that rest are saved in their places. `restore` lets them rest again.
        let awake = self.queue.awake();
        let queue = awake.as_ref().unwrap_or(&self.queue);
        let mut session = Session {
            tuning: queue.saved_tuning(),
            queue: queue.shared().0,
            continued: queue.continuation_indices(),
            picked: queue.picked_indices(),
            promised: queue.promised_indices(),
            queued: queue.queued_indices(),
            index: p.index,
            position_ms: p.position_ms,
            radio: p.radio,
            shuffle: p.shuffle,
            repeat: p.repeat,
        };
        session.omit_stations(queue.stations());
        session
    }

    fn waiting_for_show_page(&self) -> bool {
        self.phase == Phase::WaitingForContinuation && self.waiting_for_show()
    }

    /// With one playable episode left, read one page. Only keep reading
    /// when playback needs the next episode.
    pub fn show_need(&self) -> ShowNeed {
        let playable = self
            .queue
            .upcoming()
            .iter()
            .filter(|t| !self.passes_over(t));
        match playable.take(2).count() {
            0 if self.wants_play() || self.waiting_for_show_page() => ShowNeed::Continue,
            0 | 1 => ShowNeed::Prefetch,
            _ => ShowNeed::Enough,
        }
    }

    /// The session without its queue, which is the same while `Queue::revision` is.
    pub fn session_position(&self) -> SessionPosition {
        // A completed episode can still be current while its show's next page loads.
        let finished = self.status == Status::Idle || self.waiting_for_show_page();
        let (tracks, index) = self.queue.all();
        let stations = self.queue.stations();
        let mut index = index - stations.partition_point(|&i| i < index);
        if self.live.is_some() {
            // Resume on the following song, or the preceding one at the end.
            index = index.min((tracks.len() - stations.len()).saturating_sub(1));
        }
        SessionPosition {
            index,
            position_ms: if finished && self.queue.current().is_some_and(|t| self.episodes.local(t))
            {
                0
            } else {
                self.position.as_millis() as u64
            },
            radio: self.is_radio(),
            shuffle: self.shuffle,
            repeat: self.repeat,
        }
    }

    pub fn handle(&mut self, mut input: Input) -> Vec<Effect> {
        if (matches!(input, Input::Next) && !self.can_next())
            || (matches!(input, Input::Previous) && !self.can_previous())
        {
            return Vec::new();
        }
        let mut out = Vec::new();
        let position = self.position;
        let playing_on = self.wants_play() && !self.pause_at_end;
        if self.prefs.prefer_song_versions {
            for t in input.incoming_tracks_mut() {
                if t.song_version().is_some() {
                    t.swap_version();
                }
            }
        }
        let undoable = self.queue.offer();
        let leaves_undo = self.prepare_undo(&input);
        // A restored session is the one on disk. Any other input that did something may
        // have changed it (on the safe side: a spurious save is cheap); a tick changes it
        // only by moving the position.
        let restore = matches!(input, Input::Restore(_));
        let may_change = !matches!(input, Input::Tick { .. });
        if may_change && self.preload == Preload::NoNext {
            // A continuation, rating, filter or other input can make a track playable.
            self.preload = Preload::Idle;
        }
        if !matches!(
            input,
            Input::Tick { .. }
                | Input::ShowPage { .. }
                | Input::SetRefused(..)
                | Input::SetFilters(_)
                | Input::SetLike(..)
                | Input::SongVersion { .. }
                | Input::Resolved { .. }
                | Input::StreamsDropped(_)
                | Input::StreamRefusedAgain(_)
                | Input::AuthExpired
                | Input::SignedIn
                | Input::ForgetUndo
                | Input::AudioEnded
        ) {
            self.show_ended = None;
        }
        match input {
            Input::PlayTracks {
                tracks,
                start,
                radio,
            } => self.play_tracks(tracks, start, radio, &mut out),
            Input::PlayRadio(page, start) => {
                self.play_tracks(page.tracks, start, true, &mut out);
                self.queue.set_tuning(page.tuning);
            }
            Input::RadioLoaded(seed, page) => self.continuation_loaded(seed, page, &mut out),
            Input::TuneRadio(choice, mut page) => {
                self.filter_radio(&mut page.tracks);
                if self.queue.tune(choice, page) {
                    self.continuation_pending = false;
                    self.continuation_for = None;
                    self.filtered_tail = FilteredTail::Ready;
                    self.finish_wait(&mut out);
                    self.queue_edited(&mut out);
                }
            }
            Input::Toggle => self.toggle(&mut out),
            Input::Next => self.next(true, &mut out),
            Input::SkipUnplayable => self.next(false, &mut out),
            Input::Previous => self.previous(&mut out),
            Input::SeekTo(to) => self.seek(to, &mut out),
            Input::Tick {
                position,
                now,
                music_end,
            } => self.tick(position, now, music_end, &mut out),
            Input::Resolved { id, result } => self.resolved(id, result, &mut out),
            Input::Live(state) => self.live_update(state, &mut out),
            Input::AudioStarted => self.audio_started(&mut out),
            Input::AudioEnded if self.live.is_some() => {
                self.live_update(LiveState::Ended, &mut out)
            }
            Input::AudioFailed { .. } if self.live.is_some() => {
                self.live_update(LiveState::Unavailable, &mut out)
            }
            Input::AudioEnded => self.audio_ended(&mut out),
            Input::AudioJoined => self.audio_joined(&mut out),
            Input::StreamExpired | Input::FormatRefused => {
                self.stream_expired(matches!(input, Input::StreamExpired), &mut out)
            }
            Input::StreamsDropped(ids) => self.streams_dropped(&ids, true, &mut out),
            Input::StreamRefusedAgain(id) => self.streams_dropped(&[id], false, &mut out),
            Input::AudioFailed { failure, position } => {
                if let Phase::Loaded { id, .. } = &self.phase {
                    if failure.kind == FailKind::RateLimited {
                        self.note_rate_limit(id.clone(), None, failure.clone());
                    }
                    self.follow_position(position);
                    if failure.kind == FailKind::StreamServer
                        && self.play_intent
                        && !self.server_retried
                    {
                        self.server_retried = true;
                        self.reload_stream(&mut out);
                    } else {
                        self.fail(failure, &mut out);
                    }
                }
            }
            Input::DeviceLost => self.interrupt(&mut out),
            Input::CancelLoad => {
                if self.status == Status::Loading {
                    self.phase = Phase::Empty;
                    self.stream = None;
                    self.interrupt(&mut out);
                }
            }
            Input::AuthExpired => {
                if !self.auth_expired {
                    self.auth_expired = true;
                    out.push(Effect::ShowReauth);
                }
            }
            Input::SignedIn => self.auth_expired = false,
            Input::ContinuationLoaded(seed, tracks) => {
                self.continuation_loaded(seed, RadioPage::from(tracks), &mut out)
            }
            Input::Restore(session) => self.restore(session, &mut out),
            Input::SetShuffle(on) => {
                self.shuffle = on;
                let seed = self.shuffle_seed();
                self.queue.set_shuffle(on, seed);
                self.queue_edited(&mut out);
            }
            Input::SetRepeat(mode) => {
                self.repeat = mode;
                self.queue.set_repeat(mode);
                self.settle_continuing(&mut out);
                self.queue_edited(&mut out);
            }
            Input::SetPrefs(prefs) => {
                let old = self.prefs;
                self.prefs = prefs;
                self.rules += u64::from(prefs != old);
                self.crossfade_late |= prefs.crossfade.is_some() && old.crossfade.is_none();
                let filters_changed = prefs.skip_disliked != old.skip_disliked
                    || prefs.skip_non_music_in_radio != old.skip_non_music_in_radio;
                if filters_changed {
                    self.allow_filtered_refill();
                }
                if prefs.prefer_song_versions != old.prefer_song_versions
                    && self.queue.set_versions(prefs.prefer_song_versions)
                {
                    // The tracks to come; the current one plays on as it is.
                    self.queue_edited(&mut out);
                }
                if prefs.list_end != old.list_end {
                    self.queue.set_list_end(prefs.list_end);
                    self.settle_continuing(&mut out);
                    self.queue_edited(&mut out);
                } else if filters_changed {
                    self.replan_after_filter(&mut out);
                }
            }
            // These change nothing.
            Input::MoveUpcoming { .. }
            | Input::RemoveUpcoming(_)
            | Input::PlayNextUpcoming(_)
            | Input::ClearUpcoming
                if leaves_undo => {}
            Input::MoveUpcoming { from, to } => {
                // One song goes back the way it came.
                let undoable = from.len() > 1;
                self.edit(undoable, |queue| queue.move_items(&from, to), &mut out);
            }
            Input::RemoveUpcoming(gone) => {
                self.edit(true, |queue| queue.remove_items(&gone), &mut out);
            }
            Input::PlayNextUpcoming(from) => {
                // Nothing to undo where they come next already.
                let moves = from.last().is_some_and(|&last| last >= from.len());
                let undoable = moves && from.len() > 1;
                self.edit(undoable, |queue| queue.play_next_upcoming(&from), &mut out);
            }
            Input::ClearUpcoming => {
                let clear = |queue: &mut Queue| {
                    queue.clear_upcoming();
                    true
                };
                self.edit(true, clear, &mut out);
            }
            Input::RetryContinuation => {
                if !self.continuation_pending {
                    self.continuation_for = None;
                    self.request_continuation(&mut out, true);
                }
            }
            Input::UndoUpcoming => {
                let before = self.queue.saved_tuning();
                if self.queue.undo() {
                    if self.queue.saved_tuning() != before {
                        self.continuation_pending = false;
                        self.continuation_for = None;
                        self.filtered_tail = FilteredTail::Ready;
                        self.finish_wait(&mut out);
                    }
                    self.queue_edited(&mut out);
                }
            }
            Input::ForgetUndo => {}
            Input::FollowUpcoming(tracks) => {
                let empty = self.queue.current().is_none();
                self.queue.follow_host(tracks);
                self.added(empty, &mut out);
            }
            Input::Replay(track) => {
                let empty = self.queue.current().is_none();
                self.queue.play_next(track);
                if empty {
                    self.added(true, &mut out);
                } else {
                    // One edit. Don't start a preload or publish an intermediate queue.
                    self.skip_to(0, &mut out);
                    out.push(Effect::PersistSession);
                }
            }
            Input::PlayNext(track) => self.add(|queue| queue.play_next(track), &mut out),
            Input::PlayNextAll { tracks, after } if !tracks.is_empty() => {
                self.add(
                    |queue| queue.play_next_all(tracks, after.as_ref()),
                    &mut out,
                );
            }
            Input::Enqueue(tracks) if !tracks.is_empty() => {
                self.add(|queue| queue.enqueue(tracks), &mut out);
            }
            Input::Insert { tracks, row } if !tracks.is_empty() => {
                let insert = |queue: &mut Queue| match row {
                    Some(row) => queue.insert(tracks, row),
                    None => queue.enqueue(tracks),
                };
                self.add(insert, &mut out);
            }
            Input::PlayNextAll { .. } | Input::Enqueue(_) | Input::Insert { .. } => {}
            Input::ExtendList { tracks, mix } => {
                if !tracks.is_empty() {
                    let empty = self.queue.current().is_none();
                    let seed = mix.then(|| self.shuffle_seed());
                    let following = !mix && self.waiting_for_show();
                    self.queue.extend_list(tracks, seed);
                    if following && let Some((_, tail)) = &mut self.show_page {
                        *tail = *self.queue.entry_ids().last().unwrap();
                    }
                    self.added(empty, &mut out);
                }
            }
            Input::SkipTo(index) => self.skip_to(index, &mut out),
            Input::ShowPage { last, reading } => {
                if reading {
                    if self.show_ends_at(last) {
                        self.show_page = Some((last, last));
                        if self.show_ended == Some(last) {
                            self.show_ended = None;
                            self.play_intent = true;
                            self.wait_for(Phase::WaitingForContinuation, &mut out);
                        }
                    }
                } else if self.show_page.is_some_and(|(token, _)| token == last) {
                    self.show_page = None;
                    self.finish_wait(&mut out);
                    self.replan_preload(&mut out);
                }
            }
            Input::PauseAtEnd(on) => self.pause_at_end = on,
            Input::SetLike(id, like) => {
                // Only a change to which songs are skipped gives a filtered
                // page another chance. A like elsewhere in the queue does not.
                let changes_skip = self.prefs.skip_disliked
                    && !self.continuation_pending
                    && self.filtered_tail != FilteredTail::Ready
                    && self.queue.upcoming().iter().any(|t| {
                        t.id == id
                            && (t.like == LikeStatus::Dislike) != (like == LikeStatus::Dislike)
                    });
                if self.queue.set_like(&id, like) {
                    if changes_skip {
                        self.allow_filtered_refill();
                    }
                    self.queue_edited(&mut out);
                }
            }
            Input::ClearQueueAccountData => {
                let tuning = self.queue.saved_tuning().is_some();
                if tuning {
                    self.continuation_pending = false;
                    self.continuation_for = None;
                    self.queue.set_tuning(None);
                    self.finish_wait(&mut out);
                }
                if self.queue.clear_account_data() || tuning {
                    self.replan_preload(&mut out);
                    out.push(Effect::PersistSession);
                    out.push(Effect::StateChanged);
                }
            }
            Input::Empty => {
                out.push(Effect::Pause);
                self.restore(
                    Session {
                        tuning: None,
                        queue: Arc::default(),
                        continued: Vec::new(),
                        picked: Vec::new(),
                        promised: Vec::new(),
                        queued: Vec::new(),
                        index: 0,
                        position_ms: 0,
                        radio: false,
                        shuffle: self.shuffle,
                        repeat: self.repeat,
                    },
                    &mut out,
                );
                out.push(Effect::PersistSession);
            }
            Input::FillDetails { tracks, from_host } => {
                let mut changed = false;
                for track in &tracks {
                    changed |= self.queue.fill_details(track, from_host);
                }
                if changed {
                    out.push(Effect::PersistSession);
                    out.push(Effect::StateChanged);
                }
            }
            Input::SetRefused(id, refused) => {
                let changed = if refused {
                    self.refused.insert(id)
                } else {
                    self.refused.remove(&id)
                };
                if changed {
                    self.rules += 1;
                    // The next track may be another one now.
                    self.replan_preload(&mut out);
                }
            }
            Input::SetFilters(filters) => {
                if filters != self.filters {
                    self.filters = filters;
                    self.rules += 1;
                    self.allow_filtered_refill();
                    self.replan_after_filter(&mut out);
                }
            }
            Input::SongVersion { video, song } => {
                if self.prefs.prefer_song_versions {
                    let mut changed = false;
                    // Still resolving before the track has been announced or played: upgrade
                    // to the song version so a quick click on a music video plays its song
                    // version (often explicit where the official video is a clean edit).
                    if self.can_switch_current(&video)
                        && self.queue.set_current_song_version(&video, &song)
                    {
                        self.load_current(Duration::ZERO, &mut out);
                        changed = true;
                    }
                    // Upcoming entries upgrade too, even if the next track's video was
                    // already preloading: `queue_edited` replans the preload to the song.
                    if self.queue.set_song_version(&video, &song) {
                        self.queue_edited(&mut out);
                        changed = true;
                    }
                    if changed && !out.contains(&Effect::StateChanged) {
                        out.push(Effect::StateChanged);
                    }
                }
            }
        }
        self.tell_join(&mut out);
        if self.status == Status::Idle && self.filtered_tail == FilteredTail::Explain {
            self.filtered_tail = FilteredTail::Told;
            if playing_on {
                out.push(Effect::SongsSkipped);
            }
        }
        if self.queue.offer() != undoable && !out.contains(&Effect::StateChanged) {
            out.push(Effect::StateChanged);
        }
        if std::mem::take(&mut self.passed_refused)
            && !self.told_refused
            && !out.iter().any(|e| matches!(e, Effect::ShowError(_)))
        {
            // Said once a queue, and not over a stop's own words.
            self.told_refused = true;
            out.push(Effect::SongsRefused);
        }
        if self.position != position || (may_change && !out.is_empty()) {
            self.unsaved = true;
        }
        if restore || out.contains(&Effect::PersistSession) {
            self.unsaved = false;
            self.choice = Choice::Saved;
            self.checkpoint_episode();
        }
        out
    }

    fn prepare_undo(&mut self, input: &Input) -> bool {
        let keep = self.leaves_undo(input);
        match input {
            Input::PlayTracks { tracks, .. } if !tracks.is_empty() => self.queue.keep_picks(),
            Input::PlayRadio(page, _) if !page.tracks.is_empty() => self.queue.keep_picks(),
            _ if !keep => self.queue.no_undo(),
            _ => {}
        }
        keep
    }

    /// Whether the last edit can still be undone after this. An edit by a person takes that
    /// away, unless it changes nothing. The rest does not, as it happens to the queue
    /// without the edit too (`Queue::also`, `Queue::went_on`).
    fn leaves_undo(&self, input: &Input) -> bool {
        let queue = &self.queue;
        match input {
            Input::Toggle
            | Input::Next
            | Input::SkipUnplayable
            | Input::SeekTo(_)
            | Input::Tick { .. }
            | Input::Resolved { .. }
            | Input::AudioStarted
            | Input::Live(_)
            | Input::AudioEnded
            | Input::AudioJoined
            | Input::StreamExpired
            | Input::FormatRefused
            | Input::StreamsDropped(_)
            | Input::StreamRefusedAgain(_)
            | Input::AudioFailed { .. }
            | Input::DeviceLost
            | Input::CancelLoad
            | Input::AuthExpired
            | Input::SignedIn
            | Input::PauseAtEnd(_)
            | Input::TuneRadio(..)
            | Input::RadioLoaded(..)
            | Input::RetryContinuation
            | Input::ContinuationLoaded(..)
            | Input::ExtendList { .. }
            | Input::ShowPage { .. }
            | Input::SetLike(..)
            | Input::FillDetails { .. }
            | Input::SongVersion { .. }
            | Input::SetRefused(..)
            | Input::SetFilters(_)
            | Input::UndoUpcoming => true,
            Input::Previous => !queue.goes_back(self.position),
            Input::SetShuffle(on) => !on && !self.shuffle,
            Input::SetPrefs(prefs) => {
                prefs.prefer_song_versions == self.prefs.prefer_song_versions
                    && prefs.list_end == self.prefs.list_end
            }
            Input::MoveUpcoming { from, to } => !queue.can_move(from, *to),
            Input::RemoveUpcoming(gone) => !queue.can_remove(gone),
            Input::PlayNextUpcoming(from) => !queue.can_play_next(from),
            Input::ClearUpcoming => queue.upcoming().is_empty(),
            Input::PlayNextAll { tracks, .. }
            | Input::Enqueue(tracks)
            | Input::Insert { tracks, .. } => tracks.is_empty(),
            Input::SkipTo(index) => *index >= queue.upcoming().len(),
            Input::PlayTracks { .. }
            | Input::PlayRadio(..)
            | Input::Restore(_)
            | Input::Replay(_)
            | Input::PlayNext(_)
            | Input::FollowUpcoming(_)
            | Input::SetRepeat(_)
            | Input::ClearQueueAccountData
            | Input::Empty
            | Input::ForgetUndo => false,
        }
    }

    /// Repeat All or another list end turned autoplay off or on: its tracks not played yet
    /// rest or go, or are there again (`Queue::settle`). Off, an answer on its way is ignored;
    /// on again, the queue asks again if it needs more.
    fn settle_continuing(&mut self, out: &mut Vec<Effect>) {
        self.queue.settle();
        if self.queue.continues() {
            return;
        }
        self.continuation_pending = false;
        self.continuation_for = None;
        self.finish_wait(out);
    }

    /// A page arrived, the request was cancelled or the listener supplied a
    /// next song. Keep any pause made while waiting.
    fn finish_wait(&mut self, out: &mut Vec<Effect>) {
        if self.phase != Phase::WaitingForContinuation {
            return;
        }
        let waiting = self.waiting_for_show();
        if self.advance_to_next_with(!waiting) {
            self.enter_track(out);
        } else if !self.continuation_pending && !waiting {
            self.phase = Phase::Empty;
            self.play_intent = false;
            out.push(Effect::Pause);
            self.set_status(
                if self.live.is_some() {
                    Status::Paused
                } else {
                    Status::Idle
                },
                out,
            );
        }
    }

    /// The user adds tracks, which can be undone. On an empty queue the first one plays, and
    /// that is not.
    fn add(&mut self, add: impl FnOnce(&mut Queue), out: &mut Vec<Effect>) {
        let empty = self.queue.current().is_none();
        if empty {
            add(&mut self.queue);
        } else {
            self.queue.undoably(|queue| {
                add(queue);
                true
            });
        }
        self.added(empty, out);
    }

    /// Tracks were added; on an empty queue the new current one plays.
    fn added(&mut self, was_empty: bool, out: &mut Vec<Effect>) {
        if was_empty && self.queue.current().is_some() {
            self.failures.clear();
            self.told_refused = false;
            self.play_intent = true;
            self.enter_track(out);
            out.push(Effect::PersistSession);
        } else {
            // A new song can end the wait. Undo only restores the old order.
            self.finish_wait(out);
            self.queue_edited(out);
        }
    }

    /// An edit of the upcoming tracks, which can be `undoable`. It says whether it did any.
    fn edit(
        &mut self,
        undoable: bool,
        edit: impl FnOnce(&mut Queue) -> bool,
        out: &mut Vec<Effect>,
    ) {
        let done = match undoable {
            true => self.queue.undoably(edit),
            false => edit(&mut self.queue),
        };
        if done {
            self.queue_edited(out);
        }
    }

    /// The upcoming tracks or the modes changed, and the current track didn't.
    fn queue_edited(&mut self, out: &mut Vec<Effect>) {
        self.replan_preload(out);
        self.maybe_continue(out);
        out.push(Effect::PersistSession);
        out.push(Effect::StateChanged);
    }

    /// Play id of the next finite track to preload (a live station never preloads).
    fn next_preload(&self) -> Option<TrackId> {
        self.next_track()
            .filter(|t| !t.is_live())
            .map(|t| self.play_id(t))
    }

    /// Keeps the preload on the track that's next now. A preload for a track that's no
    /// longer next is dropped (a late answer for it is ignored, and `enter_track` only
    /// uses a preload for the track it enters), and the new next track is resolved at once
    /// if the current one has already started.
    fn replan_preload(&mut self, out: &mut Vec<Effect>) {
        let next = self.next_preload();
        let planned = match &self.preload {
            Preload::Idle | Preload::NoNext => None,
            Preload::Requested(id) | Preload::Ready(id, _) | Preload::Done(id) => Some(id),
        };
        if planned.is_some() && planned == next.as_ref() {
            return;
        }
        if let Preload::Ready(id, info) = std::mem::replace(&mut self.preload, Preload::Idle) {
            self.parked = Some((id, info));
        }
        if matches!(self.phase, Phase::Loaded { started: true, .. }) {
            self.maybe_preload(out);
        }
    }

    fn skip_to(&mut self, index: usize, out: &mut Vec<Effect>) {
        if index >= self.queue.upcoming().len() {
            return;
        }
        let old_speed = self.show_speed();
        // Straight down the queue: no Repeat One loop and no Repeat All wrap on the way.
        self.queue.set_repeat(RepeatMode::Off);
        for _ in 0..=index {
            self.queue.advance();
        }
        self.queue.set_repeat(self.repeat);
        self.failures.clear();
        self.leave_current(LeftBy::Picked, old_speed, out);
        self.play_intent = true;
        self.enter_track(out);
    }

    /// The player has no clock or randomness of its own: the latest tick's time, mixed
    /// with a counter.
    fn shuffle_seed(&mut self) -> u64 {
        self.shuffles += 1;
        let nanos = self
            .now
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos() as u64);
        nanos ^ self.shuffles.wrapping_mul(0x9E37_79B9_7F4A_7C15)
    }

    fn play_tracks(
        &mut self,
        tracks: Vec<Track>,
        start: usize,
        radio: bool,
        out: &mut Vec<Effect>,
    ) {
        let radio = radio && !matches!(tracks.as_slice(), [t] if t.is_live());
        let (tracks, start) = if radio && self.prefs.skip_non_music_in_radio {
            // The track the user picked always plays; the rest of a radio batch is filtered.
            let mut kept_start = 0;
            let mut kept = Vec::with_capacity(tracks.len());
            for (i, t) in tracks.into_iter().enumerate() {
                if i == start {
                    kept_start = kept.len();
                    kept.push(t);
                } else if is_music(&t) {
                    kept.push(t);
                }
            }
            (kept, kept_start)
        } else {
            (tracks, start)
        };
        self.failures.clear();
        let old_speed = self.show_speed();
        if self.queue.is_shuffled() != self.shuffle {
            // A restored session keeps its saved order, so its queue isn't shuffled yet.
            let seed = self.shuffle_seed();
            self.queue.set_shuffle(self.shuffle, seed);
        }
        self.queue.replace(tracks, start, radio);
        self.show_page = None;
        self.leave_current(LeftBy::Picked, old_speed, out);
        self.told_refused = false;
        self.preload = Preload::Idle;
        self.parked = None;
        self.continuation_pending = false;
        self.continuation_for = None;
        self.filtered_tail = FilteredTail::Ready;
        self.play_intent = true;
        self.enter_track(out);
    }

    fn toggle(&mut self, out: &mut Vec<Effect>) {
        if self.live.is_some_and(LiveState::ended) {
            return;
        }
        // A deliberate Play retries this song alone.
        if matches!(self.status, Status::Paused | Status::Stopped(_))
            && let Some(track) = self.queue.current()
        {
            self.limits.remove(played_as(self.prefs, track));
        }
        match self.status {
            Status::Playing | Status::Loading if self.live.is_some() => self.interrupt(out),
            Status::Playing | Status::Loading => {
                self.play_intent = false;
                out.push(Effect::Pause);
                self.set_status(Status::Paused, out);
            }
            Status::Paused => {
                self.play_intent = true;
                match &self.phase {
                    Phase::Loaded { started, .. } if self.stream_fresh() => {
                        let status = if *started {
                            Status::Playing
                        } else {
                            Status::Loading
                        };
                        out.push(Effect::Play);
                        self.set_status(status, out);
                    }
                    Phase::Resolving { .. } | Phase::WaitingForContinuation => {
                        self.set_status(Status::Loading, out)
                    }
                    // A restored session, a replay or a URL that expired while paused.
                    _ => self.load_current(self.position, out),
                }
            }
            Status::Idle | Status::Stopped(_) => {
                if self.queue.current().is_some() {
                    self.failures.clear();
                    self.play_intent = true;
                    let start = if self.status == Status::Idle {
                        Duration::ZERO
                    } else {
                        self.position
                    };
                    self.enter_at(Some(start), out);
                }
            }
        }
    }

    /// Next leaves a repeated track, even when it must wait for another page.
    fn advance_to_next(&mut self) -> bool {
        self.advance_to_next_with(true)
    }

    fn advance_to_next_with(&mut self, wrap: bool) -> bool {
        if self.repeat == RepeatMode::One {
            self.queue.set_repeat(RepeatMode::Off);
        }
        let moved = self.move_on_with(wrap);
        self.queue.set_repeat(self.repeat);
        moved
    }

    fn next(&mut self, manual: bool, out: &mut Vec<Effect>) {
        if !manual && !self.wants_play() {
            return;
        }
        let old_speed = self.show_speed();
        let moved = self.advance_to_next();
        if !moved && !self.maybe_continue(out) {
            if self.live.is_some() {
                self.interrupt(out);
            }
            return;
        }
        if manual {
            self.failures.clear();
        }
        let station = self.live;
        self.leave_current(LeftBy::Next, old_speed, out);
        self.play_intent = true;
        if moved {
            self.enter_track(out);
        } else {
            // Next disconnected the voice, but until Autoplay supplies a
            // playable song the station is still selected and has no clock.
            self.live = station.map(|state| {
                if state.stopped() {
                    state
                } else {
                    LiveState::Paused
                }
            });
            self.wait_for(Phase::WaitingForContinuation, out);
        }
    }

    fn previous(&mut self, out: &mut Vec<Effect>) {
        let old_speed = self.show_speed();
        match self.queue.back(self.position) {
            BackAction::Restart => self.seek(Duration::ZERO, out),
            BackAction::Previous => {
                self.failures.clear();
                self.leave_current(LeftBy::Previous, old_speed, out);
                self.play_intent = true;
                self.enter_track(out);
            }
        }
    }

    fn seek(&mut self, to: Duration, out: &mut Vec<Effect>) {
        if self.live.is_some() || self.queue.current().is_none() {
            return;
        }
        if self.phase == Phase::WaitingForContinuation {
            // Seeking back into the last song takes it up again. A late
            // page can still add songs, but no longer starts one.
            self.failures.clear();
            self.enter_at(Some(to), out);
            return;
        }
        if self.status == Status::Idle {
            // The last voice has ended. Keep the chosen place, as for a restored
            // session, until Play loads the song again.
            self.failures.clear();
            self.reset_entry(out);
            self.episodes.enter(self.queue.current(), Some(to));
            self.phase = Phase::Empty;
            self.status = Status::Paused;
        }
        self.episodes.automatic = false;
        self.position = to;
        self.choice = Choice::New;
        if matches!(self.phase, Phase::Loaded { .. }) {
            out.push(Effect::Seek(to));
        } else {
            if let Phase::Resolving { start, .. } = &mut self.phase {
                *start = to;
            }
            // No seek goes to the engine, so tell the bar directly.
            out.push(Effect::StateChanged);
        }
    }

    /// Follow the sound once it started (at once through a crossfade). Before
    /// that, a load's seek may still be pending or have failed at zero. Keep the
    /// requested start in that case, including on the last report before a retry.
    fn follow_position(&mut self, position: Duration) {
        if self.live.is_some() {
            return;
        }
        if matches!(
            self.phase,
            Phase::Loaded { started: true, .. }
                | Phase::Loaded {
                    crossfaded: true,
                    ..
                }
        ) && self.position != position
        {
            self.position = position;
            self.unsaved = true;
        }
    }

    fn tick(
        &mut self,
        position: Duration,
        now: SystemTime,
        music_end: Option<Duration>,
        out: &mut Vec<Effect>,
    ) {
        // Wall-clock time since the last tick, so a seek doesn't count as play time.
        let delta = self
            .now
            .replace(now)
            .and_then(|last| now.duration_since(last).ok())
            .unwrap_or_default()
            .min(MAX_TICK_DELTA);
        self.music_end = music_end;
        self.expire_limits(now);
        self.follow_position(position);
        if self.scrobble_start_pending {
            // The track started before the first tick: start counting from now.
            self.scrobble_start_pending = false;
            if let Some(t) = self.queue.current() {
                self.scrobble.start(t, now);
                self.plays.start(t, now);
                self.heard.start(t, now);
                self.listening = Some(listen(t, now));
            }
        } else if self.status == Status::Playing && !self.stalled {
            // The song's time heard, so the threshold means the same at any speed.
            let heard = self.prefs.song_time(delta);
            if let Some((track, started)) = self.scrobble.played(heard)
                && eligible(track.video_type, self.prefs.scrobble_other_media)
            {
                out.push(Effect::Scrobble(track, started));
            }
            if let Some((track, _)) = self.plays.played(heard) {
                out.push(Effect::Played(track));
            }
            if let Some((track, _)) = self.heard.played(heard) {
                self.failures.clear();
                out.push(Effect::Heard(track));
            }
            if let Some(l) = &mut self.listening {
                l.heard += delta;
                l.song += heard;
            }
        }
        if self.status == Status::Playing && self.live.is_none() {
            self.maybe_preload(out);
            self.maybe_crossfade(music_end, out);
        }
        let last = *self.last_persist.get_or_insert(now);
        let rested = match self.choice {
            Choice::Saved => false,
            Choice::New => {
                self.choice = Choice::Since(now);
                false
            }
            // The clock went backwards: long enough.
            Choice::Since(at) => now.duration_since(at).map_or(true, |d| d >= CHOICE_RESTS),
        };
        let due = !self.needs_ticks()
            || rested
            || now.duration_since(last).is_ok_and(|d| d >= PERSIST_EVERY)
            // The clock went backwards: start over.
            || now < last;
        if due && self.unsaved && self.queue.current().is_some() {
            self.last_persist = Some(now);
            out.push(Effect::PersistSession);
        }
    }

    /// Resolves and buffers the next track, once per track: when the current one starts,
    /// so Next is instant. Re-checked on each tick while playing, for a radio queue whose
    /// next track is still on its way.
    fn maybe_preload(&mut self, out: &mut Vec<Effect>) {
        if self.live.is_some() || self.preload != Preload::Idle {
            return;
        }
        // Avoid walking a whole filtered list on each tick while nothing changes.
        let Some(next) = self.next_preload() else {
            self.preload = Preload::NoNext;
            return;
        };
        let current = self.queue.current().map(|t| self.play_id(t));
        if Some(&next) == current.as_ref() {
            // Repeat One: the loaded stream is reused.
            self.preload = Preload::Done(next);
            return;
        }
        if let Some((sid, info)) = &self.spare
            && *sid == next
            && self.fresh(info)
        {
            // Back on the track before the one played last: that one's stream is the spare.
            out.push(Effect::Preload(next.clone()));
            self.preload = Preload::Ready(next, *info);
            return;
        }
        if let Some((pid, info)) = &self.parked
            && *pid == next
            && self.fresh(info)
        {
            // Next again after a queue edit had moved it away.
            out.push(Effect::Preload(next.clone()));
            self.preload = Preload::Ready(next, *info);
            self.parked = None;
            return;
        }
        if self.limits.contains_key(&next) {
            self.preload = Preload::Done(next);
            return;
        }
        self.preload = Preload::Requested(next.clone());
        out.push(Effect::Resolve(next));
    }

    /// Near the end of the current track, moves on to the next one with a crossfade, if
    /// that's on and allowed: the next track's stream is buffered, it's from another album,
    /// and Repeat One is off. The fade is at most half of either track, so a short one's
    /// fade-in and fade-out never overlap, and it ends where the music ends.
    fn maybe_crossfade(&mut self, music_end: Option<Duration>, out: &mut Vec<Effect>) {
        let Some(want) = self.prefs.crossfade else {
            return;
        };
        // The song's end pauses, so nothing fades in.
        if self.pause_at_end
            || self.repeat == RepeatMode::One
            || !matches!(self.phase, Phase::Loaded { started: true, .. })
        {
            return;
        }
        let (Preload::Ready(next_id, next_info), Some((_, info))) = (&self.preload, &self.stream)
        else {
            return;
        };
        let (Some(current), Some(next)) = (self.queue.current(), self.next_track()) else {
            return;
        };
        // A spoken ending must play through. An incoming episode may need a nonzero start.
        if self.episodes.local(current)
            || self.episodes.local(next)
            || played_as(self.prefs, next) != next_id
            || same_album(current, next)
            || !self.fresh(next_info)
        {
            return;
        }
        let Some(length) = info.duration else {
            return;
        };
        let end = music_end.map_or(length, |m| m.min(length));
        // The fade lasts `want` of listening, which plays `want × speed` of each song.
        let span = self
            .prefs
            .song_time(want)
            .min(end / 2)
            .min(next_info.duration.map_or(Duration::MAX, |d| d / 2));
        if self.position + span < end {
            self.crossfade_late = false;
            return;
        }
        if self.crossfade_late {
            return;
        }
        let left = self.prefs.listening_time(end.saturating_sub(self.position));
        let fade = self.prefs.listening_time(span).min(left.max(MIN_FADE));
        self.failures.clear();
        self.expired_retries = 0;
        self.format_retries = 0;
        if self.move_on() {
            self.fade_in = Some(fade);
            self.enter_track(out);
        }
    }

    fn resolved(
        &mut self,
        id: TrackId,
        result: Result<StreamInfo, Failure>,
        out: &mut Vec<Effect>,
    ) {
        match &result {
            Err(failure) if failure.kind == FailKind::RateLimited => {
                self.note_rate_limit(id.clone(), None, failure.clone());
            }
            Ok(_) => {
                self.limits.remove(&id);
            }
            Err(_) => {}
        }
        if let Phase::Resolving { id: want, start } = &self.phase
            && *want == id
        {
            let start = *start;
            match result {
                Ok(info) => {
                    self.stream = Some((id.clone(), info));
                    self.load(id, start, out);
                }
                Err(failure) => self.fail(failure, out),
            }
            return;
        }
        if self.preload == Preload::Requested(id.clone()) {
            match result {
                Ok(info) => {
                    out.push(Effect::Preload(id.clone()));
                    if self.learn_duration(&id, &info) {
                        // Up next shows it.
                        out.push(Effect::StateChanged);
                    }
                    self.preload = Preload::Ready(id, info);
                }
                Err(_) => self.preload = Preload::Done(id),
            }
        }
        // Otherwise a stale answer for a track that's no longer wanted.
    }

    fn audio_started(&mut self, out: &mut Vec<Effect>) {
        let Phase::Loaded { started, .. } = &mut self.phase else {
            return;
        };
        if *started {
            return;
        }
        *started = true;
        if self.play_intent {
            self.status = Status::Playing;
        }
        if self.live.is_some() {
            self.live = Some(LiveState::Live);
            self.failures.clear();
            out.push(Effect::StateChanged);
            return;
        }
        if !self.announced {
            self.announced = true;
            if let Some(t) = self.queue.current() {
                // The scrobble timestamp is the latest tick, at most 250 ms early.
                match self.now {
                    Some(now) => {
                        self.scrobble.start(t, now);
                        self.plays.start(t, now);
                        self.heard.start(t, now);
                        self.listening = Some(listen(t, now));
                    }
                    None => self.scrobble_start_pending = true,
                }
                out.push(Effect::TrackStarted(t.clone()));
            }
        }
        self.maybe_preload(out);
        out.push(Effect::StateChanged);
    }

    fn show_ends_at(&self, last: EntryId) -> bool {
        !self.queue.is_shuffled() && self.queue.entry_ids().last() == Some(&last)
    }

    fn waiting_for_show(&self) -> bool {
        // A refusal can make an earlier episode the last playable one.
        self.show_page
            .is_some_and(|(_, tail)| self.show_ends_at(tail))
    }

    /// A track ended or couldn't play. With no next track or page to wait
    /// for, the caller can finish quietly or report the failure.
    fn advance_or_wait(&mut self, out: &mut Vec<Effect>) -> bool {
        let waiting = self.waiting_for_show();
        if self.move_on_with(!waiting) {
            self.enter_track(out);
        } else if waiting || self.maybe_continue(out) {
            self.wait_for(Phase::WaitingForContinuation, out);
        } else {
            return false;
        }
        true
    }

    fn audio_ended(&mut self, out: &mut Vec<Effect>) {
        if !matches!(self.phase, Phase::Loaded { .. }) {
            return;
        }
        if matches!(
            self.phase,
            Phase::Loaded {
                started: false,
                crossfaded: true,
                ..
            }
        ) {
            // The previous track's stream ended before the engine took the fade over.
            return;
        }
        self.failures.clear();
        self.expired_retries = 0;
        self.format_retries = 0;
        self.episodes.complete();
        let pause = std::mem::take(&mut self.pause_at_end);
        if pause {
            // The sleep timer: the next song waits, paused at its start (or, at the end of
            // the queue, the last one stays). Pause the output (and any speaker) here too.
            self.play_intent = false;
            out.push(Effect::Pause);
        }
        if !self.advance_or_wait(out) {
            // End of the queue: the last track stays current, and play starts it over.
            // Pause the output so a speaker pauses and stops streaming silence.
            self.play_intent = false;
            if !pause {
                if !self.queue.is_shuffled() {
                    self.show_ended = self.queue.entry_ids().last().copied();
                }
                out.push(Effect::Pause);
            }
            self.set_status(Status::Idle, out);
        }
    }

    /// The engine went on from the current track's end into the next one with no gap: the
    /// queue moves on to it, and it plays already. If that's not the track the player would
    /// join on now (the queue changed as the song ended), it's taken as an end, which loads
    /// the right one.
    fn audio_joined(&mut self, out: &mut Vec<Effect>) {
        let asked = self.join.take();
        if asked.is_none() || asked.as_ref() != self.joins_next() {
            self.audio_ended(out);
            if !out
                .iter()
                .any(|e| matches!(e, Effect::Load { .. } | Effect::Pause))
            {
                out.push(Effect::Pause);
            }
            return;
        }
        self.failures.clear();
        self.expired_retries = 0;
        self.format_retries = 0;
        if !self.move_on() {
            return;
        }
        self.reset_entry(out);
        let preload = std::mem::replace(&mut self.preload, Preload::Idle);
        let Some(track) = self.queue.current() else {
            return;
        };
        let id = self.play_id(track);
        self.swap_spare(&id);
        if let Preload::Ready(pid, info) = preload
            && pid == id
        {
            self.learn_duration(&id, &info);
            self.stream = Some((pid, info));
        }
        self.position = Duration::ZERO;
        self.phase = Phase::Loaded {
            id: id.clone(),
            started: false,
            crossfaded: false,
        };
        out.push(Effect::Joined(id));
        let status = match self.status {
            Status::Playing | Status::Paused => self.status.clone(),
            _ => Status::Loading,
        };
        self.set_status(status, out);
        self.maybe_continue(out);
    }

    /// The next track to follow the current one with no gap, if any: the album's next song
    /// in the queue, straight after it (none passed over, no wrap), its stream preloaded, and
    /// no shuffle, Repeat One or pause at the end.
    fn joins_next(&self) -> Option<&TrackId> {
        if self.shuffle
            || self.repeat == RepeatMode::One
            || self.pause_at_end
            || !matches!(self.phase, Phase::Loaded { .. })
        {
            return None;
        }
        let Preload::Ready(id, info) = &self.preload else {
            return None;
        };
        // A gapless join can only be with the immediate neighbour. Searching past
        // skipped tracks on every tick cannot find another eligible entry.
        let current = self.queue.current()?;
        let next = self.queue.upcoming().first()?;
        (current.video_type != VideoType::Episode
            && next.video_type != VideoType::Episode
            && played_as(self.prefs, next) == id
            && same_album(current, next)
            && !passed_over(self.prefs, &self.refused, &self.filters, next)
            && self.fresh(info))
        .then_some(id)
    }

    /// Tells the engine when the track to join on with no gap changed. Run after every input
    /// (each tick too): the id is copied only when it changed.
    fn tell_join(&mut self, out: &mut Vec<Effect>) {
        let join = self.joins_next();
        if join != self.join.as_ref() {
            let join = join.cloned();
            self.join.clone_from(&join);
            out.push(Effect::JoinNext(join));
        }
    }

    fn stream_expired(&mut self, expired: bool, out: &mut Vec<Effect>) {
        if self.live.is_some() || !matches!(self.phase, Phase::Loaded { .. }) {
            return;
        }
        if !self.play_intent {
            // A refusal can arrive after Pause. Play will request a fresh
            // address at the saved position, as for a restored session.
            self.phase = Phase::Empty;
            self.stream = None;
            return;
        }
        if expired {
            self.expired_retries += 1;
        } else {
            self.format_retries += 1;
        }
        if self.expired_retries > MAX_EXPIRED_RETRIES || self.format_retries > 2 {
            out.push(Effect::Pause);
            self.fail(Failure::other("the stream URL keeps expiring"), out);
            return;
        }
        self.reload_stream(out);
    }

    fn reload_stream(&mut self, out: &mut Vec<Effect>) {
        out.push(Effect::Pause);
        self.stream = None;
        self.load_current(self.position, out);
    }

    /// `ids`' streams are gone; `again`: the next track among them is resolved again now,
    /// else when it's reached.
    fn streams_dropped(&mut self, ids: &[TrackId], again: bool, out: &mut Vec<Effect>) {
        let gone = |kept: &Option<(TrackId, StreamInfo)>| {
            kept.as_ref().is_some_and(|(id, _)| ids.contains(id))
        };
        if gone(&self.spare) {
            self.spare = None;
        }
        if gone(&self.parked) {
            self.parked = None;
        }
        if let Preload::Ready(id, _) = &self.preload
            && ids.contains(id)
        {
            if !again {
                self.preload = Preload::Done(id.clone());
                return;
            }
            self.preload = Preload::Idle;
            // As after a queue edit: playing, the next track is resolved again at once;
            // otherwise once the current one starts.
            if matches!(self.phase, Phase::Loaded { started: true, .. }) {
                self.maybe_preload(out);
            }
        }
    }

    fn interrupt(&mut self, out: &mut Vec<Effect>) {
        if matches!(self.status, Status::Playing | Status::Loading) {
            if self.live.is_some() {
                self.live = Some(LiveState::Paused);
                self.phase = Phase::Empty;
            }
            self.play_intent = false;
            self.fade_in = None;
            out.push(Effect::Pause);
            self.set_status(Status::Paused, out);
        }
    }

    fn filter_radio(&self, tracks: &mut Vec<Track>) {
        tracks.retain(|t| {
            (!self.prefs.skip_non_music_in_radio || is_music(t))
                && !passed_over(self.prefs, &self.refused, &self.filters, t)
        });
    }

    fn continuation_loaded(&mut self, seed: TrackId, mut page: RadioPage, out: &mut Vec<Effect>) {
        if !self.continuation_pending || self.continuation_for.as_ref() != Some(&seed) {
            // An answer for a request that's no longer current (the queue was replaced).
            return;
        }
        self.continuation_pending = false;
        let skipped = page.tracks.iter().any(|t| {
            t.id != seed
                && ((self.prefs.skip_non_music_in_radio && !is_music(t))
                    || skipped_by_listener(self.prefs, &self.filters, t))
        });
        if self.queue.tuning().is_some_and(|t| t.tuned()) {
            self.filter_radio(&mut page.tracks);
        } else if self.prefs.skip_non_music_in_radio {
            page.tracks.retain(is_music);
        }
        let tracks = &page.tracks;
        // It begins with the song it was asked for, and names the album that the card or the
        // row it was started from may have left out.
        let mut told = false;
        for track in tracks.iter().filter(|t| t.has_album()) {
            told |= self.queue.fill_details(track, false);
        }
        if told {
            out.push(Effect::PersistSession);
        }
        let before = self.queue.upcoming().len();
        self.queue.radio_page(page, skipped);
        // Count only new songs after station filtering and deduplication.
        // Do this before finish_wait can move the first one to Now playing.
        if self.queue.upcoming()[before..]
            .iter()
            .any(|t| !self.passes_over(t))
        {
            self.filtered_tail = FilteredTail::Ready;
        } else if skipped {
            self.filtered_tail = FilteredTail::Explain;
        }
        out.push(Effect::StateChanged);
        self.finish_wait(out);
        if self.status != Status::Idle {
            self.maybe_continue(out);
        }
    }

    fn restore(&mut self, session: Session, out: &mut Vec<Effect>) {
        let mut queue = Queue::new();
        queue.set_repeat(session.repeat);
        queue.set_list_end(self.prefs.list_end);
        queue.replace_shared(session.queue, session.index, session.radio);
        if session.radio || self.prefs.list_end == ListEnd::Autoplay {
            queue.set_tuning(session.tuning.filter(|t| t.valid()));
        }
        queue.restore_continuation_indices(&session.continued);
        queue.restore_picks(&session.picked, &session.promised);
        // The saved order is already the play order, so it isn't shuffled again. The order it
        // was queued in comes with it; without that (0.11.1 and before) only the flag is kept,
        // for the UI and the next save.
        if session.shuffle {
            let seed = self.shuffle_seed();
            queue.restore_shuffle(&session.queued, seed);
        }
        if session.repeat == RepeatMode::All {
            queue.rest();
        }
        self.queue = queue;
        self.live = self
            .queue
            .current()
            .filter(|t| t.is_live())
            .map(|_| LiveState::Paused);
        self.show_page = None;
        self.show_ended = None;
        self.shuffle = session.shuffle;
        self.repeat = session.repeat;
        self.position = if self.live.is_some() {
            Duration::ZERO
        } else {
            Duration::from_millis(session.position_ms)
        };
        self.episodes
            .enter(self.queue.current(), Some(self.position));
        self.phase = Phase::Empty;
        self.stream = None;
        self.spare = None;
        self.play_intent = false;
        self.fade_in = None;
        self.announced = false;
        self.scrobble = ScrobbleTracker::default();
        self.plays = ScrobbleTracker::plays();
        self.heard = ScrobbleTracker::heard();
        self.close_listen(LeftBy::Stopped, out);
        self.scrobble_start_pending = false;
        self.failures.clear();
        self.expired_retries = 0;
        self.format_retries = 0;
        self.server_retried = false;
        self.preload = Preload::Idle;
        self.parked = None;
        self.continuation_pending = false;
        self.continuation_for = None;
        self.filtered_tail = FilteredTail::Ready;
        let status = if self.queue.current().is_some() {
            Status::Paused
        } else {
            Status::Idle
        };
        self.status = status;
        out.push(Effect::StateChanged);
    }

    /// A track failed to resolve or play: skip it, or stop after `MAX_FAILURES` in a row (at
    /// once when the helpers couldn't be downloaded). A song YouTube refuses is passed over
    /// from now on, and doesn't count, up to `MAX_REFUSED` in a row.
    fn fail(&mut self, failure: Failure, out: &mut Vec<Effect>) {
        self.close_listen(LeftBy::Stopped, out);
        self.failures.push(failure.kind);
        self.phase = Phase::Empty;
        self.stream = None;
        if !self.play_intent
            || failure.kind.immediate_stop().is_some()
            || ((self.expired_retries > 0 || self.format_retries > 0) && self.announced)
        {
            // Only skip while playing, and only for a problem with this song.
            // A late failure after Pause or a lost output must keep our place.
            self.stop(failure.detail, out);
            return;
        }
        let refused = self
            .failures
            .iter()
            .filter(|k| **k == FailKind::Refused)
            .count();
        if failure.kind == FailKind::Refused {
            if let Some(t) = self.queue.current() {
                let id = self.play_id(t);
                self.refused.insert(id);
                self.rules += 1;
            }
            self.passed_refused = true;
            if self.repeat == RepeatMode::One {
                // There is no other candidate until the listener changes songs.
                self.stop(failure.detail, out);
                return;
            }
        }
        if self.failures.len() - refused >= MAX_FAILURES {
            let detail = format!(
                "{MAX_FAILURES} tracks in a row couldn't play: {}",
                failure.detail
            );
            self.stop(detail, out);
            return;
        }
        if refused >= MAX_REFUSED {
            let detail = format!("{MAX_REFUSED} songs in a row refused: {}", failure.detail);
            self.stop(detail, out);
            return;
        }
        if !self.advance_or_wait(out) {
            self.stop(failure.detail, out);
        }
    }

    fn stop(&mut self, detail: String, out: &mut Vec<Effect>) {
        let was_playing = self.wants_play();
        self.play_intent = false;
        self.fade_in = None;
        out.push(Effect::Pause);
        out.push(Effect::ShowError(Stop {
            cause: stop_cause(&self.failures),
            detail: detail.clone(),
            was_playing,
        }));
        self.set_status(Status::Stopped(detail), out);
    }

    /// The queue moved off a track that may still be audible. With "Fade on skip" it fades
    /// out, and the next one fades in once it loads. Otherwise it's paused now, since the
    /// next one may take a resolve (~10 s) before its `Load` replaces it in the engine.
    fn leave_current(&mut self, by: LeftBy, old_speed: Option<u8>, out: &mut Vec<Effect>) {
        self.close_listen(by, out);
        // Both voices share the engine speed. Cut when a show's override changes
        // so the end of one track never fades out at the next track's speed.
        self.fade_in = self.skip_fade().filter(|_| {
            self.live.is_none()
                && !self.queue.current().is_some_and(Track::is_live)
                && self.wants_play()
                && self.show_speed() == old_speed
        });
        self.live = None;
        if matches!(self.phase, Phase::Loaded { .. }) {
            out.push(match self.fade_in {
                Some(fade) => Effect::FadeOut(fade),
                None => Effect::Pause,
            });
        }
    }

    /// How long a skip fades, if "Fade on skip" is on.
    fn skip_fade(&self) -> Option<Duration> {
        let prefs = self.prefs;
        prefs
            .crossfade
            .filter(|_| prefs.fade_on_skip)
            .map(|n| n.min(SKIP_FADE))
    }

    /// The queue's current entry changed: the state kept per entry starts over.
    fn reset_entry(&mut self, out: &mut Vec<Effect>) {
        self.close_listen(LeftBy::Ended, out);
        self.choice = Choice::New;
        self.live = None;
        self.announced = false;
        self.crossfade_late = false;
        self.expired_retries = 0;
        self.format_retries = 0;
        self.server_retried = false;
        // The previous entry's play time stops counting; the new one starts on `AudioStarted`.
        self.scrobble = ScrobbleTracker::default();
        self.plays = ScrobbleTracker::plays();
        self.heard = ScrobbleTracker::heard();
        self.scrobble_start_pending = false;
    }

    /// The queue's current entry changed: reset per-entry state and load it.
    fn enter_track(&mut self, out: &mut Vec<Effect>) {
        self.enter_at(None, out);
    }

    fn enter_at(&mut self, explicit: Option<Duration>, out: &mut Vec<Effect>) {
        self.reset_entry(out);
        let start = self.episodes.enter(self.queue.current(), explicit);
        let preload = std::mem::replace(&mut self.preload, Preload::Idle);
        let Some(track) = self.queue.current() else {
            self.phase = Phase::Empty;
            self.play_intent = false;
            self.set_status(Status::Idle, out);
            return;
        };
        let id = self.play_id(track);
        if track.is_live() {
            self.start_live(id, out);
            return;
        }
        self.swap_spare(&id);
        if matches!(&self.parked, Some((pid, _)) if *pid == id)
            && !matches!(&self.stream, Some((sid, _)) if *sid == id)
        {
            // Skipped to a track whose preload a queue edit had set aside.
            self.stream = self.parked.take();
        }
        let have_stream =
            matches!(&self.stream, Some((sid, _)) if *sid == id) && self.stream_fresh();
        match preload {
            Preload::Ready(pid, info) if pid == id => self.stream = Some((pid, info)),
            Preload::Requested(pid) if pid == id && !have_stream => {
                // Its resolve is already running; wait for that answer.
                self.position = start;
                self.wait_for(Phase::Resolving { id, start }, out);
                self.maybe_continue(out);
                return;
            }
            _ => {}
        }
        self.load_current(start, out);
    }

    /// Entering `id`: the stream of the track being left becomes the spare, and the spare
    /// comes back if it's for `id`. `load_current` re-resolves it if it's near expiry.
    fn swap_spare(&mut self, id: &TrackId) {
        if matches!(&self.stream, Some((sid, _)) if sid == id) {
            // Repeat One, or the same track again.
            return;
        }
        let left = self.stream.take();
        if matches!(&self.spare, Some((sid, _)) if sid == id) {
            self.stream = self.spare.take();
        }
        if left.is_some() {
            self.spare = left;
        }
    }

    /// A pause survives a change of request. The next toggle must resume it.
    fn wait_for(&mut self, phase: Phase, out: &mut Vec<Effect>) {
        self.phase = phase;
        let status = if self.play_intent {
            Status::Loading
        } else {
            Status::Paused
        };
        self.set_status(status, out);
    }

    /// Loads the current track at `start`, reusing a fresh stream for it or resolving one.
    fn load_current(&mut self, start: Duration, out: &mut Vec<Effect>) {
        let Some(track) = self.queue.current() else {
            self.set_status(Status::Idle, out);
            return;
        };
        let id = self.play_id(track);
        if track.is_live() {
            self.start_live(id, out);
            return;
        }
        self.position = start;
        let reusable = matches!(&self.stream, Some((sid, _)) if *sid == id) && self.stream_fresh();
        if reusable {
            self.load(id, start, out);
        } else if let Some(limit) = self.limits.get(&id) {
            if self.play_intent {
                self.fail(limit.failure.clone(), out);
            } else {
                self.wait_for(Phase::Empty, out);
            }
            return;
        } else {
            self.stream = None;
            out.push(Effect::Resolve(id.clone()));
            self.wait_for(Phase::Resolving { id, start }, out);
        }
        self.maybe_continue(out);
    }

    fn load(&mut self, id: TrackId, mut start: Duration, out: &mut Vec<Effect>) {
        if let Some((sid, info)) = &self.stream
            && *sid == id
        {
            // Before the state goes out: the bar and the integrations read the queue.
            let info = *info;
            self.learn_duration(&id, &info);
            start = self.episodes.resolved_start(start, info.duration);
        }
        self.position = start;
        if let Some(fade) = self.fade_in.take()
            && self.play_intent
            && start.is_zero()
        {
            out.push(Effect::Crossfade {
                id: id.clone(),
                fade,
            });
            self.phase = Phase::Loaded {
                id,
                started: false,
                crossfaded: true,
            };
            // The sound goes on through a crossfade.
            let status = if self.status == Status::Playing {
                Status::Playing
            } else {
                Status::Loading
            };
            self.set_status(status, out);
            return;
        }
        out.push(Effect::Load {
            id: id.clone(),
            start,
        });
        self.phase = Phase::Loaded {
            id,
            started: false,
            crossfaded: false,
        };
        if self.play_intent {
            out.push(Effect::Play);
            self.set_status(Status::Loading, out);
        } else {
            self.set_status(Status::Paused, out);
        }
    }

    /// The stream's length is the real one for the entries that play `id`: it fills in a
    /// length the catalog didn't give (Home shelves, artist top songs), and replaces a music
    /// video's when its song version plays. It comes in whole seconds: within one of what is
    /// known it says the same, and the lists keep saying it. Returns whether the queue changed.
    fn learn_duration(&mut self, id: &TrackId, info: &StreamInfo) -> bool {
        let Some(d) = info.duration else {
            return false;
        };
        let prefs = self.prefs;
        let same = |t: &Track| {
            t.duration
                .is_some_and(|known| known.abs_diff(d) <= Duration::from_secs(1))
        };
        self.queue
            .set_duration(|t| !t.is_live() && !same(t) && played_as(prefs, t) == id, d)
    }

    /// How it stands with the songs that go on after the queue.
    pub fn more(&self) -> More {
        if self.continuation_pending {
            More::Loading
        } else if self.continuation_for.is_some()
            && !matches!(
                self.filtered_tail,
                FilteredTail::Explain | FilteredTail::Told
            )
            && self.continuation_for.as_ref() == self.continues_from()
            && self.needs_continuation()
        {
            More::Failed
        } else {
            More::Nothing
        }
    }

    /// The song the next continuation follows.
    fn continues_from(&self) -> Option<&TrackId> {
        self.queue
            .upcoming()
            .last()
            .or(self.queue.current())
            .filter(|t| !t.is_live())
            // An episode cannot seed a music radio. A tuned station already has a seed.
            .filter(|t| {
                t.video_type != VideoType::Episode || self.queue.tuning().is_some_and(|t| t.tuned())
            })
            .map(|t| &t.id)
    }

    fn remaining_skipped(&self) -> bool {
        let remaining = self.queue.upcoming();
        !remaining.is_empty() && remaining.iter().all(|t| self.passes_over(t))
    }

    fn needs_continuation(&self) -> bool {
        self.queue.needs_continuation() || (self.queue.continues() && self.remaining_skipped())
    }

    fn allow_filtered_refill(&mut self) {
        if !self.continuation_pending {
            // A tuned page can leave the same last song in the queue, even
            // when changing the filters makes an earlier song playable again.
            if matches!(
                self.filtered_tail,
                FilteredTail::Explain | FilteredTail::Told
            ) || (self.filtered_tail == FilteredTail::Asked && self.remaining_skipped())
            {
                self.continuation_for = None;
            }
            self.filtered_tail = FilteredTail::Ready;
        }
    }

    fn replan_after_filter(&mut self, out: &mut Vec<Effect>) {
        self.replan_preload(out);
        if self.wants_play()
            && !self.continuation_pending
            && self.queue.continues()
            && self.remaining_skipped()
            && self.maybe_continue(out)
        {
            out.push(Effect::StateChanged);
        }
    }

    /// Whether a page is on its way. Check again at the end in case the
    /// listener changed the filters after this song started.
    fn maybe_continue(&mut self, out: &mut Vec<Effect>) -> bool {
        self.request_continuation(out, false)
    }

    fn request_continuation(&mut self, out: &mut Vec<Effect>, retry: bool) -> bool {
        if self.continuation_pending {
            return true;
        }
        if !self.needs_continuation() {
            return false;
        }
        if !retry && self.filtered_tail != FilteredTail::Ready && self.remaining_skipped() {
            return false;
        }
        let Some(last) = self.continues_from().cloned() else {
            return false;
        };
        if self.continuation_for.as_ref() == Some(&last) {
            return false;
        }
        self.continuation_for = Some(last.clone());
        // Missing or expired cursors require an explicit retry of this station.
        if !retry
            && self
                .queue
                .tuning()
                .is_some_and(|t| t.tuned() && t.continuation.is_none())
        {
            return false;
        }
        self.continuation_pending = true;
        self.filtered_tail = FilteredTail::Asked;
        out.push(Effect::FetchContinuation(last));
        true
    }

    fn stream_fresh(&self) -> bool {
        self.stream.as_ref().is_some_and(|(_, s)| self.fresh(s))
    }

    fn fresh(&self, s: &StreamInfo) -> bool {
        self.now
            .is_none_or(|now| s.expires_at > now + EXPIRY_MARGIN)
    }

    /// The id actually played for `t` (its song version when preferred): what `Resolve`,
    /// `Load` and `Preload` name, so a stream resolved ahead for `t` is found by it.
    pub fn play_id(&self, t: &Track) -> TrackId {
        play_id(self.prefs, t)
    }

    fn is_radio(&self) -> bool {
        self.queue.is_radio()
    }

    /// Moves on to the next track (the end of one, Next, a failure, a continuation), past
    /// the ones `passed_over` picks. Returns whether it moved.
    fn move_on(&mut self) -> bool {
        self.move_on_with(true)
    }

    fn move_on_with(&mut self, wrap: bool) -> bool {
        let (prefs, refused, filters) = (self.prefs, &self.refused, &self.filters);
        let passed = Cell::new(false);
        let skip = |t: &Track| {
            let over = passed_over(prefs, refused, filters, t);
            if over && refused.contains(played_as(prefs, t)) {
                passed.set(true);
            }
            over
        };
        let moved = if wrap {
            self.queue.advance_past(skip)
        } else {
            self.queue.advance_without_wrap(skip)
        }
        .is_some();
        if moved && passed.get() {
            self.passed_refused = true;
        }
        moved
    }

    /// The play ids of the next `n` tracks, in the order they'll play (shuffled, repeated,
    /// past the ones passed over), the next one first.
    pub fn ahead(&self, n: usize) -> Vec<TrackId> {
        self.queue
            .peek_ahead_past(n, |t| self.passes_over(t))
            .take_while(|t| !t.is_live())
            .map(|t| self.play_id(t))
            .collect()
    }

    /// Whether moving on passes over `t` (`passed_over`).
    pub fn passes_over(&self, t: &Track) -> bool {
        passed_over(self.prefs, &self.refused, &self.filters, t)
    }

    /// Changes with what `passes_over` goes by, but for the queue's own part of it
    /// (`Queue::revision`).
    pub fn rules(&self) -> u64 {
        self.rules
    }

    /// The track `move_on` would go to.
    fn next_track(&self) -> Option<&Track> {
        if self.waiting_for_show() {
            self.queue.peek_next_without_wrap(|t| self.passes_over(t))
        } else {
            self.queue.peek_next_past(|t| self.passes_over(t))
        }
    }

    fn set_status(&mut self, status: Status, out: &mut Vec<Effect>) {
        match status {
            Status::Idle => self.close_listen(LeftBy::Ended, out),
            Status::Stopped(_) => self.close_listen(LeftBy::Stopped, out),
            _ => {}
        }
        self.status = status;
        out.push(Effect::StateChanged);
    }

    /// Ends the current song's listen: an `Effect::Listened` if it was heard long enough.
    fn close_listen(&mut self, by: LeftBy, out: &mut Vec<Effect>) {
        self.checkpoint_episode();
        out.extend(self.take_listen(by).map(Effect::Listened));
    }

    fn take_listen(&mut self, left_by: LeftBy) -> Option<Listen> {
        let l = self.listening.take()?;
        (l.song >= heard_threshold(l.track.duration)).then_some(Listen { left_by, ..l })
    }

    /// The current song's listen as it would be were the app to end now (`LeftBy::Quit`), if
    /// it was heard long enough. It counts on.
    pub fn listening(&self) -> Option<Listen> {
        let l = self.listening.as_ref()?;
        (l.song >= heard_threshold(l.track.duration)).then(|| Listen {
            left_by: LeftBy::Quit,
            ..l.clone()
        })
    }

    /// The app quits: the current song's listen, if it was heard long enough
    /// (`LeftBy::Quit`). It isn't counted again.
    pub fn leave(&mut self) -> Option<Listen> {
        self.checkpoint_episode();
        self.take_listen(LeftBy::Quit)
    }
}

/// A song change or a seek not saved yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    /// None, or saved.
    Saved,
    /// Made since the last tick.
    New,
    /// The first tick after it.
    Since(SystemTime),
}

/// A listen of `t` that starts at `now`, not heard yet.
fn listen(t: &Track, now: SystemTime) -> Listen {
    Listen {
        track: t.clone(),
        started: now,
        heard: Duration::ZERO,
        song: Duration::ZERO,
        left_by: LeftBy::Ended,
    }
}

/// The id actually played for `t`: its song version when preferred. (A music video that
/// came in with a known song version is usually that song already: `into_song_version`.)
fn play_id(prefs: PlaybackPrefs, t: &Track) -> TrackId {
    played_as(prefs, t).clone()
}

/// `play_id`, borrowed from `t`.
fn played_as(prefs: PlaybackPrefs, t: &Track) -> &TrackId {
    match t.song_version() {
        Some(song) if prefs.prefer_song_versions => &song.id,
        _ => &t.id,
    }
}

/// Two songs of one album play back to back without a crossfade, and the album's next song
/// joins on with no gap: gapless albums and live sets stay seamless. Albums known only by
/// their names all have the same empty id.
fn same_album(a: &Track, b: &Track) -> bool {
    a.has_album() && matches!((&a.album, &b.album), (Some(x), Some(y)) if x.id == y.id)
}

/// Moving on passes over `t`: the user disliked it, and "Skip songs marked Not for me" is on;
/// or YouTube refuses to play it (`refused`: play ids), or the listening filters pick it.
fn passed_over(
    prefs: PlaybackPrefs,
    refused: &HashSet<TrackId>,
    filters: &ListenFilters,
    t: &Track,
) -> bool {
    skipped_by_listener(prefs, filters, t) || refused.contains(played_as(prefs, t))
}

fn skipped_by_listener(prefs: PlaybackPrefs, filters: &ListenFilters, t: &Track) -> bool {
    (prefs.skip_disliked && t.like == LikeStatus::Dislike) || filters.why(t).is_some()
}

/// Radio and continuations drop user uploads and podcast episodes.
fn is_music(t: &Track) -> bool {
    !matches!(t.video_type, VideoType::UserVideo | VideoType::Episode)
}
