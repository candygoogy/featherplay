//! Convert catalog replies once on the worker. Large track lists stay contiguous
//! and are shared by the virtual rows, queue builder and playlist editor.
use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Arc;

use featherplay_controller::link::{self, Link};
use featherplay_controller::playlist_tools::{self, PlaylistSort, SortDirection};
use featherplay_controller::stats::CountOf;
use featherplay_core::model::{ArtistId, ArtistRef, PlaylistId, Track, TrackId};
use featherplay_core::text::{folded, holds};
use featherplay_ytm::convert::{bare_playlist_id, podcast_playlist};
use featherplay_ytm::{
    ApiError, Artist, EntryId, HomeItem, Playlist, PlaylistSummary, ReleaseChoice, SearchFilter,
};

use super::{Detail, Discography, Request, Source, State, Tab, cache};

#[derive(Default)]
pub(super) struct Content {
    pub top: Option<HomeItem>,
    pub title: String,
    pub subtitle: String,
    pub length: std::time::Duration,
    pub plays: super::plays::Plays,
    pub single_artist: bool,
    pub newest: Option<featherplay_ytm::AlbumSummary>,
    pub video_views: std::collections::HashMap<featherplay_core::model::TrackId, String>,
    pub frequent: Vec<(String, usize)>,
    pub cover: Option<String>,
    pub maker: Option<ArtistId>,
    pub artist_channel: Option<ArtistId>,
    pub avatar: Option<String>,
    pub stats: Option<(CountOf, String)>,
    pub toggle: Option<Toggle>,
    /// The card of the album whose page this is, for the shelf.
    pub album: Option<Box<featherplay_ytm::AlbumSummary>>,
    pub saving: bool,
    pub groups: Vec<Group>,
    /// Two-part state when viewing the Videos search tab.
    pub videos: Option<Videos>,
    pub releases: Option<Box<ReleaseGrid>>,
    pub podcast: bool,
    pub notes: Option<Box<featherplay_ytm::convert::Notes>>,
    pub show_rest: Option<Box<featherplay_ytm::PlaylistRest>>,
    pub show_retry: Option<super::podcasts::Read>,
    pub show_arrival: Option<(super::podcasts::Read, usize)>,
    pub partial: bool,
    pub consent_required: bool,
    /// The Library's All: a group for each kind.
    pub all: bool,
    pub dated: bool,
    /// Still showing a saved list while this visit waits for live rows.
    pub preview: bool,
    pub cache: Option<cache::Pending>,
}

/// State of one part of the Videos search tab (YouTube Music or YouTube).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum VideoPart {
    Loading,
    Ready,
    Failed(ApiError),
    Retrying,
}

impl VideoPart {
    pub(super) fn loading(&self) -> bool {
        matches!(self, Self::Loading | Self::Retrying)
    }
}

/// Inline status shown under the YouTube heading when the second part of Videos
/// is still loading or failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MoreVideosNotice {
    Loading,
    Failed { trying: bool },
}

/// Two-part state for the Videos search tab: YouTube Music's videos first, then
/// signed-out YouTube's videos with duplicate IDs removed.
pub(super) struct Videos {
    pub music: VideoPart,
    pub youtube: VideoPart,
    music_tracks: Vec<Track>,
    youtube_tracks: Vec<Track>,
}

impl Videos {
    pub(super) fn loading() -> Self {
        Self {
            music: VideoPart::Loading,
            youtube: VideoPart::Loading,
            music_tracks: Vec::new(),
            youtube_tracks: Vec::new(),
        }
    }

    pub(super) fn has_music(&self) -> bool {
        !self.music_tracks.is_empty()
    }

