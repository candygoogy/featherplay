//! Song versions of the music videos that come without one. Only the radio's watch playlist
//! names a video's song (its counterpart); Home, search, artist pages and playlists give
//! the video alone, so "Prefer song versions" had nothing to play for them.
//!
//! A video's own watch playlist (the radio seeded on it: the request a click on it makes
//! anyway, for what plays after it) names its song as its first entry's counterpart. It's
//! asked ahead when a music video shows on screen (`prepare`), when its card or row is
//! hovered (`Prefetch`), and for the queue's tracks ahead, without resolving the video's
//! own stream meanwhile. If a click still arrives before the answer, the video's resolve
//! waits on the lookup so the song version (often explicit where the official music video
//! is a clean radio edit) plays from the start, falling back to the video when it has none.
//! The radio a click starts after a lookup reuses its watch playlist, so the click asks
//! nothing more; one that starts while the lookup is on its way (a cold click) waits for it.
//!
//! Each video is asked at most once a session (a failure counts as "none"), `LOOKUPS` at a
//! time for background lookups; nothing retries.

use std::collections::VecDeque;
use std::time::{Duration, Instant, SystemTime};

use featherplay_core::model::{Track, TrackId, VideoType};
use featherplay_core::player::{Input, Player};
use featherplay_core::radio::RadioPage;
use featherplay_ytm::ApiError;

use super::streams::Streams;
use super::{Controller, Msg};

/// Videos whose answer is kept, oldest dropped first.
const KNOWN: usize = 256;
/// Lookups on their way at once; more wait for a later hover or song.
const LOOKUPS: usize = 2;
/// The lookups' watch playlists kept for the radio of a click.
const RADIOS: usize = 4;
/// How long a lookup's watch playlist stands in for the radio a click asks for.
const RADIO_FRESH: Duration = Duration::from_secs(120);

#[derive(Default)]
pub(super) struct SongVersions {
    /// Watch playlists can finish after a different account took over the queue.
    pub(super) rating_epoch: u64,
    /// Each video asked about, with its song version or `None` (it has none, or the lookup
    /// failed). Oldest first.
    known: VecDeque<(TrackId, Option<Track>)>,
    /// The videos being looked up.
    running: Vec<TrackId>,
    /// The lookups' watch playlists: (video, when, tracks). Oldest first.
    radios: VecDeque<(TrackId, Instant, RadioPage)>,
    /// Two successive queues can ask for the same last song. Only the newest
    /// request may answer, even when the older one failed.
    pub(super) continuation: u64,
    /// The current continuation may be waiting for a video's watch playlist.
    waiting: Option<TrackId>,
}

impl SongVersions {
    pub(super) fn clear_ratings(&mut self) {
        self.rating_epoch += 1;
        self.radios.clear();
        for (_, song) in &mut self.known {
            if let Some(song) = song {
                song.clear_account_data();
            }
        }
    }

    /// A pending play or continuation still needs its answer after a switch.
    pub(super) fn check_ratings(&self, epoch: u64, tracks: &mut [Track]) {
        if epoch != self.rating_epoch {
            for track in tracks {
                track.clear_account_data();
            }
        }
    }

    fn known(&self, video: &TrackId) -> Option<&Option<Track>> {
        self.known.iter().find(|(v, _)| v == video).map(|(_, s)| s)
    }

    pub fn is_known(&self, video: &TrackId) -> bool {
        self.known(video).is_some()
    }

    pub fn is_running(&self, video: &TrackId) -> bool {
        self.running.contains(video)
    }

    /// A queue or restored-track hint can finish before the video's song lookup.
    /// Cache its answer without starting the video while the song can still win.
    pub(super) fn defers_stream(&self, player: &Player, video: &TrackId) -> bool {
        self.is_running(video) && player.can_switch_current(video)
    }

