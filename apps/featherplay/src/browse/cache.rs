//! A Library visit owns its login's disk permit from request to delivery.
//! Disk and catalog use the same typed lists and the same row conversion.
use std::sync::Arc;
use std::time::Instant;

use featherplay_controller::task;
use featherplay_core::model::Track;
use featherplay_store::{LibraryCache, LibraryList};
use featherplay_ytm::api::{LibraryRead, WebLists};
use featherplay_ytm::{ApiError, HomeItem};
use serde::{Serialize, de::DeserializeOwned};

use super::saves::{Listed, Save, lay};
use super::{Content, Request, Rows, Source, State, Tab, Update, confirmed, data};

pub(super) struct Cache {
    permit: LibraryCache,
    key: String,
    tab: Tab,
    read: bool,
}

/// `shown`: the page has its rows already, and the saved ones are not needed.
pub(super) fn reserve(s: &State, source: &Source, request: &Request, shown: bool) -> Option<Cache> {
    let Request::Library(tab) = request else {
        return None;
    };
    let (permit, key) = crate::home::reading(s, source)?;
    Some(Cache {
        permit,
        key,
        tab: *tab,
        read: !shown,
    })
}

/// Also repair an older cache, or one written before the shows arrived.
pub(super) fn prune_playlists(s: &State, shows: super::podcasts::Shows) {
    let Some(cache) = reserve(s, &s.source(), &Request::Library(Tab::Playlists), true) else {
        return;
    };
    task::write_in_order(move || {
        let name = LibraryList::Playlists;
        if let Some(mut rows) = cache
            .permit
            .load::<Vec<featherplay_ytm::PlaylistSummary>>(&cache.key, name)
        {
            let count = rows.len();
            rows.retain(|row| !shows.contains(&row.id.0));
            if count != rows.len() {
                cache.save(name, &rows);
            }
        }
    });
}

/// What was done with these is in the lists on the disk too, so that a start
/// without a connection has it.
pub(super) fn amend<'a>(
    s: &State,
    source: &Source,
    items: impl Iterator<Item = &'a HomeItem> + Clone,
) {
    use LibraryList as List;
    use featherplay_ytm::{AlbumSummary, ArtistSummary, PlaylistSummary};
    for tab in Tab::SHELVES {
        let of = items.clone().filter(|item| {
            super::saves::tab(item) == tab
                && (tab != Tab::Playlists || !s.browse.saved_shows.contains(data::card_id(item)))
        });
        let done = s.browse.saves.of(of);
        if done.is_empty() {
            continue;
        }
        let Some(cache) = reserve(s, source, &Request::Library(tab), true) else {
            return;
        };
        task::write_in_order(move || match tab {
            Tab::Playlists => cache.lay::<PlaylistSummary>(List::Playlists, &done),
            Tab::Podcasts => cache.lay::<PlaylistSummary>(List::Podcasts, &done),
            Tab::Albums => cache.lay::<AlbumSummary>(List::Albums, &done),
            Tab::Artists => cache.lay::<ArtistSummary>(List::Artists, &done),
            _ => {}
        });
    }
}

type Emit<'a> = &'a mut (dyn FnMut(Update) + Send);
type Visit<'a> = Option<(Cache, Emit<'a>)>;

impl Cache {
    pub(super) async fn load(self, source: &Source, emit: Emit<'_>) -> Result<(), ApiError> {
        let fresh = fetch(source, self.tab, Some((self, &mut *emit))).await?;
        emit(Update::Loaded(fresh));
        Ok(())
    }

    fn lay<T: Listed + DeserializeOwned + Serialize>(&self, name: LibraryList, done: &[Save]) {
        // A show can be saved before the first visit to Podcasts. Unlike
        // ordinary playlists it has no separate confirmation file.
        if name == LibraryList::Podcasts {
            let change = |rows: &mut Vec<T>| {
                let before = rows.len();
                lay(done, rows);
                before != 0 || !rows.is_empty()
            };
            if let Err(e) = self.permit.update(&self.key, name, change) {
                log::warn!("saving Library {name:?}: {}", e.kind());
            }
            return;
        }
        let Some(mut rows) = self.permit.load::<Vec<T>>(&self.key, name) else {
            return;
        };
        lay(done, &mut rows);
        self.save(name, &rows);
    }

