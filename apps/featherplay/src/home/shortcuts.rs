//! Home shortcuts come from the current identity's library and counted plays.
//! A play changes the order on the next visit, never under the pointer.
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use featherplay_controller::{
    catalog::Source,
    controller::{Action, Change},
    place::Place,
    task,
};
use featherplay_core::model::{AlbumId, ArtistId, PlaylistId, Track};
use featherplay_core::{text::plain, tr, trn};
use featherplay_store::folders::{AccountFolders, FolderId};
use featherplay_store::{LibraryCache, LibraryList, SidebarKind};
use featherplay_ytm::convert::{
    LIKED_VIDEOS, account_playlist, bare_playlist_id, podcast_playlist,
};
use featherplay_ytm::{AlbumSummary, ArtistSummary, HomeItem, Identity, PlaylistSummary};
use rune::{Align, Color, El, FocusGroupAxis, Key, Side, col, el, row};
use serde::{Deserialize, Serialize};

use super::rail::{Position, Rail};
use super::{Home, Tab, shelves};
use crate::folders::Subject;
use crate::messages::{self, Message};
use crate::ui::parts::glide::{Glide, Places};
use crate::ui::parts::pop::Aimed as _;
use crate::ui::{Icon, hit, line, motion, parts, section, target, title};
use crate::{Page, State, browse, quick};

const MAX_RECENT: usize = 30;
const MAX_TILES: usize = 24;
/// Its number among the shelves. Home has fewer.
pub(super) const RAIL: usize = 999;

// Keep the existing per-identity played.json, recent.json and pinned.json representation.
#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Kind {
    #[default]
    Playlist,
    Album,
    Artist,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Entry {
    kind: Kind,
    id: String,
    title: String,
    #[serde(default)]
    subtitle: String,
    /// Whose playlist it is, for its menu.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    by: String,
    #[serde(default)]
    count: Option<u32>,
    #[serde(default)]
    single: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    web_only: bool,
    // Stored::load reads this hint from the saved PlaylistSummary. A pin
    // or a play cannot grant edit rights, even after a restart.
    #[serde(skip)]
    owned: bool,
    #[serde(default)]
    thumbnail: Option<String>,
}

impl Entry {
    fn new(kind: Kind, id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            kind,
            id: id.into(),
            title: title.into(),
            subtitle: String::new(),
            by: String::new(),
            count: None,
            single: false,
            web_only: false,
            owned: false,
            thumbnail: None,
        }
    }

    fn item(&self) -> HomeItem {
        let (title, thumbnail) = (self.title.clone(), self.thumbnail.clone());
        match self.kind {
            Kind::Playlist => HomeItem::Playlist(PlaylistSummary {
                id: PlaylistId(self.id.clone()),
                title,
                author: (!self.by.is_empty()).then(|| self.by.clone()),
                count: self.count,
                views: None,
                avatar: None,
                thumbnail,
                web_only: self.web_only,
                owned: false,
            }),
            Kind::Album => HomeItem::Album(AlbumSummary {
                id: AlbumId(self.id.clone()),
                title,
                artists: Vec::new(),
                year: None,
                thumbnail,
                single: self.single,
                list: None,
            }),
            Kind::Artist => HomeItem::Artist(ArtistSummary {
                id: ArtistId(self.id.clone()),
                name: title,
                thumbnail,
            }),
        }
    }

    fn place(&self) -> Place {
        match self.kind {
            Kind::Playlist => Place::Playlist(PlaylistId(self.id.clone())),
            Kind::Album => Place::Album(AlbumId(self.id.clone())),
            Kind::Artist => Place::Artist(ArtistId(self.id.clone())),
        }
    }

    fn tag(kind: Kind) -> &'static str {
        match kind {
            Kind::Playlist => "playlist",
            Kind::Album => "album",
            Kind::Artist => "artist",
        }
    }

    /// As it stands in the settings.
    fn key(&self) -> String {
        format!("{}:{}", Self::tag(self.kind), self.id)
    }

    fn is(&self, key: &str) -> bool {
        key.split_once(':') == Some((Self::tag(self.kind), self.id.as_str()))
    }

    fn same(&self, other: &Self) -> bool {
        self.kind == other.kind && self.id == other.id
    }

    fn valid(&self) -> bool {
        !self.id.trim().is_empty()
            && !self.title.trim().is_empty()
            // Liked songs has a place of its own, with both of its lists.
            && !(self.kind == Kind::Playlist
                && matches!(bare_playlist_id(&self.id), "LM" | LIKED_VIDEOS))
    }

    fn card(item: &HomeItem) -> Option<Self> {
        let (mut entry, thumbnail) = match item {
            HomeItem::Playlist(p) => {
                let id = bare_playlist_id(&p.id.0);
                (Self::new(Kind::Playlist, id, &p.title), &p.thumbnail)
            }
            HomeItem::Album(a) => (Self::new(Kind::Album, &a.id.0, &a.title), &a.thumbnail),
            HomeItem::Artist(a) => (Self::new(Kind::Artist, &a.id.0, &a.name), &a.thumbnail),
            HomeItem::Track(_) => return None,
        };
        entry.thumbnail.clone_from(thumbnail);
        if let HomeItem::Playlist(p) = item {
            entry.count = p.count;
            entry.by = p.author.clone().unwrap_or_default();
            entry.web_only = p.web_only;
            entry.owned = p.owned;
        }
        Some(entry)
    }
}

#[cfg(all(test, feature = "probe"))]
pub(super) fn place(item: &HomeItem) -> Option<Place> {
    Entry::card(item).map(|e| e.place())
}

#[cfg(all(test, feature = "probe"))]
pub(super) fn turned(home: &mut Home) {
    let tiles = &mut home.shortcuts.tiles;
    let one = tiles.len().min(1);
    tiles.rotate_left(one);
}

#[derive(Default)]
struct Record {
    played: Vec<Entry>,
    hidden: Vec<String>,
}

impl Record {
    fn load(cache: &LibraryCache, key: &str) -> Self {
        Self {
            played: cache.load(key, LibraryList::Played).unwrap_or_default(),
            hidden: cache.load(key, LibraryList::Hidden).unwrap_or_default(),
        }
    }

    fn note(&mut self, entry: Entry) {
        self.hidden.retain(|key| !entry.is(key));
        note(&mut self.played, entry);
    }
}

fn note(entries: &mut Vec<Entry>, entry: Entry) {
    entries.retain(|old| !entry.same(old));
    entries.insert(0, entry);
    entries.truncate(MAX_RECENT);
}

#[derive(Default)]
struct Stored {
    recent: Vec<Entry>,
    record: Record,
    filled: Vec<Entry>,
    pinned: Vec<Entry>,
    library: [Vec<Entry>; 3],
    /// What was removed from the sidebar's Recent, by key.
    away: Vec<String>,
}

impl Stored {
    fn load(cache: &LibraryCache, key: &str) -> Self {
        let playlists: Vec<PlaylistSummary> =
            cache.load(key, LibraryList::Playlists).unwrap_or_default();
        let albums: Vec<AlbumSummary> = cache.load(key, LibraryList::Albums).unwrap_or_default();
        let artists: Vec<ArtistSummary> = cache.load(key, LibraryList::Artists).unwrap_or_default();
        fn cards(items: impl Iterator<Item = HomeItem>) -> Vec<Entry> {
            items.filter_map(|item| Entry::card(&item)).collect()
        }
        Self {
            away: cache.load(key, LibraryList::Dismissed).unwrap_or_default(),
            recent: cache.load(key, LibraryList::Recent).unwrap_or_default(),
            record: Record::load(cache, key),
            filled: cache.load(key, LibraryList::Filled).unwrap_or_default(),
            pinned: cache.load(key, LibraryList::Pinned).unwrap_or_default(),
            library: [
                cards(playlists.into_iter().map(HomeItem::Playlist)),
                cards(albums.into_iter().map(HomeItem::Album)),
                cards(artists.into_iter().map(HomeItem::Artist)),
            ],
        }
    }
}

#[derive(Default)]
pub(super) struct Shortcuts {
    /// What a drag has opened in the sidebar. It is there as long as the drag,
    /// and what was chosen stays as it is.
    peek: Option<Kind>,
    sidebar_menu: Option<menu::Menu>,
    lists_focused: bool,
    // Current login only. Pins, plays and disk caches cannot prove ownership.
    playlists: HashMap<String, (String, bool)>,
    sidebar_fetching: [bool; 3],
    said: said::Said,
    web_checked: bool,
    drops: drops::Drops,
    folders: Arc<AccountFolders>,
    draft: bool,
    /// By kind, then the short list.
    sidebar_rows: [Vec<SidebarRow>; 4],
    /// Their keys are read anew with every one of these.
    sidebar_order: u64,
    /// The pin that the arrows move while they are held.
    sidebar_moves: Option<String>,
    /// How many of each are pins, which come first.
    sidebar_pins: [usize; 4],
    /// How far each is scrolled.
    tops: [std::rc::Rc<std::cell::Cell<f32>>; 4],
    /// Which one is shown, where it has its rows, and how they get there.
    placed: (usize, Places),
    glide: Glide,
    keyboard: Option<sidebar::Keyboard>,
    slide: slide::Slide,
    folding: Option<motion::Swell>,
    queue: Option<Place>,
    loading: bool,
    loaded: bool,
    stored: Stored,
    refreshed: [bool; 3],
    learned: Record,
    visits: Vec<Entry>,
    /// What was taken off Home last, and the message that offers to undo it.
    hid: Option<(Entry, u64)>,
    /// Artist channels whose own pages use another id, for this login.
    artists: HashMap<String, String>,
    /// The playlists that songs were added to in this run, before those that are stored.
    filled: Vec<Entry>,
    shown: Vec<Entry>,
    /// What was opened or played lately, which the sidebar lists after the pins.
    recent: Vec<Entry>,
    /// Whether that was taken in yet.
    followed: bool,
    left: recent::Left,
    /// Every pin in its order. Home has room for some of them.
    pins: Vec<Entry>,
    tiles: Vec<(Entry, bool)>,
    /// The one whose menu is open, and where it was asked for.
    popup: Option<(Place, Option<rune::PointerPress>)>,
    /// The pages that were built last, and how many each holds.
    rail: std::cell::Cell<Option<(Rail, usize)>>,
    demo_pins: Vec<String>,
}

pub(crate) fn queue_started(home: &mut Home, place: Option<Place>) {
    home.shortcuts.queue = place;
    home.shortcuts.left.starts();
}

#[cfg(feature = "probe")]
pub(crate) fn library(home: &mut Home, items: &[HomeItem], list: LibraryList) {
    library_read(
        home,
        items,
        list,
        [true; 2],
        [Some(Instant::now()); 2],
        None,
    );
}

/// New rows take precedence, but a missing row only means removal at the
/// end of the last page. The first disk read may arrive after a partial one.
fn merge_rows(mut fresh: Vec<Entry>, mut older: Vec<Entry>) -> Vec<Entry> {
    let seen: HashSet<_> = fresh.iter().map(|e| &e.id).collect();
    older.retain(|entry| !seen.contains(&entry.id));
    fresh.extend(older);
    fresh
}

/// Reuse successful Library reads. Home never fetches a second copy. Whether an answer was
/// complete and when it was asked for is given for Music's part and for the website's. `web` is
/// what the website listed itself, where the rows of both came together.
pub(crate) fn library_read(
    home: &mut Home,
    items: &[HomeItem],
    list: LibraryList,
    complete: [bool; 2],
    asked: [Option<Instant>; 2],
    web: Option<&[PlaylistSummary]>,
) {
    let kind = match list {
        LibraryList::Playlists => Kind::Playlist,
        LibraryList::Albums => Kind::Album,
        LibraryList::Artists => Kind::Artist,
        _ => return,
    };
    let slot = kind as usize;
    let sc = &mut home.shortcuts;
    let mut entries: Vec<_> = items.iter().filter_map(Entry::card).collect();
    if list == LibraryList::Artists {
        canonical_entries(&sc.artists, &mut entries);
    }
    let counts = sc.said.listed(kind, &entries, complete, asked, web);
    // The rows of a part stay until a complete one takes their place.
    let part = |e: &Entry| usize::from(e.web_only);
    let mut older = std::mem::take(&mut sc.stored.library[slot]);
    older.retain(|e| !(counts[part(e)] && complete[part(e)]));
    entries.retain(|e| counts[part(e)]);
    sc.stored.library[slot] = if counts[0] {
        merge_rows(entries, older)
    } else {
        merge_rows(older, entries)
    };
    if counts[0] {
        // A pending or partial web supplement cannot undo a completed
        // Music read. A new login starts with fresh shortcuts.
        sc.refreshed[slot] |= complete[0];
        // Only a complete list can retire an owner.
        if kind == Kind::Playlist && complete[0] {
            let ids: HashSet<_> = sc.stored.library[slot].iter().map(|e| &e.id).collect();
            sc.playlists.retain(|id, _| ids.contains(id));
        }
        home.playlist_answers(items.iter().filter_map(|item| match item {
            HomeItem::Playlist(p) => Some(p),
            _ => None,
        }));
    }
    let sc = &mut home.shortcuts;
    sc.order_sidebar(slot);
    sc.sidebar_order += 1;
    if sc.placed.0 == slot {
        sc.move_rows(slot);
    }
}

pub(crate) fn storage(s: &State, source: &Source) -> Option<(LibraryCache, String)> {
    let Source::Live(api) = source else {
        return None;
    };
    Some((
        s.transport.catalog.library_cache(source)?,
        api.identity().key(),
    ))
}

/// The same to read from, also while nobody can be reached.
pub(crate) fn reading(s: &State, source: &Source) -> Option<(LibraryCache, String)> {
    if !matches!(source, Source::Unreachable) {
        return storage(s, source);
    }
    let identity = s.settings.identity.as_deref().unwrap_or("");
    Some((
        s.transport.catalog.library_cache(source)?,
        Identity::from_key(identity)?.key(),
    ))
}

/// What the PC keeps of the library, the kinds by turns.
pub(super) fn saved(home: &Home) -> impl Iterator<Item = HomeItem> {
    let lists = &home.shortcuts.stored.library;
    let most = lists.iter().map(Vec::len).max().unwrap_or(0);
    let turns = (0..most).flat_map(|i| lists.iter().filter_map(move |list| list.get(i)));
    turns.filter(|entry| entry.valid()).map(Entry::item)
}

fn canonical(artists: &HashMap<String, String>, entry: &mut Entry) -> bool {
    if entry.kind == Kind::Artist
        && let Some(page) = artists.get(&entry.id)
    {
        entry.id.clone_from(page);
        return true;
    }
    false
}

// Both ids can be there already. Keep whichever came first.
fn canonical_entries(artists: &HashMap<String, String>, entries: &mut Vec<Entry>) -> bool {
    if artists.is_empty() {
        return false;
    }
    let mut changed = false;
    for entry in entries.iter_mut() {
        changed |= canonical(artists, entry);
    }
    if changed {
        let mut seen = HashSet::new();
        entries.retain(|e| e.kind != Kind::Artist || seen.insert(e.id.clone()));
    }
    changed
}

