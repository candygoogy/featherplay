//! The play queue: history, the current track and Up Next.
//!
//! Shuffle only reorders the upcoming tracks; history, the current track and what Play next
//! put after it stay put. Turning shuffle off puts the remaining upcoming tracks back in
//! the order they were queued, including tracks added while shuffle was on.

mod tuning;
mod undo;

use std::collections::{HashMap, HashSet};
use std::ops::{Deref, DerefMut, Range};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use crate::model::{LikeStatus, ListEnd, RepeatMode, Track, TrackId, VideoType};

/// Pressing "previous" more than this far into a track restarts it instead.
const RESTART_THRESHOLD: Duration = Duration::from_secs(3);

/// A radio (or a list that autoplays) fetches more tracks once this many or fewer are left
/// after the current one, so Up next shows what's coming a few songs ahead.
pub const REFILL_AT: usize = 5;

/// The last revision given out (`Queue::revision`), across every queue of the process.
static REVISIONS: AtomicU64 = AtomicU64::new(0);

/// A queue's entries. Every mutable access gives them a new revision, so no change to them
/// can go unseen (a spurious one only costs the session a whole save).
///
/// The window's Up next and the session writer share these entries (`Queue::shared`).
/// Only a change with a snapshot still in use needs to copy them (`Arc::make_mut`).
#[derive(Clone, Debug, Default)]
struct Tracks {
    list: Arc<Vec<Track>>,
    // The small position save must not walk a long queue every few seconds.
    stations: OnceLock<Vec<usize>>,
    revision: u64,
    /// Bumps on every change that warrants rewriting `session.json` whole.
    /// Metadata-only stream duration updates (`set_duration`) bump `revision`
    /// without forcing a whole-file session rewrite during steady playback.
    save_revision: u64,
}

impl Tracks {
    fn bump(&mut self) {
        self.stations.take();
        let rev = REVISIONS.fetch_add(1, Ordering::Relaxed) + 1;
        self.revision = rev;
        self.save_revision = rev;
    }

    fn bump_metadata(&mut self) {
        self.stations.take();
        self.revision = REVISIONS.fetch_add(1, Ordering::Relaxed) + 1;
    }

    fn mut_metadata(&mut self) -> &mut Vec<Track> {
        self.bump_metadata();
        Arc::make_mut(&mut self.list)
    }

    /// `list` in place of the entries, without copying the old ones first.
    fn set(&mut self, list: Arc<Vec<Track>>) {
        self.bump();
        self.list = list;
    }

    /// Move the tail only once. If a reader holds the old entries, copy them straight
    /// into their final positions with room for the new ones.
    fn insert_many(&mut self, at: usize, tracks: impl ExactSizeIterator<Item = Track>) {
        if self.list.is_empty() {
            self.set(Arc::new(tracks.collect()));
        } else if let Some(list) = Arc::get_mut(&mut self.list) {
            list.splice(at..at, tracks);
            self.bump();
        } else {
            let (head, tail) = self.list.split_at(at);
            let mut list = Vec::with_capacity(self.list.len() + tracks.len());
            list.extend_from_slice(head);
            list.extend(tracks);
            list.extend_from_slice(tail);
            self.set(list.into());
        }
    }
}

impl Deref for Tracks {
    type Target = Vec<Track>;

    fn deref(&self) -> &Vec<Track> {
        &self.list
    }
}

impl DerefMut for Tracks {
    fn deref_mut(&mut self) -> &mut Vec<Track> {
        self.bump();
        Arc::make_mut(&mut self.list)
    }
}

/// The keys of entries that just came in.
type NewKeys = std::iter::Map<Range<u64>, fn(u64) -> EntryId>;

/// Fallback xorshift state, used when a seed would otherwise give the all-zero state.
const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackAction {
    /// Seek the current track to 0.
    Restart,
    /// The previous track is now current.
    Previous,
}

/// One entry of a queue, whatever its place: two copies of a song are two of these, and an
/// entry keeps its own through every edit, a late cover and a song version. A queue never
/// gives one out twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntryId(pub u64);

/// One of autoplay's songs that doesn't come now, and which of the queue's entries it goes
/// before, by its place: that holds whichever entry is there (`insert_as`, `take_out`).
#[derive(Clone, Debug)]
struct Resting {
    track: Track,
    key: EntryId,
    place: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Queue {
    /// Play order.
    tracks: Tracks,
    /// Which entry each of `tracks` is. Shared like those.
    keys: Arc<Vec<EntryId>>,
    next_key: u64,
    /// Quick Search can pick a song already in the queue, or the same song twice.
    /// Follow the last inserted occurrence, even if it then moves or disappears.
    last_pick: Option<EntryId>,
    index: usize,
    radio: bool,
    tuning: Option<Arc<crate::radio::Tuning>>,
    station: u64,
    shuffle: bool,
    repeat: RepeatMode,
    /// What a list does when it runs out. A radio continues whatever it is, except with
    /// Repeat All.
    list_end: ListEnd,
    /// Entry keys in queued order while shuffle is on. A song can keep its place while resting.
    original: Vec<EntryId>,
    /// Keys of the entries a radio continuation appended, including those that rest.
    continued: HashSet<EntryId>,
    /// Autoplay's songs that were to come before the queue stopped going on by itself
    /// (`settle`), in their order. They are saved with the queue, so any change of them or
    /// their places gives it a new revision.
    resting: Vec<Resting>,
    /// Keys of the entries Add to queue put at the end (`enqueue`) and that still wait
    /// there, which a list's later tracks go before (`extend_list`).
    added: HashSet<EntryId>,
    /// Keys of the entries the user put in one by one or as a list, with Play next or Add
    /// to queue, wherever they are now.
    picked: HashSet<EntryId>,
    /// Keys of the entries Play next put ahead of the rest. They stay there, in that order,
    /// through a shuffle and a list's later tracks (`promised_ahead`), until they play or
    /// the user puts them elsewhere.
    promised: HashSet<EntryId>,
    /// Only the waiting picks survive a replacement, for the life of its message.
    displaced: Option<Arc<Vec<Track>>>,
    /// The last edit, while it can be undone.
    undo: Option<undo::Undo>,
    /// Up next was cleared since the list was played: more of it (`extend_list`) is let go.
    list_cleared: bool,
    rng: u64,
}

impl Queue {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the whole queue and makes `tracks[start]` current (clamped to the last track).
    /// If shuffle is on, the new upcoming tracks are shuffled.
    pub fn replace(&mut self, tracks: Vec<Track>, start: usize, radio: bool) {
        self.replace_shared(tracks.into(), start, radio);
    }