    fn save<T: Serialize>(&self, name: LibraryList, rows: &Vec<T>) {
        if let Err(e) = self.permit.save(&self.key, name, rows) {
            log::warn!("saving Library {name:?}: {}", e.kind());
        }
    }
}

type Lists = LibraryRead<Vec<featherplay_ytm::PlaylistSummary>>;
pub(super) enum MusicReply {
    Rows(Lists, Option<Cache>),
    Fallback(Lists, tokio::sync::oneshot::Sender<Lists>),
}
pub(super) type Music = (Tab, tokio::sync::oneshot::Sender<MusicReply>);
/// When it was asked for, which can be before a page that shares it, and what came.
pub(super) type Grid = tokio::sync::OnceCell<(Instant, WebLists)>;

pub(crate) async fn read_grid<'a>(grid: &'a Grid, api: &featherplay_ytm::YtMusic) -> &'a WebLists {
    let read = || async { (Instant::now(), api.web_lists().await) };
    &grid.get_or_init(read).await.1
}

#[derive(Default)]
pub(super) struct Web {
    /// Share a read in flight across both shelves and the sidebar. The last
    /// consumer drops the answer, so a later visit asks for a fresh one.
    grid: std::sync::Weak<Grid>,
    // A Music retry must not repeat a website request that may have been refused.
    pub(super) fallback: Option<Arc<Grid>>,
    tasks: Vec<(Tab, tokio::task::JoinHandle<()>)>,
}

impl Web {
    pub(super) fn pending(&self, tab: Tab) -> bool {
        self.tasks.iter().any(|(t, _)| *t == tab)
    }

    pub(super) fn finish(&mut self, tab: Tab) -> bool {
        let Some(i) = self.tasks.iter().position(|(t, _)| *t == tab) else {
            return false;
        };
        self.tasks.swap_remove(i).1.abort();
        true
    }

    pub(super) fn cancel(&mut self, content: &mut Content) {
        self.fallback = None;
        for (tab, task) in self.tasks.drain(..) {
            task.abort();
            if content.all
                && let Some((_, group)) = Tab::SHELVES
                    .into_iter()
                    .zip(&mut content.groups)
                    .find(|(t, _)| *t == tab)
            {
                group.fill = group.fill.refresh();
            }
        }
    }

    fn share(&mut self) -> Arc<Grid> {
        if let Some(read) = self.grid.upgrade() {
            return read;
        }
        let read = Arc::new(Grid::new());
        self.grid = Arc::downgrade(&read);
        read
    }
}

pub(crate) fn playlist_grid(s: &mut State) -> Arc<Grid> {
    s.browse.web.share()
}

type CardRows = fn(Vec<featherplay_ytm::PlaylistSummary>) -> Rows;

fn kind(tab: Tab) -> (LibraryList, CardRows) {
    match tab {
        Tab::Podcasts => (LibraryList::Podcasts, data::podcasts),
        Tab::Playlists => (LibraryList::Playlists, data::playlists),
        _ => unreachable!("only playlists and shows share the YouTube grid"),
    }
}

/// Only the primary list belongs to the visit's loading state. The signed
/// web read races it and may deliver a second, fuller list after End.
pub(super) fn start_web(s: &mut State, source: &Arc<Source>, tab: Tab) -> Option<Music> {
    if !matches!(tab, Tab::Podcasts | Tab::Playlists) || !matches!(&**source, Source::Live(_)) {
        return None;
    }
    let grid = playlist_grid(s);
    let (send, receive) = tokio::sync::oneshot::channel();
    let (source, post, generation) = (source.clone(), s.post(), s.browse.generation);
    let task = task::boxed_on(&s.transport.runtime, async move {
        let Source::Live(api) = &*source else { return };
        let (Ok(reply), web) = tokio::join!(receive, read_grid(&grid, api)) else {
            return;
        };
        let (music, cache) = match reply {
            MusicReply::Rows(music, cache) => (music, cache),
            MusicReply::Fallback(music, send) => {
                if music.error.as_ref().is_some_and(ApiError::unanswered) {
                    let kept = grid.clone();
                    post.send(move |s| {
                        if s.browse.generation == generation {
                            s.browse.web.fallback = Some(kept);
                        }
                    });
                }
                let _ = send.send(web.merge(music, tab == Tab::Podcasts));
                return;
            }
        };
        let exhausted = music.complete && web.exhausted;
        let result = web.merge(music, tab == Tab::Podcasts);
        let (name, rows) = kind(tab);
        let full = cards(cache, name, result, rows);
        post.send(move |s| {
            super::receive(
                s,
                generation,
                source,
                Update::Web(tab, full, exhausted, grid),
            )
        });
    });
    s.browse.web.tasks.push((tab, task));
    Some((tab, send))
}

