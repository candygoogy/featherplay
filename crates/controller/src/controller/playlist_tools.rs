//! Controller-side playlist tools:
//! - Undoable playlist song removal: holds a removal while the UI's toast offers Undo, at
//!   most [`REMOVAL_HOLD`] (30 s). Undo cancels the pending removal; the toast going or
//!   leaving the page (`PlaylistAction::FlushRemoval`), starting another removal, signing
//!   out / switching accounts, closing the app, or the cap expiring sends `ACTION_REMOVE_VIDEO` in one
//!   request. While a removal is held or on its way, and after it went through, the
//!   playlist read again shows without its rows (`Catalog::drop_removed`).
//! - Save the play queue as a playlist (`Source::create_playlist`), with no request for an
//!   empty queue (`PlayerState::queue_savable` turns the button off).

use std::sync::Arc;
use std::time::{Duration, Instant};

use featherplay_core::model::{PlaylistId, TrackId};
use featherplay_core::player::Input;
use featherplay_core::queue::Queue;
use featherplay_core::tr;
use featherplay_ytm::{ApiError, PlaylistPrivacy, PlaylistRemove};

use super::{Controller, Msg, PlayingFrom, UiEvent};
use crate::catalog::Source;

/// The longest a playlist removal waits before it is sent to YouTube Music: a backstop, as
/// the window flushes it when its Undo toast goes (which a hover can hold open).
pub const REMOVAL_HOLD: Duration = Duration::from_secs(30);

/// Maximum wait when flushing a pending removal during app shutdown.
const SHUTDOWN_FLUSH_TIMEOUT: Duration = Duration::from_secs(4);

/// Playlist tools sent through `Action::PlaylistFrom` or `Action::Playlist`.
#[derive(Debug)]
pub enum PlaylistAction {
    /// Hold a removal of `items` from `playlist` until flushed, at most [`REMOVAL_HOLD`]
    /// (30 s), before sending `browse/edit_playlist` (`ACTION_REMOVE_VIDEO`). If another removal is already pending,
    /// that earlier one is flushed immediately. `id` is the page's own for this removal
    /// (unique for the run): the pending, undo and result events carry it back.
    Remove {
        id: u64,
        playlist: PlaylistId,
        items: Vec<PlaylistRemove>,
    },
    /// Cancel the held removal (`id`: the pending removal's id, or `None` for whichever is
    /// currently held).
    UndoRemoval(Option<u64>),
    /// Send the held removal immediately (its Undo toast went, or the playlist page was left). If `playlist`
    /// is `Some`, only flushes when the held removal belongs to that playlist; `None` flushes
    /// any held removal.
    FlushRemoval(Option<PlaylistId>),
    /// Save the current play queue (current track + Up next, in play order) as a new
    /// playlist. When `title` is `None` or blank, defaults to the queue's "Playing from"
    /// label (`default_queue_playlist_name`). `privacy` defaults to `PlaylistPrivacy::Private`.
    SaveQueueAsPlaylist {
        title: Option<String>,
        privacy: PlaylistPrivacy,
    },
}

/// What the UI shows in the Undo toast while a playlist removal is held.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingRemovalState {
    /// The page's id for this removal (`PlaylistAction::Remove`).
    pub id: u64,
    pub playlist: PlaylistId,
    /// Number of songs waiting to be removed.
    pub count: usize,
    /// The longest the removal is held ([`REMOVAL_HOLD`]).
    pub hold: Duration,
}

/// Playlist-tools events sent from the controller to the UI (`UiEvent::Playlist`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlaylistEvent {
    /// A removal is being held (`Some`), or none is pending (`None`: undone, sent, or none).
    PendingRemoval(Option<PendingRemovalState>),
    /// The held removal was cancelled by Undo; the UI puts the rows back in place.
    RemovalUndone {
        id: u64,
        playlist: PlaylistId,
        items: Vec<PlaylistRemove>,
    },
    /// A removal write finished. `error` is `None` on success; on failure, the UI restores
    /// the rows (or reloads the playlist) and shows an error toast.
    RemovalFinished {
        id: u64,
        playlist: PlaylistId,
        items: Vec<PlaylistRemove>,
        error: Option<ApiError>,
    },
    /// Saving the play queue as a playlist finished.
    QueueSaved {
        title: String,
        /// The songs in it, in its order.
        tracks: Vec<TrackId>,
        result: Result<PlaylistId, ApiError>,
    },
}