    fn remember(&mut self, video: TrackId, song: Option<Track>) {
        self.known.retain(|(v, _)| *v != video);
        self.known.push_back((video, song));
        if self.known.len() > KNOWN {
            self.known.pop_front();
        }
    }

    /// Gives a music video that came without its song version the one found for it.
    pub fn fill(&self, t: &mut Track) {
        if t.video_type == VideoType::MusicVideo
            && t.counterpart.is_none()
            && let Some(Some(song)) = self.known(&t.id)
        {
            t.counterpart = Some(Box::new(song.clone()));
        }
    }

    /// Whether looking `t` up could find something: a music video without a song version
    /// that's neither known nor on its way, with a lookup slot free.
    pub fn wants(&self, t: &Track) -> bool {
        t.video_type == VideoType::MusicVideo
            && t.counterpart.is_none()
            && self.known(&t.id).is_none()
            && !self.running.contains(&t.id)
            && self.running.len() < LOOKUPS
    }

    pub fn started(&mut self, video: &TrackId) {
        self.running.push(video.clone());
    }

    /// Supersede both a radio request and a continuation held for a lookup.
    pub(super) fn begin_continuation(&mut self) -> u64 {
        self.waiting = None;
        self.continuation += 1;
        self.continuation
    }

    /// Holds the radio continuation after `last` for the lookup of that video, if one is on
    /// its way: its watch playlist is the same request. False when none is.
    pub fn wait_for(&mut self, last: &TrackId) -> bool {
        if !self.running.contains(last) {
            return false;
        }
        self.waiting = Some(last.clone());
        true
    }

    /// The continuation held for the lookup of `video` (`wait_for`), handed back once.
    pub fn continuation_after(&mut self, video: &TrackId) -> Option<TrackId> {
        self.waiting.take_if(|last| last == video)
    }

    /// Drops cached "no song version" entries while keeping discovered song versions. Called
    /// when signing in so missing counterparts from a guest or previous session don't stick.
    pub fn clear_missing(&mut self) {
        self.known.retain(|(_, song)| song.is_some());
    }

    /// What a watch playlist says: each music video in it has the song version it names,
    /// or none (unless one was found before).
    pub fn learn(&mut self, tracks: &[Track]) {
        for t in tracks
            .iter()
            .filter(|t| t.video_type == VideoType::MusicVideo)
        {
            let song = t.song_version().cloned();
            if song.is_some() || self.known(&t.id).is_none() {
                self.remember(t.id.clone(), song);
            }
        }
    }

    /// The lookup of `video` ended with its watch playlist, or `None` on failure. Returns
    /// the song version it found.
    pub fn done(
        &mut self,
        video: &TrackId,
        answer: Option<RadioPage>,
        now: Instant,
    ) -> Option<Track> {
        self.running.retain(|v| v != video);
        match answer {
            Some(tracks) => {
                self.learn(&tracks.tracks);
                if self.known(video).is_none() {
                    // Not in its own watch playlist (or not a music video there).
                    self.remember(video.clone(), None);
                }
                self.radios.push_back((video.clone(), now, tracks));
                if self.radios.len() > RADIOS {
                    self.radios.pop_front();
                }
            }
            None => self.remember(video.clone(), None),
        }
        self.known(video).cloned().flatten()
    }

    /// Drops cached watch playlists older than `RADIO_FRESH` so they don't linger in RAM
    /// while idle.
    pub fn prune_expired(&mut self, now: Instant) {
        self.radios
            .retain(|(_, at, _)| now.duration_since(*at) < RADIO_FRESH);
    }

    /// A lookup's watch playlist that is the radio of `seed`, a video looked up lately or
    /// the song playing in its place.
    pub fn radio(&self, seed: &TrackId, now: Instant) -> Option<RadioPage> {
        self.radios
            .iter()
            .rev()
            .filter(|(_, at, _)| now.duration_since(*at) < RADIO_FRESH)
            .find(|(video, _, _)| {
                video == seed || matches!(self.known(video), Some(Some(song)) if song.id == *seed)
            })
            .map(|(_, _, tracks)| tracks.clone())
    }
}

