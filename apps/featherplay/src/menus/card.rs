//! An open card outlives the virtual row that supplied it.
use std::sync::Arc;

use featherplay_controller::{
    catalog::{Catalog, Source},
    controller::{Gap, PlayingFrom, QueueAction},
    link::Link,
    place::Place,
};
use featherplay_core::model::{ArtistId, ArtistRef, Track};
use featherplay_core::{text::plain, tr, trn};
use featherplay_ytm::{
    ApiError, HomeItem,
    convert::{account_playlist, bare_playlist_id},
};
use rune::Tx;

use super::popup;
use crate::messages::{self, Message};
use crate::ui::parts::Glyph;
use crate::ui::parts::pop::Entry as _;
use crate::{State, account, browse, home, playlists, quick, ui::Icon};

pub(super) struct Card {
    pub(super) item: HomeItem,
    source: Arc<Source>,
}

// Browse wraps the same login in a fresh Arc for each visit. The catalog
// checks the underlying identity shared by that visit and the window.
fn current(s: &State, source: &Source) -> bool {
    !account::pending(s) && super::current(s, source)
}

pub(crate) fn open_card(s: &mut State, item: HomeItem, source: Arc<Source>) {
    if !current(s, &source) {
        return;
    }
    if let HomeItem::Track(track) = item {
        s.open_track_menu(track, source);
        return;
    }
    if !has_actions(s, &item) {
        return;
    }
    super::close(s);
    s.wheel.stop();
    s.menus.pop.restart(s.wheel.reduced.get());
    if let HomeItem::Playlist(p) = &item
        && p.web_only
        && s.library() == crate::Page::Library
    {
        s.menus.owner = browse::OwnerCheck::start(s, &p.id);
    }
    s.menus.open.card = Some(Arc::new(Card { item, source }));
}

pub(super) fn dismiss_if_empty(s: &mut State) {
    if s.menus
        .open
        .card
        .as_ref()
        .is_some_and(|card| !has_actions(s, &card.item))
    {
        super::close(s);
    }
}

fn has_actions(s: &State, item: &HomeItem) -> bool {
    // Following leaves only links and pins. Liked songs has neither,
    // and a private episode list cannot be shared.
    !s.following()
        || !matches!(item, HomeItem::Playlist(p) if account_playlist(&p.id.0))
        || home::card_pinned(s, item).is_some()
}

fn liked(item: &HomeItem) -> bool {
    matches!(item, HomeItem::Playlist(p) if bare_playlist_id(&p.id.0) == "LM")
}

const COPY: &str = "card-copy-all";

/// Following leaves only links and pins.
fn copied(s: &State, item: &HomeItem) -> bool {
    let list = matches!(item, HomeItem::Playlist(p) if playlists::copy::offered(&p.id));
    list && !s.following()
}

enum Pick {
    Play,
    Shuffle,
    Radio,
    Next,
    Enqueue,
    Artist(ArtistId),
    Pin(bool),
    Folder,
    /// To a new playlist.
    CopyAll,
    Copy,
    Block(bool),
    Remove,
}

fn artist_ref(a: &featherplay_ytm::ArtistSummary) -> ArtistRef {
    ArtistRef {
        id: Some(a.id.clone()),
        name: a.name.clone(),
    }
}

