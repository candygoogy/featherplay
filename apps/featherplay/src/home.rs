//! Home, Explore and listening history share a shelf viewer and request lifecycle.

mod band;
mod cache;
mod charts;
mod first;
mod quiet;
mod rail;
mod shelves;
mod shortcuts;
mod view;

pub(crate) use band::pick_cover;
#[cfg(feature = "probe")]
pub(crate) use quiet::preview;
pub(crate) use quiet::{CONSENT, REFUSED};
pub(crate) use quiet::{
    Trouble, act, again, find_music, music, page as quiet_page, sign_in, try_with,
};
pub(crate) use rail::{continue_wheel, poll_rail};
pub(crate) use shelves::{artwork, captions, cover_url};
#[cfg(feature = "probe")]
pub(crate) use shortcuts::library;
#[cfg(feature = "probe")]
pub(crate) use shortcuts::preview_recent;
pub(crate) use shortcuts::{
    ALBUM_TOOLS, Has, PLAYLIST_TOOLS, RECENT_ROWS, artist_page, artist_pictured, can_forget,
    card_pinned, changed, dismiss_menu, filled, folder_target, forget, has_list, library_read,
    liked_art, liked_menu, opened, opened_by_drag, opens_sidebar, page_left, page_says, page_shown,
    page_tools, pin_card, played, playlist_changed, poll_sidebar_rows, queue_started, reading,
    save_last, scrolls_pages, settings_changed as shortcuts_changed, sidebar, sidebar_head,
    storage,
};
#[cfg(all(test, feature = "probe"))]
pub(crate) use shortcuts::{menu_open, show_everything, sidebar_key};
pub(crate) use view::{activate_history, history_song, titled};

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use featherplay_controller::catalog::Source;
use featherplay_controller::task;
use featherplay_core::model::Track;
use featherplay_ytm::convert::bare_playlist_id;
use featherplay_ytm::{
    ApiError, Charts, HistoryDay, HomeFeed, HomeItem, HomeShelf, Mood, MoodSection,
};
use rune::{Cx, El};
use tokio::task::JoinHandle;

use crate::{Page, State};

fn fresh(fetched: Option<Instant>) -> bool {
    fetched.is_some_and(|t| t.elapsed() < Duration::from_secs(30 * 60))
}

#[derive(Clone, Default, PartialEq)]
pub(crate) enum Tab {
    #[default]
    Feed,
    Releases,
    Charts,
    Moods,
    Mood(Mood),
    History,
}

impl Tab {
    fn page(&self) -> Page {
        match self {
            Self::Feed => Page::Home,
            Self::History => Page::History,
            _ => Page::Explore,
        }
    }
}

#[derive(Default)]
struct History {
    tracks: Vec<Track>,
    // History can include the same song more than once, even within a day.
    headings: HashMap<usize, String>,
}

impl From<Vec<HistoryDay>> for History {
    fn from(days: Vec<HistoryDay>) -> Self {
        let mut history = Self::default();
        for day in days.into_iter().filter(|day| !day.tracks.is_empty()) {
            history.headings.insert(history.tracks.len(), day.title);
            history.tracks.extend(day.tracks);
        }
        history
    }
}

type Offsets = std::cell::RefCell<HashMap<usize, rail::Position>>;

#[derive(Default)]
pub(crate) struct Home {
    pub(crate) portrait: rune::RetainedRegion,
    pub(crate) portrait_only: bool,
    pub(crate) tab: Tab,
    generation: u64,
    request_id: u64,
    origin: Option<Arc<Source>>,
    task: Option<JoinHandle<()>>,
    appending: bool,
    error: Option<ApiError>,
    /// What went wrong the last time, while it is tried again.
    tried: Option<ApiError>,
    /// The offer to bring a library was put off, until the next start.
    later: bool,
    /// The page came where that stood.
    back: bool,
    /// The page came where its places were seen, on this visit.
    late: bool,
    feed: HomeFeed,
    /// Never mixed into the cached service response or its page cursor.
    listening: Option<HomeShelf>,
    listening_menu: bool,
    after_listen_again: usize,
    feed_offsets: Offsets,
    /// Only the first batch can put a shelf ahead of the others. Keep the
    /// service's order in the feed itself for the featured pick.
    mixes: usize,
    cached_at: Option<u64>,
    pending: Option<HomeFeed>,
    pages: usize,
    /// The next pages are of a later answer than the shelves, and can repeat one.
    repeats: bool,
    fetched: Option<Instant>,
    releases: Vec<HomeShelf>,
    releases_fetched: Option<Instant>,
    release_offsets: Offsets,
    /// Keep just the last mood while another page is open.
    mood_params: String,
    mood: Option<Vec<HomeShelf>>,
    mood_offsets: Offsets,
    // A reply with no rows is still an answer when the page is refreshed.
    moods_read: bool,
    history_read: bool,
    charts: charts::ChartTab,
    moods: Vec<MoodSection>,
    history: History,
    // Queue length, independent of playback ticks and cover arrivals.
    remaining: std::cell::Cell<Option<band::Remaining>>,
    primary_width: crate::ui::motion::Long,
    rail_rest: Option<f64>,
    wheel_rail: Option<rail::Rail>,
    shortcuts: shortcuts::Shortcuts,
    band_edge: band::Edge,
    sidebar_started: bool,
}

impl Home {
    pub(crate) fn recoverable(&self, page: Page) -> Option<(u64, bool)> {
        let loading = self.loading();
        (self.tab.page() == page
            && (self.error.as_ref().is_some_and(ApiError::unanswered)
                || loading && self.tried.is_some()))
        .then_some((self.request_id, loading))
    }

    pub(crate) fn shelves(&self) -> &[HomeShelf] {
        match self.tab {
            Tab::Feed => &self.feed.shelves,
            Tab::Releases => &self.releases,
            Tab::Mood(_) => self.mood.as_deref().unwrap_or_default(),
            Tab::Charts => self.charts.shelves(),
            Tab::Moods | Tab::History => &[],
        }
    }

    // Shelf numbers start at zero on each tab. A reply can replace the
    // shelves of one tab while another is on screen.
    fn offsets(&self) -> &Offsets {
        match self.tab {
            Tab::Feed => &self.feed_offsets,
            Tab::Releases => &self.release_offsets,
            Tab::Charts => &self.charts.offsets,
            Tab::Mood(_) | Tab::Moods | Tab::History => &self.mood_offsets,
        }
    }

    pub(crate) fn loading(&self) -> bool {
        self.task.is_some() || (self.tab == Tab::Charts && self.charts.task.is_some())
    }

    fn has_content(&self) -> bool {
        match self.tab {
            Tab::History => !self.history.tracks.is_empty(),
            Tab::Moods => !self.moods.is_empty(),
            _ => self.shelf_count() > 0,
        }
    }

    pub(crate) fn waiting(&self) -> bool {
        // Local positions are ready independently of the first catalogue page.
        let ready = if self.tab == Tab::Feed {
            !self.feed.shelves.is_empty()
        } else {
            self.has_content()
        };
        if !self.loading() || self.appending || ready {
            return false;
        }
        let known = match self.tab {
            Tab::Feed => self.cached_at.is_some() || self.fetched.is_some(),
            Tab::Charts => self.charts.data.is_some(),
            Tab::History => self.history_read,
            Tab::Moods => self.moods_read,
            Tab::Releases => self.releases_fetched.is_some(),
            Tab::Mood(_) => self.mood.is_some(),
        };
        !known
    }

    fn invalidate(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        self.generation = self.generation.wrapping_add(1);
        self.request_id = self.request_id.wrapping_add(1);
        self.appending = false;
        self.charts.open = false;
        self.error = None;
        self.tried = None;
    }

