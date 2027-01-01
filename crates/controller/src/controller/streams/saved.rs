//! The streams outlive a restart (`SAVED_STREAMS`, written when the session is saved and
//! they changed, and at quit): the next session uses one until it nears its expiry, unless
//! a resolve shows another address. The restored track's is buffered at the start, so Play
//! starts it with no resolve. The songs YouTube refuses (`Streams::refuse`) are saved with
//! them, and restored for `REFUSED_KEPT_FOR` after each refusal. Signing out removes the
//! file; the marks stay for the session (they aren't the account's: YouTube refuses those
//! songs to anonymous requests too).

use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use featherplay_core::model::{TrackId, known_length};
use featherplay_core::player::Status;
use featherplay_core::sync::LockExt;
use featherplay_streams::{ResolvedStream, Via};
use serde::{Deserialize, Serialize};

use super::{Controller, FRESH_FOR, KEEP, REFUSED_KEPT, REFUSED_KEPT_FOR, Streams};
use featherplay_store::StreamingQuality;

/// The streams kept for the next session, in the cache dir (`Streams::saved`).
pub(crate) const SAVED_STREAMS: &str = "streams.json";
/// Minimum delay before a periodic write: a crash can lose at most 5 min of cached stream addresses.
const SAVE_EVERY: Duration = Duration::from_secs(5 * 60);

/// Writes `SAVED_STREAMS` one at a time (in the background, and at quit on the controller's
/// thread); an older write that comes after a newer one does nothing. Holds the number of
/// the last one done.
#[derive(Clone, Default)]
pub(crate) struct SavedFile(Arc<Mutex<u64>>);

impl SavedFile {
    /// Writes `text` to `path`, or removes the file for `None`, unless a write numbered
    /// `n` or later was done already.
    pub fn write(&self, path: &Path, n: u64, text: Option<&str>) -> io::Result<()> {
        let mut done = self.0.lock_or_recover();
        if n <= *done {
            return Ok(());
        }
        *done = n;
        match text {
            Some(text) => featherplay_store::write_cache(path, text.as_bytes()),
            None => match std::fs::remove_file(path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                gone => gone,
            },
        }
    }
}

/// `SAVED_STREAMS` as written (`Streams::saved`), borrowing the streams. `restore` reads it
/// key by key, leniently.
#[derive(Serialize)]
struct SavedFileText<'a> {
    anonymous_only: bool,
    quality: StreamingQuality,
    streams: Vec<SavedStream<'a>>,
    refused: Vec<SavedRefusal<'a>>,
}

#[derive(Serialize)]
struct SavedStream<'a> {
    id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    hls: Option<&'a str>,
    url: &'a str,
    mime: &'a str,
    itag: u32,
    kbps: u32,
    length: Option<u64>,
    /// Seconds since 1970, as `at` and `available_at`.
    expires: Option<u64>,
    duration_ms: Option<u64>,
    available_at: Option<u64>,
    title: Option<&'a str>,
    tag: Option<&'a str>,
    loudness_db: Option<f32>,
}

