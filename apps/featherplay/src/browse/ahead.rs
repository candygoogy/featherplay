//! A card can start the first page. Only a visit reads the rest. Back and
//! Forward move completed pages between the view and a short history.
use std::time::{Duration, Instant};

use featherplay_ytm::convert::bare_playlist_id;
use rune::{BoolHandler, El, Tx, WakeKey};

use super::*;
use crate::home;

const REST: WakeKey = WakeKey::new(u64::from_be_bytes(*b"pageRest"));
const AHEAD: Duration = Duration::from_secs(60);
pub(super) const RECENT: Duration = Duration::from_secs(5 * 60);
const KEPT: usize = 6;

struct Search {
    visit: u64,
    asked: Instant,
    tabs: Vec<(SearchFilter, Content)>,
}

#[derive(Default)]
pub(super) struct Pages {
    hover: Option<Hover>,
    checked: HashSet<String>,
    reads: Vec<Read>,
    shown: Vec<(Detail, Instant, Content)>,
    // The route may already have changed by the time the view is retired.
    current: Option<(Detail, Instant)>,
    pub(super) revisiting: Option<u64>,
    searches: Vec<Search>,
    pub(super) filter: Option<SearchFilter>,
}

pub(super) struct Read {
    pub(super) detail: Detail,
    pub(super) started: Instant,
    pub(super) task: JoinHandle<First>,
}

// Also cancel if the page that took over the request is itself cancelled.
impl Drop for Read {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Detail {
    fn eligible(&self) -> bool {
        match self {
            Self::Playlist(id) | Self::SavedShow(id, _) | Self::ArtistList(id, _) => {
                !bare_playlist_id(&id.0).is_empty() && !account_playlist(&id.0)
            }
            Self::Album(id) => !id.0.is_empty(),
            Self::Artist(id) => !id.0.is_empty(),
            Self::Episode(id, _) => !id.0.is_empty(),
            Self::Releases(..) => false,
        }
    }

    pub(super) fn is_playlist(&self, id: &PlaylistId) -> bool {
        matches!(self, Self::Playlist(other) | Self::SavedShow(other, _) | Self::ArtistList(other, _) if bare_playlist_id(&other.0) == bare_playlist_id(&id.0))
    }
}

impl Browse {
    pub(crate) fn forget_playlist(&mut self, id: &PlaylistId) {
        self.covers.forget(id);
        let pages = &mut self.ahead;
        pages.reads.retain(|r| !r.detail.is_playlist(id));
        pages.shown.retain(|(d, ..)| !d.is_playlist(id));
        if pages
            .current
            .as_ref()
            .is_some_and(|(d, _)| d.is_playlist(id))
        {
            pages.current = None;
        }
    }

    /// For each distinct track in `songs`, the playlists (by their bare ids) that show it on a
    /// page that was read whole and lately: the open one, and those that Back and Forward keep.
    /// An edit forgets its page. Callers pass distinct track ids.
    pub(crate) fn lists_with(
        &self,
        songs: &[&featherplay_core::model::TrackId],
    ) -> Vec<HashSet<String>> {
        let mut found = vec![HashSet::new(); songs.len()];
        if songs.is_empty() {
            return found;
        }
        let mut slots = HashMap::with_capacity(songs.len());
        for (i, &song) in songs.iter().enumerate() {
            let prev = slots.insert(song, i);
            debug_assert!(prev.is_none(), "lists_with expects distinct track ids");
        }
        let pages = &self.ahead;
        let whole = self.task.is_none() && self.error.is_none() && !self.content.partial;
        let open = pages.current.as_ref().filter(|_| whole);
        let open = open.map(|(_, at)| (at, &self.content));
        let kept = pages.shown.iter().map(|(_, at, content)| (at, content));
        let recent = open
            .into_iter()
            .chain(kept)
            .filter(|(at, _)| at.elapsed() < RECENT);
        for (_, content) in recent {
            let Some(Rows::Playlist(p)) = content.groups.first().map(|g| &g.rows) else {
                continue;
            };
            let list = bare_playlist_id(&p.summary.id.0);
            let mut seen = 0;
            for track in &p.tracks {
                if let Some(&slot) = slots.get(&track.id)
                    && !found[slot].contains(list)
                {
                    found[slot].insert(list.to_owned());
                    seen += 1;
                    if seen == slots.len() {
                        break;
                    }
                }
            }
        }
        found
    }