    fn arrange(&mut self) {
        self.mixes = first_mixes(&self.feed.shelves);
        // Decide from the initial page only. A second page can append
        // recommendations but it must never move this shelf.
        self.after_listen_again = self
            .feed
            .shelves
            .iter()
            .position(|s| s.title.eq_ignore_ascii_case("Listen again"))
            .map_or(0, |i| {
                if i == self.mixes {
                    1
                } else if i < self.mixes {
                    i + 2
                } else {
                    i + 1
                }
            });
    }

    fn replace(&mut self, feed: HomeFeed) {
        self.feed = feed;
        self.arrange();
        self.pages = 2; // The initial request includes the first continuation.
        self.repeats = false;
        self.cached_at = None;
        // Its shortcuts are the same, and stay on their page.
        let offsets = self.feed_offsets.get_mut();
        offsets.retain(|shelf, _| *shelf == shortcuts::RAIL);
    }

    fn shelf(&self, index: usize) -> Option<&HomeShelf> {
        if index == shelves::LISTENING && self.tab == Tab::Feed {
            self.listening.as_ref()
        } else {
            self.shelves().get(index)
        }
    }

    fn shelf_count(&self) -> usize {
        self.shelves().len() + usize::from(self.tab == Tab::Feed && self.listening.is_some())
    }

    fn shelf_index(&self, row: usize) -> usize {
        let row = if self.tab == Tab::Feed && self.listening.is_some() {
            if row == self.after_listen_again {
                return shelves::LISTENING;
            }
            row - usize::from(row > self.after_listen_again)
        } else {
            row
        };
        if self.tab != Tab::Feed || row > self.mixes {
            row
        } else if row == 0 {
            self.mixes
        } else {
            row - 1
        }
    }

    fn revisit(&mut self) {
        if let Some(feed) = self.pending.take() {
            self.replace(feed);
        } else if self
            .cached_at
            .is_some_and(|at| !cache::recent(at, cache::now()))
        {
            self.replace(HomeFeed::default());
        } else {
            return;
        }
        self.invalidate();
    }

    fn accept_feed_page(&mut self, feed: HomeFeed, pages: usize) {
        self.fetched = Some(Instant::now());
        if !self.feed.shelves.is_empty() && self.feed.shelves != feed.shelves {
            // Keep the cards under the pointer until the next visit.
            self.feed.more.clone_from(&feed.more);
            self.pages = pages;
            self.repeats = true;
            self.pending = Some(feed);
        } else {
            self.replace(feed);
            self.pages = pages;
        }
    }

    fn accept(&mut self, data: Reply) {
        // Appending page 2 into a background pending refresh leaves visible shelves untouched.
        let keep_generation = matches!(&data, Reply::FeedSecond(None))
            || (matches!(&data, Reply::FeedSecond(Some(_))) && self.pending.is_some());
        if !keep_generation {
            // Rows that were visible during a refresh still referenced the old order.
            self.generation = self.generation.wrapping_add(1);
        }
        match data {
            Reply::Feed(mut feed) => {
                if self.appending {
                    if self.repeats {
                        feed.shelves.retain(|next| {
                            !self.feed.shelves.iter().any(|s| s.title == next.title)
                        });
                    }
                    self.feed.shelves.append(&mut feed.shelves);
                    self.pages += 1;
                    self.feed.more = feed
                        .more
                        .filter(|token| self.pages < 10 && Some(token) != self.feed.more.as_ref());
                } else {
                    self.accept_feed_page(feed, 2);
                }
            }
            Reply::FeedFirst(feed) => self.accept_feed_page(feed, 1),
            Reply::FeedSecond(Some(mut page)) => {
                if let Some(pending) = &mut self.pending {
                    pending.shelves.append(&mut page.shelves);
                    pending.more.clone_from(&page.more);
                    self.feed.more = page.more;
                } else {
                    self.feed.shelves.append(&mut page.shelves);
                    self.feed.more = page
                        .more
                        .filter(|token| Some(token) != self.feed.more.as_ref());
                }
                self.pages = 2;
            }
            Reply::FeedSecond(None) => {}
            Reply::Discovery(mut shelves) => {
                clean_explore(&mut shelves);
                if self.tab == Tab::Releases {
                    self.releases = shelves;
                    self.release_offsets.get_mut().clear();
                    self.releases_fetched = Some(Instant::now());
                } else {
                    if let Some(previous) = &self.mood {
                        self.mood_offsets
                            .get_mut()
                            .retain(|&i, _| previous.get(i) == shelves.get(i));
                    }
                    self.mood = Some(shelves);
                }
            }
            Reply::Charts(charts) => self.charts.accept(charts),
            Reply::Moods(mut sections) => {
                sections.retain(|section| !section.moods.is_empty());
                self.moods = sections;
                self.moods_read = true;
            }
            Reply::History(history) => {
                self.history = history;
                self.history_read = true;
            }
        }
        self.appending = false;
    }
}

/// Liked songs has a tile of its own in Shortcuts.
fn clean_feed(shelves: &mut Vec<HomeShelf>) {
    shelves.retain_mut(|shelf| {
        shelf.items.retain(
            |item| !matches!(item, HomeItem::Playlist(p) if bare_playlist_id(&p.id.0) == "LM"),
        );
        !shelf.items.is_empty()
    });
}

fn first_mixes(shelves: &[HomeShelf]) -> usize {
    let mix = |item: &HomeItem| matches!(item, HomeItem::Playlist(p) if bare_playlist_id(&p.id.0).starts_with("RDTMAK"));
    shelves
        .iter()
        .position(|s| !s.items.is_empty() && s.items.iter().all(mix))
        .unwrap_or(0)
}

fn clean_explore(shelves: &mut Vec<HomeShelf>) {
    shelves.retain(|s| !s.items.is_empty());
    for item in shelves.iter_mut().flat_map(|s| &mut s.items) {
        if let HomeItem::Playlist(p) = item
            && p.author
                .as_deref()
                .is_some_and(|a| a.starts_with("YouTube"))
        {
            p.author = None;
        }
    }
}

pub(crate) fn listening(s: &mut State) {
    let tracks = &s.browse.episodes.recent;
    let playing = s
        .player
        .as_ref()
        .and_then(|p| p.current.as_ref())
        .map(|t| &t.id);
    let mut counts = HashMap::new();
    s.home.listening = (s.settings.continue_listening && !tracks.is_empty())
        .then(|| HomeShelf {
            title: String::new(),
            strapline: None,
            items: tracks
                .iter()
                .filter(|t| Some(&t.id) != playing)
                .filter(|t| {
                    let Some(show) = t.episode.as_ref().and_then(|e| e.show.as_ref()) else {
                        return true;
                    };
                    let n = counts.entry(show.id.clone()).or_insert(0);
                    *n += 1;
                    *n <= 2
                })
                .take(6)
                .map(|t| HomeItem::Track((**t).clone()))
                .collect(),
        })
        .filter(|shelf| !shelf.items.is_empty());
    if s.home.listening.is_none() {
        s.home.listening_menu = false;
    }
}

pub(crate) fn reset(s: &mut State) {
    // Never reuse a ticket still held by a previous account's task.
    s.home.invalidate();
    if let Some((_, task)) = s.home.charts.task.take() {
        task.abort();
    }
    *s.home = Home {
        generation: s.home.generation,
        request_id: s.home.request_id,
        ..Home::default()
    };
}

/// Close what Home and the sidebar have open over themselves.
pub(crate) fn close_menus(s: &mut State) {
    crate::folders::dismiss(s);
    shortcuts::close_popup(s);
    dismiss_menu(s);
    s.home.charts.open = false;
}