pub(super) fn panel(s: &State, width: f32, card: &Arc<Card>) -> Option<popup::Panel> {
    if !current(s, &card.source) {
        return None;
    }
    let item = &card.item;
    let label = s.tr(match item {
        HomeItem::Album(_) => "Album menu",
        HomeItem::Artist(_) => "Artist menu",
        HomeItem::Playlist(_) => "Playlist menu",
        HomeItem::Track(_) => return None,
    });
    let action = |key: &str, name: &'static str, icon, pick| {
        let card = card.clone();
        Some(popup::action(s, key, &s.tr(name), icon).on_entry(
            move |s: &mut State, tx: &mut Tx| {
                if s.menus
                    .open
                    .card
                    .as_ref()
                    .is_some_and(|open| Arc::ptr_eq(&card, open))
                {
                    super::close(s);
                    if current(s, &card.source) {
                        apply(s, tx, &card, &pick);
                    }
                }
            },
        ))
    };
    let liked = liked(item);
    let mut items = Vec::new();
    if !s.following() {
        items.push(action("card-play", "Play", Icon::Play, Pick::Play));
        items.push(action(
            "card-shuffle",
            "Shuffle",
            Icon::Shuffle,
            Pick::Shuffle,
        ));
        if matches!(item, HomeItem::Artist(_)) {
            items.push(action(
                "card-radio",
                "Start radio",
                Icon::Radio,
                Pick::Radio,
            ));
        }
        if !liked {
            items.push(action("card-next", "Play next", Icon::PlayNext, Pick::Next));
            items.push(action(
                "card-enqueue",
                "Add to queue",
                Icon::Enqueue,
                Pick::Enqueue,
            ));
        }
    }
    if !liked {
        if !items.is_empty() {
            items.push(None);
        }
        if let HomeItem::Album(a) = item
            && let Some(id) =
                crate::controls::first_artist_page(&a.artists).map(|id| ArtistId(id.into()))
            && !browse::at_place(s, &Place::Artist(id.clone()))
        {
            items.push(action(
                "card-artist",
                "Go to artist",
                Icon::Person,
                Pick::Artist(id),
            ));
        }
        if copied(s, item) {
            let name = /* tr */ "Copy to a new playlist…";
            items.push(action(COPY, name, Icon::Copy, Pick::CopyAll));
        }
        if let HomeItem::Playlist(p) = item
            && s.library() == crate::Page::Library
            && crate::folders::offered(s, &p.id.0)
            && s.browse.can_file(&p.id.0)
        {
            items.push(action(
                "card-folder",
                crate::folders::move_label(s, &p.id.0),
                Icon::Folder,
                Pick::Folder,
            ));
        }
        if let Some(pinned) = home::card_pinned(s, item) {
            let name = if pinned { "Unpin" } else { "Pin" };
            items.push(action("card-pin", name, Icon::Pin, Pick::Pin(!pinned)));
        }
        if !matches!(item, HomeItem::Playlist(p) if account_playlist(&p.id.0)) {
            items.push(action("menu-copy", "Copy link", Icon::Link, Pick::Copy));
        }
        if let HomeItem::Artist(a) = item {
            let blocked = s.filters.blocks(&artist_ref(a));
            let name = if blocked {
                "Unblock artist"
            } else {
                "Block artist"
            };
            items.push(action(
                "card-block",
                name,
                Icon::Block,
                Pick::Block(!blocked),
            ));
        }
    }
    if liked && copied(s, item) {
        items.push(None);
        let name = /* tr */ "Copy to a new playlist…";
        items.push(action(COPY, name, Icon::Copy, Pick::CopyAll));
    }
    if browse::offers_removal(s, item) {
        let name = if matches!(item, HomeItem::Artist(_)) {
            "Unsubscribe"
        } else {
            "Remove from library"
        };
        let entry = action("card-remove", name, Icon::Remove, Pick::Remove);
        items.push(match browse::waits(s, item) {
            Some(why) => entry.map(|el| {
                el.aria_disabled(true)
                    .help(why.as_str())
                    .description(why)
                    .opacity(0.5)
            }),
            None => entry,
        });
    }
    if items.is_empty() {
        return None;
    }
    let (name, subtitle) = home::captions(item);
    let cover = if liked {
        home::liked_art(s, 40.).radius(8.)
    } else {
        home::artwork(s, item, 40., Some(8.))
    };
    let heading = popup::heading(s, cover, &name, &subtitle);
    Some(popup::panel(
        s,
        width,
        288.,
        &label,
        heading,
        items,
        Vec::new(),
    ))
}

fn apply(s: &mut State, tx: &mut Tx, card: &Card, pick: &Pick) {
    match pick {
        Pick::Play | Pick::Shuffle => {
            let page = match &card.item {
                HomeItem::Album(a) => Place::Album(a.id.clone()),
                HomeItem::Artist(a) => Place::Artist(a.id.clone()),
                HomeItem::Playlist(p) => Place::Playlist(p.id.clone()),
                HomeItem::Track(_) => return,
            };
            quick::play_place(s, page, matches!(pick, Pick::Shuffle));
        }
        Pick::Next | Pick::Enqueue | Pick::Radio => {
            if s.following() {
                crate::rooms::blocked_pick(s);
            } else {
                queue(s, card, pick);
            }
        }
        Pick::Artist(id) => browse::open_place(s, Place::Artist(id.clone())),
        Pick::Pin(on) => home::pin_card(s, &card.item, *on),
        Pick::Folder => {
            if let HomeItem::Playlist(p) = &card.item
                && s.browse.can_file(&p.id.0)
            {
                let at = match &s.menus.last.anchor {
                    Some(super::Anchor::Point(at)) => Some(*at),
                    _ => None,
                };
                crate::folders::move_menu(
                    s,
                    crate::folders::Place::Library,
                    &p.id.0,
                    format!("card-{}", p.id.0),
                    at,
                );
            }
        }
        Pick::Copy => {
            let link = match &card.item {
                HomeItem::Album(a) => Link::Album(a.id.clone()),
                HomeItem::Artist(a) => Link::Artist(a.id.clone()),
                HomeItem::Playlist(p) => Link::Playlist(p.id.clone()),
                HomeItem::Track(_) => return,
            };
            super::copy_link(s, tx, &link);
        }
        Pick::CopyAll => {
            if let HomeItem::Playlist(p) = &card.item {
                let from = (super::opener_of_last(s), false);
                playlists::copy::ask(s, tx, card.source.clone(), p.clone(), from);
            }
        }
        Pick::Remove => browse::remove(s, vec![card.item.clone()], tx),
        Pick::Block(on) => {
            if let HomeItem::Artist(a) = &card.item {
                super::block_artist(s, artist_ref(a), *on);
            }
        }
    }
}