fn canonical_key(artists: &HashMap<String, String>, key: &mut String) -> bool {
    let id = key.strip_prefix("artist:");
    let page = id.and_then(|id| artists.get(id));
    let page = page.map(|page| format!("artist:{page}"));
    page.map(|page| *key = page).is_some()
}

fn canonical_keys(artists: &HashMap<String, String>, keys: &mut Vec<String>) -> bool {
    let mut changed = false;
    for key in keys.iter_mut() {
        changed |= canonical_key(artists, key);
    }
    if changed {
        let mut seen = HashSet::new();
        keys.retain(|key| seen.insert(key.clone()));
    }
    changed
}

impl Stored {
    fn canonicalize(&mut self, artists: &HashMap<String, String>) {
        canonical_entries(artists, &mut self.pinned);
        canonical_entries(artists, &mut self.record.played);
        canonical_entries(artists, &mut self.recent);
        canonical_entries(artists, &mut self.library[Kind::Artist as usize]);
        canonical_keys(artists, &mut self.record.hidden);
        canonical_keys(artists, &mut self.away);
    }
}

pub(crate) fn artist_page(s: &mut State, channel: String, page: String) {
    let source = s.source();
    if !same_login(s, &source)
        || channel == page
        || channel.is_empty()
        || page.is_empty()
        || s.home.shortcuts.artists.get(&channel) == Some(&page)
    {
        return;
    }
    let backing = storage(s, &source);
    let alias = HashMap::from([(channel, page)]);
    if !reconcile(s, backing.as_ref().map(|(_, key)| key.as_str()), &alias) {
        return;
    }
    refresh(s);
    // The page can beat the first cache read, or arrive behind a queued play.
    if let Some((cache, key)) = backing {
        task::write_in_order(move || save_artist_page(&cache, &key, &alias));
    }
}

fn reconcile(s: &mut State, identity: Option<&str>, alias: &HashMap<String, String>) -> bool {
    if let Some(identity) = identity
        && let Some(mut pins) = s.settings.pins.get(identity).cloned()
        && canonical_keys(alias, &mut pins)
        && !crate::preferences::save(s, Change::Pins(identity.to_owned(), pins))
    {
        return false;
    }
    let sc = &mut s.home.shortcuts;
    sc.artists.extend(alias.clone());
    canonical_keys(alias, &mut sc.demo_pins);
    canonical_keys(alias, &mut sc.learned.hidden);
    sc.left.canonicalize(alias);
    sc.said.canonicalize(alias);
    sc.stored.canonicalize(alias);
    for entries in [
        &mut sc.learned.played,
        &mut sc.visits,
        &mut sc.shown,
        &mut sc.recent,
    ] {
        canonical_entries(alias, entries);
    }
    true
}

fn artist_pages(cache: &LibraryCache, key: &str) -> HashMap<String, String> {
    cache
        .load(key, LibraryList::ArtistPages)
        .unwrap_or_default()
}

fn update<T: Default + serde::de::DeserializeOwned + Serialize>(
    cache: &LibraryCache,
    key: &str,
    list: LibraryList,
    change: impl FnOnce(&mut T) -> bool,
) -> bool {
    if let Err(e) = cache.update(key, list, change) {
        log::warn!("updating {list:?}: {}", e.kind());
        return false;
    }
    true
}

/// Saves the lists that `change` says it changed.
fn amend(cache: &LibraryCache, key: &str, change: impl Fn(&mut Vec<Entry>) -> bool) {
    for list in [
        LibraryList::Played,
        LibraryList::Recent,
        LibraryList::Pinned,
    ] {
        update(cache, key, list, &change);
    }
}

fn save_artist_page(cache: &LibraryCache, key: &str, alias: &HashMap<String, String>) {
    update(
        cache,
        key,
        LibraryList::ArtistPages,
        |pages: &mut HashMap<String, String>| {
            pages.extend(alias.clone());
            true
        },
    );
    amend(cache, key, |entries| canonical_entries(alias, entries));
    for list in [LibraryList::Hidden, LibraryList::Dismissed] {
        update(cache, key, list, |keys| canonical_keys(alias, keys));
    }
}

pub(crate) fn opened(s: &mut State, item: &HomeItem) {
    let source = s.source();
    if !same_login(s, &source) {
        return;
    }
    let Some(mut entry) = Entry::card(item).filter(Entry::valid) else {
        return;
    };
    let now = std::time::Instant::now();
    if entry.kind == Kind::Playlist && !s.browse.saves.keep(&entry.id, &mut entry.title, now) {
        return;
    }
    let sc = &mut s.home.shortcuts;
    canonical(&sc.artists, &mut entry);
    note(&mut sc.visits, entry.clone());
    recent::back(s, &source, &entry);
    if let Some((cache, key)) = storage(s, &source) {
        task::write_in_order(move || {
            save_visit(&cache, &key, LibraryList::Recent, entry);
        });
    }
}

fn save_visit(cache: &LibraryCache, key: &str, list: LibraryList, entry: Entry) -> bool {
    update(cache, key, list, |entries| {
        note(entries, entry);
        true
    })
}

pub(crate) fn played(s: &mut State, place: Place, label: String, track: &Track) {
    let source = s.source();
    // A sign-in or identity switch can leave the old queue playing. Only learn
    // from a place deliberately selected since the last account reset.
    if !s.signed_in
        || s.home.shortcuts.queue.as_ref() != Some(&place)
        || !s.transport.catalog.accepts_write(&source)
    {
        return;
    }
    let (kind, id) = match place {
        Place::Playlist(id) if s.browse.saves.gone(&id.0) => return,
        Place::Playlist(id) => (Kind::Playlist, bare_playlist_id(&id.0).to_string()),
        Place::Album(id) => (Kind::Album, id.0),
        Place::Artist(id) => (Kind::Artist, id.0),
        Place::History | Place::SavedSongs => return,
    };
    let mut entry = Entry::new(kind, id, label);
    if kind == Kind::Playlist
        && let Some(title) = s.browse.saves.local_title(&entry.id)
    {
        let title = s.home.known(&entry.id).map_or(title, |p| p.0);
        title.clone_into(&mut entry.title);
    }
    if !entry.valid() {
        return;
    }
    if kind == Kind::Album {
        entry.subtitle = shelves::artists(&track.artists);
        entry.thumbnail.clone_from(&track.thumbnail);
    }
    let shortcuts = &s.home.shortcuts;
    canonical(&shortcuts.artists, &mut entry);
    let stored = &shortcuts.stored;
    let known = stored.pinned.iter().chain(stored.library.iter().flatten());
    let known = known.chain(&shortcuts.visits).chain(&stored.recent);
    let known = known.chain(&stored.record.played);
    let mut known = known.filter(|e| e.same(&entry));
    let picture = known.clone().find_map(|e| e.thumbnail.clone());
    let by = known.find(|e| !e.by.is_empty()).map(|e| e.by.clone());
    entry.thumbnail = picture.or(entry.thumbnail);
    entry.by = by.unwrap_or_default();
    if kind == Kind::Artist && entry.thumbnail.is_none() {
        let photo = crate::controls::artist_photo(s, &ArtistId(entry.id.clone()));
        entry.thumbnail = photo.map(str::to_owned);
    }
    // What was removed while it plays is back once somebody starts it again.
    let stays = s.home.shortcuts.left.goes_on(&entry);
    let learns = s.settings.shortcut_suggestions;
    // Without suggestions no play is kept. Starting it still takes back its removal.
    if !learns && (stays || !recent::is_away(&s.home.shortcuts, &entry)) {
        return;
    }
    let shortcuts = &mut s.home.shortcuts;
    if learns {
        shortcuts.learned.note(entry.clone());
    }
    let hidden = shortcuts.learned.hidden.clone();
    if stays {
        recent::stays(s, &source, &entry);
    } else {
        note(&mut shortcuts.visits, entry.clone());
        recent::back(s, &source, &entry);
    }
    if let Some((cache, key)) = storage(s, &source) {
        // A play can precede Home's first cache read. Merge it with the saved
        // record in the same ordered job as the write, using this login's permit.
        task::write_in_order(move || {
            let played = entry.key();
            if !stays {
                save_visit(&cache, &key, LibraryList::Recent, entry.clone());
            }
            if learns && save_visit(&cache, &key, LibraryList::Played, entry) {
                save_hidden(&cache, &key, &[played], hidden);
            }
        });
    }
}

/// Returns whether a shortcut also needs the new artist picture.
pub(crate) fn artist_pictured(s: &mut State, id: &ArtistId, photo: &str) -> bool {
    let source = s.source();
    if !same_login(s, &source) {
        return false;
    }
    let sc = &mut s.home.shortcuts;
    let id = sc.artists.get(&id.0).unwrap_or(&id.0).clone();
    let mut changed = false;
    for entries in [
        &mut sc.stored.pinned,
        &mut sc.stored.recent,
        &mut sc.stored.record.played,
        &mut sc.learned.played,
        &mut sc.visits,
        &mut sc.shown,
        &mut sc.recent,
    ] {
        changed |= picture(entries, &id, photo);
    }
    if !changed {
        return false;
    }
    refresh(s);
    if let Some((cache, key)) = storage(s, &source) {
        let photo = photo.to_owned();
        task::write_in_order(move || {
            amend(&cache, &key, |entries| picture(entries, &id, &photo));
        });
    }
    true
}

fn picture(entries: &mut [Entry], artist: &str, photo: &str) -> bool {
    let bare = |e: &&mut Entry| e.kind == Kind::Artist && e.id == artist && e.thumbnail.is_none();
    let found = entries.iter_mut().filter(bare);
    found.map(|e| e.thumbnail = Some(photo.to_owned())).count() > 0
}

/// Songs were put into this playlist, so more of them may be.
pub(crate) fn filled(s: &mut State, id: &PlaylistId, title: &str) {
    let source = s.source();
    let entry = Entry::new(Kind::Playlist, bare_playlist_id(&id.0), title);
    if !entry.valid() {
        return;
    }
    note(&mut s.home.shortcuts.filled, entry.clone());
    if let Some((cache, key)) = storage(s, &source) {
        task::write_in_order(move || {
            save_visit(&cache, &key, LibraryList::Filled, entry);
        });
    }
}

impl Home {
    pub(crate) fn hide_shows(&mut self, shows: &crate::browse::podcasts::Shows) {
        let sc = &mut self.shortcuts;
        let slot = Kind::Playlist as usize;
        let rows = &mut sc.stored.library[slot];
        let count = rows.len();
        rows.retain(|p| !shows.contains(&p.id));
        sc.playlists.retain(|id, _| !shows.contains(id));
        if count != rows.len() {
            sc.order_sidebar(slot);
            sc.order_short();
            sc.sidebar_order += 1;
            sc.move_rows(sc.placed.0);
        }
    }

    /// The destination picker and the sidebar's first answer know only Music.
    pub(crate) fn playlist_cards(
        &mut self,
        items: &[HomeItem],
        complete: bool,
        asked: Option<Instant>,
    ) {
        let list = LibraryList::Playlists;
        library_read(self, items, list, [complete, false], [asked; 2], None);
    }

    pub(crate) fn web_playlist(&self, id: &str) -> bool {
        self.shortcuts.stored.library[Kind::Playlist as usize]
            .iter()
            .any(|entry| entry.web_only && entry.id == bare_playlist_id(id))
    }

    pub(crate) fn web_received(&mut self) {
        self.shortcuts.web_checked = true;
    }

    /// Every live list of Music's reports the name and owner together. The first
    /// occurrence wins across overlapping pages.
    pub(crate) fn playlist_answers<'a>(&mut self, rows: impl Iterator<Item = &'a PlaylistSummary>) {
        let sc = &mut self.shortcuts;
        let mut seen = HashSet::new();
        for p in rows {
            let id = bare_playlist_id(&p.id.0);
            let listed = !account_playlist(id) && !podcast_playlist(id) && !p.web_only;
            if listed && seen.insert(id) {
                sc.playlists.insert(id.into(), (p.title.clone(), p.owned));
            }
        }
        sc.sidebar_order += 1;
    }

    pub(crate) fn playlist_page(&mut self, p: &featherplay_ytm::Playlist) {
        let id = bare_playlist_id(&p.summary.id.0);
        // Collaborators can edit songs too. An editable header alone cannot grant ownership.
        let sc = &mut self.shortcuts;
        if let Some((title, owned)) = sc.playlists.get_mut(id) {
            title.clone_from(&p.summary.title);
            *owned = p.summary.owned || p.editable && *owned;
        } else if p.summary.owned {
            sc.playlists
                .insert(id.into(), (p.summary.title.clone(), true));
        }
        sc.sidebar_order += 1;
    }

    pub(crate) fn forget_playlist(&mut self, id: &PlaylistId) {
        self.shortcuts.playlists.remove(bare_playlist_id(&id.0));
        self.shortcuts.sidebar_order += 1;
    }

    pub(crate) fn playlist_version(&self) -> u64 {
        self.shortcuts.sidebar_order
    }

    pub(crate) fn folders_changed(
        &mut self,
        data: Arc<AccountFolders>,
        draft: bool,
        moved: Option<&Subject>,
    ) {
        let sc = &mut self.shortcuts;
        let slot = Kind::Playlist as usize;
        let top = sc.tops[slot].get();
        let mut was = sc.places(slot, top);
        let count = sc.sidebar_rows[slot].len();
        let before = std::mem::replace(&mut sc.folders, data);
        sc.draft = draft;
        sc.order_sidebar(slot);
        sc.sidebar_order += 1;
        if sc.placed.0 == slot {
            sc.placed.1 = sc.places(slot, 0.);
            let now = sc.places(slot, top);
            if now != was {
                // Land the dropped row and its children in the gap. A pin
                // keeps its own place, even when its folder moves.
                match moved {
                    Some(Subject::Folder(id)) => {
                        was.remove(&sidebar::folder_key(id));
                        was.remove(&format!("empty-{}", id.0));
                        if let Some(f) = before.folder(id).or_else(|| sc.folders.folder(id)) {
                            was.retain(|key, at| {
                                now.get(key) == Some(at) || !f.playlists.contains(key)
                            });
                        }
                    }
                    Some(Subject::Playlist(id)) if was.get(id) != now.get(id) => {
                        was.remove(id);
                    }
                    _ => {}
                }
                sc.folding = (sc.sidebar_rows[slot].len() < count && !sc.glide.moving())
                    .then(motion::Swell::default);
                sc.glide.go(&was, &now);
            }
        }
    }

    pub(crate) fn folder_row(&self, id: &str) -> bool {
        let sc = &self.shortcuts;
        let slot = Kind::Playlist as usize;
        (sc.sidebar_pins[slot]..sc.sidebar_rows[slot].len()).any(|i| {
            sc.sidebar_entry(slot, i)
                .is_some_and(|(entry, _)| entry.id == id)
        })
    }

    pub(crate) fn playlist_preview(&self) -> Vec<HomeItem> {
        self.shortcuts.stored.library[Kind::Playlist as usize]
            .iter()
            .filter(|e| e.valid())
            .map(|e| self.shortcuts.card_of(e))
            .collect()
    }

    pub(crate) fn library_matches(&self, ids: &HashSet<&str>) -> Option<usize> {
        let sc = &self.shortcuts;
        let slot = Kind::Playlist as usize;
        let found = sc.stored.library[slot]
            .iter()
            .filter(|e| ids.contains(e.id.as_str()))
            .count();
        (found == ids.len() || sc.said.whole(Kind::Playlist).is_some()).then_some(found)
    }

    pub(crate) fn folder_choices(&self) -> impl Iterator<Item = (&str, &str)> {
        let sc = &self.shortcuts;
        let mut seen = HashSet::new();
        sc.pins
            .iter()
            .chain(&sc.recent)
            .chain(&sc.stored.library[Kind::Playlist as usize])
            .filter(move |e| e.kind == Kind::Playlist && e.valid() && seen.insert(&e.id))
            .map(|e| (e.id.as_str(), e.title.as_str()))
    }

    pub(crate) fn show_folder_list(s: &mut State) {
        if sidebar_list(s) != Kind::Playlist as usize {
            sidebar::choose(s, false, Kind::Playlist);
        }
        if s.sidebar.expandable(s) {
            crate::shell::open_sidebar(s);
        }
    }

    /// Only a live answer for this login can say which lists are ours.
    pub(crate) fn destinations(
        &self,
    ) -> Option<featherplay_ytm::api::LibraryRead<Vec<PlaylistSummary>>> {
        let sc = &self.shortcuts;
        let slot = Kind::Playlist as usize;
        let mut seen = HashSet::new();
        let rows: Vec<_> = sc.stored.library[slot]
            .iter()
            .filter(|e| matches!(sc.playlists.get(&e.id), Some((_, true))) && seen.insert(&e.id))
            .filter_map(|e| match sc.card_of(e) {
                HomeItem::Playlist(p) => Some(p),
                _ => None,
            })
            .collect();
        let complete = sc.refreshed[slot];
        (complete || !rows.is_empty()).then_some(featherplay_ytm::api::LibraryRead {
            rows,
            complete,
            error: None,
        })
    }

    /// The account's own playlists, the likeliest for one more song first, at most this many,
    /// and whether all of them are known.
    pub(crate) fn own_playlists(&self, most: usize, suggest: bool) -> (Vec<PlaylistSummary>, bool) {
        let sc = &self.shortcuts;
        let library = &sc.stored.library[Kind::Playlist as usize];
        let played = sc.learned.played.iter().chain(&sc.stored.record.played);
        let known = sc.filled.iter().chain(&sc.stored.filled);
        let known = known.chain(played.filter(|_| suggest));
        let known = known.chain(&sc.pins).chain(library);
        let mine = |e: &&Entry| {
            e.kind == Kind::Playlist
                && e.valid()
                && matches!(sc.playlists.get(&e.id), Some((_, true)))
        };
        let mut seen = HashSet::new();
        let lists = known.filter(mine).filter(|e| seen.insert(e.id.as_str()));
        // What was noted can have an earlier name.
        let named = |e| library.iter().find(|l| l.same(e)).unwrap_or(e);
        let lists = lists.take(most).map(|e| match sc.card_of(named(e)) {
            HomeItem::Playlist(list) => list,
            _ => unreachable!("a playlist"),
        });
        (lists.collect(), sc.refreshed[Kind::Playlist as usize])
    }
}

