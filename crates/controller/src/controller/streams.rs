//! Resolved streams, kept until they near their expiry, and resolves started ahead of a
//! click: a song row or card hovered for 120 ms or pressed, the first row of a list page
//! that opens, Home's featured song, the restored session's track, and the queue's tracks
//! after the next one (`AHEAD` in all with it, in play order: shuffled, repeated, past the
//! ones passed over). A track whose stream is here starts without a resolve, and with its
//! first 256 KB fetched into memory (`AudioEngine::prefetch`) without a request; a fetch
//! that's refused (HTTP 403) is told, and the track resolved again ahead, once.
//!
//! A stream is handed out only while the client that issued its URL is on
//! (`YtDlpResolver::usable`). When the resolver turns a client off (its `health_epoch` goes
//! up, looked at after each refusal and as each resolve ends), every stream it issued
//! goes: resolved ahead, saved for the next session, and the next track's preload; a
//! resolve that started before and answers with one is asked again. The queue's next
//! tracks are then resolved again ahead, the next one first. The current track plays on.
//!
//! A song YouTube answers is unavailable isn't asked again for `UNAVAILABLE_FOR`: not ahead,
//! and not for the player's preload, which gets the same answer at once. Only the player
//! waiting to play the song (a click on it, Next, the queue reaching it) asks again.
//!
//! A song YouTube refuses ("This video is not available", `ResolveError::is_refusal`) is
//! marked for the rest of the session instead (`refuse`): never resolved ahead, passed over
//! by the queue (`Input::SetRefused`) and shown greyed in the lists. A click on it still
//! asks, and a stream for it lifts the mark. The marks are saved with the streams and
//! restored for `REFUSED_KEPT_FOR` after each.
//!
//! The track played before the current one gets its first 256 KB fetched again when it's
//! left (its download went with it), so Previous starts from memory too.
//!
//! `ahead.rs` has the resolves ahead of a click (the hints and the rows on screen),
//! `saved.rs` the streams kept for the next session.

mod ahead;
mod saved;

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use featherplay_audio::StreamSource;
use featherplay_core::failure::getting_ready;
use featherplay_core::model::TrackId;
use featherplay_core::player::{Input, Player};
use featherplay_streams::{Ahead, ResolveError, ResolvedStream};
use tokio::sync::Notify;
use tokio::task::AbortHandle;

pub(super) use saved::SAVED_STREAMS;
use saved::{SavedFile, address};

use super::{Controller, Msg};

/// Resolved streams kept, oldest dropped first (but never the ones `done` is told to keep),
/// and saved for the next session: ~1.5 KB each.
const KEEP: usize = 200;
/// The newest streams `likely_server` counts.
const SERVER_SAMPLE: usize = 32;
/// Tracks the queue doesn't resolve ahead again for `FAILED_FOR` (their resolve failed, or
/// their stream was refused twice), and refused preloads remembered. The rows on screen
/// keep their own, `2 * PAGE_ROWS`.
const FAILED_KEPT: usize = 8;
const FAILED_FOR: Duration = Duration::from_secs(10 * 60);
/// How long YouTube's "unavailable" for a song stands (`Streams::unavailable`). On
/// 2026-11-11 it answered so for many songs on every route for a few minutes, then recovered
/// by itself; meanwhile the next song's preload asked again for the same one on every song
/// change, ~4 s of yt-dlp each.
const UNAVAILABLE_FOR: Duration = Duration::from_secs(5 * 60);
/// Songs remembered as unavailable, oldest dropped first.
const UNAVAILABLE_KEPT: usize = 32;
/// Songs marked as refused (`Streams::refuse`), oldest dropped first: a few long playlists'
/// worth (one had 93 songs, many of them refused, on 2026-11-12).
const REFUSED_KEPT: usize = 300;
/// How long a refusal saved for the next session stands there. Since 2026-11-11 YouTube has
/// refused the same songs every time, but its answers have flipped before: a restart the
/// next day tries them again.
const REFUSED_KEPT_FOR: Duration = Duration::from_secs(6 * 3600);
/// A stream that expires sooner than this is resolved again (the player re-resolves at
/// 30 s before expiry, so a stream handed to it must outlive that comfortably).
const FRESH_FOR: Duration = Duration::from_secs(10 * 60);
/// The pauses before asking again for the song the player waits on when the way to YouTube
/// failed (`ResolveError::Network`). After the last one the player stops on the song.
/// A rate limit or a one-off attempt after a network change skips these pauses.
const NETWORK_RETRIES: [Duration; 3] = [
    Duration::from_secs(2),
    Duration::from_secs(8),
    Duration::from_secs(30),
];
/// A resolve that takes longer logs its own time (a normal one takes ~0.4 s).
const SLOW_RESOLVE: Duration = Duration::from_secs(1);

/// Whether a stream URL may still be handed out (`YtDlpResolver::usable`); all of them
/// until `Streams::set_usable`.
#[derive(Clone)]
pub(super) struct Usable(Arc<dyn Fn(&str) -> bool + Send + Sync>);

impl Default for Usable {
    fn default() -> Self {
        Self(Arc::new(|_| true))
    }
}

/// Why a resolve ahead was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hint {
    /// A row, a page's first row, Home's featured song, the restored track, a refused
    /// preload.
    Row,
    /// One of the queue's tracks after the next one.
    Queue,
    /// A row on screen (`Streams::on_screen`).
    Page,
}

struct Running {
    id: TrackId,
    /// Which resolve it is (`Streams::resolves` when it started): its answer carries it, so
    /// the answer of one stopped before can't pass for a later resolve of the same track.
    resolve: u64,
    since: Instant,
    /// Started ahead of a click; `None` once the player asks for it.
    hint: Option<Hint>,
    /// Told when the player asks for a hint's track while it runs.
    urgent: Arc<Notify>,
    /// Stops a queue hint or superseded player resolve whose track is no longer wanted.
    task: Option<AbortHandle>,
    /// A row on screen's resolve waiting out an ad gate (`at_gate`).
    at_gate: bool,
    /// `Streams::signed_out` when it started: one from before a sign-out isn't kept.
    since_sign_out: u64,
    /// `Streams::health_epoch` when it started: an answer from a client turned off since
    /// is asked again (`late`).
    epoch: u64,
}

/// Remove a request and its gate and health state before its reply can be read.
fn stop_where(running: &mut Vec<Running>, stop: impl Fn(&Running) -> bool) -> Vec<TrackId> {
    running
        .extract_if(.., |r| stop(r))
        .map(|r| {
            if let Some(task) = r.task {
                task.abort();
            }
            r.id
        })
        .collect()
}

struct NetworkRetry {
    id: TrackId,
    /// Only the timer for the most recent failure may resume the resolve.
    resolve: u64,
    tries: usize,
}