    pub(crate) fn clear_pages(&mut self) {
        self.ahead = Pages::default();
    }

    // The route may already name another query. Keep the answer by visit,
    // even when the same words were searched for twice.
    pub(super) fn leave_search(&mut self, catalog: &Catalog) {
        let mut tabs = std::mem::take(&mut self.search_tabs);
        let Some(filter) = self.ahead.filter.take() else {
            return;
        };
        let Some(asked) = self.asked else { return };
        if self.writes(catalog).is_none() || asked.elapsed() >= RECENT {
            return;
        }
        if self.search_complete() {
            tabs.push((filter, std::mem::take(&mut self.content)));
        }
        if !tabs.is_empty() {
            let searches = &mut self.ahead.searches;
            if searches.len() == KEPT {
                searches.remove(0);
            }
            searches.push(Search {
                visit: self.visit,
                asked,
                tabs,
            });
        }
    }

    pub(super) fn take_search(&mut self, filter: SearchFilter) -> Option<(Instant, Content)> {
        self.ahead.filter = Some(filter);
        let visit = self.ahead.revisiting?;
        let searches = &mut self.ahead.searches;
        let index = searches.iter().position(|search| search.visit == visit)?;
        let search = searches.remove(index);
        if search.asked.elapsed() >= RECENT {
            return None;
        }
        self.search_tabs = search.tabs;
        let index = self
            .search_tabs
            .iter()
            .position(|(tab, _)| *tab == filter)?;
        Some((search.asked, self.search_tabs.swap_remove(index).1))
    }

    pub(super) fn leave_detail(&mut self) {
        if let Some((key, at)) = self.ahead.current.take()
            && self.task.is_none()
            && self.error.is_none()
            && self.source.is_some()
            && !self.content.saving
            && !self.content.partial
            && at.elapsed() < RECENT
        {
            if self.content.notes.is_some()
                && self
                    .ahead
                    .shown
                    .iter()
                    .filter(|(_, _, c)| c.notes.is_some())
                    .count()
                    >= 3
                && let Some(at) = self
                    .ahead
                    .shown
                    .iter()
                    .position(|(_, _, c)| c.notes.is_some())
            {
                self.ahead.shown.remove(at);
            }
            if self.ahead.shown.len() == KEPT {
                self.ahead.shown.remove(0);
            }
            self.ahead
                .shown
                .push((key, at, std::mem::take(&mut self.content)));
        }
    }
}

impl Pages {
    pub(super) fn search_tabs(&mut self) -> impl Iterator<Item = &mut (SearchFilter, Content)> {
        self.searches.iter_mut().flat_map(|search| &mut search.tabs)
    }

    /// When the page that is entered was asked for. That can be before the click.
    pub(super) fn asked(&self) -> Option<Instant> {
        self.current.as_ref().map(|(_, at)| *at)
    }

    pub(super) fn keep(&mut self, read: Read) {
        if self.reads.len() == 4 {
            self.reads.remove(0);
        }
        self.reads.push(read);
    }

    fn take(&mut self, key: &Detail) -> Option<Read> {
        let i = self.reads.iter().position(|r| &r.detail == key)?;
        Some(self.reads.remove(i))
    }

