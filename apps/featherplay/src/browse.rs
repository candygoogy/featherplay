//! Library, search results and catalog details. A request owns one immutable row
//! order, except for pages appended to a playlist. Sorting changes only the view.
mod ahead;
mod cache;
pub(crate) use cache::{playlist_grid, read_grid};
mod data;
pub(crate) mod flight;
mod liked;
pub(crate) mod listening;
mod marks;
pub(crate) mod notes;
mod plays;
pub(crate) mod podcasts;
pub(crate) mod recovery;
pub(crate) mod rows;
mod saves;
#[cfg(test)]
pub(crate) mod tests;
mod view;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;
use std::sync::Arc;
use std::time::Instant;

use featherplay_controller::catalog::{Catalog, Source};
use featherplay_controller::controller::{PlayingFrom, QueueAction};
use featherplay_controller::place::Place;
use featherplay_controller::playlist_edit::{Removed, remove_rows};
use featherplay_controller::playlist_tools::{self, PlaylistSort, SortDirection};
use featherplay_controller::task;
use featherplay_core::model::{AlbumId, ArtistId, PlaylistId, Track};
use featherplay_core::text::plain;
use featherplay_core::tr;
use featherplay_ytm::convert::{
    LIKED_VIDEOS, account_playlist, bare_playlist_id, podcast_playlist,
};
use featherplay_ytm::{
    ApiError, ArtistSummary, BrowseRef, HomeItem, Playlist, PlaylistPart, SearchFilter,
};
use rune::TextEdit;
use tokio::task::JoinHandle;

use crate::ui::parts::list::Now;
use crate::{Page, State};
pub(crate) use ahead::{OwnerCheck, poll, watch_card, watch_place};
pub(crate) use data::card_id;
use data::{Content, Fill, Rows, Toggle, VideoSource};
pub(crate) use liked::{liked_is_open, open_videos, rated, showing_videos};
pub(crate) use saves::{Saves, changed, confirmed};
#[cfg(feature = "probe")]
pub(crate) use view::Book;
#[cfg(feature = "probe")]
pub(crate) use view::preview_folders;
pub(crate) use view::{
    Layout, Room, can_find, carried, close_sort, folders_changed, loading_rows, of_songs, pick_key,
    prepare_folder, sleeve, view, waited,
};
pub(crate) use view::{library_busy, offers_removal, remove, removes, save, wait, waits};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    /// The first rows of every kind of card, one kind after another.
    #[default]
    All,
    Playlists,
    Albums,
    Artists,
    /// Songs has two lists: the liked ones, and those saved to the library.
    Liked,
    Songs,
    Podcasts,
}

impl Tab {
    /// What All is put together from, in its order.
    const SHELVES: [Self; 4] = [Self::Playlists, Self::Albums, Self::Artists, Self::Podcasts];

    fn songs(self) -> bool {
        matches!(self, Self::Liked | Self::Songs)
    }
}

#[derive(Clone, PartialEq)]
enum Detail {
    Playlist(PlaylistId),
    SavedShow(PlaylistId, Arc<featherplay_ytm::PlaylistSummary>),
    Episode(
        featherplay_core::model::TrackId,
        Option<Arc<featherplay_core::model::ShowRef>>,
    ),
    ArtistList(PlaylistId, Arc<ArtistSummary>),
    Album(AlbumId),
    Artist(ArtistId),
    Releases(Arc<Discography>),
}

// A selected service chip links to *deselecting* its kind. Keep the artist's
// original links instead, so a change of sort cannot lose the selected shelf.
#[derive(Clone, PartialEq)]
struct Discography {
    artist: String,
    kinds: Vec<(&'static str, BrowseRef)>,
    selected: usize,
    sort: Option<BrowseRef>,
}

impl Discography {
    fn title(&self) -> &'static str {
        self.kinds[self.selected].0
    }

    fn target(&self) -> &BrowseRef {
        self.sort.as_ref().unwrap_or(&self.kinds[self.selected].1)
    }
}

#[derive(Clone, PartialEq)]
enum Request {
    Library(Tab),
    Search(String, SearchFilter),
    List(Detail),
}

#[derive(Default)]
pub(crate) struct Browse {
    pub(crate) episodes: featherplay_core::player::EpisodeProgress,
    listening: Option<Box<listening::Listening>>,
    pub(crate) episode_related: bool,
    playing_episode: Option<featherplay_core::model::TrackId>,
    show_queue: Option<Box<podcasts::Following>>,
    chapters: podcasts::Chapters,
    /// Backing playlist ids already listed under Podcasts.
    pub(crate) saved_shows: podcasts::Shows,
    ahead: ahead::Pages,
    /// What opened this visit, even if its list is retried or the song covers it.
    card_cover: Option<Arc<view::CardCover>>,
    flight: Option<flight::Flight>,
    tab: Tab,
    search: Option<(String, SearchFilter)>,
    /// A search started by Find podcasts in the empty library.
    pub(crate) podcast_search: bool,
    // Completed tabs of the current search only. Move rows back and forth
    // rather than duplicating tracks or refetching on every chip press.
    search_tabs: Vec<(SearchFilter, Content)>,
    // Subscription writes may outlive their page. Index by the channel
    // receiving the write, which need not be the artist's browse id.
    subscriptions: std::collections::HashMap<ArtistId, (bool, bool)>,
    detail: Option<Detail>,
    // Edits and in-place Library refreshes retire row handlers but keep the viewport.
    pub(crate) visit: u64,
    generation: u64,
    /// Only First from this request makes the displayed songs its prefix.
    received_first: bool,
    web: cache::Web,
    task: Option<JoinHandle<()>>,
    /// Signed-out YouTube video search for the open Videos tab.
    videos_task: Option<JoinHandle<()>>,
    source: Option<Arc<Source>>,
    /// When what is on its way was asked for.
    asked: Option<Instant>,
    content: Content,
    error: Option<ApiError>,
    /// What went wrong the last time, while it is tried again.
    tried: Option<ApiError>,
    order: Order,
    // Lists of this visit to the Library, by kind. They move between All and
    // their own page, so a kind that was read is there at once. It is read
    // again all the same: likes, saves and deletions do not reach these.
    kept: Vec<(Tab, Rows)>,
    /// The order and the words of a Library that is gone back to.
    came: Option<Left>,
    pub(crate) shelf: view::Shelf,
    pub(crate) covers: view::Covers,
    liked: liked::Liked,
    pub(crate) saves: saves::Saves,
    /// Albums that are being saved or taken out, whatever page is open.
    saving: HashSet<PlaylistId>,
    /// The cards that are being taken out of the library, or put back.
    removal: Option<view::Removal>,
    /// The messages whose button puts cards back into the library.
    undo: Vec<view::Offer>,
    /// The message that the last removal took nothing out.
    refused: Option<u64>,
    /// What the account answers in the pictures and the tests.
    #[cfg(feature = "probe")]
    pub(crate) pretend: Option<Arc<std::sync::Mutex<view::Book>>>,
    // Older writes can fail while a newer removal is waiting for Undo.
    removals: HashMap<u64, Removed<Track>>,
    // A playlist may still be filling its queue after leaving the page.
    playing: Option<Playing>,
}

struct Playing {
    generation: u64,
    play: u64,
    mix: bool,
    from: PlayingFrom,
    background: Option<JoinHandle<()>>,
}

impl Drop for Playing {
    fn drop(&mut self) {
        if let Some(task) = &self.background {
            task.abort();
        }
    }
}

impl Drop for Browse {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
        if let Some(task) = &self.videos_task {
            task.abort();
        }
    }
}

/// How the Library was left.
#[derive(Clone)]
struct Left {
    folder: Option<featherplay_store::folders::FolderId>,
    first_seen: [u8; 4],
    shelves: HashMap<usize, usize>,
    hide_played: bool,
    sort: PlaylistSort,
    direction: SortDirection,
    find: String,
}

/// The lists that open under the tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Open {
    Kinds,
    Sort,
    Size,
}

#[derive(Default)]
struct Order {
    /// In All, kinds first drawn together keep tab order. Later ones follow.
    first_seen: std::cell::Cell<[u8; 4]>,
    /// First card of each horizontal shelf, independent of the current stride.
    shelves: HashMap<usize, usize>,
    find: TextEdit,
    /// The Library's field is out, also while it is empty.
    finding: bool,
    hide_played: bool,
    sort: PlaylistSort,
    open: Option<Open>,
    direction: SortDirection,
    shown: Option<Vec<usize>>,
    /// The same for each kind in All.
    sections: Vec<Vec<usize>>,
    revision: u64,
    gap: Option<Box<rows::Gap>>,
}

impl Order {
    fn hides_played(&self) -> bool {
        self.hide_played && self.find.text.trim().is_empty()
    }

    fn rebuild(&mut self, data: &Content) {
        self.gap = None;
        self.revision = self.revision.wrapping_add(1);
        let query = self.find.text.trim();
        self.sections.clear();
        if data.all {
            let visible = |g: &data::Group| g.rows.visible(query, self.sort, self.direction);
            self.sections = data.groups.iter().map(visible).collect();
            self.shown = None;
            return;
        }
        self.shown = if playlist_tools::shows_own_order(query, self.sort, self.direction) {
            None
        } else {
            data.groups
                .first()
                .map(|g| g.rows.visible(query, self.sort, self.direction))
        };
    }

    fn index(&self, slot: usize) -> Option<usize> {
        match &self.shown {
            Some(indices) => indices.get(slot).copied(),
            None => Some(slot),
        }
    }