#[derive(Default)]
pub(super) struct Streams {
    /// The song asked again after `ResolveError::Network`, and how many times so far.
    network_retry: Option<NetworkRetry>,
    /// Oldest first, one per id.
    cache: VecDeque<(TrackId, ResolvedStream)>,
    running: Vec<Running>,
    /// Newest last.
    waiting: VecDeque<(TrackId, Hint)>,
    /// Tracks given up on ahead, and when (`give_up`), newest last: the queue's, the rows
    /// on screen's.
    failed: VecDeque<(TrackId, Instant)>,
    page_failed: VecDeque<(TrackId, Instant)>,
    /// Songs YouTube answered are unavailable, when, and what it said, newest last
    /// (`unavailable`).
    unavailable: VecDeque<(TrackId, Instant, String)>,
    /// Songs YouTube refuses, when, and what it said, newest last (`refuse`).
    refused: VecDeque<(TrackId, SystemTime, String)>,
    /// The stream loaded last.
    loaded: Option<(TrackId, StreamSource)>,
    /// Whether `loaded` actually started producing sound (`AudioEvent::Started` or `Joined`).
    loaded_heard: bool,
    /// The tracks whose refused preload was resolved again lately (`again_after_refusal`).
    refused_preloads: VecDeque<TrackId>,
    /// Streams of the last session (`restore`) not resolved again since.
    restored: Vec<TrackId>,
    /// The `ip=` of the last stream resolved this session: once known, a restored one
    /// answers only for the same address.
    address: Option<String>,
    /// When the oldest unsaved change must be flushed to `SAVED_STREAMS`; `None` while clean.
    save_due: Option<tokio::time::Instant>,
    /// The writes of `SAVED_STREAMS`, and the number of the last one asked for.
    file: SavedFile,
    writes: u64,
    /// The rows on screen, the likeliest click first (`on_screen`).
    page: Vec<TrackId>,
    /// Those still to resolve, next first.
    page_waiting: VecDeque<TrackId>,
    /// When the resolves of rows on screen started, in the last `MINUTE`.
    page_starts: VecDeque<Instant>,
    /// Rows are resolved: a song plays.
    playing: bool,
    /// The URLs whose start a rest on their row asked for, newest last (`head_wanted`), as
    /// hashes (`url_hash`).
    heads_asked: VecDeque<u64>,
    /// Sign-outs so far (`forget_all`): a resolve started before the last one plays, but
    /// isn't saved (`unsaved`), so the removed file doesn't come back with it.
    signed_out: u64,
    /// Kept streams of resolves started before the last sign-out.
    unsaved: Vec<TrackId>,
    /// Which URLs may be handed out.
    usable: Usable,
    /// The resolver's `health_epoch` at the last `sweep`.
    health_epoch: u64,
    /// Resolves started so far (`Running::resolve`).
    resolves: u64,
    /// The stream URLs whose refusals were told to the resolver lately, newest last
    /// (`Controller::tell_refused`): the playing track's comes ahead, then again as its
    /// sound stops, maybe with the next track's preload's between.
    refusals_told: VecDeque<String>,
    /// The playing track, resolved again ahead while its refused stream plays on
    /// (`Controller::refused_ahead`): its answer isn't preloaded, as the restored track's
    /// is, since the voice playing is that track's (and the preloaded one the next's).
    again_while_playing: Option<TrackId>,
}

/// Whose answer a resolve's is (`Streams::answer`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Answer {
    /// The running resolve of its track.
    Running,
    /// One stopped before another resolve of the same track started: that one answers.
    Superseded,
    /// One no longer tracked (stopped as it answered), or not started as a resolve (the
    /// performance harness's file).
    Untracked,
}

/// How far a track's stream is from playing (`Streams::readiness`), least ready first.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Readiness {
    /// A resolve would start from nothing (a hint still waiting for its turn too).
    Unresolved,
    Resolving,
    Here,
}

/// What a resolve the player asks for needs.
#[derive(Debug, PartialEq)]
pub(super) enum Want {
    Cached(Box<ResolvedStream>),
    /// A resolve for it is running; its answer goes to the player.
    Running,
    Start,
}

impl Streams {
    /// The engine may still have the previous song while a new one resolves.
    pub(super) fn loaded_for(&self, id: &TrackId) -> Option<&StreamSource> {
        self.loaded
            .as_ref()
            .filter(|(loaded, _)| loaded == id)
            .map(|(_, src)| src)
    }

    /// The stream last resolved for `id`, fresh or not.
    pub fn get(&self, id: &TrackId) -> Option<&ResolvedStream> {
        self.cache.iter().find(|(s, _)| s == id).map(|(_, s)| s)
    }

    /// The stream resolved for `id`, if it stays valid for `FRESH_FOR` from `now`.
    /// One from the last session unless a resolve showed another address (a URL is for
    /// one): the network seldom changes between two sessions, and a URL refused anyway is
    /// resolved again (`is_from_last_session`).
    fn fresh(&self, id: &TrackId, now: SystemTime) -> Option<&ResolvedStream> {
        self.get(id).filter(|s| {
            s.expires_at > now + FRESH_FOR
                && (self.usable.0)(&s.url)
                && (!self.restored.contains(id)
                    || self
                        .address
                        .as_deref()
                        .is_none_or(|ip| address(&s.url) == Some(ip)))
        })
    }

    /// The player asks for `id`.
    pub fn want(&mut self, id: &TrackId, now: SystemTime) -> Want {
        self.waiting.retain(|(w, _)| w != id);
        self.page_waiting.retain(|w| w != id);
        if let Some(s) = self.fresh(id, now) {
            return Want::Cached(Box::new(s.clone()));
        }
        if let Some(r) = self.running.iter_mut().find(|r| r.id == *id) {
            if r.hint.take().is_some() {
                r.urgent.notify_one();
            }
            return Want::Running;
        }
        let resolve = self.next_resolve();
        self.running.push(Running {
            id: id.clone(),
            resolve,
            since: Instant::now(),
            hint: None,
            urgent: Arc::default(),
            task: None,
            at_gate: false,
            since_sign_out: self.signed_out,
            epoch: self.health_epoch,
        });
        Want::Start
    }

    /// The number of a resolve starting now (`Running::resolve`); 0 is none's.
    fn next_resolve(&mut self) -> u64 {
        self.resolves += 1;
        self.resolves
    }

    /// The number of `id`'s running resolve, which its answer carries.
    pub fn resolve_of(&self, id: &TrackId) -> Option<u64> {
        self.running.iter().find(|r| r.id == *id).map(|r| r.resolve)
    }

    /// A resolve has its own number even when the same song is requested again.
    fn attach_task(&mut self, resolve: u64, task: AbortHandle) {
        if let Some(r) = self.running.iter_mut().find(|r| r.resolve == resolve) {
            r.task = Some(task);
        }
    }

    /// The queue and the screen manage their own hints until the player takes over.
    pub(super) fn prune_player(&mut self, player: &Player, moved: bool) {
        // A timer belongs to the play that failed. Even a second copy of
        // that song in the queue gets its own attempts.
        self.network_retry
            .take_if(|r| moved || player.resolving() != Some(&r.id));
        for id in stop_where(&mut self.running, |r| {
            r.hint.is_none() && !player.wants_resolve(&r.id)
        }) {
            log!("resolve {}: stopped, no longer needed", id.0);
        }
    }

    pub(super) fn mark_heard(&mut self) {
        self.loaded_heard = self.loaded.is_some();
    }

    /// Only a song that sounded is worth prefetching for Previous. Loading
    /// the same stream again (Repeat One or a seek) preserves that flag.
    fn replace_loaded(
        &mut self,
        id: TrackId,
        src: StreamSource,
        heard: bool,
    ) -> Option<(StreamSource, bool)> {
        let was_heard = std::mem::replace(&mut self.loaded_heard, heard);
        let (_, prev) = self.loaded.replace((id, src))?;
        if self.is_loaded(&prev.url) {
            self.loaded_heard |= was_heard;
            return None;
        }
        Some((prev, was_heard))
    }

    /// Only a resolve the player has taken over survives stopping hints on pause.
    pub(super) fn requested_by_player(&self, id: &TrackId) -> bool {
        self.running.iter().any(|r| r.id == *id && r.hint.is_none())
    }

    /// Whose answer resolve number `resolve` of `id` gave is.
    pub fn answer(&self, id: &TrackId, resolve: u64) -> Answer {
        match self.running.iter().find(|r| r.id == *id) {
            Some(r) if r.resolve == resolve => Answer::Running,
            Some(_) => Answer::Superseded,
            None => Answer::Untracked,
        }
    }

    /// A stopped resolve can answer even after its replacement finished. Neither its
    /// stream nor its failure belongs in the cache. Only fixtures use number zero.
    pub(super) fn stale_answer(
        &self,
        id: &TrackId,
        resolve: u64,
        result: &Result<ResolvedStream, ResolveError>,
    ) -> bool {
        match self.answer(id, resolve) {
            Answer::Running => false,
            Answer::Untracked if resolve == 0 => {
                result.as_ref().is_ok_and(|s| !self.usable(&s.url))
            }
            Answer::Superseded | Answer::Untracked => {
                log!("resolve {}: stopped or superseded, answer dropped", id.0);
                true
            }
        }
    }

    /// The stream kept for `id`, if it may be handed out (its client is still on).
    pub fn usable_stream(&self, id: &TrackId) -> Option<&ResolvedStream> {
        self.get(id).filter(|s| self.usable(&s.url))
    }

    /// Which stream URLs may be handed out from now on.
    pub fn set_usable(&mut self, usable: impl Fn(&str) -> bool + Send + Sync + 'static) {
        self.usable = Usable(Arc::new(usable));
    }

    /// Whether `url` may be handed out.
    pub fn usable(&self, url: &str) -> bool {
        (self.usable.0)(url)
    }

