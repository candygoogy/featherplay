//! The Up next panel's edits (play next, add to queue, reorder, remove, clear, skip to a
//! track) and where the queue came from ("Playing from …", and the page that shows it).

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use featherplay_core::model::{
    AlbumId, ArtistId, LikeStatus, PlaylistId, Track, TrackId, VideoType,
};
use featherplay_core::player::{Input, More, ShowNeed};
use featherplay_core::queue::{EntryId, Queue};
use featherplay_core::radio::{RadioPage, Tuning};
use featherplay_core::tr;
use featherplay_store::PlayedFrom;
use featherplay_store::stats::{FromKind, Source};

use super::{Action, Controller, SharedTracks};
use crate::place::Place;

#[derive(Debug)]
pub enum QueueAction {
    /// A single selection and seek. Check the playing id on the controller thread.
    Chapter(Box<Track>, Duration),
    RadioFrom {
        page: RadioPage,
        start: usize,
        from: PlayingFrom,
    },
    Tune {
        station: u64,
        choice: usize,
    },
    /// These entries of Up next together, in the order they have there, right before that
    /// one, or to the end. The edits of Up next name entries and never places: the song may
    /// have changed since the window drew them. One that is no longer to come is left out.
    Move {
        rows: Vec<EntryId>,
        before: Option<EntryId>,
    },
    Remove(Vec<EntryId>),
    /// Play next on entries of Up next: moved to the top, no longer autoplay tracks.
    PlayNextUpcoming(Vec<EntryId>),
    Clear,
    /// Takes back the Remove, Clear, Insert or move of several that was asked for with this number.
    /// Nothing once there was another edit (`QueueInfo::undo`).
    Undo(u64),
    /// That one is no longer offered to the user, so nothing has to be kept for it.
    ForgetUndo(u64),
    /// Only the queue that displaced the picks can accept or dismiss its offer.
    RestorePicks(u64),
    ForgetPicks(u64),
    /// Asks again for the songs that could not be had (`More::Failed`).
    More,
    PlayNext(Track),
    Replay(Track),
    /// A whole list after the current track, in order (the sidebar menu's Play next).
    PlayNextAll(Vec<Track>),
    Enqueue(Vec<Track>),
    /// The same between two entries, or without them at the end, which `Undo` takes back.
    Insert {
        tracks: Vec<Track>,
        gap: Option<Gap>,
    },
    /// The quick search's Play next: `tracks` right after the current track, or right after
    /// `after` (what the same box set to play next before) while that's still to come, so
    /// several picks play in the order they were made.
    PlayAfter {
        tracks: Vec<Track>,
        after: Option<TrackId>,
    },
    /// Play this entry of Up next now.
    SkipTo(EntryId),
    /// `Action::Play` with where the tracks come from: "Liked songs", a playlist's title,
    /// and its page. Plain `Action::Play` names albums and radios by itself.
    PlayFrom {
        tracks: Vec<Track>,
        start: usize,
        radio: bool,
        from: PlayingFrom,
    },
    /// More of a list that was still arriving when a play from it started (a long
    /// playlist's later pages): into that queue, after its own tracks, or with `mix` (it
    /// was shuffled) mixed in among them. Dropped once the queue is from somewhere else.
    Extend {
        /// A paged show stops following the queue as soon as anyone edits it.
        order: Option<Arc<Vec<EntryId>>>,
        tracks: Vec<Track>,
        mix: bool,
        from: PlayingFrom,
    },
    /// The panel was opened or closed; remembered for the next run.
    PanelOpen(bool),
    /// Now playing's side panel shown or hidden (the bar's Up next button there): kept in the
    /// settings for the next run.
    SidePanelOpen(bool),
}

/// Between two songs, each as the window showed it. One of them can be the song that plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gap {
    pub above: Option<EntryId>,
    pub below: Option<EntryId>,
}

impl Gap {
    /// The row of Up next that comes after it, or how many there are. It stays with the song
    /// below for as long as that is to come, then with the one above. `None` once both are gone.
    pub fn row(
        self,
        current: Option<EntryId>,
        row: impl Fn(EntryId) -> Option<usize>,
    ) -> Option<usize> {
        let below = self.below.and_then(&row);
        let above = || self.above.and_then(&row).map(|row| row + 1);
        // The song below plays now, or the one above still does.
        let first = || {
            let plays = current.is_some() && (self.above == current || self.below == current);
            plays.then_some(0)
        };
        below.or_else(above).or_else(first)
    }
}