#[derive(Serialize)]
struct SavedRefusal<'a> {
    id: &'a str,
    at: Option<u64>,
    why: &'a str,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct LoadedFile {
    anonymous_only: bool,
    quality: StreamingQuality,
    streams: Vec<LoadedStream>,
    refused: Vec<LoadedRefusal>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct LoadedStream {
    id: Option<String>,
    hls: Option<String>,
    url: Option<String>,
    mime: Option<String>,
    itag: Option<u64>,
    kbps: Option<u64>,
    length: Option<u64>,
    expires: Option<u64>,
    duration_ms: Option<u64>,
    available_at: Option<u64>,
    title: Option<String>,
    tag: Option<String>,
    loudness_db: Option<f64>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct LoadedRefusal {
    id: Option<String>,
    at: Option<u64>,
    why: Option<String>,
}

impl Streams {
    /// Starts the five-minute save deadline on the first unsaved change.
    pub(super) fn mark_changed(&mut self) {
        self.save_due
            .get_or_insert_with(|| tokio::time::Instant::now() + SAVE_EVERY);
    }

    /// When unsaved changes must be written to `SAVED_STREAMS`; `None` while clean.
    pub(crate) fn save_due(&self) -> Option<tokio::time::Instant> {
        self.save_due
    }

    /// Whether a stream came or went since the last call.
    #[cfg(test)]
    pub fn take_changed(&mut self) -> bool {
        self.save_due.take().is_some()
    }

    /// Whether a stream came or went and a write is due at `now` (`immediate` skips the
    /// periodic delay, as for `sweep_streams` and quit).
    pub(crate) fn take_due(&mut self, now: tokio::time::Instant, immediate: bool) -> bool {
        let Some(due) = self.save_due else {
            return false;
        };
        if !immediate && now < due {
            return false;
        }
        self.save_due = None;
        true
    }

    /// The writer of `SAVED_STREAMS` and the number of a new write, for the streams as
    /// they are now.
    pub fn next_write(&mut self) -> (SavedFile, u64) {
        self.writes += 1;
        (self.file.clone(), self.writes)
    }

    /// Signing out removes the file. Anonymous streams may finish their
    /// time in memory without putting old listening choices back on disk.
    pub fn forget_all(&mut self) -> (SavedFile, u64) {
        self.signed_out += 1;
        self.cache
            .retain(|(_, stream)| stream.via != Via::NativeSigned);
        self.unsaved = self.cache.iter().map(|(id, _)| id.clone()).collect();
        self.save_due = None;
        self.next_write()
    }

    /// Whether any stream kept is one to save (`saved`), or a refusal.
    pub fn keeps_any(&self) -> bool {
        self.cache.iter().any(|(id, s)| self.can_save(id, s)) || !self.refused.is_empty()
    }

    fn can_save(&self, id: &TrackId, stream: &ResolvedStream) -> bool {
        stream.via != Via::NativeSigned && !self.unsaved.contains(id) && self.usable(&stream.url)
    }

    /// The streams that stay valid for `FRESH_FOR` from `now`, for `restore` in the next
    /// session (`SAVED_STREAMS`). Not those for another address than this session's, nor
    /// those resolved from before a sign-out (`unsaved`), nor those from a client turned
    /// off (the playing track's, kept to play on).
    pub fn saved(&self, now: SystemTime) -> String {
        let secs = |t: SystemTime| t.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs());
        let ms = |d: Duration| u64::try_from(d.as_millis()).ok();
        let streams = self
            .cache
            .iter()
            .filter(|(id, s)| {
                self.can_save(id, s)
                    && s.expires_at > now + FRESH_FOR
                    && self
                        .address
                        .as_deref()
                        .is_none_or(|ip| address(&s.url) == Some(ip))
            })
            .map(|(id, s)| SavedStream {
                id: &id.0,
                hls: s.hls.as_deref(),
                url: &s.url,
                mime: &s.mime,
                itag: s.itag,
                kbps: s.bitrate_kbps,
                length: s.content_length,
                expires: secs(s.expires_at),
                duration_ms: s.duration.and_then(ms),
                available_at: s.available_at.and_then(secs),
                title: s.video_title.as_deref(),
                tag: s.first_tag.as_deref(),
                loudness_db: s.loudness_db,
            })
            .collect();
        let refused = self
            .refused
            .iter()
            .filter(|(_, at, _)| !expired(*at, now))
            .map(|(id, at, why)| SavedRefusal {
                id: &id.0,
                at: secs(*at),
                why,
            })
            .collect();
        serde_json::to_string(&SavedFileText {
            anonymous_only: true,
            quality: self.quality,
            streams,
            refused,
        })
        .unwrap_or_default()
    }

    /// Keeps the streams `saved` gave in the last session that stay valid for `FRESH_FOR`
    /// from `now`, up to `KEEP`, except dubs (`dubbed`) and those from a client turned off
    /// (`usable`). They answer until a resolve shows
    /// that this session's URLs are for another address (their `ip=`): the network may have
    /// changed since.
    pub fn restore(&mut self, text: &str, now: SystemTime) {
        let Ok(file) = serde_json::from_str::<LoadedFile>(text) else {
            return;
        };
        for s in file
            .streams
            .into_iter()
            .filter(|_| file.quality == self.quality && file.anonymous_only)
        {
            let (Some(id), Some(url), Some(expires_at)) = (
                s.id,
                s.url,
                s.expires.and_then(featherplay_streams::unix_secs),
            ) else {
                continue;
            };
            if expires_at <= now + FRESH_FOR
                || address(&url).is_none()
                || dubbed(&url)
                || !self.usable(&url)
                || self.cache.len() >= KEEP
            {
                continue;
            }
            let stream = ResolvedStream {
                hls: s.hls,
                url,
                mime: s.mime.unwrap_or_default(),
                itag: s.itag.and_then(|i| u32::try_from(i).ok()).unwrap_or(0),
                bitrate_kbps: s.kbps.and_then(|k| u32::try_from(k).ok()).unwrap_or(0),
                content_length: s.length,
                expires_at,
                duration: s
                    .duration_ms
                    .map(Duration::from_millis)
                    .and_then(known_length),
                available_at: s.available_at.and_then(featherplay_streams::unix_secs),
                video_title: s.title,
                first_tag: s.tag,
                loudness_db: s.loudness_db.map(|db| db as f32),
                via: Via::Saved,
            };
            let id = TrackId(id);
            self.cache.retain(|(c, _)| *c != id);
            self.cache.push_back((id.clone(), stream));
            self.restored.push(id);
        }
        for r in file.refused {
            let (Some(id), Some(when)) = (r.id, r.at.and_then(featherplay_streams::unix_secs))
            else {
                continue;
            };
            if expired(when, now) || self.refused.len() >= REFUSED_KEPT {
                continue;
            }
            let id = TrackId(id);
            self.refused.retain(|(r, ..)| *r != id);
            self.refused
                .push_back((id, when, r.why.unwrap_or_default()));
        }
    }

    /// Whether `id`'s stream (or the one just dropped) came from the last session: its
    /// refusal says nothing of this session's URLs, so the resolver isn't told.
    pub fn is_from_last_session(&self, id: &TrackId) -> bool {
        self.restored.contains(id)
    }
}