    /// The resolver's health is at `epoch` now: when it changed since the last look (a
    /// client was turned off), every kept stream whose URL may no longer be handed out
    /// goes, but the one loaded last (the current track's, which plays on). Returns the
    /// tracks whose streams went, or `None` when nothing changed.
    pub fn sweep(&mut self, epoch: u64) -> Option<Vec<TrackId>> {
        if epoch == self.health_epoch {
            return None;
        }
        self.health_epoch = epoch;
        let usable = self.usable.clone();
        let loaded = self.loaded.as_ref().map(|(_, l)| l.url.as_str());
        let mut gone = Vec::new();
        self.cache.retain(|(id, s)| {
            let stays = loaded == Some(s.url.as_str()) || (usable.0)(&s.url);
            if !stays {
                gone.push(id.clone());
            }
            stays
        });
        if !gone.is_empty() {
            // The saved file loses them too.
            self.mark_changed();
            self.restored.retain(|id| !gone.contains(id));
            self.unsaved.retain(|id| !gone.contains(id));
        }
        Some(gone)
    }

    /// Whether `id`'s running resolve started before the last `sweep`: its answer may come
    /// from a client turned off since (`Controller::stale_answer` deals with the answers of
    /// resolves no longer running).
    pub fn late(&self, id: &TrackId) -> bool {
        self.running
            .iter()
            .any(|r| r.id == *id && r.epoch != self.health_epoch)
    }

    /// `id`'s resolve answered with a URL from a client turned off since it started: it
    /// stops counting as running, and a hover's or the queue's is resolved ahead again.
    /// Returns its hint (`None` for the player's own, which the caller starts again), or
    /// `None` when it isn't tracked.
    pub fn answered_late(&mut self, id: &TrackId) -> Option<Option<Hint>> {
        let i = self.running.iter().position(|r| r.id == *id)?;
        let hint = self.running.swap_remove(i).hint;
        if let Some(h @ (Hint::Row | Hint::Queue)) = hint {
            self.waiting.push_back((id.clone(), h));
        }
        Some(hint)
    }

    /// How soon the player could load `id` if it asked now.
    #[cfg(test)]
    pub fn readiness(&self, id: &TrackId, now: SystemTime) -> Readiness {
        if self.fresh(id, now).is_some() {
            Readiness::Here
        } else if self.running.iter().any(|r| r.id == *id) {
            Readiness::Resolving
        } else {
            Readiness::Unresolved
        }
    }

    /// A resolve ended: returns how long it took and the hint it was, if the player still
    /// hasn't asked for it. A stream is kept; when that makes too many, the oldest not in
    /// `keep` (the player's current and next tracks) goes.
    pub fn done(
        &mut self,
        id: &TrackId,
        stream: Option<&ResolvedStream>,
        keep: &[TrackId],
    ) -> (Duration, Option<Hint>) {
        let (took, hint, kept) = match self.running.iter().position(|r| r.id == *id) {
            Some(i) => {
                let r = self.running.swap_remove(i);
                (
                    r.since.elapsed(),
                    r.hint,
                    r.since_sign_out == self.signed_out,
                )
            }
            None => (Duration::ZERO, None, true),
        };
        match stream {
            Some(s) => {
                if let Some(ip) = address(&s.url) {
                    self.address = Some(ip.to_string());
                }
                self.restored.retain(|r| r != id);
                self.unavailable.retain(|(u, ..)| u != id);
                self.cache.retain(|(c, _)| c != id);
                self.cache.push_back((id.clone(), s.clone()));
                if self.cache.len() > KEEP
                    && let Some(i) = self.cache.iter().position(|(c, _)| !keep.contains(c))
                {
                    self.cache.remove(i);
                }
                // Started before the sign-out: it plays, but isn't saved.
                self.unsaved.retain(|u| u != id);
                if kept {
                    self.mark_changed();
                } else {
                    self.unsaved.push(id.clone());
                }
            }
            None => {
                if let Some(hint @ (Hint::Queue | Hint::Page)) = hint {
                    self.give_up(id, hint);
                }
            }
        }
        (took, hint)
    }

    /// YouTube answered `why` for `id`: it isn't available. Believed for `UNAVAILABLE_FOR`.
    pub fn unavailable(&mut self, id: &TrackId, why: &str) {
        self.unavailable.retain(|(u, ..)| u != id);
        self.unavailable
            .push_back((id.clone(), Instant::now(), why.to_string()));
        if self.unavailable.len() > UNAVAILABLE_KEPT {
            self.unavailable.pop_front();
        }
    }

    /// What YouTube said when it answered `id` was unavailable, if that was within
    /// `UNAVAILABLE_FOR` of `now`, or when it refused `id` (`refuse`).
    pub fn known_unavailable(&self, id: &TrackId, now: Instant) -> Option<&str> {
        self.unavailable
            .iter()
            .find(|(u, at, _)| u == id && now.saturating_duration_since(*at) < UNAVAILABLE_FOR)
            .map(|(_, _, why)| why.as_str())
            .or_else(|| self.refusal(id))
    }

    /// YouTube refused `id` at `at`, saying `why` (`ResolveError::is_refusal`): it stays
    /// marked for the session. Returns whether it's newly marked.
    pub fn refuse(&mut self, id: &TrackId, at: SystemTime, why: &str) -> bool {
        let new = self.refusal(id).is_none();
        self.refused.retain(|(r, ..)| r != id);
        self.refused.push_back((id.clone(), at, why.to_string()));
        if self.refused.len() > REFUSED_KEPT {
            self.refused.pop_front();
        }
        self.mark_changed();
        new
    }

    /// `id` played after all: its mark goes. Returns whether it had one.
    pub fn unrefuse(&mut self, id: &TrackId) -> bool {
        let before = self.refused.len();
        self.refused.retain(|(r, ..)| r != id);
        let had = self.refused.len() != before;
        if had {
            self.mark_changed();
        }
        had
    }

    /// What YouTube said when it refused `id`, if it did.
    fn refusal(&self, id: &TrackId) -> Option<&str> {
        self.refused
            .iter()
            .find(|(r, ..)| r == id)
            .map(|(_, _, why)| why.as_str())
    }

    /// The songs YouTube refuses, oldest first.
    pub fn refused(&self) -> Vec<TrackId> {
        self.refused.iter().map(|(id, ..)| id.clone()).collect()
    }

    /// The route to YouTube changed ("Look up YouTube directly"): what YouTube answered on
    /// the old one goes. Its streams, tied to the address that asked for them; its refusals
    /// and "unavailable" answers, which may have been for the country it showed; the songs
    /// given up on ahead. Returns the songs that were refused.
    pub fn route_changed(&mut self) -> Vec<TrackId> {
        self.cache.clear();
        self.restored.clear();
        self.address = None;
        self.unavailable.clear();
        self.failed.clear();
        self.page_failed.clear();
        self.refused_preloads.clear();
        self.mark_changed();
        self.refused.drain(..).map(|(id, ..)| id).collect()
    }

    /// The answer to the player's resolve of `id` without asking YouTube: its "unavailable"
    /// of a moment ago, for a preload or a load while paused, rather than ~4 s of yt-dlp.
    /// The player waiting to play the song (a click on it, Next, the queue reaching it) asks
    /// again.
    fn unavailable_for(&self, player: &Player, id: &TrackId) -> Option<ResolveError> {
        if waits_to_play(player, id) {
            return None;
        }
        let why = self.known_unavailable(id, Instant::now())?;
        Some(ResolveError::Unavailable(why.to_string()))
    }

    /// Whether a refused preload of `id` is resolved again ahead: not when it was one of
    /// the last resolved again, so a URL refused every time can't loop while paused. Nor is
    /// it resolved ahead for the queue again for a while then: the player resolves it.
    pub fn again_after_refusal(&mut self, id: &TrackId) -> bool {
        if self.refused_preloads.contains(id) {
            self.give_up(id, Hint::Queue);
            return false;
        }
        self.refused_preloads.push_back(id.clone());
        if self.refused_preloads.len() > FAILED_KEPT {
            self.refused_preloads.pop_front();
        }
        true
    }

    /// Whose refused stream `url` is: the track it's kept for, else `current` if it's the
    /// stream loaded now (its entry forgotten already); and whether it's the stream loaded
    /// now, the one the engine plays (else that of a track left since).
    pub fn whose_refusal(&self, url: &str, current: Option<TrackId>) -> (Option<TrackId>, bool) {
        let loaded = self.is_loaded(url);
        let kept = self.cache.iter().find(|(_, s)| s.url == url);
        let id = match kept {
            Some((id, _)) => Some(id.clone()),
            None if loaded => current,
            None => None,
        };
        (id, loaded)
    }