/// One removal held in memory awaiting its Undo deadline.
#[derive(Debug)]
pub(super) struct HeldRemoval {
    /// Undo can outlive a session change. Never pick up the next login at flush.
    pub(super) source: Box<Source>,
    pub(super) id: u64,
    pub(super) playlist: PlaylistId,
    pub(super) items: Vec<PlaylistRemove>,
    pub(super) send_at: Instant,
}

/// Pure hold/undo/flush state machine for pending playlist removals (one held at a time,
/// matching the single Undo toast).
#[derive(Debug)]
pub(super) struct PendingRemovals {
    hold: Duration,
    pending: Option<HeldRemoval>,
}

impl Default for PendingRemovals {
    fn default() -> Self {
        Self::new(REMOVAL_HOLD)
    }
}

impl PendingRemovals {
    pub(super) fn new(hold: Duration) -> Self {
        Self {
            hold,
            pending: None,
        }
    }

    #[cfg(feature = "test-support")]
    pub(super) fn set_hold(&mut self, hold: Duration) {
        self.hold = hold;
    }

    /// Holds a new removal for `self.hold` from `now`. Returns `(previous_to_flush, state)`
    /// if `items` is non-empty, or `None` when `items` is empty.
    pub(super) fn hold(
        &mut self,
        source: Source,
        id: u64,
        playlist: PlaylistId,
        items: Vec<PlaylistRemove>,
        now: Instant,
    ) -> Option<(Option<HeldRemoval>, PendingRemovalState)> {
        if items.is_empty() {
            return None;
        }
        let previous = self.pending.take();
        let state = PendingRemovalState {
            id,
            playlist: playlist.clone(),
            count: items.len(),
            hold: self.hold,
        };
        self.pending = Some(HeldRemoval {
            source: Box::new(source),
            id,
            playlist,
            items,
            send_at: now + self.hold,
        });
        Some((previous, state))
    }

    /// Cancels the held removal when `id` is `None` or matches its id.
    pub(super) fn undo(&mut self, id: Option<u64>) -> Option<HeldRemoval> {
        let matches = self
            .pending
            .as_ref()
            .is_some_and(|p| id.is_none_or(|want| p.id == want));
        matches.then(|| self.pending.take()).flatten()
    }

    /// Takes the held removal to send now, optionally restricted to `playlist`.
    pub(super) fn flush(&mut self, playlist: Option<&PlaylistId>) -> Option<HeldRemoval> {
        let matches = self.pending.as_ref().is_some_and(|p| {
            playlist.is_none_or(|want| {
                featherplay_ytm::convert::bare_playlist_id(&p.playlist.0)
                    == featherplay_ytm::convert::bare_playlist_id(&want.0)
            })
        });
        matches.then(|| self.pending.take()).flatten()
    }

    /// Takes the held removal if its Undo deadline has arrived at `now`.
    pub(super) fn take_due(&mut self, now: Instant) -> Option<HeldRemoval> {
        let due = self.pending.as_ref().is_some_and(|p| now >= p.send_at);
        due.then(|| self.pending.take()).flatten()
    }

    /// When the loop must next wake to flush the held removal, or `None` when idle.
    pub(super) fn due(&self) -> Option<Instant> {
        self.pending.as_ref().map(|p| p.send_at)
    }
}

/// Default name for "Save queue as a playlist": the queue's "Playing from" label when
/// non-empty, else `"Queue"`.
pub fn default_queue_playlist_name(from: &PlayingFrom) -> String {
    let label = from.label.trim();
    if label.is_empty() {
        tr!("Queue").to_string()
    } else {
        label.to_string()
    }
}

/// The track ids of `queue` to save as a playlist: the current track followed by Up next,
/// in play order. Empty when nothing is queued.
pub fn queue_track_ids(queue: &Queue) -> Vec<TrackId> {
    let (tracks, current) = queue.all();
    tracks
        .get(current..)
        .unwrap_or(&[])
        .iter()
        .filter(|t| !t.is_live())
        .map(|t| t.id.clone())
        .collect()
}