    /// A restored session already owns the same kind of snapshot the window uses.
    pub(crate) fn replace_shared(&mut self, tracks: Arc<Vec<Track>>, start: usize, radio: bool) {
        self.last_pick = None;
        self.keys = Arc::new(self.new_keys(tracks.len()).collect());
        self.index = start.min(tracks.len().saturating_sub(1));
        self.tracks.set(tracks);
        self.radio = radio;
        self.tuning = None;
        self.station = self.revision();
        self.original = Vec::new();
        self.continued = HashSet::new();
        self.resting = Vec::new();
        self.added = HashSet::new();
        self.picked = HashSet::new();
        self.promised = HashSet::new();
        self.list_cleared = false;
        if self.shuffle {
            self.original = self.keys.to_vec();
            self.shuffle_upcoming();
        }
    }

    pub fn current(&self) -> Option<&Track> {
        self.tracks.get(self.index)
    }

    /// The track played before the current one, the one "previous" goes back to.
    pub fn previous(&self) -> Option<&Track> {
        self.tracks.get(self.index.checked_sub(1)?)
    }

    /// The track `advance_past(skip)` would move to, without moving.
    pub fn peek_next_past(&self, skip: impl Fn(&Track) -> bool) -> Option<&Track> {
        self.tracks.get(self.next_index(skip)?)
    }

    pub(crate) fn peek_next_without_wrap(&self, skip: impl Fn(&Track) -> bool) -> Option<&Track> {
        self.tracks.get(self.next_indices(skip, false).next()?)
    }

    /// Moves to the next track and returns it. Repeat One stays on the current track,
    /// Repeat All (or a music list set to `ListEnd::Restart`) wraps to the first track that no
    /// continuation appended, and otherwise it returns `None` at the end (the last track
    /// stays current).
    pub fn advance(&mut self) -> Option<&Track> {
        self.advance_past(|_| false)
    }

    /// `advance()`, passing over the tracks `skip` picks; they go to history. Repeat One
    /// stays on the current track whatever `skip` says. When only skipped tracks are left
    /// (Repeat All included, so it can't loop), it returns `None` and nothing moves.
    pub fn advance_past(&mut self, skip: impl Fn(&Track) -> bool) -> Option<&Track> {
        self.advance_with(skip, true)
    }

    pub(crate) fn advance_without_wrap(&mut self, skip: impl Fn(&Track) -> bool) -> Option<&Track> {
        self.advance_with(skip, false)
    }

    fn advance_with(&mut self, skip: impl Fn(&Track) -> bool, wrap: bool) -> Option<&Track> {
        let next = self.next_indices(skip, wrap).next()?;
        if self.repeat != RepeatMode::One {
            self.went_on(next);
        }
        let promised = self.promised.len();
        if next < self.index {
            self.promised.clear();
        } else if promised > 0 {
            for key in &self.keys[self.index..=next] {
                self.promised.remove(key);
            }
        }
        if self.promised.len() != promised {
            // The session must save that too, or the song comes next again after a restart.
            self.tracks.bump();
        }
        self.passes_resting(next);
        let again = next < self.index;
        self.index = next;
        if again {
            // Round again only what the user chose, not what autoplay played in between.
            self.drop_upcoming_continuation();
        }
        self.current()
    }

    /// The next `n` tracks `advance_past(skip)` would move to, one after another, without
    /// moving: at most one lap round the queue. Repeat One gives the current track.
    pub fn peek_ahead_past(
        &self,
        n: usize,
        skip: impl Fn(&Track) -> bool,
    ) -> impl Iterator<Item = &Track> {
        self.next_indices(skip, true)
            .take(n)
            .map(|i| &self.tracks[i])
    }

    /// The index of the next track `skip` doesn't pick, at most one lap round the queue.
    fn next_index(&self, skip: impl Fn(&Track) -> bool) -> Option<usize> {
        self.next_indices(skip, true).next()
    }

    /// Two disjoint ranges give at most one lap, even when every entry is skipped.
    fn next_indices(
        &self,
        skip: impl Fn(&Track) -> bool,
        wrap: bool,
    ) -> impl Iterator<Item = usize> {
        let one = self.repeat == RepeatMode::One;
        let after = (self.index + 1).min(self.tracks.len());
        let first = if one {
            self.index..after
        } else {
            after..self.tracks.len()
        };
        let wrap = if wrap && self.wraps() { after } else { 0 };
        first.chain(0..wrap).filter(move |&i| {
            let theirs = i < after && self.continued.contains(&self.keys[i]);
            one || (!theirs && !skip(&self.tracks[i]))
        })
    }

    /// Whether the end of the queue goes back to its first track.
    fn wraps(&self) -> bool {
        match self.repeat {
            RepeatMode::All => true,
            // The music preference restarts lists instead of starting radio.
            // Neither is a request to replay an episode or a finished show.
            RepeatMode::Off => {
                !self.radio
                    && self.list_end == ListEnd::Restart
                    && self
                        .tracks
                        .last()
                        .is_none_or(|t| t.video_type != VideoType::Episode)
            }
            RepeatMode::One => false,
        }
    }

    /// Whether "previous" goes to another track from here (`back`).
    pub fn goes_back(&self, position: Duration) -> bool {
        position <= RESTART_THRESHOLD && self.index > 0
    }

    /// "Previous": restarts the track if more than 3 s in, or if there is no previous track.
    pub fn back(&mut self, position: Duration) -> BackAction {
        if !self.goes_back(position) {
            return BackAction::Restart;
        }
        self.passes_resting(self.index - 1);
        self.index -= 1;
        if self.repeat == RepeatMode::All {
            self.rest();
        }
        BackAction::Previous
    }

    /// The entry at `to` is about to be the current one. The songs that rest come after it
    /// wherever they are, so for those from further up that is another place.
    fn passes_resting(&mut self, to: usize) {
        let last = self.index.max(to);
        if self.resting.iter().any(|r| r.place <= last) {
            self.tracks.bump();
        }
    }

    /// Inserts `track` right after the current one. On an empty queue it becomes current.
    pub fn play_next(&mut self, track: Track) {
        let at = (self.index + 1).min(self.tracks.len());
        let queued_at = if at == 0 {
            0
        } else {
            self.queued_after_current()
        };
        let keys = self.insert_many(at, vec![track], queued_at);
        self.picked.extend(keys.clone());
        if at > 0 {
            self.promised.extend(keys);
        }
    }