/// Do not carry refusals across a clock rollback or beyond their lifetime.
fn expired(at: SystemTime, now: SystemTime) -> bool {
    now.duration_since(at)
        .ok()
        .is_none_or(|age| age >= REFUSED_KEPT_FOR)
}

/// The address a stream URL is for (the ip query parameter or playlist path).
pub(super) fn address(url: &str) -> Option<&str> {
    if url.starts_with("https://manifest.googlevideo.com/") {
        return url
            .split_once("/ip/")?
            .1
            .split('/')
            .next()
            .filter(|v| !v.is_empty());
    }
    url.split_once('?')?
        .1
        .split('&')
        .find_map(|kv| kv.strip_prefix("ip="))
}

/// Whether a stream URL plays one of YouTube's dubs: its `xtags` (`acont%3Ddubbed-auto%3A...`)
/// say `acont=dubbed...`. 0.9.2 saved such streams; since 0.10.0 the resolve picks the original
/// voices, so a saved dub isn't restored and the song is resolved again.
fn dubbed(url: &str) -> bool {
    let Some((_, query)) = url.split_once('?') else {
        return false;
    };
    query
        .split('&')
        .filter_map(|kv| kv.strip_prefix("xtags="))
        .any(|x| {
            let x = x
                .to_ascii_lowercase()
                .replace("%3d", "=")
                .replace("%3a", ":");
            x.split(':').any(|t| t.starts_with("acont=dubbed"))
        })
}

impl Controller {
    /// At the start, the restored track, so Play starts it at once: buffered from the last
    /// session's stream when that's here (no resolve, nor its ads' wait), else resolved
    /// ahead and buffered then (`Msg::Resolved`). A saved URL refused anyway is resolved
    /// again (`preload_refused`).
    pub(crate) fn prepare_restored(&mut self) {
        let Some(track) = self.player.queue().current() else {
            return;
        };
        // The performance harness's fixtures play nothing, so nothing is asked of YouTube.
        if track.is_live() || self.fixture_stream.is_some() {
            return;
        }
        // No song-version reply has run yet. Any known counterpart came with
        // the session or the initial radio and is already on the queue entry.
        let id = self.player.play_id(track);
        if *self.player.status() == Status::Paused
            && let Some(s) = self.streams.fresh(&id, SystemTime::now())
        {
            log!("resolve {}: kept from the last session", id.0);
            self.audio
                .preload_track(super::super::source(s), track.video_type);
            return;
        }
        self.hint_play_id(&id);
        self.start_hints();
    }