/// The account has these from now on, or no longer, under each of their ids.
pub(crate) fn changed(s: &mut State, items: &[(HomeItem, Vec<String>)], on: bool) {
    for (item, ids) in items {
        let made = matches!(item, HomeItem::Playlist(p)
            if p.owned && crate::playlists::made(s, bare_playlist_id(&p.id.0)));
        if let Some(kind) = Entry::card(item).map(|entry| entry.kind) {
            let (has, now) = (Some(Has::of(item, on)), Instant::now());
            for id in ids {
                let key = Entry::new(kind, bare_playlist_id(id), "").key();
                s.home.shortcuts.said.says(key, has, now);
            }
        }
        s.home.shortcuts.learn(item, ids, on, made);
    }
    refresh(s);
}

impl Shortcuts {
    fn learn(&mut self, item: &HomeItem, ids: &[String], on: bool, made: bool) {
        let Some(mut entry) = Entry::card(item).filter(|entry| !podcast_playlist(&entry.id)) else {
            return;
        };
        canonical(&self.artists, &mut entry);
        let list = &mut self.stored.library[entry.kind as usize];
        let is = |e: &Entry| e.same(&entry) || ids.contains(&e.id);
        if !on {
            list.retain(|e| !is(e));
            // A pin of it stays, and has no Remove of its own any more.
            if entry.kind == Kind::Playlist {
                self.playlists.retain(|id, _| !ids.contains(id));
            }
        } else {
            if matches!(item, HomeItem::Playlist(p) if p.owned) {
                self.playlists
                    .insert(entry.id.clone(), (entry.title.clone(), true));
            }
            if made {
                // Above the other recent rows, in the short sidebar too.
                note(&mut self.recent, entry.clone());
            }
            if !list.iter().any(is) {
                if entry.kind == Kind::Playlist {
                    self.playlists
                        .entry(entry.id.clone())
                        .or_insert_with(|| (entry.title.clone(), false));
                }
                list.insert(0, entry);
            }
        }
    }
}

#[cfg(all(test, feature = "probe"))]
impl Home {
    /// The ids of every album that the full list shows.
    pub(crate) fn sidebar_albums(&self) -> Vec<String> {
        let (sc, slot) = (&self.shortcuts, Kind::Album as usize);
        let rows = (0..sc.sidebar_rows[slot].len()).filter_map(|i| sc.sidebar_entry(slot, i));
        rows.map(|(entry, _)| entry.id.clone()).collect()
    }

    pub(crate) fn shortcut_tile_count(&self) -> usize {
        self.shortcuts.tiles.len()
    }
}

#[cfg(all(test, feature = "probe"))]
pub(crate) fn show_everything(s: &mut State, on: bool) {
    s.settings.sidebar_short = !on;
}

/// Each pin once, with what is known of it.
fn pinned_entries<'a>(pins: &[String], known: impl Iterator<Item = &'a Entry>) -> Vec<Entry> {
    let mut wanted: HashMap<_, Option<&Entry>> = pins
        .iter()
        .filter_map(|key| Some((key.split_once(':')?, None)))
        .collect();
    for entry in known.filter(|entry| entry.valid()) {
        if let Some(found) = wanted.get_mut(&(Entry::tag(entry.kind), entry.id.as_str())) {
            found.get_or_insert(entry);
        }
    }
    let found = pins.iter().filter_map(|key| key.split_once(':'));
    found
        .filter_map(|key| wanted.remove(&key)?.cloned())
        .collect()
}

impl Shortcuts {
    /// Takes in what was opened or played since. Only when a list is shown, never under
    /// the pointer.
    fn follow_recent(&mut self) {
        self.followed = true;
        self.recent.clear();
        // Some versions recorded plays alone. Keep those behind known visits.
        let (record, away) = (&self.stored.record, &self.stored.away);
        for entry in self
            .visits
            .iter()
            .chain(&self.stored.recent)
            .chain(&record.played)
        {
            if entry.valid()
                && !away.iter().any(|key| entry.is(key))
                && !self.recent.iter().any(|e| e.same(entry))
            {
                self.recent.push(entry.clone());
                if self.recent.len() == MAX_RECENT {
                    break;
                }
            }
        }
    }

    fn rebuild(&mut self, pins: &[String], suggest: bool) {
        let library = self.stored.library.iter().flatten();
        let played = self.shown.iter().chain(&self.stored.record.played);
        let known = self.stored.pinned.iter().chain(library.clone());
        self.pins = pinned_entries(pins, known.chain(played.clone()));
        // Liked songs is always first.
        const MOST: usize = MAX_TILES - 1;
        let mut tiles: Vec<_> = self
            .pins
            .iter()
            .take(MOST)
            .map(|e| (e.clone(), true))
            .collect();
        if suggest {
            for entry in played.chain(library) {
                if tiles.len() == MOST {
                    break;
                }
                if self.stored.record.hidden.iter().any(|key| entry.is(key))
                    && !self.shown.iter().any(|e| entry.same(e))
                {
                    continue;
                }
                if entry.valid() && !tiles.iter().any(|(e, _)| entry.same(e)) {
                    tiles.push((entry.clone(), false));
                }
            }
        }
        self.tiles = tiles;
    }
}

fn refresh(s: &mut State) {
    let sc = &mut s.home.shortcuts;
    if let Some((mut entry, told)) = sc.hid.take() {
        canonical(&sc.artists, &mut entry);
        if sc.learned.hidden.iter().any(|key| entry.is(key)) {
            sc.hid = Some((entry, told));
        } else {
            // A pin or a play took it back, so there is nothing left to undo.
            s.withdraw(told);
        }
    }
    let pins = reading(s, &s.source()).and_then(|(_, key)| s.settings.pins.get(&key));
    let pins = pins
        .cloned()
        .unwrap_or_else(|| s.home.shortcuts.demo_pins.clone());
    s.home
        .shortcuts
        .rebuild(&pins, s.settings.shortcut_suggestions);
    let list = sidebar_list(s);
    s.home.shortcuts.reorder(list);
}

/// Applies sidebar and shortcut-suggestion changes from a settings file or Undo.
pub(crate) fn settings_changed(s: &mut State) {
    let sc = &mut s.home.shortcuts;
    sc.peek = None;
    sc.shown.clone_from(&sc.learned.played);
    sc.follow_recent();
    refresh(s);
    if sidebar_list(s) != SHORT {
        sidebar::ensure(s, sidebar_kind(s));
    }
}

pub(super) fn visit(s: &mut State) {
    let source = s.source();
    if !s.signed_in || !s.transport.catalog.accepts_write(&source) {
        return;
    }
    // Menus and drops ask whose playlist one is, whatever is listed.
    crate::folders::ensure_loaded(s);
    sidebar::ensure(s, Kind::Playlist);
    let list = sidebar_list(s);
    if list != SHORT {
        sidebar::ensure(s, sidebar_kind(s));
    }
    let shortcuts = &mut s.home.shortcuts;
    shortcuts.popup = None;
    shortcuts.sidebar_menu = None;
    shortcuts.shown.clone_from(&shortcuts.learned.played);
    // The whole list stays as it is until it is asked for again.
    if list == SHORT || !shortcuts.followed {
        shortcuts.follow_recent();
    }
    if !shortcuts.loaded
        && !shortcuts.loading
        && let Some((cache, key)) = reading(s, &source)
    {
        s.home.shortcuts.loading = true;
        let asked = std::time::Instant::now();
        let post = s.post();
        task::blocking_detached(&s.transport.runtime, move || {
            let saved = crate::browse::confirmed::load(&cache, &key);
            let mut stored = Stored::load(&cache, &key);
            let shows = crate::browse::podcasts::Shows::from_disk(&cache, &key);
            let mut pages = artist_pages(&cache, &key);
            post.send(move |s| {
                if Arc::ptr_eq(&s.source(), &source)
                    && cache.active()
                    && s.transport.catalog.accepts_write(&source)
                {
                    let shortcuts = &mut s.home.shortcuts;
                    let known = std::mem::take(&mut shortcuts.stored.library);
                    for (rows, known) in stored.library.iter_mut().zip(known) {
                        rows.retain(|e| shortcuts.said.asked(e.kind, e.web_only).is_none());
                        *rows = merge_rows(known, std::mem::take(rows));
                    }
                    pages.extend(shortcuts.artists.clone());
                    for entries in [
                        &mut stored.library[Kind::Playlist as usize],
                        &mut stored.pinned,
                        &mut stored.recent,
                        &mut stored.record.played,
                        &mut stored.filled,
                    ] {
                        entries.retain_mut(|e| {
                            e.kind != Kind::Playlist
                                || s.browse.saves.keep(&e.id, &mut e.title, asked)
                        });
                    }
                    // What was opened before this came is recent all the same.
                    let visits = &shortcuts.visits;
                    stored
                        .away
                        .retain(|key| !visits.iter().any(|entry| entry.is(key)));
                    shortcuts.stored = stored;
                    s.browse.saves.restore(saved, asked);
                    for (item, ids, on) in s.browse.saves.playlist_changes(asked) {
                        shortcuts.learn(item, ids, on, false);
                        if on {
                            shortcuts.said.confirmed(item);
                        }
                    }
                    let open = s.library() == crate::Page::Library;
                    s.browse.restore_shows(shows, open);
                    crate::browse::podcasts::known(s);
                    reconcile(s, Some(&key), &pages);
                    let shortcuts = &mut s.home.shortcuts;
                    shortcuts.follow_recent();
                    shortcuts.loaded = true;
                    shortcuts.loading = false;
                    refresh(s);
                    recent::ensure(s);
                }
            });
        });
    }
    refresh(s);
    if s.home.shortcuts.loaded {
        recent::ensure(s);
    }
}

pub(super) fn visible(s: &State) -> bool {
    s.settings.shortcuts && s.signed_in && s.transport.catalog.accepts_write(&s.source())
}

/// The short list, after those of the three kinds.
const SHORT: usize = 3;
/// So many rows are higher than any window.
const SEEN: usize = 60;

/// The kind that the tabs of the sidebar are on.
fn sidebar_kind(s: &State) -> Kind {
    s.home
        .shortcuts
        .peek
        .unwrap_or(match s.settings.sidebar_kind {
            SidebarKind::Playlists => Kind::Playlist,
            SidebarKind::Albums => Kind::Album,
            SidebarKind::Artists => Kind::Artist,
        })
}

/// The list that the sidebar shows, in `sidebar_rows`.
fn sidebar_list(s: &State) -> usize {
    if s.settings.sidebar_short && s.home.shortcuts.peek.is_none() {
        SHORT
    } else {
        sidebar_kind(s) as usize
    }
}

/// Where this stands in the list that the sidebar shows, and whether as a pin.
fn sidebar_row<'a>(s: &'a State, place: &Place) -> Option<(usize, &'a Entry, bool)> {
    let (sc, list) = (&s.home.shortcuts, sidebar_list(s));
    let mut rows = 0..sc.sidebar_rows[list].len();
    rows.find_map(|i| {
        let (entry, pin) = sc.sidebar_entry(list, i)?;
        (entry.place() == *place).then_some((i, entry, pin))
    })
}

#[derive(Clone, Copy)]
enum SidebarRow {
    Pin(usize),
    Recent(usize),
    Library(usize),
    Folder(usize),
    /// With none in it, or this many that stand among the pins.
    Empty(usize, usize),
    Draft,
}

impl Shortcuts {
    #[cfg(all(test, feature = "probe"))]
    pub(super) fn settled(&self) -> bool {
        !self.loading && !self.sidebar_fetching.contains(&true)
    }

    fn reorder(&mut self, list: usize) {
        for slot in 0..3 {
            self.order_sidebar(slot);
        }
        self.order_short();
        self.move_rows(list);
        self.sidebar_order += 1;
    }