    /// Play next in one edit, after the previous pick if it's still ahead. Only the
    /// final order should reach preload planning, the window and the session writer.
    pub fn play_next_all(&mut self, tracks: Vec<Track>, after: Option<&TrackId>) {
        if tracks.is_empty() {
            return;
        }
        if self.tracks.is_empty() {
            self.enqueue(tracks);
            self.last_pick = self.keys.last().copied();
            return;
        }
        let offset = after
            .and_then(|id| {
                if let Some(key) = self.last_pick {
                    // A removed or already played pick must not match another copy.
                    let offset = self.keys[self.index + 1..].iter().position(|&k| k == key)?;
                    if self.upcoming()[offset].ids().any(|i| i == id) {
                        return Some(offset);
                    }
                }
                self.upcoming()
                    .iter()
                    .position(|t| t.ids().any(|i| i == id))
            })
            .map_or(0, |i| i + 1);
        // As with Play next followed by a move, the move affects only play order.
        // Turning shuffle off still puts this batch just after the current entry.
        let ahead = offset <= self.promised_ahead();
        let mut inserted =
            self.insert_many(self.index + 1 + offset, tracks, self.queued_after_current());
        self.picked.extend(inserted.clone());
        if ahead {
            self.promised.extend(inserted.clone());
        }
        self.last_pick = inserted.next_back();
    }

    /// Adds `tracks` to the end of the normal queue, before any autoplay continuation.
    /// On an empty queue the first one becomes current.
    pub fn enqueue(&mut self, tracks: Vec<Track>) {
        let base = (self.index + 1).min(self.tracks.len());
        let at = self.autoplay_start().map_or(self.tracks.len(), |start| {
            base + start.max(self.promised_ahead())
        });
        // In queued order too: before the first autoplay track still to come (one already
        // played may sit earlier there, before tracks queued after it).
        let first_autoplay = self.keys.get(at).copied();
        let queued_at = first_autoplay
            .and_then(|first| self.original.iter().position(|&k| k == first))
            .unwrap_or(self.original.len());
        let keys = self.insert_many(at, tracks, queued_at);
        self.picked.extend(keys.clone());
        self.added.extend(keys);
    }

    /// Adds `tracks` before that one of `upcoming()`, or after them all, as part of what
    /// it is a part of: what Play next put ahead, or what waits at the end.
    pub fn insert(&mut self, tracks: Vec<Track>, row: usize) {
        let base = (self.index + 1).min(self.tracks.len());
        let at = (base + row).min(self.tracks.len());
        let ahead = at - base < self.promised_ahead();
        let beside = self.keys.get(at).copied();
        let waits = beside.is_none_or(|key| self.added.contains(&key));
        let queued_at = beside
            .and_then(|key| self.original.iter().position(|&k| k == key))
            .unwrap_or(self.original.len());
        let keys = self.insert_many(at, tracks, queued_at);
        self.picked.extend(keys.clone());
        if waits {
            self.added.extend(keys.clone());
        }
        if ahead {
            self.promised.extend(keys);
        }
    }

    /// More of the list that's playing, arrived after it started (a long playlist's later
    /// pages): after the list's upcoming tracks and what Play next put ahead, before any Add
    /// to queue put after them (where those would be had the whole list been read) and any a
    /// continuation appended, which loses those that are among them. With `mix_seed` (the
    /// list was shuffled), or with shuffle on, each goes to a random place among the list's
    /// upcoming tracks instead, still after what Play next put ahead. On an empty queue the
    /// first one becomes current. Nothing once Up next was cleared since the list was played.
    pub fn extend_list(&mut self, tracks: Vec<Track>, mix_seed: Option<u64>) {
        self.also(|without| without.extend_list(tracks.clone(), mix_seed));
        if self.list_cleared {
            return;
        }
        if let Some(seed) = mix_seed {
            self.rng = seed ^ GOLDEN;
        }
        if self.rng == 0 {
            self.rng = GOLDEN;
        }
        if tracks.is_empty() {
            return;
        }
        let base = (self.index + 1).min(self.tracks.len());
        // Autoplay can have brought some of them already, as it does soon after a short start.
        if !self.continued.is_empty() {
            let come: HashSet<&TrackId> = tracks.iter().flat_map(Track::ids).collect();
            let again: Vec<usize> = (self.tracks[base..].iter().zip(&self.keys[base..]))
                .enumerate()
                .filter(|(_, (t, k))| {
                    self.continued.contains(k) && t.ids().any(|id| come.contains(id))
                })
                .map(|(i, _)| i)
                .collect();
            let mut resting = std::mem::take(&mut self.resting);
            let replaced = resting.extract_if(.., |r| r.track.ids().any(|id| come.contains(id)));
            self.forget(replaced.map(|r| r.key));
            self.resting = resting;
            self.remove_items(&again);
        }
        let own = |k: &EntryId| !self.continued.contains(k) && !self.added.contains(k);
        let ahead = self.promised_ahead();
        let last = self.keys[base..].iter().rposition(own);
        let list_end = base + last.map_or(ahead, |last| ahead.max(last + 1));
        if mix_seed.is_none() && !self.shuffle {
            let _ = self.insert_many(list_end, tracks, 0);
            return;
        }
        // In queued order they go where the list's own tracks end, too.
        let queued_at = self
            .original
            .iter()
            .rposition(own)
            .map_or(0, |last| last + 1);
        let base = base + ahead;
        let old = list_end - base;
        if tracks.len() == 1 {
            let at = (Self::next_random(&mut self.rng) % (old + 1) as u64) as usize;
            let _ = self.insert_many(base + at, tracks, queued_at);
            return;
        }
        // Draw the same positions as inserting one song at a time, shifting only indices.
        // The existing songs stay in relative order, and the autoplay tail moves once.
        let len = old + tracks.len();
        let mut order = Vec::with_capacity(len);
        order.extend(0..old);
        for end in old..len {
            let at = (Self::next_random(&mut self.rng) % (end + 1) as u64) as usize;
            order.insert(at, end);
        }
        let _ = self.insert_many(list_end, tracks, queued_at);
        self.reorder(base, order);
    }

    /// The host's songs in place of all that is to come. The listener added none of them.
    pub fn follow_host(&mut self, tracks: Vec<Track>) {
        self.tuning = None;
        self.clear_upcoming();
        let _ = self.insert_many(self.tracks.len(), tracks, self.original.len());
    }

    /// Whether `move_items` changes anything.
    pub fn can_move(&self, from: &[usize], to: usize) -> bool {
        let len = self.upcoming().len();
        rows_of(from, len)
            && to <= len - from.len()
            && (from[0], from[from.len() - 1]) != (to, to + from.len() - 1)
    }