    fn index_in(&self, group: usize, slot: usize) -> Option<usize> {
        match self.sections.get(group) {
            Some(indices) => indices.get(slot).copied(),
            None => self.index(slot),
        }
    }
}

impl Browse {
    /// Keep a continuation's advice even when we already have a longer list.
    fn accept_rows(&mut self, data: &mut Content, tab: Option<Tab>) -> bool {
        let fresh = !data.partial && !data.preview && !tab.is_some_and(|tab| self.web.pending(tab));
        if !data.accept_cache(self.saved_shows.clone(), |data, saved| {
            if !saved.is_empty() {
                self.saves
                    .restore(saved, self.asked.unwrap_or_else(Instant::now));
            }
            tab.map_or_else(Vec::new, |tab| self.mend(tab, data, fresh))
        }) {
            return false;
        }
        if let Some(Tab::Podcasts | Tab::Playlists) = tab {
            self.separate_shows(data, tab == Some(Tab::Podcasts));
        }
        if data.consent_required {
            self.error = Some(ApiError::ConsentRequired);
        }
        true
    }

    pub(crate) fn loading(&self) -> bool {
        self.task.is_some() || self.videos_task.is_some()
    }

    fn search_complete(&self) -> bool {
        !self.loading()
            && self.error.is_none()
            && !self.content.partial
            && self
                .content
                .videos
                .as_ref()
                .is_none_or(data::Videos::complete)
    }

    /// Play in the header can work while later pages are still coming.
    pub(crate) fn can_play(&self) -> bool {
        self.content
            .groups
            .first()
            .and_then(|group| group.rows.tracks())
            .is_some_and(|tracks| !tracks.is_empty() && self.order.index(0).is_some())
    }

    fn pick(&self, group: usize, index: usize) -> Pick {
        Pick {
            generation: self.generation,
            revision: self.order.revision,
            group,
            index,
        }
    }

    fn current(&self, pick: Pick) -> bool {
        pick.generation == self.generation && pick.revision == self.order.revision
    }

    /// Where the page came from, while its login is still the one that is used.
    fn writes(&self, catalog: &Catalog) -> Option<Arc<Source>> {
        let source = self.source.as_ref()?;
        catalog.accepts_write(source).then(|| source.clone())
    }

    fn finish_visit(&mut self) {
        self.finish_request();
        self.visit = self.generation;
        self.card_cover = None;
        self.flight = self.flight.take().filter(|f| f.back);
        self.content = Content::default();
        self.shelf.leave();
    }

    fn finish_request(&mut self) {
        self.web.cancel(&mut self.content);
        self.received_first = false;
        self.removals.clear();
        self.order.gap = None;
        self.order.open = None;
        if let Some(task) = self.task.take() {
            if let Some(play) = &mut self.playing
                && play.generation == self.generation
            {
                play.background = Some(task);
            } else if let Some(q) = &mut self.show_queue
                && q.page_read == Some(self.generation)
            {
                // The queue is still waiting for this show's next page.
                q.task = Some(task);
            } else {
                task.abort();
            }
        }
        if let Some(task) = self.videos_task.take() {
            task.abort();
        }
        // Posted callbacks can already be in the UI queue when abort runs.
        self.generation = self.generation.wrapping_add(1);
        self.error = None;
        self.tried = None;
        self.source = None;
    }

    fn reorder(&mut self) {
        if self
            .show_queue
            .as_ref()
            .is_some_and(|q| q.order_changed(self))
        {
            self.show_queue = None;
        }
        self.order.rebuild(&self.content);
        self.arrange_folders();
        if self.content.podcast
            && self.order.hides_played()
            && let Some(tracks) = self.content.groups.first().and_then(|g| g.rows.tracks())
        {
            let shown = self
                .order
                .shown
                .get_or_insert_with(|| (0..tracks.len()).collect());
            shown.retain(|&i| {
                self.playing_episode.as_ref() == Some(&tracks[i].id)
                    || !self.episodes.played(&tracks[i].id)
            });
        }
    }

    pub(crate) fn episode_changed(&mut self, current: Option<&Track>) {
        let id = current
            .filter(|t| t.video_type == featherplay_core::model::VideoType::Episode)
            .map(|t| &t.id);
        if self.playing_episode.as_ref() != id {
            self.listening = None;
            self.playing_episode = id.cloned();
            self.refresh_played();
        }
    }

    pub(crate) fn refresh_played(&mut self) {
        if self.content.podcast && self.order.hides_played() {
            self.reorder();
        }
    }

    /// A card that is no more, on whatever page it stands.
    pub(crate) fn drop_card(&mut self, id: &str) {
        if self.saves.gone(id) {
            return self.playlists_changed();
        }
        let id = bare_playlist_id(id);
        let shown = self.content.groups.iter_mut().map(|g| &mut g.rows);
        for rows in shown.chain(self.kept.iter_mut().map(|(_, rows)| rows)) {
            if let Rows::Cards(items) = rows {
                items.retain(|item| bare_playlist_id(data::card_id(item)) != id);
            }
        }
        self.reorder();
    }

    /// The cards of the page, as they can still be found on it.
    pub(crate) fn cards_here(&self) -> HashSet<&str> {
        let cards = self.content.groups.iter().filter_map(|g| match &g.rows {
            Rows::Cards(items) => Some(items),
            _ => None,
        });
        let ids = cards.flatten().map(data::card_id);
        ids.map(bare_playlist_id).collect()
    }

    /// Put away the lists that are shown.
    fn keep_lists(&mut self) {
        let content = std::mem::take(&mut self.content);
        let own = [self.tab];
        let tabs = if content.all { &Tab::SHELVES[..] } else { &own };
        for (&tab, group) in tabs.iter().zip(content.groups) {
            if group.rows.len() != 0 || group.fill.known() {
                self.kept.retain(|(kept, _)| *kept != tab);
                self.kept.push((tab, group.rows));
            }
        }
    }

    fn take_kept(&mut self, tab: Tab) -> Option<Rows> {
        let at = self.kept.iter().position(|(kept, _)| *kept == tab)?;
        Some(self.kept.swap_remove(at).1)
    }

    /// All, with the lists that are there. Every one is waited for.
    fn shelves(&mut self) -> Content {
        let groups = Tab::SHELVES.map(|tab| match self.take_kept(tab) {
            Some(rows) => data::Group::shelf(tab, rows, Fill::Refreshing),
            None => data::Group::shelf(tab, Rows::Cards(Vec::new()), Fill::Waiting),
        });
        Content {
            all: true,
            groups: groups.into(),
            ..Content::default()
        }
    }

    fn request(&self, page: Page) -> Option<Request> {
        match page {
            Page::Library => Some(Request::Library(self.tab)),
            Page::Search => self
                .search
                .as_ref()
                .map(|(q, f)| Request::Search(q.clone(), *f)),
            Page::List => self.detail.clone().map(Request::List),
            _ => None,
        }
    }
}

/// Even a reused page gets a new generation and source handle, so going
/// Back cannot revive a stale handler or row selection.
pub(crate) struct Visit {
    pub page: Page,
    visit: u64,
    route: Option<Request>,
    explore: Option<crate::home::Tab>,
    pub(crate) stats: Option<crate::stats::Position>,
    shelf: Option<Left>,
    spot: crate::scene::Spot,
}

impl Visit {
    pub(crate) fn is_playlist(&self, id: &PlaylistId) -> bool {
        matches!(&self.route, Some(Request::List(d)) if d.is_playlist(id))
    }

    /// Whether the library shows this playlist, also under the song.
    pub(crate) fn shows_playlist(s: &State, id: &PlaylistId) -> bool {
        matches!(s.browse.request(s.library()), Some(Request::List(d)) if d.is_playlist(id))
    }

    pub fn capture(s: &State) -> Self {
        Self {
            page: s.page,
            visit: s.browse.visit,
            route: s.browse.request(s.page),
            explore: (s.page == Page::Explore).then(|| s.home.tab.clone()),
            stats: (s.page == Page::Stats).then(|| s.stats.position()),
            shelf: matches!(s.page, Page::Library | Page::List | Page::Search).then(|| Left {
                folder: s.browse.shelf.folder.clone(),
                first_seen: s.browse.order.first_seen.get(),
                shelves: s.browse.order.shelves.clone(),
                hide_played: s.browse.order.hide_played,
                sort: s.browse.order.sort,
                direction: s.browse.order.direction,
                find: s.browse.order.find.text.to_string(),
            }),
            spot: s.scene.spot(),
        }
    }

    /// Whether the library still holds this page under the song.
    pub(crate) fn is_under(&self, s: &State) -> bool {
        let page = s.library();
        s.scene.loaded()
            && self.page == page
            && self.route == s.browse.request(page)
            && (page != Page::Explore || self.explore.as_ref() == Some(&s.home.tab))
    }

    pub(crate) fn spot(&self) -> crate::scene::Spot {
        self.spot.clone()
    }

    pub fn restore(self, b: &mut Browse, bar_top: f32) -> (Page, Option<crate::home::Tab>) {
        b.flight = b
            .flight
            .take()
            .and_then(|flight| flight.restore(&self, bar_top));
        b.ahead.revisiting = matches!(self.page, Page::List | Page::Search).then_some(self.visit);
        b.came = self.shelf;
        match self.route {
            Some(Request::List(detail)) => b.detail = Some(detail),
            Some(Request::Library(tab)) => b.tab = tab,
            Some(Request::Search(query, filter)) => b.search = Some((query, filter)),
            None if self.page == Page::Search => b.search = None,
            None => {}
        }
        (self.page, self.explore)
    }
}