    pub(super) fn youtube_heading(&self) -> &'static str {
        if self.has_music() {
            /* tr */
            "More from YouTube"
        } else {
            /* tr */
            "From YouTube"
        }
    }

    pub(super) fn set_music(&mut self, result: Result<Vec<Track>, ApiError>) -> Vec<Group> {
        match result {
            Ok(list) => {
                self.music_tracks = unique_tracks(list);
                self.music = VideoPart::Ready;
            }
            Err(err) => {
                self.music = VideoPart::Failed(err);
            }
        }
        self.groups()
    }

    pub(super) fn set_youtube(&mut self, result: Result<Vec<Track>, ApiError>) -> Vec<Group> {
        match result {
            Ok(list) => {
                self.youtube_tracks = unique_tracks(list);
                self.youtube = VideoPart::Ready;
            }
            Err(err) => {
                self.youtube = VideoPart::Failed(err);
            }
        }
        self.groups()
    }

    pub(super) fn retry_youtube(&mut self) -> bool {
        if !matches!(self.youtube, VideoPart::Failed(_)) {
            return false;
        }
        self.youtube = VideoPart::Retrying;
        true
    }

    /// Whole-page failure when Music failed and YouTube yielded nothing to show.
    pub(super) fn both_failed(&self) -> Option<ApiError> {
        match (&self.music, &self.youtube) {
            (VideoPart::Failed(music), VideoPart::Failed(_)) => Some(music.clone()),
            (VideoPart::Failed(music), VideoPart::Ready) if self.youtube_tracks.is_empty() => {
                Some(music.clone())
            }
            _ => None,
        }
    }

    /// Heading and inline status for the second part when it has no rows yet.
    pub(super) fn youtube_notice(&self) -> Option<(&'static str, MoreVideosNotice)> {
        if self.music.loading() || self.both_failed().is_some() {
            return None;
        }
        let notice = match &self.youtube {
            VideoPart::Ready => return None,
            VideoPart::Loading if !self.has_music() => return None,
            VideoPart::Loading => MoreVideosNotice::Loading,
            VideoPart::Failed(_) => MoreVideosNotice::Failed { trying: false },
            VideoPart::Retrying => MoreVideosNotice::Failed { trying: true },
        };
        Some((self.youtube_heading(), notice))
    }

    fn groups(&self) -> Vec<Group> {
        if self.music.loading() {
            return Vec::new();
        }
        let mut groups = Vec::new();
        if !self.music_tracks.is_empty() {
            groups.push(Group {
                name: "",
                rows: tracks(self.music_tracks.clone()),
                more: None,
                fill: Fill::Ready,
            });
        }
        if matches!(self.youtube, VideoPart::Ready) {
            let extra = dedup_youtube(&self.music_tracks, &self.youtube_tracks);
            if !extra.is_empty() {
                groups.push(Group {
                    name: self.youtube_heading(),
                    rows: tracks(extra),
                    more: None,
                    fill: Fill::Ready,
                });
            }
        }
        groups
    }
}

pub(super) fn unique_tracks(tracks: Vec<Track>) -> Vec<Track> {
    let mut seen = HashSet::with_capacity(tracks.len());
    tracks
        .into_iter()
        .filter(|t| seen.insert(t.id.clone()))
        .collect()
}

pub(super) fn dedup_youtube(music: &[Track], youtube: &[Track]) -> Vec<Track> {
    let mut seen: HashSet<&TrackId> = music.iter().map(|t| &t.id).collect();
    youtube
        .iter()
        .filter(|t| seen.insert(&t.id))
        .cloned()
        .collect()
}

pub(super) struct ReleaseGrid {
    sorts: Vec<ReleaseChoice>,
    // Same order as the grid's album cards, including releases with no kind.
    kinds: Vec<Option<String>>,
}

#[derive(Clone)]
pub(super) enum Toggle {
    Album(PlaylistId, bool),
    Artist(ArtistId, bool),
}

/// How much of a list in All is there. The other pages read one list at a time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Fill {
    #[default]
    Ready,
    /// No answer yet, even from disk.
    Waiting,
    /// A known list (possibly empty) while the service is asked again.
    Refreshing,
    Partial,
    /// An unsuccessful refresh still leaves the last answer in place.
    Failed {
        known: bool,
    },
}

impl Fill {
    pub(super) fn known(self) -> bool {
        !matches!(self, Self::Waiting | Self::Failed { known: false })
    }

    pub(super) fn refresh(self) -> Self {
        if self.known() {
            Self::Refreshing
        } else {
            Self::Waiting
        }
    }

    pub(super) fn fail(&mut self) {
        *self = Self::Failed {
            known: self.known(),
        };
    }

    pub(super) fn pending(self) -> bool {
        matches!(self, Self::Waiting | Self::Refreshing)
    }

    pub(super) fn broken(self) -> bool {
        matches!(self, Self::Partial | Self::Failed { .. })
    }
}