    /// Whether `url` is the stream loaded last, the one the engine plays: as far as is
    /// known (a join on a stream no longer kept leaves it unknown, `clear_loaded`).
    fn is_loaded(&self, url: &str) -> bool {
        self.loaded.as_ref().is_none_or(|(_, l)| l.url == url)
    }

    /// Whether `id`'s resolve ahead was the playing track's (`again_while_playing`); it's
    /// no longer marked.
    pub fn take_again_while_playing(&mut self, id: &TrackId) -> bool {
        self.again_while_playing.take_if(|a| a == id).is_some()
    }

    /// Whether the refusal of `url` is news to the resolver; it isn't from now on.
    pub fn first_refusal(&mut self, url: &str) -> bool {
        if self.refusals_told.iter().any(|u| u == url) {
            return false;
        }
        self.refusals_told.push_back(url.to_string());
        if self.refusals_told.len() > FAILED_KEPT {
            self.refusals_told.pop_front();
        }
        true
    }

    /// A failed stream needs a fresh address. Reusing the cached one or
    /// fetching its head for Previous would hit the same server again.
    pub(super) fn forget_loaded(&mut self) {
        self.loaded_heard = false;
        if let Some((_, stream)) = self.loaded.take() {
            self.forget_url(&stream.url);
        }
    }

    /// Drops the stream whose URL is `url` (refused while preloaded); returns its id.
    pub fn forget_url(&mut self, url: &str) -> Option<TrackId> {
        let i = self.cache.iter().position(|(_, s)| s.url == url)?;
        self.mark_changed();
        self.cache.remove(i).map(|(id, _)| id)
    }

    /// The server (`scheme://host`) the next stream most likely comes from: the one most
    /// of the newest `SERVER_SAMPLE` streams for this address are on, the newer of two with
    /// as many. A stream's server repeats (4 servers over 32 streams kept, 2026-11-09), and
    /// this guesses right about half the time, the last stream's server a third.
    pub fn likely_server(&self) -> Option<&str> {
        let servers: Vec<&str> = self
            .cache
            .iter()
            .filter(|(_, s)| self.address.is_none() || address(&s.url) == self.address.as_deref())
            .filter_map(|(_, s)| server(&s.url))
            .collect();
        let servers = &servers[servers.len().saturating_sub(SERVER_SAMPLE)..];
        // Oldest first: of equal counts `max_by_key` keeps the last, the newest.
        servers
            .iter()
            .copied()
            .max_by_key(|s| servers.iter().filter(|o| *o == s).count())
    }
}

/// The `scheme://host` of an `http(s)` URL.
fn server(url: &str) -> Option<&str> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let end = url.len() - rest.len() + rest.find(['/', '?']).unwrap_or(rest.len());
    Some(&url[..end])
}

impl Streams {
    /// The pause before asking again for `id`, whose resolve found no way to YouTube, or
    /// `None` once `NETWORK_RETRIES` ran out (the next try starts over).
    pub(super) fn network_retry(&mut self, id: &TrackId, resolve: u64) -> Option<Duration> {
        let tries = match &self.network_retry {
            Some(retry) if retry.id == *id => retry.tries,
            _ => 0,
        };
        let Some(after) = NETWORK_RETRIES.get(tries) else {
            self.network_retry = None;
            return None;
        };
        self.network_retry = Some(NetworkRetry {
            id: id.clone(),
            resolve,
            tries: tries + 1,
        });
        Some(*after)
    }

    /// A pause keeps the pending resolve. Play will wait for its answer, even
    /// when the timer fired while paused. A newer attempt owns its own timer.
    /// An intervening hint still needs `want` to take it over before it can stop.
    pub(super) fn retry_due(&self, player: &Player, id: &TrackId, resolve: u64) -> bool {
        self.network_retry
            .as_ref()
            .is_some_and(|retry| retry.id == *id && retry.resolve == resolve)
            && player.resolving() == Some(id)
    }

    /// `id` resolved: its next network failure starts the pauses over.
    pub(super) fn network_ok(&mut self, id: &TrackId) {
        if self
            .network_retry
            .as_ref()
            .is_some_and(|retry| retry.id == *id)
        {
            self.network_retry = None;
        }
    }
}

/// Whether the player waits for the stream of `id` to play it: a click on the current
/// track, not the next one's preload nor a load while paused.
pub(super) fn waits_to_play(player: &Player, id: &TrackId) -> bool {
    player.wants_play() && player.resolving() == Some(id)
}

impl Controller {
    /// The play ids of the current and the next track, whose streams the player may load
    /// again at any time.
    pub(super) fn in_use(&self) -> Vec<TrackId> {
        let q = self.player.queue();
        q.current()
            .into_iter()
            .chain(q.upcoming().first())
            .map(|t| self.player.play_id(t))
            .collect()
    }

    /// `src` was just loaded: if the stream it replaced actually produced sound, fetch its
    /// head for Previous (skipping unheard tracks passed over during rapid Next presses).
    /// One from a client turned off was kept only to play on (`Streams::sweep`): it goes now,
    /// and the player's spare with it (told on the next message, as this runs among the
    /// player's effects).
    pub(super) fn loaded(&mut self, id: TrackId, src: StreamSource, heard: bool) {
        self.streams.again_while_playing = None;
        let Some((prev, was_heard)) = self.streams.replace_loaded(id, src, heard) else {
            return;
        };
        if self.streams.usable(&prev.url) {
            if was_heard {
                // After the load, so the engine no longer has a voice for it.
                self.audio.prefetch(&prev);
            }
        } else if let Some(id) = self.streams.forget_url(&prev.url) {
            log!("{}: its stream's client is off, dropped as it's left", id.0);
            let _ = self.tx.send(Msg::StreamsDropped(vec![id]));
        }
    }

    /// A preloaded or prefetched stream's URL was refused (from `at_byte`; at any byte, as
    /// one served only so far would stop mid-song): the player's kept-aside stream for it
    /// goes (`Input::StreamsDropped`), so the next track is resolved again and joined on
    /// again, and a hover's or the restored track's is resolved again ahead, so Play
    /// needn't wait for the refusal and then the resolve (the restored track, 2026-11-05).
    /// Refused again soon after, it's left for the player to resolve when it's reached
    /// (`Input::StreamRefusedAgain`), so a URL refused every time can't loop.
    pub(super) fn preload_refused(&mut self, url: &str, at_byte: u64) {
        if let Some((id, stream)) = self.streams.cache.iter_mut().find(|(_, s)| s.url == url)
            && stream.use_hls()
        {
            let id = id.clone();
            self.streams.mark_changed();
            self.tell_refused(&id, url, at_byte);
            self.check_health();
            self.input(Input::StreamsDropped(vec![id]));
            return;
        }
        let Some(id) = self.streams.forget_url(url) else {
            return;
        };
        // Before anything resolves ahead again: a repeat is given up on first.
        let again = self.streams.again_after_refusal(&id);
        self.tell_refused(&id, url, at_byte);
        // What a client turned off by it issued goes before anything is resolved again.
        self.check_health();
        if again {
            log!(
                "preload {} refused (HTTP 403 at byte {at_byte}), resolving it again ahead",
                id.0
            );
            self.input(Input::StreamsDropped(vec![id.clone()]));
            // Covered already when the player resolves it again as its preload.
            self.streams.hint(&id, SystemTime::now());
            self.start_hints();
        } else {
            log!(
                "preload {} refused again (HTTP 403 at byte {at_byte}): resolved at Play",
                id.0
            );
            self.input(Input::StreamRefusedAgain(id));
        }
    }

    /// The stream `url` of `id` was refused from `at_byte`: told to the resolver, once per
    /// URL (the playing track's comes ahead, then as its sound stops), unless it was saved
    /// in the last session (such a URL may just have expired).
    fn tell_refused(&mut self, id: &TrackId, url: &str, at_byte: u64) {
        if !self.streams.is_from_last_session(id) && self.streams.first_refusal(url) {
            self.resolver.refused(id, url, at_byte);
        }
    }

    pub(super) fn switching_to_hls(&mut self, url: &str, at_byte: u64) {
        if let (Some(id), _) = self.streams.whose_refusal(url, self.current_id()) {
            self.tell_refused(&id, url, at_byte);
            self.streams.forget_url(url);
            self.check_health();
        }
    }