    pub(super) fn enter(&mut self, request: Option<&Request>) -> (Option<Content>, Option<Read>) {
        self.hover = None;
        let revisit = self.revisiting.take().is_some();
        self.shown.retain(|(_, at, _)| at.elapsed() < RECENT);
        self.searches
            .retain(|search| search.asked.elapsed() < RECENT);
        let key = match request {
            Some(Request::List(detail)) if detail.eligible() => Some(detail),
            _ => None,
        };
        self.reads.retain(|r| {
            r.started.elapsed() < AHEAD && (r.task.is_finished() || Some(&r.detail) == key)
        });
        let Some(key) = key else { return (None, None) };
        let read = self.take(key);
        // A fresh click supersedes any previous visit, even if the new read fails.
        if let Some(i) = self.shown.iter().position(|(d, ..)| d == key) {
            let (detail, at, data) = self.shown.remove(i);
            if revisit {
                self.current = Some((detail, at));
                return (Some(data), None);
            }
        }
        let at = read.as_ref().map_or_else(Instant::now, |r| r.started);
        self.current = Some((key.clone(), at));
        (None, read)
    }
}

/// A menu borrows the same first page as a hover or visit. Dropping
/// the menu cancels the read and invalidates even a reply already posted.
pub(crate) struct OwnerCheck(JoinHandle<()>, Arc<()>);

impl Drop for OwnerCheck {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl OwnerCheck {
    pub(crate) fn reason(s: &State, check: Option<&Self>) -> String {
        if check.is_some_and(|c| Arc::weak_count(&c.1) > 0) {
            s.tr("Checking who owns this playlist…")
        } else {
            s.tr("Open this playlist to check who owns it.")
        }
    }

