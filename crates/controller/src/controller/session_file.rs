//! The session (`config/session.json` and `config/session-position.json`) and the settings
//! (`config/settings.toml`), written off the controller's loop.
//!
//! The loop only copies what to save (`Player::session`, the settings); the serialising, the
//! atomic write and its fsync happen on the saves' thread (`task::write_in_order`). One write
//! of a file runs at a time, and each takes the newest copy waiting when it starts, so copies
//! given while one waits or writes come down to one write of the last (an equalizer band
//! dragged gives a change per step): an older copy never lands after a newer one. At quit,
//! and for a setting another reader of the file needs at once, the last copy is written on
//! the caller's thread, after any write running, and a write still queued then does nothing.
//! A copy whose write failed (the file held by an antivirus or a sync tool) stays waiting:
//! the next copy given starts a write again, and quit writes it.
//!
//! The session is written whole (the queue: 2 MB for 5,000 tracks) only when the
//! queue changed since the last whole save (`Queue::revision`), after a failed write, and at
//! quit. The writer shares the queue's immutable entries with the player until the next
//! edit. In plain playback the loop copies only the position (`SessionPosition`), and it
//! goes to the small file with the last whole save's random tag, so it's read over
//! `session.json` only while that holds the same queue.

use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use featherplay_core::model::{Session, SessionPosition};
use featherplay_core::player::{EpisodeMarks, Player};
use featherplay_core::sync::LockExt;
use featherplay_store::{
    HeadphoneProfiles, Paths, PlayedFrom, Settings, save_session_position, save_session_with_owner,
};
use featherplay_ytm::YtMusic;
use sha2::{Digest, Sha256};

use super::{FileProblem, UiEvent, UiLink};

/// One file written in the background, newest copy first (see the module docs).
pub(super) struct Later<T>(Arc<Shared<T>>);

pub(super) type SessionFile = Later<SessionCopy>;
pub(super) type SettingsFile = Later<Settings>;
pub(super) type HeadphoneFile = Later<HeadphoneProfiles>;
/// A session which couldn't replace the stored login keeps its positions in memory.
pub(super) struct EpisodeFile {
    saves: Later<EpisodeMarks>,
    enabled: bool,
}

/// A session to save: whole, or only its position while the queue is the one last saved
/// whole. Each with the tag of that whole save.
pub(super) enum SessionCopy {
    Whole(Box<Session>, u64, Option<[u8; 32]>, Option<PlayedFrom>),
    Position(SessionPosition, u64),
}

struct Shared<T> {
    paths: Paths,
    /// Writes a copy and logs how that went; `false` when it failed.
    write: fn(&T, &Paths) -> bool,
    /// What to write instead of the copy waiting and a newer one given.
    fold: fn(T, T) -> T,
    /// The newest copy not written yet.
    waiting: Mutex<Option<T>>,
    /// Held for each write, so two never overlap.
    writing: Mutex<()>,
    /// The last write failed.
    failed: AtomicBool,
    /// Called at each write that fails, on the thread that wrote.
    tell: OnceLock<Tell>,
}

/// What to do about a save that failed (`Later::on_failure`).
pub(super) type Tell = Arc<dyn Fn() + Send + Sync>;

impl<T> Clone for Later<T> {
    fn clone(&self) -> Self {
        Later(self.0.clone())
    }
}

impl SessionFile {
    pub fn session(paths: Paths) -> SessionFile {
        Later::new(paths, write_session, |older, newer| match (older, newer) {
            // A whole session still waiting takes the position of the same queue.
            (SessionCopy::Whole(mut session, tag, owner, from), SessionCopy::Position(p, of))
                if of == tag =>
            {
                session.set_position(p);
                SessionCopy::Whole(session, tag, owner, from)
            }
            (_, newer) => newer,
        })
    }
}

impl UiLink {
    pub(super) fn episode_cleanup(&self, result: io::Result<()>) {
        if let Err(e) = result {
            log!("clearing podcast data failed: {}", e.kind());
            (self.events)(UiEvent::FilesHeld(FileProblem::PodcastsLeft));
        }
    }
}

impl EpisodeFile {
    pub fn episodes(paths: Paths, persistent: bool) -> EpisodeFile {
        let saves = Later::new(
            paths,
            |marks, paths| match featherplay_store::episodes::save(marks, paths) {
                Ok(()) => true,
                Err(e) => {
                    log!("saving podcast positions failed: {}", e.kind());
                    false
                }
            },
            |_, newer| newer,
        );
        Self {
            saves,
            enabled: persistent,
        }
    }

    pub fn restore(&self, player: &mut Player) -> io::Result<()> {
        let (mut marks, cleanup) =
            featherplay_store::episodes::load_with_cleanup(&self.saves.0.paths);
        if !self.enabled {
            marks.forget_signed_in();
        }
        player.restore_episode_marks(marks);
        cleanup
    }

    /// Keep a temporary session's changes in memory without replacing local positions.
    pub fn set_login(&mut self, kept: bool, player: &mut Player) -> io::Result<()> {
        player.set_episode_owner(None);
        if !kept {
            self.finish(player);
            player.forget_signed_in_episodes();
        } else if !self.enabled {
            self.enabled = true;
            return self.restore(player);
        }
        self.enabled = kept;
        Ok(())
    }