    /// The playing track's stream `url` was refused from `at_byte` while its sound plays on
    /// to there (`AudioEvent::RefusedAhead`): told to the resolver, and the track resolved
    /// again ahead meanwhile, so the new stream is here when the sound stops
    /// (`current_refused`) and the player loads it at once.
    pub(super) fn refused_ahead(&mut self, url: &str, at_byte: u64) {
        let (Some(id), loaded) = self.streams.whose_refusal(url, self.current_id()) else {
            return;
        };
        self.streams.forget_url(url);
        self.tell_refused(&id, url, at_byte);
        self.check_health();
        if !loaded || self.player.live().is_some() {
            // A track left since: its stream kept aside goes.
            self.input(Input::StreamsDropped(vec![id]));
        } else {
            log!(
                "stream URL of {} refused at byte {at_byte} ahead of the sound: resolving it again",
                id.0
            );
            self.streams.again_while_playing = Some(id.clone());
            self.streams.hint(&id, SystemTime::now());
            self.start_hints();
        }
    }

    /// The current track's sound stopped at the refusal of its stream `url` from `at_byte`
    /// (`AudioEvent::Refused`). Returns whether `url` is the stream loaded now: one of a
    /// track left since is told for its own track, and the current one plays on.
    pub(super) fn current_refused(&mut self, url: &str, at_byte: u64) -> bool {
        let (id, loaded) = self.streams.whose_refusal(url, self.current_id());
        let loaded = loaded && self.player.live().is_none();
        if let Some(id) = id {
            // The re-resolve must not get the same URL back from the cache.
            self.streams.forget_url(url);
            self.tell_refused(&id, url, at_byte);
            if !loaded {
                // A track left since: its stream kept aside goes.
                self.input(Input::StreamsDropped(vec![id]));
            }
        }
        self.check_health();
        loaded
    }

    /// The engine switched to a station or joined a song whose stream is no longer cached.
    pub(super) fn clear_loaded(&mut self) {
        self.streams.loaded = None;
        self.streams.loaded_heard = false;
        self.streams.again_while_playing = None;
    }

    /// The current track's play id.
    fn current_id(&self) -> Option<TrackId> {
        self.player
            .queue()
            .current()
            .filter(|t| !t.is_live())
            .map(|t| self.player.play_id(t))
    }

    /// The resolver turned a client off since the last look: the streams it issued go (see
    /// the module docs), the player's kept-aside ones with them, and the queue's next
    /// tracks are resolved again ahead.
    pub(super) fn check_health(&mut self) {
        if let Some(gone) = self.sweep_streams() {
            self.streams_dropped(gone);
        }
    }

    /// `check_health` among the player's effects: the streams go now, so none is handed out,
    /// and the player hears of it on the next message, out of the effects it's running.
    pub(super) fn check_health_later(&mut self) {
        if let Some(gone) = self.sweep_streams() {
            let _ = self.tx.send(Msg::StreamsDropped(gone));
        }
    }

    /// The sweep of `check_health`: the tracks whose streams went, if any did. The saved file
    /// is written again at once, paused too.
    fn sweep_streams(&mut self) -> Option<Vec<TrackId>> {
        let gone = self.streams.sweep(self.resolver.health_epoch())?;
        if gone.is_empty() {
            return None;
        }
        log!(
            "a client was turned off: {} streams from it dropped, the next tracks resolved again",
            gone.len()
        );
        self.save_streams(false);
        Some(gone)
    }

    /// The streams of `gone` went: the player's kept-aside ones too, and the queue's next
    /// tracks are resolved again ahead.
    pub(super) fn streams_dropped(&mut self, gone: Vec<TrackId>) {
        self.input(Input::StreamsDropped(gone));
        self.hint_queue_again();
    }

    /// `id`'s resolve answered `stream` from a client turned off since it started (a
    /// resolve ahead started before a refusal): it isn't kept, and it's asked again, as
    /// what it was. Returns false when `stream` may be used.
    pub(super) fn answered_late(&mut self, id: &TrackId, stream: &ResolvedStream) -> bool {
        if self.streams.usable(&stream.url) || !self.streams.late(id) {
            return false;
        }
        log!(
            "resolved {} through a client turned off since: asked again",
            id.0
        );
        if let Some(None) = self.streams.answered_late(id)
            && let Some(input) = self.resolve(id.clone())
        {
            // The player's own: started again at once.
            self.input(input);
        }
        self.start_hints();
        true
    }

    /// YouTube refused `id`, saying `why` (`ResolveError::is_refusal`): marked for the
    /// session, so the queue passes it over and the lists show it greyed.
    pub(super) fn refused(&mut self, id: &TrackId, why: &str) {
        if self.streams.refuse(id, SystemTime::now(), why) {
            log!("refused {}: passed over and greyed from now on", id.0);
            self.input(Input::SetRefused(id.clone(), true));
            self.show_refused();
        }
    }

    /// `id` resolved: if YouTube refused it before, its mark goes.
    pub(super) fn not_refused(&mut self, id: &TrackId) {
        if self.streams.unrefuse(id) {
            log!(
                "refused {} before, but it resolved: no longer passed over",
                id.0
            );
            self.input(Input::SetRefused(id.clone(), false));
            self.show_refused();
        }
    }

    /// At the start: the refusals restored with the streams go to the player and the lists.
    pub(super) fn restore_refused(&mut self) {
        let ids = self.streams.refused();
        if ids.is_empty() {
            return;
        }
        log!("{} songs refused lately, passed over", ids.len());
        self.inputs(
            ids.into_iter()
                .map(|id| Input::SetRefused(id, true))
                .collect(),
        );
        self.show_refused();
    }

    /// The route to YouTube changed (DoH, proxy): the resolver's per-route state and the
    /// old route's streams and refusals go, so anonymous native and refused songs are tried
    /// again.
    pub(super) fn route_changed(&mut self) {
        self.resolver.route_changed();
        let ids = self.streams.route_changed();
        log!(
            "route to YouTube changed: streams dropped, {} refused songs tried again",
            ids.len()
        );
        if !ids.is_empty() {
            self.inputs(
                ids.into_iter()
                    .map(|id| Input::SetRefused(id, false))
                    .collect(),
            );
            self.show_refused();
        }
    }

    fn show_refused(&self) {
        (self.ui.events)(super::UiEvent::Refused(self.streams.refused()));
    }

    /// `id`'s resolve started to wait for the helpers' download: a first run, a song the
    /// native request couldn't give, and yt-dlp not there yet. Said when the player waits
    /// for that song (it shows Loading meanwhile); a resolve ahead of a click waits quietly,
    /// until the player asks for it (`resolve`). Once per wait, never on a timer.
    pub(super) fn helpers_wait(&mut self, id: &TrackId) {
        if waits_to_play(&self.player, id) {
            (self.ui.events)(super::UiEvent::Toast(getting_ready()));
        }
    }

    /// `Effect::Resolve`: a stream that's here answers at once.
    pub(super) fn resolve(&mut self, id: TrackId) -> Option<Input> {
        // A deferred lookup or a video without a song version can arrive
        // here directly, without a new Resolve effect.
        if let Some(limit) = self.player.rate_limit(&id, SystemTime::now()) {
            return Some(Input::Resolved {
                id,
                result: Err(limit.clone()),
            });
        }
        if let Some(fixture_stream) = self.fixture_stream {
            match fixture_stream() {
                Some(stream) => {
                    log!("resolve {}: the performance harness's local file", id.0);
                    let _ = self.tx.send(Msg::Resolved(id, 0, Ok(stream)));
                }
                None => log!(
                    "resolve {}: not with the performance harness's fixtures",
                    id.0
                ),
            }
            return None;
        }
        if let Some(e) = self.streams.unavailable_for(&self.player, &id) {
            log!(
                "resolve {}: unavailable lately, not asked again before it plays",
                id.0
            );
            return Some(Input::Resolved {
                id,
                result: Err(super::notice::failure(&e)),
            });
        }
        // A clicked music video whose song version hasn't been checked yet: look up its
        // counterpart first so the explicit song plays instead of a clean music video edit.
        // Never defer a mid-song re-resolve (after expiry or a seek).
        if self.player.can_switch_current(&id)
            && let Some(current) = self.player.queue().current().cloned()
            && current.id == id
            && self.look_up_song_version_urgent(&current)
        {
            return None;
        }
        // A client turned off since the last look: none of its streams answers.
        self.check_health_later();
        let want = self.streams.want(&id, SystemTime::now());
        if !matches!(want, Want::Cached(_))
            && waits_to_play(&self.player, &id)
            && let Some(server) = self.streams.likely_server()
        {
            // A click that waits for its resolve: the stream's request finds a connection
            // open, ~100 ms sooner, when its server is the one guessed.
            self.audio.connect(server);
        }
        match want {
            Want::Cached(s) => {
                log!("resolve {}: resolved ahead, via {}", id.0, s.via.label());
                Some(Input::Resolved {
                    id,
                    result: Ok(super::stream_info(&s)),
                })
            }
            Want::Running => {
                log!("resolve {}: already running ({})", id.0, self.time_left());
                if self.resolver.waits_for_helpers(&id) {
                    // Resolved ahead, it has been waiting for the helpers quietly.
                    (self.ui.events)(super::UiEvent::Toast(getting_ready()));
                }
                None
            }
            Want::Start => {
                log!("resolve {} ({})", id.0, self.time_left());
                let resolve = self.streams.resolve_of(&id).unwrap_or_default();
                let task = self.spawn_resolve(id, resolve, None);
                self.streams.attach_task(resolve, task);
                None
            }
        }
    }