pub(super) struct Group {
    pub name: &'static str,
    pub rows: Rows,
    pub more: Option<Detail>,
    pub fill: Fill,
}

impl Group {
    pub(super) fn shelf(tab: Tab, rows: Rows, fill: Fill) -> Self {
        let name = match tab {
            Tab::Playlists => "Playlists",
            Tab::Albums => "Albums",
            Tab::Artists => "Artists",
            _ => "Podcasts",
        };
        Self {
            name,
            rows,
            more: None,
            fill,
        }
    }
}

pub(super) enum Rows {
    Tracks(Arc<Vec<Track>>),
    Playlist(Box<Playlist>),
    Cards(Vec<HomeItem>),
}

pub(super) fn episode_matches(track: &Track, words: &[Vec<char>]) -> bool {
    let title = track.display_title();
    let date = track
        .episode
        .as_ref()
        .and_then(|e| e.date.as_deref())
        .unwrap_or_default();
    words.iter().all(|w| holds(&title, w) || holds(date, w))
}

pub(super) fn compact_tracks(tracks: &mut Vec<Track>) {
    for track in tracks.iter_mut() {
        track.artists.shrink_to_fit();
    }
    tracks.shrink_to_fit();
}

pub(super) fn tracks(mut items: Vec<Track>) -> Rows {
    compact_tracks(&mut items);
    Rows::Tracks(Arc::new(items))
}

impl Rows {
    pub fn len(&self) -> usize {
        match self {
            Self::Tracks(tracks) => tracks.len(),
            Self::Playlist(p) => p.tracks.len(),
            Self::Cards(cards) => cards.len(),
        }
    }

    pub fn tracks(&self) -> Option<&[Track]> {
        match self {
            Self::Tracks(tracks) => Some(tracks),
            Self::Playlist(p) => Some(&p.tracks),
            Self::Cards(_) => None,
        }
    }

    /// What `query` looks for in these rows. One stays that has all of it.
    pub fn words(&self, query: &str) -> Vec<Vec<char>> {
        match self {
            Self::Playlist(_) => playlist_tools::words(query),
            _ if query.is_empty() => Vec::new(),
            _ => vec![folded(query).collect()],
        }
    }

    /// On a show the maker is shared by the whole page. Its rows display
    /// the episode's title and date. The two account feeds still show artists.
    pub fn show(&self) -> bool {
        matches!(self, Self::Playlist(p) if bare_playlist_id(&p.summary.id.0).starts_with("MPSP"))
    }

    pub fn visible(&self, query: &str, sort: PlaylistSort, dir: SortDirection) -> Vec<usize> {
        match self {
            Self::Playlist(p) if self.show() => {
                let mut shown = playlist_tools::visible_order(&p.tracks, &p.added, "", sort, dir);
                let words = playlist_tools::words(query);
                if !words.is_empty() {
                    shown.retain(|&i| episode_matches(&p.tracks[i], &words));
                }
                shown
            }
            Self::Playlist(p) => {
                playlist_tools::visible_order(&p.tracks, &p.added, query, sort, dir)
            }
            Self::Tracks(v) => {
                let entry = |t| Entry {
                    title: Track::display_title(t),
                    by: artists(&t.artists).into(),
                    year: 0,
                };
                library_order(v.iter().map(entry), &self.words(query), sort, dir)
            }
            Self::Cards(items) => {
                let entry = |item| {
                    let (by, year) = credits(item);
                    Entry {
                        title: card_name(item).into(),
                        by: by.into(),
                        year,
                    }
                };
                let words = self.words(query);
                let mut indices = library_order(items.iter().map(entry), &words, sort, dir);
                if sort != PlaylistSort::Custom {
                    // Sorting the shows must leave the account feeds at the front.
                    indices.sort_by_key(|&i| match &items[i] {
                        HomeItem::Playlist(p) => feed_rank(p),
                        _ => 2,
                    });
                }
                indices
            }
        }
    }
}

struct Entry<'a> {
    title: Cow<'a, str>,
    by: Cow<'a, str>,
    year: u32,
}

/// Whom a card is by, and its year.
pub(super) fn credits(item: &HomeItem) -> (String, u32) {
    match item {
        HomeItem::Album(a) => {
            let year = a.year.as_deref().and_then(|y| y.parse().ok());
            (artists(&a.artists), year.unwrap_or_default())
        }
        HomeItem::Playlist(p) => (p.author.clone().unwrap_or_default(), 0),
        HomeItem::Artist(_) => (String::new(), 0),
        HomeItem::Track(t) => (artists(&t.artists), 0),
    }
}