    /// Writes the streams kept for the next session (`Streams::saved`), coalesced during
    /// steady playback; quit, sign-out and `sweep_streams` write at once.
    pub(crate) fn save_streams_periodic(&mut self) {
        if self.streams.take_due(tokio::time::Instant::now(), false) {
            self.write_saved_streams(false);
        }
    }

    /// Writes the streams kept for the next session (`Streams::saved`) at once: in the
    /// background for `sweep_streams`, synchronously at quit (`at_quit`).
    pub(crate) fn save_streams(&mut self, at_quit: bool) {
        if !self.streams.take_due(tokio::time::Instant::now(), true) && !at_quit {
            return;
        }
        self.write_saved_streams(at_quit);
    }

    fn write_saved_streams(&mut self, at_quit: bool) {
        // None kept (signed out, say): no file.
        let text = self
            .streams
            .keeps_any()
            .then(|| self.streams.saved(SystemTime::now()));
        let (file, n) = self.streams.next_write();
        let path = self.paths.cache.join(SAVED_STREAMS);
        let write = move || {
            if let Err(e) = file.write(&path, n, text.as_deref()) {
                log!("saving the streams failed: {e}");
            }
        };
        if at_quit {
            write();
        } else {
            crate::task::blocking_detached(&tokio::runtime::Handle::current(), write);
        }
    }