    /// Resolve number `resolve` (`Streams::resolve_of`), ahead of a click when `urgent` is
    /// given (told when the player asks for `id` meanwhile), with how soon that may be.
    fn spawn_resolve(
        &self,
        id: TrackId,
        resolve: u64,
        urgent: Option<(Arc<Notify>, Ahead)>,
    ) -> AbortHandle {
        let (resolver, tx) = (self.resolver.clone(), self.tx.clone());
        crate::task::spawn_boxed(async move {
            let started = Instant::now();
            let result = match &urgent {
                Some((urgent, ahead)) => resolver.resolve_ahead(&id, urgent, *ahead).await,
                None => resolver.resolve(&id).await,
            };
            let took = started.elapsed();
            if let Some(why) = resolver.take_fallback_reason(&id) {
                log!("resolve {} through yt-dlp, not natively: {why}", id.0);
            }
            // "resolved … in" counts until the controller reads the answer; a slow resolve
            // says here how much of that was the resolver itself.
            if took >= SLOW_RESOLVE {
                log!(
                    "resolve {}: the resolver took {:.1}s",
                    id.0,
                    took.as_secs_f64()
                );
            }
            let _ = tx.send(Msg::Resolved(id, resolve, result));
        })
        .abort_handle()
    }
}

#[cfg(test)]
mod tests {
    use featherplay_core::model::Track;
    use featherplay_core::player::{Effect, StreamInfo};
    use featherplay_streams::Via;

    use super::*;

    pub(super) fn stream(expires_in: Duration) -> ResolvedStream {
        ResolvedStream {
            hls: None,
            url: "https://example.invalid/a".into(),
            mime: "audio/mp4".into(),
            itag: 140,
            bitrate_kbps: 128,
            content_length: Some(1),
            expires_at: SystemTime::now() + expires_in,
            duration: None,
            available_at: None,
            video_title: None,
            first_tag: None,
            loudness_db: None,
            via: Via::YtDlpDefault,
        }
    }

    pub(super) fn id(s: &str) -> TrackId {
        TrackId(s.into())
    }

    pub(super) const HOURS: Duration = Duration::from_secs(5 * 3600);

    #[test]
    fn a_stream_near_expiry_is_resolved_again() {
        let mut s = Streams::default();
        let now = SystemTime::now();
        s.want(&id("a"), now);
        s.done(&id("a"), Some(&stream(Duration::from_secs(60))), &[]);
        assert_eq!(s.want(&id("a"), now), Want::Start);
    }

    /// "Look up YouTube directly" changed: the old route's streams and refusals go, so the
    /// refused songs are tried again and every song is resolved anew.
    #[test]
    fn a_new_route_drops_the_old_ones_streams_and_refusals() {
        let mut s = Streams::default();
        let now = SystemTime::now();
        s.want(&id("a"), now);
        s.done(&id("a"), Some(&stream(HOURS)), &[]);
        s.refuse(&id("b"), now, "This video is not available");
        s.unavailable(&id("c"), "Video unavailable");
        assert_eq!(s.route_changed(), [id("b")]);
        assert!(s.refused().is_empty());
        assert_eq!(s.known_unavailable(&id("b"), Instant::now()), None);
        assert_eq!(s.known_unavailable(&id("c"), Instant::now()), None);
        assert_eq!(s.want(&id("a"), now), Want::Start);
    }

    #[test]
    fn a_network_failure_is_asked_again_after_longer_pauses_then_given_up() {
        let mut s = Streams::default();
        let a = id("a");
        let pauses: Vec<_> = (1..).map_while(|n| s.network_retry(&a, n)).collect();
        assert_eq!(pauses, NETWORK_RETRIES);
        // Given up: the next try (a Play) starts over, as does another song.
        assert_eq!(s.network_retry(&a, 5), Some(NETWORK_RETRIES[0]));
        assert_eq!(s.network_retry(&id("b"), 6), Some(NETWORK_RETRIES[0]));
        s.network_ok(&id("b"));
        assert_eq!(s.network_retry(&id("b"), 7), Some(NETWORK_RETRIES[0]));
    }

    #[test]
    fn only_the_current_network_timer_retries_even_while_paused() {
        let mut s = Streams::default();
        let mut player = clicked();
        let a = id("a");
        s.network_retry(&a, 1);
        player.handle(Input::Next);
        s.prune_player(&player, true);
        assert!(!s.retry_due(&player, &a, 1));
        player.handle(Input::Previous);
        assert!(!s.retry_due(&player, &a, 1));
        assert_eq!(s.network_retry(&a, 2), Some(NETWORK_RETRIES[0]));
        assert!(!s.retry_due(&player, &a, 1));
        player.handle(Input::Toggle);
        s.prune_player(&player, false);
        assert!(!player.wants_play());
        s.hint(&a, SystemTime::now());
        s.start_hints();
        assert!(s.retry_due(&player, &a, 2));
        assert_eq!(s.want(&a, SystemTime::now()), Want::Running);
        s.done(&a, Some(&stream(HOURS)), &[]);
        s.network_ok(&a);
        assert!(!s.retry_due(&player, &a, 2));
        let fx = player.handle(Input::Resolved {
            id: a,
            result: Ok(StreamInfo {
                expires_at: SystemTime::now() + HOURS,
                duration: None,
            }),
        });
        assert!(!fx.contains(&Effect::Play));
        assert!(player.handle(Input::Toggle).contains(&Effect::Play));
    }

    /// A refused preload names its URL only. The matching stream goes and its id is
    /// resolved again.
    #[test]
    fn a_stream_is_forgotten_by_its_url() {
        let mut s = Streams::default();
        let now = SystemTime::now();
        let a = stream(HOURS);
        assert_eq!(s.want(&id("a"), now), Want::Start);
        assert_eq!(s.want(&id("a"), now), Want::Running, "no second resolve");
        s.done(&id("a"), Some(&a), &[]);
        assert!(matches!(s.want(&id("a"), now), Want::Cached(_)));
        assert_eq!(s.forget_url("https://example.invalid/b"), None);
        assert!(matches!(s.want(&id("a"), now), Want::Cached(_)));
        assert_eq!(s.forget_url(&a.url), Some(id("a")));
        assert_eq!(s.want(&id("a"), now), Want::Start);
    }

    /// A stream from `client` (its URL's `c=`) for `s`.
    fn from_client(s: &str, client: &str) -> ResolvedStream {
        ResolvedStream {
            url: format!("https://rr1.example.invalid/videoplayback?id={s}&c={client}&ip=1.2.3.4"),
            ..stream(HOURS)
        }
    }

    /// visionOS is turned off.
    fn without_visionos(s: &mut Streams) {
        s.set_usable(|url| !url.contains("c=VISIONOS"));
    }