impl QueueAction {
    /// Says what this window shows or offers. The queue stays as it is, a room's too.
    pub fn only_here(&self) -> bool {
        matches!(
            self,
            Self::PanelOpen(_)
                | Self::SidePanelOpen(_)
                | Self::ForgetUndo(_)
                | Self::ForgetPicks(_)
        )
    }

    /// Clear means the songs that were shown. The other edits name theirs.
    pub(super) fn applies_to(&self, displayed: &SharedTracks, current: &SharedTracks) -> bool {
        !matches!(self, Self::Clear) || displayed.ids() == current.ids()
    }
}

/// Where a queue came from: what the Up next panel and Now playing's header call it, and
/// the page that shows it, when one does (an album, a playlist, the history; not a radio).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlayingFrom {
    /// "Homework", "Around the World radio", "Liked songs"; empty when unknown.
    pub label: String,
    pub page: Option<Place>,
}

impl PlayingFrom {
    /// The sender checks the play request. A rename can change the label
    /// while the next page of the same playlist is on its way.
    fn same_list(&self, other: &Self) -> bool {
        use featherplay_ytm::convert::bare_playlist_id;

        match (&self.page, &other.page) {
            (Some(Place::Playlist(a)), Some(Place::Playlist(b))) => {
                bare_playlist_id(&a.0) == bare_playlist_id(&b.0)
            }
            _ => self.page.is_some() && self.page == other.page,
        }
    }

    /// A deleted playlist loses both its name and its link. A radio has no playlist page.
    pub fn playlist_changed(&mut self, id: &PlaylistId, title: Option<&str>) -> bool {
        use featherplay_ytm::convert::bare_playlist_id;

        if let Some(Place::Playlist(page)) = &self.page
            && bare_playlist_id(&page.0) == bare_playlist_id(&id.0)
            && title != Some(self.label.as_str())
        {
            match title {
                Some(title) => title.clone_into(&mut self.label),
                None => *self = Self::default(),
            }
            return true;
        }
        false
    }

    /// A single episode links to its show. Its own title is already on the player.
    pub fn episode(track: &Track) -> Self {
        if track.video_type == VideoType::Episode
            && let Some(show) = track.episode.as_ref().and_then(|e| e.show.as_ref())
            && !show.title.is_empty()
            && !show.id.0.is_empty()
        {
            Self::on_page(&show.title, Place::Playlist(show.id.clone()))
        } else {
            Self::default()
        }
    }

    /// A source with no page of its own: a radio, Autoplay.
    pub fn named(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            page: None,
        }
    }

    /// A source `page` shows.
    pub fn on_page(label: impl Into<String>, page: Place) -> Self {
        Self {
            label: label.into(),
            page: Some(page),
        }
    }
}

/// `page` as the saved files name it.
pub(super) fn page_source(page: &Place) -> Source {
    let (kind, id) = match page {
        Place::Album(id) => (FromKind::Album, Some(id.0.clone())),
        Place::Playlist(id) => (FromKind::Playlist, Some(id.0.clone())),
        Place::Artist(id) => (FromKind::Artist, Some(id.0.clone())),
        Place::History => (FromKind::History, None),
        Place::SavedSongs => (FromKind::SavedSongs, None),
    };
    Source { kind, id }
}

fn source_page(source: Source) -> Option<Place> {
    Some(match (source.kind, source.id) {
        (FromKind::Album, Some(id)) => Place::Album(AlbumId(id)),
        (FromKind::Playlist, Some(id)) => Place::Playlist(PlaylistId(id)),
        (FromKind::Artist, Some(id)) => Place::Artist(ArtistId(id)),
        (FromKind::History, _) => Place::History,
        (FromKind::SavedSongs, _) => Place::SavedSongs,
        _ => return None,
    })
}

impl PlayingFrom {
    /// As the session keeps it; `None` when it's unknown.
    pub(super) fn saved(&self) -> Option<PlayedFrom> {
        (!self.label.is_empty()).then(|| PlayedFrom {
            label: self.label.clone(),
            page: self.page.as_ref().map(page_source),
        })
    }
}

impl From<PlayedFrom> for PlayingFrom {
    fn from(saved: PlayedFrom) -> Self {
        Self {
            label: saved.label,
            page: saved.page.and_then(source_page),
        }
    }
}

/// The service's entries for a playlist played in this run. Each batch gets
/// consecutive queue keys before shuffle. Other inserts have no matching page.
/// The oldest are forgotten past `KEPT_ROWS`: a song is then matched by its id alone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlaylistRows(Arc<Vec<Batch>>);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Batch {
    first: EntryId,
    rows: Arc<[Option<featherplay_ytm::EntryId>]>,
}