    /// Signing out removes the shared file even if a save was already in flight.
    pub(crate) fn forget_saved_streams(&mut self) {
        let (file, n) = self.streams.forget_all();
        let path = self.paths.cache.join(SAVED_STREAMS);
        crate::task::blocking_detached(&tokio::runtime::Handle::current(), move || {
            if let Err(e) = file.write(&path, n, None) {
                log!("removing the saved streams failed: {e}");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::Want;
    use super::super::tests::{HOURS, id, stream};
    use super::*;

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn a_restored_video_prepares_only_its_preferred_song() {
        use crate::controller::tests::{offline, track};
        use featherplay_core::model::VideoType;
        use featherplay_core::player::Input;

        let home = crate::test_home("restore-song-version");
        let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
        let mut video = track("video");
        video.video_type = VideoType::MusicVideo;
        video.counterpart = Some(Box::new(track("song")));
        let mut saved = c.player.session();
        saved.queue = vec![video].into();
        c.player.handle(Input::Restore(saved));
        c.prepare_restored();
        assert!(c.streams.resolve_of(&id("song")).is_some());
        assert!(c.streams.resolve_of(&id("video")).is_none());
    }

    fn from(ip: &str, expires_in: Duration) -> ResolvedStream {
        ResolvedStream {
            url: format!("https://example.invalid/videoplayback?expire=1&ip={ip}&c=X"),
            video_title: Some("Title".into()),
            duration: Some(Duration::from_secs(200)),
            ..stream(expires_in)
        }
    }

    /// A stream kept from the last session may have no start in memory: a rest on its row
    /// fetches it, as for a stream resolved while on screen.
    #[test]
    fn a_stream_from_the_last_session_has_its_start_fetched_when_its_row_is_rested_on() {
        let now = SystemTime::now();
        let mut before = Streams::default();
        before.done(&id("a"), Some(&from("1.2.3.4", HOURS)), &[]);
        let mut s = Streams::default();
        s.restore(&before.saved(now), now);
        assert!(s.head_wanted(&id("a"), now).is_some());
        assert!(s.head_wanted(&id("b"), now).is_none(), "none here");
    }

    /// The streams of the last session answer at once after a restart, before any resolve
    /// of this one: the restored track is the first song asked for, and a resolve of it
    /// waits out its ads again (5-6 s).
    #[test]
    fn saved_streams_answer_at_once_after_a_restart() {
        let now = SystemTime::now();
        let mut before = Streams::default();
        before.done(&id("a"), Some(&from("1.2.3.4", HOURS)), &[]);
        before.done(&id("old"), Some(&from("1.2.3.4", FRESH_FOR / 2)), &[]);
        let endless = ResolvedStream {
            duration: Some(Duration::from_millis(u64::MAX)),
            ..from("1.2.3.4", HOURS)
        };
        before.done(&id("endless"), Some(&endless), &[]);
        let mut s = Streams::default();
        s.restore(&before.saved(now), now);
        for quality in [StreamingQuality::Premium, StreamingQuality::Standard] {
            let mut other = Streams {
                quality,
                ..Streams::default()
            };
            other.restore(&before.saved(now), now);
            assert!(other.fresh(&id("a"), now).is_none());
            other.done(&id("a"), Some(&from("1.2.3.4", HOURS)), &[]);
            let mut high = Streams::default();
            high.restore(&other.saved(now), now);
            assert!(high.get(&id("a")).is_none());
        }
        let parts = |x: &ResolvedStream| (x.url.clone(), x.video_title.clone(), x.duration);
        assert_eq!(
            s.fresh(&id("a"), now).map(parts),
            before.get(&id("a")).map(parts)
        );
        let endless = s.fresh(&id("endless"), now).expect("kept");
        assert_eq!(endless.duration, None, "no song's length");
        s.done(&id("b"), Some(&from("1.2.3.4", HOURS)), &[]);
        assert!(s.fresh(&id("a"), now).is_some(), "the same address");
        assert!(
            s.get(&id("old")).is_none(),
            "one about to expire isn't kept"
        );
    }

    #[test]
    fn signed_files_never_go_to_disk_or_return_from_older_builds() {
        let now = SystemTime::now();
        let expires = (now + HOURS).duration_since(UNIX_EPOCH).unwrap().as_secs();
        for itag in [251, 774, 141] {
            let mut s = Streams::default();
            let mut signed = from("1.2.3.4", HOURS);
            signed.via = Via::NativeSigned;
            signed.itag = itag;
            signed.url = format!("https://example.invalid/file?ip=1.2.3.4&c=WEB_REMIX&itag={itag}");
            s.done(&id("song"), Some(&signed), &[]);
            let saved = s.saved(now);
            let old = serde_json::json!({"streams": [
                {"id": "song", "url": signed.url, "itag": itag, "expires": expires}
            ]});
            let mut after = Streams::default();
            after.restore(&old.to_string(), now);
            assert_eq!(
                (
                    saved.contains(&signed.url),
                    s.keeps_any(),
                    after.fresh(&id("song"), now).is_some()
                ),
                (false, false, false)
            );
        }
    }

    /// The saved file is written again only when the kept streams changed.
    #[test]
    fn the_kept_streams_count_as_changed_when_one_comes_or_goes() {
        let mut s = Streams::default();
        assert!(!s.take_changed());
        s.done(&id("a"), Some(&stream(HOURS)), &[]);
        assert!(s.take_changed());
        assert!(!s.take_changed(), "taken");
        s.done(&id("b"), None, &[]);
        assert!(!s.take_changed(), "a failed resolve keeps nothing");
        s.forget_url(&stream(HOURS).url);
        assert!(s.take_changed());
    }

    /// Periodic writes coalesce changes for `SAVE_EVERY`, then fire; a pending change is
    /// still flushed immediately at quit (or on an immediate write such as `sweep_streams`).
    #[test]
    fn periodic_writes_wait_until_due_and_quit_flushes_what_is_pending() {
        let dir = crate::test_home("saved-streams-periodic");
        let path = dir.join(SAVED_STREAMS);
        let wall = SystemTime::now();
        let mut s = Streams::default();

        assert!(s.save_due().is_none(), "clean cache has no deadline");
        s.done(&id("a"), Some(&from("1.2.3.4", HOURS)), &[]);
        let due = s.save_due().expect("first change sets deadline");
        assert!(
            !s.take_due(due - Duration::from_secs(1), false),
            "still inside window"
        );
        assert!(s.take_due(due, false), "periodic write fires once due");
        assert!(s.save_due().is_none(), "deadline cleared once taken");
        let (file, n) = s.next_write();
        file.write(&path, n, Some(&s.saved(wall))).unwrap();
        assert!(
            !s.take_due(due + Duration::from_secs(10), false),
            "nothing new changed"
        );

        let mut restored = Streams::default();
        restored.restore(&std::fs::read_to_string(&path).unwrap(), wall);
        assert!(restored.get(&id("a")).is_some());

        // A later resolve sits pending until quit flushes it immediately.
        s.done(&id("b"), Some(&from("1.2.3.4", HOURS)), &[]);
        let due2 = s.save_due().expect("second change sets deadline");
        assert!(
            !s.take_due(due2 - Duration::from_secs(1), false),
            "deferred during steady playback"
        );
        assert!(
            s.take_due(due2 - Duration::from_secs(1), true),
            "quit flushes pending stream immediately"
        );
        let (file, n) = s.next_write();
        file.write(&path, n, Some(&s.saved(wall))).unwrap();

        let mut after_quit = Streams::default();
        after_quit.restore(&std::fs::read_to_string(&path).unwrap(), wall);
        assert!(after_quit.get(&id("a")).is_some());
        assert!(after_quit.get(&id("b")).is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Signing out drops the file; a write that was on its way
    /// doesn't bring the file back.
    #[test]
    fn signing_out_removes_the_saved_streams() {
        let dir = crate::test_home("saved-streams");
        let path = dir.join(SAVED_STREAMS);
        let mut s = Streams::default();
        let signed = ResolvedStream {
            via: Via::NativeSigned,
            ..stream(HOURS)
        };
        s.done(&id("a"), Some(&signed), &[]);
        s.done(&id("ordinary"), Some(&stream(HOURS)), &[]);
        let (file, older) = s.next_write();
        let text = s.saved(SystemTime::now());
        file.write(&path, older, Some(&text)).unwrap();
        let (file, signed_out) = s.forget_all();
        file.write(&path, signed_out, None).unwrap();
        file.write(&path, older, Some(&text)).unwrap();
        assert!(!path.exists());
        assert!(s.get(&id("a")).is_none());
        assert!(s.fresh(&id("ordinary"), SystemTime::now()).is_some());
        assert!(!s.keeps_any());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A resolve started before the sign-out that answers after it plays, but isn't saved,
    /// so the removed file doesn't come back with it; one started after it is.
    #[test]
    fn a_resolve_from_before_the_sign_out_is_not_saved() {
        let now = SystemTime::now();
        let url = |n: &str| format!("https://rr1.example.invalid/videoplayback?ip=1.2.3.4&n={n}");
        let at = |n: &str| ResolvedStream {
            url: url(n),
            ..stream(HOURS)
        };
        let mut s = Streams::default();
        assert_eq!(s.want(&id("before"), now), Want::Start);
        let old = s.resolve_of(&id("before")).unwrap();
        let _ = s.forget_all();
        let mut signed = at("before");
        signed.via = Via::NativeSigned;
        assert!(s.stale_answer(&id("before"), old, &Ok(signed)));
        s.done(&id("before"), Some(&at("before")), &[]);
        assert!(s.get(&id("before")).is_some(), "it plays");
        assert!(!s.take_changed(), "nothing to save");
        assert!(!s.keeps_any());

        assert_eq!(s.want(&id("after"), now), Want::Start);
        s.done(&id("after"), Some(&at("after")), &[]);
        assert!(s.take_changed());
        let saved = s.saved(now);
        assert!(saved.contains(&url("after")), "{saved}");
        assert!(!saved.contains(&url("before")), "{saved}");
    }

    /// The songs YouTube refused come back after a restart, without a stream kept, for
    /// `REFUSED_KEPT_FOR` after each refusal.
    #[test]
    fn refusals_are_saved_for_a_few_hours() {
        let now = SystemTime::now();
        let why = "UNPLAYABLE: This video is not available";
        let mut before = Streams::default();
        assert!(before.refuse(&id("new"), now, why));
        assert!(!before.refuse(&id("new"), now, why), "marked already");
        before.refuse(&id("old"), now - REFUSED_KEPT_FOR, why);
        assert!(before.take_changed() && before.keeps_any());
        let mut s = Streams::default();
        s.restore(&before.saved(now), now);
        assert_eq!(s.refused(), [id("new")]);
        assert_eq!(
            s.known_unavailable(&id("new"), std::time::Instant::now()),
            Some(why)
        );
        // Later the same day, the restored mark keeps its own time.
        let mut later = Streams::default();
        later.restore(&s.saved(now), now + REFUSED_KEPT_FOR / 2);
        assert_eq!(later.refused(), [id("new")]);
        let mut next_day = Streams::default();
        next_day.restore(&s.saved(now), now + REFUSED_KEPT_FOR);
        assert!(next_day.refused().is_empty());
    }

    #[test]
    fn a_saved_stream_keeps_its_loudness_and_hls_backup() {
        let now = SystemTime::now();
        let mut before = Streams::default();
        let loud = ResolvedStream {
            hls: Some("https://manifest.googlevideo.com/api/manifest/hls_playlist/".into()),
            loudness_db: Some(7.17),
            ..from("1.2.3.4", HOURS)
        };
        before.done(&id("loud"), Some(&loud), &[]);
        before.done(&id("ytdlp"), Some(&from("1.2.3.4", HOURS)), &[]);
        let mut s = Streams::default();
        s.restore(&before.saved(now), now);
        let db = |t: &str| s.get(&id(t)).map(|x| x.loudness_db);
        assert_eq!((db("loud"), db("ytdlp")), (Some(Some(7.17)), Some(None)));
        assert_eq!(s.get(&id("loud")).unwrap().hls, loud.hls);
        assert_eq!(s.get(&id("ytdlp")).unwrap().hls, None);

        let mut only = loud.clone();
        only.hls = Some(
            "https://manifest.googlevideo.com/api/manifest/hls_playlist/ip/1.2.3.4/id/song".into(),
        );
        assert!(only.use_hls());
        before.done(&id("only"), Some(&only), &[]);
        s.restore(&before.saved(now), now);
        assert_eq!(s.get(&id("only")).unwrap().url, only.url);
    }

    /// A dub saved by 0.9.2 isn't restored, so the song is resolved again for its original
    /// voices; the original and a stream without tracks are restored as before.
    #[test]
    fn a_saved_dub_is_not_restored() {
        let now = SystemTime::now();
        let at = |xtags: &str| ResolvedStream {
            url: format!("https://rr1.example.invalid/videoplayback?ip=1.2.3.4&xtags={xtags}"),
            ..stream(HOURS)
        };
        let mut before = Streams::default();
        before.done(
            &id("dub"),
            Some(&at("acont%3Ddubbed-auto%3Alang%3Dbn")),
            &[],
        );
        before.done(
            &id("original"),
            Some(&at("acont%3Doriginal%3Alang%3Den-US")),
            &[],
        );
        before.done(&id("plain"), Some(&from("1.2.3.4", HOURS)), &[]);
        let mut s = Streams::default();
        s.restore(&before.saved(now), now);
        assert!(s.get(&id("dub")).is_none());
        assert!(s.get(&id("original")).is_some());
        assert!(s.get(&id("plain")).is_some());
    }

    /// A saved file with times past what the clock can hold (written by hand, or damaged)
    /// is read without a panic: such a stream isn't kept, and such a gate is left out.
    #[test]
    fn a_saved_time_too_far_ahead_is_read_without_a_panic() {
        let now = SystemTime::now();
        let url = "https://rr1.example.invalid/videoplayback?ip=1.2.3.4";
        let soon = (now + HOURS).duration_since(UNIX_EPOCH).unwrap().as_secs();
        let text = serde_json::json!({ "anonymous_only": true, "streams": [
            { "id": "far", "url": url, "expires": u64::MAX },
            { "id": "gate", "url": url, "expires": soon, "available_at": u64::MAX },
        ] })
        .to_string();
        let mut s = Streams::default();
        s.restore(&text, now);
        assert!(s.get(&id("far")).is_none());
        assert_eq!(s.get(&id("gate")).map(|x| x.available_at), Some(None));

        // A bad clock must not lock a song out until a future date.
        let mut future = Streams::default();
        future.refuse(&id("later"), now + HOURS, "unavailable");
        s.restore(&future.saved(now + HOURS), now);
        assert!(s.refused().is_empty());
    }

    /// The file isn't forced to the disk: one a power cut left cut short, zeroed or empty
    /// keeps nothing.
    #[test]
    fn a_damaged_file_keeps_no_streams() {
        let now = SystemTime::now();
        let mut before = Streams::default();
        before.done(&id("a"), Some(&from("1.2.3.4", HOURS)), &[]);
        let whole = before.saved(now);
        let zeroed = "\0".repeat(whole.len());
        for damaged in [
            &whole[..whole.len() / 2],
            &whole[..whole.len() - 1],
            &zeroed,
            "",
        ] {
            let mut s = Streams::default();
            s.restore(damaged, now);
            assert!(!s.keeps_any(), "{damaged:?}");
        }
    }

    /// Once a resolve shows another address, the last session's streams no longer answer,
    /// nor are they saved again for the next one.
    #[test]
    fn saved_streams_from_another_address_are_not_used() {
        let now = SystemTime::now();
        let mut before = Streams::default();
        before.done(&id("a"), Some(&from("1.2.3.4", HOURS)), &[]);
        let mut s = Streams::default();
        s.restore(&before.saved(now), now);
        s.done(&id("b"), Some(&from("5.6.7.8", HOURS)), &[]);
        assert!(s.fresh(&id("a"), now).is_none());
        assert_eq!(s.want(&id("a"), now), Want::Start);
        let mut next = Streams::default();
        next.restore(&s.saved(now), now);
        assert!(next.get(&id("a")).is_none(), "not saved again");
        assert!(next.get(&id("b")).is_some());
    }

    #[cfg(feature = "test-support")]
    #[tokio::test(start_paused = true)]
    async fn resolved_addresses_reach_saved_cache_within_five_minutes_while_idle() {
        use crate::controller::{Action, Msg, ResolveFuture, TestResolver, UiLink};
        use featherplay_store::Settings;
        use tokio::sync::mpsc;

        struct Offline;
        impl TestResolver for Offline {
            fn resolve(&self, _: &TrackId) -> ResolveFuture<'_> {
                Box::pin(std::future::pending())
            }
            fn refused(&self, _: &TrackId, _: &str, _: u64) {}
            fn usable(&self, _: &str) -> bool {
                true
            }
            fn health_epoch(&self) -> u64 {
                0
            }
        }

        let home = crate::test_home("saved-streams-idle-wake");
        let paths = featherplay_store::Paths::from_home(&home);
        let saved_path = paths.cache.join(SAVED_STREAMS);
        let (cmd_tx, commands) = mpsc::unbounded_channel();
        let (act_tx, actions) = mpsc::unbounded_channel();
        let ui = UiLink {
            commands,
            controls: cmd_tx.downgrade(),
            actions,
            events: Box::new(|_| {}),
            catalog: crate::catalog::Catalog::new(tokio::runtime::Handle::current()).unwrap(),
        };
        let settings = Settings {
            scrobbling: false,
            autoplay: false,
            ..Settings::default()
        };
        let c = Controller::start_with_test_resolver(paths, ui, settings, Arc::new(Offline))
            .await
            .unwrap();
        let msg_tx = c.tx.clone();

        let local = tokio::task::LocalSet::new();
        local
            .run_until(async move {
                let task = tokio::task::spawn_local(async move { c.run().await });
                for _ in 0..8 {
                    tokio::task::yield_now().await;
                }
                assert!(!saved_path.exists(), "clean idle controller writes nothing");

                // Deliver a real resolved address while nothing plays.
                msg_tx
                    .send(Msg::Resolved(id("idle-a"), 0, Ok(from("1.2.3.4", HOURS))))
                    .unwrap();
                for _ in 0..8 {
                    tokio::task::yield_now().await;
                }
                assert!(
                    !saved_path.exists(),
                    "coalesced before the five-minute deadline"
                );

                // Just before five minutes, still coalesced.
                tokio::time::advance(SAVE_EVERY - Duration::from_secs(1)).await;
                for _ in 0..8 {
                    tokio::task::yield_now().await;
                }
                assert!(!saved_path.exists(), "must not flush early");

                // Crossing the five-minute deadline wakes the controller once and writes the file.
                tokio::time::advance(Duration::from_secs(1)).await;
                let mut written = false;
                for _ in 0..200 {
                    if saved_path.exists() {
                        written = true;
                        break;
                    }
                    tokio::task::yield_now().await;
                    std::thread::sleep(Duration::from_millis(5));
                }
                assert!(
                    written,
                    "idle controller must save newly resolved addresses within 5 minutes"
                );
                let text = std::fs::read_to_string(&saved_path).unwrap();
                let mut restored = Streams::default();
                restored.restore(&text, SystemTime::now());
                assert!(restored.get(&id("idle-a")).is_some());

                // Clean again: removing the file and advancing 10 more minutes must not rewrite it.
                std::fs::remove_file(&saved_path).unwrap();
                tokio::time::advance(SAVE_EVERY * 2).await;
                for _ in 0..16 {
                    tokio::task::yield_now().await;
                }
                assert!(
                    !saved_path.exists(),
                    "no regular timer should wake or rewrite while clean"
                );

                tokio::time::resume();
                let _ = act_tx.send(Action::Quit);
                task.await.unwrap();
            })
            .await;
        drop(cmd_tx);
        let _ = std::fs::remove_dir_all(&home);
    }
}