    /// Stop queued writes before invalidating the signed-in positions at sign-out.
    fn invalidate(&self) -> io::Result<()> {
        let file = &self.saves.0;
        let _writing = file.writing.lock_or_recover();
        file.waiting.lock_or_recover().take();
        featherplay_store::episodes::invalidate(&file.paths)
    }

    pub fn signed_out(&mut self, player: &mut Player) -> io::Result<()> {
        let invalidated = self.invalidate();
        self.enabled = true;
        player.forget_signed_in_episodes();
        if let Some(marks) = player.changed_episode_marks() {
            // Flush immediately, retaining a failed write for the next save or quit.
            let _ = self.saves.queue(marks);
            self.saves.flush();
        }
        if self.saves.failed() {
            return Err(io::Error::other("couldn't replace the podcast file"));
        }
        invalidated
    }

    pub fn save_later(&self, marks: EpisodeMarks) {
        if self.enabled {
            self.saves.save_later(marks);
        }
    }

    pub fn finish(&self, player: &mut Player) {
        if self.enabled {
            if let Some(marks) = player.changed_episode_marks() {
                self.saves.save_now(&marks);
            } else {
                self.saves.flush();
            }
        }
    }
}

impl SettingsFile {
    /// An import or Undo becomes live only after its atomic rename. Keep an
    /// older queued save if this one fails, but never retry a rejected import.
    pub fn replace(&self, candidate: &Settings) -> bool {
        let file = &self.0;
        let _writing = file.writing.lock_or_recover();
        if Settings::held(&file.paths) || !(file.write)(candidate, &file.paths) {
            return false;
        }
        file.waiting.lock_or_recover().take();
        file.failed.store(false, Ordering::Relaxed);
        true
    }

    pub fn settings(paths: Paths) -> SettingsFile {
        Later::new(
            paths,
            |settings, paths| match settings.save(paths) {
                Ok(()) => true,
                Err(e) => {
                    log!("saving the settings failed: {}", e.kind());
                    false
                }
            },
            |_, newer| newer,
        )
    }
}

impl HeadphoneFile {
    pub fn headphones(paths: Paths) -> HeadphoneFile {
        Later::new(
            paths,
            |profiles, _| match profiles.save() {
                Ok(()) => true,
                Err(e) => {
                    log!("saving headphone choices failed: {}", e.kind());
                    false
                }
            },
            |_, newer| newer,
        )
    }
}

impl<T: Send + 'static> Later<T> {
    fn new(paths: Paths, write: fn(&T, &Paths) -> bool, fold: fn(T, T) -> T) -> Later<T> {
        Later(Arc::new(Shared {
            paths,
            write,
            fold,
            waiting: Mutex::new(None),
            writing: Mutex::new(()),
            failed: AtomicBool::new(false),
            tell: OnceLock::new(),
        }))
    }

    pub fn on_failure(&self, tell: Tell) {
        let _ = self.0.tell.set(tell);
    }

    /// Saves `copy` in the background.
    pub fn save_later(&self, copy: T) {
        if let Some(write) = self.queue(copy) {
            crate::task::write_in_order(write);
        }
    }

    /// Makes `copy` the one to write next, folded into an older one still waiting. Returns
    /// the write to start when none is queued to take it: a copy kept after a failed write
    /// has none.
    fn queue(&self, copy: T) -> Option<impl FnOnce() + Send + 'static> {
        let queued = {
            let mut waiting = self.0.waiting.lock_or_recover();
            let older = waiting.take();
            // A spare write after a failure finds nothing waiting and does nothing.
            let queued = older.is_some() && !self.failed();
            *waiting = Some(match older {
                Some(older) => (self.0.fold)(older, copy),
                None => copy,
            });
            queued
        };
        let me = self.clone();
        (!queued).then_some(move || me.write_waiting())
    }

    fn write_waiting(&self) {
        let _writing = self.0.writing.lock_or_recover();
        // Taken once this write's turn has come, so it's the newest.
        let Some(copy) = self.0.waiting.lock_or_recover().take() else {
            return;
        };
        if !self.write(&copy) {
            // Kept for the next write, under a newer copy given meanwhile.
            let mut waiting = self.0.waiting.lock_or_recover();
            let kept = match waiting.take() {
                Some(newer) => (self.0.fold)(copy, newer),
                None => copy,
            };
            *waiting = Some(kept);
        }
    }

    fn write(&self, copy: &T) -> bool {
        let ok = (self.0.write)(copy, &self.0.paths);
        self.0.failed.store(!ok, Ordering::Relaxed);
        if !ok && let Some(tell) = self.0.tell.get() {
            tell();
        }
        ok
    }

    /// Writes `copy` now, on this thread: after the write running, if any. A copy still
    /// waiting is older, so it's dropped.
    pub fn save_now(&self, copy: &T) {
        let _writing = self.0.writing.lock_or_recover();
        self.0.waiting.lock_or_recover().take();
        let _ = self.write(copy);
    }

    /// Writes the copy still waiting, if any, now (at quit).
    pub fn flush(&self) {
        self.write_waiting();
    }

    /// The last write failed.
    fn failed(&self) -> bool {
        self.0.failed.load(Ordering::Relaxed)
    }
}