pub(crate) fn reset(s: &mut State) {
    // Don't reuse a generation even across a sign-out followed by sign-in.
    let generation = s.browse.generation.wrapping_add(1);
    *s.browse = Browse::default();
    s.browse.generation = generation;
    s.browse.visit = generation;
}

/// The Library's kinds in the order of its tabs, whichever arrives first.
#[cfg(all(test, feature = "probe"))]
pub(crate) fn in_tab_order(s: &State) {
    s.browse.order.first_seen.set([1; 4]);
}

pub(crate) fn enter(s: &mut State, page: Page) {
    let b = &mut s.browse;
    b.covers.visit();
    b.leave_search(&s.transport.catalog);
    b.kept.clear();
    b.order = Order::default();
    b.shelf.folder = None;
    if let Some(left) = b
        .came
        .take()
        .filter(|_| matches!(page, Page::Library | Page::List | Page::Search))
    {
        b.shelf.folder = left.folder;
        b.order.first_seen.set(left.first_seen);
        b.order.shelves = left.shelves;
        b.order.hide_played = left.hide_played;
        b.order.sort = left.sort;
        b.order.direction = left.direction;
        b.order.finding = !left.find.is_empty();
        b.order.find = TextEdit::new(left.find);
    }
    liked::enter(s);
    start(s, page, false);
}

pub(crate) fn liked(s: &mut State) {
    open(s, Detail::Playlist(PlaylistId("LM".into())));
}

pub(crate) fn library(s: &mut State) {
    library_tab(s, Tab::All);
}

fn library_tab(s: &mut State, tab: Tab) {
    if s.page == Page::Library {
        s.dismiss_overlays();
        crate::search::page_changed(s);
        select_library(s, tab);
    } else {
        s.navigate_with(Page::Library, |b| b.tab = tab);
    }
}

/// Another kind, on the same page: its tools stay where they are.
fn select_library(s: &mut State, tab: Tab) {
    if s.browse.tab == tab {
        refresh(s);
        return;
    }
    s.clear_forward();
    let b = &mut s.browse;
    b.keep_lists();
    b.order.first_seen.set([0; 4]);
    b.shelf.reset_place();
    b.tab = tab;
    b.shelf.folder = None;
    b.order.find = Default::default();
    b.order.finding = false;
    if !view::sorts(tab, b.order.sort) {
        b.order.sort = PlaylistSort::default();
        b.order.direction = SortDirection::default();
    }
    if b.writes(&s.transport.catalog).is_none() {
        b.kept.clear();
    }
    if tab == Tab::All {
        b.content = b.shelves();
    } else if let Some(rows) = b.take_kept(tab) {
        b.content = Content {
            preview: true,
            ..Content::single(rows)
        };
    }
    start(s, Page::Library, true);
    s.browse.reorder();
}

/// The Library's field has to be out before it can have the focus.
pub(crate) fn open_find(s: &mut State) {
    if matches!(s.library(), Page::Library | Page::List) {
        s.browse.order.finding = true;
        if s.browse.has_folders() {
            s.browse.reorder();
        }
        s.browse.shelf.seeks();
    }
}

/// Whether the library shows this place, also under the song.
pub(crate) fn showing_place(s: &State, place: &Place) -> bool {
    if s.library() == Page::Library {
        return s.browse.tab == Tab::Songs && *place == Place::SavedSongs;
    }
    if s.library() != Page::List {
        return false;
    }
    match (s.browse.detail.as_ref(), place) {
        (
            Some(Detail::Playlist(a) | Detail::SavedShow(a, _) | Detail::ArtistList(a, _)),
            Place::Playlist(b),
        ) => a == b,
        (Some(Detail::Album(a)), Place::Album(b)) => a == b,
        (Some(Detail::Artist(a)), Place::Artist(b)) => a == b,
        _ => false,
    }
}

/// Whether the person is looking at this place, so that a menu has no use for a
/// link to it.
pub(crate) fn at_place(s: &State, place: &Place) -> bool {
    s.library_live() && showing_place(s, place)
}

/// A discography starts with a title. Other detail pages lead with artwork.
pub(crate) fn titled(s: &State) -> bool {
    matches!(s.browse.detail, Some(Detail::Releases(_)))
}

/// Liked songs, with either of its lists.
pub(crate) fn showing_liked(s: &State) -> bool {
    s.library() == Page::List && liked_is_open(s)
}

/// What a playlist is called here. The service has names of its own for what was
/// liked, which this app calls the same everywhere.
pub(crate) fn list_name<'a>(id: &PlaylistId, title: &'a str) -> Cow<'a, str> {
    plain(list_title(id, title))
}

fn list_title<'a>(id: &PlaylistId, title: &'a str) -> &'a str {
    match bare_playlist_id(&id.0) {
        "LM" => tr!("Liked songs"),
        LIKED_VIDEOS => tr!("Liked videos"),
        _ => title,
    }
}

/// The page that songs of these rows are played from.
fn place_of(s: &State, rows: &Rows) -> Option<Place> {
    let b = &s.browse;
    match (rows, s.library(), b.detail.as_ref()) {
        _ if showing_videos(s) => Some(Place::Playlist(PlaylistId(LIKED_VIDEOS.into()))),
        (Rows::Playlist(p), _, _) => Some(Place::Playlist(p.summary.id.clone())),
        (_, Page::List, Some(Detail::Album(id))) => Some(Place::Album(id.clone())),
        (_, Page::List, Some(Detail::Artist(id))) => Some(Place::Artist(id.clone())),
        (_, Page::Library, _) if b.tab == Tab::Liked => {
            Some(Place::Playlist(PlaylistId("LM".into())))
        }
        (_, Page::Library, _) if b.tab == Tab::Songs => Some(Place::SavedSongs),
        _ => None,
    }
}

/// Whether what plays was started from the list on this page. Its button then
/// stops it and goes on with it, and does not begin it again.
fn plays(s: &State) -> Now {
    let from = s.player.as_deref().filter(|p| p.current.is_some());
    let Some((player, from)) = from.and_then(|p| Some((p, p.queue.playing_from.page.as_ref()?)))
    else {
        return Now::No;
    };
    let rows = s.browse.content.groups.first().map(|group| &group.rows);
    let here = match (from, rows.and_then(|rows| place_of(s, rows))) {
        // The service writes the id of one list in two ways.
        (Place::Playlist(a), Some(Place::Playlist(b))) => {
            bare_playlist_id(&a.0) == bare_playlist_id(&b.0)
        }
        (from, here) => Some(from) == here.as_ref(),
    };
    match (here, player.playing) {
        (false, _) => Now::No,
        (true, true) => Now::Playing,
        (true, false) => Now::Paused,
    }
}

/// The word and the picture of the button that plays this page, and what it does.
fn play_all(s: &State, first: Pick) -> (String, bool, impl Fn(&mut State) + 'static + use<>) {
    let now = plays(s);
    let word = s.tr(if now == Now::Playing { "Pause" } else { "Play" });
    let act = move |s: &mut State| {
        if plays(s) == Now::No {
            first.activate(s, Action::All);
        } else {
            s.send(featherplay_controller::controller::Action::Toggle);
        }
    };
    (word, now == Now::Playing, act)
}

pub(crate) fn refresh(s: &mut State) {
    let page = s.library();
    if s.browse.content.all {
        for group in &mut s.browse.content.groups {
            group.fill = group.fill.refresh();
        }
    }
    // A page with nothing on it stays as it is until there is something.
    let nothing = s.browse.content.groups.iter().all(|g| g.rows.len() == 0);
    start(s, page, page == Page::Library || nothing);
}

/// Retry just the missing kinds. The other answers stay on the page.
fn retry_shelves(s: &mut State) {
    let b = &mut s.browse;
    if b.loading() || !b.content.all || s.library() != Page::Library {
        return;
    }
    if matches!(s.browse.source.as_deref(), Some(Source::Unreachable)) {
        s.send(featherplay_controller::controller::Action::Reconnect);
    }
    for group in &mut s.browse.content.groups {
        if group.fill.broken() {
            group.fill = group.fill.refresh();
        }
    }
    start(s, Page::Library, true);
}

/// A write to the songs still needs a fresh read. Leave the old rows in place
/// until the first page arrives, even if the request fails.
pub(crate) fn refresh_playlist(s: &mut State) {
    if s.library() == Page::List {
        start(s, Page::List, true);
    } else {
        refresh(s);
    }
}

#[cfg(any(feature = "perf-harness", feature = "probe"))]
pub(crate) fn perf_ready(s: &State) -> Result<bool, String> {
    let b = &s.browse;
    if b.error.is_some() || b.content.partial {
        return Err("Catalog page failed to load completely".into());
    }
    Ok(b.source.is_some() && !b.loading())
}

/// Script numbers are independent of the order of tabs in the window.
#[cfg(any(
    all(feature = "perf-harness", not(feature = "probe")),
    all(test, feature = "probe")
))]
pub(crate) fn perf_library(s: &mut State, index: usize) -> bool {
    s.browse.tab = match index {
        0 => Tab::Liked,
        1 => Tab::Songs,
        2 => Tab::Playlists,
        3 => Tab::Albums,
        4 => Tab::Artists,
        5 => Tab::Podcasts,
        6 => Tab::All,
        _ => return false,
    };
    if s.page == Page::Library {
        enter(s, Page::Library);
    } else {
        s.navigate(Page::Library);
    }
    true
}