    /// Moves upcoming tracks together: they keep their order, and the first of them ends up
    /// at `to`. Indices are into `upcoming()` and go up. Says whether anything changed, which
    /// it does not when one of them is out of range.
    pub fn move_items(&mut self, from: &[usize], to: usize) -> bool {
        if !self.can_move(from, to) {
            return false;
        }
        // In the rows left behind, each boundary shifts by the number
        // of selected rows before it. The selection is already sorted.
        let left_before = |end| end - from.partition_point(|&row| row < end);
        let base = self.index + 1;
        // What was to come next and goes further down no longer is.
        if to > left_before(self.promised_ahead()) {
            for &i in from {
                self.promised.remove(&self.keys[base + i]);
            }
        }
        // One of autoplay's that goes in among the list's own is one of those.
        if let Some(at) = self.autoplay_start()
            && to < left_before(at)
        {
            for &i in from.iter().filter(|&&i| i >= at) {
                if self.continued.remove(&self.keys[base + i]) {
                    self.picked.insert(self.keys[base + i]);
                }
            }
        }
        let start = from[0];
        let count = from.len();
        if from[count - 1] == start + count - 1 {
            // Moving one block only changes the rows between its two positions.
            let span = base + start.min(to)..base + start.max(to) + count;
            let left = if start < to { count } else { start - to };
            self.tracks[span.clone()].rotate_left(left);
            Arc::make_mut(&mut self.keys)[span].rotate_left(left);
        } else {
            let len = self.upcoming().len();
            let mut selected = from.iter().copied().peekable();
            let mut rest = (0..len).filter(|i| selected.next_if_eq(i).is_none());
            let mut order = Vec::with_capacity(len);
            order.extend(rest.by_ref().take(to));
            order.extend_from_slice(from);
            order.extend(rest);
            self.reorder(base, order);
        }
        true
    }

    /// Whether `play_next_upcoming` changes anything: a place, or only a mark.
    pub fn can_play_next(&self, from: &[usize]) -> bool {
        let theirs = |k: &EntryId| {
            self.promised.contains(k)
                && self.picked.contains(k)
                && !self.continued.contains(k)
                && !self.added.contains(k)
        };
        rows_of(from, self.upcoming().len())
            && (self.can_move(from, 0)
                || !self.keys[self.index + 1..][..from.len()].iter().all(theirs))
    }

    /// Play next on upcoming tracks: they move right after the current one (`from` is as for
    /// `move_items`) and are the user's pick from then on, as `play_next` would have put
    /// them: no longer autoplay tracks nor waiting at the end, so Add to queue and a list's
    /// later tracks go after them. Says whether anything changed.
    pub fn play_next_upcoming(&mut self, from: &[usize]) -> bool {
        if !self.can_play_next(from) {
            return false;
        }
        let first = self.index + 1;
        if !self.move_items(from, 0) {
            // Not moved, but the session must still save their marks.
            self.tracks.bump();
        }
        for key in &self.keys[first..first + from.len()] {
            self.continued.remove(key);
            self.added.remove(key);
            self.picked.insert(*key);
            self.promised.insert(*key);
        }
        true
    }

    /// How many of `upcoming()` stay where they are when the rest is put in another order:
    /// all up to the last one Play next put there.
    fn promised_ahead(&self) -> usize {
        if self.promised.is_empty() {
            return 0;
        }
        let base = (self.index + 1).min(self.keys.len());
        self.keys[base..]
            .iter()
            .rposition(|k| self.promised.contains(k))
            .map_or(0, |last| last + 1)
    }

    /// Where Play next goes when shuffle is turned off.
    fn queued_after_current(&self) -> usize {
        let current = self.keys[self.index];
        self.original
            .iter()
            .position(|&k| k == current)
            .map_or(self.original.len(), |pos| pos + 1)
    }

    /// Whether `remove_items` removes anything.
    pub fn can_remove(&self, gone: &[usize]) -> bool {
        rows_of(gone, self.upcoming().len())
    }

    /// Removes upcoming tracks. `gone` is as for `move_items`.
    pub fn remove_items(&mut self, gone: &[usize]) -> bool {
        if !self.can_remove(gone) {
            return false;
        }
        let base = self.index + 1;
        let keys = self.entry_ids();
        self.forget(gone.iter().map(move |&i| keys[base + i]));
        self.take_out(gone);
        true
    }

    /// Takes the upcoming tracks `gone` (as for `move_items`) out of the entries, and closes
    /// the gaps for the songs that rest.
    fn take_out(&mut self, gone: &[usize]) {
        let base = self.index + 1;
        for resting in &mut self.resting {
            resting.place -= gone.partition_point(|&i| base + i < resting.place);
        }
        if let [first, ..] = gone
            && base + first + gone.len() == self.tracks.len()
        {
            // Autoplay's songs mostly are the whole end: a shared queue isn't copied for it.
            self.keep_first(base + first);
            return;
        }
        self.tracks.bump();
        remove_rows(&mut self.tracks.list, base, gone);
        remove_rows(&mut self.keys, base, gone);
    }

    /// Autoplay's songs that rest don't come back.
    fn drop_resting(&mut self) {
        if !self.resting.is_empty() {
            let resting = std::mem::take(&mut self.resting);
            self.forget(resting.into_iter().map(|r| r.key));
            self.tracks.bump();
        }
    }

    /// Drops every upcoming track. History and the current track stay.
    pub fn clear_upcoming(&mut self) {
        self.list_cleared = true;
        self.drop_resting();
        let keep = (self.index + 1).min(self.tracks.len());
        if keep < self.tracks.len() {
            self.forget(self.entry_ids()[keep..].iter().copied());
            self.keep_first(keep);
        }
    }

    fn keep_first(&mut self, len: usize) {
        self.tracks.bump();
        truncate_shared(&mut self.tracks.list, len);
        truncate_shared(&mut self.keys, len);
    }

    /// Only permanent removals come here. A forgotten key still in queued order would
    /// count as a list entry and could put a later page after songs added to the queue.
    fn forget(&mut self, gone: impl Iterator<Item = EntryId>) {
        let mut removed = self
            .shuffle
            .then(|| HashSet::with_capacity(gone.size_hint().0));
        for id in gone {
            self.continued.remove(&id);
            self.added.remove(&id);
            self.picked.remove(&id);
            self.promised.remove(&id);
            if let Some(removed) = &mut removed {
                removed.insert(id);
            }
        }
        if let Some(removed) = removed.filter(|set| !set.is_empty()) {
            self.original.retain(|id| !removed.contains(id));
            shrink_sparse(&mut self.original);
        }
        for marks in [
            &mut self.continued,
            &mut self.added,
            &mut self.picked,
            &mut self.promised,
        ] {
            if marks.len() < marks.capacity() / 2 {
                marks.shrink_to_fit();
            }
        }
    }