impl Controller {
    #[cfg(feature = "test-support")]
    #[doc(hidden)]
    pub fn set_removal_hold(&mut self, hold: Duration) {
        self.playlist_removals.set_hold(hold);
    }

    // Keep the accepted login through the hold or async save. Only unscoped
    // actions look up the current source, and undo/flush already have one.
    fn playlist_source(&self, origin: Option<Arc<Source>>) -> Source {
        origin.map_or_else(|| self.ui.catalog.source(), Arc::unwrap_or_clone)
    }

    pub(super) fn playlist_action(&mut self, action: PlaylistAction, origin: Option<Arc<Source>>) {
        match action {
            PlaylistAction::Remove {
                id,
                playlist,
                items,
            } => {
                let entries = items.iter().map(|i| i.entry.clone()).collect();
                let Some((previous, state)) = self.playlist_removals.hold(
                    self.playlist_source(origin),
                    id,
                    playlist.clone(),
                    items,
                    Instant::now(),
                ) else {
                    return;
                };
                self.ui.catalog.removing(id, &playlist, entries);
                if let Some(prev) = previous {
                    self.send_playlist_removal(prev);
                }
                (self.ui.events)(UiEvent::Playlist(PlaylistEvent::PendingRemoval(Some(
                    state,
                ))));
            }
            PlaylistAction::UndoRemoval(id) => {
                let Some(undone) = self.playlist_removals.undo(id) else {
                    return;
                };
                self.ui.catalog.removal_back(undone.id);
                log!(
                    "playlist: undone pending removal #{} ({} track(s))",
                    undone.id,
                    undone.items.len()
                );
                (self.ui.events)(UiEvent::Playlist(PlaylistEvent::PendingRemoval(None)));
                (self.ui.events)(UiEvent::Playlist(PlaylistEvent::RemovalUndone {
                    id: undone.id,
                    playlist: undone.playlist,
                    items: undone.items,
                }));
            }
            PlaylistAction::FlushRemoval(playlist) => {
                self.flush_playlist_removal(playlist.as_ref());
            }
            PlaylistAction::SaveQueueAsPlaylist { title, privacy } => {
                self.save_queue_as_playlist(origin, title, privacy);
            }
        }
    }

    /// When the loop must wake to send a held playlist removal; `None` when none is held.
    pub(super) fn playlist_removal_due(&self) -> Option<Instant> {
        self.playlist_removals.due()
    }

    /// Sends any held playlist removal whose deadline has arrived.
    pub(super) fn flush_due_playlist_removal(&mut self) {
        let Some(held) = self.playlist_removals.take_due(Instant::now()) else {
            return;
        };
        (self.ui.events)(UiEvent::Playlist(PlaylistEvent::PendingRemoval(None)));
        self.send_playlist_removal(held);
    }

    /// Flushes the held playlist removal immediately (leaving the page, sign-out, account
    /// switch). When `playlist` is `Some`, only flushes a removal for that playlist.
    pub(super) fn flush_playlist_removal(&mut self, playlist: Option<&PlaylistId>) {
        let Some(held) = self.playlist_removals.flush(playlist) else {
            return;
        };
        (self.ui.events)(UiEvent::Playlist(PlaylistEvent::PendingRemoval(None)));
        self.send_playlist_removal(held);
    }

    /// Flushes any held playlist removal before the controller shuts down, awaiting the
    /// write (bounded by [`SHUTDOWN_FLUSH_TIMEOUT`]) so closing the app doesn't drop it.
    pub(super) async fn flush_playlist_removal_now(&mut self) {
        let Some(held) = self.playlist_removals.flush(None) else {
            return;
        };
        (self.ui.events)(UiEvent::Playlist(PlaylistEvent::PendingRemoval(None)));
        log!(
            "playlist: flushing removal #{} ({} track(s)) on quit",
            held.id,
            held.items.len()
        );
        let result = match tokio::time::timeout(
            SHUTDOWN_FLUSH_TIMEOUT,
            held.source
                .remove_from_playlist(&held.playlist, &held.items),
        )
        .await
        {
            Ok(res) => res,
            Err(_) => Err(ApiError::Network(
                "timed out flushing playlist removal on quit".into(),
            )),
        };
        self.playlist_removed(held, result);
    }