/// `input` with the song versions found for the music videos it brings (`fill`).
pub(super) fn with_song_versions(mut input: Input, known: &SongVersions) -> Input {
    let tracks: &mut [Track] = match &mut input {
        Input::PlayTracks { tracks, .. }
        | Input::PlayNextAll { tracks, .. }
        | Input::Enqueue(tracks)
        | Input::Insert { tracks, .. }
        | Input::FollowUpcoming(tracks)
        | Input::ExtendList { tracks, .. }
        | Input::ContinuationLoaded(_, tracks) => tracks,
        Input::PlayRadio(page, _) | Input::RadioLoaded(_, page) | Input::TuneRadio(_, page) => {
            &mut page.tracks
        }
        Input::PlayNext(t) | Input::Replay(t) => std::slice::from_mut(t),
        _ => return input,
    };
    for t in tracks.iter_mut() {
        known.fill(t);
    }
    input
}

impl Controller {
    /// Whether the catalogue can return song-version counterparts: signed in (or fixtures).
    /// Signed-out watch playlists omit counterparts, so learning or looking up as a guest
    /// would cache false "none"s across a later sign-in.
    fn catalog_has_counterparts(&self) -> bool {
        self.ui.catalog.live_or_fixtures()
    }

    /// Whether song-version lookups can return a counterpart: "Prefer song versions" is on
    /// and the catalogue is signed in (or fixtures).
    fn can_look_up_song_versions(&self) -> bool {
        self.settings.prefer_song_versions && self.catalog_has_counterparts()
    }

    /// Learns counterparts from a watch playlist (radio or continuation) only while signed in
    /// (or fixtures), so guest answers never cache missing counterparts across a sign-in.
    pub(super) fn learn_song_versions(&mut self, tracks: &[Track]) {
        if self.catalog_has_counterparts() {
            self.song_versions.learn(tracks);
        }
    }

    /// Whether `t` is a music video whose song version is still unknown and worth waiting
    /// on before resolving the video's own stream.
    pub(super) fn waiting_for_song_version(&self, t: &Track) -> bool {
        self.settings.prefer_song_versions
            && t.video_type == VideoType::MusicVideo
            && t.counterpart.is_none()
            && self.catalog_has_counterparts()
            && !self.song_versions.is_known(&t.id)
    }

    /// Looks up the song version of a visible, hovered or upcoming music video, when nobody
    /// knows it yet (see the module docs).
    pub(super) fn look_up_song_version(&mut self, t: &Track) {
        if !self.can_look_up_song_versions() || !self.song_versions.wants(t) {
            return;
        }
        self.spawn_song_version_lookup(&t.id, "looking it up");
    }

    /// Urgent lookup for a music video the player is waiting to start right now (bypasses
    /// the background `LOOKUPS` cap). Returns `true` when a lookup is in flight and the
    /// video's stream resolve should wait for it.
    pub(super) fn look_up_song_version_urgent(&mut self, t: &Track) -> bool {
        if !self.waiting_for_song_version(t) {
            return false;
        }
        if !self.song_versions.is_running(&t.id) {
            self.spawn_song_version_lookup(&t.id, "looking it up before play");
        }
        true
    }

    fn spawn_song_version_lookup(&mut self, id: &TrackId, why: &str) {
        log!("song version of {}: {why}", id.0);
        self.song_versions.started(id);
        let source = self.ui.catalog.source();
        let epoch = self.song_versions.rating_epoch;
        let (id, tx) = (id.clone(), self.tx.clone());
        crate::task::spawn_detached(async move {
            let result = source.radio_page(&id).await;
            let _ = tx.send(Msg::SongVersion(id, epoch, result));
        });
    }