/// More than any one playlist holds.
const KEPT_ROWS: usize = 20_000;

impl PlaylistRows {
    pub(super) fn record(
        &mut self,
        before: EntryId,
        after: EntryId,
        rows: Vec<Option<featherplay_ytm::EntryId>>,
    ) {
        if !rows.is_empty() && after.0.checked_sub(before.0) == Some(rows.len() as u64) {
            let batches = Arc::make_mut(&mut self.0);
            batches.push(Batch {
                first: before,
                rows: rows.into(),
            });
            let mut kept = 0;
            let recent = batches.iter().rev().take_while(|b| {
                kept += b.rows.len();
                kept <= KEPT_ROWS
            });
            let old = batches.len() - recent.count().max(1);
            batches.drain(..old);
        }
    }

    pub fn get(&self, id: EntryId) -> Option<&featherplay_ytm::EntryId> {
        let end = self.0.partition_point(|page| page.first <= id);
        let page = self.0[..end].last()?;
        page.rows.get((id.0 - page.first.0) as usize)?.as_ref()
    }
}

/// What the Up next panel shows besides the tracks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueueInfo {
    pub live: Option<featherplay_core::live::LiveState>,
    pub has_previous: bool,
    /// Only for a playing show. Its shared entry order survives duration,
    /// title and rating changes, even when the last entry has no upcoming rows.
    pub show_order: Option<Arc<Vec<EntryId>>>,
    pub show_need: ShowNeed,
    pub station: u64,
    pub tuning: Option<Arc<Tuning>>,
    pub tuning_pending: Option<usize>,
    pub tuning_failed: Option<usize>,
    pub playing_from: PlayingFrom,
    pub playlist: PlaylistRows,
    /// What Autoplay added after a list, as stretches of `upcoming`. A radio's own songs are
    /// no such, however late they came.
    pub autoplay: Vec<Range<usize>>,
    /// What the user added with Play next and Add to queue, as stretches of `upcoming`.
    pub added: Vec<Range<usize>>,
    /// Which entry of the queue plays (`SharedTracks::ids` has the ones to come).
    pub current: Option<EntryId>,
    /// The last edit that is through (`Asked::number`), also when it changed nothing or was
    /// refused.
    pub answered: u64,
    /// The number of the edit that Undo takes back, while it does. One that did nothing
    /// never has it.
    pub undo: Option<u64>,
    pub displaced: Option<Arc<Vec<Track>>>,
    /// The last edit that was refused: its songs or its place were gone, or the account was
    /// another one.
    pub refused: Option<u64>,
    /// Whether more songs are on their way after these.
    pub more: More,
}

impl QueueInfo {
    /// Whether the panel looks the same with `other`.
    pub fn shows(&self, other: &Self) -> bool {
        self.live == other.live
            && self.playing_from == other.playing_from
            && self.station == other.station
            && self.tuning == other.tuning
            && self.tuning_pending == other.tuning_pending
            && self.tuning_failed == other.tuning_failed
            && self.autoplay == other.autoplay
            && self.added == other.added
            && self.current == other.current
            && self.more == other.more
    }
}

/// The song menu's Play next and Add to queue, as the Up next panel's edits; `None` for
/// other actions.
pub fn queue_edit(action: Action) -> Option<QueueAction> {
    match action {
        Action::PlayNext(t) => Some(QueueAction::PlayNext(t)),
        Action::AddToQueue(t) => Some(QueueAction::Enqueue(vec![t])),
        _ => None,
    }
}

/// What Play next and Add to queue ask of the player; `None` for the other edits.
pub fn add_input(edit: QueueAction) -> Option<Input> {
    match edit {
        QueueAction::PlayNext(t) => Some(Input::PlayNext(t)),
        QueueAction::PlayNextAll(tracks) => Some(Input::PlayNextAll {
            tracks,
            after: None,
        }),
        QueueAction::PlayAfter { tracks, after } if !tracks.is_empty() => {
            Some(Input::PlayNextAll { tracks, after })
        }
        QueueAction::Enqueue(tracks) => Some(Input::Enqueue(tracks)),
        _ => None,
    }
}