    fn send_playlist_removal(&self, held: HeldRemoval) {
        let tx = self.tx.clone();
        log!(
            "playlist: sending removal #{} ({} track(s))",
            held.id,
            held.items.len()
        );
        crate::task::spawn_detached(async move {
            let result = held
                .source
                .remove_from_playlist(&held.playlist, &held.items)
                .await;
            let _ = tx.send(Msg::PlaylistRemoved(held, result));
        });
    }

    pub(super) fn playlist_removed(&mut self, held: HeldRemoval, result: Result<(), ApiError>) {
        let HeldRemoval {
            source,
            id,
            playlist,
            items,
            ..
        } = held;
        if !self.ui.catalog.accepts_write(&source) {
            if result.is_err() {
                self.ui.catalog.removal_back(id);
            }
            return;
        }
        let error = match result {
            Ok(()) => {
                log!(
                    "playlist: removal #{id} succeeded ({} track(s))",
                    items.len()
                );
                None
            }
            Err(e) => {
                log!("playlist: removal #{id} failed: {e}");
                self.ui.catalog.removal_back(id);
                if e == ApiError::AuthExpired {
                    self.input(Input::AuthExpired);
                }
                Some(e)
            }
        };
        (self.ui.events)(UiEvent::Playlist(PlaylistEvent::RemovalFinished {
            id,
            playlist,
            items,
            error,
        }));
    }