#[cfg(all(feature = "perf-harness", not(feature = "probe")))]
pub(crate) fn perf_play(s: &mut State, slot: usize) -> Option<featherplay_core::model::TrackId> {
    let b = &s.browse;
    let (group, tracks) = b
        .content
        .groups
        .iter()
        .enumerate()
        .find_map(|(i, g)| Some((i, g.rows.tracks()?)))?;
    let index = b.order.index(slot)?;
    let id = tracks.get(index)?.id.clone();
    b.pick(group, index).activate(s, Action::Play);
    Some(id)
}

pub(crate) fn search(s: &mut State, query: String) {
    search_filtered(s, query, SearchFilter::All);
}

pub(crate) fn query(s: &State) -> Option<&str> {
    s.browse.search.as_ref().map(|(query, _)| query.as_str())
}

pub(crate) fn search_filter(s: &State) -> Option<SearchFilter> {
    if s.page != Page::Search {
        return None;
    }
    s.browse.search.as_ref().map(|(_, filter)| *filter)
}

pub(crate) fn search_filtered(s: &mut State, query: String, filter: SearchFilter) {
    let q = query.trim();
    if q.is_empty() {
        return;
    }
    if s.page == Page::Search && self::query(s) == Some(q) {
        select_filter(s, filter);
        crate::search::page_changed(s);
    } else {
        s.navigate_with(Page::Search, |b| b.search = Some((q.to_owned(), filter)));
    }
}

fn select_filter(s: &mut State, filter: SearchFilter) {
    let b = &mut s.browse;
    let Some((_, current)) = &mut b.search else {
        return;
    };
    if *current == filter {
        return;
    }
    let previous = std::mem::replace(current, filter);
    b.ahead.filter = Some(filter);
    // The outgoing list keeps its live position and opacity until it is gone.
    b.shelf.coming = Default::default();
    b.shelf.coming.turn(view::search_side(previous, filter));
    if let Some(source) = b.writes(&s.transport.catalog) {
        if b.search_complete() {
            b.search_tabs
                .push((previous, std::mem::take(&mut b.content)));
        }
        if let Some(index) = b.search_tabs.iter().position(|(tab, _)| *tab == filter) {
            b.ahead.enter(None);
            b.finish_visit();
            b.source = Some(source);
            b.content = b.search_tabs.swap_remove(index).1;
            b.reorder();
            return;
        }
    } else {
        b.search_tabs.clear();
    }
    // Taking the old answer leaves an empty page. A different filter is
    // still a new visit, just like a switch to an already loaded answer.
    start(s, Page::Search, false);
}

impl State {
    pub(crate) fn open_item(&mut self, item: HomeItem) {
        let detail = match item {
            HomeItem::Track(track) => {
                self.pick_song(track, self.source());
                return;
            }
            HomeItem::Artist(a) => Detail::Artist(a.id),
            HomeItem::Album(a) => Detail::Album(a.id),
            HomeItem::Playlist(p) => self.browse.playlist_detail(&p.id),
        };
        open(self, detail);
    }
}

/// A linked name in the player, outside the page that is being replaced.
pub(crate) fn open_credit(s: &mut State, tx: &mut rune::Tx, place: Place) {
    open_place(s, place);
    if s.page == Page::List && tx.focus_visible() {
        s.scene.focus_play(tx);
    }
}

pub(crate) fn open_place(s: &mut State, place: Place) {
    match place {
        Place::Playlist(id) => {
            let detail = s.browse.playlist_detail(&id);
            open(s, detail)
        }
        Place::Album(id) => open(s, Detail::Album(id)),
        Place::Artist(id) => open(s, Detail::Artist(id)),
        Place::History => s.navigate(Page::History),
        Place::SavedSongs => library_tab(s, Tab::Songs),
    }
}

pub(crate) fn open_episode(s: &mut State, id: featherplay_core::model::TrackId) {
    open(s, Detail::Episode(id, None));
}

pub(crate) fn episode_details(s: &mut State, track: Track) {
    let show = track.episode.and_then(|e| e.show.clone());
    open(s, Detail::Episode(track.id, show));
}

fn open(s: &mut State, detail: Detail) {
    if matches!(&detail, Detail::Playlist(id) if s.browse.saves.gone(&id.0)) {
        return;
    }
    // Reselecting a sidebar shortcut should close the drawer without
    // restarting the read, scrolling to the top or changing either stack.
    if s.page == Page::List && s.browse.detail.as_ref() == Some(&detail)
        || liked::same_page(s, &detail)
    {
        s.dismiss_overlays();
        crate::search::page_changed(s);
        return;
    }
    s.navigate_with(Page::List, |b| b.detail = Some(detail));
}

/// The account sends the first list of the Library's All again, not as it was.
#[cfg(feature = "probe")]
pub(crate) fn synced(s: &mut State, change: impl FnOnce(&mut Vec<HomeItem>)) {
    let Rows::Cards(items) = &s.browse.content.groups[0].rows else {
        panic!("no cards");
    };
    let mut items = items.clone();
    change(&mut items);
    let never = std::future::pending::<()>();
    s.browse.task = Some(s.transport.runtime.spawn(never));
    let mut content = Content::default();
    let rows = Rows::Cards(items);
    let group = data::Group::shelf(Tab::Playlists, rows, Fill::Ready);
    content.groups.push(group);
    let (visit, source) = (s.browse.generation, s.source());
    receive(s, visit, source, Update::Shelf(0, content));
    if let Some(task) = s.browse.task.take() {
        task.abort();
    }
}

/// A short saved list with local artwork, including both automatic feeds.
#[cfg(feature = "probe")]
pub(crate) fn preview_shows(s: &mut State) -> Result<(), String> {
    let source = s.source();
    let Source::Fixtures(demo) = &*source else {
        return Err("Missing fixtures".into());
    };
    let show = demo
        .playlist(&PlaylistId("MPSPPLSoundings".into()))
        .map_err(|e| e.to_string())?;
    let covers = demo.library_playlists().map_err(|e| e.to_string())?;
    let mut feeds = demo.library_podcasts().map_err(|e| e.to_string())?;
    feeds.retain(|p| account_playlist(&p.id.0));
    for (feed, art) in feeds.iter_mut().zip(covers) {
        feed.thumbnail = art.thumbnail;
    }
    feeds.push(show.summary);
    let b = &mut s.browse;
    b.finish_request();
    b.source = Some(source);
    b.tab = Tab::Podcasts;
    b.content = Content::single(data::podcasts(feeds));
    b.reorder();
    Ok(())
}

/// A page as it is on a bad day.
#[cfg(feature = "probe")]
pub(crate) fn preview(s: &mut State, what: &str) -> Result<(), String> {
    let b = &mut s.browse;
    if let Some(task) = b.task.take() {
        task.abort();
    }
    b.tried = None;
    b.error = match what {
        "offline" => Some(ApiError::Network("error sending request".into())),
        "failed" => Some(ApiError::Parse("cut short".into())),
        "out" => {
            s.signed_in = false;
            Some(ApiError::SignInRequired)
        }
        "ended" => Some(ApiError::AuthExpired),
        "waits" => {
            b.task = Some(s.transport.runtime.spawn(std::future::pending()));
            None
        }
        "empty" => None,
        // Hold the second answer for an offscreen film, then post it on cue.
        "videos-wait" | "videos-fail" | "videos-only" | "videos-ready" | "videos-music-fail" => {
            let f = s.transport.catalog.fixtures().ok_or("No fixtures")?;
            let videos = b.content.videos.as_mut().ok_or("Open Videos first")?;
            let mut music = f.radio().map_err(|e| e.to_string())?;
            music.truncate(if what == "videos-only" { 0 } else { 2 });
            *videos = data::Videos::loading();
            let answer = if what == "videos-music-fail" {
                Err(ApiError::Network("offline".into()))
            } else {
                Ok(music)
            };
            b.content.groups = videos.answer(VideoSource::Music, answer);
            if what != "videos-wait" {
                let answer = if what == "videos-fail" {
                    Err(ApiError::Network("offline".into()))
                } else {
                    f.search_youtube_videos()
                };
                b.content.groups = videos.answer(VideoSource::YouTube, answer);
            }
            b.reorder();
            return Ok(());
        }
        "partly" => {
            b.content.partial = true;
            if let Some(Rows::Playlist(p)) = b.content.groups.first_mut().map(|g| &mut g.rows) {
                p.summary.count = Some(23);
            }
            return Ok(());
        }
        // One of a few is a video that isn't music, and two of them are gone.
        "gone" => {
            if let Some(Rows::Playlist(p)) = b.content.groups.first_mut().map(|g| &mut g.rows) {
                p.tracks.truncate(4);
                p.entries.truncate(4);
                p.added.truncate(4);
                p.gone = 2;
                if let Some(video) = p.tracks.get_mut(1) {
                    video.title = "A walk through the old town in the rain".into();
                    video.video_type = featherplay_core::model::VideoType::UserVideo;
                    video.album = None;
                }
            }
            b.reorder();
            return Ok(());
        }
        _ => return Err(format!("No bad day {what}")),
    };
    b.content = Content::default();
    b.reorder();
    Ok(())
}

/// Exercise the same append, sorting, and virtualization paths as service pages.
#[cfg(feature = "probe")]
pub(crate) fn repeat_fixture(s: &mut State) -> Result<(), String> {
    let list = playlist(s)
        .filter(|p| !p.tracks.is_empty())
        .ok_or("Missing fixture tracks")?;
    let tracks = list
        .tracks
        .iter()
        .cycle()
        .take(300usize.saturating_sub(list.tracks.len()))
        .cloned()
        .collect();
    s.browse.content.append(tracks, vec![], vec![], 0);
    s.browse.reorder();
    Ok(())
}