pub(crate) fn enter(s: &mut State, page: Page, explore: Option<Tab>) {
    if page != Page::Home {
        s.home.band_edge = band::Edge::default();
    }
    s.home.late = false;
    if s.home
        .origin
        .as_ref()
        .is_some_and(|origin| !s.transport.catalog.accepts_write(origin))
    {
        reset(s);
    } else if s.home.task.is_some() {
        s.home.invalidate();
    }
    // A login or identity switch can leave the user on Account or Settings.
    // Home primes the sidebar in select(), other pages need that first visit too.
    if !s.home.sidebar_started && s.signed_in && s.transport.catalog.accepts_write(&s.source()) {
        if page != Page::Home {
            shortcuts::visit(s);
        }
        s.home.sidebar_started = true;
    }
    match page {
        Page::History => select(s, Tab::History),
        Page::Home => select(s, Tab::Feed),
        Page::Explore => {
            let tab = explore.unwrap_or_else(|| match &s.home.tab {
                Tab::History | Tab::Feed => Tab::Releases,
                other => other.clone(),
            });
            select(s, tab);
        }
        _ => {}
    }
}

/// What scrolls in each tab.
pub(crate) fn list_key(home: &Home) -> &'static str {
    match home.tab {
        Tab::Feed => "home-feed",
        Tab::Releases => "home-releases",
        Tab::Charts => "home-charts",
        Tab::Moods => "home-moods",
        Tab::Mood(_) => "home-mood",
        Tab::History => "home-history",
    }
}

/// The page comes out from under the song. Read again what may have changed
/// meanwhile, and leave the page as it is until the answer comes.
pub(crate) fn uncovered(s: &mut State) {
    let stale = match s.home.tab {
        Tab::Feed => !fresh(s.home.fetched),
        Tab::Releases => !fresh(s.home.releases_fetched),
        Tab::History => s.signed_in,
        _ => false,
    };
    if stale {
        request(s, false);
    }
}

/// `under` is the width the page regains when Up next closes.
pub(crate) fn view(
    s: &State,
    cx: &mut Cx<State>,
    column: &mut crate::stage::Column,
    under: f32,
) -> El {
    view::page(s, column, under, cx.window_size().0 < 72. + 340. + 540.)
}

#[cfg(feature = "probe")]
pub(crate) fn lengthen(s: &mut State) {
    for shelf in &mut s.home.feed.shelves {
        let items = shelf.items.clone();
        shelf.items = items.iter().cycle().take(12).cloned().collect();
    }
}

/// The initial sidebar loads playlists. Its album and artist chips load on demand.
#[cfg(feature = "probe")]
pub(crate) fn preview_returning(s: &mut State) -> Result<(), String> {
    let fixtures = s.transport.catalog.fixtures().ok_or("No demo catalog")?;
    use featherplay_store::LibraryList;
    let items = fixtures
        .library_playlists()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(HomeItem::Playlist)
        .collect::<Vec<_>>();
    library(&mut s.home, &items, LibraryList::Playlists);
    shortcuts::visit(s);
    Ok(())
}

fn select(s: &mut State, tab: Tab) {
    if tab == Tab::Feed {
        s.home.revisit();
        shortcuts::visit(s);
    }
    let home = &mut s.home;
    let changing = tab != home.tab;
    if changing {
        home.invalidate();
        if let Tab::Mood(mood) = &tab
            && home.mood_params != mood.params
        {
            home.mood_params.clone_from(&mood.params);
            home.mood = None;
            home.mood_offsets.get_mut().clear();
        }
        home.tab = tab;
    }
    match home.tab {
        Tab::Feed if fresh(home.fetched) => {}
        Tab::Releases if fresh(home.releases_fetched) => {}
        Tab::Moods if home.moods_read || !home.moods.is_empty() => {}
        Tab::Charts if home.charts.data.is_some() => {}
        Tab::History if !s.signed_in => {
            home.history = History::default();
            home.history_read = false;
            home.error = Some(ApiError::SignInRequired);
        }
        // On return, refresh behind the shelves that were there.
        Tab::Mood(_) if !changing && home.mood.is_some() => {}
        _ => request(s, false),
    }
}

enum Reply {
    Feed(HomeFeed),
    FeedFirst(HomeFeed),
    FeedSecond(Option<HomeFeed>),
    Discovery(Vec<HomeShelf>),
    Charts(Charts),
    Moods(Vec<MoodSection>),
    History(History),
}

#[derive(Clone)]
struct Delivery {
    generation: u64,
    request_id: u64,
    charts: bool,
    page: Page,
    append: bool,
    asked: Instant,
    source: Arc<Source>,
    cache: Option<cache::Cache>,
}

fn received(s: &mut State, reply: &mut Reply, asked: Instant) {
    match reply {
        Reply::Feed(feed) | Reply::FeedFirst(feed) | Reply::FeedSecond(Some(feed)) => {
            s.browse.saves.shelves(&mut feed.shelves, asked);
        }
        Reply::Discovery(rows) => s.browse.saves.shelves(rows, asked),
        Reply::Charts(data) => s.browse.saves.shelves(&mut data.shelves, asked),
        Reply::FeedSecond(None) => return,
        Reply::History(_) | Reply::Moods(_) => {}
    }
    crate::browse::recovery::online(s);
}

fn deliver(
    s: &mut State,
    meta: Delivery,
    mut result: Result<Reply, ApiError>,
    save: Option<Vec<HomeShelf>>,
    done: bool,
) {
    if meta.charts {
        // Chart requests can finish after a tab switch. Only an account
        // reset retires their ticket before the answer arrives.
        if s.home.charts.task.as_ref().map(|t| t.0) != Some(meta.generation) {
            return;
        }
        if done {
            s.home.charts.task = None;
        }
    } else {
        if s.home.request_id != meta.request_id {
            return;
        }
        if done {
            s.home.task = None;
        }
    }
    let current = if matches!(meta.source.as_ref(), Source::Unreachable) {
        matches!(s.source().as_ref(), Source::Unreachable)
    } else {
        s.transport.catalog.accepts_write(&meta.source)
    };
    if !current || meta.cache.as_ref().is_some_and(|c| !c.active()) {
        if !meta.charts && done {
            s.home.appending = false;
        }
        return;
    }
    if let Ok(reply) = &mut result {
        received(s, reply, meta.asked);
    }
    if meta.charts && s.home.tab != Tab::Charts {
        if let Ok(Reply::Charts(data)) = result {
            s.home.origin = Some(meta.source);
            s.home.charts.accept(data);
        }
        return;
    }
    // The Library shows some of Home's music while it has none itself.
    let borrowed = meta.page == Page::Home && s.library() == Page::Library;
    if !meta.charts && s.library() != meta.page && !borrowed {
        if done {
            s.home.appending = false;
        }
        return;
    }
    if meta.append {
        s.home.tried = None;
    } else if !matches!(result, Ok(Reply::FeedSecond(_))) {
        s.home.back = s.home.tried.take().is_some();
        s.home.late = s.browse.shelf.coming.seen();
    }
    match result {
        Ok(data) => {
            if let Some((cache, mut shelves)) = meta.cache.zip(save) {
                s.browse.saves.shelves(&mut shelves, meta.asked);
                cache.save(shelves);
            }
            s.home.origin = Some(meta.source);
            s.home.accept(data);
        }
        Err(error) => {
            if s.home.tab == Tab::Releases {
                // A failed manual refresh leaves the shelves up, but the next visit tries again.
                s.home.releases_fetched = None;
            }
            if meta.append {
                featherplay_controller::log!("home: the next page failed: {error}");
            }
            if matches!(error, ApiError::AuthExpired | ApiError::SignInRequired) {
                if let Some(cache) = meta.cache {
                    cache.forget();
                }
                let tab = s.home.tab.clone();
                reset(s);
                s.home.tab = tab;
            } else if meta.page == Page::Home
                && !meta.append
                && s.home.cached_at.is_some()
                && s.home.has_content()
                && !error.refused()
            {
                return;
            }
            s.home.error = Some(error);
        }
    }
}

