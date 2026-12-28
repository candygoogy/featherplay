//! What the playing song came without: its album, and what only the album's own page knows.

use featherplay_controller::controller::Action;
use featherplay_controller::task;
use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::sync::Arc;

use featherplay_core::model::{AlbumId, AlbumRef, ArtistId, TrackId, VideoType};
use featherplay_core::player::More;
use featherplay_ytm::ApiError;

use crate::{State, menus};

/// Answers kept of each kind.
const KEPT: usize = 512;

#[derive(Default)]
struct Release {
    year: Option<String>,
    single: bool,
}

#[derive(Default)]
pub(super) struct Releases {
    known: Reads<AlbumId, Release>,
    photos: Reads<ArtistId, Option<String>>,
    /// The albums of songs that came without one. `None`: the service names none.
    albums: Reads<TrackId, Option<AlbumRef>>,
    /// The song whose album the player was told.
    told: Option<TrackId>,
}

/// One read at a time, each once a session.
struct Reads<K, V> {
    known: HashMap<K, V>,
    order: VecDeque<K>,
    pending: Option<Lookup<K>>,
    /// The last one failed. It is asked again when the song or the page is back.
    missed: Option<K>,
}

struct Lookup<K> {
    id: Arc<K>,
    task: tokio::task::JoinHandle<()>,
}

impl<K> Drop for Lookup<K> {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl<K, V> Default for Reads<K, V> {
    fn default() -> Self {
        Self {
            known: HashMap::new(),
            order: VecDeque::new(),
            pending: None,
            missed: None,
        }
    }
}

impl<K: Clone + Eq + Hash, V> Reads<K, V> {
    /// Whether `id` is to be read now. The read of another one ends.
    fn wants(&mut self, id: Option<&K>) -> bool {
        if self.pending.as_ref().is_some_and(|p| Some(&*p.id) == id) {
            return false;
        }
        self.pending = None;
        if self.missed.as_ref() != id {
            self.missed = None;
        }
        id.is_some_and(|id| self.missed.is_none() && !self.known.contains_key(id))
    }

    /// Takes the answer to `id`, unless another read took its place: an aborted task may
    /// already have posted its result, even if a new account now plays the very same song.
    fn answer(&mut self, id: &Arc<K>, answer: Result<V, ApiError>, current: bool) {
        if !self
            .pending
            .as_ref()
            .is_some_and(|p| Arc::ptr_eq(&p.id, id))
        {
            return;
        }
        self.pending = None;
        if !current {
            return;
        }
        let Ok(answer) = answer else {
            self.missed = Some((**id).clone());
            return;
        };
        if self.order.len() >= KEPT
            && let Some(old) = self.order.pop_front()
        {
            self.known.remove(&old);
        }
        self.order.push_back((**id).clone());
        self.known.insert((**id).clone(), answer);
    }
}

#[cfg(all(test, feature = "probe"))]
pub(crate) fn metadata_ready(s: &State) -> bool {
    let releases = &s.controls.releases;
    releases.known.pending.is_none()
        && releases.photos.pending.is_none()
        && releases.albums.pending.is_none()
}

/// Reads what the page shows and the song came without, only while it is seen.
pub(super) fn poll(s: &mut State) {
    let home = s.page == crate::Page::Home && s.signed_in;
    let seen = (s.page.is_stage() || home) && super::visible(s);
    let track = s.current().filter(|_| seen);
    let bare = track.filter(|t| !home && t.video_type == VideoType::Song && !t.has_album());
    let bare = bare.map(|t| t.id.clone());
    let album = track
        .and_then(|t| t.album.as_ref())
        .filter(|album| super::page_id(&album.id.0))
        .map(|album| album.id.clone());
    let artist = track
        .filter(|_| home)
        .and_then(|t| t.artists.first()?.id.clone());
    name_album(s, bare);
    read_release(s, album);
    read_photo(s, artist);
}

/// The album of a song that came without one: a music video's song version always does, and
/// so do some cards. The songs that go on after it name it too, so those are waited for.
fn name_album(s: &mut State, id: Option<TrackId>) {
    if s.controls.releases.told != id {
        s.controls.releases.told = None;
    }
    let comes = s
        .player
        .as_ref()
        .is_some_and(|p| p.upcoming.is_empty() && p.queue.more == More::Loading);
    let id = id.filter(|_| !comes);
    let wanted = s.controls.releases.albums.wants(id.as_ref());
    let Some(id) = id else { return };
    let source = s.source();
    if !menus::current(s, &source) {
        s.controls.releases.albums.pending = None;
        return;
    }
    if !wanted {
        let releases = &mut s.controls.releases;
        if releases.told.is_none()
            && let Some(Some(album)) = releases.albums.known.get(&id)
        {
            let album = album.clone();
            releases.told = Some(id.clone());
            s.send(Action::AlbumFound(id, album, source));
        }
        return;
    }
    let id = Arc::new(id);
    let request = id.clone();
    let post = s.post();
    let task = task::boxed_on(&s.transport.runtime, async move {
        let track = source.track(&request).await;
        let album = track.map(|t| t.filter(|t| t.has_album()).and_then(|t| t.album));
        post.send(move |s| {
            let current = menus::current(s, &source);
            s.controls.releases.albums.answer(&request, album, current);
        });
    });
    s.controls.releases.albums.pending = Some(Lookup { id, task });
}

/// Home's portrait is for the first credit, even on a compilation.
fn read_photo(s: &mut State, artist: Option<ArtistId>) {
    let artist = artist.filter(|a| super::page_id(&a.0));
    if !s.controls.releases.photos.wants(artist.as_ref()) {
        return;
    }
    let Some(id) = artist.map(Arc::new) else {
        return;
    };
    let source = s.source();
    if !menus::current(s, &source) {
        return;
    }
    let request = id.clone();
    let post = s.post();
    let task = task::boxed_on(&s.transport.runtime, async move {
        let photo = source.artist(&request).await.map(|a| a.summary.thumbnail);
        post.send(move |s| {
            let current = menus::current(s, &source);
            s.controls.releases.photos.answer(&request, photo, current);
            if current && let Some(photo) = artist_photo(s, &request).map(str::to_owned) {
                let shortcuts = crate::home::artist_pictured(s, &request, &photo);
                if !shortcuts
                    && !s.hidden
                    && s.page == crate::Page::Home
                    && s.current().and_then(|t| t.artists.first()?.id.as_ref()) == Some(&*request)
                {
                    s.home.portrait_only = s.home.portrait.invalidate();
                }
            }
        });
    });
    s.controls.releases.photos.pending = Some(Lookup { id, task });
}

pub(crate) fn artist_photo<'a>(s: &'a State, artist: &ArtistId) -> Option<&'a str> {
    s.controls.releases.photos.known.get(artist)?.as_deref()
}