/// Enough cards of the open kind to scroll through.
#[cfg(all(test, feature = "probe"))]
pub(crate) fn repeat_cards(s: &mut State, count: usize) {
    let Rows::Cards(items) = &mut s.browse.content.groups[0].rows else {
        panic!("no cards");
    };
    let of = items.clone();
    for (i, item) in of.iter().cycle().take(count).enumerate() {
        let mut item = item.clone();
        match &mut item {
            HomeItem::Playlist(p) => p.id = PlaylistId(format!("PLmore{i}")),
            HomeItem::Album(a) => a.id = featherplay_core::model::AlbumId(format!("MPREmore{i}")),
            _ => continue,
        }
        items.push(item);
    }
    s.browse.reorder();
}

fn playlist_page(s: &State) -> Option<&PlaylistId> {
    let Some(Detail::Playlist(id) | Detail::SavedShow(id, _) | Detail::ArtistList(id, _)) =
        &s.browse.detail
    else {
        return None;
    };
    (s.library() == Page::List).then_some(id)
}

/// A header that stands in for another picture must rebuild after decoding.
pub(crate) fn head_cover(s: &State, url: &str) -> bool {
    s.library() == Page::List
        && (s.browse.card_cover.is_some() || matches!(s.browse.detail, Some(Detail::Album(_))))
        && s.browse.content.cover.as_deref() == Some(url)
}

/// Only ordinary playlists have playlist tools, even before the rows arrive.
pub(crate) fn playlist_id(s: &State) -> Option<&PlaylistId> {
    playlist_page(s).filter(|id| !account_playlist(&id.0) && !podcast_playlist(&id.0))
}

pub(crate) fn playlist(s: &State) -> Option<&Playlist> {
    playlist_id(s)?;
    s.browse.content.as_playlist()
}

/// Whether Play and Shuffle stand beside the title of this page.
pub(crate) fn starts(s: &State) -> [bool; 2] {
    let data = &s.browse.content;
    let any = data.groups.first().is_some_and(|g| g.rows.len() > 0);
    [any, any && !data.podcast]
}

/// Picking and carrying rows also work in Liked songs, Liked videos and episode lists.
pub(crate) fn playlist_rows(s: &State) -> Option<&Playlist> {
    playlist_page(s)?;
    s.browse.content.as_playlist()
}

fn same_rows(a: &Playlist, b: &Playlist) -> bool {
    a.summary.id == b.summary.id
        && a.entries == b.entries
        && a.tracks
            .iter()
            .map(|t| &t.id)
            .eq(b.tracks.iter().map(|t| &t.id))
}

pub(crate) fn custom_order(s: &State) -> bool {
    playlist_order(s).is_none()
}

pub(crate) fn playlist_order(s: &State) -> Option<&[usize]> {
    s.browse.order.shown.as_deref()
}

pub(crate) fn playlist_source(s: &State) -> Option<Arc<Source>> {
    s.browse.source.clone()
}

impl Browse {
    // Moving rows keeps the same visit and scroll position. Rebuild the
    // displayed order so old row handlers can no longer address a changed slot.
    pub(crate) fn edit_order<T>(
        &mut self,
        edit: impl FnOnce(&mut Playlist) -> Option<T>,
    ) -> Option<T> {
        let Rows::Playlist(p) = &mut self.content.groups.first_mut()?.rows else {
            return None;
        };
        let result = edit(p)?;
        let id = p.summary.id.clone();
        self.forget_playlist(&id);
        self.reorder();
        Some(result)
    }

    // Retire picks and actions on these indices without cancelling an in-flight
    // read. Later pages and End still belong to its request generation.
    fn retire_rows(&mut self) {
        if self.task.is_none() {
            self.generation = self.generation.wrapping_add(1);
        }
        self.source = self.source.as_deref().cloned().map(Arc::new);
    }

    fn rows_changed(&mut self) {
        let Rows::Playlist(p) = &self.content.groups[0].rows else {
            return;
        };
        self.content.length = p.tracks.iter().filter_map(|t| t.duration).sum();
        self.content.frequent = data::most_in(&p.tracks);
        let id = p.summary.id.clone();
        self.forget_playlist(&id);
        self.retire_rows();
        self.reorder();
    }

    pub(crate) fn remove_picked(&mut self, id: u64, places: &[usize]) {
        let Rows::Playlist(p) = &mut self.content.groups[0].rows else {
            return;
        };
        if let Some(removed) =
            remove_rows(&mut p.tracks, &mut p.entries, &mut p.added, places, |t| {
                t.id.clone()
            })
        {
            self.removals.insert(id, removed);
            // The old display order still names the slots that just disappeared.
            let slots = if let Some(shown) = &self.order.shown {
                let picked: HashSet<_> = places.iter().copied().collect();
                shown
                    .iter()
                    .enumerate()
                    .filter_map(|(slot, i)| picked.contains(i).then_some(slot))
                    .collect()
            } else {
                let mut slots = places.to_vec();
                slots.sort_unstable();
                slots.dedup();
                slots
            };
            self.rows_changed();
            self.order.gap = rows::Gap::new(slots, false);
        }
    }

    pub(crate) fn forget_removal(&mut self, id: u64) {
        self.removals.remove(&id);
    }

    // Restore in memory even if the connection that failed is still down.
    // A different visit or missing anchors require a fresh read instead.
    pub(crate) fn restore_removal(&mut self, id: u64) -> bool {
        let Some(removed) = self.removals.remove(&id) else {
            return false;
        };
        let Rows::Playlist(p) = &mut self.content.groups[0].rows else {
            return false;
        };
        // Other edits or a new sort may have changed the slots since removal.
        let restored: HashSet<_> = removed.items.iter().map(|r| r.entry.clone()).collect();
        if !removed.put_back(&mut p.tracks, &mut p.entries, &mut p.added) {
            return false;
        }
        self.rows_changed();
        if let Rows::Playlist(p) = &self.content.groups[0].rows {
            let count = self.order.shown.as_ref().map_or(p.entries.len(), Vec::len);
            let slots = (0..count)
                .filter(|&slot| {
                    self.order
                        .index(slot)
                        .and_then(|i| p.entries[i].as_ref())
                        .is_some_and(|id| restored.contains(id))
                })
                .collect();
            self.order.gap = rows::Gap::new(slots, true);
        }
        true
    }
}

pub(crate) fn drop_removed(s: &mut State, id: u64) {
    let b = &mut s.browse;
    // A different visit may already be showing this playlist when the
    // controller acknowledges the removal.
    if b.removals.contains_key(&id) {
        return;
    }
    let Some(Rows::Playlist(p)) = b.content.groups.first_mut().map(|g| &mut g.rows) else {
        return;
    };
    let before = p.tracks.len();
    s.transport
        .catalog
        .drop_removed(&p.summary.id, &mut p.tracks, &mut p.entries, &mut p.added);
    if p.tracks.len() != before {
        b.rows_changed();
    }
}

fn start(s: &mut State, page: Page, keep_library: bool) {
    // Account replacement drops Browse. A pending session or a hidden
    // window must not expose or retain a previous answer in the meantime.
    let origin = s.source();
    let reuse = !s.hidden
        && !s.desktop.hidden
        && !matches!(&*origin, Source::Unreachable)
        && s.transport.catalog.accepts_write(&origin);
    let b = &mut s.browse;
    b.shelf.playlists = page == Page::Library;
    let keep = keep_library && b.writes(&s.transport.catalog).is_some();
    let retry_list = keep
        && page == Page::List
        && (b.error.is_some() || b.content.partial)
        && b.content.list_id().is_some();
    if reuse {
        b.leave_detail();
    } else {
        b.clear_pages();
        b.kept.clear();
    }
    if keep {
        b.finish_request();
    } else {
        b.finish_visit();
    }
    let request = b.request(page);
    let search = match &request {
        Some(Request::Search(_, filter)) if reuse => b.take_search(*filter),
        _ => None,
    };
    let (shown, read) = b.ahead.enter(request.as_ref().filter(|_| reuse));
    let Some(request) = request else {
        return;
    };
    let (asked, shown) = match search {
        Some((at, data)) => (at, Some(data)),
        None => (b.ahead.asked().unwrap_or_else(Instant::now), shown),
    };
    b.asked = Some(asked);
    let generation = b.generation;
    // The playlist editor uses Arc identity to scope row selections to this read.
    let source = Arc::new((*origin).clone());
    s.browse.source = Some(source.clone());
    if let Some(mut data) = shown {
        s.browse.settle(&mut data);
        data.apply_ratings(&s.menus);
        s.browse.content = data;
        s.browse.reorder();
        if page == Page::List {
            note_page(s);
        }
        return;
    }
    if matches!(request, Request::Library(Tab::All)) {
        start_shelves(s, generation, source);
        return;
    }
    if let Request::Search(query, SearchFilter::Videos) = &request
        && !matches!(
            featherplay_controller::link::parse(query),
            Some(featherplay_controller::link::Link::Track(_))
        )
    {
        s.browse.content = Content::videos();
        read_videos(s, VideoSource::Music, source.clone(), query.clone());
        read_videos(s, VideoSource::YouTube, source, query.clone());
        return;
    }
    let shown = !s.browse.content.groups.is_empty();
    let cache = cache::reserve(s, &source, &request, shown);
    let web = if let Request::Library(tab) = &request {
        cache::start_web(s, &source, *tab)
    } else {
        None
    };
    let read = read.or_else(|| liked::first(s, &source, &request));
    let made = match &request {
        Request::List(Detail::Playlist(id))
            if crate::playlists::made(s, bare_playlist_id(&id.0)) =>
        {
            Some((id.clone(), s.transport.catalog.clone()))
        }
        _ => None,
    };
    let post = s.post();
    s.browse.task = Some(task::boxed_on(&s.transport.runtime, async move {
        let mut emit = |update| {
            let origin = source.clone();
            post.send(move |s: &mut State| receive(s, generation, origin, update));
        };
        let result = match (web, cache, &request) {
            (Some(send), cache, _) => cache::music(&source, cache, &mut emit, send).await,
            (None, Some(cache), _) => cache.load(&source, &mut emit).await,
            // A retry starts at page one. A second failure on an earlier
            // page must not shorten the list that's still in use.
            (None, None, Request::List(Detail::Playlist(id) | Detail::ArtistList(id, _)))
                if retry_list && read.is_none() && made.is_none() =>
            {
                source
                    .playlist(id)
                    .await
                    .map(|p| emit(Update::Part(PlaylistPart::First(Box::new(p)))))
            }
            _ => fetch(&source, request, read, made, &mut emit).await,
        };
        emit(Update::End(result));
    }));
}