/// How well a title answers what was typed: it starts with it, one of its words
/// does, or it is somewhere in it.
fn rank(title: &str, query: &[char]) -> usize {
    let title: Vec<char> = folded(title).collect();
    let mut starts = title
        .windows(query.len())
        .enumerate()
        .filter(|(_, part)| *part == query)
        .map(|(i, _)| i);
    match starts.next() {
        Some(0) => 0,
        Some(i) if !title[i - 1].is_alphanumeric() => 1,
        Some(_) if starts.any(|i| !title[i - 1].is_alphanumeric()) => 1,
        _ => 2,
    }
}

// A playlist's Find also searches the album, and uses the controller's
// multi-word matcher above.
fn library_order<'a>(
    entries: impl Iterator<Item = Entry<'a>>,
    words: &[Vec<char>],
    sort: PlaylistSort,
    dir: SortDirection,
) -> Vec<usize> {
    let mut found: Vec<_> = entries
        .enumerate()
        .filter(|(_, e)| {
            let has = |word: &Vec<char>| holds(&e.title, word) || holds(&e.by, word);
            words.iter().all(has)
        })
        .collect();
    let by_title = |a: &Entry, b: &Entry| folded(&a.title).cmp(folded(&b.title));
    if sort != PlaylistSort::Custom {
        found.sort_by(|(_, a), (_, b)| {
            let order = match sort {
                PlaylistSort::Artist => folded(&a.by)
                    .cmp(folded(&b.by))
                    .then_with(|| by_title(a, b)),
                // The service gives no dates. What can be dated is the album.
                PlaylistSort::DateAdded => b.year.cmp(&a.year).then_with(|| by_title(a, b)),
                _ => by_title(a, b),
            };
            if dir == SortDirection::Descending {
                order.reverse()
            } else {
                order
            }
        });
    }
    if let Some(query) = words.first() {
        found.sort_by_cached_key(|(_, e)| rank(&e.title, query));
    }
    found.into_iter().map(|(i, _)| i).collect()
}

pub(crate) fn card_id(item: &HomeItem) -> &str {
    match item {
        HomeItem::Album(a) => &a.id.0,
        HomeItem::Artist(a) => &a.id.0,
        HomeItem::Playlist(p) => &p.id.0,
        HomeItem::Track(t) => &t.id.0,
    }
}

pub(super) fn card_name(item: &HomeItem) -> &str {
    match item {
        HomeItem::Album(a) => &a.title,
        HomeItem::Artist(a) => &a.name,
        HomeItem::Playlist(p) => super::list_title(&p.id, &p.title),
        HomeItem::Track(t) => &t.title,
    }
}