/// Only used in memory. The default identity and numbered slots can be reused
/// by a different login, including one made from another home.
struct RatingOwner {
    login: u64,
    identity: String,
}

impl RatingOwner {
    /// Local equality check, different for every whole save. Neither the login
    /// number nor the identity is written to the session.
    fn marker(&self, tag: u64) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(b"featherplay/queue-ratings/v1");
        hash.update(tag.to_le_bytes());
        hash.update(self.login.to_le_bytes());
        hash.update(self.identity.as_bytes());
        hash.finalize().into()
    }
}

/// What each session save copies (see the module docs).
pub(super) struct SessionSaves {
    file: SessionFile,
    /// A temporary login's ratings must never reach the stored account.
    persistent: bool,
    owner: Option<RatingOwner>,
    /// The queue revision (`Queue::revision`) of the last whole session given to write, or
    /// of the one restored, and its tag.
    saved: Option<(u64, u64)>,
    /// The tag of the `session.json` read at startup, until its session is restored.
    restoring: Option<u64>,
    /// "Playing from …", for the next whole save; the loaded session's after `load`.
    pub playing_from: Option<PlayedFrom>,
}

impl SessionSaves {
    pub fn new(paths: Paths) -> SessionSaves {
        SessionSaves {
            file: SessionFile::session(paths),
            persistent: true,
            owner: None,
            saved: None,
            restoring: None,
            playing_from: None,
        }
    }

    pub fn set_login(&mut self, api: Option<&YtMusic>, persistent: bool) {
        self.persistent = persistent;
        self.set_owner(api);
    }

    pub fn persistent(&self) -> bool {
        self.persistent
    }

    pub fn on_failure(&self, tell: Tell) {
        self.file.on_failure(tell);
    }

    /// Switching identities does not make a temporary login persistent.
    pub fn set_owner(&mut self, api: Option<&YtMusic>) {
        self.owner = api
            .filter(|api| self.persistent && api.signed_in())
            .map(|api| RatingOwner {
                login: api.session_number(),
                identity: api.identity().key(),
            });
    }

    /// Check ownership before sharing the loaded queue with the player. Keep
    /// the latest position even if the ratings cannot be reused.
    pub fn load(&mut self) -> Option<Session> {
        let mut saved = featherplay_store::load_session(&self.file.0.paths)?;
        let matches = self
            .owner
            .as_ref()
            .zip(saved.queue_tag)
            .is_some_and(|(owner, tag)| Some(owner.marker(tag)) == saved.rating_owner);
        self.playing_from = saved.playing_from.take();
        // In 0.12 the Play menu used a lone episode's title as its own source.
        if let [track] = saved.session.queue.as_slice()
            && !saved.session.radio
            && track.video_type == featherplay_core::model::VideoType::Episode
            && track.episode.is_none()
        {
            self.playing_from
                .take_if(|from| from.page.is_none() && from.label == track.title);
        }
        self.restoring = saved.queue_tag;
        let guest = self.persistent && self.owner.is_none() && saved.rating_owner.is_none();
        if !matches && !guest && saved.session.tuning.take().is_some() {
            self.restoring = None;
        }
        if !matches && featherplay_core::model::clear_account_data(&mut saved.session.queue) {
            // The next save must replace the queue, not just its position.
            self.restoring = None;
        }
        Some(saved.session)
    }

    /// Only a tagged restore can reuse the queue on disk for position-only saves.
    pub fn restored(&mut self, player: &Player) {
        if let Some(tag) = self.restoring.take() {
            self.saved = Some((player.queue().save_revision(), tag));
        }
    }

    /// A source change needs a whole save even when the tracks stay the same.
    pub fn set_playing_from(&mut self, from: Option<PlayedFrom>) {
        if self.playing_from != from {
            self.playing_from = from;
            self.saved = None;
        }
    }

    /// Saves in the background. Only a whole save keeps a handle on the queue.
    pub fn save_later(&mut self, player: &Player) {
        let copy = self.copy(player);
        self.file.save_later(copy);
    }

    /// Saves the whole session before returning, after any save on its way (at quit).
    pub fn save_now(&mut self, player: &Player) {
        let copy = self.whole(player);
        self.file.save_now(&copy);
    }

    /// Saves the emptied queue over the one on the disk, also where this run couldn't read
    /// that one.
    pub fn cleared(&mut self, player: &Player) {
        self.playing_from = None;
        featherplay_store::replace_held_session(&self.file.0.paths);
        self.save_later(player);
    }

    /// Writes the copy a failed save left waiting, if any (at quit).
    pub fn flush(&self) {
        self.file.flush();
    }

    fn copy(&mut self, player: &Player) -> SessionCopy {
        match self.saved {
            Some((revision, tag))
                if revision == player.queue().save_revision() && !self.file.failed() =>
            {
                SessionCopy::Position(player.session_position(), tag)
            }
            _ => self.whole(player),
        }
    }

    fn whole(&mut self, player: &Player) -> SessionCopy {
        // Random, so no other queue's position (another run's) carries it.
        let tag = RandomState::new().hash_one(SystemTime::now());
        self.saved = Some((player.queue().save_revision(), tag));
        let owner = self.owner.as_ref().map(|o| o.marker(tag));
        let mut session = player.session();
        if !self.persistent {
            session.tuning = None;
        }
        SessionCopy::Whole(Box::new(session), tag, owner, self.playing_from.clone())
    }
}