    /// The queue's tracks ahead get their song versions looked up, as their streams are
    /// resolved ahead.
    pub(super) fn look_up_ahead(&mut self, n: usize) {
        let ahead: Vec<Track> = self
            .player
            .queue()
            .upcoming()
            .iter()
            .take(n)
            .filter(|t| self.song_versions.wants(t))
            .cloned()
            .collect();
        for t in &ahead {
            self.look_up_song_version(t);
        }
    }

    pub(super) fn song_version_found(
        &mut self,
        video: TrackId,
        result: Result<RadioPage, ApiError>,
    ) {
        let answer = match result {
            Ok(tracks) => Some(tracks),
            Err(e) => {
                log!("song version of {}: the lookup failed: {e}", video.0);
                None
            }
        };
        let song = self.song_versions.done(&video, answer, Instant::now());
        let held = self.song_versions.continuation_after(&video);
        self.play_song_version(video, song);
        // The radio continuation held for this lookup: its watch playlist, or asked now that
        // the lookup failed.
        if let Some(input) = held.and_then(|last| self.fetch_continuation(last)) {
            self.input(input);
        }
    }

    /// The song version a lookup of `video` found, or none, played in its place.
    fn play_song_version(&mut self, video: TrackId, song: Option<Track>) {
        let Some(mut song) = song else {
            log!("song version of {}: none", video.0);
            self.resume_deferred_video(video);
            return;
        };
        log!("song version of {}: {}", video.0, song.id.0);
        if !self.settings.prefer_song_versions {
            self.resume_deferred_video(video);
            return;
        }
        let id = song.id.clone();
        // A song rated this session keeps its rating (a dislike is passed over).
        if let Some(like) = self.likes.get(&id) {
            song.like = *like;
        }
        // Current (if still resolving) and upcoming entries play the song now.
        self.input(Input::SongVersion {
            video: video.clone(),
            song,
        });
        // A current video that couldn't switch (seeked during the lookup) still waits on the
        // resolve deferred for the lookup: it plays as the video.
        self.resume_deferred_video(video);
        // And a click on the card or row that asked plays it: its stream ahead too.
        self.streams.hint(&id, SystemTime::now());
        self.start_hints();
    }

    /// If `Controller::resolve` deferred resolving `video` while waiting for its song
    /// version lookup and no song version is taking its place, resolve `video` now, even if
    /// the user paused during the lookup, so resuming can play rather than staying stuck in
    /// `Loading`.
    fn resume_deferred_video(&mut self, video: TrackId) {
        if should_resume_deferred(&self.player, &self.streams, &video)
            && let Some(input) = self.resolve(video)
        {
            self.input(input);
        }
    }
}

/// Whether `video` is still the current track waiting on a deferred stream resolve (including
/// while paused during the lookup). A running hint needs `resolve` to take it over.
fn should_resume_deferred(player: &Player, streams: &Streams, video: &TrackId) -> bool {
    player.resolving() == Some(video) && !streams.requested_by_player(video)
}

#[cfg(test)]
mod tests {
    use featherplay_core::model::LikeStatus;
    use featherplay_core::player::{Effect, PlaybackPrefs, Status, StreamInfo};

    use super::*;

    fn id(s: &str) -> TrackId {
        TrackId(s.into())
    }

    fn typed(s: &str, video_type: VideoType) -> Track {
        Track {
            id: id(s),
            title: format!("Title {s}"),
            artists: Vec::new(),
            album: None,
            duration: None,
            video_type,
            thumbnail: None,
            like: LikeStatus::Indifferent,
            like_known: false,
            episode: None,
            counterpart: None,
            explicit: false,
            library: None,
        }
    }

    /// A watch playlist seeded on video `v`, whose song is `s`.
    fn watch_playlist() -> Vec<Track> {
        let mut v = typed("v", VideoType::MusicVideo);
        v.counterpart = Some(Box::new(typed("s", VideoType::Song)));
        vec![v, typed("a", VideoType::Song)]
    }

    fn found() -> SongVersions {
        let mut s = SongVersions::default();
        s.started(&id("v"));
        s.done(&id("v"), Some(watch_playlist().into()), Instant::now());
        s
    }