pub(super) async fn music(
    source: &Source,
    cache: Option<Cache>,
    emit: Emit<'_>,
    (tab, send): Music,
) -> Result<(), ApiError> {
    let mut visit = cache.map(|cache| (cache, &mut *emit as Emit<'_>));
    let (name, rows) = kind(tab);
    let fresh = async {
        if tab == Tab::Podcasts {
            source.music_podcasts().await
        } else {
            source.library_playlists().await
        }
    };
    let result = read_with_cache(&mut visit, name, fresh, rows).await;
    let read = match result {
        Ok(read) => read,
        Err(error) => {
            // End and ShelfFailed cancel the web task. Let its bounded read
            // finish first and keep the error so the listener can retry.
            let empty = WebLists::music_rows(Err(error.clone()))?;
            let (reply, fallback) = tokio::sync::oneshot::channel();
            let _ = send.send(MusicReply::Fallback(empty, reply));
            if let Ok(read) = fallback.await
                && !read.rows.is_empty()
            {
                emit(Update::Loaded(cards(None, name, read, rows)));
            }
            return Err(error);
        }
    };
    let cache = visit.map(|(cache, _)| cache);
    // Don't overwrite a complete disk list before both sources have answered.
    emit(Update::Loaded(Content {
        partial: !read.complete,
        consent_required: matches!(read.error, Some(ApiError::ConsentRequired)),
        ..Content::single(rows(read.rows.clone()))
    }));
    let _ = send.send(MusicReply::Rows(read, cache));
    Ok(())
}

pub(super) async fn fetch(
    source: &Source,
    tab: Tab,
    visit: Visit<'_>,
) -> Result<Content, ApiError> {
    use LibraryList as List;
    match tab {
        Tab::All => unreachable!("All reads its lists one by one"),
        Tab::Playlists => {
            list(
                visit,
                List::Playlists,
                async {
                    let music = source.library_playlists().await;
                    // A change with a lost reply needs both lists for confirmation.
                    Ok(match source {
                        Source::Live(api) => {
                            let music = WebLists::music_rows(music)?;
                            api.web_lists().await.merge(music, false)
                        }
                        _ => music?,
                    })
                },
                data::playlists,
            )
            .await
        }
        Tab::Albums => {
            list(visit, List::Albums, source.library_albums(), |v| {
                data::cards(v, HomeItem::Album)
            })
            .await
        }
        Tab::Artists => {
            list(visit, List::Artists, source.library_artists(), |v| {
                data::cards(v, HomeItem::Artist)
            })
            .await
        }
        Tab::Podcasts => {
            list(
                visit,
                List::Podcasts,
                source.library_podcasts(),
                data::podcasts,
            )
            .await
        }
        Tab::Songs => track_list(visit, List::Songs, source.library_songs()).await,
        Tab::Liked => track_list(visit, List::Liked, source.liked_songs()).await,
    }
}

/// Writes a list with what it lacked.
type Write = Box<dyn FnOnce(&[Save], &super::podcasts::Shows) + Send>;

pub(super) enum Pending {
    Preview(LibraryCache, confirmed::Saved),
    Write(LibraryCache, Write),
}

impl Content {
    fn from_disk(rows: Rows, permit: LibraryCache, confirmed: confirmed::Saved) -> Self {
        Self {
            preview: true,
            cache: Some(Pending::Preview(permit, confirmed)),
            ..Self::single(rows)
        }
    }

    /// Called only after the UI checked the visit and the source. A login
    /// replacement can revoke the permit even while both sources are offline.
    /// The disk gets what the page gets: `mend` says what the list lacked.
    pub(super) fn accept_cache(
        &mut self,
        shows: super::podcasts::Shows,
        mend: impl FnOnce(&mut Self, confirmed::Saved) -> Vec<Save>,
    ) -> bool {
        let (confirmed, write) = match self.cache.take() {
            Some(Pending::Preview(permit, saved)) if permit.active() => (saved, None),
            Some(Pending::Write(permit, save)) if permit.active() => (Vec::new(), Some(save)),
            Some(_) => return false,
            None => (Vec::new(), None),
        };
        let missing = mend(self, confirmed);
        if let Some(save) = write {
            task::write_in_order(move || save(&missing, &shows));
        }
        true
    }
}

async fn track_list(
    mut visit: Visit<'_>,
    name: LibraryList,
    fresh: impl Future<Output = Result<LibraryRead<Vec<Track>>, ApiError>>,
) -> Result<Content, ApiError> {
    let mut result = read_with_cache(&mut visit, name, fresh, data::tracks).await?;
    data::compact_tracks(&mut result.rows);
    let shared = Arc::new(result.rows);
    // Share the compacted list with the disk writer so complete library fetches
    // avoid deep-cloning thousands of tracks when no local saves need merging.
    let pending = visit.filter(|_| result.complete).map(|(cache, _)| {
        let mut raw = Arc::clone(&shared);
        Pending::Write(
            cache.permit.clone(),
            Box::new(move |missing: &[Save], _| {
                if !missing.is_empty() {
                    lay(missing, Arc::make_mut(&mut raw));
                }
                cache.save(name, &raw);
            }),
        )
    });
    Ok(Content {
        partial: !result.complete,
        consent_required: matches!(result.error, Some(ApiError::ConsentRequired)),
        cache: pending,
        ..Content::single(Rows::Tracks(shared))
    })
}

async fn read_with_cache<T: DeserializeOwned + Send + 'static>(
    visit: &mut Visit<'_>,
    name: LibraryList,
    fresh: impl Future<Output = Result<LibraryRead<Vec<T>>, ApiError>>,
    rows: fn(Vec<T>) -> Rows,
) -> Result<LibraryRead<Vec<T>>, ApiError> {
    if let Some((cache, emit)) = visit.as_mut().filter(|(c, _)| c.read) {
        let disk = cache.permit.clone();
        let key = cache.key.clone();
        let cached = task::blocking(move || {
            let saved = if name == LibraryList::Playlists {
                confirmed::load(&disk, &key)
            } else {
                Vec::new()
            };
            let list = disk
                .load::<Vec<T>>(&key, name)
                .or_else(|| (!saved.is_empty()).then(Vec::new))?;
            Some(Content::from_disk(rows(list), disk, saved))
        });
        tokio::pin!(fresh, cached);
        let mut show = |cached| {
            if let Ok(Some(data)) = cached {
                emit(Update::Loaded(data));
            }
        };
        tokio::select! {
            biased;
            result = &mut fresh => {
                // A fast offline failure still needs its saved list. Deliver it
                // before a partial result so replace can keep the longer one.
                let fallback = match &result {
                    Ok(read) => !read.complete || matches!(name, LibraryList::Podcasts | LibraryList::Playlists),
                    Err(e) => !matches!(e, ApiError::AuthExpired | ApiError::SignInRequired),
                };
                if fallback {
                    show(cached.await);
                }
                result
            }
            cached = &mut cached => {
                show(cached);
                fresh.await
            }
        }
    } else {
        fresh.await
    }
}

async fn list<T: Listed + Clone + DeserializeOwned + Serialize + Send + 'static>(
    mut visit: Visit<'_>,
    name: LibraryList,
    fresh: impl Future<Output = Result<LibraryRead<Vec<T>>, ApiError>>,
    rows: fn(Vec<T>) -> Rows,
) -> Result<Content, ApiError> {
    let result = read_with_cache(&mut visit, name, fresh, rows).await?;
    Ok(cards(visit.map(|(cache, _)| cache), name, result, rows))
}