    /// Turning shuffle on (or on again) shuffles the upcoming tracks with `seed`.
    /// Turning it off restores their queued order; `seed` is then ignored. What Play next
    /// put ahead stays there either way.
    pub fn set_shuffle(&mut self, on: bool, seed: u64) {
        if on {
            if !self.shuffle {
                self.original = self.keys.to_vec();
                self.shuffle = true;
            }
            self.seed(seed);
            self.shuffle_upcoming();
        } else if self.shuffle {
            self.shuffle = false;
            self.restore_upcoming_order();
            // Autoplay's come after the list again, in their own queued order.
            sort_queued(&mut self.resting, &self.original, |r| r.key);
            self.original = Vec::new();
            if !self.resting.is_empty() {
                for resting in &mut self.resting {
                    resting.place = self.tracks.len();
                }
                self.tracks.bump();
            }
        }
    }

    fn seed(&mut self, seed: u64) {
        self.rng = match seed ^ GOLDEN {
            0 => GOLDEN,
            state => state,
        };
    }

    pub fn set_repeat(&mut self, mode: RepeatMode) {
        self.repeat = mode;
    }

    pub fn set_list_end(&mut self, list_end: ListEnd) {
        self.list_end = list_end;
    }

    /// Every entry in play order (history, the current track, then Up next), and the
    /// current one's index into them (the length when there's none).
    pub fn all(&self) -> (&[Track], usize) {
        (&self.tracks, self.index.min(self.tracks.len()))
    }

    pub(crate) fn stations(&self) -> &[usize] {
        self.tracks.stations.get_or_init(|| {
            self.tracks
                .iter()
                .enumerate()
                .filter_map(|(i, t)| t.is_live().then_some(i))
                .collect()
        })
    }

    /// Changes whenever the entries may have (any of them, their order or their number),
    /// and never comes back: the same number means the same entries. Moving through the
    /// queue (`advance`, `back`) leaves it. A fresh queue's is 0.
    pub fn revision(&self) -> u64 {
        self.tracks.revision
    }

    /// Like `revision`, but skips metadata-only stream duration fills (`set_duration`) so
    /// steady playback keeps writing only `session-position.json` instead of rewriting
    /// `session.json` whole.
    pub fn save_revision(&self) -> u64 {
        self.tracks.save_revision
    }

    /// The tracks after the current one, in play order.
    pub fn upcoming(&self) -> &[Track] {
        self.tracks.get(self.index + 1..).unwrap_or(&[])
    }

    /// Every entry, shared rather than copied, and where `upcoming` starts in them: the
    /// window's copy of what's up next holds these until the queue changes.
    pub fn shared(&self) -> (Arc<Vec<Track>>, usize) {
        let from = (self.index + 1).min(self.tracks.len());
        (self.tracks.list.clone(), from)
    }

    /// Which entry each of `shared` is.
    pub fn entry_ids(&self) -> Arc<Vec<EntryId>> {
        self.keys.clone()
    }

    /// Entries are numbered in arrival order, before any shuffle. Comparing
    /// this before and after a batch identifies its entries even if they moved.
    pub fn next_entry(&self) -> EntryId {
        EntryId(self.next_key)
    }

    /// Which entry is the current one.
    pub fn current_id(&self) -> Option<EntryId> {
        self.keys.get(self.index).copied()
    }

    /// Where these entries are in `upcoming()`, going up. One that is not to come (it was
    /// removed, or it plays by now) is left out.
    pub fn rows(&self, ids: &[EntryId]) -> Vec<usize> {
        let base = (self.index + 1).min(self.keys.len());
        let upcoming = self.keys[base..].iter();
        match ids {
            [] => Vec::new(),
            [id] => upcoming.clone().position(|k| k == id).into_iter().collect(),
            _ => {
                let ids: HashSet<_> = ids.iter().collect();
                let rows = upcoming.enumerate().filter(|(_, k)| ids.contains(k));
                rows.map(|(i, _)| i).collect()
            }
        }
    }

    /// Changes the entries from `from` on that `matches` picks, also in the queue without
    /// the last edit. Returns whether any entry changed.
    fn change(
        &mut self,
        from: usize,
        matches: &dyn Fn(&Track) -> bool,
        change: &dyn Fn(&mut Track),
    ) -> bool {
        self.change_with(from, true, matches, change)
    }

    fn change_with(
        &mut self,
        from: usize,
        persist_whole: bool,
        matches: &dyn Fn(&Track) -> bool,
        change: &dyn Fn(&mut Track),
    ) -> bool {
        self.also(|without| {
            without.change_with(from, persist_whole, matches, change);
        });
        let mut rests = false;
        for resting in self.resting.iter_mut().filter(|r| matches(&r.track)) {
            change(&mut resting.track);
            rests = true;
        }
        // Looked at first: a mutable access copies entries the window shares.
        if !self.tracks[from..].iter().any(matches) {
            if rests {
                if persist_whole {
                    self.tracks.bump();
                } else {
                    self.tracks.bump_metadata();
                }
            }
            return rests;
        }
        let tracks = if persist_whole {
            &mut self.tracks[from..]
        } else {
            &mut self.tracks.mut_metadata()[from..]
        };
        tracks.iter_mut().filter(|t| matches(t)).for_each(change);
        true
    }

    /// Sets `duration` on every entry `matches` picks. Returns whether any entry changed.
    pub fn set_duration(&mut self, matches: impl Fn(&Track) -> bool, duration: Duration) -> bool {
        let matches = |t: &Track| t.duration != Some(duration) && matches(t);
        self.change_with(0, false, &matches, &|t| t.duration = Some(duration))
    }

    /// Sets `like` on every entry of the track `id`. Returns whether any entry changed.
    pub fn set_like(&mut self, id: &TrackId, like: LikeStatus) -> bool {
        let matches = |t: &Track| t.id == *id && t.like != like;
        self.change(0, &matches, &|t| t.like = like)
    }

    /// Forget the previous account's ratings and library actions in history, now playing and Up next.
    pub(crate) fn clear_account_data(&mut self) -> bool {
        let mut changed = crate::model::clear_account_data(&mut self.tracks.list);
        for Resting { track, .. } in &mut self.resting {
            changed |= track.has_account_data();
            track.clear_account_data();
        }
        if changed {
            self.tracks.bump();
        }
        changed
    }

