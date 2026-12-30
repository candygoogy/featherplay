//! The play record (`featherplay_store::stats`): each song heard 5 s is one line, appended
//! when it's left (`Effect::Listened`) on the saves' thread, and at quit on this one. Where
//! the queue came from is taken when the song starts, since by its end the queue may be
//! another's. Off with "Listening stats".
//!
//! With each save of the session, the song playing is kept as if it were left there
//! (`stats::keep_playing`), so a crash or a power cut loses at most the last ten seconds of
//! it: the next start adds that line (`stats::recover`).
//!
//! Settings › Stats brings the ListenBrainz listens in from here, one task at a time
//! (`stats::import`), saying how it goes (`UiEvent::PastListens`).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use featherplay_core::model::{Track, TrackId, VideoType};
use featherplay_core::player::{LeftBy, Listen};
use featherplay_store::stats::{self, Album, Artist, End, FromKind, PlayRecord, Source};

use featherplay_listenbrainz::{ListenBrainz, ListensPage, MAX_COUNT};
use featherplay_store::{SecretKey, get_secret};

use super::messages::Msg;
use super::room_songs::{Waiting, Word};
use super::{Controller, PastListens, UiEvent};
use crate::stats::import;

pub(super) struct PlayLog {
    dir: PathBuf,
    /// Where the song playing now came from.
    from: Option<Source>,
    /// The song playing as it was last given to keep, so the same isn't written again.
    kept: Option<PlayRecord>,
    /// Bringing the ListenBrainz listens in: set to stop it.
    import: Option<Arc<AtomicBool>>,
    /// The stats were cleared during an import: what it still brought in goes at its end.
    clear_again: bool,
}

impl PlayLog {
    pub(super) fn new(paths: &featherplay_store::Paths) -> PlayLog {
        PlayLog {
            dir: stats::dir(paths),
            from: None,
            kept: None,
            import: None,
            clear_again: false,
        }
    }
}

impl Controller {
    /// `Effect::TrackStarted`: notes where the song came from.
    pub(super) fn play_started(&mut self) {
        let info = self.queue_info();
        let queue = self.player.queue();
        self.play_log.from = match info.playing_from.page {
            Some(page) => Some(super::queue::page_source(&page)),
            None if queue.is_radio() => Some(Source {
                kind: FromKind::Radio,
                id: None,
            }),
            None if queue.current_is_autoplay() => Some(Source {
                kind: FromKind::Autoplay,
                id: None,
            }),
            None => None,
        };
    }

    /// Records `listen`: off this loop, or here (`now`, at quit). A room's song goes by the
    /// catalogue's words, once they're there.
    pub(super) fn listened(&mut self, listen: Listen, now: bool) {
        self.listened_by(self.listener(), listen, now);
    }

    /// `listened`, by the account `who`: another may have signed in since.
    pub(super) fn listened_by(&mut self, who: Option<String>, listen: Listen, now: bool) {
        if !self.keeps_listens() {
            return;
        }
        let r = match self.line(&listen, &who) {
            Word::Say(r) => r,
            Word::Never => return,
            Word::Wait => {
                self.room_songs.wait(Waiting::Listened(listen, who));
                return;
            }
        };
        let dir = self.play_log.dir.clone();
        if now {
            save(&dir, &r);
        } else {
            crate::task::write_in_order(move || save(&dir, &r));
        }
    }

    /// The account that listens now; `None` signed out.
    fn listener(&self) -> Option<String> {
        self.api
            .is_some()
            .then(|| self.settings.identity.clone().unwrap_or_default())
    }

    /// `listen`'s line, or whether a room's song has no name to go by yet, or ever.
    fn line(&self, listen: &Listen, who: &Option<String>) -> Word<PlayRecord> {
        let who = who.clone();
        let play = self.player.play_id(&listen.track);
        let tz = utc_offset();
        if listen.track.video_type != VideoType::Room {
            let from = self.play_log.from.clone();
            return Word::Say(record(listen, &listen.track, play, from, who, tz));
        }
        // Not where the queue came from: another song may play by now.
        match self.room_songs.word(&listen.track) {
            Word::Say(t) => Word::Say(record(listen, t, play, None, who, tz)),
            Word::Never => Word::Never,
            Word::Wait => Word::Wait,
        }
    }