fn cards<T: Listed + Clone + Serialize + Send + 'static>(
    cache: Option<Cache>,
    name: LibraryList,
    result: LibraryRead<Vec<T>>,
    rows: fn(Vec<T>) -> Rows,
) -> Content {
    // Clone only complete, persisted lists, before conversion, on this worker.
    let pending = cache.filter(|_| result.complete).map(|cache| {
        let mut raw = result.rows.clone();
        Pending::Write(
            cache.permit.clone(),
            Box::new(move |missing: &[Save], shows| {
                lay(missing, &mut raw);
                if name == LibraryList::Playlists {
                    raw.retain(|row| !shows.contains(row.id()));
                }
                cache.save(name, &raw);
            }),
        )
    });
    Content {
        partial: !result.complete,
        consent_required: matches!(result.error, Some(ApiError::ConsentRequired)),
        cache: pending,
        ..Content::single(rows(result.rows))
    }
}

#[cfg(all(test, feature = "probe"))]
impl State {
    /// Deliver the disk preview before the fixture's live reply reaches the page.
    pub(crate) fn preview_library_songs(&mut self, song: Track) {
        super::select_library(self, Tab::Songs);
        let dir = tempfile::tempdir().unwrap();
        let permit = LibraryCache::new(&featherplay_store::Paths::from_home(dir.path()));
        let data = Content::from_disk(data::tracks(vec![song]), permit, Vec::new());
        super::receive(
            self,
            self.browse.generation,
            self.source(),
            Update::Loaded(data),
        );
    }
}