/// Only the release page knows the year and whether a self-titled song is a single.
fn read_release(s: &mut State, id: Option<AlbumId>) {
    if !s.controls.releases.known.wants(id.as_ref()) {
        return;
    }
    let Some(id) = id.map(Arc::new) else { return };
    let source = s.source();
    if !menus::current(s, &source) {
        return;
    }
    let request = id.clone();
    let post = s.post();
    let task = task::boxed_on(&s.transport.runtime, async move {
        let release = source.album(&request).await.map(|a| Release {
            year: a.summary.year,
            single: a.summary.single,
        });
        post.send(move |s| {
            let current = menus::current(s, &source);
            s.controls.releases.known.answer(&request, release, current);
            // Home can show the same year until the song covers it.
            if current
                && crate::song::fixed_cover(s)
                && s.scene.rise().open()
                && !s.scene.rise().moving()
                && s.current()
                    .and_then(|t| t.album.as_ref())
                    .is_some_and(|a| a.id == *request)
            {
                s.song.credit_arrived();
            }
        });
    });
    s.controls.releases.known.pending = Some(Lookup { id, task });
}

/// The year of a release, and whether it is a single, once it was read or couldn't be.
pub(crate) fn release<'a>(s: &'a State, id: &AlbumId) -> Option<(Option<&'a str>, bool)> {
    let releases = &s.controls.releases.known;
    if releases.missed.as_ref() == Some(id) {
        return Some((None, false));
    }
    let release = releases.known.get(id)?;
    Some((release.year.as_deref(), release.single))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(reads: &mut Reads<u8, &'static str>, id: u8) -> Arc<u8> {
        assert!(reads.wants(Some(&id)));
        let id = Arc::new(id);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let task = runtime.spawn(async {});
        reads.pending = Some(Lookup {
            id: id.clone(),
            task,
        });
        id
    }

    /// Each is asked once, and one that failed again only once something else was there: with
    /// the connection back, the song still gets its line, and a bad one makes no loop.
    #[test]
    fn a_read_that_failed_is_asked_again_when_the_song_is_back() {
        let mut reads = Reads::default();
        let one = asked(&mut reads, 1);
        assert!(!reads.wants(Some(&1)), "on its way");
        reads.answer(&one, Err(ApiError::NotFound), true);
        assert!(!reads.wants(Some(&1)), "at once again");
        assert!(!reads.wants(None), "the page is closed");
        let one = asked(&mut reads, 1);
        reads.answer(&one, Ok("album"), true);
        assert!(!reads.wants(None) && !reads.wants(Some(&1)));
        assert_eq!(reads.known.get(&1), Some(&"album"));
    }

    #[cfg(feature = "probe")]
    #[test]
    fn song_replies_update_the_credit_and_both_lyrics_controls() {
        use std::time::Duration;

        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        // The two workers can finish together or in different frames.
        for together in [true, false] {
            let mut state = crate::probe::start("still-recorded-home", true).unwrap();
            let mut player = state.player.clone().unwrap();
            player.current = Some(player.upcoming[0].clone());
            player.playing = false;
            state.event(featherplay_controller::controller::UiEvent::Player(player));
            let id = state.current().unwrap().album.as_ref().unwrap().id.clone();
            let words = state
                .capture_replies(|s| s.navigate(crate::Page::NowPlaying))
                .recv_timeout(Duration::from_secs(2))
                .expect("fixture lyrics");
            let from = state
                .capture_replies(|s| read_release(s, Some(id.clone())))
                .recv_timeout(Duration::from_secs(2))
                .expect("fixture album");
            let mut rt = crate::probe::reduced(state, (1568., 980.));
            crate::probe::ceilings::settle(&mut rt);
            let disabled = |rt: &rune::Runtime<crate::State>| {
                let elements = rt.elements();
                ["song-lyrics", "bar-lyrics"].map(|key| {
                    elements
                        .iter()
                        .find(|e| e.key.as_deref() == Some(key))
                        .unwrap()
                        .disabled
                })
            };
            assert_eq!(disabled(&rt), [false; 2]);
            assert!(release(&rt.state, &id).is_none());
            let builds = rt.stats.rebuilds;
            let before = rt.retained_stats();
            rt.state.post().send(words);
            if !together {
                rt.frame(0.);
                assert_eq!(disabled(&rt), [true; 2]);
                assert!(release(&rt.state, &id).is_none());
                assert_eq!(
                    rt.retained_stats().regions_rebuilt,
                    before.regions_rebuilt + 2
                );
            }
            rt.state.post().send(from);
            rt.frame(0.);
            assert_eq!(disabled(&rt), [true; 2]);
            let year = release(&rt.state, &id).unwrap().0.unwrap();
            assert!(
                rt.elements()
                    .iter()
                    .any(|e| e.key.as_deref() == Some("now-year")
                        && e.text.as_deref().is_some_and(|t| t.contains(year)))
            );
            assert_eq!(
                rt.stats.rebuilds, builds,
                "rebuilt the page for song replies"
            );
            let updated = rt.retained_stats();
            let commits = if together { 1 } else { 2 };
            assert_eq!(updated.splices, before.splices + commits);
            assert_eq!(updated.regions_rebuilt, before.regions_rebuilt + 3);
            assert_eq!(updated.fallbacks, before.fallbacks);
        }
    }

    #[cfg(feature = "probe")]
    #[test]
    fn a_portrait_arrives_without_building_home_again() {
        use std::time::{Duration, Instant};

        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut state = crate::probe::start("still-recorded-home", true).unwrap();
        let mut player = state.player.clone().unwrap();
        player.current = Some(player.upcoming[3].clone());
        player.playing = false;
        state.event(featherplay_controller::controller::UiEvent::Player(player));
        let id = state.current().unwrap().artists[0].id.clone().unwrap();
        let photo = state
            .capture_replies(|s| read_photo(s, Some(id.clone())))
            .recv_timeout(Duration::from_secs(2))
            .expect("fixture portrait");
        let mut rt = crate::probe::reduced(state, (1568., 980.));
        let deadline = Instant::now() + Duration::from_secs(3);
        while !crate::home::settled(&rt.state) || rt.state.controls.releases.known.pending.is_some()
        {
            assert!(Instant::now() < deadline, "waiting for Home and the album");
            std::thread::park_timeout(Duration::from_millis(2));
            rt.frame(0.);
        }
        crate::probe::ceilings::settle(&mut rt);
        let before = rt.presented("home-portrait").unwrap().0;
        assert!(artist_photo(&rt.state, &id).is_none());
        let builds = rt.state.scene.builds.get();
        let before_update = rt.retained_stats();
        rt.state.post().send(photo);
        rt.frame(0.);
        assert!(artist_photo(&rt.state, &id).is_some());
        assert_eq!(rt.presented("home-portrait").unwrap().0, before);
        assert_eq!(
            rt.state.scene.builds.get(),
            builds,
            "Home built for a portrait"
        );
        assert_eq!(rt.retained_stats().splices, before_update.splices + 1);
    }

    #[test]
    fn a_late_answer_is_for_no_other_song_and_no_other_account() {
        let mut reads = Reads::default();
        let one = asked(&mut reads, 1);
        let two = asked(&mut reads, 2);
        reads.answer(&one, Ok("the first song's"), true);
        assert!(reads.known.is_empty());
        assert!(reads.pending.is_some(), "the second one is still read");
        reads.answer(&two, Ok("the last account's"), false);
        assert!(reads.known.is_empty() && reads.pending.is_none());
    }
}