/// Read the lists All waits for side by side. Each is shown as it comes.
fn start_shelves(s: &mut State, generation: u64, source: Arc<Source>) {
    if !s.browse.content.all {
        s.browse.content = s.browse.shelves();
        s.browse.reorder();
    }
    let mut reads = tokio::task::JoinSet::new();
    for (i, tab) in Tab::SHELVES.into_iter().enumerate() {
        let group = &s.browse.content.groups[i];
        if !group.fill.pending() && !group.fill.unanswered() {
            continue;
        }
        let shown = group.rows.len() != 0 || group.fill != Fill::Waiting;
        let cache = cache::reserve(s, &source, &Request::Library(tab), shown);
        let web = cache::start_web(s, &source, tab);
        let (source, post) = (source.clone(), s.post());
        let read = async move {
            let mut emit = |update| {
                let origin = source.clone();
                let update = match update {
                    Update::Loaded(data) => Update::Shelf(i, data),
                    other => other,
                };
                post.send(move |s: &mut State| receive(s, generation, origin, update));
            };
            let result = match (web, cache) {
                (Some(send), cache) => cache::music(&source, cache, &mut emit, send).await,
                (None, Some(cache)) => cache.load(&source, &mut emit).await,
                (None, None) => cache::fetch(&source, tab, None)
                    .await
                    .map(|data| emit(Update::Loaded(data))),
            };
            if let Err(error) = &result {
                if matches!(error, ApiError::AuthExpired | ApiError::SignInRequired) {
                    emit(Update::End(Err(error.clone())));
                } else {
                    emit(Update::ShelfFailed(i, error.clone()));
                }
            }
            result
        };
        reads.spawn_on(read, &s.transport.runtime);
    }
    let post = s.post();
    s.browse.task = Some(task::boxed_on(&s.transport.runtime, async move {
        let mut result: Result<(), ApiError> = Ok(());
        while let Some(read) = reads.join_next().await {
            if let Ok(Err(error)) = read
                && (result.as_ref().err().is_none_or(ApiError::unanswered)
                    || matches!(error, ApiError::ConsentRequired))
            {
                result = Err(error);
            }
        }
        post.send(move |s: &mut State| receive(s, generation, source, Update::End(result)));
    }));
}

fn read_videos(s: &mut State, part: VideoSource, source: Arc<Source>, query: String) {
    let generation = s.browse.generation;
    let post = s.post();
    let task = task::boxed_on(&s.transport.runtime, async move {
        let mut spelling = None;
        let result = match part {
            VideoSource::Music => source.search(&query, SearchFilter::Videos).await.map(|r| {
                spelling = r.spelling;
                r.songs
            }),
            VideoSource::YouTube => source.search_youtube_videos(&query).await,
        };
        post.send(move |s: &mut State| {
            receive(
                s,
                generation,
                source,
                Update::Videos(part, result, spelling),
            )
        });
    });
    match part {
        VideoSource::Music => s.browse.task = Some(task),
        VideoSource::YouTube => s.browse.videos_task = Some(task),
    }
}

fn retry_videos(s: &mut State, part: VideoSource) {
    if s.library() != Page::Search {
        return;
    }
    let Some((query, SearchFilter::Videos)) = s.browse.search.clone() else {
        return;
    };
    let Some(videos) = s.browse.content.videos.as_mut() else {
        return;
    };
    if !videos.retry(part) {
        return;
    }
    if matches!(s.browse.source.as_deref(), Some(Source::Unreachable)) {
        s.send(featherplay_controller::controller::Action::Reconnect);
    }
    let source = s.source();
    read_videos(s, part, source, query);
}

enum Update {
    Loaded(Content),
    Web(Tab, Content, bool, Arc<cache::Grid>),
    /// One of the lists of All.
    Shelf(usize, Content),
    ShelfFailed(usize, ApiError),
    Videos(VideoSource, Result<Vec<Track>, ApiError>, Option<String>),
    Part(PlaylistPart),
    ShowRest(Box<featherplay_ytm::PlaylistRest>),
    End(Result<(), ApiError>),
}

type First = Result<(Update, Option<featherplay_ytm::PlaylistRest>), ApiError>;

async fn first(source: &Source, request: Request) -> First {
    if let Request::List(Detail::SavedShow(id, card)) = request {
        let (first, rest) = source.playlist_card_first(&id, Some(&card)).await?;
        Ok((Update::Part(PlaylistPart::First(Box::new(first))), rest))
    } else if let Request::List(Detail::Playlist(id) | Detail::ArtistList(id, _)) = request {
        let (first, rest) = source.playlist_first(&id).await?;
        Ok((Update::Part(PlaylistPart::First(Box::new(first))), rest))
    } else {
        Ok((Update::Loaded(data::load(source, request).await?), None))
    }
}

async fn fetch(
    source: &Source,
    request: Request,
    read: Option<ahead::Read>,
    made: Option<(PlaylistId, Catalog)>,
    mut emit: impl FnMut(Update) + Send,
) -> Result<(), ApiError> {
    let answer = match read {
        Some(mut read) => match (&mut read.task).await {
            Err(_) | Ok(Err(ApiError::Network(_))) => first(source, request).await,
            Ok(result) => result,
        },
        None => first(source, request).await,
    };
    let (update, rest) = match made {
        Some((id, catalog)) => {
            until_listed(answer, || async {
                if !catalog.accepts_write(source) {
                    return Err(ApiError::AuthExpired);
                }
                first(source, Request::List(Detail::Playlist(id.clone()))).await
            })
            .await
        }
        None => answer,
    }?;
    emit(update);
    if let Some(rest) = rest {
        // Shows keep their cursor on the page until the listener asks for more.
        if podcast_playlist(&rest.id().0) {
            emit(Update::ShowRest(Box::new(rest)));
            return Ok(());
        }
        source
            .playlist_rest(rest, |part| {
                emit(Update::Part(part));
                ControlFlow::Continue(())
            })
            .await?;
    }
    Ok(())
}

/// Creation can be acknowledged before the first page exists. Keep the wait
/// inside the visit's task so leaving cancels it, including after a read ahead.
async fn until_listed<T, F: Future<Output = Result<T, ApiError>>>(
    mut answer: Result<T, ApiError>,
    mut read: impl FnMut() -> F,
) -> Result<T, ApiError> {
    for ms in [500, 1000, 1500] {
        if !matches!(answer, Err(ApiError::NotFound)) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
        answer = read().await;
    }
    answer
}