    /// visionOS was turned off: its streams go, resolved ahead or saved from the last
    /// session, and none is handed out meanwhile; the one playing stays, and so do other
    /// clients'. The queue's tracks then resolve again ahead, the next one first.
    #[test]
    fn a_turned_off_clients_streams_go_and_the_next_tracks_resolve_again() {
        let now = SystemTime::now();
        let mut before = Streams::default();
        before.done(&id("saved"), Some(&from_client("saved", "VISIONOS")), &[]);
        let mut s = Streams::default();
        s.restore(&before.saved(now), now);
        for (x, client) in [
            ("next", "VISIONOS"),
            ("playing", "VISIONOS"),
            ("tv", "TVHTML5"),
        ] {
            s.done(&id(x), Some(&from_client(x, client)), &[]);
        }
        s.loaded = Some((
            id("playing"),
            super::super::source(&from_client("playing", "VISIONOS")),
        ));
        s.take_changed();
        without_visionos(&mut s);
        assert_eq!(s.readiness(&id("next"), now), Readiness::Unresolved);
        assert_eq!(s.sweep(1), Some(vec![id("saved"), id("next")]));
        assert_eq!(s.sweep(1), None, "nothing changed since");
        assert!(s.take_changed(), "the saved file is written again");
        let saved = s.saved(now);
        assert!(!saved.contains("id=saved") && !saved.contains("id=next"));
        // The playing track's plays on, but isn't saved for the next session.
        assert!(!saved.contains("id=playing") && saved.contains("id=tv"));
        s.ahead(None, &[id("next"), id("tv"), id("later")], now);
        let order: Vec<TrackId> = s.start_hints().into_iter().map(|(x, ..)| x).collect();
        assert_eq!(order, [id("next"), id("later")]);
    }

    /// Saved streams from a client turned off since aren't kept, and none is left to save
    /// when the only one kept is the playing track's from such a client.
    #[test]
    fn a_turned_off_clients_streams_are_neither_restored_nor_saved() {
        let now = SystemTime::now();
        let mut before = Streams::default();
        before.done(&id("vision"), Some(&from_client("vision", "VISIONOS")), &[]);
        before.done(&id("tv"), Some(&from_client("tv", "TVHTML5")), &[]);
        let mut s = Streams::default();
        without_visionos(&mut s);
        s.restore(&before.saved(now), now);
        assert!(s.get(&id("vision")).is_none());
        assert!(s.get(&id("tv")).is_some());

        let mut playing = Streams::default();
        playing.done(&id("p"), Some(&from_client("p", "VISIONOS")), &[]);
        without_visionos(&mut playing);
        assert!(!playing.keeps_any(), "no file for it alone");
    }

    /// The answer of a resolve stopped before (a queue hint no longer ahead) can't pass for
    /// a later resolve of the same track, nor for none.
    #[test]
    fn an_older_resolves_answer_never_passes_for_a_later_one() {
        let now = SystemTime::now();
        let mut s = Streams::default();
        s.ahead(None, &[id("a")], now);
        s.start_hints();
        let first = s.resolve_of(&id("a")).expect("started");
        assert_eq!(s.answer(&id("a"), first), Answer::Running);
        s.ahead(None, &[], now);
        assert_eq!(s.answer(&id("a"), first), Answer::Untracked);
        assert_eq!(s.want(&id("a"), now), Want::Start);
        let second = s.resolve_of(&id("a")).expect("started");
        assert_ne!(first, second);
        assert_eq!(s.answer(&id("a"), first), Answer::Superseded);
        assert_eq!(s.answer(&id("a"), second), Answer::Running);
        let ok = Ok(stream(HOURS));
        assert!(!s.stale_answer(&id("a"), second, &ok));
        s.done(&id("a"), ok.as_ref().ok(), &[]);
        assert!(s.stale_answer(&id("a"), first, &ok));
        let late = Err(ResolveError::Unavailable("Video unavailable".into()));
        assert!(s.stale_answer(&id("a"), first, &late));
        assert!(!s.stale_answer(&id("a"), 0, &ok));
    }

    /// A refusal is the track's whose stream it is: one of a track left since isn't the
    /// current track's, and the current one is known by the stream loaded even once its
    /// entry is gone. The resolver hears of each URL once.
    #[test]
    fn a_refusal_is_its_own_tracks() {
        let mut s = Streams::default();
        let (left, playing) = (
            from_client("left", "VISIONOS"),
            from_client("b", "VISIONOS"),
        );
        s.done(&id("left"), Some(&left), &[]);
        s.done(&id("b"), Some(&playing), &[]);
        s.loaded = Some((id("b"), super::super::source(&playing)));
        let current = || Some(id("b"));
        assert_eq!(
            s.whose_refusal(&left.url, current()),
            (Some(id("left")), false)
        );
        assert_eq!(
            s.whose_refusal(&playing.url, current()),
            (Some(id("b")), true)
        );
        s.forget_url(&playing.url);
        assert_eq!(
            s.whose_refusal(&playing.url, current()),
            (Some(id("b")), true)
        );
        assert_eq!(
            s.whose_refusal("https://elsewhere.invalid/x", current()),
            (None, false)
        );
        assert!(s.first_refusal(&playing.url));
        assert!(s.first_refusal(&left.url));
        assert!(
            !s.first_refusal(&playing.url),
            "told ahead, then as the sound stops, the next one's between"
        );
    }

    /// A resolve that started before visionOS was turned off and answers with its URL is
    /// asked again, as what it was; one started after is taken as it comes.
    #[test]
    fn a_late_answer_from_a_turned_off_client_is_asked_again() {
        let now = SystemTime::now();
        let mut s = Streams::default();
        without_visionos(&mut s);
        s.hint(&id("row"), now);
        s.start_hints();
        assert_eq!(s.want(&id("clicked"), now), Want::Start);
        s.sweep(1);
        assert!(s.late(&id("row")) && s.late(&id("clicked")));
        assert_eq!(s.answered_late(&id("row")), Some(Some(Hint::Row)));
        assert_eq!(
            s.answered_late(&id("clicked")),
            Some(None),
            "the caller asks again"
        );
        let again: Vec<TrackId> = s.start_hints().into_iter().map(|(x, ..)| x).collect();
        assert_eq!(again, [id("row")]);
        assert!(!s.late(&id("row")), "started since");
    }

    #[test]
    fn the_players_streams_outlive_many_hints() {
        let mut s = Streams::default();
        let now = SystemTime::now();
        s.want(&id("current"), now);
        s.done(&id("current"), Some(&stream(HOURS)), &[]);
        for i in 0..KEEP * 2 {
            let h = id(&format!("h{i}"));
            s.hint(&h, now);
            s.start_hints();
            s.done(&h, Some(&stream(HOURS)), &[id("current")]);
        }
        assert_eq!(s.cache.len(), KEEP);
        assert!(s.get(&id("current")).is_some());
        assert!(s.get(&id("h0")).is_none(), "the oldest hint went");
    }

    /// Streams resolved in this order, each on the server named, all for the address `ip`.
    fn resolved_on(s: &mut Streams, servers: &[&str], ip: &str) {
        for server in servers {
            let stream = ResolvedStream {
                url: format!("https://{server}.example.invalid/videoplayback?expire=1&ip={ip}"),
                ..stream(HOURS)
            };
            let n = s.cache.len();
            s.done(&id(&format!("{ip}-{n}")), Some(&stream), &[]);
        }
    }

    /// The next stream comes from the server most of the kept ones are on more often than
    /// from the last one's; of two with as many streams, the newer.
    #[test]
    fn the_likely_server_is_the_one_most_kept_streams_are_on() {
        let cases: [(&str, &[&str], Option<&str>); 3] = [
            ("no stream kept, no guess", &[], None),
            (
                "the most streams",
                &["rr3", "rr1", "rr3", "rr5"],
                Some("https://rr3.example.invalid"),
            ),
            (
                "the newer of two with as many",
                &["rr3", "rr1", "rr1", "rr3", "rr5"],
                Some("https://rr3.example.invalid"),
            ),
        ];
        for (label, servers, want) in cases {
            let mut s = Streams::default();
            resolved_on(&mut s, servers, "1.2.3.4");
            assert_eq!(s.likely_server(), want, "{label}");
        }
    }

    /// The last session's streams stand in until a resolve shows this session's address;
    /// from another address (another network, other servers) they no longer count.
    #[test]
    fn streams_for_another_address_do_not_make_a_server_likely() {
        let now = SystemTime::now();
        let mut before = Streams::default();
        resolved_on(&mut before, &["home", "home", "home"], "1.2.3.4");
        let mut s = Streams::default();
        s.restore(&before.saved(now), now);
        assert_eq!(s.likely_server(), Some("https://home.example.invalid"));
        resolved_on(&mut s, &["away"], "5.6.7.8");
        assert_eq!(s.likely_server(), Some("https://away.example.invalid"));
    }