    /// Completed plays and snapshots need the same permission.
    fn keeps_listens(&self) -> bool {
        self.settings.keep_listening_stats && !self.settings.listening_stats_unknown
    }

    /// Keeps the song playing now, as if it were left here, if more of it was heard since.
    pub(super) fn keep_listen(&mut self) {
        if !self.keeps_listens() {
            return;
        }
        let Some(listen) = self.player.listening() else {
            return;
        };
        if let Word::Say(r) = self.line(&listen, &self.listener())
            && self.play_log.kept.as_ref() != Some(&r)
        {
            self.play_log.kept = Some(r.clone());
            let dir = self.play_log.dir.clone();
            crate::task::write_in_order(move || {
                if let Err(e) = stats::keep_playing(&dir, &r) {
                    log!("the song playing not kept: {}", e.kind());
                }
            });
        }
    }

    /// At the start: the song kept by a run that was cut short, before this one keeps any.
    pub(super) fn recover_listen(&mut self) {
        if self.keeps_listens() {
            let dir = self.play_log.dir.clone();
            crate::task::write_in_order(move || match crate::stats::recover(&dir) {
                Ok(true) => log!("the last run's song added to the play record"),
                Ok(false) => {}
                Err(e) => log!("the last run's song not added: {}", e.kind()),
            });
        } else {
            self.stop_recording();
        }
    }

    /// Both a full clear and switching recording off retire unresolved local plays.
    fn forget_listens(&mut self) {
        self.room_songs.forget_listens();
        self.play_log.kept = None;
    }

    /// "Listening stats" is off: nothing is kept of the song playing.
    pub(super) fn stop_recording(&mut self) {
        self.forget_listens();
        if self.settings.listening_stats_unknown {
            return;
        }
        let dir = self.play_log.dir.clone();
        crate::task::write_in_order(move || {
            if let Err(e) = stats::forget_playing(&dir) {
                log!("the song playing not removed: {}", e.kind());
            }
        });
    }
}