    // Keep only indices. Refresh these when the underlying lists change so
    // scrolling the sidebar never scans or copies the catalog.
    fn order_sidebar(&mut self, slot: usize) {
        let rows = &mut self.sidebar_rows[slot];
        rows.clear();
        let mut seen = HashSet::new();
        for (i, entry) in self.pins.iter().enumerate() {
            if entry.kind as usize == slot && seen.insert(&entry.id) {
                rows.push(SidebarRow::Pin(i));
            }
        }
        self.sidebar_pins[slot] = rows.len();
        for (i, entry) in self.recent.iter().enumerate() {
            if entry.kind as usize == slot && entry.valid() && seen.insert(&entry.id) {
                rows.push(SidebarRow::Recent(i));
            }
        }
        for (i, entry) in self.stored.library[slot].iter().enumerate() {
            if entry.valid() && seen.insert(&entry.id) {
                rows.push(SidebarRow::Library(i));
            }
        }
        if slot != Kind::Playlist as usize || (self.folders.is_empty() && !self.draft) {
            return;
        }
        // Never rebuild the catalogue on scroll. Resolve membership against
        // unpinned rows only, preserving any missing or pinned slots on disk.
        let mut rows = std::mem::take(&mut self.sidebar_rows[slot]);
        let rest = rows.split_off(self.sidebar_pins[slot]);
        let id = |r: &SidebarRow| match r {
            SidebarRow::Recent(i) => &self.recent[*i].id,
            SidebarRow::Library(i) => &self.stored.library[slot][*i].id,
            _ => unreachable!(),
        };
        let mut by_id: HashMap<_, _> = rest.iter().enumerate().map(|(i, r)| (id(r), i)).collect();
        let pinned = |member: &&String| {
            let mut pins = self.pins.iter();
            pins.any(|pin| pin.kind == Kind::Playlist && pin.id == **member)
        };
        if self.draft {
            rows.push(SidebarRow::Draft);
        }
        for (i, folder) in self.folders.folders().iter().enumerate() {
            rows.push(SidebarRow::Folder(i));
            let start = rows.len();
            for member in &folder.playlists {
                if let Some(at) = by_id.remove(member)
                    && folder.open
                {
                    rows.push(rest[at]);
                }
            }
            if folder.open && rows.len() == start {
                let pins = folder.playlists.iter().filter(pinned).count();
                rows.push(SidebarRow::Empty(i, pins));
            }
        }
        rows.extend(rest.into_iter().filter(|r| by_id.contains_key(id(r))));
        self.sidebar_rows[slot] = rows;
    }

    /// The pins of every kind, then what was opened or played lately.
    fn order_short(&mut self) {
        let rows = &mut self.sidebar_rows[SHORT];
        rows.clear();
        rows.extend((0..self.pins.len()).map(SidebarRow::Pin));
        self.sidebar_pins[SHORT] = rows.len();
        for (i, entry) in self.recent.iter().enumerate() {
            if entry.valid() && !self.pins.iter().any(|e| e.same(entry)) {
                rows.push(SidebarRow::Recent(i));
            }
        }
    }

    /// Where the rows of a list are that can be seen when it is scrolled this far.
    fn places(&self, list: usize, top: f32) -> Places {
        let first = ((top - sidebar::above(list)) / sidebar::ROW) as usize;
        self.places_from(list, first, top)
    }

    fn places_from(&self, list: usize, first: usize, top: f32) -> Places {
        let head = sidebar::above(list);
        let pins = self.sidebar_pins[list];
        let len = sidebar::shown(self, list);
        let rows = (first..len).take(SEEN).filter_map(|i| {
            let key = self.row_id(list, i)?;
            let gap = if pins > 0 && i >= pins {
                sidebar::gap(list)
            } else {
                0.
            };
            let y = head + i as f32 * sidebar::ROW + gap - top;
            Some((key, [0., y]))
        });
        rows.collect()
    }

    /// A pin or what was played takes its place among the others. The first list
    /// of all is just there, and one that is scrolled stays where it is: Rune holds
    /// what is in sight when something comes in above it.
    fn move_rows(&mut self, list: usize) {
        let now = self.places(list, 0.);
        let (was, old) = std::mem::replace(&mut self.placed, (list, now));
        let now = &self.placed.1;
        if was == list && !old.is_empty() && old != *now && self.tops[list].get() <= 0. {
            self.glide.go(&old, now);
        }
    }

    /// The card that a row stands for, as far as the sidebar knows it.
    fn card_of(&self, entry: &Entry) -> HomeItem {
        let mut card = entry.item();
        if let HomeItem::Playlist(p) = &mut card
            && let Some((title, owned)) = self.playlists.get(&entry.id)
        {
            p.title.clone_from(title);
            p.owned = *owned;
        }
        card
    }

    fn row_id(&self, list: usize, i: usize) -> Option<String> {
        let folders = self.folders.folders();
        Some(match *self.sidebar_rows[list].get(i)? {
            SidebarRow::Folder(j) => sidebar::folder_key(&folders[j].id),
            SidebarRow::Empty(j, _) => format!("empty-{}", folders[j].id.0),
            SidebarRow::Draft => "sidebar-folder-draft".into(),
            _ => self.sidebar_entry(list, i)?.0.id.clone(),
        })
    }

    fn sidebar_entry(&self, list: usize, i: usize) -> Option<(&Entry, bool)> {
        match *self.sidebar_rows[list].get(i)? {
            SidebarRow::Folder(_) | SidebarRow::Empty(..) | SidebarRow::Draft => None,
            SidebarRow::Pin(j) => self.pins.get(j).map(|entry| (entry, true)),
            SidebarRow::Recent(j) => self.recent.get(j).map(|entry| (entry, false)),
            SidebarRow::Library(j) => {
                let library = self.stored.library.get(list)?;
                library.get(j).map(|entry| (entry, false))
            }
        }
    }
}

pub(crate) fn poll_sidebar_rows(s: &mut State, tx: &mut rune::Tx) -> bool {
    let (hidden, reduced) = (s.hidden, s.wheel.reduced.get());
    let list = sidebar_list(s);
    let sc = &mut s.home.shortcuts;
    let tick = (&*tx).into();
    // Give the retiring ink a head start so the next title never covers it.
    if let Some(fold) = &mut sc.folding {
        fold.step(true, motion::speed::TOUCH, tick, !hidden && !reduced);
        if fold.value() >= 0.9 {
            sc.folding = None;
        }
    }
    let mut gone = false;
    let moving = sc.folding.is_some() || {
        let (moving, out) = sc.glide.step(tick, hidden, reduced);
        gone = !out.is_empty();
        moving
    };
    let (sliding, arrived) = sc.slides(tx, !hidden && !reduced);
    if gone {
        sc.close_up(list);
    }
    sidebar::keep_keyboard(s, tx);
    if moving || sliding || gone {
        tx.wake_after(std::time::Duration::ZERO);
    }
    drops::poll(s, tx) || gone || arrived
}

fn same_login(s: &State, source: &Arc<Source>) -> bool {
    s.signed_in && same_source(s, source)
}

fn same_source(s: &State, source: &Arc<Source>) -> bool {
    Arc::ptr_eq(&s.source(), source) && s.transport.catalog.accepts_write(source)
}

mod drops;
mod menu;
mod recent;
mod said;
mod sidebar;
mod slide;
pub(crate) use drops::{folder_target, opened_by_drag, opens_sidebar};
#[cfg(all(test, feature = "probe"))]
pub(crate) use menu::is_open as menu_open;
pub(crate) use menu::{
    ALBUM_TOOLS, PLAYLIST_TOOLS, dismiss as dismiss_menu, liked_menu, page_tools,
};
#[cfg(feature = "probe")]
pub(crate) use recent::preview_recent;
pub(crate) use recent::{page_left, page_shown, save_last};
use said::has;
pub(crate) use said::{Has, has_list, page_says};
#[cfg(all(test, feature = "probe"))]
pub(crate) use sidebar::sidebar_key;
pub(crate) use sidebar::{RECENT_ROWS, playlist_changed, scrolls_pages, sidebar, sidebar_head};
use slide::Reach;

pub(super) fn close_popup(s: &mut State) {
    s.home.listening_menu = false;
    s.home.shortcuts.popup = None;
}

fn active(s: &State, source: &Arc<Source>) -> bool {
    s.library() == Page::Home
        && s.home.tab == Tab::Feed
        && s.settings.shortcuts
        && same_login(s, source)
        && !crate::account::pending(s)
}

pub(super) fn row_view(s: &State, width: f32, beside: bool) -> Option<El> {
    if !visible(s) {
        return None;
    }
    let sc = &s.home.shortcuts;
    let size = if beside { 54. } else { 48. };
    let gap = if beside { 16. } else { 12. };
    let len = sc.tiles.len() + 1;
    let fit = if beside {
        // Grow by columns rather than stretching each pin across a wide page.
        ((width + gap) / 400.).ceil().max(2.) as usize
    } else if width >= 756. {
        4
    } else if width >= 540. {
        3
    } else if width >= 352. {
        2
    } else {
        1
    };
    let rows = if beside {
        4
    } else if fit == 2 {
        3
    } else {
        2
    };
    let cell = (width + gap) / fit as f32 - gap;
    let cell = if s.fit_shelves() { cell } else { cell.floor() };
    let places = fit * rows;
    let grid = if len > places {
        paged(s, width, [cell, gap], [fit, rows], beside)
    } else {
        let page = one_page(s, width, [cell, size, gap], [fit, rows]);
        if beside {
            page
        } else {
            // There can be more than a page when Home is opened again, as when the
            // library was read meanwhile. What is below must not move then.
            col().child(head(s, UNDER, None)).child(page)
        }
    };
    let mut grid = col().key("home-shortcuts").w(width).child(grid);
    if let Some((place, at)) = &sc.popup
        && let Some(i) = (0..len).find(|&i| place_at(s, i).as_ref() == Some(place))
    {
        let menu = actions_menu(s, i, place, at.as_ref());
        let menu = crate::ui::motion::pop(menu, s.wheel.reduced.get());
        grid = grid.portal("home-popup", menu);
    }
    Some(grid)
}

/// They all have room, and what is left of it says how one is pinned.
fn one_page(s: &State, width: f32, [cell, size, gap]: [f32; 3], [cols, rows]: [usize; 2]) -> El {
    let tiles = s.home.shortcuts.tiles.len() + 1;
    let hint = !s.home.shortcuts.tiles.iter().any(|(_, pinned)| *pinned);
    let span = cols - tiles % cols;
    let hint_width = span as f32 * (cell + gap) - gap;
    let hint = hint && tiles < rows * cols && hint_width >= 300.;
    let entries = tiles + usize::from(hint);
    let lines = (0..entries).step_by(cols).map(|first| {
        let places = first..(first + cols).min(entries);
        row().gap(gap).children(places.map(|i| {
            if i < tiles {
                tile(s, i, cell, size, true)
            } else {
                hint_tile(s, hint_width, size)
            }
        }))
    });
    list(s).w(width).gap(gap).children(lines)
}

fn list(s: &State) -> El {
    col().role("list").label(s.tr("Shortcuts"))
}

/// Between the name and the shortcuts, where they have the page's whole width.
const UNDER: f32 = 12.;

fn head(s: &State, under: f32, dots: Option<El>) -> El {
    let name = section(&s.theme, &s.tr("Shortcuts"));
    let line = row().h(32.).gap(14.).center_y().child(name).children(dots);
    col().h(32. + under).child(line)
}

/// Pages with the same places on each, so nothing below them moves.
fn paged(
    s: &State,
    width: f32,
    [cell, gap]: [f32; 2],
    [cols, rows]: [usize; 2],
    beside: bool,
) -> El {
    let sc = &s.home.shortcuts;
    let size = 48.;
    // With the head, as high as the song beside it.
    let (under, between) = if beside { (16., 8.) } else { (UNDER, gap) };
    let len = sc.tiles.len() + 1;
    let places = cols * rows;
    let rail = Rail {
        index: RAIL,
        generation: s.home.generation,
        columns: len.div_ceil(places),
        per_page: 1,
        step: width + gap,
        pages: true,
        reach: 0.,
    };
    if let Some((_, before)) = sc.rail.replace(Some((rail, places)))
        && before != places
        && let Some(position) = s.home.feed_offsets.borrow_mut().get_mut(&RAIL)
    {
        position.regroup(before, places);
    }
    let now = s
        .home
        .feed_offsets
        .borrow()
        .get(&RAIL)
        .map_or(0, Position::page);
    let dots = dots(s, rail.columns, now.min(rail.columns - 1));
    let head = head(s, under, Some(dots));
    let high = rows as f32 * (size + between) - between;
    rail.view(
        s,
        (width, high, gap),
        &Default::default(),
        head,
        |page, whole, _| {
            let first = page * places;
            let lines = (0..rows).map(|line| {
                let first = first + line * cols;
                let tiles = (first..first + cols).filter(|i| *i < len);
                row()
                    .gap(gap)
                    .children(tiles.map(|i| tile(s, i, cell, size, whole)))
            });
            list(s)
                .key(format!("shortcuts-{page}"))
                .w(width)
                .gap(between)
                .children(lines)
        },
    )
}

/// How many pages there are, and which one this is.
fn dots(s: &State, pages: usize, now: usize) -> El {
    let t = &s.theme;
    let dot = |ink| el().size(6., 6.).radius(3.).fill(ink);
    row()
        .key("shortcut-pages")
        .gap(6.)
        .a11y_hidden()
        .children((0..pages).map(|page| {
            let on = dot(t.text).absolute(0., 0.);
            dot(t.overlay(0.2, 0.2)).child(motion::lit(on, page == now, s.wheel.reduced.get()))
        }))
}

fn place_at(s: &State, i: usize) -> Option<Place> {
    if i == 0 {
        Some(Place::Playlist(PlaylistId("LM".into())))
    } else {
        Some(s.home.shortcuts.tiles.get(i - 1)?.0.place())
    }
}

fn details(s: &State, i: usize) -> (String, String, bool) {
    if i == 0 {
        return (s.tr("Liked songs"), s.tr("Everything you liked"), false);
    }
    let (entry, pin) = &s.home.shortcuts.tiles[i - 1];
    let kind = s.tr(match entry.kind {
        Kind::Artist => "Artist",
        Kind::Album if entry.single => "Single",
        Kind::Album => "Album",
        Kind::Playlist => "Playlist",
    });
    let subtitle = if let Some(count) = entry.count {
        format!("{kind} · {}", trn!("{n} song" | "{n} songs" % count))
    } else if entry.subtitle.is_empty() {
        kind
    } else {
        format!("{kind} · {}", plain(&entry.subtitle))
    };
    (plain(&entry.title).into_owned(), subtitle, *pin)
}

/// A playlist without a picture of its own shows the covers of its songs.
fn entry_art(s: &State, entry: &Entry, side: f32, corner: f32) -> El {
    let four = match entry.place() {
        Place::Playlist(id) if entry.thumbnail.is_none() => browse::of_songs(s, &id, side, 1.),
        _ => None,
    };
    match four {
        Some(four) => four.clip_rounded(corner),
        None => s.image_in(entry.thumbnail.as_deref(), side, corner),
    }
}