    fn track(s: &str) -> Track {
        Track {
            id: id(s),
            title: s.into(),
            artists: Vec::new(),
            album: None,
            duration: None,
            video_type: featherplay_core::model::VideoType::Song,
            thumbnail: None,
            like: featherplay_core::model::LikeStatus::Indifferent,
            like_known: false,
            episode: None,
            counterpart: None,
            explicit: false,
            library: None,
        }
    }

    /// A player that was just told to play `a`, then `b`.
    fn clicked() -> Player {
        let prefs = super::super::prefs(&featherplay_store::Settings::default());
        let mut player = Player::new(prefs);
        let effects = player.handle(Input::PlayTracks {
            tracks: vec![track("a"), track("b")],
            start: 0,
            radio: false,
        });
        assert!(effects.contains(&Effect::Resolve(id("a"))));
        player
    }

    /// A connection opens ahead for the song the player waits to play, and not for the
    /// next one, which it resolves while the current one plays.
    #[test]
    fn a_click_waits_for_its_stream_and_the_next_songs_preload_does_not() {
        let mut player = clicked();
        assert!(waits_to_play(&player, &id("a")), "the song clicked");
        let info = StreamInfo {
            expires_at: SystemTime::now() + HOURS,
            duration: None,
        };
        player.handle(Input::Resolved {
            id: id("a"),
            result: Ok(info),
        });
        let effects = player.handle(Input::AudioStarted);
        assert!(effects.contains(&Effect::Resolve(id("b"))));
        assert!(!waits_to_play(&player, &id("b")), "the next song");
    }

    /// YouTube said the next song is unavailable: its preload gets that answer again for a
    /// while, without a resolve, but a click on it asks again.
    #[test]
    fn an_unavailable_songs_preload_is_answered_at_once_and_a_click_asks_again() {
        let mut player = clicked();
        let mut s = Streams::default();
        for x in ["a", "b"] {
            s.unavailable(&id(x), "This video is not available");
        }
        assert_eq!(
            s.unavailable_for(&player, &id("a")),
            None,
            "the song clicked"
        );
        let info = StreamInfo {
            expires_at: SystemTime::now() + HOURS,
            duration: None,
        };
        player.handle(Input::Resolved {
            id: id("a"),
            result: Ok(info),
        });
        player.handle(Input::AudioStarted);
        assert_eq!(
            s.unavailable_for(&player, &id("b")),
            Some(ResolveError::Unavailable(
                "This video is not available".into()
            )),
            "the next song's preload"
        );
        // Resolved after all (YouTube came back): no longer taken as unavailable.
        s.done(&id("b"), Some(&stream(HOURS)), &[]);
        assert_eq!(s.unavailable_for(&player, &id("b")), None);
    }

    #[test]
    fn a_song_paused_while_it_resolves_is_not_waited_for() {
        let mut player = clicked();
        player.handle(Input::Toggle);
        assert!(!waits_to_play(&player, &id("a")));
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn a_recent_limit_applies_to_the_queue_and_to_hovering_the_same_song() {
        let home = crate::test_home("limited-hints");
        let mut c =
            crate::controller::tests::offline(featherplay_store::Paths::from_home(&home)).await;
        c.player
            .handle(Input::Enqueue(vec![track("a"), track("b")]));
        c.player.handle(Input::Resolved {
            id: id("a"),
            result: Ok(super::super::stream_info(&stream(HOURS))),
        });
        c.input(Input::AudioStarted);
        let request = c.streams.resolve_of(&id("b")).unwrap();
        let limit =
            || featherplay_streams::classify_failure(1, "ERROR: HTTP Error 429: Too Many Requests");
        c.message(Msg::Resolved(id("b"), request, Err(limit())));
        c.input(Input::PlayNext(track("x")));
        assert!(c.streams.resolve_of(&id("x")).is_some());
        assert!(c.streams.resolve_of(&id("b")).is_none(), "further ahead");
        c.hint_id(id("b"));
        assert!(c.streams.resolve_of(&id("b")).is_none(), "hover");
        c.input(Input::UndoUpcoming);
        assert!(c.streams.resolve_of(&id("b")).is_none(), "next again");

        // A failure on a row nobody has clicked never goes to the player.
        c.prepare(vec![(id("row"), None)]);
        let page = c.streams.resolve_of(&id("row")).unwrap();
        c.message(Msg::Resolved(id("row"), page, Err(limit())));
        c.hint_id(id("row"));
        assert!(c.streams.resolve_of(&id("row")).is_none());
        assert!(
            matches!(c.resolve(id("row")), Some(Input::Resolved { result: Err(f), .. })
            if f.kind == featherplay_core::failure::FailKind::RateLimited)
        );
        c.session_file.flush();
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn quick_skips_abort_old_lookups_but_pausing_keeps_the_last_one() {
        let home = crate::test_home("quick-skips");
        let mut c =
            crate::controller::tests::offline(featherplay_store::Paths::from_home(&home)).await;
        // The first lookup started on screen and is already waiting at a gate.
        let now = SystemTime::now();
        c.streams.on_screen(vec![id("a")], now);
        c.streams.prepare_while(true, now);
        c.start_hints();
        c.message(Msg::GateWait(id("a")));
        c.input(Input::Enqueue(
            ["a", "b", "c", "d", "e", "f"].map(track).into(),
        ));
        for song in ["a", "b", "c", "d", "e"].map(id) {
            let old = c.streams.resolve_of(&song).unwrap();
            let task = c
                .streams
                .running
                .iter()
                .find(|r| r.resolve == old)
                .unwrap()
                .task
                .clone()
                .unwrap();
            c.input(Input::Next);
            assert!(c.streams.resolve_of(&song).is_none());
            tokio::time::timeout(Duration::from_secs(1), async {
                while !task.is_finished() {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("skipped lookup still running");
            c.message(Msg::Resolved(song.clone(), old, Ok(stream(HOURS))));
            assert!(c.streams.get(&song).is_none(), "late answer was cached");
        }
        let last = c.streams.resolve_of(&id("f")).unwrap();
        c.input(Input::Toggle);
        assert_eq!(c.streams.resolve_of(&id("f")), Some(last));
        c.session_file.flush();
    }

    /// The preload can wrap or pass over the first row. Keep its original
    /// request when a pause changes state and when it becomes current.
    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn repeat_all_and_skipped_songs_keep_the_right_preload() {
        use featherplay_core::model::RepeatMode;
        for wrap in [true, false] {
            let home = crate::test_home("keep-preload");
            let mut c =
                crate::controller::tests::offline(featherplay_store::Paths::from_home(&home)).await;
            let (songs, start) = if wrap {
                c.input(Input::SetRepeat(RepeatMode::All));
                (vec![track("next"), track("now")], 1)
            } else {
                c.input(Input::SetRefused(id("skip"), true));
                (vec![track("now"), track("skip"), track("next")], 0)
            };
            c.player.handle(Input::PlayTracks {
                tracks: songs,
                start,
                radio: false,
            });
            c.player.handle(Input::Resolved {
                id: id("now"),
                result: Ok(super::super::stream_info(&stream(HOURS))),
            });
            c.input(Input::AudioStarted);
            let request = c.streams.resolve_of(&id("next")).unwrap();
            c.input(Input::Toggle);
            c.input(Input::Toggle);
            c.input(Input::AudioEnded);
            assert_eq!(c.player.resolving(), Some(&id("next")));
            assert_eq!(c.streams.resolve_of(&id("next")), Some(request));
            c.session_file.flush();
        }
    }

    #[test]
    fn previous_prefetches_only_a_track_that_started_or_joined() {
        let src = |url: &str| StreamSource {
            url: url.into(),
            ..StreamSource::default()
        };
        let mut s = Streams::default();
        assert_eq!(s.replace_loaded(id("a"), src("a"), false), None);
        s.mark_heard();
        assert_eq!(s.replace_loaded(id("a"), src("a"), false), None);
        assert_eq!(
            s.replace_loaded(id("b"), src("b"), false),
            Some((src("a"), true))
        );
        assert_eq!(
            s.replace_loaded(id("c"), src("c"), true),
            Some((src("b"), false))
        );
        assert_eq!(
            s.replace_loaded(id("d"), src("d"), false),
            Some((src("c"), true))
        );
    }
}