async fn load(
    source: &Source,
    tab: Tab,
    more: Option<String>,
    country: Option<String>,
) -> Result<Reply, ApiError> {
    Ok(match tab {
        Tab::Feed => {
            let mut feed = match more {
                Some(token) => source.home_more(&token).await?,
                None => source.home().await?,
            };
            clean_feed(&mut feed.shelves);
            Reply::Feed(feed)
        }
        Tab::Releases => Reply::Discovery(source.new_releases().await?),
        Tab::Charts => Reply::Charts(source.charts(country.as_deref()).await?),
        Tab::Moods => Reply::Moods(source.moods().await?),
        Tab::Mood(mood) => Reply::Discovery(source.mood_playlists(&mood.params).await?.shelves),
        Tab::History => Reply::History(source.history().await?.into()),
    })
}

fn request(s: &mut State, append: bool) {
    if s.home.loading() {
        return;
    }
    let more = if append {
        let Some(token) = s.home.feed.more.clone() else {
            return;
        };
        if s.home.error.as_ref().is_some_and(ApiError::is_final) {
            // The same token gets the same answer. Home is asked afresh, and what stands
            // stays: its first shelves are left out, and its token goes on from there.
            s.home.repeats = true;
            s.home.pages = 1;
            None
        } else {
            Some(token)
        }
    } else {
        None
    };
    s.home.invalidate();
    s.home.appending = append;
    let generation = s.home.generation;
    let request_id = s.home.request_id;
    let tab = s.home.tab.clone();
    let charts = tab == Tab::Charts;
    let country = if charts {
        s.home.charts.requested.clone()
    } else {
        None
    };
    let page = tab.page();
    let source = s.source();
    let post = s.post();
    let cache = cache::reserve(s, &source);
    if tab == Tab::Feed
        && !append
        && s.home.feed.shelves.is_empty()
        && let Some(cache) = &cache
    {
        cache.preview(s, source.clone());
    }
    let meta = Delivery {
        generation,
        request_id,
        charts,
        page,
        append,
        asked: Instant::now(),
        source,
        cache,
    };
    let task = task::boxed_on(&s.transport.runtime, async move {
        if tab == Tab::Feed && !append {
            let first = match meta.source.home_first().await {
                Ok(mut feed) => {
                    clean_feed(&mut feed.shelves);
                    feed
                }
                Err(error) => {
                    post.send(move |s: &mut State| deliver(s, meta, Err(error), None, true));
                    return;
                }
            };
            let Some(token) = first.more.clone() else {
                let save = meta.cache.as_ref().map(|_| first.shelves.clone());
                post.send(move |s: &mut State| {
                    deliver(s, meta, Ok(Reply::Feed(first)), save, true);
                });
                return;
            };
            let mut cached_shelves = meta.cache.as_ref().map(|_| first.shelves.clone());
            let first_meta = meta.clone();
            post.send(move |s: &mut State| {
                deliver(s, first_meta, Ok(Reply::FeedFirst(first)), None, false);
            });
            let second = match meta.source.home_more(&token).await {
                Ok(mut page2) => {
                    clean_feed(&mut page2.shelves);
                    if let Some(shelves) = &mut cached_shelves {
                        shelves.extend(page2.shelves.iter().cloned());
                    }
                    Some(page2)
                }
                Err(error) => {
                    featherplay_controller::log!("home: the second page failed: {error}");
                    None
                }
            };
            post.send(move |s: &mut State| {
                deliver(s, meta, Ok(Reply::FeedSecond(second)), cached_shelves, true);
            });
            return;
        }
        let result = load(&meta.source, tab, more, country).await;
        let save = match (&result, &meta.cache) {
            (Ok(Reply::Feed(feed)), Some(_)) if !append => Some(feed.shelves.clone()),
            _ => None,
        };
        post.send(move |s: &mut State| deliver(s, meta, result, save, true));
    });
    if charts {
        s.home.charts.task = Some((generation, task));
    } else {
        s.home.task = Some(task);
    }
}

/// Ask again, and leave what went wrong on the page until the answer comes.
pub(crate) fn retry(s: &mut State) {
    let tried = s.home.error.clone();
    if matches!(&*s.source(), Source::Unreachable) {
        s.send(featherplay_controller::controller::Action::Reconnect);
    }
    request(s, s.home.appending);
    s.home.tried = tried;
}

/// Handlers refer to a position within an immutable catalog response. Reject a
/// retained row if a reload, navigation or account change replaced that response.
fn origin(s: &State, generation: u64) -> Option<Arc<Source>> {
    let source = s.home.origin.as_ref()?;
    (s.library() == s.home.tab.page()
        && s.home.generation == generation
        && s.transport.catalog.accepts_write(source))
    .then(|| source.clone())
}

#[cfg(any(feature = "perf-harness", feature = "probe"))]
pub(crate) fn perf_ready(s: &State) -> Result<bool, String> {
    if s.home.error.is_some() {
        return Err("Home failed to load".into());
    }
    Ok(!s.home.loading() && origin(s, s.home.generation).is_some())
}

/// What a card of the page opens.
#[cfg(all(test, feature = "probe"))]
pub(crate) fn card(s: &State, shelf: usize, i: usize) -> featherplay_controller::place::Place {
    shortcuts::place(&s.home.shelves()[shelf].items[i]).unwrap()
}

/// The page picks this song. None plays.
#[cfg(all(test, feature = "probe"))]
pub(crate) fn picks(s: &mut State, song: Track) {
    s.player = None;
    let shelf = &mut s.home.feed.shelves[0];
    shelf.items.insert(0, HomeItem::Track(song));
}

/// Home was read again, and everything on it has moved up by one place.
#[cfg(all(test, feature = "probe"))]
pub(crate) fn turned(s: &mut State) {
    let home = &mut s.home;
    home.generation += 1;
    for shelf in &mut home.feed.shelves {
        let one = shelf.items.len().min(1);
        shelf.items.rotate_left(one);
    }
    for group in &mut home.moods {
        group.moods.rotate_left(1);
    }
    if let Some(charts) = &mut home.charts.data {
        charts.countries.rotate_left(1);
    }
    shortcuts::turned(home);
}

#[cfg(all(test, feature = "probe"))]
pub(crate) fn page_sample(s: &mut State, kind: &str, state: &str) {
    match kind {
        "charts" => select(s, Tab::Charts),
        "moods" => select(s, Tab::Moods),
        "mood" => {
            with_moods(s);
            let mood = s.home.moods[0].moods[0].clone();
            select(s, Tab::Mood(mood));
        }
        "guest" => s.signed_in = false,
        _ => (),
    }
    crate::probe::wait(s, perf_ready).unwrap();
    if state.is_empty() {
        return;
    }
    let home = &mut s.home;
    home.invalidate();
    home.history = History::default();
    home.feed = Default::default();
    home.releases.clear();
    home.releases_fetched = None;
    home.mood = None;
    home.charts.data = None;
    home.moods.clear();
    match state {
        "waits" => home.task = Some(s.transport.runtime.spawn(std::future::pending())),
        "offline" => home.error = Some(ApiError::Network("offline".into())),
        "failed" => home.error = Some(ApiError::Parse("cut short".into())),
        "out" => home.error = Some(ApiError::SignInRequired),
        "empty" => (),
        _ => unreachable!(),
    }
}