    fn save_queue_as_playlist(
        &self,
        origin: Option<Arc<Source>>,
        title: Option<String>,
        privacy: PlaylistPrivacy,
    ) {
        let title = title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| default_queue_playlist_name(&self.playing_from));
        let tracks = queue_track_ids(self.player.queue());
        let count = tracks.len();
        // The button is off then (`PlayerState::queue_savable`).
        if count == 0 {
            log!("save queue as playlist: the queue is empty");
            return;
        }
        let source = self.playlist_source(origin);
        let tx = self.tx.clone();
        log!("save queue as playlist ({count} track(s), {privacy:?})");
        crate::task::spawn_detached(async move {
            let result = source.create_playlist(&title, &tracks, privacy).await;
            let _ = tx.send(Msg::QueueSaved(Box::new(source), title, tracks, result));
        });
    }

    pub(super) fn queue_saved(
        &mut self,
        title: String,
        tracks: Vec<TrackId>,
        result: Result<PlaylistId, ApiError>,
    ) {
        match &result {
            Ok(_) => log!("saved queue as playlist ({} track(s))", tracks.len()),
            Err(e) => {
                log!("save queue as playlist failed: {e}");
                if *e == ApiError::AuthExpired {
                    self.input(Input::AuthExpired);
                }
            }
        }
        (self.ui.events)(UiEvent::Playlist(PlaylistEvent::QueueSaved {
            title,
            tracks,
            result,
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use featherplay_core::model::{LikeStatus, Track, VideoType};
    use featherplay_ytm::EntryId;

    fn item(entry: &str, track: &str) -> PlaylistRemove {
        PlaylistRemove {
            entry: EntryId(entry.into()),
            track: TrackId(track.into()),
        }
    }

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

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn queued_playlist_actions_cannot_cross_accounts() {
        use crate::controller::{Action, tests::offline};
        use crate::fixtures::{FixtureSet, Fixtures};
        use featherplay_store::Paths;

        let home = crate::test_home("playlist-origin");
        let mut c = offline(Paths::from_home(&home)).await;
        let catalog = c.ui.catalog.clone();
        let login =
            || Source::Fixtures(Arc::new(Fixtures::load_set(FixtureSet::Recorded).unwrap()));
        catalog.set(login());
        let old = Arc::new(catalog.source());
        let remove = |id| PlaylistAction::Remove {
            id,
            playlist: PlaylistId("PL1".into()),
            items: vec![item("e1", "v1")],
        };
        let save = |title: &str| PlaylistAction::SaveQueueAsPlaylist {
            title: Some(title.into()),
            privacy: PlaylistPrivacy::Private,
        };
        let queued_remove = Action::PlaylistFrom(remove(1), old.clone());
        let queued_save = Action::PlaylistFrom(save("old"), old.clone());

        catalog.set(login());
        let current = Arc::new(catalog.source());
        c.action(queued_remove);
        assert!(c.playlist_removal_due().is_none());
        c.action(Action::PlaylistFrom(remove(2), current.clone()));
        c.action(Action::PlaylistFrom(
            PlaylistAction::UndoRemoval(None),
            old.clone(),
        ));
        c.action(Action::PlaylistFrom(
            PlaylistAction::FlushRemoval(None),
            old,
        ));
        assert_eq!(c.playlist_removals.pending.as_ref().unwrap().id, 2);

        // Only the save tasks hold senders after restoring the controller's channel.
        // Drain them all so a late stale write cannot escape the assertion.
        c.player.handle(Input::Enqueue(vec![track("v1")]));
        let (tx, mut replies) = tokio::sync::mpsc::unbounded_channel();
        let original = std::mem::replace(&mut c.tx, tx);
        c.action(queued_save);
        c.action(Action::PlaylistFrom(save("current"), current));
        c.tx = original;
        let reply = replies.recv().await.expect("current save");
        assert!(
            matches!(&reply, Msg::QueueSaved(source, title, tracks, Ok(_))
            if catalog.accepts_write(source) && title == "current" && tracks.len() == 1)
        );
        assert!(replies.recv().await.is_none());

        catalog.set(login());
        c.ui.events = Box::new(|event| assert!(!matches!(event, UiEvent::Playlist(_))));
        c.message(reply);
    }

    #[test]
    fn hold_undo_flush_and_due_transitions() {
        let mut p = PendingRemovals::new(Duration::from_secs(5));
        let t0 = Instant::now();
        let pl = PlaylistId("PL1".into());
        assert!(
            p.hold(Source::Unreachable, 1, pl.clone(), vec![], t0)
                .is_none()
        );
        assert!(p.due().is_none());

        let (prev, state) = p
            .hold(
                Source::Unreachable,
                1,
                pl.clone(),
                vec![item("e1", "v1")],
                t0,
            )
            .unwrap();
        assert!(prev.is_none());
        assert_eq!(state.count, 1);
        assert_eq!(state.hold, Duration::from_secs(5));
        assert_eq!(p.due(), Some(t0 + Duration::from_secs(5)));

        // Not due before the 5 s deadline.
        assert!(p.take_due(t0 + Duration::from_secs(4)).is_none());
        // Wrong id doesn't cancel it.
        assert!(p.undo(Some(state.id + 99)).is_none());
        // Undo cancels and clears the deadline.
        let undone = p.undo(Some(state.id)).expect("undone");
        assert_eq!(undone.items, [item("e1", "v1")]);
        assert!(p.due().is_none());

        // Holding a second removal while one is active flushes the first.
        let (_, first) = p
            .hold(
                Source::Unreachable,
                2,
                pl.clone(),
                vec![item("e2", "v2")],
                t0,
            )
            .unwrap();
        let (flushed, second) = p
            .hold(
                Source::Unreachable,
                3,
                pl.clone(),
                vec![item("e3", "v3"), item("e4", "v4")],
                t0 + Duration::from_secs(1),
            )
            .unwrap();
        assert_eq!(flushed.expect("flushed first").id, first.id);
        assert_eq!(second.count, 2);

        // Flush for a different playlist leaves it alone; matching bare id flushes it.
        assert!(p.flush(Some(&PlaylistId("PLother".into()))).is_none());
        let flushed = p
            .flush(Some(&PlaylistId("VLPL1".into())))
            .expect("flushed matching");
        assert_eq!(flushed.id, second.id);
        assert!(p.due().is_none());

        // Reaching the deadline takes the held removal.
        let (_, third) = p
            .hold(Source::Unreachable, 4, pl, vec![item("e5", "v5")], t0)
            .unwrap();
        let due = p
            .take_due(t0 + Duration::from_secs(5))
            .expect("due at deadline");
        assert_eq!(due.id, third.id);
        assert!(matches!(*due.source, Source::Unreachable));
        assert!(p.due().is_none());
    }

    #[test]
    fn queue_track_ids_starts_at_current_and_keeps_play_order() {
        let mut q = Queue::new();
        assert!(queue_track_ids(&q).is_empty());
        q.replace(
            vec![track("a"), track("b"), track("c"), track("d")],
            1,
            false,
        );
        assert_eq!(
            queue_track_ids(&q),
            vec![
                TrackId("b".into()),
                TrackId("c".into()),
                TrackId("d".into())
            ]
        );
    }
}