    #[test]
    fn account_ratings_stay_out_of_cached_and_late_watch_playlists() {
        let mut versions = SongVersions::default();
        let epoch = versions.rating_epoch;
        let mut tracks = watch_playlist();
        tracks[0].counterpart.as_mut().unwrap().like = LikeStatus::Like;
        tracks[1].like = LikeStatus::Dislike;
        let now = Instant::now();
        versions.done(&id("v"), Some(tracks.clone().into()), now);
        versions.clear_ratings();
        assert!(versions.radio(&id("v"), now).is_none());
        let mut video = typed("v", VideoType::MusicVideo);
        versions.fill(&mut video);
        assert_eq!(video.song_version().unwrap().like, LikeStatus::Indifferent);
        versions.check_ratings(epoch, &mut tracks);
        assert_eq!(tracks, watch_playlist());
    }

    #[test]
    fn a_lookup_finds_the_song_in_the_videos_watch_playlist() {
        let mut s = SongVersions::default();
        let video = typed("v", VideoType::MusicVideo);
        assert!(s.wants(&video));
        s.started(&id("v"));
        assert!(!s.wants(&video), "on its way");
        let song = s.done(&id("v"), Some(watch_playlist().into()), Instant::now());
        assert_eq!(song.map(|t| t.id), Some(id("s")));
        let mut later = video.clone();
        s.fill(&mut later);
        assert_eq!(later.song_version().map(|t| &t.id), Some(&id("s")));
        assert!(!s.wants(&video), "asked once");
    }

    /// A failed lookup isn't asked again: no request loop.
    #[test]
    fn a_failed_lookup_is_not_asked_again() {
        let mut s = SongVersions::default();
        s.started(&id("v"));
        assert_eq!(s.done(&id("v"), None, Instant::now()), None);
        assert!(!s.wants(&typed("v", VideoType::MusicVideo)));
    }

    #[test]
    fn lookups_are_bounded() {
        let mut s = SongVersions::default();
        for v in ["a", "b"] {
            s.started(&id(v));
        }
        assert!(!s.wants(&typed("c", VideoType::MusicVideo)));
        assert!(
            !s.wants(&typed("d", VideoType::Song)),
            "songs aren't looked up"
        );
    }

    /// A click on the video after its lookup: its radio is the lookup's watch playlist,
    /// whether the video plays or the song in its place.
    #[test]
    fn the_radio_after_a_lookup_is_its_watch_playlist() {
        let s = found();
        let now = Instant::now();
        assert_eq!(s.radio(&id("v"), now), Some(watch_playlist().into()));
        assert_eq!(s.radio(&id("s"), now), Some(watch_playlist().into()));
        assert_eq!(s.radio(&id("a"), now), None);
        assert_eq!(s.radio(&id("v"), now + RADIO_FRESH), None, "too old");
    }

    #[test]
    fn a_new_continuation_replaces_even_one_for_the_same_seed() {
        let mut s = SongVersions::default();
        let first = s.begin_continuation();
        s.started(&id("a"));
        assert!(s.wait_for(&id("a")));
        let second = s.begin_continuation();
        assert_ne!(first, second);
        assert_eq!(s.continuation_after(&id("a")), None);
        assert!(s.wait_for(&id("a")));
        assert_eq!(s.continuation_after(&id("a")), Some(id("a")));
        assert_eq!(s.continuation, second);
    }