#[cfg(all(test, feature = "probe"))]
pub(crate) fn with_moods(s: &mut State) {
    s.home.moods = s.transport.catalog.fixtures().unwrap().moods().unwrap();
}

/// The same as `browse::preview_wait`, for the pages that Home keeps.
#[cfg(feature = "probe")]
pub(crate) fn preview_wait(s: &mut State, kept: &mut Option<Kept>) {
    let home = &mut s.home;
    home.invalidate();
    if let Some(answer) = kept.take() {
        (home.feed, home.releases, home.releases_fetched) = answer.lists;
        (home.moods, home.history, home.charts.data) = answer.others;
        home.fetched = Some(Instant::now());
        home.late = s.browse.shelf.coming.seen();
        return;
    }
    *kept = Some(Kept {
        lists: (
            std::mem::take(&mut home.feed),
            std::mem::take(&mut home.releases),
            home.releases_fetched.take(),
        ),
        others: (
            std::mem::take(&mut home.moods),
            std::mem::take(&mut home.history),
            home.charts.data.take(),
        ),
    });
    (home.moods_read, home.history_read) = (false, false);
    (home.cached_at, home.fetched) = (None, None);
    home.task = Some(s.transport.runtime.spawn(std::future::pending()));
}

#[cfg(feature = "probe")]
pub(crate) struct Kept {
    lists: (HomeFeed, Vec<HomeShelf>, Option<Instant>),
    others: (Vec<MoodSection>, History, Option<featherplay_ytm::Charts>),
}

/// Whether the page, the shortcuts and the sidebar have all they asked for.
#[cfg(all(test, feature = "probe"))]
pub(crate) fn settled(s: &State) -> bool {
    !s.home.loading() && s.home.shortcuts.settled()
}