/// `input` with the ratings the user made this session on the tracks it brings. A page keeps
/// its tracks as they were fetched, so without this a song disliked since would come back
/// into the queue unrated, and play when the one before it ends.
pub fn with_likes(mut input: Input, likes: &HashMap<TrackId, LikeStatus>) -> Input {
    if likes.is_empty() {
        return input;
    }
    for t in input.incoming_tracks_mut() {
        if let Some(like) = likes.get(&t.id) {
            t.like = *like;
        }
        // A song version takes the queue entry's place (`Track::into_song_version`).
        if let Some(song) = t.counterpart.as_deref_mut()
            && let Some(like) = likes.get(&song.id)
        {
            song.like = *like;
        }
    }
    input
}

/// `t` with the like the user gave it this session, if any, as the window shows it.
pub(super) fn liked(t: &Track, likes: &HashMap<TrackId, LikeStatus>) -> Track {
    let mut t = t.clone();
    if let Some(l) = likes.get(&t.id) {
        t.like = *l;
    }
    t
}

/// The queue's upcoming tracks (`Queue::shared` and `entry_ids`, and where up next starts) as
/// the window shows them (each track `liked`). The queue usually has the likes given this
/// session already (`Input::SetLike`): then they're the queue's own entries, shared, so a long
/// queue is held once. Else `last` itself when it's that already, or the end of it after a
/// song change (Next, a song's end, a skip ahead in Up next); else a new copy.
pub(super) fn shown_upcoming(
    last: &SharedTracks,
    (all, ids, from): (Arc<Vec<Track>>, Arc<Vec<EntryId>>, usize),
    likes: &HashMap<TrackId, LikeStatus>,
) -> SharedTracks {
    let upcoming = all.get(from..).unwrap_or(&[]);
    let liked_since = |t: &Track| likes.get(&t.id).is_some_and(|&like| like != t.like);
    if !upcoming.is_empty() && (likes.is_empty() || !upcoming.iter().any(liked_since)) {
        return SharedTracks::of(all, ids, from);
    }
    let shows = |shown: &[Track]| {
        shown.len() == upcoming.len()
            && shown
                .iter()
                .zip(upcoming)
                .all(|(shown, t)| match likes.get(&t.id) {
                    // The queue usually has the like already (`Input::SetLike`), so this is
                    // rare.
                    Some(&like) if like != t.like => *shown == Track { like, ..t.clone() },
                    _ => shown == t,
                })
    };
    if upcoming.is_empty() {
        // Nothing kept for a list played to its end.
        SharedTracks::default()
    } else if last.ids().ends_with(&ids[from..]) && shows(&last[last.len() - upcoming.len()..]) {
        last.tail(upcoming.len())
    } else {
        let shown = upcoming.iter().map(|t| liked(t, likes)).collect();
        SharedTracks::numbered(shown, ids[from..].to_vec())
    }
}

/// What takes the player back to `track` at `at` (Undo after "Not for me"): when it's the
/// track before the current one, back to it, so the queue after it is as it was (the
/// position first goes to 0, so "previous" doesn't restart the current track instead);
/// when the user has moved on since, it plays again right away. Nothing when it's still
/// the current track.
pub fn back_to_inputs(queue: &Queue, track: &Track, at: Duration) -> Vec<Input> {
    let is = |t: Option<&Track>| t.is_some_and(|t| t.id == track.id);
    if is(queue.current()) {
        Vec::new()
    } else if is(queue.previous()) {
        vec![
            Input::SeekTo(Duration::ZERO),
            Input::Previous,
            Input::SeekTo(at),
        ]
    } else {
        vec![
            Input::PlayNext(track.clone()),
            Input::Next,
            Input::SeekTo(at),
        ]
    }
}

/// Where a queue started from `tracks` came from: a radio is named after the track it
/// started from, an episode after its show and a queue from one album after the album.
pub fn playing_from(tracks: &[Track], start: usize, radio: bool) -> PlayingFrom {
    if radio {
        return tracks
            .get(start)
            .or(tracks.first())
            .map(|t| PlayingFrom::named(tr!("{} radio", t.display_title())))
            .unwrap_or_default();
    }
    if let [episode] = tracks
        && episode.video_type == VideoType::Episode
    {
        return PlayingFrom::episode(episode);
    }
    let mut albums = tracks.iter().map(|t| t.album.as_ref());
    match albums.next() {
        Some(Some(first))
            if tracks[0].has_album() && albums.all(|a| a.is_some_and(|a| a.id == first.id)) =>
        {
            let page = Place::Album(first.id.clone());
            PlayingFrom::on_page(first.title.clone(), page)
        }
        _ => PlayingFrom::default(),
    }
}