    /// Refreshes the cover for this recording and fills missing album, duration and
    /// artist links from the host or catalog. Returns whether any entry changed.
    /// Only the host can replace an existing cover, and only the catalog what a host wrote
    /// (`Track::take_words`). A late solo lookup can arrive after Catch up, a pause, or even
    /// leaving the room.
    pub(crate) fn fill_details(&mut self, t: &Track, from_host: bool) -> bool {
        let cover = |e: &Track| {
            t.thumbnail.is_some()
                && (from_host || e.thumbnail.is_none())
                && e.thumbnail != t.thumbnail
        };
        let bare_artists = |e: &Track| e.artists.iter().all(|a| a.id.is_none());
        let words = |e: &Track| !from_host && e.wants_words(t);
        let lacks = |e: &Track| {
            e.id == t.id
                && e.is_live() == t.is_live()
                && (words(e)
                    || cover(e)
                    || (!e.has_album() && t.has_album())
                    || (e.duration.is_none() && t.duration.is_some())
                    || (bare_artists(e) && !bare_artists(t)))
        };
        self.change(0, &lacks, &|e| {
            if words(e) {
                e.take_words(t);
            }
            if cover(e) {
                e.thumbnail.clone_from(&t.thumbnail);
            }
            if !e.has_album() && t.has_album() {
                e.album.clone_from(&t.album);
            }
            if e.duration.is_none() {
                e.duration = t.duration;
            }
            if bare_artists(e) && !bare_artists(t) {
                e.artists.clone_from(&t.artists);
            }
        })
    }

    /// The current entry, if it's the music video `video` without a song version yet,
    /// becomes `song` (`Track::into_song_version`). Returns whether it changed.
    pub fn set_current_song_version(&mut self, video: &TrackId, song: &Track) -> bool {
        if song.video_type != VideoType::Song
            || !self.current().is_some_and(|t| lacks_song_version(t, video))
        {
            return false;
        }
        self.also(|without| {
            without.set_current_song_version(video, song);
        });
        let t = &mut self.tracks[self.index];
        t.counterpart = Some(Box::new(song.clone()));
        t.swap_version();
        true
    }

    /// The upcoming entries of the music video `video` that know no song version become
    /// `song` (`Track::into_song_version`). Returns whether any did.
    pub fn set_song_version(&mut self, video: &TrackId, song: &Track) -> bool {
        let base = (self.index + 1).min(self.tracks.len());
        let matches = |t: &Track| lacks_song_version(t, video);
        self.change(base, &matches, &|t| {
            t.counterpart = Some(Box::new(song.clone()));
            if t.song_version().is_some() {
                t.swap_version();
            }
        })
    }

    /// The upcoming entries with a known counterpart play as their song versions (`songs`)
    /// or as the videos. Returns whether any changed.
    pub fn set_versions(&mut self, songs: bool) -> bool {
        let base = (self.index + 1).min(self.tracks.len());
        let swaps = |t: &Track| {
            if songs {
                t.song_version().is_some()
            } else {
                t.video_version().is_some()
            }
        };
        self.change(base, &swaps, &Track::swap_version)
    }

    /// Whether this is a radio queue (it continues by itself).
    pub fn is_radio(&self) -> bool {
        self.radio
    }

    pub fn is_shuffled(&self) -> bool {
        self.shuffle
    }

    /// The index into `upcoming()` of the first track a radio continuation appended, where
    /// the Up next panel shows its "Autoplay" divider.
    pub fn autoplay_start(&self) -> Option<usize> {
        if self.continued.is_empty() {
            return None;
        }
        let base = (self.index + 1).min(self.keys.len());
        self.keys[base..]
            .iter()
            .position(|k| self.continued.contains(k))
    }

    /// The stretches of `upcoming()` the user put there, in order.
    pub fn picked_ranges(&self) -> Vec<Range<usize>> {
        self.ranges(&self.picked)
    }

    /// The stretches of `upcoming()` a continuation appended, in order. The user's moves can
    /// leave others among them.
    pub fn autoplay_ranges(&self) -> Vec<Range<usize>> {
        self.ranges(&self.continued)
    }

    fn ranges(&self, of: &HashSet<EntryId>) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = Vec::new();
        if of.is_empty() {
            return out;
        }
        let base = (self.index + 1).min(self.keys.len());
        for (i, key) in self.keys[base..].iter().enumerate() {
            if !of.contains(key) {
                continue;
            }
            match out.last_mut() {
                Some(last) if last.end == i => last.end += 1,
                _ => out.push(i..i + 1),
            }
        }
        out
    }

    /// Whether the current track is one a continuation appended.
    pub fn current_is_autoplay(&self) -> bool {
        self.keys
            .get(self.index)
            .is_some_and(|k| self.continued.contains(k))
    }

    /// The queue positions added by autoplay, for saving with a session.
    pub fn continuation_indices(&self) -> Vec<usize> {
        self.positions(&self.continued)
    }

    /// The queue positions the user put there, for saving with a session.
    pub fn picked_indices(&self) -> Vec<usize> {
        self.positions(&self.picked)
    }

    /// The queue positions of what still plays before the rest, for saving with a session.
    pub fn promised_indices(&self) -> Vec<usize> {
        self.positions(&self.promised)
    }

    fn positions(&self, of: &HashSet<EntryId>) -> Vec<usize> {
        if of.is_empty() {
            return Vec::new();
        }
        let mut positions = Vec::with_capacity(of.len().min(self.keys.len()));
        for (i, key) in self.keys.iter().enumerate() {
            if of.contains(key) {
                positions.push(i);
            }
        }
        positions
    }

    /// Restores the autoplay marks for queue positions saved with a session, after `replace`
    /// with its queue. They are written in the same file as that queue, so they match it;
    /// positions past its end (a hand-edited file) are ignored.
    pub fn restore_continuation_indices(&mut self, indices: &[usize]) {
        let before = self.continued.len();
        mark_positions(&mut self.continued, &self.keys, indices);
        if before != self.continued.len() {
            self.tracks.bump();
        }
    }

    /// The same for what the user put there. A promise past the current track holds on.
    pub fn restore_picks(&mut self, picked: &[usize], promised: &[usize]) {
        if mark_positions(&mut self.picked, &self.keys, picked) {
            self.tracks.bump();
        }
        mark_positions(&mut self.promised, &self.keys, promised);
    }

    /// Every queue position in queued order while shuffled, for saving with a session.
    pub fn queued_indices(&self) -> Vec<usize> {
        if !self.shuffle {
            return Vec::new();
        }
        let at: HashMap<_, _> = self.keys.iter().zip(0..).collect();
        let mut queued = Vec::with_capacity(self.keys.len());
        queued.extend(self.original.iter().filter_map(|key| at.get(key).copied()));
        queued
    }