/// The desktop tour counts only cards that open pages, across all shelves.
#[cfg(all(feature = "perf-harness", not(feature = "probe")))]
pub(crate) fn perf_card(s: &State, index: usize) -> Option<HomeItem> {
    origin(s, s.home.generation)?;
    s.home
        .shelves()
        .iter()
        .flat_map(|shelf| &shelf.items)
        .filter(|item| !matches!(item, HomeItem::Track(_)))
        .nth(index)
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use featherplay_controller::fixtures::{FixtureSet, Fixtures};

    #[test]
    fn only_the_first_personal_mixes_lead_and_later_shelves_stay_at_the_end() {
        let fixtures = Fixtures::load_set(FixtureSet::Demo).unwrap();
        let playlist = &fixtures.library_playlists().unwrap()[0];
        let shelf = |name: &str, ids: &[&str]| HomeShelf {
            title: name.into(),
            strapline: None,
            items: ids
                .iter()
                .map(|id| {
                    let mut p = playlist.clone();
                    p.id.0 = id.to_string();
                    HomeItem::Playlist(p)
                })
                .collect(),
        };
        let mut feed = HomeFeed {
            shelves: vec![
                shelf("First", &["RDCLAK1"]),
                shelf("Only likes", &["LM"]),
                shelf("Mixed", &["RDTMAK1", "PL2"]),
                shelf("Yours", &["VLLM", "RDTMAK2"]),
                shelf("More", &["RDTMAK3"]),
            ],
            more: None,
        };
        clean_feed(&mut feed.shelves);
        let mut home = Home::default();
        home.accept(Reply::Feed(feed));
        assert_eq!(home.feed.shelves[0].title, "First");
        assert_eq!(home.feed.shelves[2].items.len(), 1);
        home.appending = true;
        home.accept(Reply::Feed(HomeFeed {
            shelves: vec![shelf("Last", &["RDTMAK4"])],
            more: None,
        }));
        let shown = [0, 1, 2, 3, 4].map(|i| home.shelves()[home.shelf_index(i)].title.as_str());
        assert_eq!(shown, ["Yours", "First", "Mixed", "More", "Last"]);
    }

    #[cfg(feature = "probe")]
    #[test]
    fn continue_listening_leaves_out_the_current_episode_until_the_next_one() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-listening-home", true).unwrap();
        let mut player = s.player.clone().unwrap();
        let items = |s: &State| {
            s.home
                .listening
                .as_ref()
                .unwrap()
                .items
                .iter()
                .map(|item| {
                    let HomeItem::Track(track) = item else {
                        panic!("expected an episode")
                    };
                    track.id.clone()
                })
                .collect::<Vec<_>>()
        };
        let recent = s.browse.episodes.recent.clone();
        for i in [0, 1] {
            player.current = Some((*recent[i]).clone());
            s.event(featherplay_controller::controller::UiEvent::Player(
                player.clone(),
            ));
            let shown = items(&s);
            assert_eq!(shown.len(), 2);
            assert!(!shown.contains(&recent[i].id));
            assert!(shown.contains(&recent[1 - i].id));
        }
    }

    #[cfg(feature = "probe")]
    #[test]
    fn narrow_listening_cards_keep_the_whole_time() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        for language in ["pt-BR", "qps-ploc"] {
            let s = crate::probe::start("still-listening-home", true).unwrap();
            assert!(featherplay_core::i18n::select(language));
            let mut rt = crate::probe::reduced(s, (480., 1100.));
            rt.step_headless(0.25);
            for (i, minutes) in [16, 48].into_iter().enumerate() {
                let key = format!("home-card-{}-{i}", shelves::LISTENING);
                let time = featherplay_core::tr!("{} min left", minutes);
                assert!(
                    rt.elements().iter().any(|e| {
                        e.path.contains(&key)
                            && e.text.as_ref().is_some_and(|text| text.ends_with(&time))
                            && !e.text_cut
                    }),
                    "{language}: {time}"
                );
            }
        }
    }

    #[cfg(feature = "probe")]
    #[test]
    fn unfinished_episodes_keep_their_place_and_hiding_keeps_their_progress() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("listening-home", true).unwrap();
        assert_eq!(s.browse.episodes.recent.len(), 4);
        assert_eq!(s.home.listening.as_ref().unwrap().items.len(), 2);
        let mut first = s.home.feed.shelves[0].clone();
        first.title = "Listen again".into();
        s.home.feed.shelves = vec![first.clone()];
        s.home.arrange();
        assert_eq!(s.home.shelf_index(1), shelves::LISTENING);
        s.home.replace(HomeFeed {
            shelves: vec![first.clone()],
            more: Some("next".into()),
        });
        assert_eq!(s.home.shelf_index(0), 0);
        assert_eq!(s.home.shelf_index(1), shelves::LISTENING);
        s.home.accept(Reply::FeedSecond(Some(HomeFeed {
            shelves: vec![first],
            more: None,
        })));
        assert_eq!(s.home.shelf_index(1), shelves::LISTENING);
        assert_eq!(s.home.shelf_index(2), 1);
        assert_eq!(s.home.feed.shelves.len(), 2);
        let mut rt = crate::probe::reduced(s, (1100., 1520.));
        let key = format!("home-card-{}-0", shelves::LISTENING);
        rt.frame(0.25);
        assert!(rt.find(&key).is_some());
        let tree = rt.accessibility_tree();
        let [_, _, width, _] = rt.presented("listening-progress-0").unwrap().0;
        assert!(width > 80.);
        let menu = format!("home-menu-{}-0", shelves::LISTENING);
        let label = tree
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some(&menu))
            .and_then(|(_, n)| n.label())
            .unwrap();
        assert!(
            label.contains("Episode menu") && label.contains("A lighthouse keeper"),
            "{label}"
        );
        rt.click("listening-options");
        rt.frame(0.25);
        rt.click("listening-hide");
        rt.frame(0.25);
        assert!(!rt.state.settings.continue_listening && rt.state.home.listening.is_none());
        assert_eq!(rt.state.browse.episodes.recent.len(), 4);
        rt.update(|s, _| {
            crate::preferences::save(
                s,
                featherplay_controller::controller::Change::ContinueListening(true),
            );
        });
        rt.frame(0.25);
        let mut actions = rt.state.transport.capture_actions();
        rt.click(&key);
        rt.frame(0.);
        let requests: Vec<_> = std::iter::from_fn(|| actions.try_recv().ok()).collect();
        use featherplay_controller::controller::{Action, QueueAction};
        let played = requests
            .iter()
            .find_map(|request| match request {
                Action::QueueFrom(
                    QueueAction::PlayFrom {
                        tracks,
                        radio: false,
                        ..
                    },
                    ..,
                ) => Some(tracks),
                _ => None,
            })
            .expect("one local episode without radio");
        assert_eq!(played.len(), 1);
        assert_eq!(played[0].id.0, "soundings03");
        rt.state.transport.restore_actions();
        reset(&mut rt.state);
        assert!(rt.state.home.listening.is_none());
    }

    #[cfg(feature = "probe")]
    #[test]
    fn changing_account_clears_home_and_rejects_the_previous_feeds_reply() {
        use featherplay_controller::controller::UiEvent;
        let mut s = crate::probe::start("home-returning", true).unwrap();
        assert!(!s.home.shelves().is_empty());
        let reply = s.hold_reply(|s| request(s, false));
        let next = Fixtures::load_set(FixtureSet::Demo).unwrap();
        s.transport.catalog.set(Source::Fixtures(Arc::new(next)));
        s.event(UiEvent::Account { signed_in: true });
        assert!(s.home.shelves().is_empty());
        reply(&mut s);
        assert!(s.home.shelves().is_empty() && s.home.loading());
    }

    #[test]
    fn a_cached_feed_keeps_its_place_until_reopened() {
        let fresh = Fixtures::load_set(FixtureSet::Recorded)
            .unwrap()
            .home()
            .unwrap();
        let mut first = fresh.shelves[0].clone();
        first.title = "Cached".into();
        let mut home = Home {
            cached_at: Some(cache::now()),
            feed: HomeFeed {
                shelves: vec![first.clone()],
                more: None,
            },
            ..Home::default()
        };
        home.accept(Reply::Feed(fresh.clone()));
        assert_eq!(home.feed.shelves, [first.clone()]);
        assert_eq!(home.feed.more, fresh.more);
        home.appending = true;
        home.accept(Reply::Feed(HomeFeed {
            shelves: vec![first],
            more: None,
        }));
        assert_eq!(home.feed.shelves.len(), 1);
        let ticket = home.generation;
        home.revisit();
        assert_ne!(home.generation, ticket);
        assert_eq!(home.feed, fresh);
        assert!(home.pending.is_none() && home.cached_at.is_none());
    }

    #[cfg(feature = "probe")]
    #[test]
    fn new_releases_keep_their_order_across_visits_for_half_an_hour() {
        let mut s = crate::probe::start("recorded-explore", true).unwrap();
        crate::probe::wait(&mut s, perf_ready).unwrap();
        let fixtures = s.transport.catalog.fixtures().unwrap();
        let releases = s.home.shelves().to_vec();
        assert!(!releases.is_empty());
        // The service can shuffle even two answers a second apart.
        s.navigate(Page::Home);
        s.navigate(Page::Explore);
        assert!(!s.home.loading());
        select(&mut s, Tab::Moods);
        crate::probe::wait(&mut s, perf_ready).unwrap();
        let mood = s.home.moods[0].moods[0].clone();
        select(&mut s, Tab::Mood(mood));
        assert!(s.home.shelves().is_empty());
        crate::probe::wait(&mut s, perf_ready).unwrap();
        assert!(!s.home.shelves().is_empty() && s.home.shelves() != releases);
        select(&mut s, Tab::Releases);
        assert!(s.home.shelves() == releases, "lost the previous releases");
        assert!(!s.home.loading());
        assert_eq!(fixtures.reads("explore_new_releases"), 1);

        s.home.releases_fetched = Some(Instant::now() - Duration::from_secs(30 * 60));
        let answer = s.hold_reply(|s| select(s, Tab::Releases));
        assert!(s.home.loading() && !s.home.waiting());
        assert!(s.home.shelves() == releases);
        answer(&mut s);
        assert_eq!(fixtures.reads("explore_new_releases"), 2);
        assert!(fresh(s.home.releases_fetched));
    }

    #[cfg(feature = "probe")]
    #[test]
    fn new_releases_retry_after_failure_and_start_over_for_another_account() {
        use featherplay_controller::controller::UiEvent;
        let mut s = crate::probe::start("explore", true).unwrap();
        crate::probe::wait(&mut s, perf_ready).unwrap();
        let late = s.hold_reply(|s| request(s, false));
        s.transport.catalog.set(Source::Unreachable);
        s.event(UiEvent::Unreachable);
        late(&mut s);
        assert!(s.home.shelves().is_empty() && s.home.waiting());
        crate::probe::wait(&mut s, |s| Ok(!s.home.loading())).unwrap();
        assert!(s.home.error.is_some());
        let failed = s.hold_reply(retry);
        assert!(s.home.loading() && s.home.tried.is_some());
        failed(&mut s);
        select(&mut s, Tab::Moods);
        select(&mut s, Tab::Releases);
        assert!(s.home.waiting());

        let next = Fixtures::load_set(FixtureSet::Recorded).unwrap();
        s.transport.catalog.set(Source::Fixtures(Arc::new(next)));
        s.event(UiEvent::Account { signed_in: true });
        assert!(s.home.shelves().is_empty() && s.home.waiting());
        crate::probe::wait(&mut s, perf_ready).unwrap();
        assert!(!s.home.shelves().is_empty());
    }

    #[cfg(feature = "probe")]
    #[test]
    fn back_keeps_the_release_shelf_when_home_refreshes() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-home", true).unwrap();
        crate::probe::wait(&mut s, perf_ready).unwrap();
        let mut fresh = s.home.feed.clone();
        fresh.shelves[0].title.push_str(" (updated)");
        s.home.accept(Reply::Feed(fresh));
        assert!(s.home.pending.is_some());
        s.navigate(Page::Explore);
        crate::probe::wait(&mut s, perf_ready).unwrap();
        check_release_shelf(s);
    }

    #[cfg(feature = "probe")]
    #[test]
    fn back_from_home_keeps_the_release_page_and_its_shelf_in_place() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-explore", true).unwrap();
        crate::probe::wait(&mut s, perf_ready).unwrap();
        check_release_shelf(s);
    }

    #[cfg(feature = "probe")]
    fn check_release_shelf(mut s: State) {
        let mut shelf = s.home.releases[0].clone();
        shelf.items = vec![shelf.items[0].clone(); 17];
        s.home.releases = vec![shelf; 5];
        let mut rt = crate::browse::tests::still(s, (1100., 660.));
        rt.click("shelf-next-0");
        rt.update(|_, tx| tx.scroll_to_instant("home-releases", 0., 120.));
        rt.frame(0.5);
        let top = rt.scroll_offset_f64("home-releases").unwrap().1;
        let first = rt.state.home.offsets().borrow()[&0].page();
        assert!(top > 0. && first > 0);
        let key = format!("home-card-0-{first}");
        let before = rt.find(&key).unwrap();
        rt.click("home");
        assert!(rt.state.home.pending.is_none());
        assert_eq!(rt.state.page, Page::Home);
        rt.click("back");
        for _ in 0..6 {
            rt.frame(0.1);
        }
        assert_eq!(rt.state.page, Page::Explore);
        assert!(fresh(rt.state.home.releases_fetched));
        assert_eq!(rt.state.home.offsets().borrow()[&0].page(), first);
        assert_eq!(rt.scroll_offset_f64("home-releases").unwrap().1, top);
        assert_eq!(rt.find(&key), Some(before));
    }

    #[cfg(feature = "probe")]
    #[test]
    fn home_keeps_its_shelf_after_explore_loads() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-home", true).unwrap();
        s.home.mixes = 0;
        lengthen(&mut s);
        let mut rt = crate::browse::tests::still(s, (1100., 960.));
        rt.click("shelf-next-0");
        rt.frame(0.5);
        let first = rt.state.home.offsets().borrow()[&0].page();
        assert!(first > 0);
        rt.update(|s, _| s.navigate(Page::Explore));
        crate::browse::tests::wait_for(&mut rt, "releases", |rt| perf_ready(&rt.state) == Ok(true));
        assert!(rt.state.home.offsets().borrow().is_empty());
        rt.update(|s, _| s.back());
        for _ in 0..6 {
            rt.frame(0.1);
        }
        assert_eq!(rt.state.page, Page::Home);
        assert_eq!(rt.state.home.offsets().borrow()[&0].page(), first);
    }

    #[cfg(feature = "probe")]
    #[test]
    fn back_from_home_keeps_the_mood_shelf_in_place() {
        use crate::browse::tests::{still, wait_for};
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("explore", true).unwrap();
        crate::probe::wait(&mut s, perf_ready).unwrap();
        with_moods(&mut s);
        let mut rt = still(s, (800., 670.));
        rt.click("tab-moods");
        rt.click("mood-0-0");
        wait_for(&mut rt, "mood", |rt| !rt.state.home.loading());
        rt.frame(0.1);
        rt.click("shelf-next-0");
        rt.frame(0.5);
        let page = rt.state.home.offsets().borrow()[&0].page();
        assert!(page > 0);
        let key = format!("home-card-0-{page}");
        let before = rt.find(&key).unwrap();
        rt.click("home");
        assert_eq!(rt.state.page, Page::Home);
        rt.click("back");
        wait_for(&mut rt, "mood again", |rt| !rt.state.home.loading());
        rt.frame(0.5);
        assert!(matches!(rt.state.home.tab, Tab::Mood(_)));
        assert_eq!(
            rt.state
                .home
                .offsets()
                .borrow()
                .get(&0)
                .map(rail::Position::page),
            Some(page)
        );
        assert_eq!(rt.find(&key), Some(before));

        rt.click("tab-moods");
        rt.click("mood-0-1");
        wait_for(&mut rt, "another mood", |rt| !rt.state.home.loading());
        assert!(rt.state.home.offsets().borrow().is_empty());
        assert!(matches!(rt.state.home.tab, Tab::Mood(_)));

        rt.click("shelf-next-0");
        assert!(rt.state.home.offsets().borrow()[&0].page() > 0);
        let mut shelves = rt.state.home.shelves().to_vec();
        shelves[0].items.reverse();
        rt.state.home.accept(Reply::Discovery(shelves));
        assert!(rt.state.home.offsets().borrow().is_empty());
    }

    #[cfg(feature = "probe")]
    #[test]
    fn back_from_a_mood_keeps_the_genre_in_place() {
        use crate::browse::tests::{still, wait_for};
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let places = [480., 1280.].map(|width| {
            let mut s = crate::probe::start("explore", true).unwrap();
            // A tile opens nothing before the page has had its first answer.
            crate::probe::wait(&mut s, crate::home::perf_ready).unwrap();
            let mut groups = s.transport.catalog.fixtures().unwrap().moods().unwrap();
            let group = &mut groups[0];
            group.moods = group.moods.iter().cycle().take(90).cloned().collect();
            s.home.moods = groups;
            let mut rt = still(s, (width, 600.));
            rt.click("tab-moods");
            rt.update(|_, tx| tx.scroll_key_to("mood-0-80", 260.));
            rt.frame(0.1);
            rt.frame(0.1);
            let before = rt.scroll_offset_f64("home-moods").unwrap().1;
            assert!(before > 100.);
            rt.click("mood-0-80");
            assert!(matches!(rt.state.home.tab, Tab::Mood(_)));
            wait_for(&mut rt, "mood", |rt| !rt.state.home.loading());
            rt.frame(0.1);
            rt.click("back");
            for _ in 0..6 {
                rt.frame(0.1);
            }
            assert!(rt.state.home.tab == Tab::Moods);
            (before, rt.scroll_offset_f64("home-moods").unwrap().1)
        });
        assert!(places.iter().all(|(left, back)| left == back), "{places:?}");
    }

    #[cfg(feature = "probe")]
    #[test]
    fn explore_and_home_have_distinct_navigation() {
        use rune::tooling::HeadlessScopeGuard;
        let _scope = HeadlessScopeGuard::enter();
        let state = crate::probe::start("home", true).unwrap();
        let mut rt = crate::browse::tests::window(state, (1280., 800.));
        assert!(rt.find("home-pick").is_some());
        rt.click("explore");
        assert_eq!(rt.state.page, Page::Explore);
        assert!(rt.find("tab-releases").is_some());
        // Use the fixture already in memory so no page load races the click.
        rt.update(|s, _| {
            s.home.moods = s.transport.catalog.fixtures().unwrap().moods().unwrap();
        });
        rt.click("tab-moods");
        assert!(rt.state.home.tab == Tab::Moods);
        rt.click("mood-0-0");
        assert!(matches!(rt.state.home.tab, Tab::Mood(_)));
        rt.click("back");
        assert!(
            rt.state.home.tab == Tab::Moods,
            "Back skipped Moods & genres"
        );
        rt.click("back");
        assert_eq!(rt.state.page, Page::Home);
        rt.update(|s, _| s.forward());
        assert!(rt.state.home.tab == Tab::Moods);
        rt.update(|s, _| s.forward());
        assert!(matches!(rt.state.home.tab, Tab::Mood(_)));
        rt.click("home");
        assert_eq!(rt.state.page, Page::Home);
        assert!(rt.find("home-pick").is_some());
        assert!(rt.find("tab-releases").is_none());
    }

    #[test]
    fn a_continuation_keeps_the_first_shelves_and_stops_at_the_end() {
        let fixtures = Fixtures::load_set(FixtureSet::Recorded).unwrap();
        let mut home = Home::default();
        home.accept(Reply::Feed(fixtures.home().unwrap()));
        let first = home.feed.shelves.clone();
        let next = fixtures
            .home_more(home.feed.more.as_deref().unwrap())
            .unwrap();
        home.appending = true;
        home.accept(Reply::Feed(next));
        assert!(home.feed.shelves.starts_with(&first));
        assert!(home.feed.shelves.len() > first.len());
        assert!(home.feed.more.is_none());
    }

    /// The recording answers any token, so no test met one the service had used up.
    #[cfg(feature = "probe")]
    #[test]
    fn a_retry_with_a_used_up_token_asks_home_afresh_and_keeps_what_stands() {
        use crate::browse::tests::wait_for;
        use rune::tooling::HeadlessScopeGuard;
        let _scope = HeadlessScopeGuard::enter();
        let state = crate::probe::start("still-recorded-home", true).unwrap();
        let fresh = state.transport.catalog.fixtures().unwrap().home().unwrap();
        let mut rt = crate::browse::tests::window(state, (1280., 800.));
        wait_for(&mut rt, "Home", |rt| settled(&rt.state));
        let stood = fresh.shelves.clone();
        rt.update(|s, _| {
            s.home.replace(HomeFeed {
                shelves: stood.clone(),
                more: Some("used up".into()),
            });
            s.home.appending = true;
            s.home.error = Some(ApiError::Parse("no contents".into()));
            request(s, true);
        });
        wait_for(&mut rt, "Home afresh", |rt| !rt.state.home.loading());
        assert!(rt.state.home.error.is_none());
        assert_eq!(rt.state.home.feed.more, fresh.more, "still the old token");
        assert_eq!(rt.state.home.feed.shelves, stood);
        rt.update(|s, _| request(s, true));
        wait_for(&mut rt, "the next page", |rt| !rt.state.home.loading());
        assert!(rt.state.home.feed.shelves.starts_with(&stood));
        assert!(rt.state.home.feed.shelves.len() > stood.len());
        assert!(rt.state.home.feed.more.is_none());
    }

    #[test]
    fn history_preserves_repeat_plays_and_skips_empty_day_headings() {
        let song = Fixtures::load_set(FixtureSet::Recorded)
            .unwrap()
            .history()
            .unwrap()
            .into_iter()
            .flat_map(|day| day.tracks)
            .next()
            .unwrap();
        let history = History::from(vec![
            HistoryDay {
                title: "Today".into(),
                tracks: vec![song.clone(), song.clone()],
            },
            HistoryDay {
                title: "Empty".into(),
                tracks: vec![],
            },
            HistoryDay {
                title: "Earlier".into(),
                tracks: vec![song],
            },
        ]);
        assert_eq!(history.tracks.len(), 3);
        assert_eq!(history.headings[&0], "Today");
        assert_eq!(history.headings[&2], "Earlier");
        assert_eq!(history.headings.len(), 2);
    }

    #[cfg(feature = "probe")]
    #[test]
    fn first_home_shows_the_first_page_before_the_second_page_arrives() {
        let mut s = crate::probe::start("still-recorded-home", true).unwrap();
        let fixtures = s.transport.catalog.fixtures().unwrap();
        let mut full = fixtures.home().unwrap();
        clean_feed(&mut full.shelves);
        reset(&mut s);
        s.home.tab = Tab::Feed;
        let replies = s.capture_replies(|s| request(s, false));
        let first = replies
            .recv_timeout(Duration::from_secs(10))
            .expect("first Home page reply");
        first(&mut s);
        assert!(s.home.has_content(), "first page shelves should be visible");
        assert!(
            !s.home.waiting(),
            "loading placeholder should clear on page 1"
        );
        assert!(
            s.home.loading(),
            "second page should still be loading after page 1 arrives"
        );
        assert!(
            s.home.shelves().len() < full.shelves.len(),
            "page 1 should land before waiting for page 2 ({} vs {})",
            s.home.shelves().len(),
            full.shelves.len()
        );
        let second = replies
            .recv_timeout(Duration::from_secs(10))
            .expect("second Home page reply");
        second(&mut s);
        assert!(!s.home.loading(), "Home should settle once page 2 arrives");
        assert_eq!(s.home.shelves(), full.shelves.as_slice());
        assert_eq!(s.home.feed.more, full.more);
    }

    #[cfg(feature = "probe")]
    #[test]
    fn leaving_home_between_pages_still_loads_page_two_on_scroll() {
        let mut s = crate::probe::start("still-recorded-home", true).unwrap();
        let fixtures = s.transport.catalog.fixtures().unwrap();
        let mut full = fixtures.home().unwrap();
        clean_feed(&mut full.shelves);
        reset(&mut s);
        s.home.tab = Tab::Feed;
        let replies = s.capture_replies(|s| request(s, false));
        let first = replies.recv_timeout(Duration::from_secs(3)).unwrap();
        first(&mut s);
        let page1_len = s.home.shelves().len();
        assert!(page1_len < full.shelves.len());
        assert!(s.home.feed.more.is_some());
        // Leave Home before page 2 lands, then return.
        s.navigate(Page::Explore);
        if let Ok(stale_second) = replies.recv_timeout(Duration::from_secs(3)) {
            stale_second(&mut s);
        }
        s.navigate(Page::Home);
        assert_eq!(s.home.shelves().len(), page1_len);
        assert!(!s.home.loading());
        assert!(s.home.feed.more.is_some());
        // Scrolling to the end still loads page 2 using page 1's continuation token.
        let scroll_reply = s.hold_reply(|s| request(s, true));
        scroll_reply(&mut s);
        assert!(!s.home.loading());
        assert_eq!(s.home.shelves(), full.shelves.as_slice());
        assert_eq!(s.home.feed.more, full.more);
    }

    #[cfg(feature = "probe")]
    #[test]
    fn account_change_between_home_pages_rejects_second_page() {
        use featherplay_controller::controller::UiEvent;
        let mut s = crate::probe::start("still-recorded-home", true).unwrap();
        reset(&mut s);
        s.home.tab = Tab::Feed;
        let replies = s.capture_replies(|s| request(s, false));
        let first = replies.recv_timeout(Duration::from_secs(3)).unwrap();
        first(&mut s);
        assert!(s.home.has_content() && s.home.loading());
        let next = Fixtures::load_set(FixtureSet::Demo).unwrap();
        s.transport.catalog.set(Source::Fixtures(Arc::new(next)));
        s.event(UiEvent::Account { signed_in: true });
        assert!(s.home.shelves().is_empty());
        if let Ok(stale_second) = replies.recv_timeout(Duration::from_secs(3)) {
            stale_second(&mut s);
        }
        assert!(s.home.shelves().is_empty() && s.home.loading());
    }

    #[cfg(feature = "probe")]
    #[test]
    fn manual_retry_after_home_error_streams_both_pages_and_marks_back() {
        use featherplay_controller::controller::UiEvent;
        let mut s = crate::probe::start("still-recorded-home", true).unwrap();
        let recorded = s.source();
        let fixtures = s.transport.catalog.fixtures().unwrap();
        let mut full = fixtures.home().unwrap();
        clean_feed(&mut full.shelves);
        // First hit the real error delivery path when unreachable.
        s.transport.catalog.set(Source::Unreachable);
        s.event(UiEvent::Unreachable);
        crate::probe::wait(&mut s, |s| Ok(!s.home.loading())).unwrap();
        assert!(s.home.error.is_some() && !s.home.has_content());
        // Restore the catalog and exercise a manual retry from the error state.
        s.transport.catalog.set((*recorded).clone());
        s.event(UiEvent::Account { signed_in: true });
        reset(&mut s);
        s.home.tab = Tab::Feed;
        s.home.error = Some(ApiError::Network("offline".into()));
        let replies = s.capture_replies(retry);
        assert!(s.home.tried.is_some());
        let first = replies.recv_timeout(Duration::from_secs(3)).unwrap();
        first(&mut s);
        assert!(s.home.error.is_none() && s.home.tried.is_none());
        assert!(
            s.home.back,
            "first page after manual retry should mark back"
        );
        assert!(s.home.has_content() && s.home.loading());
        let second = replies.recv_timeout(Duration::from_secs(3)).unwrap();
        second(&mut s);
        assert!(!s.home.loading());
        assert!(s.home.back, "second page must keep back set after retry");
        assert_eq!(s.home.shelves(), full.shelves.as_slice());
        assert_eq!(s.home.feed.more, full.more);
    }
}