/// Where the queue the controller starts with came from (`--play`, or a restored session
/// that doesn't say it: `PlayedFrom`).
pub fn initial_playing_from(initial: &[Input]) -> PlayingFrom {
    initial
        .iter()
        .find_map(|i| match i {
            Input::PlayTracks {
                tracks,
                start,
                radio,
            } => Some(playing_from(tracks, *start, *radio)),
            Input::PlayRadio(page, start) => Some(playing_from(&page.tracks, *start, true)),
            // A radio session starts with the track it was started from.
            Input::Restore(s) => Some(playing_from(&s.queue, 0, s.radio)),
            _ => None,
        })
        .unwrap_or_default()
}

impl Controller {
    pub(super) fn queue_action(&mut self, action: QueueAction) {
        match action {
            QueueAction::Move { rows, before } => {
                let queue = self.player.queue();
                let from = queue.rows(&rows);
                let end = queue.upcoming().len();
                let at = before.map_or(Some(end), |id| queue.rows(&[id]).pop());
                // Where they were to go has played or is gone.
                let Some(at) = at else { return };
                let to = at - from.partition_point(|&row| row < at);
                self.input(Input::MoveUpcoming { from, to });
            }
            QueueAction::Remove(rows) => {
                let rows = self.player.queue().rows(&rows);
                self.input(Input::RemoveUpcoming(rows));
            }
            QueueAction::PlayNextUpcoming(rows) => {
                let rows = self.player.queue().rows(&rows);
                self.input(Input::PlayNextUpcoming(rows));
            }
            QueueAction::RadioFrom { page, start, from } => {
                self.playing_from = from;
                self.input(Input::PlayRadio(page, start));
            }
            // Only a numbered edit may issue the asynchronous request.
            QueueAction::Tune { .. } => {}
            QueueAction::Clear => self.input(Input::ClearUpcoming),
            QueueAction::Undo(number) => {
                if self.undo_number() == Some(number) {
                    self.tune = None;
                    self.input(Input::UndoUpcoming);
                }
            }
            QueueAction::ForgetUndo(number) => {
                if self.undo_number() == Some(number) {
                    self.input(Input::ForgetUndo);
                }
            }
            QueueAction::RestorePicks(station) => self.picks(station, true),
            QueueAction::ForgetPicks(station) => self.picks(station, false),
            QueueAction::More => self.input(Input::RetryContinuation),
            edit @ (QueueAction::PlayNext(_)
            | QueueAction::PlayNextAll(_)
            | QueueAction::PlayAfter { .. }
            | QueueAction::Enqueue(_)) => {
                if self.player.queue().current().is_none() {
                    self.playing_from = match &edit {
                        QueueAction::PlayNext(t) => PlayingFrom::episode(t),
                        QueueAction::Enqueue(tracks) if tracks.len() == 1 => {
                            PlayingFrom::episode(&tracks[0])
                        }
                        _ => PlayingFrom::default(),
                    };
                }
                if let Some(input) = add_input(edit) {
                    self.input(input);
                }
            }
            edit @ QueueAction::Insert { .. } => {
                // Both songs it was to go between are gone.
                let Some(row) = self.insert_row(&edit) else {
                    return;
                };
                if self.player.queue().current().is_none() {
                    self.playing_from = PlayingFrom::default();
                }
                if let QueueAction::Insert { tracks, .. } = edit {
                    self.input(Input::Insert { tracks, row });
                }
            }
            QueueAction::Chapter(track, at) => {
                if self
                    .player
                    .queue()
                    .current()
                    .is_none_or(|t| t.id != track.id)
                {
                    let id = track.id.clone();
                    self.playing_from = PlayingFrom::episode(&track);
                    self.input(Input::PlayTracks {
                        tracks: vec![*track],
                        start: 0,
                        radio: false,
                    });
                    if self.player.queue().current().is_none_or(|t| t.id != id) {
                        return;
                    }
                }
                self.input(Input::SeekTo(at));
            }
            QueueAction::Replay(track) => self.input(Input::Replay(track)),
            QueueAction::SkipTo(id) => {
                if let Some(row) = self.player.queue().rows(&[id]).pop() {
                    self.input(Input::SkipTo(row));
                }
            }
            QueueAction::PlayFrom {
                tracks,
                start,
                radio,
                from,
            } => {
                log!("play {} tracks from {start}", tracks.len());
                self.playing_from = from;
                self.input(Input::PlayTracks {
                    tracks,
                    start,
                    radio,
                });
            }
            QueueAction::Extend {
                tracks,
                mix,
                from,
                order,
            } => {
                if order.is_some_and(|ids| {
                    ids != self.player.queue().entry_ids() || self.player.queue().is_shuffled()
                }) {
                    return;
                }
                if !from.same_list(&self.playing_from) || self.player.queue().current().is_none() {
                    log!(
                        "{} more tracks of a list: the queue is from elsewhere now",
                        tracks.len()
                    );
                    return;
                }
                self.input(Input::ExtendList { tracks, mix });
            }
            QueueAction::PanelOpen(open) => {
                if self.settings.queue_open != open {
                    self.settings.queue_open = open;
                    self.save_settings();
                }
            }
            QueueAction::SidePanelOpen(open) => {
                if self.settings.nowplaying_side_open != open {
                    self.settings.nowplaying_side_open = open;
                    self.save_settings();
                }
            }
        }
    }