pub(crate) fn artist_radio(s: &mut State, seed: Option<Track>, source: Arc<Source>) {
    if let Some(track) = seed {
        s.play_radio(&track, source);
    } else {
        s.notice(s.tr("Couldn't load the artist."));
    }
}

/// What is done with the songs of several cards.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Many {
    Play,
    Next,
    Enqueue,
    /// Into Up next, where they were let go.
    Into(Option<Gap>),
    Add,
}

/// As many songs as several cards bring at once.
const MOST: usize = 400;

async fn songs(src: &Source, catalog: &Catalog, item: &HomeItem) -> Result<Vec<Track>, ApiError> {
    Ok(match item {
        HomeItem::Album(a) => src.album(&a.id).await?.tracks,
        HomeItem::Artist(a) => src.artist(&a.id).await?.top_songs,
        HomeItem::Playlist(p) => {
            let mut p = src.playlist_card(p).await?;
            catalog.drop_removed(&p.summary.id, &mut p.tracks, &mut p.entries, &mut p.added);
            p.tracks
        }
        HomeItem::Track(t) => vec![t.clone()],
    })
}

/// Of several cards, how many gave no songs.
fn unread(n: usize) -> String {
    trn!("{n} couldn't be loaded" | "{n} couldn't be loaded" % n)
}

/// The songs of some cards, and what is missing of them.
pub(crate) struct Gathered {
    pub tracks: Vec<Track>,
    /// There were more than go in at once.
    cut: bool,
    /// So many of the cards gave none.
    missed: usize,
}

impl Gathered {
    pub(crate) fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        if self.cut {
            notes.push(tr!("Only the first {} songs", MOST));
        }
        if self.missed > 0 {
            notes.push(unread(self.missed));
        }
        notes
    }
}

/// Reads the cards one after another, in their order, until there are enough
/// songs. Fails when nothing came of it.
async fn read<F: Future<Output = Result<Vec<Track>, ApiError>>>(
    items: Vec<HomeItem>,
    into: bool,
    songs: impl Fn(HomeItem) -> F,
) -> Result<Gathered, ApiError> {
    let most = if into && items.len() == 1 {
        usize::MAX
    } else {
        MOST
    };
    let mut tracks = Vec::new();
    let mut left = items.len();
    let mut failed = None;
    let mut missed = 0;
    for item in items {
        if tracks.len() >= most {
            break;
        }
        left -= 1;
        match songs(item).await {
            Ok(more) => tracks.extend(more),
            Err(error) => {
                missed += 1;
                failed = Some(error);
            }
        }
    }
    if let Some(error) = failed.filter(|_| tracks.is_empty()) {
        return Err(error);
    }
    let cut = left > 0 || tracks.len() > most;
    tracks.truncate(most);
    Ok(Gathered {
        tracks,
        cut,
        missed,
    })
}

/// Read the cards one after another, in their order, until there are enough
/// songs. Songs are there at once. Without any, or once they are no longer
/// `wanted`, `done` is not called.
pub(crate) fn gather(
    s: &mut State,
    source: Arc<Source>,
    items: Vec<HomeItem>,
    wanted: impl Fn(&State) -> bool + Send + 'static,
    done: impl FnOnce(&mut State, Gathered) + Send + 'static,
) {
    gather_for(s, source, items, false, wanted, done);
}