pub(super) fn artists(artists: &[ArtistRef]) -> String {
    artists
        .iter()
        .map(|a| a.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn album_caption(
    s: &State,
    index: usize,
    album: &featherplay_ytm::AlbumSummary,
) -> String {
    let Some(releases) = &s.browse.content.releases else {
        if s.library() == super::Page::List && matches!(s.browse.detail, Some(Detail::Artist(_))) {
            return album.year.clone().unwrap_or_default();
        }
        return artists(&album.artists);
    };
    let kind = releases.kinds[index].as_deref().map(|name| match name {
        "Album" => s.tr("Album"),
        "Single" => s.tr("Single"),
        "EP" => s.tr("EP"),
        other => other.to_owned(),
    });
    [kind.as_deref(), album.year.as_deref()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
}

fn album_line(album: &featherplay_ytm::AlbumSummary) -> String {
    let by = artists(&album.artists);
    [by.as_str(), album.year.as_deref().unwrap_or_default()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(super) fn cards<T>(items: Vec<T>, wrap: fn(T) -> HomeItem) -> Rows {
    Rows::Cards(items.into_iter().map(wrap).collect())
}

pub(super) fn playlists(mut items: Vec<PlaylistSummary>) -> Rows {
    // Liked songs has its own tab. Keep it in the on-disk list for other readers.
    items.retain(|p| bare_playlist_id(&p.id.0) != "LM");
    cards(items, HomeItem::Playlist)
}

fn feed_rank(p: &PlaylistSummary) -> u8 {
    match bare_playlist_id(&p.id.0) {
        "RDPN" => 0,
        "SE" => 1,
        _ => 2,
    }
}

pub(super) fn podcasts(mut items: Vec<PlaylistSummary>) -> Rows {
    items.sort_by_key(feed_rank);
    cards(items, HomeItem::Playlist)
}

pub(super) fn most_in(tracks: &[Track]) -> Vec<(String, usize)> {
    let mut counts = std::collections::HashMap::new();
    for track in tracks {
        for (i, artist) in track.artists.iter().enumerate() {
            if !artist.name.is_empty() && !track.artists[..i].iter().any(|a| a.name == artist.name)
            {
                *counts.entry(artist.name.as_str()).or_insert(0usize) += 1;
            }
        }
    }
    let mut ranked: Vec<_> = counts.into_iter().collect();
    ranked.sort_unstable_by_key(|&(name, n)| (std::cmp::Reverse(n), name));
    ranked
        .into_iter()
        .take(3)
        .map(|(name, n)| (name.to_owned(), n))
        .collect()
}

impl Content {
    pub(super) fn release_sorts(&self) -> &[ReleaseChoice] {
        self.releases.as_ref().map_or(&[], |r| &r.sorts)
    }

    pub(super) fn apply_ratings(&mut self, menus: &crate::menus::Menus) {
        for group in &mut self.groups {
            menus.apply_confirmed_ratings(match &mut group.rows {
                Rows::Playlist(p) => &mut p.tracks,
                // Still shared while it is being saved.
                Rows::Tracks(v) if menus.rated_otherwise(v) => Arc::make_mut(v).as_mut_slice(),
                Rows::Tracks(_) | Rows::Cards(_) => continue,
            });
        }
    }

    pub(super) fn videos() -> Self {
        Self {
            videos: Some(Videos::loading()),
            ..Self::default()
        }
    }

    pub(super) fn single(rows: Rows) -> Self {
        Self {
            groups: vec![Group {
                name: "",
                rows,
                more: None,
                fill: Fill::Ready,
            }],
            ..Self::default()
        }
    }

    pub fn replace(&mut self, next: Content) {
        // A refresh can time out earlier than the previous one. Compare the
        // full lists, independent of how many happen to match the Find field.
        if next.partial
            && self
                .groups
                .first()
                .is_some_and(|g| g.rows.len() >= next.groups[0].rows.len())
        {
            self.partial = true;
        } else {
            *self = next;
        }
    }

    pub fn playlist(mut p: Box<Playlist>) -> Self {
        compact_tracks(&mut p.tracks);
        Self {
            length: p.tracks.iter().filter_map(|t| t.duration).sum(),
            title: p.summary.title.clone(),
            subtitle: p.summary.author.clone().unwrap_or_default(),
            cover: p.summary.thumbnail.clone(),
            avatar: p.summary.avatar.clone(),
            podcast: podcast_playlist(&p.summary.id.0),
            dated: p.added.iter().any(Option::is_some),
            ..Self::single(Rows::Playlist(p))
        }
    }

    pub fn as_playlist(&self) -> Option<&Playlist> {
        match &self.groups.first()?.rows {
            Rows::Playlist(p) => Some(p),
            _ => None,
        }
    }

    pub fn list_id(&self) -> Option<&PlaylistId> {
        Some(&self.as_playlist()?.summary.id)
    }

    /// How many songs of the playlist can't play and aren't shown.
    pub fn gone(&self) -> usize {
        match self.groups.first().map(|g| &g.rows) {
            Some(Rows::Playlist(p)) => p.gone,
            _ => 0,
        }
    }

    pub fn append(
        &mut self,
        tracks: Vec<Track>,
        entries: Vec<Option<EntryId>>,
        added: Vec<Option<u64>>,
        gone: usize,
    ) {
        let Some(Group {
            rows: Rows::Playlist(p),
            ..
        }) = self.groups.first_mut()
        else {
            return;
        };
        self.dated |= added.iter().any(Option::is_some);
        // Missing metadata on one page must not shift another occurrence's
        // edit token or date onto this page's song.
        fn extend<T>(all: &mut Vec<Option<T>>, before: usize, page: Vec<Option<T>>, count: usize) {
            if all.is_empty() && page.is_empty() {
                return;
            }
            all.resize_with(before, || None);
            all.extend(page);
            all.resize_with(before + count, || None);
        }
        extend(&mut p.entries, p.tracks.len(), entries, tracks.len());
        extend(&mut p.added, p.tracks.len(), added, tracks.len());
        self.length += tracks
            .iter()
            .filter_map(|t| t.duration)
            .sum::<std::time::Duration>();
        p.tracks.extend(tracks);
        p.pages += 1;
        p.gone += gone;
    }

    pub(super) fn album(a: featherplay_ytm::Album, signed_in: bool) -> Self {
        Content {
            album: Some(Box::new(a.summary.clone())),
            plays: super::plays::Plays::read(&a.plays, a.tracks.len()),
            single_artist: !a.summary.artists.is_empty()
                && a.tracks
                    .iter()
                    .all(|track| track.artists == a.summary.artists),
            length: a.tracks.iter().filter_map(|t| t.duration).sum(),
            subtitle: album_line(&a.summary),
            maker: crate::controls::first_artist_page(&a.summary.artists)
                .map(|id| ArtistId(id.into())),
            avatar: a.artist_thumbnail,
            title: a.summary.title,
            cover: a.summary.thumbnail,
            stats: Some((CountOf::Album, a.summary.id.0)),
            toggle: a.playlist.and_then(|id| {
                a.saved
                    .or_else(|| (!signed_in).then_some(false))
                    .map(|on| Toggle::Album(id, on))
            }),
            ..Content::single(tracks(a.tracks))
        }
    }

    fn artist(a: Artist) -> Self {
        let toggle =
            (!a.no_subscribe).then(|| Toggle::Artist(a.subscribe_to().clone(), a.subscribed));
        let newest = newest(a.albums.iter().chain(&a.singles)).cloned();
        let artist_list = |id| Detail::ArtistList(id, std::sync::Arc::new(a.summary.clone()));
        let songs = a.songs_all.map(artist_list);
        let all_videos = a.videos_all.map(artist_list);
        let name = a.summary.name;
        let kinds: Vec<_> = [("Albums", a.albums_all), ("Singles & EPs", a.singles_all)]
            .into_iter()
            .filter_map(|(label, target)| Some((label, target?)))
            .collect();
        let releases = |label| {
            let selected = kinds.iter().position(|(title, _)| *title == label)?;
            Some(Detail::Releases(
                Discography {
                    artist: name.clone(),
                    kinds: kinds.clone(),
                    selected,
                    sort: None,
                }
                .into(),
            ))
        };
        let mut video_views = std::collections::HashMap::new();
        let mut videos = |items: Vec<featherplay_ytm::ArtistVideo>| {
            tracks(
                items
                    .into_iter()
                    .map(|v| {
                        if let Some(views) = v.views {
                            video_views.insert(v.track.id.clone(), views);
                        }
                        v.track
                    })
                    .collect(),
            )
        };
        let mut groups = Vec::new();
        let mut add = |name, rows: Rows, more: Option<Detail>| {
            if rows.len() != 0 || more.is_some() {
                groups.push(Group {
                    name,
                    rows,
                    more,
                    fill: Fill::Ready,
                });
            }
        };
        add(
            if a.podcast { "Episodes" } else { "Top songs" },
            tracks(a.top_songs),
            songs,
        );
        add(
            "Albums",
            cards(a.albums, HomeItem::Album),
            releases("Albums"),
        );
        add(
            "Singles & EPs",
            cards(a.singles, HomeItem::Album),
            releases("Singles & EPs"),
        );
        add("Videos", videos(a.videos), all_videos);
        add("Live performances", videos(a.live), None);
        add(
            if a.podcast { "Podcasts" } else { "Playlists" },
            cards(a.playlists, HomeItem::Playlist),
            None,
        );
        add(
            "Featured on",
            cards(a.featured_on, HomeItem::Playlist),
            None,
        );
        add(
            "Fans might also like",
            cards(a.related, HomeItem::Artist),
            None,
        );
        Self {
            title: name,
            video_views,
            newest,
            subtitle: a.subscribers.unwrap_or_default(),
            cover: a.summary.thumbnail,
            artist_channel: a.channel,
            stats: Some((CountOf::Artist, a.summary.id.0)),
            toggle,
            podcast: a.podcast,
            groups,
            ..Self::default()
        }
    }
}

// Only advertise a winner when every release can be dated and the latest
// year names just one release. Shelf order alone says nothing about dates.
fn newest<'a>(
    releases: impl Iterator<Item = &'a featherplay_ytm::AlbumSummary>,
) -> Option<&'a featherplay_ytm::AlbumSummary> {
    let mut latest = 0;
    let mut winner = None;
    for release in releases {
        let year = release
            .year
            .as_deref()?
            .parse::<u16>()
            .ok()
            .filter(|n| (1000..=9999).contains(n))?;
        if year > latest {
            latest = year;
            winner = Some(release);
        } else if year == latest {
            winner = None;
        }
    }
    winner
}

pub(super) async fn load(source: &Source, request: Request) -> Result<Content, ApiError> {
    Ok(match request {
        Request::Library(tab) => cache::fetch(source, tab, None).await?,
        Request::Search(query, filter) => {
            if let Some(Link::Track(id)) = link::parse(&query) {
                let track = source.track(&id).await?;
                return Ok(Content::single(tracks(track.into_iter().collect())));
            }
            let r = source.search(&query, filter).await?;
            Content::single(match filter {
                SearchFilter::All => {
                    let groups = [
                        ("Songs", tracks(r.songs)),
                        ("Albums", cards(r.albums, HomeItem::Album)),
                        ("Artists", cards(r.artists, HomeItem::Artist)),
                        ("Videos", tracks(r.videos)),
                        ("Playlists", cards(r.playlists, HomeItem::Playlist)),
                        ("Podcasts", cards(r.podcasts, HomeItem::Playlist)),
                        ("Episodes", tracks(r.episodes)),
                    ]
                    .into_iter()
                    .filter(|(_, rows)| rows.len() > 0)
                    .map(|(name, rows)| Group {
                        name,
                        rows,
                        fill: Fill::Ready,
                        more: None,
                    })
                    .collect();
                    return Ok(Content {
                        groups,
                        top: r.top,
                        ..Content::default()
                    });
                }
                SearchFilter::Songs | SearchFilter::Videos => tracks(r.songs),
                SearchFilter::Albums => cards(r.albums, HomeItem::Album),
                SearchFilter::Artists => cards(r.artists, HomeItem::Artist),
                SearchFilter::Playlists => cards(r.playlists, HomeItem::Playlist),
                SearchFilter::Podcasts => cards(r.podcasts, HomeItem::Playlist),
                SearchFilter::Episodes => tracks(r.episodes),
            })
        }
        Request::List(Detail::Episode(id, show)) => {
            let (mut track, notes) = source.episode(&id).await?;
            // A show page often knows a larger square than the episode's
            // byline. Keep it on the track that goes on into the queue.
            if let Some(show) = show {
                let episode = Arc::make_mut(track.episode.get_or_insert_with(Default::default));
                if let Some(own) = &mut episode.show {
                    if own.id == show.id && show.thumbnail.is_some() {
                        Arc::make_mut(own).thumbnail.clone_from(&show.thumbnail);
                    }
                } else {
                    if track.artists.is_empty() {
                        track.artists.push(ArtistRef {
                            id: None,
                            name: show.title.clone(),
                        });
                    }
                    episode.show = Some(show);
                }
            }
            Content {
                title: track.title.clone(),
                cover: track.square_thumbnail().map(str::to_owned),
                notes: Some(Box::new(notes)),
                ..Content::single(tracks(vec![track]))
            }
        }
        Request::List(Detail::Artist(id)) => Content::artist(source.artist(&id).await?),
        Request::List(Detail::Album(id)) => {
            Content::album(source.album(&id).await?, source.signed_in())
        }
        Request::List(Detail::Releases(d)) => {
            let r = source.artist_releases(d.target()).await?;
            let (cards, kinds) = r
                .items
                .into_iter()
                .map(|item| (HomeItem::Album(item.album), item.kind))
                .unzip();
            Content {
                releases: Some(Box::new(ReleaseGrid {
                    sorts: r.sorts,
                    kinds,
                })),
                ..Content::single(Rows::Cards(cards))
            }
        }
        Request::List(Detail::Playlist(_) | Detail::SavedShow(..) | Detail::ArtistList(..)) => {
            unreachable!("playlist pages are streamed")
        }
    })
}