    /// Whether what this edit names is still there: the songs it clears, one of those that are
    /// to play next, or one of the two it goes between.
    pub(super) fn has_place(&self, edit: &QueueAction, shown: &SharedTracks) -> bool {
        if let QueueAction::PlayNextUpcoming(rows) = edit
            && self.player.queue().rows(rows).is_empty()
        {
            return false;
        }
        edit.applies_to(shown, &self.shown_upcoming) && self.insert_row(edit).is_some()
    }

    /// The row of Up next an insert goes to, or its end.
    fn insert_row(&self, edit: &QueueAction) -> Option<Option<usize>> {
        let QueueAction::Insert { gap: Some(gap), .. } = edit else {
            return Some(None);
        };
        let queue = self.player.queue();
        let row = |id| queue.rows(&[id]).pop();
        gap.row(queue.current_id(), row).map(Some)
    }

    fn picks(&mut self, station: u64, play: bool) {
        let queue = self.player.queue();
        if queue.station() == station
            && let Some(songs) = queue.displaced()
        {
            if play {
                self.input(Input::PlayNextAll {
                    tracks: songs.as_ref().clone(),
                    after: None,
                });
            } else {
                self.input(Input::ForgetUndo);
            }
        }
    }

    fn undo_number(&self) -> Option<u64> {
        let edit = self.player.queue().undoable()?;
        let (last, number) = self.undoes?;
        (last == edit).then_some(number)
    }

    pub(super) fn queue_info(&self) -> QueueInfo {
        let queue = queue_info(self.player.queue(), &self.playing_from);
        QueueInfo {
            live: self.player.live(),
            show_need: queue
                .show_order
                .as_ref()
                .map_or(ShowNeed::Enough, |_| self.player.show_need()),
            tuning_pending: self.tune.filter(|r| !r.failed).map(|r| r.choice),
            tuning_failed: self.tune.filter(|r| r.failed).map(|r| r.choice),
            playlist: self.playlist_rows.clone(),
            answered: self.answered,
            undo: self.undo_number(),
            refused: self.refused,
            more: self.player.more(),
            ..queue
        }
    }
}