    /// A cold click: the radio's continuation after the video waits for the lookup on its
    /// way (the same request) and is handed back once it ends, its watch playlist kept for
    /// it, or none on a failure (asked for then). Nothing waits on a video not looked up.
    #[test]
    fn a_continuation_waits_for_the_lookup_on_its_way() {
        let mut s = SongVersions::default();
        assert!(!s.wait_for(&id("v")), "no lookup on its way");
        s.started(&id("v"));
        assert!(s.wait_for(&id("v")));
        assert!(s.wait_for(&id("v")), "held once");
        let now = Instant::now();
        s.done(&id("v"), Some(watch_playlist().into()), now);
        assert_eq!(s.continuation_after(&id("v")), Some(id("v")));
        assert_eq!(s.continuation_after(&id("v")), None, "handed back once");
        assert_eq!(s.radio(&id("v"), now), Some(watch_playlist().into()));

        s.started(&id("w"));
        assert!(s.wait_for(&id("w")));
        s.done(&id("w"), None, now);
        assert_eq!(s.continuation_after(&id("w")), Some(id("w")));
        assert_eq!(s.radio(&id("w"), now), None);
        assert!(!s.wait_for(&id("w")), "ended: asked for at once");
    }

    fn play(t: Track) -> Input {
        Input::PlayTracks {
            tracks: vec![t],
            start: 0,
            radio: true,
        }
    }

    fn started(input: Input) -> Track {
        match input {
            Input::PlayTracks { tracks, .. } => tracks.into_iter().next().unwrap(),
            other => panic!("{other:?}"),
        }
    }

    /// A click always plays the known song version (often explicit where the video is a
    /// clean radio edit) rather than falling back to the video.
    #[test]
    fn a_click_plays_the_known_song_version() {
        let s = found();
        let input = with_song_versions(play(typed("v", VideoType::MusicVideo)), &s);
        assert_eq!(started(input).song_version().map(|t| &t.id), Some(&id("s")));
    }

    /// Tracks added after the current one take the song versions found.
    #[test]
    fn tracks_added_to_the_queue_take_their_song_versions() {
        let s = found();
        let input = with_song_versions(Input::Enqueue(vec![typed("v", VideoType::MusicVideo)]), &s);
        let Input::Enqueue(tracks) = input else {
            panic!()
        };
        assert!(tracks[0].song_version().is_some());
    }

    #[test]
    fn prune_expired_drops_stale_radios_and_keeps_fresh_ones() {
        let t0 = Instant::now();
        let mut s = SongVersions::default();
        s.done(&id("old"), Some(watch_playlist().into()), t0);
        s.done(
            &id("fresh"),
            Some(watch_playlist().into()),
            t0 + RADIO_FRESH,
        );
        s.prune_expired(t0 + RADIO_FRESH);
        assert_eq!(s.radios.len(), 1);
        assert_eq!(s.radios[0].0, id("fresh"));
    }

    fn video_player() -> Player {
        Player::new(PlaybackPrefs {
            prefer_song_versions: true,
            skip_non_music_in_radio: true,
            scrobble_other_media: false,
            list_end: Default::default(),
            skip_disliked: true,
            crossfade: None,
            fade_on_skip: false,
            speed_percent: 100,
        })
    }

    #[test]
    fn a_restored_video_hint_cannot_beat_its_song_lookup() {
        let mut player = video_player();
        player.handle(play(typed("v", VideoType::MusicVideo)));
        player.handle(Input::Restore(player.session()));
        player.handle(Input::Toggle);
        let mut versions = SongVersions::default();
        let v = id("v");
        versions.started(&v);
        assert!(versions.defers_stream(&player, &v));
        let song = versions
            .done(&v, Some(watch_playlist().into()), Instant::now())
            .unwrap();
        assert!(!versions.defers_stream(&player, &v));
        let fx = player.handle(Input::SongVersion { video: v, song });
        assert!(fx.contains(&Effect::Resolve(id("s"))));
    }