/// `into` Up next one card goes in whole, as its own menu does it, and nothing
/// that is said of it takes an Undo away.
fn gather_for(
    s: &mut State,
    source: Arc<Source>,
    items: Vec<HomeItem>,
    into: bool,
    wanted: impl Fn(&State) -> bool + Send + 'static,
    done: impl FnOnce(&mut State, Gathered) + Send + 'static,
) {
    if items.is_empty() || !current(s, &source) {
        return;
    }
    let song = |item: &HomeItem| match item {
        HomeItem::Track(track) => Some(track.clone()),
        _ => None,
    };
    if let Some(tracks) = items.iter().map(song).collect() {
        let (cut, missed) = (false, 0);
        return done(
            s,
            Gathered {
                tracks,
                cut,
                missed,
            },
        );
    }
    let say = move |s: &mut State, text: &'static str| {
        let message = Message::line(s.tr(text)).glyph(Glyph::Note);
        if into {
            s.mention(message);
        } else {
            s.tell(message);
        }
    };
    if into || items.len() > 1 {
        say(s, /* tr */ "Getting the songs");
    }
    let login = s.source();
    let catalog = s.transport.catalog.clone();
    let work = move |src: Arc<Source>| async move {
        let songs = |item| {
            let (src, catalog) = (src.clone(), catalog.clone());
            async move { songs(&src, &catalog, &item).await }
        };
        read(items, into, songs).await
    };
    super::request(s, source, work, move |s, result| {
        if !Arc::ptr_eq(&s.source(), &login) || account::pending(s) || !wanted(s) {
            return;
        }
        match result {
            Ok(found) if found.tracks.is_empty() => {
                say(s, /* tr */ "There are no songs here");
            }
            Ok(found) => done(s, found),
            Err(e) => super::failure(s, /* tr */ "Couldn't load the songs.", &e),
        }
    });
}

/// These songs wait for what is open now, with what is missing of them.
pub(crate) fn ready(s: &State, tracks: &[Track], notes: &[String]) -> Message {
    let said = trn!("{n} song is ready" | "{n} songs are ready" % tracks.len());
    let message = Message::line(said).songs(s, tracks).glyph(Glyph::Note);
    notes
        .iter()
        .fold(message, |message, note| message.and(note))
}

/// Do this with the songs of these cards. Says when some were left out.
pub(crate) fn many(s: &mut State, source: Arc<Source>, items: Vec<HomeItem>, what: Many) {
    if items.is_empty() || !current(s, &source) {
        return;
    }
    if s.following() && what != Many::Add {
        crate::rooms::blocked_pick(s);
        return;
    }
    let name = match &items[..] {
        [one] => Some(home::captions(one).0),
        _ => None,
    };
    let queue = s.transport.catalog.play_id();
    // The newest press is the one that plays.
    let play = (what == Many::Play).then(|| s.transport.catalog.request_play());
    let wanted = move |s: &State| play.is_none_or(|play| s.transport.catalog.still_wanted(play));
    let origin = source.clone();
    let into = matches!(what, Many::Into(_));
    gather_for(s, source, items, into, wanted, move |s, found| {
        let notes = found.notes();
        let tracks = found.tracks;
        if what == Many::Add {
            // What was opened since stays as it is, and the songs wait for it.
            if super::visible(s) {
                let message = ready(s, &tracks, &notes);
                let add = move |s: &mut State| {
                    crate::playlists::add(s, origin.clone(), tracks.clone());
                };
                return s.tell(message.act(s.tr("Add to playlist"), add));
            }
            crate::playlists::add(s, origin, tracks);
            if !notes.is_empty() {
                s.tell(notes.join(". "));
            }
            return;
        }
        // Another queue has begun in the meantime, or a room.
        if s.following() || s.transport.catalog.play_id() != queue {
            if into {
                crate::queue::refused(s);
            }
            return;
        }
        let name = name.as_deref();
        let edit = match what {
            Many::Into(gap) => return crate::queue::put(s, &origin, tracks, name, &notes, gap),
            Many::Next => QueueAction::PlayNextAll(tracks),
            Many::Enqueue | Many::Add => QueueAction::Enqueue(tracks),
            Many::Play => {
                let message = messages::of_songs(s, &tracks, name, tr!("Playing")).notes(&notes);
                let edit = QueueAction::PlayFrom {
                    tracks,
                    start: 0,
                    radio: false,
                    from: PlayingFrom::named(s.tr("Library")),
                };
                if s.edit_queue(edit, origin) {
                    s.tell(message);
                }
                return;
            }
        };
        messages::queue(s, edit, name, &notes, origin);
    });
}