fn caption(s: &State, name: &str, subtitle: &str, pin: bool, size: f32) -> El {
    let t = &s.theme;
    let mut detail = row().h(17.).gap(4.).center_y();
    if pin {
        detail = detail.child(
            Icon::Pin
                .element(13., t.dim)
                .role("image")
                .label(tr!("one item" => "Pinned")),
        );
    }
    col()
        .grow(1.)
        .min_w(0.)
        .child(
            row().h(22.).center_y().child(
                title(t, name, if size >= 104. { 16. } else { 14. })
                    .shrink()
                    .help_when_truncated(name),
            ),
        )
        .child(
            detail.child(
                line(subtitle, 12., 400., t.dim)
                    .shrink()
                    .help_when_truncated(subtitle),
            ),
        )
}

fn hint_tile(s: &State, width: f32, size: f32) -> El {
    let t = &s.theme;
    row()
        .size(width, size)
        .center_y()
        .radius(10.)
        .border(1.5, t.border)
        .pr(12.)
        .child(row().w(56.).center().child(Icon::Pin.element(22., t.dim)))
        .child(caption(
            s,
            &s.tr("Pin what you play most"),
            &s.tr("Right-click a playlist, album or artist"),
            false,
            64.,
        ))
}

pub(crate) fn liked_art(s: &State, size: f32) -> El {
    artwork(s, 0, size, 0.)
}

fn artwork(s: &State, i: usize, size: f32, radius: f32) -> El {
    let t = &s.theme;
    if i == 0 {
        let tile = row().size(size, size).center();
        let (base, ink) = if t.high_contrast {
            (tile.fill(t.solid), t.on_solid)
        } else {
            (
                tile.linear_gradient(
                    135f32.to_radians(),
                    [
                        (0., Color::srgb(if t.dark { 0xff3b55 } else { 0xcc1036 })),
                        (1., Color::srgb(0x7a0e20)),
                    ],
                ),
                Color::WHITE,
            )
        };
        return base.child(
            Icon::Unlike.element((size * if size < 32. { 0.5 } else { 0.31 }).round(), ink),
        );
    }
    let entry = &s.home.shortcuts.tiles[i - 1].0;
    let radius = if entry.kind == Kind::Artist {
        size / 2.
    } else {
        radius
    };
    entry_art(s, entry, size, radius).border(1., t.overlay(0.078, 0.102))
}

fn ground(s: &State, key: &str, name: &str, cell: f32, size: f32, open: bool) -> El {
    let t = &s.theme;
    let response = motion::fade(motion::HOVER);
    let item = target(t, key, name)
        .size(cell, size)
        .radius(10.)
        .gap(12.)
        .pr(16.)
        .press(t.overlay(0.065, 0.065))
        .hover_motion(response, response)
        .press_motion(response, response);
    if t.hover_held {
        item
    } else {
        let wash = el()
            .key("shortcut-highlight")
            .absolute(0., 0.)
            .radius(10.)
            .size(cell, size);
        let tint = t.overlay(0.08, 0.08);
        item.hover_group_pointer().child(if open {
            wash.fill(tint)
        } else {
            wash.group_fill(tint)
        })
    }
}

fn play(s: &mut State, place: Place, shuffle: bool) {
    close_popup(s);
    quick::play_place(s, place, shuffle);
}

fn open_item(s: &mut State, i: usize, place: Place) {
    close_popup(s);
    if i == 0 {
        browse::liked(s);
    } else {
        browse::open_place(s, place);
    }
}

fn context(s: &State, base: El, i: usize, place: &Place) -> El {
    let place = place.clone();
    let source = s.source();
    let open = move |s: &mut State, at| {
        if active(s, &source)
            && (i > 0 || !s.following())
            && place_at(s, i).as_ref() == Some(&place)
        {
            menu::dismiss(s);
            s.home.shortcuts.popup = Some((place.clone(), at));
        }
    };
    base.on_secondary_press({
        let open = open.clone();
        move |s: &mut State, at, _| open(s, Some(at))
    })
    .on_key_preview(move |s: &mut State, e, tx| {
        if crate::ui::parts::menu::menu_key(e) {
            let open = open.clone();
            crate::ui::parts::menu::focused(tx, &crate::scene::list(s), None, move |s, _, _| {
                open(s, None)
            });
            true
        } else {
            false
        }
    })
}

/// One that is not on the page that shows takes no focus.
fn tile(s: &State, i: usize, cell: f32, size: f32, shows: bool) -> El {
    let Some(place) = place_at(s, i) else {
        return el();
    };
    let key = format!("home-shortcut-{i}");
    let (name, subtitle, pinned) = details(s, i);
    let t = &s.theme;
    let is_menu = matches!(&s.home.shortcuts.popup, Some((p, _)) if p == &place);
    let mut base = ground(s, &key, &name, cell, size, is_menu).focusable(shows);
    let current = s
        .player
        .as_ref()
        .is_some_and(|p| p.queue.playing_from.page.as_ref() == Some(&place));
    let pause = current && s.player.as_ref().is_some_and(|p| p.playing);
    let label = if pause {
        s.tr("Pause {}").replace("{}", &name)
    } else if i == 0 && !current {
        s.tr("Shuffle Liked songs")
    } else {
        s.tr("Play {}").replace("{}", &name)
    };
    let inset = if matches!(place, Place::Artist(_)) {
        (size / 8.).round()
    } else {
        0.
    };
    let d = size - 2. * inset;
    // The tile is as round as its picture, and leaves the ring of what is on it whole.
    let shape = [10., 6., 6., 10.];
    let picture = row().size(size, size).center().clip_corners(shape);
    let mut art = row().size(size, size);
    art = art.child(picture.child(artwork(s, i, d, 6.)));
    let play_key = format!("home-shortcut-play-{i}");
    if current {
        let (diam, at) = if size >= 104. { (24., 6.) } else { (20., 4.) };
        art = art.child(
            parts::cover::disc(row(), diam)
                .absolute(at, size - at - diam)
                .group_opacity(1., 0.)
                .group_focus_within(play_key.as_str())
                .child(Icon::NowPlaying.element(diam - 6., Color::WHITE)),
        );
    }
    if current || !s.following() {
        let icon = if pause {
            Icon::Pause
        } else if i == 0 && !current {
            Icon::Shuffle
        } else {
            Icon::Play
        };
        let source = s.source();
        let key = play_key;
        // As the picture is, with an artist's own circle.
        let round = if inset > 0. { [size / 2.; 4] } else { shape };
        let veil = row()
            .size(d, d)
            .corners(round)
            .center()
            .fill(Color::BLACK.alpha(0.65))
            .group_press()
            .press_fill(Color::BLACK.alpha(0.88))
            .child(icon.element((size * 0.25 + 4.).round(), Color::WHITE));
        let veil = if s.holds(&key) {
            veil
        } else {
            veil.group_opacity(0., 1.).group_focus_within(key.as_str())
        };
        let button = parts::keeps(target(t, &key, &label), &key)
            .absolute(0., 0.)
            .size(size, size)
            .corners(round)
            .center()
            .focusable(shows)
            .press_group()
            .child(veil);
        let [what, item] = [place.clone(), place.clone()];
        let act = move |s: &mut State, _: &mut rune::Tx| {
            if active(s, &source) && place_at(s, i).as_ref() == Some(&item) {
                if s.player
                    .as_ref()
                    .is_some_and(|p| p.queue.playing_from.page.as_ref() == Some(&item))
                {
                    s.send(Action::Toggle);
                } else {
                    play(s, item.clone(), i == 0);
                }
            }
        };
        let button = context(s, button, i, &place);
        art = art.child(button.on_aimed_press(move |_| what.clone(), act));
    }
    base = base
        .child(art)
        .child(caption(s, &name, &subtitle, pinned, size));
    let source = s.source();
    let tile = crate::browse::watch_place(s, context(s, base, i, &place), &place);
    let what = place.clone();
    tile.on_aimed_press(
        move |_| what.clone(),
        move |s: &mut State, _| {
            if active(s, &source) && place_at(s, i).as_ref() == Some(&place) {
                open_item(s, i, place.clone());
            }
        },
    )
}

pub(super) fn panel(s: &State, key: &str, anchor: &str, width: f32) -> El {
    let panel = crate::ui::transient_popup(close_popup)
        .key(key)
        .w(width)
        .padding(6.)
        .radius(12.)
        .anchored_fit(anchor, Side::Bottom, Align::End, 8.)
        .focus_return(anchor)
        .hit()
        .role("menu")
        .focus_group()
        .focus_group_axis(FocusGroupAxis::Vertical)
        .focus_group_wrap(true);
    crate::frosted::Surface::Menu.apply(s, s.look.menu(panel))
}

#[derive(Clone, Copy, PartialEq)]
enum Command {
    Play,
    Shuffle,
    Pin,
    Unpin,
    Earlier,
    Later,
    Hide,
    Playlist(menu::Pick),
}

fn actions_menu(s: &State, i: usize, place: &Place, at: Option<&rune::PointerPress>) -> El {
    use Command::*;
    use menu::Pick;
    let anchor = format!("home-shortcut-{i}");
    let mut menu = panel(s, "home-shortcut-actions", &anchor, 248.);
    if let Some(at) = at {
        menu = menu.anchored_rect_fit([at.x, at.y, 0., 0.], Side::Bottom, Align::Start, 0.);
    }
    let sc = &s.home.shortcuts;
    let mut items = Vec::new();
    if !s.following() {
        items.extend([
            (Play, "Play", Icon::Play),
            (Shuffle, "Shuffle", Icon::Shuffle),
        ]);
    }
    if i > 0 {
        if let Place::Playlist(id) = place {
            if !s.following() {
                if !podcast_playlist(&id.0) {
                    items.push((Playlist(Pick::Radio), "Start radio", Icon::Radio));
                }
                items.push((Playlist(Pick::Next), "Play next", Icon::Next));
                items.push((Playlist(Pick::Enqueue), "Add to queue", Icon::Queue));
            }
            if !account_playlist(&id.0) {
                items.push((Playlist(Pick::Copy), "Copy link", Icon::Open));
            }
        }
        if sc.tiles[i - 1].1 {
            items.push((Unpin, "Unpin", Icon::Pin));
            if i > 1 {
                items.push((Earlier, /* tr */ "Move left", Icon::Back));
            }
            if sc.tiles.get(i).is_some_and(|(_, pin)| *pin) {
                items.push((Later, /* tr */ "Move right", Icon::Forward));
            }
        } else {
            items.extend([
                (Pin, "Pin", Icon::Pin),
                (Hide, /* tr */ "Remove from Shortcuts", Icon::Close),
            ]);
        }
    }
    for (command, label, icon) in items {
        let name = s.tr(label);
        let source = s.source();
        let place = place.clone();
        menu = menu.child(
            hit(&s.theme, &format!("home-shortcut-action-{label}"), &name)
                .role("menuitem")
                .focus_ring(2., -2., s.theme.accent)
                .h(36.)
                .px(8.)
                .gap(12.)
                .child(icon.element(20., s.theme.text))
                .child(
                    line(&name, 14., 400., s.theme.text)
                        .shrink()
                        .help_when_truncated(&name),
                )
                .on_press(move |s: &mut State, tx: &mut rune::Tx| {
                    if !active(s, &source)
                        || place_at(s, i).as_ref() != Some(&place)
                        || !matches!(&s.home.shortcuts.popup, Some((p, _)) if p == &place)
                    {
                        return;
                    }
                    close_popup(s);
                    match command {
                        Play | Shuffle => play(s, place.clone(), command == Shuffle),
                        _ => {
                            if let Some((entry, _)) = s.home.shortcuts.tiles.get(i - 1) {
                                let entry = entry.clone();
                                if let Playlist(pick) = command {
                                    menu::playlist_action(s, tx, &entry, pick);
                                } else {
                                    let key = entry.key();
                                    change(s, entry, command);
                                    if matches!(command, Pin | Earlier | Later) {
                                        follow(s, &key, tx);
                                    }
                                }
                            }
                        }
                    }
                }),
        );
    }
    parts::menu::scrolling(menu)
}

fn pinned(s: &State, kind: Kind, id: &str) -> Option<bool> {
    let source = s.source();
    let pins = if matches!(&*source, Source::Fixtures(_)) {
        &s.home.shortcuts.demo_pins
    } else {
        let (cache, identity) = storage(s, &source)?;
        if !cache.active() || !s.home.shortcuts.loaded {
            return None;
        }
        let Some(pins) = s.settings.pins.get(&identity) else {
            return Some(false);
        };
        pins
    };
    let id = if kind == Kind::Artist {
        s.home.shortcuts.artists.get(id).map_or(id, String::as_str)
    } else {
        id
    };
    Some(pins.contains(&format!("{}:{id}", Entry::tag(kind))))
}

pub(crate) fn card_pinned(s: &State, item: &HomeItem) -> Option<bool> {
    let entry = Entry::card(item)?;
    if !s.signed_in || !entry.valid() {
        return None;
    }
    pinned(s, entry.kind, &entry.id)
}

pub(crate) fn pin_card(s: &mut State, item: &HomeItem, on: bool) {
    if let Some(entry) = Entry::card(item) {
        change(s, entry, if on { Command::Pin } else { Command::Unpin });
    }
}

/// Turns to the page where this one stands now.
fn follow(s: &mut State, key: &str, tx: &mut rune::Tx) {
    let sc = &s.home.shortcuts;
    let at = sc.tiles.iter().position(|(entry, _)| entry.is(key));
    if let (Some(at), Some((rail, places))) = (at, sc.rail.get()) {
        rail.show(s, (at + 1) / places, tx);
    }
}

fn change(s: &mut State, entry: Entry, command: Command) {
    change_all(s, vec![entry], command, None);
}

/// Bring along hides whose save failed. Only this run's hides come from
/// the window, since a counted play may have removed an older one on disk.
fn save_hidden(cache: &LibraryCache, identity: &str, show: &[String], held: Vec<String>) {
    update(
        cache,
        identity,
        LibraryList::Hidden,
        |hidden: &mut Vec<String>| {
            let before = hidden.len();
            hidden.retain(|h| !show.contains(h));
            if hidden.starts_with(&held) {
                return before != hidden.len();
            }
            let keys: HashSet<_> = held.iter().collect();
            hidden.retain(|h| !keys.contains(h));
            hidden.splice(..0, held);
            hidden.truncate(200);
            true
        },
    );
}