    /// Shuffled as it was saved, with the queued order to go back to. Unless `queued` has each
    /// position once (an older or a damaged file) the queue is as one that wasn't shuffled.
    pub fn restore_shuffle(&mut self, queued: &[usize], seed: u64) {
        let mut missing = vec![true; self.keys.len()];
        let once = |&i: &usize| missing.get_mut(i).is_some_and(std::mem::take);
        if queued.is_empty() || queued.len() != self.keys.len() || !queued.iter().all(once) {
            return;
        }
        self.original = queued.iter().map(|&i| self.keys[i]).collect();
        self.shuffle = true;
        self.seed(seed);
    }

    /// Whether this queue continues with radio tracks: a radio, and a list with
    /// `ListEnd::Autoplay`, without Repeat All (which starts them again instead).
    pub fn continues(&self) -> bool {
        self.repeat != RepeatMode::All && (self.radio || self.list_end == ListEnd::Autoplay)
    }

    /// After `set_repeat` or `set_list_end`: autoplay's songs that are to come rest with
    /// Repeat All, and are in their places again after it, so that someone who only passes it
    /// loses nothing. A list that ends otherwise has none.
    pub fn settle(&mut self) {
        if self.continues() {
            self.wake();
        } else if self.radio || self.list_end == ListEnd::Autoplay {
            self.rest();
        } else {
            self.drop_upcoming_continuation();
            self.drop_resting();
            self.set_tuning(None);
        }
    }

    pub(crate) fn rest(&mut self) {
        let gone = self.upcoming_continuation();
        if gone.is_empty() {
            return;
        }
        let base = self.index + 1;
        let resting = gone.iter().enumerate().map(|(before, &i)| Resting {
            track: self.tracks[base + i].clone(),
            key: self.keys[base + i],
            place: base + i - before,
        });
        let mut resting: Vec<_> = resting.collect();
        self.take_out(&gone);
        // Those from before come after them: they were further down.
        resting.append(&mut self.resting);
        self.resting = resting;
    }

    fn wake(&mut self) {
        if self.resting.is_empty() {
            return;
        }
        let mut resting = std::mem::take(&mut self.resting);
        if self.shuffle {
            // In queued order they come last, as they did (`rest` left their keys there), and
            // those from before the shuffle as they stand.
            let mut late: Vec<_> = resting.iter().map(|r| r.key).collect();
            sort_queued(&mut late, &self.original, |key| *key);
            let woken: HashSet<_> = late.iter().copied().collect();
            self.original.retain(|key| !woken.contains(key));
            self.original.append(&mut late);
        }
        let first = (self.index + 1).min(self.tracks.len()) + self.promised_ahead();
        // Take each run from the end, no later than the one after it. Move the
        // songs straight back into the list without copying their titles and covers.
        let mut at = self.tracks.len();
        while let Some(run) = resting.chunk_by(|a, b| a.place == b.place).next_back() {
            at = run[0].place.clamp(first, at);
            let start = resting.len() - run.len();
            Arc::make_mut(&mut self.keys).splice(at..at, run.iter().map(|r| r.key));
            self.tracks
                .insert_many(at, resting.drain(start..).map(|r| r.track));
        }
    }

    /// The queue with autoplay's songs in their places, as it's saved, if any rest now.
    pub(crate) fn awake(&self) -> Option<Self> {
        if self.resting.is_empty() {
            return None;
        }
        let mut queue = self.clone();
        queue.wake();
        Some(queue)
    }

    /// Radio queues, and lists that autoplay, ask for more tracks when `REFILL_AT` or fewer
    /// are left.
    pub fn needs_continuation(&self) -> bool {
        self.continues() && self.upcoming().len() <= REFILL_AT
    }

    /// Drops the upcoming tracks a continuation appended. Returns whether any were.
    pub fn drop_upcoming_continuation(&mut self) -> bool {
        let gone = self.upcoming_continuation();
        self.remove_items(&gone)
    }

    /// Which of `upcoming()` a continuation appended.
    fn upcoming_continuation(&self) -> Vec<usize> {
        self.autoplay_ranges().into_iter().flatten().collect()
    }

    /// Appends radio continuation tracks, skipping ids already in the queue (history
    /// included) and repeats within `tracks`. A music video and its song version count as
    /// one recording.
    pub fn append_continuation(&mut self, tracks: Vec<Track>) {
        self.radio_page(tracks.into(), false);
    }

    fn append_new(&mut self, tracks: Vec<Track>) {
        // By their place in the page, so that a song has the same key in both queues,
        // whichever of the others one of them turns away.
        let keys = self.new_keys(tracks.len());
        // A radio page is small even after hours of listening. Index just its IDs,
        // then rule out recordings in the queue without indexing the whole history.
        let mut available = HashSet::<&TrackId>::with_capacity(tracks.len());
        available.extend(tracks.iter().flat_map(Track::ids));
        for id in self.tracks.iter().flat_map(Track::ids) {
            if available.is_empty() {
                return;
            }
            available.remove(id);
        }
        // Decide before moving tracks so the set can borrow their IDs.
        let mut keep = Vec::with_capacity(tracks.len());
        for track in &tracks {
            let new = track.ids().all(|id| available.contains(id));
            if new {
                for id in track.ids() {
                    available.remove(id);
                }
            }
            keep.push(new);
        }
        let (keys, fresh): (Vec<_>, Vec<_>) = keys
            .zip(tracks)
            .zip(keep)
            .filter_map(|(entry, new)| new.then_some(entry))
            .unzip();
        let queued_at = self.original.len();
        self.insert_as(self.tracks.len(), fresh, keys.iter().copied(), queued_at);
        self.continued.extend(keys);
    }

    fn new_keys(&mut self, count: usize) -> NewKeys {
        let first = self.next_key;
        self.next_key += count as u64;
        (first..self.next_key).map(EntryId)
    }

    fn insert_many(&mut self, at: usize, tracks: Vec<Track>, queued_at: usize) -> NewKeys {
        let keys = self.new_keys(tracks.len());
        self.insert_as(at, tracks, keys.clone(), queued_at);
        keys
    }

    /// Insert the same run of fresh entry keys in play order and, during shuffle,
    /// queued order. An empty batch leaves the shared snapshot and revision intact.
    fn insert_as(
        &mut self,
        at: usize,
        tracks: Vec<Track>,
        keys: impl Iterator<Item = EntryId> + Clone,
        queued_at: usize,
    ) {
        if tracks.is_empty() {
            return;
        }
        for resting in self.resting.iter_mut().filter(|r| r.place >= at) {
            resting.place += tracks.len();
        }
        self.tracks.insert_many(at, tracks.into_iter());
        Arc::make_mut(&mut self.keys).splice(at..at, keys.clone());
        if self.shuffle {
            self.original.splice(queued_at..queued_at, keys);
        }
    }