/// A whole session goes to `session.json`, then its position to the small file (which may
/// hold an older queue's); a position to the small file alone.
fn write_session(copy: &SessionCopy, paths: &Paths) -> bool {
    let result = match copy {
        SessionCopy::Whole(session, tag, owner, from) => {
            save_session_with_owner(session, *tag, *owner, from.as_ref(), paths)
                .and_then(|()| save_session_position(&session.position(), *tag, paths))
        }
        SessionCopy::Position(position, tag) => save_session_position(position, *tag, paths),
    };
    report(copy, &result);
    result.is_ok()
}

fn report(copy: &SessionCopy, result: &io::Result<()>) {
    match (copy, result) {
        (SessionCopy::Whole(session, ..), Ok(())) => log!(
            "session saved: {} tracks, index {}, at {:.1}s",
            session.queue.len(),
            session.index,
            session.position_ms as f64 / 1000.0
        ),
        // Every 10 s while playing: logged, it was a fifth of a day's log and pushed the
        // lines worth reading out of it sooner. A failure still is.
        (SessionCopy::Position(..), Ok(())) => {}
        (_, Err(e)) => log!("saving the session failed: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Duration;

    use featherplay_core::model::{LikeStatus, RepeatMode, Session, Track, TrackId, VideoType};
    use featherplay_core::player::{Input, PlaybackPrefs, Player};
    use featherplay_store::{Paths, Settings, load_session, save_session};

    use super::{Later, RatingOwner, SessionCopy, SessionFile, SessionSaves, SettingsFile};

    /// A settings write refused once (the file held by another program) is written again
    /// with the next change, or at quit, rather than lost.
    #[test]
    fn a_failed_write_is_kept_for_the_next_one_and_quit() {
        use std::sync::Mutex;
        static WRITTEN: Mutex<Vec<u32>> = Mutex::new(Vec::new());
        static REFUSE: Mutex<bool> = Mutex::new(true);
        let file: Later<u32> = Later::new(
            Paths::from_home(&crate::test_home("later-retry")),
            |n, _| {
                if *REFUSE.lock().unwrap() {
                    return false;
                }
                WRITTEN.lock().unwrap().push(*n);
                true
            },
            |_, newer| newer,
        );
        file.queue(1).expect("a write to start")();
        assert!(WRITTEN.lock().unwrap().is_empty());
        *REFUSE.lock().unwrap() = false;
        // At quit: the refused copy is written.
        file.flush();
        assert_eq!(*WRITTEN.lock().unwrap(), [1]);

        // Refused again, then a newer copy: it starts a write, and wins.
        *REFUSE.lock().unwrap() = true;
        file.queue(2).expect("a write to start")();
        *REFUSE.lock().unwrap() = false;
        file.queue(3).expect("a write after a failure")();
        assert_eq!(*WRITTEN.lock().unwrap(), [1, 3]);
    }

    fn session(position_ms: u64) -> SessionCopy {
        let session = Session {
            tuning: None,
            queue: Default::default(),
            continued: Vec::new(),
            picked: Vec::new(),
            promised: Vec::new(),
            queued: Vec::new(),
            index: 0,
            position_ms,
            radio: false,
            shuffle: false,
            repeat: RepeatMode::Off,
        };
        SessionCopy::Whole(Box::new(session), 1, None, None)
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

    fn player() -> Player {
        Player::new(PlaybackPrefs {
            prefer_song_versions: false,
            skip_non_music_in_radio: true,
            scrobble_other_media: true,
            list_end: Default::default(),
            skip_disliked: true,
            crossfade: None,
            fade_on_skip: false,
            speed_percent: 100,
        })
    }

    /// A fresh home of its own (`crate::test_home`), removed on drop.
    fn home(name: &str) -> (crate::TestHome, Paths) {
        let root = crate::test_home(&format!("session-file-{name}"));
        let paths = Paths::from_home(&root);
        (root, paths)
    }

    fn saved_at(paths: &Paths) -> Option<u64> {
        load_session(paths).map(|s| s.session.position_ms)
    }

    fn episode() -> Input {
        Input::PlayTracks {
            tracks: vec![Track {
                video_type: VideoType::Episode,
                ..track("a")
            }],
            start: 0,
            radio: false,
        }
    }

    #[test]
    fn an_episode_saved_by_the_old_play_menu_does_not_name_itself_as_its_source() {
        let (_home, paths) = home("episode-source");
        let mut p = player();
        p.handle(episode());
        let mut saves = SessionSaves::new(paths.clone());
        // 0.12.0 saved no show, just the title of the single selection.
        saves.set_playing_from(Some(super::PlayedFrom {
            label: "a".into(),
            page: None,
        }));
        saves.save_now(&p);
        let mut loaded = SessionSaves::new(paths.clone());
        assert_eq!(loaded.load().unwrap().queue[0].title, "a");
        assert!(loaded.playing_from.is_none());
        assert_eq!(
            load_session(&paths).unwrap().playing_from.unwrap().label,
            "a"
        );
    }

    fn start_episode(p: &mut Player) {
        use featherplay_core::player::StreamInfo;
        use std::time::SystemTime;
        p.handle(episode());
        p.handle(Input::Resolved {
            id: TrackId("a".into()),
            result: Ok(StreamInfo {
                expires_at: SystemTime::now() + Duration::from_secs(3600),
                duration: None,
            }),
        });
        p.handle(Input::AudioStarted);
    }

    #[test]
    fn episode_resume_unsaved_login_keeps_new_marks_in_memory_even_at_quit() {
        let (_home, paths) = home("episode-unsaved");
        let mut file = super::EpisodeFile::episodes(paths.clone(), true);
        let mut p = player();
        p.set_episode_owner(Some(""));
        start_episode(&mut p);
        p.handle(Input::SeekTo(Duration::from_secs(17)));
        p.handle(Input::SetRepeat(RepeatMode::Off));
        let old = p.changed_episode_marks().unwrap();
        file.saves.save_now(&old);
        let stale = file.saves.queue(old).unwrap();
        file.set_login(false, &mut p).unwrap();
        stale();
        p.set_episode_owner(Some(""));
        start_episode(&mut p);
        assert_eq!(p.position(), Duration::ZERO);
        p.handle(Input::SeekTo(Duration::from_secs(31)));
        p.handle(Input::SetRepeat(RepeatMode::Off));
        file.save_later(p.changed_episode_marks().unwrap());
        p.handle(Input::SeekTo(Duration::from_secs(47)));
        p.handle(episode());
        assert_eq!(p.position(), Duration::from_secs(47));
        file.finish(&mut p);
        file.set_login(true, &mut p).unwrap();
        p.set_episode_owner(Some(""));
        start_episode(&mut p);
        assert_eq!(p.position(), Duration::from_secs(17));
    }

    #[test]
    fn episode_completed_during_login_stays_finished_after_restart() {
        let (_home, paths) = home("episode-login");
        let mut file = super::EpisodeFile::episodes(paths.clone(), true);
        let mut p = player();
        p.set_episode_owner(Some(featherplay_core::player::SIGNED_OUT));
        start_episode(&mut p);
        p.handle(Input::SeekTo(Duration::from_secs(31)));
        p.handle(Input::SetRepeat(RepeatMode::Off));
        file.finish(&mut p);
        assert_ne!(
            featherplay_store::episodes::load(&paths),
            Default::default()
        );

        p.handle(Input::AudioEnded);
        file.save_later(p.changed_episode_marks().unwrap());
        file.set_login(true, &mut p).unwrap();
        file.finish(&mut p);
        let saved = featherplay_store::episodes::load(&paths);
        let owner = featherplay_core::player::SIGNED_OUT;
        let id = TrackId("a".into());
        assert!(saved.progress(owner).played(&id));
        assert_eq!(saved.progress("").position(&id), None);
        let mut fresh = player();
        fresh.restore_episode_marks(saved);
        fresh.set_episode_owner(Some(owner));
        fresh.handle(episode());
        assert_eq!(fresh.position(), Duration::ZERO);
    }

    #[test]
    fn episode_resume_failed_clear_cannot_reveal_previous_login_after_restart() {
        use featherplay_store::episodes;
        let (_home, paths) = home("episode-clear");
        let mut file = super::EpisodeFile::episodes(paths.clone(), true);
        let mut p = player();
        p.set_episode_owner(Some(""));
        start_episode(&mut p);
        p.handle(Input::SeekTo(Duration::from_secs(17)));
        p.handle(Input::SetRepeat(RepeatMode::Off));
        file.saves.save_now(&p.changed_episode_marks().unwrap());
        assert_ne!(episodes::load(&paths), Default::default());
        file.invalidate().unwrap();
        // Model a held file without relying on platform-specific locking.
        let path = paths.config.join("episodes.json");
        let held = paths.config.join("held");
        fs::rename(&path, &held).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(file.signed_out(&mut p).is_err());
        assert!(file.saves.failed());
        fs::remove_dir(&path).unwrap();
        fs::rename(held, path).unwrap();
        assert_eq!(episodes::load(&paths), Default::default());

        p.set_episode_owner(Some(""));
        start_episode(&mut p);
        p.handle(Input::SeekTo(Duration::from_secs(47)));
        p.handle(Input::SetRepeat(RepeatMode::Off));
        file.finish(&mut p);
        let mut fresh = player();
        fresh.restore_episode_marks(episodes::load(&paths));
        fresh.set_episode_owner(Some(""));
        fresh.handle(episode());
        assert_eq!(fresh.position(), Duration::from_secs(47));
    }

    #[test]
    fn episode_resume_flushes_the_latest_position_and_an_end_cannot_be_undone_by_an_old_write() {
        use featherplay_store::episodes;
        let (_home, paths) = home("episode");
        let file = super::EpisodeFile::episodes(paths.clone(), true).saves;
        let mut p = player();
        p.set_episode_owner(Some("2"));
        start_episode(&mut p);
        p.handle(Input::SeekTo(Duration::from_secs(31)));
        p.handle(Input::SetRepeat(RepeatMode::Off));
        let waiting = file.queue(p.changed_episode_marks().unwrap()).unwrap();
        p.handle(Input::SeekTo(Duration::from_secs(47)));
        p.handle(Input::SetRepeat(RepeatMode::Off));
        assert!(file.queue(p.changed_episode_marks().unwrap()).is_none());
        file.flush();
        let mut fresh = player();
        fresh.restore_episode_marks(episodes::load(&paths));
        fresh.set_episode_owner(Some("2"));
        fresh.handle(episode());
        assert_eq!(fresh.position(), Duration::from_secs(47));

        p.handle(Input::SeekTo(Duration::from_secs(61)));
        p.handle(Input::SetRepeat(RepeatMode::Off));
        let stale = file.queue(p.changed_episode_marks().unwrap()).unwrap();
        p.handle(Input::AudioEnded);
        file.save_now(&p.changed_episode_marks().unwrap());
        stale();
        waiting();
        let marks = episodes::load(&paths);
        assert!(marks.progress("2").played(&TrackId("a".into())));
        fresh.restore_episode_marks(marks);
        fresh.handle(episode());
        assert_eq!(fresh.position(), Duration::ZERO);
    }

    /// Writes what `saves` copies from `player` now, on this thread.
    fn save(saves: &mut SessionSaves, player: &Player) {
        let copy = saves.copy(player);
        saves.file.queue(copy).expect("nothing waits")();
    }

    #[test]
    fn sessions_given_while_one_waits_come_down_to_one_write_of_the_last() {
        let (root, paths) = home("latest");
        let file = SessionFile::session(paths.clone());
        let write = file.queue(session(1)).expect("the first starts a write");
        assert!(file.queue(session(2)).is_none());
        assert!(file.queue(session(3)).is_none());
        write();
        assert_eq!(saved_at(&paths), Some(3));
        // Nothing waits now: the next session starts a write of its own.
        assert!(file.queue(session(4)).is_some());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_session_written_at_quit_stays_when_an_older_write_runs_after() {
        let (root, paths) = home("quit");
        let file = SessionFile::session(paths.clone());
        let late = file.queue(session(1)).expect("starts a write");
        file.save_now(&session(2));
        assert_eq!(saved_at(&paths), Some(2), "written before save_now returns");
        late();
        assert_eq!(saved_at(&paths), Some(2));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn tuning_stays_with_its_identity_including_signed_out_restarts() {
        use crate::fixtures::{FixtureSet, Fixtures};
        let (_home, paths) = home("radio-owner");
        let page = Fixtures::load_set(FixtureSet::Recorded)
            .unwrap()
            .radio_page()
            .unwrap();
        let mut p = player();
        p.handle(Input::PlayRadio(page, 0));
        let mut guest = SessionSaves::new(paths.clone());
        guest.save_now(&p);
        assert!(guest.load().unwrap().tuning.is_some());
        let mut login = SessionSaves::new(paths.clone());
        login.owner = Some(RatingOwner {
            login: 1,
            identity: "0/123".into(),
        });
        assert!(login.load().unwrap().tuning.is_none());
        login.save_now(&p);
        assert!(login.load().unwrap().tuning.is_some());
        assert!(guest.load().unwrap().tuning.is_none());
        login.set_login(None, false);
        login.save_now(&p);
        assert!(guest.load().unwrap().tuning.is_none());
    }

    #[test]
    fn account_ratings_restart_only_for_the_same_login_and_identity() {
        let (_home, paths) = home("rating-owner");
        let account = |login, identity: &str| {
            let mut saves = SessionSaves::new(paths.clone());
            saves.owner = Some(RatingOwner {
                login,
                identity: identity.into(),
            });
            saves
        };
        let mut p = player();
        let mut tracks = vec![track("now"), track("skip"), track("next")];
        let neutral = tracks.clone();
        tracks[0].like = LikeStatus::Like;
        tracks[1].like = LikeStatus::Dislike;
        p.handle(Input::Enqueue(tracks));
        let mut first = account(101, "0/123");
        save(&mut first, &p);
        let on_disk = load_session(&paths).unwrap();
        assert!(on_disk.rating_owner.is_some());
        assert_eq!(on_disk.session, p.session());

        let mut same = account(101, "0/123");
        let mut restored = player();
        restored.handle(Input::Restore(same.load().unwrap()));
        same.restored(&restored);
        restored.handle(Input::SeekTo(Duration::from_secs(17)));
        save(&mut same, &restored);
        assert_eq!(load_session(&paths).unwrap().queue_tag, on_disk.queue_tag);
        assert_eq!(account(101, "0/123").load().unwrap(), restored.session());
        restored.handle(Input::Next);
        assert_eq!(restored.queue().current().unwrap().id.0, "next");

        for mut other in [
            account(101, "0/456"),
            account(202, "0/123"),
            SessionSaves::new(paths.clone()),
        ] {
            let loaded = other.load().unwrap();
            assert_eq!(loaded.position_ms, 17_000);
            assert_eq!(*loaded.queue, neutral);
        }
        first.save_now(&p);
        assert_ne!(
            load_session(&paths).unwrap().rating_owner,
            on_disk.rating_owner
        );
        let path = paths.config.join("session.json");
        let mut value: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        value["rating_owner"] = serde_json::json!([1, 2]);
        fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        assert_eq!(*account(101, "0/123").load().unwrap().queue, neutral);
    }

    #[test]
    fn account_ratings_cannot_follow_a_saved_queue_into_another_login() {
        let (_home, paths) = home("account-ratings");
        let mut current = track("now");
        current.counterpart = Some(Box::new(Track {
            video_type: VideoType::MusicVideo,
            ..track("video")
        }));
        let mut expected = Session {
            tuning: None,
            queue: vec![track("before"), current, track("next")].into(),
            continued: vec![2],
            picked: vec![2],
            promised: Vec::new(),
            queued: Vec::new(),
            index: 1,
            position_ms: 5_000,
            radio: false,
            shuffle: false,
            repeat: RepeatMode::Off,
        };
        let mut rated = expected.clone();
        let queue = std::sync::Arc::make_mut(&mut rated.queue);
        queue[0].like = LikeStatus::Dislike;
        queue[1].counterpart.as_mut().unwrap().like = LikeStatus::Like;
        queue[2].library = Some(std::sync::Arc::new(
            featherplay_core::model::LibraryToggle {
                saved: true,
                add: "add".into(),
                remove: "remove".into(),
            },
        ));

        // A temporary login shares the queue right up to the write. Only the
        // file loses ratings and library actions, including the other version's.
        let mut temporary = player();
        temporary.handle(Input::Restore(rated.clone()));
        let mut private = SessionSaves::new(paths.clone());
        let copy = private.copy(&temporary);
        let SessionCopy::Whole(snapshot, _, None, _) = &copy else {
            panic!("expected an unowned whole save");
        };
        assert!(std::sync::Arc::ptr_eq(
            &snapshot.queue,
            &temporary.session().queue
        ));
        private.file.queue(copy).unwrap()();
        let disk = load_session(&paths).unwrap();
        assert_eq!(disk.rating_owner, None);
        assert_eq!(*disk.session.queue, *expected.queue);
        assert_eq!(*temporary.session().queue, *rated.queue);

        save_session(&rated, 7, &paths).unwrap();
        expected.position_ms = 23_000;
        featherplay_store::save_session_position(&expected.position(), 7, &paths).unwrap();

        // A shared OS credential may have changed elsewhere while this home was closed.
        let mut saves = SessionSaves::new(paths.clone());
        saves.owner = Some(RatingOwner {
            login: 101,
            identity: String::new(),
        });
        let loaded = saves.load().unwrap();
        assert_eq!(loaded, expected);
        let mut player = player();
        player.handle(Input::Restore(loaded));
        saves.restored(&player);
        save(&mut saves, &player);
        assert_eq!(load_session(&paths).unwrap().session, expected);
    }

    /// What the user put there comes back by its place, the copies of one song apart. An
    /// older file has none of it, and its queue is as it was.
    #[test]
    fn a_session_keeps_what_was_put_there_by_hand() {
        let (_home, paths) = home("by-hand");
        let mut before = player();
        before.handle(Input::PlayTracks {
            tracks: vec![track("a"), track("x"), track("b")],
            start: 0,
            radio: false,
        });
        before.handle(Input::Enqueue(vec![track("x")]));
        before.handle(Input::PlayNextAll {
            tracks: vec![track("b"), track("x")],
            after: None,
        });
        let marks = before.queue().picked_ranges();
        assert_eq!(marks, [0..2, 4..5]);
        save_session(&before.session(), 7, &paths).unwrap();
        let read = || {
            let mut back = player();
            back.handle(Input::Restore(load_session(&paths).unwrap().session));
            back
        };

        let mut back = read();
        assert_eq!(back.session(), before.session());
        assert_eq!(back.queue().picked_ranges(), marks);
        // The two put next stay ahead of the rest.
        back.handle(Input::SetShuffle(true));
        let next = &back.queue().upcoming()[..2];
        assert!(next[0].id.0 == "b" && next[1].id.0 == "x");

        let path = paths.config.join("session.json");
        let mut old: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        for mark in ["picked", "promised"] {
            assert!(old.as_object_mut().unwrap().remove(mark).is_some());
        }
        fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
        let old = read();
        assert_eq!(old.queue().upcoming(), before.queue().upcoming());
        assert!(old.queue().picked_ranges().is_empty());
    }

    /// Playback over a restored queue writes only the position file, read back over
    /// `session.json`; a queue edit writes `session.json` again, and the playback after it
    /// the small file only.
    #[test]
    fn playback_writes_the_position_alone_and_a_queue_edit_the_whole_session() {
        let (root, paths) = home("position");
        let restored = Session {
            tuning: None,
            queue: vec![track("a"), track("b")].into(),
            continued: Vec::new(),
            picked: Vec::new(),
            promised: Vec::new(),
            queued: Vec::new(),
            index: 1,
            position_ms: 5_000,
            radio: false,
            shuffle: false,
            repeat: RepeatMode::Off,
        };
        save_session(&restored, 7, &paths).unwrap();
        let whole = paths.config.join("session.json");
        let on_disk = fs::read(&whole).unwrap();
        let mut saves = SessionSaves::new(paths.clone());
        let loaded = saves.load().unwrap();
        let mut player = player();
        player.handle(Input::Restore(loaded));
        saves.restored(&player);

        player.handle(Input::SeekTo(Duration::from_secs(20)));
        save(&mut saves, &player);
        assert_eq!(
            fs::read(&whole).unwrap(),
            on_disk,
            "session.json written again"
        );
        assert_eq!(saved_at(&paths), Some(20_000));

        player.handle(Input::Enqueue(vec![track("c")]));
        save(&mut saves, &player);
        let edited = load_session(&paths).unwrap();
        assert_eq!(edited.session.queue.len(), 3);
        assert_ne!(edited.queue_tag, Some(7));

        let on_disk = fs::read(&whole).unwrap();
        player.handle(Input::SeekTo(Duration::from_secs(30)));
        save(&mut saves, &player);
        assert_eq!(fs::read(&whole).unwrap(), on_disk);
        assert_eq!(saved_at(&paths), Some(30_000));
        let _ = std::fs::remove_dir_all(root);
    }

    /// Learning a track's stream duration updates the queue in memory (and `revision`)
    /// without rewriting `session.json` whole during playback; quit still writes it.
    #[test]
    fn learning_stream_duration_keeps_position_only_saves_until_edit_or_quit() {
        use featherplay_core::player::StreamInfo;
        use std::time::SystemTime;

        let (_home, paths) = home("learn-duration");
        let mut player = player();
        player.handle(Input::PlayTracks {
            tracks: vec![track("a"), track("b")],
            start: 0,
            radio: false,
        });
        let mut saves = SessionSaves::new(paths.clone());
        save(&mut saves, &player);
        let whole = paths.config.join("session.json");
        let before_disk = fs::read(&whole).unwrap();
        let before_tag = load_session(&paths).unwrap().queue_tag;
        let before_rev = player.queue().revision();

        player.handle(Input::Resolved {
            id: TrackId("a".into()),
            result: Ok(StreamInfo {
                expires_at: SystemTime::now() + Duration::from_secs(3600),
                duration: Some(Duration::from_secs(213)),
            }),
        });
        assert_eq!(
            player.queue().current().unwrap().duration,
            Some(Duration::from_secs(213))
        );
        assert_ne!(player.queue().revision(), before_rev);

        player.handle(Input::SeekTo(Duration::from_secs(45)));
        save(&mut saves, &player);
        assert_eq!(fs::read(&whole).unwrap(), before_disk);
        assert_eq!(load_session(&paths).unwrap().queue_tag, before_tag);
        assert_eq!(saved_at(&paths), Some(45_000));

        // Quit still writes the learned duration.
        saves.save_now(&player);
        let quit = load_session(&paths).unwrap();
        assert_ne!(quit.queue_tag, before_tag);
        assert_eq!(
            quit.session.queue[0].duration,
            Some(Duration::from_secs(213))
        );

        // The next real edit writes it whole again.
        player.handle(Input::SetLike(TrackId("a".into()), LikeStatus::Like));
        save(&mut saves, &player);
        assert_ne!(load_session(&paths).unwrap().queue_tag, quit.queue_tag);
    }

    /// Quit writes `session.json` whole, with the position 0.7.0 reads from it, and the
    /// position file; with nothing changed in the queue since the last whole save too.
    #[test]
    fn quit_writes_both_files() {
        let (root, paths) = home("quit-both");
        let mut player = player();
        player.handle(Input::Enqueue(vec![track("a"), track("b")]));
        let mut saves = SessionSaves::new(paths.clone());
        save(&mut saves, &player);
        player.handle(Input::SeekTo(Duration::from_secs(42)));
        let whole = paths.config.join("session.json");
        let position = paths.config.join("session-position.json");
        fs::remove_file(&whole).unwrap();
        fs::remove_file(&position).unwrap();

        saves.save_now(&player);
        let alone: Session = serde_json::from_slice(&fs::read(&whole).unwrap()).unwrap();
        assert_eq!(alone.position_ms, 42_000, "session.json's own position");
        assert!(position.exists());
        assert_eq!(saved_at(&paths), Some(42_000));
        let _ = std::fs::remove_dir_all(root);
    }

    /// Settings changed in a burst (a band dragged) are written once, the last; one still
    /// waiting at quit is written then.
    #[test]
    fn a_burst_of_settings_comes_down_to_the_last_and_quit_writes_what_waits() {
        let (root, paths) = home("settings");
        let file = SettingsFile::settings(paths.clone());
        let volume = |v: f32| Settings {
            volume: v,
            ..Settings::default()
        };
        let write = file.queue(volume(0.1)).expect("the first starts a write");
        assert!(file.queue(volume(0.2)).is_none());
        assert!(file.queue(volume(0.3)).is_none());
        write();
        assert_eq!(Settings::load(&paths).volume, 0.3);
        assert!(file.queue(volume(0.4)).is_some(), "a write of its own");
        file.flush();
        assert_eq!(Settings::load(&paths).volume, 0.4, "written at quit");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn portable_replace_keeps_a_pending_save_only_if_the_import_failed() {
        let (_home, paths) = home("portable");
        let file = SettingsFile::new(
            paths.clone(),
            |s, p| s.zoom != 120 && s.save(p).is_ok(),
            |_, newer| newer,
        );
        let choice = |zoom| Settings {
            zoom,
            ..Settings::default()
        };
        file.save_now(&choice(100));
        let write = file.queue(choice(110)).unwrap();
        assert!(!file.replace(&choice(120)));
        assert_eq!(Settings::load(&paths).zoom, 100);
        write();
        assert_eq!(Settings::load(&paths).zoom, 110);
        let old = file.queue(choice(130)).unwrap();
        assert!(file.replace(&choice(140)));
        old();
        file.flush();
        assert_eq!(Settings::load(&paths).zoom, 140);
    }
}