impl Controller {
    /// Settings › Stats: bring the ListenBrainz listens in (`go`), or stop.
    pub(super) fn past_listens(&mut self, go: bool) {
        if !go {
            if let Some(stop) = &self.play_log.import {
                stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        if self.play_log.import.is_some() {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.play_log.import = Some(stop.clone());
        let (tx, dir, tz) = (self.tx.clone(), self.play_log.dir.clone(), utc_offset());
        crate::task::spawn_detached(async move {
            let said = |p| {
                let _ = tx.send(Msg::PastListens(p));
            };
            // Off the loop: a Linux keyring may ask to be unlocked first.
            let token = crate::task::blocking(|| get_secret(SecretKey::ListenbrainzToken))
                .await
                .ok()
                .flatten();
            let Some(token) = token else {
                log!("past listens: no ListenBrainz token");
                said(PastListens::Failed);
                return;
            };
            let result = async {
                let lb = ListenBrainz::new(&token).map_err(|e| e.to_string())?;
                let user = lb.validate_token().await.map_err(|e| e.to_string())?;
                let total = lb.listen_count(&user).await.ok();
                said(PastListens::Going(0, total));
                let pages = Lb { lb, user };
                import::bring_in(&pages, &dir, MAX_COUNT, tz, &stop, |n| {
                    said(PastListens::Going(n, total));
                })
                .await
            }
            .await;
            said(match result {
                Ok(n) => {
                    log!("past listens: {n} brought in from ListenBrainz");
                    PastListens::Done(n)
                }
                Err(e) => {
                    log!("past listens: stopped: {e}");
                    PastListens::Failed
                }
            });
        });
    }

    pub(super) fn past_listens_news(&mut self, p: PastListens) {
        if !matches!(p, PastListens::Going(..)) {
            self.play_log.import = None;
            if std::mem::take(&mut self.play_log.clear_again) {
                // Only remove brought-in rows written while the import was stopping; keep
                // local plays heard after Clear stats ran.
                let (tx, dir) = (self.tx.clone(), self.play_log.dir.clone());
                crate::task::write_in_order(move || {
                    let result = crate::stats::remove(&dir, Some(&|r| r.src.is_some()));
                    if let Err(e) = &result {
                        log!("clearing the listening stats failed: {}", e.kind());
                    }
                    let _ = tx.send(Msg::StatsCleared {
                        from_settings: false,
                        ok: result.is_ok(),
                    });
                });
            }
        }
        (self.ui.events)(UiEvent::PastListens(p));
    }

    /// Removes every record, behind the plays still waiting to be written.
    pub(super) fn clear_stats(&mut self, from_settings: bool) {
        self.past_listens(false);
        self.forget_listens();
        self.play_log.clear_again = self.play_log.import.is_some();
        let (tx, dir) = (self.tx.clone(), self.play_log.dir.clone());
        crate::task::write_in_order(move || {
            let result = crate::stats::remove(&dir, None);
            if let Err(e) = &result {
                log!("clearing the listening stats failed: {}", e.kind());
            }
            let _ = tx.send(Msg::StatsCleared {
                from_settings,
                ok: result.is_ok(),
            });
        });
    }
}

/// ListenBrainz's pages of `user`'s listens.
struct Lb {
    lb: ListenBrainz,
    user: String,
}

impl import::Pages for Lb {
    async fn page(&self, max_ts: Option<i64>, count: u32) -> Result<ListensPage, String> {
        self.lb
            .listens(&self.user, max_ts, count)
            .await
            .map_err(|e| e.to_string())
    }
}

fn save(dir: &Path, r: &PlayRecord) {
    if let Err(e) = crate::stats::left(dir, r) {
        log!("play record not saved: {e}");
    }
}

fn whole_seconds(d: Duration) -> u32 {
    d.as_secs_f64().round() as u32
}

/// The line for `l`, a listen of `t`, which played as `play`.
fn record(
    l: &Listen,
    t: &Track,
    play: TrackId,
    from: Option<Source>,
    who: Option<String>,
    tz: i16,
) -> PlayRecord {
    let (heard, song) = (whole_seconds(l.heard), whole_seconds(l.song));
    let start = l
        .started
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    PlayRecord {
        v: stats::VERSION,
        start,
        tz,
        id: t.id.0.clone(),
        play: (play != t.id).then_some(play.0),
        list: t.video_version().map(|v| v.0.clone()),
        title: t.title.clone(),
        artists: t
            .artists
            .iter()
            .map(|a| Artist {
                name: a.name.clone(),
                id: a.id.as_ref().map(|i| i.0.clone()),
            })
            .collect(),
        album: t.album.as_ref().map(|a| Album {
            id: if t.has_album() {
                a.id.0.clone()
            } else {
                // Known by its name only, as the listens brought in have it.
                format!("{}{}", import::NAMED, a.title)
            },
            title: a.title.clone(),
        }),
        duration: t.duration.and_then(|d| u32::try_from(d.as_secs()).ok()),
        kind: t.video_type.into(),
        thumb: t.thumbnail.clone(),
        heard,
        song: (song != heard).then_some(song),
        end: match l.left_by {
            LeftBy::Ended => End::Ended,
            LeftBy::Next => End::Next,
            LeftBy::Previous => End::Previous,
            LeftBy::Picked => End::Picked,
            LeftBy::Stopped => End::Stopped,
            LeftBy::Quit => End::Quit,
        },
        from,
        who,
        src: None,
    }
}

/// The local time's offset from UTC now, in minutes.
fn utc_offset() -> i16 {
    let t = featherplay_platform::system::local_time();
    let local = stats::days_from_civil(t.year.into(), t.month.into(), t.day.into()) * 86_400
        + i64::from(t.hour) * 3600
        + i64::from(t.minute) * 60
        + i64::from(t.second);
    let utc = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    // The two clocks were read a moment apart: to the nearest minute.
    i16::try_from((local - utc + 30).div_euclid(60)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use featherplay_core::model::{LikeStatus, Track};
    use featherplay_core::player::{Effect, Input, Player, StreamInfo};

    use super::*;

    fn track(s: &str) -> Track {
        Track {
            id: TrackId(s.into()),
            title: s.into(),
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

    /// Plays `a` for `secs` seconds of ticks, stalled from `stall` on, then presses Next; the
    /// listens left.
    fn listen_then_next(secs: u64, speed_percent: u16, stall: u64) -> Vec<Listen> {
        let prefs = featherplay_core::player::PlaybackPrefs {
            speed_percent,
            ..super::super::prefs(&featherplay_store::Settings::default())
        };
        let mut p = Player::new(prefs);
        let t0 = UNIX_EPOCH + Duration::from_secs(1_764_000_000);
        let tick = |p: &mut Player, s: u64| {
            p.handle(Input::Tick {
                position: Duration::from_secs(s),
                now: t0 + Duration::from_secs(s),
                music_end: None,
            })
        };
        p.handle(Input::PlayTracks {
            tracks: vec![track("a"), track("b")],
            start: 0,
            radio: false,
        });
        tick(&mut p, 0);
        p.handle(Input::Resolved {
            id: TrackId("a".into()),
            result: Ok(StreamInfo {
                expires_at: t0 + Duration::from_secs(3600),
                duration: Some(Duration::from_secs(200)),
            }),
        });
        let mut effects = p.handle(Input::AudioStarted);
        for s in 1..=secs {
            effects.extend(tick(&mut p, s));
            p.stall(s >= stall);
        }
        effects.extend(p.handle(Input::Next));
        effects
            .into_iter()
            .filter_map(|e| match e {
                Effect::Listened(l) => Some(l),
                _ => None,
            })
            .collect()
    }

    /// A song heard 5 s and skipped is one line, with its seconds heard and how it ended.
    #[test]
    fn a_five_second_listen_writes_one_line() {
        let dir = crate::test_home("plays-five");
        let listens = listen_then_next(5, 100, 99);
        assert_eq!(listens.len(), 1);
        let from = Some(Source {
            kind: FromKind::Album,
            id: Some("MPRE1".into()),
        });
        for l in &listens {
            let id = l.track.id.clone();
            save(&dir, &record(l, &l.track, id, from.clone(), None, 60));
        }
        let rows = stats::load(&dir, 0, i64::MAX);
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert_eq!(
            (r.id.as_str(), r.heard, r.end, r.tz),
            ("a", 5, End::Next, 60)
        );
        assert_eq!(
            (r.start, r.play.as_deref(), r.from.clone()),
            (1_764_000_000, None, from)
        );
    }

    /// The time listened is the person's, what counts as a play the song's, and neither goes
    /// on while the sound stands still.
    #[test]
    fn speed_and_stalls_count_as_they_were_heard() {
        // (seconds, speed, stalled from, heard, a play)
        for (secs, speed, stall, heard, play) in [
            (20, 200, 99, 20, true),
            (40, 50, 99, 40, false),
            (60, 100, 10, 10, false),
        ] {
            let listens = listen_then_next(secs, speed, stall);
            let l = &listens[0];
            let r = record(l, &l.track, TrackId("a".into()), None, None, 0);
            assert_eq!(
                (r.heard, r.is_play()),
                (heard, play),
                "{secs} s at {speed}%"
            );
        }
    }

    /// A room's song counts for the account that heard it, also when the catalogue's answer
    /// comes after another one signed in.
    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn a_listen_that_waited_is_the_accounts_that_heard_it() {
        let home = crate::test_home("plays-account");
        let paths = featherplay_store::Paths::from_home(&home);
        let mut c = crate::controller::tests::offline(paths).await;
        c.api = Some(featherplay_ytm::YtMusic::guest().expect("a client"));
        c.settings.identity = Some("first".into());
        let mut listen = listen_then_next(5, 100, 99).remove(0);
        listen.track.video_type = VideoType::Room;
        c.listened(listen, false);
        c.settings.identity = Some("second".into());
        c.together_filled(TrackId("a".into()), Ok(Some(track("a"))));
        assert!(crate::task::writes_done(Duration::from_secs(5)).await);
        let rows = stats::load(&c.play_log.dir, 0, i64::MAX);
        let who: Vec<_> = rows.iter().map(|r| r.who.as_deref()).collect();
        assert_eq!(who, [Some("first")]);
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn a_late_room_answer_cannot_restore_a_forgotten_listen() {
        use super::super::account::{AccountAction, Change};

        for clear in [true, false] {
            let home = crate::test_home("plays-forgotten");
            let paths = featherplay_store::Paths::from_home(&home);
            let mut c = crate::controller::tests::offline(paths).await;
            let mut listen = listen_then_next(5, 100, 99).remove(0);
            listen.track.video_type = VideoType::Room;
            c.scrobble(listen.track.clone(), listen.started, Default::default());
            c.listened(listen, false);
            if clear {
                c.action(super::super::Action::ClearStats);
                assert!(crate::task::writes_done(Duration::from_secs(5)).await);
                assert!(matches!(
                    c.rx.try_recv(),
                    Ok(Msg::StatsCleared {
                        from_settings: true,
                        ok: true
                    })
                ));
            } else {
                for on in [false, true] {
                    c.account_action(AccountAction::Set(Change::KeepListeningStats(on)));
                }
            }
            assert!(c.room_songs.waits(), "the scrobble still waits");
            c.together_filled(TrackId("a".into()), Ok(Some(track("a"))));
            assert!(crate::task::writes_done(Duration::from_secs(5)).await);
            assert!(!c.room_songs.waits());
            assert!(
                stats::load(&c.play_log.dir, 0, i64::MAX).is_empty(),
                "clear={clear}"
            );
        }
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn unknown_settings_leave_the_last_song_and_record_no_more() {
        use super::super::account::{AccountAction, Change};
        use std::fs;

        for contents in [None, Some("broken = ["), Some("keep_listening_stats = 1")] {
            let home = crate::test_home("plays-unknown");
            let paths = featherplay_store::Paths::from_home(&home);
            let dir = stats::dir(&paths);
            let file = paths.config.join("settings.toml");
            let mut c = crate::controller::tests::offline(paths.clone()).await;
            let listen = listen_then_next(5, 100, 99).remove(0);
            let kept = record(&listen, &track("old"), TrackId("old".into()), None, None, 0);
            stats::keep_playing(&dir, &kept).unwrap();
            if let Some(text) = contents {
                fs::write(file, text).unwrap();
            } else {
                fs::create_dir_all(file).unwrap();
            }
            c.settings = featherplay_store::Settings::load(&paths);
            c.recover_listen();
            c.listened(listen.clone(), true);
            assert!(crate::task::writes_done(Duration::from_secs(5)).await);
            assert!(stats::load(&dir, 0, i64::MAX).is_empty(), "{contents:?}");
            assert_eq!(stats::playing(&dir), Some(kept));
            // Somebody who switches it on has said so: the kept song goes in first.
            c.account_action(AccountAction::Set(Change::KeepListeningStats(true)));
            c.listened(listen, true);
            assert!(crate::task::writes_done(Duration::from_secs(5)).await);
            assert_eq!(stats::load(&dir, 0, i64::MAX).len(), 2, "{contents:?}");
            assert_eq!(stats::playing(&dir), None);
        }
    }

    /// 3 s is no listen: nothing to write.
    #[test]
    fn a_three_second_listen_writes_nothing() {
        assert!(listen_then_next(3, 100, 99).is_empty());
    }

    /// A song playing at a crash is in the stats after the next start, with the account's
    /// mark, once; with "Listening stats" off nothing is kept of it.
    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn a_song_playing_at_a_crash_is_in_the_stats() {
        use super::super::account::{AccountAction, Change};
        use super::super::tests::offline;

        let home = crate::test_home("playing-at-a-crash");
        let paths = featherplay_store::Paths::from_home(&home);
        let dir = stats::dir(&paths);
        let rows = || stats::load(&dir, 0, i64::MAX);
        let written = || crate::task::writes_done(Duration::from_secs(30));
        let play = |c: &mut Controller| {
            let t0 = SystemTime::now();
            c.player.handle(Input::PlayTracks {
                tracks: vec![track("a"), track("b")],
                start: 0,
                radio: false,
            });
            c.player.handle(Input::Resolved {
                id: TrackId("a".into()),
                result: Ok(StreamInfo {
                    expires_at: t0 + Duration::from_secs(3600),
                    duration: Some(Duration::from_secs(200)),
                }),
            });
            c.player.handle(Input::AudioStarted);
            for s in 0..=20 {
                c.player.handle(Input::Tick {
                    position: Duration::from_secs(s),
                    now: t0 + Duration::from_secs(s),
                    music_end: None,
                });
            }
        };

        let mut c = offline(paths.clone()).await;
        play(&mut c);
        c.effect(Effect::PersistSession);
        assert!(written().await);
        assert!(rows().is_empty());
        // The crash: neither Next nor a quit.
        drop(c);

        for _ in 0..2 {
            let mut c = offline(paths.clone()).await;
            c.recover_listen();
            assert!(written().await);
            let rows = rows();
            assert_eq!(rows.len(), 1);
            assert_eq!(
                (rows[0].id.as_str(), rows[0].heard, rows[0].end),
                ("a", 20, End::Quit)
            );
        }

        let mut c = offline(paths.clone()).await;
        play(&mut c);
        c.effect(Effect::PersistSession);
        assert!(written().await);
        // Nothing more heard, as with Up next edited or a seek while paused: it isn't written
        // again.
        stats::forget_playing(&dir).unwrap();
        for _ in 0..50 {
            c.effect(Effect::PersistSession);
        }
        assert!(written().await);
        assert_eq!(stats::playing(&dir), None);
        c.player.handle(Input::Tick {
            position: Duration::from_secs(22),
            now: SystemTime::now() + Duration::from_secs(22),
            music_end: None,
        });
        c.effect(Effect::PersistSession);
        assert!(written().await);
        assert!(stats::playing(&dir).is_some_and(|r| r.heard > 20));
        c.account_action(AccountAction::Set(Change::KeepListeningStats(false)));
        c.effect(Effect::PersistSession);
        assert!(written().await);
        assert_eq!(stats::playing(&dir), None);
        assert_eq!(rows().len(), 1);
    }

    /// Clearing stats during a ListenBrainz import must remove brought-in rows left
    /// behind while stopping, without deleting new plays heard in the meantime.
    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn clearing_stats_during_past_listens_keeps_plays_heard_while_stopping() {
        let home = crate::test_home("plays-clear-import");
        let paths = featherplay_store::Paths::from_home(&home);
        let dir = stats::dir(&paths);
        let mut c = crate::controller::tests::offline(paths).await;
        let stop = Arc::new(AtomicBool::new(false));
        c.play_log.import = Some(stop.clone());
        let imported = PlayRecord {
            v: stats::VERSION,
            start: 1000,
            id: "imported1".into(),
            title: "Imported".into(),
            heard: 200,
            end: End::Ended,
            src: Some(featherplay_store::stats::BROUGHT_IN.into()),
            ..PlayRecord::default()
        };
        crate::stats::save(&dir, std::slice::from_ref(&imported)).unwrap();

        c.action(super::super::Action::ClearStats);
        assert!(stop.load(Ordering::Relaxed));
        assert!(crate::task::writes_done(Duration::from_secs(5)).await);

        // Before the import finishes stopping, a new local play and one late imported row land.
        let listen = listen_then_next(10, 100, 99).remove(0);
        c.listened(listen, true);
        assert!(crate::task::writes_done(Duration::from_secs(5)).await);
        crate::stats::save(&dir, &[imported]).unwrap();

        c.past_listens_news(PastListens::Done(1));
        assert!(crate::task::writes_done(Duration::from_secs(5)).await);

        let rows = stats::load(&dir, 0, i64::MAX);
        assert_eq!(rows.len(), 1, "new local play must survive: {rows:?}");
        assert_eq!(rows[0].id, "a");
        assert!(rows[0].src.is_none());
    }
}