    /// Seeded Fisher–Yates over the upcoming tracks, after what Play next put ahead.
    fn shuffle_upcoming(&mut self) {
        let base = self.index + 1 + self.promised_ahead();
        if self.tracks.len() < base + 2 {
            return;
        }
        let mut order: Vec<_> = (0..self.tracks.len() - base).collect();
        for i in (1..order.len()).rev() {
            order.swap(
                i,
                (Self::next_random(&mut self.rng) % (i as u64 + 1)) as usize,
            );
        }
        self.reorder(base, order);
    }

    /// xorshift64.
    fn next_random(state: &mut u64) -> u64 {
        let mut x = *state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *state = x;
        x
    }

    /// Walk the queued order once, looking up only entries still to come. What Play next
    /// put ahead stays there: shuffled, the current entry can be a late one of the list, with
    /// others that have not played before it.
    fn restore_upcoming_order(&mut self) {
        let base = self.index + 1 + self.promised_ahead();
        if self.tracks.len() < base + 2 {
            return;
        }
        let positions: HashMap<EntryId, usize> = self.keys[base..]
            .iter()
            .enumerate()
            .map(|(pos, &key)| (key, pos))
            .collect();
        let mut order = Vec::with_capacity(positions.len());
        order.extend(
            self.original
                .iter()
                .filter_map(|key| positions.get(key).copied()),
        );
        drop(positions);
        debug_assert_eq!(order.len(), self.tracks.len() - base);
        self.reorder(base, order);
    }

    /// Apply a permutation of the entries starting at `base`. Each slot names the old
    /// position to take from. Follow each cycle, marking visited slots as in place.
    fn reorder(&mut self, base: usize, mut order: Vec<usize>) {
        let Some(first) = order.iter().enumerate().position(|(i, &from)| i != from) else {
            return;
        };
        let tracks = &mut self.tracks[base..base + order.len()];
        let keys = &mut Arc::make_mut(&mut self.keys)[base..base + order.len()];
        for start in first..order.len() {
            let mut to = start;
            loop {
                let from = std::mem::replace(&mut order[to], to);
                if from == start {
                    break;
                }
                tracks.swap(to, from);
                keys.swap(to, from);
                to = from;
            }
        }
    }
}

/// Add saved marks directly to their set. Return whether any position was valid.
fn mark_positions(marked: &mut HashSet<EntryId>, keys: &[EntryId], positions: &[usize]) -> bool {
    let mut ids = positions
        .iter()
        .filter_map(|&i| keys.get(i).copied())
        .peekable();
    if ids.peek().is_none() {
        return false;
    }
    marked.reserve(positions.len().min(keys.len().saturating_sub(marked.len())));
    marked.extend(ids);
    true
}

/// A reader may still hold the whole playlist. Copy only the entries we keep.
fn truncate_shared<T: Clone>(list: &mut Arc<Vec<T>>, len: usize) {
    if let Some(entries) = Arc::get_mut(list) {
        entries.truncate(len);
        shrink_sparse(entries);
    } else {
        *list = Arc::new(list[..len].to_vec());
    }
}

/// The rows to remove are in order. With a reader, copy only the runs between them.
fn remove_rows<T: Clone>(list: &mut Arc<Vec<T>>, base: usize, gone: &[usize]) {
    let positions = gone.iter().map(|&i| base + i);
    if let Some(entries) = Arc::get_mut(list) {
        let mut positions = positions.peekable();
        let mut at = 0;
        entries.retain(|_| {
            let keep = positions.next_if_eq(&at).is_none();
            at += 1;
            keep
        });
        shrink_sparse(entries);
    } else {
        let mut kept = Vec::with_capacity(list.len() - gone.len());
        let mut from = 0;
        for at in positions {
            kept.extend_from_slice(&list[from..at]);
            from = at + 1;
        }
        kept.extend_from_slice(&list[from..]);
        *list = Arc::new(kept);
    }
}

/// A long playlist can be down to a handful of songs after an edit.
fn shrink_sparse<T>(entries: &mut Vec<T>) {
    if entries.len() < entries.capacity() / 2 {
        entries.shrink_to_fit();
    }
}

/// Puts `entries` in queued order, those it doesn't have last.
fn sort_queued<T>(entries: &mut [T], queued: &[EntryId], key: impl Fn(&T) -> EntryId) {
    if entries.len() < 2 {
        return;
    }
    let at: HashMap<_, _> = queued.iter().zip(0..).collect();
    entries.sort_by_key(|entry| at.get(&key(entry)).copied().unwrap_or(usize::MAX));
}

/// Whether `rows` are places in a list of `len`, each once and in order.
fn rows_of(rows: &[usize], len: usize) -> bool {
    rows.is_sorted_by(|a, b| a < b) && rows.last().is_some_and(|&last| last < len)
}

/// Whether `t` is the music video `video` and knows no song version yet.
fn lacks_song_version(t: &Track, video: &TrackId) -> bool {
    t.id == *video && t.video_type == VideoType::MusicVideo && t.counterpart.is_none()
}

#[cfg(test)]
fn song(id: &str) -> Track {
    Track {
        id: TrackId(id.into()),
        title: id.into(),
        artists: Vec::new(),
        album: None,
        duration: None,
        video_type: VideoType::Song,
        thumbnail: None,
        like: LikeStatus::Indifferent,
        like_known: false,
        episode: None,
        counterpart: None,
        library: None,
        explicit: false,
    }
}

#[test]
fn replacing_the_queue_releases_the_space_for_resting_songs() {
    let mut q = Queue::new();
    q.replace(vec![song("same"); 5000], 0, true);
    q.restore_continuation_indices(&(1..5000).collect::<Vec<_>>());
    q.rest();
    assert_eq!(q.resting.len(), 4999);
    q.replace(vec![song("new")], 0, false);
    assert_eq!((q.resting.capacity(), q.continued.capacity()), (0, 0));
}

#[test]
fn a_shuffled_queue_only_keeps_the_keys_of_songs_that_can_still_play() {
    let mut q = Queue::new();
    q.replace(vec![song("current")], 0, false);
    q.set_shuffle(true, 7);
    q.append_continuation(vec![song("later"), song("waiting")]);
    q.rest();
    q.extend_list(vec![song("later")], None);
    assert_eq!((q.original.len(), q.continued.len()), (3, 1));
    q.wake();
    assert_eq!(q.queued_indices(), [0, 1, 2]);
    for _ in 0..100 {
        q.follow_host(vec![song("guest"); 50]);
        q.append_continuation(vec![song("auto")]);
        assert!(q.drop_upcoming_continuation());
        q.append_continuation(vec![song("rest")]);
        q.rest();
    }
    q.clear_upcoming();
    assert_eq!((q.original.len(), q.continued.len()), (1, 0));
}