    pub(crate) fn start(s: &mut State, id: &PlaylistId) -> Option<Self> {
        let source = s.source();
        let current = s.signed_in && crate::menus::current(s, &source);
        let known = home::has_list(s, &id.0).is_some();
        let pages = &mut s.browse.ahead;
        if !current
            || account_playlist(&id.0)
            || podcast_playlist(&id.0)
            || known
            || !s.home.web_playlist(&id.0)
            || pages.checked.contains(bare_playlist_id(&id.0))
        {
            return None;
        }
        pages.hover = None;
        let key = bare_playlist_id(&id.0).to_owned();
        let detail = Detail::Playlist(id.clone());
        let prior = pages.take(&detail).filter(|r| r.started.elapsed() < AHEAD);
        let started = prior.as_ref().map_or_else(Instant::now, |r| r.started);
        let post = s.post();
        let live = Arc::new(());
        let token = Arc::downgrade(&live);
        let task = task::boxed_on(&s.transport.runtime, async move {
            let result = match prior {
                Some(mut read) => (&mut read.task).await.ok(),
                None => Some(first(&source, Request::List(detail.clone())).await),
            };
            post.send(move |s| {
                let Some(result) = result else { return };
                if token.upgrade().is_none()
                    || !Arc::ptr_eq(&source, &s.source())
                    || !crate::menus::current(s, &source)
                {
                    return;
                }
                // A canceled menu never used its answer. Only a completed
                // request for this login can suppress a later menu's check.
                s.browse.ahead.checked.insert(key);
                let Ok(answer) = result else { return };
                let Update::Part(PlaylistPart::First(page)) = &answer.0 else {
                    return;
                };
                if !detail.is_playlist(&page.summary.id)
                    || home::has_list(s, &page.summary.id.0).is_some()
                {
                    return;
                }
                s.home.playlist_page(page);
                if let Some(on) = page.saved {
                    let item = HomeItem::Playlist(page.summary.clone());
                    home::page_says(&mut s.home, &item, on, started);
                }
                let task = s.transport.runtime.spawn(async move { Ok(answer) });
                s.browse.ahead.keep(Read {
                    detail,
                    started,
                    task,
                });
            });
        });
        Some(Self(task, live))
    }
}

struct Hover {
    detail: Detail,
    version: (u64, u64),
    at: f64,
}

fn version(s: &State) -> (u64, u64) {
    match s.library() {
        Page::Home | Page::Explore => (s.browse.generation, s.home.prepare_generation()),
        _ => s.browse.prepare_version(),
    }
}

fn suspended(s: &State) -> bool {
    s.hidden
        || s.desktop.hidden
        || s.wheel.held()
        || s.wheel.scrolling()
        || s.home.rail_scrolling()
        || s.queue_sheet_open()
        || crate::menus::visible(s)
        || crate::account::pending(s)
}

/// The page behind a card.
pub(super) fn behind(b: &Browse, item: &HomeItem) -> Option<Detail> {
    Some(match item {
        HomeItem::Album(a) => Detail::Album(a.id.clone()),
        HomeItem::Artist(a) => Detail::Artist(a.id.clone()),
        HomeItem::Playlist(p) => b.playlist_detail(&p.id),
        HomeItem::Track(_) => return None,
    })
}

pub(crate) fn watch_card(s: &State, tile: El, item: &HomeItem) -> El {
    let Some(detail) = behind(&s.browse, item) else {
        return tile;
    };
    let tile = flight::card(s, tile, item, &detail);
    watch(s, tile, detail)
}

pub(crate) fn watch_place(s: &State, tile: El, place: &Place) -> El {
    let detail = match place {
        Place::Album(id) => Detail::Album(id.clone()),
        Place::Artist(id) => Detail::Artist(id.clone()),
        Place::Playlist(id) => s.browse.playlist_detail(id),
        Place::History | Place::SavedSongs => return tile,
    };
    watch(s, tile, detail)
}

fn watch(s: &State, tile: El, detail: Detail) -> El {
    if !detail.eligible() {
        return tile;
    }
    let visit = version(s);
    let press = detail.clone();
    tile.on_hover_change(move |s: &mut State, inside, tx| {
        tx.live_only();
        if inside && visit == version(s) && !suspended(s) {
            let at = tx.clock() + 0.150;
            s.browse.ahead.hover = Some(Hover {
                detail: detail.clone(),
                version: visit,
                at,
            });
            tx.wake_at_key(REST, at);
        } else if s
            .browse
            .ahead
            .hover
            .as_ref()
            .is_some_and(|h| h.detail == detail)
        {
            s.browse.ahead.hover = None;
            tx.cancel_wake(REST);
        }
    })
    .on_pointer_move_local(|s: &mut State, _, tx| {
        tx.live_only();
        if let Some(h) = &mut s.browse.ahead.hover {
            h.at = tx.clock() + 0.150;
            tx.wake_at_key(REST, h.at);
        }
    })
    .chain_on_pressing_change_handler(BoolHandler::new(move |s: &mut State, on, tx| {
        pressed(s, &press, on, tx)
    }))
}

pub(super) fn pressed(s: &mut State, detail: &Detail, on: bool, tx: &mut Tx) {
    tx.live_only();
    let hover = s.browse.ahead.hover.as_ref();
    if on && hover.is_some_and(|h| h.detail == *detail) {
        tx.cancel_wake(REST);
        rested(s);
    }
}

pub(crate) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let dirty = super::view::poll(s, tx);
    poll_hover(s, tx);
    dirty
}

fn poll_hover(s: &mut State, tx: &mut Tx) {
    let Some(h) = &s.browse.ahead.hover else {
        return;
    };
    if suspended(s) || h.version != version(s) {
        s.browse.ahead.hover = None;
        tx.cancel_wake(REST);
    } else if tx.clock() >= h.at {
        rested(s);
    }
}

fn rested(s: &mut State) {
    let Some(h) = s.browse.ahead.hover.take() else {
        return;
    };
    let source = s.source();
    if h.version != version(s)
        || suspended(s)
        || matches!(&*source, Source::Unreachable)
        || !crate::menus::current(s, &source)
        || (s.page == Page::List && s.browse.detail.as_ref() == Some(&h.detail))
    {
        return;
    }
    let reads = &mut s.browse.ahead.reads;
    reads.retain(|r| r.started.elapsed() < AHEAD);
    if reads.iter().any(|r| r.detail == h.detail) {
        return;
    }
    let mut flying = reads
        .iter()
        .enumerate()
        .filter(|(_, r)| !r.task.is_finished());
    if let Some((oldest, _)) = flying.next()
        && flying.next().is_some()
    {
        reads.remove(oldest);
    }
    let request = Request::List(h.detail.clone());
    s.browse.ahead.keep(Read {
        detail: h.detail,
        started: Instant::now(),
        task: s
            .transport
            .runtime
            .spawn(async move { first(&source, request).await }),
    });
}