fn hide(s: &mut State, entry: Entry, source: Arc<Source>, backing: Option<(LibraryCache, String)>) {
    let sc = &mut s.home.shortcuts;
    // The order on the page and the one for the next visit can differ.
    let take = |rows: &mut Vec<Entry>| {
        let at = rows.iter().position(|e| e.same(&entry))?;
        rows.remove(at);
        Some(at)
    };
    let shown = take(&mut sc.shown);
    let learned = take(&mut sc.learned.played);
    for hidden in [&mut sc.stored.record.hidden, &mut sc.learned.hidden] {
        hidden.retain(|key| !entry.is(key));
        hidden.insert(0, entry.key());
        hidden.truncate(200);
    }
    if let Some((cache, identity)) = backing.clone() {
        let held = sc.learned.hidden.clone();
        task::write_in_order(move || save_hidden(&cache, &identity, &[], held));
    }
    refresh(s);
    let message = messages::of_card(s, &entry.item(), tr!("Removed from Shortcuts"));
    let hid = entry.clone();
    s.tell(message.gone().undo(s.tr("Undo"), move |s| {
        if !same_login(s, &source) || crate::account::pending(s) {
            return;
        }
        let sc = &mut s.home.shortcuts;
        let mut entry = entry.clone();
        canonical(&sc.artists, &mut entry);
        let hidden = &mut sc.stored.record.hidden;
        if !hidden.iter().any(|key| entry.is(key)) {
            return;
        }
        hidden.retain(|key| !entry.is(key));
        sc.learned.hidden.retain(|key| !entry.is(key));
        for (rows, at) in [(&mut sc.shown, shown), (&mut sc.learned.played, learned)] {
            if let Some(at) = at
                && !rows.iter().any(|e| e.same(&entry))
            {
                rows.insert(at.min(rows.len()), entry.clone());
                rows.truncate(MAX_RECENT);
            }
        }
        if let Some((cache, identity)) = backing.clone() {
            let key = entry.key();
            let held = sc.learned.hidden.clone();
            task::write_in_order(move || save_hidden(&cache, &identity, &[key], held));
        }
        refresh(s);
    }));
    s.home.shortcuts.hid = Some((hid, s.messages.last()));
}

fn change_pins(pinned: &mut Vec<Entry>, keys: &[String], entries: &[Entry], command: Command) {
    let these: HashSet<_> = keys.iter().filter_map(|key| key.split_once(':')).collect();
    pinned.retain(|p| !these.contains(&(Entry::tag(p.kind), p.id.as_str())));
    if command == Command::Pin {
        pinned.extend(entries.iter().cloned());
    }
}

/// `held` is what the window has after this change. A pin whose own save failed
/// is in it, and goes to the disk with this one.
fn save_pins(
    cache: &LibraryCache,
    identity: &str,
    held: Vec<Entry>,
    keys: &[String],
    entries: &[Entry],
    command: Command,
) {
    update(cache, identity, LibraryList::Pinned, |pinned| {
        change_pins(pinned, keys, entries, command);
        let there: HashSet<_> = pinned.iter().map(Entry::key).collect();
        pinned.extend(held.into_iter().filter(|p| !there.contains(&p.key())));
        true
    });
}

/// One save for all of them. A new pin is the first one. With `to`, which can
/// have several, they stand before the one that it names, or last without a
/// name, and those that were pins already go there too.
fn change_all(
    s: &mut State,
    mut entries: Vec<Entry>,
    command: Command,
    to: Option<Option<String>>,
) {
    use Command::*;
    let source = s.source();
    entries.retain(Entry::valid);
    for entry in &mut entries {
        canonical(&s.home.shortcuts.artists, entry);
    }
    if !same_login(s, &source) || crate::account::pending(s) {
        return;
    }
    let backing = storage(s, &source);
    let mut pins = if let Some((cache, identity)) = &backing {
        if !cache.active() || !s.home.shortcuts.loaded {
            return;
        }
        s.settings.pins.get(identity).cloned().unwrap_or_default()
    } else if matches!(&*source, Source::Fixtures(_)) {
        s.home.shortcuts.demo_pins.clone()
    } else {
        return;
    };
    if command == Pin {
        let old = pins.clone();
        if let Some(before) = &to {
            let mut these = HashSet::new();
            entries.retain(|entry| these.insert(entry.key()));
            pins.retain(|pin| !these.contains(pin));
            let at = before
                .as_ref()
                .and_then(|b| pins.iter().position(|p| p == b));
            let at = at.unwrap_or(pins.len());
            pins.splice(at..at, entries.iter().map(Entry::key));
            if pins == old {
                return;
            }
        }
        let mut there: HashSet<_> = old.into_iter().collect();
        entries.retain(|entry| there.insert(entry.key()));
    }
    let keys: Vec<_> = entries.iter().map(Entry::key).collect();
    let first = entries.first().cloned();
    let index = keys
        .first()
        .and_then(|key| pins.iter().position(|p| p == key));
    match (command, index) {
        _ if to.is_some() => {}
        _ if first.is_none() => return,
        (Pin, None) => {
            pins.splice(0..0, keys.iter().cloned());
        }
        (Unpin, Some(i)) => {
            pins.remove(i);
        }
        (Earlier, Some(i)) if i > 0 => pins.swap(i, i - 1),
        (Later, Some(i)) if i + 1 < pins.len() => pins.swap(i, i + 1),
        (Hide, None) => return hide(s, entries.remove(0), source, backing),
        _ => return,
    }
    if let Some((_, identity)) = &backing {
        if !crate::preferences::save(s, Change::Pins(identity.clone(), pins)) {
            return;
        }
    } else {
        s.home.shortcuts.demo_pins = pins;
    }
    let sc = &mut s.home.shortcuts;
    if matches!(command, Pin | Unpin) {
        change_pins(&mut sc.stored.pinned, &keys, &entries, command);
    }
    if command == Pin {
        sc.stored.record.hidden.retain(|h| !keys.contains(h));
        sc.learned.hidden.retain(|h| !keys.contains(h));
    }
    if let Some((cache, identity)) = backing
        && matches!(command, Pin | Unpin)
        && first.is_some()
    {
        let (entries, held) = (entries.clone(), sc.stored.pinned.clone());
        let hidden = sc.learned.hidden.clone();
        task::write_in_order(move || {
            save_pins(&cache, &identity, held, &keys, &entries, command);
            if command == Pin {
                save_hidden(&cache, &identity, &keys, hidden);
            }
        });
    }
    refresh(s);
    if entries.len() > 1 {
        let said = trn!("{n} pinned" | "{n} pinned" % entries.len());
        let urls = entries.iter().map(|entry| entry.thumbnail.as_deref());
        s.tell(Message::line(said).done().covers(s, urls));
    } else if let Some(entry) = first.filter(|_| matches!(command, Pin | Unpin)) {
        let picture = entry.thumbnail.as_deref();
        let said = |event| Message::of(plain(&entry.title), event).done();
        let message = if command == Pin {
            said(tr!("one item" => "Pinned"))
        } else {
            said(tr!("Unpinned"))
        };
        s.tell(match entry.kind {
            Kind::Artist => message.artist(s, picture),
            _ => message.covers(s, [picture]),
        });
    }
}

/// Whether there is a record of plays that can be dropped now.
pub(crate) fn can_forget(s: &State) -> bool {
    s.signed_in && !s.home.shortcuts.loading && s.transport.catalog.accepts_write(&s.source())
}