/// The panel's label and divider for `queue`, started from `from`. A list's name stays
/// while its own tracks play; once its autoplay does, the label says so (and there is no
/// page to open). A radio keeps its name in its continuation, which is more of the same.
pub fn queue_info(queue: &Queue, from: &PlayingFrom) -> QueueInfo {
    let list = !queue.is_radio();
    QueueInfo {
        live: None,
        has_previous: queue.previous().is_some(),
        show_order: matches!(&from.page,Some(Place::Playlist(id)) if featherplay_ytm::convert::bare_playlist_id(&id.0).starts_with("MPSP"))
            .then(||queue.entry_ids()),
        show_need: ShowNeed::Enough,
        station: queue.station(),
        tuning: queue.tuning().cloned(),
        tuning_pending: None,
        tuning_failed: None,
        playlist: PlaylistRows::default(),
        playing_from: if list && queue.current_is_autoplay() {
            PlayingFrom::named(tr!("Autoplay").to_string())
        } else {
            from.clone()
        },
        autoplay: if list {
            queue.autoplay_ranges()
        } else {
            Vec::new()
        },
        added: queue.picked_ranges(),
        current: queue.current_id(),
        answered: 0,
        undo: None,
        displaced: queue.displaced().cloned(),
        refused: None,
        more: More::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use featherplay_core::model::{AlbumId, AlbumRef, LikeStatus, Track, TrackId, VideoType};

    use super::{EntryId, Gap, PlayingFrom, SharedTracks, playing_from, shown_upcoming};

    fn track(id: &str) -> Track {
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
            explicit: false,
            library: None,
        }
    }

    #[test]
    fn playlist_entries_follow_queue_keys_through_shuffle_and_insertions() {
        let mut queue = super::Queue::new();
        let mut rows = super::PlaylistRows::default();
        let entry = |id: &str| Some(featherplay_ytm::EntryId(id.into()));
        queue.set_shuffle(true, 23);
        let first = queue.next_entry();
        queue.replace(vec![track("same"), track("same"), track("other")], 0, false);
        rows.record(
            first,
            queue.next_entry(),
            vec![entry("first"), entry("second"), entry("third")],
        );
        assert_eq!(
            rows.get(queue.current_id().unwrap()),
            entry("first").as_ref()
        );
        queue.play_next(track("same"));
        let more = queue.next_entry();
        queue.extend_list(vec![track("same")], Some(17));
        rows.record(more, queue.next_entry(), vec![entry("last")]);
        queue.advance();
        assert_eq!(rows.get(queue.current_id().unwrap()), None);
        let mut found = Vec::new();
        while let Some(song) = queue.advance().cloned() {
            let id = rows.get(queue.current_id().unwrap()).unwrap();
            assert_eq!(song.id.0 == "other", id.0 == "third");
            found.push(id.0.as_str());
        }
        found.sort();
        assert_eq!(found, ["last", "second", "third"]);
    }

    #[test]
    fn playlist_entries_of_long_ago_are_forgotten() {
        let mut rows = super::PlaylistRows::default();
        let entry = Some(featherplay_ytm::EntryId("row".into()));
        let half = super::KEPT_ROWS / 2;
        for list in 0..5 {
            let first = (list * half) as u64;
            let after = super::EntryId(first + half as u64);
            rows.record(super::EntryId(first), after, vec![entry.clone(); half]);
        }
        assert_eq!(rows.0.len(), 2);
        let last = 5 * half as u64 - 1;
        assert_eq!(rows.get(super::EntryId(last)), entry.as_ref());
        assert_eq!(rows.get(super::EntryId(0)), None);
        // One list longer than that is kept whole while it is the newest.
        let long = super::KEPT_ROWS + 1;
        let after = super::EntryId(last + 1 + long as u64);
        rows.record(super::EntryId(last + 1), after, vec![entry.clone(); long]);
        assert_eq!(rows.0.len(), 1);
        assert_eq!(rows.get(super::EntryId(last + 1)), entry.as_ref());
    }

    fn entries(
        tracks: &Arc<Vec<Track>>,
        from: usize,
    ) -> (Arc<Vec<Track>>, Arc<Vec<EntryId>>, usize) {
        let ids = (0..tracks.len() as u64).map(EntryId).collect();
        (tracks.clone(), Arc::new(ids), from)
    }

    /// Songs of an imported history know their albums by name only, which is no page to open.
    #[test]
    fn songs_without_an_albums_page_do_not_play_from_one() {
        let on = |album: &str| Track {
            album: Some(AlbumRef {
                id: AlbumId(String::new()),
                title: album.into(),
            }),
            ..track(album)
        };
        let from = playing_from(&[on("First"), on("Second")], 0, false);
        assert!(from == PlayingFrom::default(), "{from:?}");
    }

    #[test]
    fn a_gap_stays_with_the_song_below_and_then_with_the_one_above() {
        let gap = |above: u64, below: Option<u64>| Gap {
            above: Some(EntryId(above)),
            below: below.map(EntryId),
        };
        let now = [4, 5, 9, 6].map(EntryId);
        let row = |gap: Gap, plays| {
            gap.row(Some(EntryId(plays)), |id| {
                now.iter().position(|now| *now == id)
            })
        };
        assert_eq!(row(gap(5, Some(6)), 1), Some(3));
        assert_eq!(row(gap(5, Some(7)), 1), Some(2));
        assert_eq!(row(gap(6, None), 1), Some(4));
        // The song below plays by now, or the one above still does.
        assert_eq!(row(gap(1, Some(2)), 2), Some(0));
        assert_eq!(row(gap(1, None), 1), Some(0));
        assert_eq!(row(gap(7, Some(8)), 1), None);
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn undo_after_account_change_keeps_queue_and_pending_selection() {
        use std::time::Duration;

        use crate::catalog::Source;
        use crate::controller::{Action, tests::offline};
        use crate::fixtures::{FixtureSet, Fixtures};
        use featherplay_core::player::Input;
        use featherplay_store::Paths;

        let home = crate::test_home("undo-origin");
        let mut c = offline(Paths::from_home(&home)).await;
        let login =
            || Source::Fixtures(Arc::new(Fixtures::load_set(FixtureSet::Recorded).unwrap()));
        c.ui.catalog.set(login());
        let mut skipped = track("skipped");
        skipped.like = LikeStatus::Like;
        let undo = Action::BackTo {
            track: skipped,
            at: Duration::from_secs(3),
            source: Arc::new(c.ui.catalog.source()),
        };

        // The account changes ahead of Undo in the channel. The skipped song is
        // no longer in the queue, so replay would insert the old account's copy.
        c.ui.catalog.set(login());
        c.player
            .handle(Input::Enqueue(vec![track("current"), track("next")]));
        let request = c.ui.catalog.request_play();
        let asked = c.plays_asked;
        c.action(undo);
        assert_eq!(c.player.queue().current(), Some(&track("current")));
        assert_eq!(c.player.queue().upcoming(), &[track("next")]);
        assert_eq!(c.player.position(), Duration::ZERO);
        assert!(c.ui.catalog.still_wanted(request));
        assert_eq!(c.plays_asked, asked);

        c.action(Action::BackTo {
            track: track("recent"),
            at: Duration::from_secs(3),
            source: Arc::new(c.ui.catalog.source()),
        });
        assert_eq!(c.player.queue().current(), Some(&track("recent")));
        assert_eq!(c.player.queue().upcoming(), &[track("next")]);
        assert_eq!(c.player.position(), Duration::from_secs(3));
        assert_eq!(c.plays_asked, asked + 1);
    }

    /// Up next shares the queue's own entries while they're as the window shows them; a like
    /// given this session the queue doesn't have yet makes a copy with it, kept while it
    /// stays the same, and the copy held before keeps what it showed.
    #[test]
    fn up_next_shares_the_queues_entries_until_a_like_differs() {
        let queue = Arc::new(vec![track("a"), track("b")]);
        let mut likes = HashMap::new();
        let shown = shown_upcoming(&SharedTracks::default(), entries(&queue, 0), &likes);
        assert_eq!(&shown[..], &queue[..]);
        assert!(std::ptr::eq(shown.as_ptr(), queue.as_ptr()), "not copied");

        likes.insert(TrackId("b".into()), LikeStatus::Like);
        let liked = shown_upcoming(&shown, entries(&queue, 0), &likes);
        assert_eq!(liked[1].like, LikeStatus::Like);
        assert_eq!(&shown[..], &queue[..]);
        let after = shown_upcoming(&liked, entries(&queue, 0), &likes);
        assert!(
            std::ptr::eq(liked.as_ptr(), after.as_ptr()),
            "the like is seen as shown"
        );

        // The queue took the like: its own entries again.
        let mut taken = (*queue).clone();
        taken[1].like = LikeStatus::Like;
        let taken = Arc::new(taken);
        let shared = shown_upcoming(&after, entries(&taken, 0), &likes);
        assert!(std::ptr::eq(shared.as_ptr(), taken.as_ptr()));
    }

    /// After a song change Up next is the rest of the queue's entries, still shared, and
    /// equal to a copy of its own; a like the queue lacks there shares the rest of the
    /// copy shown; nothing left, nothing shown.
    #[test]
    fn up_next_after_a_song_change_shares_the_rest() {
        let queue = Arc::new(vec![track("a"), track("b"), track("c")]);
        let mut likes = HashMap::new();
        let shown = shown_upcoming(&SharedTracks::default(), entries(&queue, 0), &likes);
        let next = shown_upcoming(&shown, entries(&queue, 1), &likes);
        assert_eq!(&next[..], &queue[1..]);
        assert!(std::ptr::eq(&shown[1], &next[0]), "not copied");
        let ids = vec![EntryId(1), EntryId(2)];
        assert_eq!(next, SharedTracks::numbered(queue[1..].to_vec(), ids));

        likes.insert(TrackId("c".into()), LikeStatus::Like);
        let liked = shown_upcoming(&next, entries(&queue, 1), &likes);
        let rest = shown_upcoming(&liked, entries(&queue, 2), &likes);
        assert!(
            std::ptr::eq(&liked[1], &rest[0]),
            "the copy's rest, not copied"
        );
        assert!(shown_upcoming(&rest, entries(&queue, 3), &likes).is_empty());
    }
}