/// What the disk has once this list has come for the Library's page.
#[cfg(all(test, feature = "probe"))]
pub(super) async fn through_disk(
    browse: &mut super::Browse,
    rows: Vec<featherplay_ytm::AlbumSummary>,
) -> Vec<featherplay_ytm::AlbumSummary> {
    use std::{future::ready, time::Duration};

    let home = std::env::var_os("FEATHERPLAY_HOME").unwrap();
    let dir = tempfile::TempDir::new_in(home).unwrap();
    let permit = LibraryCache::new(&featherplay_store::Paths::from_home(dir.path()));
    let cache = Cache {
        permit: permit.clone(),
        key: "0/123".into(),
        tab: Tab::Albums,
        read: false,
    };
    let read = LibraryRead::complete(rows);
    let visit: Visit<'_> = Some((cache, &mut |_| panic!("already showing a list")));
    let cards = |rows| data::cards(rows, HomeItem::Album);
    let mut list = list(visit, LibraryList::Albums, ready(Ok(read)), cards)
        .await
        .unwrap();
    assert!(list.accept_cache(Default::default(), |data, _| browse.mend(
        Tab::Albums,
        data,
        true
    )));
    assert!(task::writes_done(Duration::from_secs(10)).await);
    permit.load("0/123", LibraryList::Albums).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use featherplay_core::model::ArtistId;
    use featherplay_ytm::ArtistSummary;
    use proptest::{prop_assert, prop_assert_eq};

    #[tokio::test]
    async fn a_failed_first_music_page_keeps_web_rows_and_allows_retry() {
        use super::super::tests::saved_card;

        let web = WebLists {
            shows: vec![saved_card("MPSPPLSoundings123")],
            playlists: vec![saved_card("PLAfternoon123")],
            complete: true,
            ..WebLists::default()
        };
        for tab in [Tab::Podcasts, Tab::Playlists] {
            let (send, receive) = tokio::sync::oneshot::channel();
            let mut shown = None;
            let mut emit = |update| {
                let Update::Loaded(data) = update else {
                    panic!()
                };
                shown = Some(data);
            };
            let supplement = async {
                let Ok(MusicReply::Fallback(read, reply)) = receive.await else {
                    panic!("the Music failure dropped the web read")
                };
                reply.send(web.merge(read, tab == Tab::Podcasts)).unwrap();
            };
            let read = music(&Source::Unreachable, None, &mut emit, (tab, send));
            let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(2), async {
                tokio::join!(read, supplement)
            })
            .await
            .expect("waiting for the web list");
            assert!(matches!(result, Err(ApiError::Network(_))));
            let data = shown.unwrap();
            assert!(data.partial && data.cache.is_none());
            let Rows::Cards(rows) = &data.groups[0].rows else {
                panic!()
            };
            let expected = if tab == Tab::Podcasts {
                &web.shows
            } else {
                &web.playlists
            };
            assert_eq!(rows, &[HomeItem::Playlist(expected[0].clone())]);
        }
        for error in [
            ApiError::AuthExpired,
            ApiError::SignInRequired,
            ApiError::ConsentRequired,
        ] {
            assert_eq!(WebLists::music_rows(Err(error.clone())), Err(error));
        }
    }

    #[cfg(feature = "probe")]
    #[test]
    fn a_show_saved_before_visiting_podcasts_is_available_offline() {
        use super::super::{Saves, podcasts::Shows, tests::saved_card};
        use featherplay_ytm::PlaylistSummary;

        let dir = tempfile::TempDir::new_in(std::env::var_os("FEATHERPLAY_HOME").unwrap()).unwrap();
        let paths = featherplay_store::Paths::from_home(dir.path());
        let permit = LibraryCache::new(&paths);
        let name = LibraryList::Podcasts;
        let show = saved_card("MPSPPLSoundings123");
        let item = HomeItem::Playlist(show.clone());
        let mut saves = Saves::default();
        saves.note(&item, None, true, std::time::Instant::now());
        let done = saves.of([&item].into_iter());
        permit
            .save("0/123", name, &Vec::<PlaylistSummary>::new())
            .unwrap();
        for key in ["0/123", "0/456"] {
            let cache = Cache {
                permit: permit.clone(),
                key: key.into(),
                tab: Tab::Podcasts,
                read: false,
            };
            cache.lay::<PlaylistSummary>(name, &done);
            let reopened = LibraryCache::new(&paths);
            let shows = Shows::from_disk(&reopened, key);
            assert_eq!(shows.card(&show.id.0).map(Arc::as_ref), Some(&show));
        }
    }

    #[cfg(feature = "probe")]
    #[test]
    fn only_a_list_that_can_still_grow_offers_to_try_again() {
        use super::super::{Page, tests::still};

        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        for exhausted in [true, false] {
            let mut s = crate::probe::start("still-library", true).unwrap();
            assert!(s.library() == Page::Library);
            s.browse.finish_request();
            s.browse.tab = Tab::Podcasts;
            s.browse.content = Content::single(data::podcasts(vec![]));
            let task = s.transport.runtime.spawn(std::future::pending::<()>());
            s.browse.web.tasks.push((Tab::Podcasts, task));
            let short = Content {
                partial: true,
                ..Content::single(data::podcasts(vec![]))
            };
            let update = Update::Web(Tab::Podcasts, short, exhausted, playlist_grid(&mut s));
            let (generation, source) = (s.browse.generation, s.source());
            super::super::receive(&mut s, generation, source, update);
            assert_eq!(s.browse.content.partial, !exhausted);
            let rt = still(s, (1100., 760.));
            assert!(rt.find("library-first").is_some(), "missing Find podcasts");
            assert_eq!(rt.find("browse-retry").is_some(), !exhausted);
        }
    }

    #[cfg(feature = "probe")]
    #[test]
    fn the_whole_library_only_names_lists_that_can_still_grow() {
        use super::super::tests::{saved_card, still};

        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        for exhausted in [true, false] {
            let mut s = crate::probe::start("still-library", true).unwrap();
            s.browse.finish_request();
            s.browse.tab = Tab::All;
            s.browse.content = s.browse.shelves();
            for group in &mut s.browse.content.groups {
                group.fill = super::super::Fill::Ready;
            }
            for (tab, rows) in [
                (
                    Tab::Playlists,
                    data::playlists(vec![saved_card("PLAfternoon123")]),
                ),
                (Tab::Podcasts, data::podcasts(vec![])),
            ] {
                let task = s.transport.runtime.spawn(std::future::pending::<()>());
                s.browse.web.tasks.push((tab, task));
                let short = Content {
                    partial: true,
                    ..Content::single(rows)
                };
                let update = Update::Web(tab, short, exhausted, playlist_grid(&mut s));
                let (generation, source) = (s.browse.generation, s.source());
                super::super::receive(&mut s, generation, source, update);
            }
            assert_eq!(s.browse.content.partial, !exhausted);
            let rt = still(s, (1100., 760.));
            assert_eq!(rt.find("library-trouble").is_some(), !exhausted);
        }
    }

    #[cfg(feature = "probe")]
    #[test]
    fn saved_podcast_undo_after_refresh_still_excludes_the_backing_playlist() {
        use super::super::{podcasts::Shows, saves, tests::saved_card};
        use featherplay_ytm::PlaylistSummary;
        let mut s = crate::probe::start("still-podcast", true).unwrap();
        let saved = saved_card("MPSPPLSoundings123");
        let show = HomeItem::Playlist(saved.clone());
        let mut playlist = saved_card("PLSoundings123");
        playlist.owned = true;
        s.home.playlist_cards(
            &[HomeItem::Playlist(playlist.clone())],
            true,
            Some(std::time::Instant::now()),
        );
        assert_eq!(s.home.destinations().unwrap().rows.len(), 1);
        for on in [true, false, true] {
            saves::all_changed(&mut s, vec![(show.clone(), None)], on);
            assert!(s.home.destinations().unwrap().rows.is_empty());
            let mut data = Content::single(data::playlists(vec![playlist.clone()]));
            assert!(s.browse.accept_rows(&mut data, Some(Tab::Playlists)));
            assert_eq!(data.groups[0].rows.len(), 0, "backing playlist on {on}");
            if !on {
                let mut empty = Content::single(data::podcasts(vec![]));
                assert!(s.browse.accept_rows(&mut empty, Some(Tab::Podcasts)));
            }
        }

        let dir = tempfile::TempDir::new_in(std::env::var_os("FEATHERPLAY_HOME").unwrap()).unwrap();
        let permit = LibraryCache::new(&featherplay_store::Paths::from_home(dir.path()));
        let key = "0/123";
        permit
            .save(key, LibraryList::Podcasts, &vec![saved])
            .unwrap();
        let mut reopened = super::super::Browse::default();
        reopened.restore_shows(Shows::from_disk(&permit, key), false);
        for key in ["MPSPPLSoundings123", "PLSoundings123", "VLPLSoundings123"] {
            let id = featherplay_core::model::PlaylistId(key.into());
            let super::super::Detail::SavedShow(id, card) = reopened.playlist_detail(&id) else {
                panic!("lost the saved header for a shortcut after restart");
            };
            assert_eq!(id, card.id);
            assert_eq!(card.title, "Soundings");
        }
        let cache = Cache {
            permit: permit.clone(),
            key: key.into(),
            tab: Tab::Playlists,
            read: false,
        };
        let read = LibraryRead::complete(vec![playlist, saved_card("PLdifferent")]);
        let mut data = cards(Some(cache), LibraryList::Playlists, read, data::playlists);
        assert!(reopened.accept_rows(&mut data, Some(Tab::Playlists)));
        assert!(
            s.transport
                .runtime
                .block_on(task::writes_done(std::time::Duration::from_secs(3)))
        );
        let rows: Vec<PlaylistSummary> = permit.load(key, LibraryList::Playlists).unwrap();
        assert_eq!(rows, [saved_card("PLdifferent")]);
    }

    #[cfg(feature = "probe")]
    #[tokio::test]
    async fn a_confirmed_playlist_survives_the_first_empty_refresh_after_restart() {
        use super::super::{Browse, tests::saved_card};
        use featherplay_ytm::PlaylistSummary;
        use std::time::{Duration, Instant};

        for visited in [true, false] {
            let dir =
                tempfile::TempDir::new_in(std::env::var_os("FEATHERPLAY_HOME").unwrap()).unwrap();
            let paths = featherplay_store::Paths::from_home(dir.path());
            let key = "0/123";
            let name = LibraryList::Playlists;
            let cache = |permit: &LibraryCache| Cache {
                permit: permit.clone(),
                key: key.into(),
                tab: Tab::Playlists,
                read: true,
            };
            let saved = saved_card("PLSpokenEvents123");
            let song = saved_card("PLMusicFirst12");
            let reply = || LibraryRead::complete(vec![song.clone()]);
            let tab = Some(Tab::Playlists);
            let age = Duration::from_secs(8);
            let at = Instant::now() - age;
            let confirmed_at = std::time::SystemTime::now() - age;
            let permit = LibraryCache::new(&paths);
            let mut first = Browse::default();
            let item = HomeItem::Playlist(saved.clone());
            first.saves.note(&item, None, true, at);
            first.saves.record(
                permit.clone(),
                key.into(),
                [&item].into_iter(),
                confirmed_at,
            );
            if visited {
                first.asked = Some(at + Duration::from_secs(1));
                let mut before = cards(Some(cache(&permit)), name, reply(), data::playlists);
                assert!(first.accept_rows(&mut before, tab));
            }
            assert!(task::writes_done(Duration::from_secs(3)).await);
            drop(first);
            drop(permit);

            let permit = LibraryCache::new(&paths);
            let disk: Option<Vec<PlaylistSummary>> = permit.load(key, name);
            assert_eq!(disk, visited.then(|| vec![saved.clone(), song.clone()]));
            assert_eq!(
                confirmed::load(&permit, key),
                [(confirmed_at, saved.clone())]
            );
            let mut restarted = Browse::default();
            restarted.asked = Some(Instant::now());
            let mut preview = None;
            let result = cache(&permit)
                .load(&Source::Unreachable, &mut |update| {
                    let Update::Loaded(data) = update else {
                        unreachable!()
                    };
                    preview = Some(data);
                })
                .await;
            assert!(matches!(result, Err(ApiError::Network(_))));
            let mut preview = preview.unwrap();
            assert!(restarted.accept_rows(&mut preview, tab));
            assert_eq!(preview.groups[0].rows.len(), if visited { 2 } else { 1 });
            restarted.content = preview;
            let mut fresh = cards(Some(cache(&permit)), name, reply(), data::playlists);
            assert!(restarted.accept_rows(&mut fresh, tab));
            restarted.content.replace(fresh);
            let Rows::Cards(rows) = &restarted.content.groups[0].rows else {
                unreachable!()
            };
            assert_eq!(rows.len(), 2, "the first refresh erased a confirmed save");
            assert!(rows.iter().any(|row| row.id() == saved.id.0));
            assert!(task::writes_done(Duration::from_secs(3)).await);
            let disk: Vec<PlaylistSummary> = permit.load(key, name).unwrap();
            assert_eq!(disk, [saved, song]);
        }
    }

    fn artist(name: &str) -> ArtistSummary {
        ArtistSummary {
            id: ArtistId(name.into()),
            name: name.into(),
            thumbnail: None,
        }
    }

    proptest::proptest! {
        #[test]
        fn partial_lists_only_extend_what_is_shown(old in 0..15usize, new in 0..15usize) {
            let content = |n, label| {
                Content::single(data::cards(vec![artist(label); n], HomeItem::Artist))
            };
            let mut shown = content(old, "cached");
            let mut partial = content(new, "partial");
            partial.partial = true;
            shown.replace(partial);
            let Rows::Cards(cards) = &shown.groups[0].rows else { panic!() };
            prop_assert_eq!(cards.len(), old.max(new));
            if old == new && old != 0 {
                prop_assert_eq!(data::card_name(&cards[0]), "cached");
            }
            shown.replace(content(new, "complete"));
            prop_assert_eq!(shown.groups[0].rows.len(), new);
            prop_assert!(!shown.partial);
        }
    }

    #[cfg(feature = "probe")]
    #[tokio::test]
    async fn offline_visit_keeps_the_last_complete_list_until_its_login_is_revoked() {
        use featherplay_store::Paths;
        use std::{future::ready, time::Duration};

        let home = std::path::PathBuf::from(std::env::var_os("FEATHERPLAY_HOME").unwrap());
        assert!(home.is_absolute());
        std::fs::create_dir_all(&home).unwrap();
        let dir = tempfile::TempDir::new_in(home).unwrap();
        let permit = LibraryCache::new(&Paths::from_home(dir.path()));
        let visit = |read| Cache {
            permit: permit.clone(),
            tab: Tab::Artists,
            key: "0/123".into(),
            read,
        };
        let name = LibraryList::Artists;
        permit.save("", name, &vec![artist("other")]).unwrap();
        // The disk gets a list with what was done here since it was asked for.
        let mut browse = super::super::Browse::default();
        browse.asked = Some(std::time::Instant::now());
        for (id, on) in [("new", true), ("gone", false)] {
            let (item, now) = (HomeItem::Artist(artist(id)), std::time::Instant::now());
            browse.saves.note(&item, None, on, now);
        }
        for complete in [true, false] {
            let read = LibraryRead {
                rows: vec![
                    artist("gone"),
                    artist(if complete { "saved" } else { "partial" }),
                ],
                complete,
                error: (!complete).then_some(ApiError::ConsentRequired),
            };
            let mut content = list(
                Some((visit(false), &mut |_| panic!("already showing a list"))),
                name,
                ready(Ok(read)),
                |v| data::cards(v, HomeItem::Artist),
            )
            .await
            .unwrap();
            assert!(!content.preview);
            assert_eq!(content.consent_required, !complete);
            assert!(
                content.accept_cache(Default::default(), |data, _| browse.mend(
                    Tab::Artists,
                    data,
                    complete
                ))
            );
        }
        assert!(task::writes_done(Duration::from_secs(10)).await);
        let mut cached = None;
        let result = visit(true)
            .load(&Source::Unreachable, &mut |update| {
                let Update::Loaded(data) = update else {
                    panic!()
                };
                assert!(cached.replace(data).is_none());
            })
            .await;
        assert!(matches!(result, Err(ApiError::Network(_))));
        let mut data = cached.unwrap();
        assert!(data.preview);
        let Rows::Cards(cards) = &data.groups[0].rows else {
            panic!()
        };
        assert_eq!(
            cards,
            &["new", "saved"].map(|id| HomeItem::Artist(artist(id)))
        );
        permit.revoke();
        assert!(!data.accept_cache(Default::default(), |_, _| panic!("another login's list")));
    }
}