/// Drops the plays that the order of Home came from, and what was taken off Home
/// by hand. Pins stay.
pub(crate) fn forget(s: &mut State) {
    if !can_forget(s) {
        return;
    }
    let sc = &mut s.home.shortcuts;
    sc.shown.clear();
    sc.learned = Record::default();
    sc.stored.record.played.clear();
    sc.stored.record.hidden.clear();
    if let Some((cache, identity)) = storage(s, &s.source()) {
        task::write_in_order(move || {
            for list in [LibraryList::Played, LibraryList::Hidden] {
                if let Err(e) = cache.save(&identity, list, &[(); 0]) {
                    log::warn!("forgetting Home suggestions: {}", e.kind());
                }
            }
        });
    }
    refresh(s);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(id: u8) -> Entry {
        Entry::new(Kind::Album, id.to_string(), format!("Album {id}"))
    }

    #[cfg(windows)]
    #[test]
    fn a_visit_cannot_replace_recent_when_only_reads_are_blocked() {
        use std::os::windows::fs::OpenOptionsExt;
        let home = std::path::PathBuf::from(std::env::var_os("FEATHERPLAY_HOME").unwrap());
        assert!(home.is_absolute());
        std::fs::create_dir_all(&home).unwrap();
        let dir = home.join(format!("held-recent-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let paths = featherplay_store::Paths::from_home(&dir);
        let cache = LibraryCache::new(&paths);
        let visit = |n| save_visit(&cache, "2", LibraryList::Recent, album(n));
        visit(1);
        let held = std::fs::File::options()
            .read(true)
            .share_mode(6)
            .open(paths.cache.join("library/2/recent.json"))
            .unwrap();
        visit(2);
        drop(held);
        visit(3);
        let recent = Stored::load(&cache, "2").recent;
        // The window keeps a pin whose save failed, and the next one brings it.
        let pin = |window: &mut Vec<Entry>, n| {
            let (keys, entries) = ([album(n).key()], [album(n)]);
            change_pins(window, &keys, &entries, Command::Pin);
            save_pins(&cache, "2", window.clone(), &keys, &entries, Command::Pin);
        };
        let mut window = Vec::new();
        pin(&mut window, 1);
        let held = std::fs::File::options()
            .read(true)
            .share_mode(6)
            .open(paths.cache.join("library/2/pinned.json"))
            .unwrap();
        pin(&mut window, 3);
        drop(held);
        pin(&mut window, 4);
        let mut pinned = Stored::load(&cache, "2").pinned;
        pinned.sort_by(|a, b| a.id.cmp(&b.id));
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(
            recent.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            ["3", "1"]
        );
        assert_eq!(
            pinned.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            ["1", "3", "4"]
        );
    }

    #[cfg(feature = "probe")]
    #[test]
    fn undo_restores_a_shortcut_in_place_and_in_the_saved_record() {
        use crate::browse::tests::{still, wait_for};
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("home-returning", true).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let cache = LibraryCache::new(&featherplay_store::Paths::from_home(dir.path()));
        let runtime = s.transport.runtime.clone();
        let saved = || {
            assert!(runtime.block_on(task::writes_done(std::time::Duration::from_secs(10))));
            Record::load(&cache, "2").hidden
        };
        let sc = &mut s.home.shortcuts;
        sc.shown = vec![album(1), album(2), album(3)];
        sc.learned.played = vec![album(2), album(1), album(3)];
        let source = s.source();
        hide(&mut s, album(2), source, Some((cache.clone(), "2".into())));
        assert_eq!(saved(), ["album:2"]);
        assert!(s.said().unwrap().contains("Removed from Shortcuts"));
        assert!(
            !s.home
                .shortcuts
                .tiles
                .iter()
                .any(|(e, _)| e.same(&album(2)))
        );
        let mut rt = still(s, (1280., 800.));
        wait_for(&mut rt, "Undo", |rt| rt.find("notice-undo").is_some());
        rt.click("notice-undo");
        let sc = &rt.state.home.shortcuts;
        assert!(sc.tiles[1].0.same(&album(2)));
        assert!(sc.learned.played[0].same(&album(2)));
        assert!(saved().is_empty());

        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let remove = |s: &mut State, n| {
                hide(s, album(n), s.source(), Some((cache.clone(), "2".into())));
                assert!(runtime.block_on(task::writes_done(std::time::Duration::from_secs(10))));
            };
            remove(&mut rt.state, 7);
            let held = std::fs::File::options()
                .read(true)
                .share_mode(6)
                .open(dir.path().join("cache/library/2/hidden.json"))
                .unwrap();
            remove(&mut rt.state, 8);
            drop(held);
            remove(&mut rt.state, 9);
            assert_eq!(saved(), ["album:9", "album:8", "album:7"]);
        }
    }

    #[test]
    fn pins_survive_disabling_suggestions_and_replays_restore_hidden_entries() {
        let mut shortcuts = Shortcuts::default();
        let home = &mut shortcuts.stored;
        home.pinned = serde_json::from_str(
            r#"[{"kind":"Playlist","id":"LM","title":"Likes"},{"kind":"Playlist","id":"LL","title":"Liked videos"},{"kind":"Album","id":"2","title":"Pin"}]"#
        ).unwrap();
        home.record.played = vec![album(1), album(2)];
        home.record.hidden = vec!["album:1".into()];
        home.library[1] = vec![album(1), album(3)];
        let pins = ["playlist:LM", "playlist:LL", "album:2"].map(String::from);
        shortcuts.rebuild(&pins, false);
        assert_eq!(shortcuts.tiles.len(), 1);
        assert!(shortcuts.tiles[0].1);
        assert_eq!(shortcuts.tiles[0].0.title, "Pin");
        shortcuts.rebuild(&pins, true);
        assert_eq!(shortcuts.tiles.len(), 2);
        assert_eq!(shortcuts.tiles[1].0.id, "3");
        shortcuts.stored.record.note(album(1));
        shortcuts.rebuild(&pins, true);
        assert_eq!(shortcuts.tiles.len(), 3);
        assert_eq!(shortcuts.tiles[1].0.id, "1");
    }

    proptest::proptest! {
        #[test]
        fn tiles_follow_first_occurrence_in_pin_play_and_library_order(
            pins in proptest::collection::vec(0u8..40, 0..15),
            plays in proptest::collection::vec(0u8..40, 0..50),
        ) {
            let mut shortcuts = Shortcuts::default();
            shortcuts.stored.library[1] = (0..40).map(album).collect();
            for id in &plays {
                shortcuts.stored.record.note(album(*id));
            }
            let keys = pins.iter().map(|id|format!("album:{id}")).collect::<Vec<_>>();
            shortcuts.rebuild(&keys,true);
            let mut seen = std::collections::HashSet::new();
            let expected = pins.iter().copied().chain(plays.iter().rev().copied()).chain(0..40)
                .filter(|id|seen.insert(*id)).take(MAX_TILES-1)
                .map(|id|(id.to_string(),pins.contains(&id))).collect::<Vec<_>>();
            let actual = shortcuts.tiles.into_iter().map(|(e,pin)|(e.id,pin)).collect::<Vec<_>>();
            proptest::prop_assert_eq!(actual,expected);
        }
    }

    #[cfg(feature = "probe")]
    #[test]
    fn shortcuts_turn_by_whole_pages_and_a_pin_moves_from_one_to_the_next() {
        use rune::{Mods, WheelEvent, tooling::HeadlessScopeGuard};
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("home", true).unwrap();
        s.home.shortcuts.stored.library[1] = (1..=12).map(album).collect();
        refresh(&mut s);
        let mut rt = crate::browse::tests::window(s, (1100., 760.));
        let next = format!("shelf-next-{RAIL}");
        let places = rt.state.home.shortcuts.rail.get().unwrap().1;
        assert_eq!(places, 8);
        let tile = |i: usize| format!("home-shortcut-{i}");
        let (x, y) = rt.find(&tile(0)).unwrap();
        let below = rt.find("home-card-0-0").unwrap();
        // The page that shows, all of it in its place and nothing else to be reached.
        let page = |rt: &mut rune::Runtime<State>| {
            for _ in 0..40 {
                rt.frame(1. / 60.);
            }
            let first = rt.elements().into_iter().filter(|e| e.focusable);
            let first = first.filter_map(|e| e.key?.strip_prefix("home-shortcut-")?.parse().ok());
            let all: Vec<usize> = first.collect();
            let first = all[0];
            let len = rt.state.home.shortcuts.tiles.len() + 1;
            assert_eq!(all, Vec::from_iter(first..(first + places).min(len)));
            assert_eq!(rt.find(&tile(first)).unwrap(), (x, y));
            assert_eq!(rt.find("home-card-0-0").unwrap(), below);
            first / places
        };
        rt.pointer_move(x, y);
        assert_eq!(page(&mut rt), 0);
        rt.click(&next);
        assert_eq!(page(&mut rt), 1);
        // A touchpad pulls it, and lets go between two.
        for (pull, to) in [(-9., 1), (-200., 2), (9., 2), (200., 1)] {
            rt.wheel_event(WheelEvent::new(pull, 0.).at(x, y).precise(true));
            assert_eq!(page(&mut rt), to, "{pull}");
        }
        let notch = WheelEvent::new(60., 0.).at(x, y).mods(Mods::SHIFT);
        rt.wheel_event(notch.notch(true).ticks(Some(1.)).ticks_x(Some(0.)));
        assert_eq!(page(&mut rt), 0);

        // The one that the keys pin from another page comes first, and is shown there.
        rt.click(&next);
        assert_eq!(page(&mut rt), 1);
        let name = details(&rt.state, 9).0;
        rt.update(|_, tx| tx.focus("home-shortcut-9", true));
        rt.frame(0.);
        for key in [Key::ContextMenu, Key::Escape, Key::ContextMenu] {
            rt.key(key.clone().into());
            rt.key_up(key.clone().into());
            rt.frame(0.);
            let open = rt.find("home-shortcut-actions").is_some();
            assert_eq!(open, key != Key::Escape);
        }
        assert!(rt.state.home.shortcuts.popup.is_some());
        rt.click("home-shortcut-action-Pin");
        assert_eq!(page(&mut rt), 0);
        let (first, _, pinned) = details(&rt.state, 1);
        assert_eq!((first, pinned), (name, true));

        // From the last place of a page to the first of the next, and back.
        let rest = rt.state.home.shortcuts.tiles[1..9].to_vec();
        for (entry, _) in rest.into_iter().rev() {
            change(&mut rt.state, entry, Command::Pin);
        }
        rt.frame(0.);
        let name = details(&rt.state, 7).0;
        for (at, way, to) in [(7, "Move right", 1), (8, "Move left", 0)] {
            let (x, y) = rt.find(&tile(at)).unwrap();
            rt.secondary_down(x, y);
            rt.secondary_up(x, y);
            rt.frame(0.);
            rt.click(&format!("home-shortcut-action-{way}"));
            assert_eq!(page(&mut rt), to, "{way}");
            assert_eq!(details(&rt.state, 15 - at).0, name);
        }
    }

    /// The library brings more of them than one page holds.
    #[cfg(feature = "probe")]
    #[test]
    fn the_shelves_are_where_they_were_when_home_is_opened_again() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        for width in [860., 1100., 1440.] {
            let mut s = crate::probe::start("still-home", true).unwrap();
            crate::probe::wait(&mut s, |s| Ok(crate::home::settled(s))).unwrap();
            let mut rt = crate::browse::tests::window(s, (width, 760.));
            let rest = |rt: &mut rune::Runtime<State>| {
                for _ in 0..90 {
                    rt.frame(1. / 60.);
                }
                let paged = rt.presented(&format!("home-rail-{RAIL}")).is_some();
                (paged, rt.presented("home-card-0-0").unwrap().0)
            };
            rest(&mut rt);
            rt.wheel(width - 200., 300., -120.);
            let (paged, before) = rest(&mut rt);
            assert!(!paged, "{width}");
            rt.click("library");
            for _ in 0..90 {
                rt.frame(1. / 60.);
            }
            crate::probe::wait(&mut rt.state, crate::browse::perf_ready).unwrap();
            rt.click("back");
            assert_eq!(rest(&mut rt), (true, before), "{width}");
        }
    }

    #[cfg(feature = "probe")]
    #[test]
    fn forgetting_drops_the_plays_and_what_was_taken_off_but_no_pin() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("home-returning", true).unwrap();
        s.settings.shortcut_suggestions = true;
        let sc = &mut s.home.shortcuts;
        sc.loading = false;
        sc.demo_pins = vec!["album:2".into()];
        sc.stored.library = Default::default();
        sc.stored.library[1] = vec![album(1), album(2), album(3)];
        sc.stored.record.played = vec![album(3)];
        sc.stored.record.hidden = vec!["album:1".into()];
        sc.stored.recent = vec![album(8)];
        sc.visits = vec![album(9)];
        sc.follow_recent();
        sc.shown.clear();
        refresh(&mut s);
        let tiles = |s: &State| -> Vec<_> {
            let tiles = s.home.shortcuts.tiles.iter();
            tiles.map(|(e, pin)| (e.id.clone(), *pin)).collect()
        };
        let [one, two, three] = ["1", "2", "3"].map(str::to_owned);
        assert_eq!(tiles(&s), [(two.clone(), true), (three.clone(), false)]);
        forget(&mut s);
        assert_eq!(tiles(&s), [(two, true), (one, false), (three, false)]);
        assert!(s.home.shortcuts.stored.record.played.is_empty());
        let sc = &mut s.home.shortcuts;
        assert_eq!(sc.recent[0].id, "9");
        sc.follow_recent();
        assert_eq!(sc.recent[0].id, "9");
        assert_eq!(sc.recent[1].id, "8");
    }

    #[cfg(feature = "probe")]
    #[test]
    fn sidebar_switches_lists_without_leaving_home_and_rejects_an_old_login() {
        use rune::tooling::HeadlessScopeGuard;
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("home-returning", true).unwrap();
        let albums = s
            .transport
            .catalog
            .fixtures()
            .unwrap()
            .library_albums()
            .unwrap()
            .into_iter()
            .map(HomeItem::Album)
            .collect::<Vec<_>>();
        library(&mut s.home, &albums, LibraryList::Albums);
        let source = s.source();
        s.settings.shortcuts = false;
        let mut rt = crate::browse::tests::window(s, (1280., 800.));
        assert!(rt.find("sidebar-create").is_some());
        rt.click("sidebar-artists");
        assert!(sidebar_kind(&rt.state) == Kind::Artist);
        assert!(rt.find("sidebar-create").is_none());
        rt.click("sidebar-albums");
        assert_eq!(rt.state.page, Page::Home);
        assert!(sidebar_kind(&rt.state) == Kind::Album);
        let first = sidebar_key(&rt.state, Kind::Album as usize, 0);
        rt.click(&first);
        assert_eq!(rt.state.page, Page::List);
        rt.state.transport.catalog.set(Source::Unreachable);
        assert!(!same_login(&rt.state, &source));
    }

    /// What was chosen is there again after a restart, a page, the rail and the
    /// drawer, and is what the first frame shows.
    #[cfg(feature = "probe")]
    #[test]
    fn the_chosen_list_of_the_sidebar_stays() {
        use rune::tooling::HeadlessScopeGuard;
        let _scope = HeadlessScopeGuard::enter();
        let start = || crate::probe::start("home-returning", true).unwrap();
        let app = crate::browse::tests::still;
        let wide = (1280., 800.);
        let mut rt = app(start(), wide);
        let list = |rt: &rune::Runtime<State>| {
            let all = (0..=SHORT).map(|i| format!("sidebar-list-{i}"));
            all.filter(|key| rt.find(key).is_some()).collect::<Vec<_>>()
        };
        assert_eq!(list(&rt), ["sidebar-list-0"]);
        for reduced in [false, true] {
            rt.set_system_reduced_motion(reduced);
            rt.update(|_, tx| tx.focus("sidebar-lists", true));
            rt.frame(0.1);
            for folded in [true, false] {
                crate::browse::tests::type_key(&mut rt, Key::Command('b'), rune::Mods::CMD);
                rt.settle_all();
                assert_eq!(rt.state.settings.sidebar_collapsed, folded);
                assert_eq!(rt.presented_focus_key(), Some("sidebar-lists"));
            }
        }
        rt.click("sidebar-albums");
        rt.frame(0.1);
        assert_eq!(list(&rt), ["sidebar-list-1"]);
        rt.click("sidebar-lists");
        rt.frame(0.1);
        assert_eq!(list(&rt), ["sidebar-list-3"]);
        rt.update(|s, _| s.navigate(Page::Library));
        rt.frame(0.1);
        assert_eq!(list(&rt), ["sidebar-list-3"]);
        for _ in 0..2 {
            rt.click("sidebar");
            rt.frame(0.5);
            rt.frame(0.1);
            assert_eq!(list(&rt), ["sidebar-list-3"]);
        }

        let mut s = start();
        s.settings = rt.state.settings.clone();
        let mut rt = app(s, wide);
        assert_eq!(list(&rt), ["sidebar-list-3"]);
        rt.click("sidebar-lists");
        rt.frame(0.1);
        assert_eq!(list(&rt), ["sidebar-list-1"]);

        let mut s = start();
        s.settings = rt.state.settings.clone();
        let mut rt = app(s, (480., 800.));
        for _ in 0..2 {
            rt.click("sidebar");
            rt.frame(0.5);
            rt.frame(0.1);
            assert!(rt.find("sidebar-albums").is_some());
            rt.update(|s, _| crate::shell::close_sidebar(s));
            rt.frame(0.5);
            rt.frame(0.1);
        }
    }

    #[cfg(feature = "probe")]
    #[test]
    fn the_sidebar_reveals_a_hidden_pin_before_acting() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        for (count, wide) in [(12, 720.), (40, 720.), (41, 720.), (12, 1100.), (41, 1100.)] {
            let mut s = crate::probe::start("home-returning", true).unwrap();
            s.settings.sidebar_short = true;
            change_all(&mut s, (1..=count).map(album).collect(), Command::Pin, None);
            let mut rt = crate::browse::tests::still(s, (wide, 552.));
            if wide < 1000. {
                rt.click("sidebar");
            }
            rt.frame(0.5);
            rt.settle_all();
            let first = sidebar_key(&rt.state, SHORT, 0);
            rt.update(|_, tx| tx.focus(&first, true));
            rt.frame(0.);
            let (x, y) = rt.find(&first).unwrap();
            let second = sidebar_key(&rt.state, SHORT, 1);
            rt.update(|_, tx| tx.focus(&second, true));
            rt.frame(0.);
            rt.wheel(x, y, -1500.);
            rt.frame(0.);
            rt.settle_all();
            assert!(rt.presented(&second).is_none_or(|(r, _)| r[1] < 56.));
            crate::browse::tests::type_key(&mut rt, Key::Up, rune::Mods::ALT);
            rt.settle_all();
            assert_eq!(sidebar_key(&rt.state, SHORT, 1), second);
            assert_eq!(rt.presented_focus_key(), Some(second.as_str()));
            rt.update(|_, tx| tx.focus(&first, true));
            rt.frame(0.);
            rt.settle_all();
            for (key, mods) in [
                (Key::Down, rune::Mods::ALT),
                (Key::ContextMenu, rune::Mods::NONE),
                (Key::Function(10), rune::Mods::SHIFT),
            ] {
                rt.wheel(x, y, -1500.);
                rt.frame(0.);
                rt.settle_all();
                assert!(rt.presented(&first).is_none_or(|(r, _)| r[1] < 0.));
                crate::browse::tests::type_key(&mut rt, key, mods);
                rt.settle_all();
                assert_eq!(sidebar_key(&rt.state, SHORT, 0), first);
                assert!(rt.state.home.shortcuts.sidebar_menu.is_none());
                assert_eq!(rt.presented_focus_key(), Some(first.as_str()));
            }
            rt.wheel(x, y, -1500.);
            rt.frame(0.);
            rt.settle_all();
            assert!(rt.presented(&first).is_none_or(|(r, _)| r[1] < 0.));
            crate::probe::press(&mut rt, Key::Enter);
            rt.settle_all();
            assert_eq!(rt.state.page, Page::Home);
            assert_eq!(rt.presented_focus_key(), Some(first.as_str()));
            assert!(rt.presented(&first).is_some());
            crate::probe::press(&mut rt, Key::Enter);
            assert_eq!(rt.state.page, Page::List);
        }
    }

    #[cfg(feature = "probe")]
    #[test]
    fn a_short_window_keeps_recent_visits_below_the_pins() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("home", true).unwrap();
        s.settings.sidebar_short = true;
        s.home.shortcuts.visits = vec![album(7)];
        change(&mut s, album(1), Command::Pin);
        visit(&mut s);
        let recent = sidebar_key(&s, SHORT, 1);
        assert!(!recent.is_empty());
        let rt = crate::browse::tests::still(s, (1100., 600.));
        assert!(rt.find("sidebar-pages").is_some());
        assert!(rt.find(&recent).is_some(), "Recent is empty");
    }

    #[cfg(feature = "probe")]
    #[test]
    fn what_was_opened_or_played_follows_the_pins_and_never_moves_under_the_pointer() {
        let mut s = crate::probe::start("home-returning", true).unwrap();
        let track = s.transport.catalog.fixtures().unwrap().radio().unwrap();
        s.settings.shortcut_suggestions = false;
        s.settings.sidebar_short = true;
        let dir = tempfile::tempdir().unwrap();
        let cache = LibraryCache::new(&featherplay_store::Paths::from_home(dir.path()));
        cache.save("2", LibraryList::Played, &[album(7)]).unwrap();
        cache.save("2", LibraryList::Recent, &[album(6)]).unwrap();
        s.home.shortcuts.stored = Stored::load(&cache, "2");
        change(&mut s, album(1), Command::Pin);
        visit(&mut s);
        let ids = |s: &State| {
            let sc = &s.home.shortcuts;
            let rows = 0..sc.sidebar_rows[SHORT].len();
            rows.map(|i| sc.sidebar_entry(SHORT, i).unwrap().0.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&s), ["1", "6", "7"]);
        browse::open_place(&mut s, album(3).place());
        crate::probe::wait(&mut s, browse::perf_ready).unwrap();
        assert_eq!(ids(&s), ["1", "6", "7"], "the list moved under the pointer");
        s.navigate(Page::Home);
        assert_eq!(ids(&s), ["1", "3", "6", "7"]);
        assert!(
            s.home
                .shortcuts
                .tiles
                .iter()
                .all(|(e, _)| e.id != "3" && e.id != "6")
        );
        s.settings.shortcut_suggestions = true;
        save_visit(
            &cache,
            "2",
            LibraryList::Recent,
            s.home.shortcuts.visits[0].clone(),
        );
        let again = Stored::load(&cache, "2");
        assert_eq!(again.recent[0].id, "3");
        assert_eq!(again.record.played[0].id, "7");
        assert!(Stored::load(&cache, "0").recent.is_empty());
        let place = album(4).place();
        queue_started(&mut s.home, Some(place.clone()));
        played(&mut s, place, "Album 4".into(), &track[0]);
        assert_eq!(
            ids(&s),
            ["1", "3", "6", "7"],
            "the list moved under the pointer"
        );
        visit(&mut s);
        assert_eq!(ids(&s), ["1", "4", "3", "6", "7"]);
        // All of a kind takes it in once that is asked for.
        sidebar::choose(&mut s, false, Kind::Album);
        let place = album(5).place();
        queue_started(&mut s.home, Some(place.clone()));
        played(&mut s, place, "Album 5".into(), &track[0]);
        visit(&mut s);
        assert_eq!(
            ids(&s),
            ["1", "4", "3", "6", "7"],
            "the list moved under the pointer"
        );
        sidebar::choose(&mut s, false, Kind::Album);
        assert_eq!(ids(&s), ["1", "5", "4", "3", "6", "7"]);
        s.settings.shortcut_suggestions = false;
        visit(&mut s);
        assert_eq!(ids(&s), ["1", "5", "4", "3", "6", "7"]);
        let fixtures = s.transport.catalog.fixtures().unwrap();
        let album = fixtures.library_albums().unwrap().remove(0);
        let playlist = fixtures.library_playlists().unwrap().remove(0);
        for place in [Place::Album(album.id), Place::Playlist(playlist.id)] {
            crate::quick::play_place(&mut s, place.clone(), false);
            crate::probe::wait(&mut s, |s| Ok(!crate::quick::fetches(s))).unwrap();
            assert_eq!(s.home.shortcuts.visits[0].place(), place);
        }
    }

    #[cfg(feature = "probe")]
    #[test]
    fn an_artist_played_without_a_picture_gets_it_once_it_is_read() {
        let mut s = crate::probe::start("recorded-home", true).unwrap();
        let artist = s.transport.catalog.fixtures().unwrap().artist().unwrap();
        let (page, channel) = (artist.summary.id, artist.channel.unwrap());
        let bare = |id: &ArtistId| Entry::new(Kind::Artist, &id.0, "Artist");
        s.home.shortcuts.artists = HashMap::from([(channel.0.clone(), page.0.clone())]);
        s.home.shortcuts.stored.record.played = vec![bare(&page), bare(&ArtistId("b".into()))];
        refresh(&mut s);
        let seen = |s: &State, id: &str| {
            let (e, _) = s.home.shortcuts.tiles.iter().find(|(e, _)| e.id == id)?;
            e.thumbnail.clone()
        };
        assert_eq!(seen(&s, &page.0), None);
        assert!(artist_pictured(&mut s, &channel, "photo"));
        assert_eq!(seen(&s, &page.0).as_deref(), Some("photo"));
        assert_eq!(seen(&s, "b"), None, "somebody else's picture");
        assert!(!artist_pictured(&mut s, &page, "other"));
        assert_eq!(seen(&s, &page.0).as_deref(), Some("photo"));
        // Played again, it keeps the picture.
        let track = s.transport.catalog.fixtures().unwrap().radio().unwrap()[0].clone();
        let place = Place::Artist(page.clone());
        queue_started(&mut s.home, Some(place.clone()));
        played(&mut s, place, "Artist".into(), &track);
        let entry = &s.home.shortcuts.learned.played[0];
        assert_eq!(
            (entry.id.as_str(), entry.thumbnail.as_deref()),
            (page.0.as_str(), Some("photo"))
        );
        // Started from elsewhere, their page brings it.
        s.home.shortcuts = Shortcuts::default();
        let place = Place::Artist(page);
        crate::quick::play_place(&mut s, place.clone(), false);
        crate::probe::wait(&mut s, |s| Ok(!crate::quick::fetches(s))).unwrap();
        let seen = &s.home.shortcuts.visits[0];
        assert!(seen.place() == place && seen.thumbnail.is_some());
    }

    #[cfg(feature = "probe")]
    #[test]
    fn older_artist_pins_follow_the_page_from_either_id() {
        let mut s = crate::probe::start("recorded-home", true).unwrap();
        let artist = s.transport.catalog.fixtures().unwrap().artist().unwrap();
        let mut old = artist.summary.clone();
        old.id = artist.channel.unwrap();
        let page = HomeItem::Artist(artist.summary);
        let channel = HomeItem::Artist(old);
        let entry = Entry::card(&channel).unwrap();
        s.home.shortcuts.stored.record.played = vec![entry.clone(), Entry::card(&page).unwrap()];
        let page_key = Entry::card(&page).unwrap().key();
        pin_card(&mut s, &channel, true);
        s.home.shortcuts.stored.record.hidden = vec![entry.key(), page_key.clone()];
        s.open_item(page.clone());
        crate::probe::wait(&mut s, browse::perf_ready).unwrap();
        assert_eq!(card_pinned(&s, &page), Some(true));
        pin_card(&mut s, &page, true);
        s.navigate(Page::Home);
        let sc = &s.home.shortcuts;
        assert_eq!(sc.demo_pins, std::slice::from_ref(&page_key));
        assert_eq!(sc.stored.record.hidden, [page_key]);
        assert_eq!(
            sc.stored.pinned[0].place(),
            Entry::card(&page).unwrap().place()
        );
        assert_eq!(sc.stored.record.played.len(), 1);
        assert!(sc.tiles.iter().all(|(e, _)| !e.same(&entry)));
        let dir = tempfile::tempdir().unwrap();
        let cache = LibraryCache::new(&featherplay_store::Paths::from_home(dir.path()));
        cache.save("2", LibraryList::Pinned, &[entry]).unwrap();
        save_artist_page(&cache, "2", &sc.artists);
        assert!(artist_pages(&cache, "0").is_empty());
        let pins = sc.demo_pins.clone();
        let mut s = crate::probe::start("recorded-home", true).unwrap();
        s.home.shortcuts.demo_pins = pins;
        s.home.shortcuts.stored = Stored::load(&cache, "2");
        assert!(reconcile(&mut s, None, &artist_pages(&cache, "2")));
        for item in [&channel, &page] {
            library(
                &mut s.home,
                std::slice::from_ref(item),
                LibraryList::Artists,
            );
            refresh(&mut s);
            assert_eq!(
                s.home.shortcuts.sidebar_rows[Kind::Artist as usize].len(),
                1
            );
            assert_eq!(card_pinned(&s, item), Some(true));
            pin_card(&mut s, item, true);
            assert_eq!(s.home.shortcuts.demo_pins.len(), 1);
        }
        for item in [&channel, &page] {
            pin_card(&mut s, item, false);
            assert_eq!(card_pinned(&s, &page), Some(false));
            pin_card(&mut s, &channel, true);
        }
    }

    /// Home has room for some of them. The sidebar shows them all, the new ones
    /// first and in the order they were in.
    #[cfg(feature = "probe")]
    #[test]
    fn many_cards_are_pinned_at_once_and_all_show() {
        use rune::tooling::HeadlessScopeGuard;
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("home-returning", true).unwrap();
        let mut last = album(100);
        last.title = "Zebra".into();
        change(&mut s, last, Command::Pin);
        let artist = |i: usize| {
            HomeItem::Artist(ArtistSummary {
                id: ArtistId(format!("artist-{i}")),
                name: format!("Artist {i}"),
                thumbnail: None,
            })
        };
        let cards: Vec<_> = (0..60).map(artist).collect();
        let first = s.home.shortcuts.pins[0].key();
        drops::pin_before(&mut s, &cards.iter().collect::<Vec<_>>(), Some(&first));
        assert_eq!(s.said().unwrap(), "60 pinned");
        let sc = &s.home.shortcuts;
        assert_eq!(
            (sc.sidebar_pins[SHORT], sc.tiles.len()),
            (61, MAX_TILES - 1)
        );
        let ids: Vec<_> = sc.pins.iter().map(|e| e.id.as_str()).collect();
        assert_eq!((ids[0], ids[59], ids[60]), ("artist-0", "artist-59", "100"));
        s.settings.sidebar_short = true;
        let mut rt = crate::browse::tests::window(s, (1280., 800.));
        let rows = rt.elements().into_iter();
        let short = |key: &str| key.starts_with("sidebar-row-3-");
        let rows = rows.filter(|e| e.key.as_deref().is_some_and(short)).count();
        assert!((5..60).contains(&rows), "{rows} were built");
        let last = sidebar_key(&rt.state, SHORT, 60);
        assert!(rt.find(&last).is_none());
        rt.update(|s, tx| tx.focus(sidebar_key(s, SHORT, 0), true));
        rt.frame(0.1);
        crate::browse::tests::type_key(&mut rt, Key::Text("z".into()), rune::Mods::NONE);
        rt.settle_all();
        assert_eq!(rt.presented_focus_key(), Some(last.as_str()));

        for height in [600., 900.] {
            let mut s = crate::probe::start("home-returning", true).unwrap();
            s.settings.sidebar_short = true;
            change_all(&mut s, (1..=40).map(album).collect(), Command::Pin, None);
            let key = sidebar_key(&s, SHORT, 0);
            let mut rt = crate::browse::tests::still(s, (1280., height));
            rt.update(|_, tx| tx.focus(&key, true));
            rt.frame(0.1);
            assert_eq!(rt.presented_focus_key(), Some(key.as_str()));
            for command in [Command::Pin, Command::Unpin] {
                rt.update(|s, _| change(s, album(41), command));
                rt.frame(0.1);
                assert_eq!(rt.presented_focus_key(), Some(key.as_str()));
            }
        }
    }

    #[cfg(feature = "probe")]
    #[test]
    fn partial_web_lists_keep_the_finished_music_destinations_for_this_login() {
        let mut s = crate::probe::start("home-returning", true).unwrap();
        crate::home::reset(&mut s);
        let id = PlaylistId("PLAfternoon123".into());
        let HomeItem::Playlist(mut card) = Entry::new(Kind::Playlist, &id.0, "Afternoon").item()
        else {
            unreachable!()
        };
        card.owned = true;
        s.home
            .playlist_cards(&[HomeItem::Playlist(card)], true, Some(Instant::now()));
        s.home.web_received();
        s.home.playlist_cards(&[], false, Some(Instant::now()));
        let destinations = s.home.destinations().unwrap();
        assert!(destinations.complete && s.home.own_playlists(5, false).1);
        assert_eq!(destinations.rows[0].id, id);
        playlist_changed(&mut s, &id, None);
        let empty = s.home.destinations().unwrap();
        assert!(empty.rows.is_empty() && empty.complete);
        assert!(s.home.sidebar_playlist(&id.0).is_none());
        crate::home::reset(&mut s);
        s.home.playlist_cards(&[], false, Some(Instant::now()));
        assert!(s.home.destinations().is_none());
        assert!(!s.home.own_playlists(5, false).1);
    }

    #[cfg(feature = "probe")]
    #[test]
    fn playlist_change_removes_empty_shelves_from_home_and_disk() {
        let mut s = crate::probe::start("playlist", true).unwrap();
        let list = browse::playlist(&s).unwrap().summary.clone();
        let asked = std::time::Instant::now();
        let mut shelves = vec![featherplay_ytm::HomeShelf {
            title: "Listen again".into(),
            strapline: None,
            items: vec![HomeItem::Playlist(list.clone())],
        }];
        s.home.feed.shelves = shelves.clone();
        s.home.pending = Some(s.home.feed.clone());
        let dir = tempfile::tempdir().unwrap();
        let cache = LibraryCache::new(&featherplay_store::Paths::from_home(dir.path()));
        let feed = serde_json::json!({"saved": 1, "shelves": shelves});
        cache.save("2", LibraryList::Home, &feed).unwrap();
        let id = bare_playlist_id(&list.id.0);
        s.browse.renamed(&list.id, &list.title, "Changed");
        playlist_changed(&mut s, &list.id, Some("Changed"));
        sidebar::save_playlist(&cache, "2", id, Some("Changed"));
        let renamed: serde_json::Value = cache.load("2", LibraryList::Home).unwrap();
        assert_eq!(renamed["saved"], 1);
        let rows: Vec<featherplay_ytm::HomeShelf> =
            serde_json::from_value(renamed["shelves"].clone()).unwrap();
        assert_eq!(rows, s.home.feed.shelves);
        assert!(matches!(&rows[0].items[0], HomeItem::Playlist(p) if p.title == "Changed"));
        s.browse.saves.edit(&list.id.0, None);
        playlist_changed(&mut s, &list.id, None);
        s.browse.saves.shelves(&mut shelves, asked);
        sidebar::save_playlist(&cache, "2", id, None);
        let saved: Option<serde_json::Value> = cache.load("2", LibraryList::Home);
        assert_eq!(
            [
                s.home.feed.shelves.len(),
                s.home.pending.as_ref().unwrap().shelves.len(),
                shelves.len(),
                saved.map_or(0, |f| f["shelves"].as_array().unwrap().len()),
            ],
            [0; 4]
        );
    }

    #[cfg(feature = "probe")]
    #[test]
    fn a_deleted_playlist_is_not_learned_again_from_the_queue() {
        let mut s = crate::probe::start("playlist", true).unwrap();
        let p = browse::playlist(&s).unwrap();
        let id = p.summary.id.clone();
        let place = Place::Playlist(id.clone());
        let track = p.tracks[0].clone();
        queue_started(&mut s.home, Some(place.clone()));
        s.settings.shortcut_suggestions = true;
        played(&mut s, place.clone(), "Old".into(), &track);
        assert_eq!(s.home.shortcuts.learned.played.len(), 1);
        let bare = bare_playlist_id(&id.0);
        let long = PlaylistId(format!("VL{bare}"));
        let dir = tempfile::tempdir().unwrap();
        let cache = LibraryCache::new(&featherplay_store::Paths::from_home(dir.path()));
        for list in [
            LibraryList::Played,
            LibraryList::Pinned,
            LibraryList::Recent,
            LibraryList::Filled,
        ] {
            cache
                .save("2", list, &s.home.shortcuts.learned.played)
                .unwrap();
        }
        cache
            .save(
                "2",
                LibraryList::Playlists,
                &[browse::playlist(&s).unwrap().summary.clone()],
            )
            .unwrap();
        s.browse.saves.edit(&long.0, None);
        playlist_changed(&mut s, &long, None);
        played(&mut s, place, "Old".into(), &track);
        assert!(s.home.shortcuts.learned.played.is_empty());
        sidebar::save_playlist(&cache, "2", bare, None);
        let after = Stored::load(&cache, "2");
        assert!(after.record.played.is_empty() && after.recent.is_empty());
        assert!(after.pinned.is_empty() && after.filled.is_empty());
        assert!(after.library[Kind::Playlist as usize].is_empty());
    }

    #[cfg(feature = "probe")]
    #[test]
    fn counted_plays_wait_for_home_and_a_new_identity_ignores_the_previous_queue() {
        use rune::tooling::HeadlessScopeGuard;
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("home", true).unwrap();
        let fixtures = s.transport.catalog.fixtures().unwrap();
        let track = fixtures.radio().unwrap().remove(0);
        let place = album(4).place();
        queue_started(&mut s.home, Some(place.clone()));
        s.settings.shortcut_suggestions = false;
        played(&mut s, place.clone(), "Off".into(), &track);
        assert!(s.home.shortcuts.learned.played.is_empty());
        s.settings.shortcut_suggestions = true;
        played(&mut s, place.clone(), "Played".into(), &track);
        let shown = |s: &State| {
            let mut tiles = s.home.shortcuts.tiles.iter();
            tiles.any(|(e, _)| e.place() == place)
        };
        assert!(!shown(&s));
        visit(&mut s);
        assert_eq!(s.home.shortcuts.tiles[0].0.title, "Played");
        crate::home::reset(&mut s);
        played(&mut s, place.clone(), "Past account".into(), &track);
        visit(&mut s);
        assert!(!shown(&s));
        s.settings.shortcuts = false;
        assert!(row_view(&s, 900., false).is_none());
        s.settings.shortcuts = true;
        let mut rt = crate::browse::tests::window(s, (1280., 800.));
        rt.click("home-shortcut-0");
        assert!(browse::showing_liked(&rt.state));
    }
}