fn queue(s: &State, card: &Card, pick: &Pick) {
    let next = matches!(pick, Pick::Next);
    let radio = matches!(pick, Pick::Radio);
    let source = card.source.clone();
    let login = s.source();
    let queue = s.transport.catalog.play_id();
    let (title, failure) = match &card.item {
        HomeItem::Album(a) => (plain(&a.title), /* tr */ "Couldn't load the album."),
        HomeItem::Artist(a) => (plain(&a.name), /* tr */ "Couldn't load the artist."),
        HomeItem::Playlist(p) => (
            crate::browse::list_name(&p.id, &p.title),
            /* tr */ "Couldn't load the playlist.",
        ),
        HomeItem::Track(_) => return,
    };
    let title = title.into_owned();
    let finish = move |s: &mut State, result: Result<Vec<Track>, ApiError>| {
        if !Arc::ptr_eq(&s.source(), &login)
            || s.following()
            || s.transport.catalog.play_id() != queue
            || account::pending(s)
        {
            return;
        }
        match result {
            Ok(tracks) if tracks.is_empty() => {
                s.tell(Message::of(title.clone(), tr!("No songs yet")).glyph(Glyph::Note));
            }
            Ok(tracks) if radio => {
                artist_radio(s, tracks.into_iter().find(crate::state::radio_seed), source);
            }
            Ok(tracks) => {
                let edit = if next {
                    QueueAction::PlayNextAll(tracks)
                } else {
                    QueueAction::Enqueue(tracks)
                };
                messages::queue(s, edit, Some(&title), &[], source);
            }
            Err(e) => super::failure(s, failure, &e),
        }
    };
    let source = card.source.clone();
    match &card.item {
        HomeItem::Album(a) => {
            let id = a.id.clone();
            super::request(
                s,
                source,
                move |src| async move { src.album(&id).await.map(|a| a.tracks) },
                finish,
            );
        }
        HomeItem::Artist(a) => {
            let id = a.id.clone();
            super::request(
                s,
                source,
                move |src| async move { src.artist(&id).await.map(|a| a.top_songs) },
                finish,
            );
        }
        HomeItem::Playlist(p) => {
            let card = p.clone();
            super::request(
                s,
                source,
                move |src| async move { src.playlist_card(&card).await },
                move |s, result| {
                    let tracks = result.map(|mut p| {
                        s.transport.catalog.drop_removed(
                            &p.summary.id,
                            &mut p.tracks,
                            &mut p.entries,
                            &mut p.added,
                        );
                        p.tracks
                    });
                    finish(s, tracks);
                },
            );
        }
        HomeItem::Track(_) => {}
    }
}

/// One playlist goes in whole, as from its menu. Several give so many songs, and
/// those that cannot be read are counted.
#[cfg(all(test, feature = "probe"))]
#[test]
fn one_card_goes_into_up_next_whole() {
    use featherplay_core::model::AlbumId;

    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let state = crate::probe::start("library", true).unwrap();
    let fixtures = state.transport.catalog.fixtures().unwrap();
    let song = fixtures.radio().unwrap().swap_remove(0);
    let album = fixtures.library_albums().unwrap().swap_remove(0);
    let card = |n: usize| {
        let mut album = album.clone();
        album.id = AlbumId(n.to_string());
        HomeItem::Album(album)
    };
    let songs = async |item: HomeItem| match item {
        HomeItem::Album(a) if a.id.0 == "0" => Err(ApiError::NotFound),
        HomeItem::Album(a) => Ok(vec![song.clone(); a.id.0.parse().unwrap()]),
        _ => unreachable!(),
    };
    let get = |cards: &[usize], into| {
        let cards: Vec<_> = cards.iter().copied().map(card).collect();
        let found = state
            .transport
            .runtime
            .block_on(read(cards, into, &songs))
            .ok()?;
        Some((found.tracks.len(), found.cut, found.missed))
    };
    assert_eq!(get(&[5000], true), Some((5000, false, 0)));
    assert_eq!(get(&[300, 300], true), Some((MOST, true, 0)));
    assert_eq!(get(&[0, 20], true), Some((20, false, 1)));
    assert_eq!(get(&[0], true), None);
    assert_eq!(get(&[5000], false), Some((MOST, true, 0)));
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn songs_that_failed_are_no_longer_on_their_way() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut state = crate::probe::start("library", true).unwrap();
    state.mention("Getting the songs");
    assert_eq!(state.said().as_deref(), Some("Getting the songs"));
    super::failure(&mut state, "Couldn't load the songs.", &ApiError::NotFound);
    assert!(state.said().unwrap().starts_with("Couldn't load the songs"));
}
