//! Liked songs has two lists on one page: the songs, and the liked videos that aren't songs.
//! The page opens on the songs. Only when those are all there are the videos asked for, and
//! only their first page. The choice between the two is there if there are any.
use featherplay_controller::task;
use featherplay_store::{LibraryCache, LibraryList};
use featherplay_ytm::api::{SongIds, song_ids};
use serde::{Deserialize, Serialize};

use super::ahead::{RECENT, Read};
use super::*;

#[cfg(all(test, feature = "probe"))]
mod tests;

/// How many there are, as far as anybody knows. Kept for each account.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Counts {
    songs: Option<usize>,
    videos: Option<Videos>,
}

impl Counts {
    fn kept(cache: &LibraryCache, account: &str) -> Option<Self> {
        cache.load(account, LibraryList::LikedCounts)
    }

    fn keep(self, cache: LibraryCache, account: String) {
        task::write_in_order(move || {
            if let Err(e) = cache.save(&account, LibraryList::LikedCounts, &self) {
                log::warn!("saving how much is liked: {}", e.kind());
            }
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Videos {
    All(usize),
    /// Nobody has read the list to its end yet.
    GoOn,
}

impl Videos {
    /// After a first page with `here` of them. A number from before stands until the list is
    /// read to its end again, unless there are more already.
    fn after(before: Option<Self>, here: usize, whole: bool) -> Self {
        match before {
            _ if whole => Self::All(here),
            Some(Self::All(n)) if n >= here => Self::All(n),
            _ => Self::GoOn,
        }
    }

    fn any(self) -> bool {
        self != Self::All(0)
    }

    fn number(self) -> Option<usize> {
        match self {
            Self::All(n) if n > 0 => Some(n),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(super) struct Liked {
    counts: Counts,
    /// Whether the disk was asked for them.
    asked: bool,
    /// The choice was seen on this visit, and stays until the page is left.
    stays: bool,
    songs: Option<SongIds>,
    /// The first page of the videos, read behind the songs.
    ahead: Option<Read>,
    /// The list that isn't shown, for the way back to it.
    other: Option<Content>,
}

/// What the choice says.
pub(super) struct Choice {
    pub names: [String; 2],
    pub videos: bool,
}

fn is_videos(detail: &Detail) -> Option<bool> {
    let Detail::Playlist(id) = detail else {
        return None;
    };
    match bare_playlist_id(&id.0) {
        "LM" => Some(false),
        LIKED_VIDEOS => Some(true),
        _ => None,
    }
}

/// Which of the two lists the page has, if it is Liked songs.
fn on(s: &State) -> Option<bool> {
    (s.library() == Page::List)
        .then(|| s.browse.detail.as_ref().and_then(is_videos))
        .flatten()
}

pub(crate) fn liked_is_open(s: &State) -> bool {
    s.browse.detail.as_ref().and_then(is_videos).is_some()
}

pub(crate) fn showing_videos(s: &State) -> bool {
    on(s) == Some(true)
}

pub(super) fn choice(s: &State) -> Option<Choice> {
    let videos = on(s)?;
    let b = &s.browse;
    let liked = &b.liked;
    if !s.signed_in || !(videos || liked.stays) {
        return None;
    }
    // While a list is still coming in, its number is the one from before.
    let here = b.content.groups.first().map(|g| g.rows.len());
    let here = here.filter(|&n| n > 0 && b.task.is_none() && b.error.is_none());
    let counts = liked.counts;
    let of = [
        here.filter(|_| !videos).or(counts.songs),
        here.filter(|_| videos)
            .or(counts.videos.and_then(Videos::number)),
    ];
    let name = |name: String, n: Option<usize>| match n {
        Some(n) => format!("{name} {n}"),
        None => name,
    };
    Some(Choice {
        names: [name(s.tr("Songs"), of[0]), name(s.tr("Videos"), of[1])],
        videos,
    })
}

/// Another visit.
pub(super) fn enter(s: &mut State) {
    let here = on(s).is_some();
    let liked = &mut s.browse.liked;
    liked.other = None;
    liked.stays = here && liked.counts.videos.is_some_and(Videos::any);
    if !here || std::mem::replace(&mut liked.asked, true) {
        return;
    }
    let source = s.source();
    let Some((cache, key)) = crate::home::reading(s, &source) else {
        return;
    };
    let post = s.post();
    task::write_in_order(move || {
        let Some(kept) = Counts::kept(&cache, &key) else {
            return;
        };
        post.send(move |s: &mut State| {
            if s.transport.catalog.accepts_write(&source) || matches!(&*source, Source::Unreachable)
            {
                let counts = &mut s.browse.liked.counts;
                counts.songs = counts.songs.or(kept.songs);
                counts.videos = counts.videos.or(kept.videos);
                seen(s);
            }
        });
    });
}

/// The choice comes where there is something to choose. It doesn't go under the pointer.
fn seen(s: &mut State) {
    let here = on(s).is_some();
    let liked = &mut s.browse.liked;
    liked.stays |= here && liked.counts.videos.is_some_and(Videos::any);
}

fn count(s: &mut State, counts: Counts) {
    if s.browse.liked.counts == counts {
        return;
    }
    s.browse.liked.counts = counts;
    seen(s);
    if let Some((cache, key)) = crate::home::storage(s, &s.source()) {
        counts.keep(cache, key);
    }
}

/// The list that is shown came to its end.
pub(super) fn ended(s: &mut State) {
    let Some(videos) = on(s) else {
        return;
    };
    let b = &s.browse;
    if b.error.is_some() || b.content.partial {
        return;
    }
    let mut counts = b.liked.counts;
    let tracks = b.content.groups.first().and_then(|g| g.rows.tracks());
    let tracks = tracks.unwrap_or_default();
    if videos {
        counts.videos = Some(Videos::All(tracks.len()));
        count(s, counts);
        return;
    }
    counts.songs = Some(tracks.len());
    let songs = song_ids(tracks);
    s.browse.liked.songs = Some(songs);
    count(s, counts);
    let known = s.browse.liked.ahead.as_ref();
    let known = known.is_some_and(|read| read.started.elapsed() < RECENT);
    let source = s.source();
    if !known && s.signed_in && source.signed_in() && crate::menus::current(s, &source) {
        s.browse.liked.ahead = Some(read(s, source));
    }
}

fn read(s: &State, source: Arc<Source>) -> Read {
    let songs = s.browse.liked.songs.clone();
    let post = s.post();
    Read {
        detail: Detail::Playlist(PlaylistId(LIKED_VIDEOS.into())),
        started: Instant::now(),
        task: s.transport.runtime.spawn(async move {
            let result = source.liked_videos(songs).await;
            let first = result.as_ref().ok();
            let first = first.map(|(list, rest)| (list.tracks.len(), rest.is_none()));
            post.send(move |s: &mut State| {
                if !s.transport.catalog.accepts_write(&source) {
                    return;
                }
                let Some((here, whole)) = first else {
                    // Asked again with the next visit. Until then nobody misses it.
                    s.browse.liked.ahead = None;
                    return;
                };
                let mut counts = s.browse.liked.counts;
                counts.videos = Some(Videos::after(counts.videos, here, whole));
                count(s, counts);
            });
            let (list, rest) = result?;
            Ok((Update::Part(PlaylistPart::First(Box::new(list))), rest))
        }),
    }
}

/// The videos as they were read behind the songs, or as they are asked for now.
pub(super) fn first(s: &mut State, source: &Arc<Source>, request: &Request) -> Option<Read> {
    let Request::List(detail) = request else {
        return None;
    };
    if is_videos(detail) != Some(true) || !source.signed_in() {
        return None;
    }
    let ahead = s.browse.liked.ahead.take();
    let ahead = ahead.filter(|read| read.started.elapsed() < RECENT);
    Some(ahead.unwrap_or_else(|| read(s, source.clone())))
}

/// A like was given or taken: what was read before isn't the list any more.
pub(crate) fn rated(s: &mut State) {
    s.browse.liked.ahead = None;
    s.browse.liked.other = None;
}

/// The other list, on the same page: its cover and the choice stay where they are.
pub(super) fn choose(s: &mut State, videos: bool) {
    if on(s) != Some(!videos) {
        return;
    }
    s.clear_forward();
    let id = if videos { LIKED_VIDEOS } else { "LM" };
    let b = &mut s.browse;
    b.detail = Some(Detail::Playlist(PlaylistId(id.into())));
    b.order.find = TextEdit::default();
    b.order.finding = false;
    let whole = b.task.is_none() && b.error.is_none() && !b.content.partial;
    let left = std::mem::take(&mut b.content);
    let back = b.liked.other.take();
    if whole {
        b.liked.other = Some(left);
    }
    let source = b.writes(&s.transport.catalog);
    match (back, source) {
        (Some(mut data), Some(source)) => {
            let b = &mut s.browse;
            b.finish_request();
            b.source = Some(Arc::new((*source).clone()));
            data.apply_ratings(&s.menus);
            b.content = data;
        }
        _ => start(s, Page::List, true),
    }
    s.browse.reorder();
    let side = if videos { 1. } else { -1. };
    s.browse.shelf.coming.turn(side);
    view::to_first(s);
}

/// Whether this is the page that is shown, with this list or with the other one.
pub(super) fn same_page(s: &mut State, detail: &Detail) -> bool {
    match (is_videos(detail), on(s)) {
        (Some(to), Some(_)) if s.page == Page::List => {
            choose(s, to);
            true
        }
        _ => false,
    }
}

/// Opens the page on the videos. One that is there may have been read before the last like.
pub(crate) fn open_videos(s: &mut State) {
    if s.page == Page::List && showing_videos(s) {
        refresh(s);
        return;
    }
    open(s, Detail::Playlist(PlaylistId(LIKED_VIDEOS.into())));
}