fn receive(s: &mut State, generation: u64, origin: Arc<Source>, update: Update) {
    let library = s.library();
    let web = matches!(update, Update::Web(..));
    let exhausted = matches!(update, Update::Web(_, _, true, _));
    let playlists = matches!(update, Update::Web(Tab::Playlists, ..));
    let mut grid = None;
    // The website's part of a list can have been asked for earlier than the page.
    let mut website = None;
    let update = if let Update::Web(tab, data, _, read) = update {
        if generation != s.browse.generation || !s.browse.web.finish(tab) {
            return;
        }
        website = Some(read.clone());
        if !data.partial {
            grid = Some(read);
        }
        if s.browse.content.all {
            let i = Tab::SHELVES.iter().position(|t| *t == tab).unwrap();
            Update::Shelf(i, data)
        } else {
            Update::Loaded(data)
        }
    } else {
        update
    };
    let website = website.as_ref().and_then(|read| read.get());
    let own = website.map(|(_, web)| &*web.playlists);
    let website = website.map(|(asked, _)| *asked);
    let list = library == Page::Library
        && generation == s.browse.generation
        && matches!(update, Update::Loaded(_) | Update::Shelf(..));
    let shows = list
        && match &update {
            Update::Loaded(_) => s.browse.tab == Tab::Podcasts,
            Update::Shelf(i, _) => Tab::SHELVES[*i] == Tab::Podcasts,
            _ => false,
        };
    let seen = if list { view::in_sight(s) } else { Vec::new() };
    // A kind that fills for the first time comes in its own way.
    let fills = matches!(&update, Update::Shelf(i, _) if s.browse.content.groups.get(*i).is_none_or(|g| g.rows.len() == 0));
    let stood = (list && !fills).then(|| view::stands(s));
    let catalog = &s.transport.catalog;
    let still = s.wheel.reduced.get();
    let b = &mut s.browse;
    let active = generation == b.generation
        && match &update {
            Update::Videos(VideoSource::YouTube, ..) => b.videos_task.is_some(),
            _ => b.task.is_some() || web,
        };
    let joined = b
        .playing
        .as_ref()
        .is_some_and(|p| p.generation == generation);
    if !active && !joined {
        return;
    }
    let current = if matches!(&*origin, Source::Unreachable) {
        matches!(catalog.source(), Source::Unreachable)
    } else {
        catalog.accepts_write(&origin)
    };
    if !current {
        if active {
            b.finish_visit();
            b.error = Some(ApiError::AuthExpired);
        }
        if joined {
            b.playing = None;
        }
        return;
    }
    if matches!(&update, Update::Loaded(data) | Update::Shelf(_, data) if !data.preview && !data.partial)
        || matches!(&update, Update::Part(_) | Update::Videos(_, Ok(_), _))
    {
        recovery::online(s);
    }
    if active {
        // A show wins over the ordinary playlist in the joined rows.
        if let Some((asked, web)) = grid.as_ref().and_then(|read| read.get()) {
            confirmed::grid(s, web, *asked);
        }
        confirmed::received(s, library, &update);
    }
    let catalog = &s.transport.catalog;
    let b = &mut s.browse;
    if playlists {
        s.home.web_received();
    }
    let playing = s.player.as_ref().and_then(|p| p.current.as_ref());
    match update {
        Update::Videos(part, result, spelling) if active => {
            match part {
                VideoSource::Music => {
                    b.task = None;
                    b.content.spelling = spelling;
                }
                VideoSource::YouTube => b.videos_task = None,
            }
            if part == VideoSource::Music
                && let Err(error @ (ApiError::AuthExpired | ApiError::SignInRequired)) = result
            {
                if let Some(task) = b.videos_task.take() {
                    task.abort();
                }
                b.tried = None;
                b.error = Some(error);
                b.content = Content::default();
                return;
            }
            if let Ok(ref tracks) = result {
                s.menus.received(tracks, b.asked, playing);
            }
            let had_rows = !b.content.groups.is_empty();
            let settled = !b.loading();
            if let Some(videos) = b.content.videos.as_mut() {
                b.content.groups = videos.answer(part, result);
                if !had_rows && !b.content.groups.is_empty() {
                    b.shelf.coming.here(0, b.tried.is_some() && !still);
                }
                if settled {
                    b.tried = None;
                    b.error = videos.both_failed();
                }
                b.reorder();
            }
        }
        Update::ShowRest(rest) if active && b.content.podcast => {
            b.content.show_rest = Some(rest);
        }
        Update::Loaded(mut data) if active => {
            let cached = data.preview;
            let complete = !data.partial && !b.web.pending(b.tab);
            let tab = (library == Page::Library).then_some(b.tab);
            if !b.accept_rows(&mut data, tab) {
                return;
            }
            if !cached {
                for tracks in data.groups.iter().filter_map(|group| group.rows.tracks()) {
                    s.menus.received(tracks, b.asked, playing);
                }
            }
            // A completed write only overrides pages kept in history.
            if !cached
                && let Some(Toggle::Artist(id, _)) = &data.toggle
                && matches!(b.subscriptions.get(id), Some((_, false)))
            {
                b.subscriptions.remove(id);
            }
            b.settle(&mut data);
            if library == Page::List {
                data.apply_ratings(&s.menus);
            }
            if b.content.groups.iter().all(|g| g.rows.len() == 0) {
                b.shelf.coming.here(0, (web || b.tried.is_some()) && !still);
            }
            // A partial page can leave a longer preview on screen. Only the
            // incoming cards can tell the sidebar whose playlists these are.
            if library == Page::Library
                && (!cached || matches!(&*origin, Source::Unreachable))
                && let Some(Rows::Cards(items)) = data.groups.first().map(|g| &g.rows)
            {
                let asked = [b.asked, website.or(b.asked)].map(|at| at.filter(|_| !cached));
                tell_home(&mut s.home, b.tab, items, complete, asked, own);
            }
            if let Some(notes) = &data.notes
                && let Some(Detail::Episode(id, _)) = &b.detail
            {
                b.chapters.remember(id, notes);
            }
            // A page limit or an unknown entry cannot confirm removals,
            // but asking again would only give the same list.
            if exhausted {
                data.partial = false;
            }
            b.content.replace(data);
            b.reorder();
            if library == Page::List {
                note_page(s);
            }
        }
        Update::ShelfFailed(i, error) if active && b.content.all => {
            b.web.finish(Tab::SHELVES[i]);
            b.content.groups[i].fill.fail(error.unanswered());
        }
        Update::Shelf(i, mut data) if active && b.content.all => {
            let (cached, complete) = (data.preview, !data.partial);
            let fresh = !cached || matches!(&*origin, Source::Unreachable);
            if !b.accept_rows(&mut data, Some(Tab::SHELVES[i])) {
                return;
            }
            let Some(next) = data.groups.pop() else {
                return;
            };
            if !cached && let Some(tracks) = next.rows.tracks() {
                s.menus.received(tracks, b.asked, playing);
            }
            let group = &mut b.content.groups[i];
            // A read that broke off must not take away what is there.
            if group.rows.len() == 0 {
                b.shelf.coming.here(i, (web || b.tried.is_some()) && !still);
            }
            if fresh && let Rows::Cards(items) = &next.rows {
                tell_home(
                    &mut s.home,
                    Tab::SHELVES[i],
                    items,
                    complete && !b.web.pending(Tab::SHELVES[i]),
                    [b.asked, website.or(b.asked)].map(|at| at.filter(|_| !cached)),
                    own,
                );
            }
            if complete || next.rows.len() > group.rows.len() {
                group.rows = next.rows;
            }
            if cached {
                group.fill = Fill::Refreshing;
            } else {
                group.fill = if complete || exhausted {
                    Fill::Ready
                } else {
                    Fill::Partial
                };
            }
            if web {
                b.content.partial = b.content.groups.iter().any(|g| g.fill.broken());
            }
            b.reorder();
        }
        Update::Part(PlaylistPart::First(mut p)) if active => {
            b.received_first = !podcast_playlist(&p.summary.id.0);
            catalog.drop_removed(&p.summary.id, &mut p.tracks, &mut p.entries, &mut p.added);
            // A retry leaves the old rows usable until this reply. Ratings and
            // counts can change without changing which occurrence a pick names.
            if b.content
                .as_playlist()
                .is_some_and(|old| !same_rows(old, &p))
            {
                b.retire_rows();
            }
            s.menus.received(&p.tracks, b.asked, playing);
            s.menus.apply_confirmed_ratings(&mut p.tracks);
            b.shelf.coming.here(0, b.tried.is_some() && !still);
            let mut data = Content::playlist(p);
            if data.podcast
                && let Some(Detail::Playlist(id)) = &mut b.detail
                && let Some(show) = data.list_id()
            {
                id.clone_from(show);
            }
            b.settle(&mut data);
            b.content = data;
            let mut unowned = None;
            if let Some(p) = b.content.as_playlist() {
                if !p.summary.owned && !p.editable {
                    unowned = Some(p.summary.id.clone());
                }
                s.home.playlist_page(p);
            }
            if let Some(Detail::ArtistList(_, artist)) = &b.detail {
                b.content.maker = Some(artist.id.clone());
                b.content.subtitle.clone_from(&artist.name);
            }
            b.reorder();
            if let Some(id) = unowned {
                crate::playlists::forget_creation(s, &id);
            }
            note_page(s);
        }
        Update::Part(PlaylistPart::More {
            mut tracks,
            mut entries,
            mut added,
            gone,
            ..
        }) => {
            let play = b
                .playing
                .as_ref()
                .filter(|p| joined && p.play == catalog.play_id());
            let id = if active {
                b.content.list_id()
            } else {
                play.and_then(|p| match &p.from.page {
                    Some(Place::Playlist(id)) => Some(id),
                    _ => None,
                })
            };
            let Some(id) = id else {
                if joined {
                    b.playing = None;
                }
                return;
            };
            catalog.drop_removed(id, &mut tracks, &mut entries, &mut added);
            if active {
                s.menus.received(&tracks, b.asked, playing);
            }
            s.menus.apply_confirmed_ratings(&mut tracks);
            let extend = play.filter(|_| !tracks.is_empty()).map(|p| {
                (
                    QueueAction::Extend {
                        order: None,
                        tracks: tracks.clone(),
                        mix: p.mix,
                        from: p.from.clone(),
                    },
                    entries.clone(),
                )
            });
            if active {
                b.content.append(tracks, entries, added, gone);
                if b.order.shown.is_some() {
                    b.reorder();
                }
            }
            if let Some((edit, entries)) = extend {
                s.edit_queue_with_entries(edit, origin.clone(), entries);
            }
        }
        Update::End(result) => {
            if joined {
                b.playing = None;
            }
            if active {
                b.task = None;
                if result.is_err() && !b.content.all {
                    b.web.finish(b.tab);
                }
                b.tried = None;
                // A failed shelf must not hide another list's browser action.
                if let Err(error) = result
                    && (b.error.is_none()
                        || matches!(error, ApiError::AuthExpired | ApiError::SignInRequired))
                {
                    b.error = Some(error);
                }
                if b.error.is_none()
                    && !b.content.partial
                    && !b.content.podcast
                    && let Some(Rows::Playlist(list)) = b.content.groups.first().map(|g| &g.rows)
                    && list.summary.id.0 != LIKED_VIDEOS
                {
                    b.content.frequent = data::most_in(&list.tracks);
                }
                if b.content.all {
                    for group in &mut b.content.groups {
                        if group.fill.pending() {
                            group.fill.fail(false);
                        }
                    }
                    let part = |g: &data::Group| g.fill.broken();
                    b.content.partial = b.error.is_none() && b.content.groups.iter().any(part);
                }
                if matches!(
                    b.error,
                    Some(ApiError::AuthExpired | ApiError::SignInRequired)
                ) {
                    b.content = Content::default();
                }
                let missing = &b.episodes.missing;
                if !missing.is_empty() && b.error.is_none() {
                    let tracks = b
                        .content
                        .groups
                        .iter()
                        .filter_map(|g| g.rows.tracks())
                        .flatten();
                    let cards: Vec<_> = tracks
                        .filter(|t| {
                            t.video_type == featherplay_core::model::VideoType::Episode
                                && missing.contains(&t.id)
                        })
                        .take(missing.len())
                        .cloned()
                        .collect();
                    if !cards.is_empty() {
                        s.send(featherplay_controller::controller::Action::EpisodeCards(
                            cards,
                            origin.clone(),
                        ));
                    }
                }
                liked::ended(s);
            }
        }
        _ => {}
    }
    if shows {
        podcasts::known(s);
    }
    view::hold(s, &seen);
    if let Some(stood) = stood {
        view::makes_room(s, &stood);
    }
}