    #[test]
    fn a_deferred_video_takes_over_its_queue_hint_before_a_pause() {
        let mut player = video_player();
        player.handle(Input::PlayTracks {
            tracks: vec![
                typed("a", VideoType::Song),
                typed("b", VideoType::Song),
                typed("v", VideoType::MusicVideo),
            ],
            start: 0,
            radio: false,
        });
        let now = SystemTime::now();
        let mut streams = Streams::default();
        let v = id("v");
        streams.ahead(Some(&id("b")), std::slice::from_ref(&v), now);
        streams.start_hints();
        let hint = streams.resolve_of(&v).unwrap();
        player.handle(Input::SkipTo(1));
        // The lookup found no song. The video resolve must take over the hint.
        if should_resume_deferred(&player, &streams, &v) {
            streams.want(&v, now);
        }
        // The hint has answered, but Pause reaches the controller first.
        player.handle(Input::Toggle);
        streams.ahead(None, &[], now);
        assert_eq!(streams.resolve_of(&v), Some(hint));
        let fx = player.handle(Input::Resolved {
            id: v,
            result: Ok(StreamInfo {
                expires_at: now + Duration::from_secs(3600),
                duration: None,
            }),
        });
        assert!(!fx.contains(&Effect::Play));
        assert!(player.handle(Input::Toggle).contains(&Effect::Play));
    }

    /// Pausing during a deferred song-version lookup that returns no song must still resume
    /// resolving the video so a later resume plays instead of getting stuck in `Loading`.
    #[test]
    fn pausing_during_a_deferred_lookup_still_resolves_the_video() {
        let mut player = video_player();
        let streams = Streams::default();

        // Click on a music video -> enters Phase::Resolving; Controller defers stream resolve.
        let fx = player.handle(play(typed("v", VideoType::MusicVideo)));
        assert!(fx.contains(&Effect::Resolve(id("v"))));
        // User pauses while the song-version lookup is still in flight.
        player.handle(Input::Toggle);
        assert_eq!(player.status(), &Status::Paused);

        // Lookup returns None: deferred resolve must still proceed while paused.
        assert!(
            should_resume_deferred(&player, &streams, &id("v")),
            "paused resolve must still be resumed when the lookup finds no song"
        );

        // Once the video resolves while paused, it loads paused and resuming plays it.
        let fx = player.handle(Input::Resolved {
            id: id("v"),
            result: Ok(StreamInfo {
                expires_at: SystemTime::now() + Duration::from_secs(3600),
                duration: Some(Duration::from_secs(200)),
            }),
        });
        assert!(fx.contains(&Effect::Load {
            id: id("v"),
            start: Duration::ZERO
        }));
        assert!(!fx.contains(&Effect::Play));
        assert_eq!(player.status(), &Status::Paused);

        let fx = player.handle(Input::Toggle);
        assert!(fx.contains(&Effect::Play), "resume plays the loaded video");
        assert_eq!(player.status(), &Status::Loading);
    }

    /// A seek during the lookup keeps the video from switching to the song found; its
    /// deferred resolve must still run, or it stays in `Loading`.
    #[test]
    fn a_video_seeked_during_the_lookup_still_resolves_when_a_song_is_found() {
        let mut player = video_player();
        let streams = Streams::default();
        player.handle(play(typed("v", VideoType::MusicVideo)));
        player.handle(Input::SeekTo(Duration::from_secs(30)));
        let song = typed("s", VideoType::Song);
        player.handle(Input::SongVersion {
            video: id("v"),
            song,
        });
        assert_eq!(
            player.resolving(),
            Some(&id("v")),
            "it switched after a seek"
        );
        assert!(
            should_resume_deferred(&player, &streams, &id("v")),
            "the video's deferred resolve isn't resumed"
        );
    }

    #[test]
    fn clear_missing_drops_none_entries_and_keeps_known_songs() {
        let mut s = found();
        s.done(&id("missing"), None, Instant::now());
        assert!(s.is_known(&id("v")));
        assert!(s.is_known(&id("missing")));

        s.clear_missing();
        assert!(s.is_known(&id("v")), "known song version stays");
        assert!(
            !s.is_known(&id("missing")),
            "missing entry cleared so sign-in can look it up"
        );
        assert!(s.wants(&typed("missing", VideoType::MusicVideo)));
    }
}