/// Only a page that actually opened counts, including Back to a kept page.
/// A prefetched answer or a read made for playback never comes through here.
fn note_page(s: &mut State) {
    let b = &s.browse;
    let data = &b.content;
    let asked = b.asked;
    let mut held = match &data.toggle {
        Some(Toggle::Album(_, on) | Toggle::Artist(_, on)) if !data.saving => Some(*on),
        _ => None,
    };
    let item = match &b.detail {
        Some(Detail::Artist(id)) => {
            let artist = ArtistSummary {
                id: id.clone(),
                name: data.title.clone(),
                thumbnail: data.cover.clone(),
            };
            if let (Some(channel), Some((_, page))) = (&data.artist_channel, &data.stats) {
                let (channel, page) = (channel.0.clone(), page.clone());
                crate::home::artist_page(s, channel, page);
            }
            HomeItem::Artist(artist)
        }
        Some(Detail::Album(id)) => {
            let Some(album) = data.album.as_deref() else {
                return;
            };
            let mut album = album.clone();
            album.id = id.clone();
            HomeItem::Album(album)
        }
        Some(Detail::Playlist(_) | Detail::SavedShow(..)) => {
            let Some(Rows::Playlist(list)) = data.groups.first().map(|g| &g.rows) else {
                return;
            };
            // What a show's own card says comes from the lists here.
            held = list.saved.filter(|_| !list.from_show_card);
            HomeItem::Playlist(list.summary.clone())
        }
        _ => return,
    };
    let held = held.filter(|_| s.signed_in).zip(asked);
    crate::home::page_shown(s, &item, held);
}

/// The sidebar and Home's shortcuts know the library from the lists read here.
fn tell_home(
    home: &mut crate::home::Home,
    tab: Tab,
    items: &[HomeItem],
    complete: bool,
    asked: [Option<Instant>; 2],
    web: Option<&[featherplay_ytm::PlaylistSummary]>,
) {
    use featherplay_store::LibraryList;
    let list = match tab {
        Tab::Playlists => LibraryList::Playlists,
        Tab::Albums => LibraryList::Albums,
        Tab::Artists => LibraryList::Artists,
        _ => return,
    };
    if complete || tab == Tab::Playlists {
        crate::home::library_read(home, items, list, [complete; 2], asked, web);
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Action {
    Play,
    /// The page as a whole, and not one of its songs.
    All,
    Cover,
    Menu,
    Shuffle,
    Radio,
}

// A row identifies a specific occurrence even when the same video appears twice.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pick {
    generation: u64,
    revision: u64,
    group: usize,
    index: usize,
}

impl Pick {
    fn activate(self, s: &mut State, action: Action) {
        let b = &s.browse;
        if !b.current(self) {
            return;
        }
        let Some(source) = b.writes(&s.transport.catalog) else {
            return;
        };
        let Some(group) = b.content.groups.get(self.group) else {
            return;
        };
        let Some(tracks) = group.rows.tracks() else {
            if let Rows::Cards(items) = &group.rows
                && let Some(item) = items.get(self.index)
            {
                let item = item.clone();
                if matches!(action, Action::Cover) {
                    crate::quick::play_item(s, &item);
                } else if matches!(action, Action::Menu) {
                    crate::menus::open_card(s, item, source);
                } else {
                    s.open_item(item);
                }
            }
            return;
        };
        let Some(track) = tracks.get(self.index) else {
            return;
        };
        match action {
            Action::Menu if matches!(group.rows, Rows::Playlist(_)) => {
                crate::menus::open_row(s, track.clone(), source, self.index);
            }
            Action::Menu => s.open_track_menu(track.clone(), source),
            Action::Radio => {
                let seed = tracks.iter().find(|t| crate::state::radio_seed(t)).cloned();
                crate::menus::artist_radio(s, seed, source);
            }
            Action::Shuffle if b.content.podcast || s.library() == Page::Search => {}
            Action::Cover
                if rows::current(s, track) && crate::playing::matches_entry(s, self.index) =>
            {
                s.send(featherplay_controller::controller::Action::Toggle);
            }
            Action::Play | Action::All | Action::Cover if s.library() == Page::Search => {
                s.pick_song(track.clone(), source);
            }
            Action::Play | Action::All | Action::Cover | Action::Shuffle => {
                // Refuse before copying or shuffling the whole collection.
                if s.following() {
                    crate::rooms::blocked_pick(s);
                    return;
                }
                let mix = matches!(action, Action::Shuffle);
                let mut order = b.order.shown.clone();
                let mut start = match &order {
                    Some(order) => {
                        let Some(i) = order.iter().position(|&id| id == self.index) else {
                            return;
                        };
                        i
                    }
                    None => self.index,
                };
                if mix {
                    crate::quick::shuffle(order.get_or_insert_with(|| (0..tracks.len()).collect()));
                    start = 0;
                }
                let indices = (0..order.as_ref().map_or(tracks.len(), Vec::len))
                    .map(|i| order.as_ref().map_or(i, |order| order[i]));
                let entries = match &group.rows {
                    Rows::Playlist(p) if !p.entries.is_empty() => indices
                        .clone()
                        .map(|i| p.entries.get(i).cloned().flatten())
                        .collect(),
                    _ => Vec::new(),
                };
                let queue: Vec<_> = indices.map(|i| tracks[i].clone()).collect();
                let from = place_of(s, &group.rows).map(|place| {
                    let title = match &group.rows {
                        Rows::Playlist(p) => &p.summary.title,
                        _ => &b.content.title,
                    };
                    let label = match &place {
                        Place::Playlist(id) => list_name(id, title).into_owned(),
                        Place::SavedSongs => s.tr("Library"),
                        _ => title.clone(),
                    };
                    PlayingFrom::on_page(label, place)
                });
                if let Some(from) = from {
                    let streaming = !b.content.podcast
                        && matches!(&group.rows, Rows::Playlist(_))
                        && b.received_first
                        && b.task.is_some()
                        && custom_order(s);
                    // The page has a few of the artist's songs, and the list all of them.
                    let all = match &group.more {
                        Some(Detail::ArtistList(all, _))
                            if matches!(action, Action::All) && group.name == "Top songs" =>
                        {
                            Some((all.clone(), queue.iter().map(|t| t.id.clone()).collect()))
                        }
                        _ => None,
                    };
                    let edit = QueueAction::PlayFrom {
                        tracks: queue,
                        start,
                        radio: false,
                        from: from.clone(),
                    };
                    if s.edit_queue_with_entries(edit, source, entries) {
                        podcasts::started(s, &from);
                        s.browse.playing = streaming.then(|| Playing {
                            generation: self.generation,
                            play: s.transport.catalog.play_id(),
                            mix,
                            from: from.clone(),
                            background: None,
                        });
                        if let Some((all, known)) = all {
                            crate::quick::go_on(s, all, known, from);
                        }
                    }
                } else {
                    s.play_tracks(queue, start, source);
                }
            }
        }
    }
}

/// The first time takes the page's answer away, as if it were still awaited,
/// and the next time brings it.
#[cfg(feature = "probe")]
pub(crate) fn preview_wait(s: &mut State, kept: &mut Option<Kept>) {
    if let Some(Kept(content)) = kept.take() {
        if let Some(task) = s.browse.task.take() {
            task.abort();
        }
        for group in 0..content.groups.len().max(1) {
            s.browse.shelf.coming.here(group, false);
        }
        s.browse.content = content;
        s.browse.reorder();
        return;
    }
    let all = s.browse.content.all;
    let content = std::mem::take(&mut s.browse.content);
    if all {
        s.browse.kept.clear();
        s.browse.content = s.browse.shelves();
    }
    s.browse.reorder();
    s.browse.task = Some(s.transport.runtime.spawn(std::future::pending()));
    *kept = Some(Kept(content));
}

#[cfg(feature = "probe")]
pub(crate) struct Kept(Content);
