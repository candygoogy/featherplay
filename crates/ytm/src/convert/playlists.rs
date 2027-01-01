//! Playlists (including liked songs) and library

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use featherplay_core::model::{
    AlbumId, AlbumRef, ArtistId, ArtistRef, EpisodeRef, LikeStatus, PlaylistId, ShowRef, Track,
    TrackId, VideoType,
};
use serde_json::Value;
use ytmapi_rs::common::{PlaylistID, YoutubeID};
use ytmapi_rs::parse::GetPlaylistDetails;
use ytmapi_rs::query::GetPlaylistDetailsQuery;

use super::radio::{browse_target, byline};
use super::{
    CARD_THUMBNAILS, Page, ROW_THUMBNAILS, bare_playlist_id, best, best_raw, check_error, json,
    layout, logged_in_of, no_contents, non_empty, parse_count, parse_duration,
    parse_spoken_duration, process_value, run_text, text, video_type,
};
use crate::api::SongIds;
use crate::{
    Added, AlbumSummary, ApiError, ArtistSummary, EntryId, Playlist, PlaylistRemove,
    PlaylistSummary,
};

mod details;
pub use details::playlist_details;

const GRID_CONTINUATION: &str = "/continuationContents/gridContinuation";
const SHELF_CONTINUATION: &[&str] = &["continuationContents", "musicShelfContinuation"];
const PLAYLIST_HEADER_ITEM: &str = "/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/0";
const PLAYLIST_COLUMNS: &str = "/contents/twoColumnBrowseResultsRenderer";
const PLAYLIST_SHELF: &str = "/contents/twoColumnBrowseResultsRenderer/secondaryContents/sectionListRenderer/contents/0/musicPlaylistShelfRenderer";
const PLAYLIST_SHELF_ROWS: &str = "/contents/twoColumnBrowseResultsRenderer/secondaryContents/sectionListRenderer/contents/0/musicPlaylistShelfRenderer/contents";
/// A podcast show's page (`MPSP…`): its episodes, in a plain shelf.
const SHOW_LIST: &str =
    "/contents/twoColumnBrowseResultsRenderer/secondaryContents/sectionListRenderer";
fn show_shelf(v: &Value) -> Option<&Value> {
    v.pointer(SHOW_LIST)?
        .pointer("/contents/0/musicShelfRenderer")
}
/// The show's channel, under its title.
const SHOW_CHANNEL: &str = "/musicResponsiveHeaderRenderer/straplineTextOne/runs/0";
const APPENDED_ROWS: &str =
    "/onResponseReceivedActions/0/appendContinuationItemsAction/continuationItems";
const CONTINUATION_TOKEN: &[&str] = &[
    "continuationItemRenderer",
    "continuationEndpoint",
    "continuationCommand",
    "token",
];
const PLAY_WATCH_KEYS: &[&str] = &[
    "overlay",
    "musicItemThumbnailOverlayRenderer",
    "content",
    "musicPlayButtonRenderer",
    "playNavigationEndpoint",
    "watchEndpoint",
];
const MUSIC_VIDEO_TYPE_KEYS: &[&str] = &[
    "watchEndpointMusicSupportedConfigs",
    "watchEndpointMusicConfig",
    "musicVideoType",
];
const ROW_THUMBNAIL_KEYS: &[&str] = &[
    "thumbnail",
    "musicThumbnailRenderer",
    "thumbnail",
    "thumbnails",
];
const GREY_OUT: &str = "MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT";

/// Walks nested JSON objects by key without `Value::pointer`'s per-segment `String`
/// allocations.
fn get_path<'v>(mut v: &'v Value, keys: &[&str]) -> Option<&'v Value> {
    for &key in keys {
        v = v.get(key)?;
    }
    Some(v)
}

/// JSON pointer /0 accepts both the first array item and an object key.
fn first_item(items: &Value) -> Option<&Value> {
    items.get(0).or_else(|| items.get("0"))
}

/// Visit in the same order as convert::walk, stopping at the first match.
/// The decoder bounds nesting. Avoid keeping a stack of all the siblings.
pub(super) fn find_first<'v>(root: &'v Value, key: &str) -> Option<&'v Value> {
    match root {
        Value::Object(m) => m.iter().find_map(|(name, v)| {
            if name == key {
                Some(v)
            } else {
                find_first(v, key)
            }
        }),
        Value::Array(a) => a.iter().find_map(|v| find_first(v, key)),
        _ => None,
    }
}

// Sparse or unfamiliar pages can contain many entries we won't keep.
const RESERVE_LIMIT: usize = 512;

/// Applies `f` to the text of `{simpleText}` or `{runs: [{text}]}`, borrowing directly in
/// the common `simpleText` and single-run cases.
fn parse_text<T>(v: &Value, f: impl FnOnce(&str) -> Option<T>) -> Option<T> {
    if let Some(s) = v.get("simpleText").and_then(Value::as_str) {
        return f(s);
    }
    let runs = v.get("runs")?.as_array()?;
    match runs.as_slice() {
        [] => f(""),
        [only] => f(only.get("text").and_then(Value::as_str).unwrap_or_default()),
        _ => f(&text(Some(v))?),
    }
}

/// Tracks from the first page and its continuations, read from raw JSON one row at a
/// time. ytmapi-rs 0.3.3 fails the whole playlist on one row it can't read, such as a
/// collaborative playlist's rows, which have their duration in a flex column and no fixed
/// column. Unavailable (greyed out, deleted) rows and uploads are dropped, but not a video
/// that isn't music, which comes greyed out too (`plain_video`); a row without a duration is
/// kept without one.
///
/// A missing first shelf yields no tracks and marks the playlist cut. A continuation with nothing in
/// it is the end of the list: a mix's last row always offers a next page, and the answer
/// to the last one is empty. Any other continuation that isn't a list of rows is a parse
/// error. A row the service hands out a second time (`Listed`) is left out.
pub fn playlist_tracks(pages: &[String]) -> Result<Vec<Track>, ApiError> {
    let mut paging = PlaylistPaging::default();
    let mut out = Vec::new();
    for raw in pages {
        out.extend(paging.read(raw)?.tracks);
    }
    Ok(out)
}

/// The rows a playlist's pages have listed so far, to tell the ones that come a second
/// time. A mix's continuations go round at its end: asked for what follows its last rows,
/// the service hands some of them out again, as entries it has already listed
/// (`playlistSetVideoId` numbers a list's entries). A row is new when its entry or its
/// video is: a playlist that has a song twice has it as two entries. A mix's row is new
/// only when its video is (`by_video`): going round, the service may number a song it
/// listed already as a new entry, and a mix never means a song twice.
#[derive(Default, Clone)]
struct Listed {
    entries: HashSet<Box<str>>,
    videos: HashSet<Box<str>>,
    by_video: bool,
}

/// The songs a playlist page lists that weren't listed before, each with its entry and
/// added timestamp, and the next page's token (`PlaylistPaging::read`).
#[derive(Debug, PartialEq)]
pub struct PageRows {
    pub tracks: Vec<Track>,
    /// One for each of `tracks` (`Playlist::entries`).
    pub entries: Vec<Option<EntryId>>,
    /// One for each of `tracks` (`Playlist::added`).
    pub added: Vec<Option<u64>>,
    /// The new rows that can't play (`Playlist::gone`).
    pub gone: usize,
    /// Their places among the new rows (`Playlist::gone_at`).
    pub gone_at: Vec<usize>,
    pub token: Option<String>,
}

/// When a row was added to its playlist (`voteSortValue`, Unix seconds), from its
/// `playlistItemData`, if it carries one.
fn added_of_data(data: Option<&Value>) -> Option<u64> {
    let value = data?.get("voteSortValue")?;
    value
        .as_u64()
        .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
        .filter(|&ts| ts > 0)
}

impl Listed {
    /// Notes `(entry, video)` from `playlistItemData` and says whether the row is new.
    fn add_ids(&mut self, entry: Option<&str>, video: Option<&str>) -> bool {
        let (Some(entry), Some(video)) = (entry, video) else {
            return true;
        };
        let new_video = if self.videos.contains(video) {
            false
        } else {
            self.videos.insert(video.into());
            true
        };
        if self.by_video {
            return new_video;
        }
        // Both are noted, whatever the first one says.
        let new_entry = if self.entries.contains(entry) {
            false
        } else {
            self.entries.insert(entry.into());
            true
        };
        new_video || new_entry
    }
}

/// The next-page token of a playlist page (first page or continuation): the last row's
/// continuation item.
fn continuation_token(rows: &[Value]) -> Option<String> {
    get_path(rows.last()?, CONTINUATION_TOKEN)
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// Follows a playlist's pages to the end of its list, a page at a time as they come, the
/// first one included: `read` gives its new songs and the next page's token.
#[derive(Default, Clone)]
pub struct PlaylistPaging {
    shelf: Option<Box<ShowShelf>>,
    show: Option<Arc<ShowRef>>,
    listed: Listed,
    tokens: HashSet<String>,
    empty_pages: usize,
    /// The pages read so far.
    pages: usize,
}

#[derive(Clone, Default)]
struct ShowShelf {
    channel: Option<ArtistRef>,
}

impl PlaylistPaging {
    fn attach_show(&self, track: &mut Track) {
        if let Some(show) = &self.show {
            // A saved show's backing playlist can list the same episodes as
            // plain videos when the show itself is absent from Music.
            if self.shelf.is_none() {
                track.video_type = VideoType::Episode;
            }
            if track.video_type == VideoType::Episode {
                Arc::make_mut(track.episode.get_or_insert_with(Default::default)).show =
                    Some(show.clone());
            }
        }
    }

    /// The songs on `raw` not listed before, as `playlist_tracks` reads them, with their
    /// entries, and the token of the page after it, or `None` at the end of the list. A mix
    /// has no last page: every one ends with a token. Its list ends at an answer with no
    /// rows, or at a page whose rows were all listed before (`Listed`), whose token would
    /// only bring them round again.
    pub fn read(&mut self, raw: &str) -> Result<PageRows, ApiError> {
        self.read_as(raw, false)
    }

    /// `read`; with `signed_in`, a signed-out page (`logged_in`) is `AuthExpired` before
    /// anything else is read from it.
    pub(crate) fn read_as(&mut self, raw: &str, signed_in: bool) -> Result<PageRows, ApiError> {
        let first = self.pages == 0;
        self.pages += 1;
        let v = json(raw)?;
        if signed_in && logged_in_of(&v) == Some(false) {
            return Err(ApiError::AuthExpired);
        }
        if first && no_contents(&v) {
            return Err(ApiError::NotFound);
        }
        self.read_rows(&v, first)
    }

    /// The pages read so far.
    pub(crate) fn pages(&self) -> usize {
        self.pages
    }

    /// `read` once the page is parsed.
    fn read_rows(&mut self, v: &Value, first: bool) -> Result<PageRows, ApiError> {
        check_error(v)?;
        let none = || PageRows {
            tracks: vec![],
            entries: vec![],
            added: vec![],
            gone: 0,
            gone_at: vec![],
            token: None,
        };
        // A plain shelf has its own continuation protocol. Never treat a
        // missing or mismatched continuation as the end of a show.
        let shelf = if first {
            show_shelf(v).filter(|_| v.pointer(PLAYLIST_SHELF).is_none())
        } else if self.shelf.is_some() {
            Some(
                get_path(v, SHELF_CONTINUATION)
                    .ok_or_else(|| ApiError::Parse("missing episode continuation".into()))?,
            )
        } else {
            None
        };
        let rows = match shelf {
            Some(s) => {
                if first {
                    self.shelf = Some(Box::new(ShowShelf {
                        channel: show_channel(v),
                    }));
                }
                s.get("contents")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .ok_or_else(|| ApiError::Parse("missing episode rows".into()))?
            }
            None => match playlist_rows(v) {
                Some(rows) => rows,
                None if first && v.pointer(PLAYLIST_COLUMNS).is_some() => return Ok(none()),
                None if !first && no_contents(v) => return Ok(none()),
                None => {
                    return Err(ApiError::Parse(format!(
                        "playlist page has no rows ({})",
                        layout(v)
                    )));
                }
            },
        };
        let mut tracks = Vec::new();
        let mut entries = Vec::new();
        let mut added = Vec::new();
        let mut gone_at = Vec::new();
        let mut any_new = false;
        let mut any_again = false;
        for (i, row) in rows.iter().enumerate() {
            let multi = row.get("musicMultiRowListItemRenderer");
            let resp = row.get("musicResponsiveListItemRenderer");
            if multi.is_none() && resp.is_none() {
                continue;
            }
            let data = resp.and_then(|r| r.get("playlistItemData"));
            let entry = data
                .and_then(|d| d.get("playlistSetVideoId"))
                .and_then(Value::as_str);
            let video = data.and_then(|d| d.get("videoId")).and_then(Value::as_str);
            if entry.is_some() && video.is_some() && self.listed.videos.is_empty() {
                let rem = (rows.len() - i).min(RESERVE_LIMIT);
                self.listed.videos.reserve(rem);
                if !self.listed.by_video {
                    self.listed.entries.reserve(rem);
                }
            }
            if self.shelf.is_none() && !self.listed.add_ids(entry, video) {
                any_again = true;
                continue;
            }
            any_new = true;
            let track = match (multi, resp) {
                (Some(r), _) => episode(r, Vec::new()),
                (None, Some(r)) => responsive_row(r, data).or_else(|| plain_video(r, data)),
                (None, None) => unreachable!(),
            };
            if track.is_none() {
                gone_at.push(tracks.len() + gone_at.len());
            }
            if let Some(mut track) = track {
                if let Some(state) = &self.shelf {
                    if !self.listed.videos.insert(track.id.0.as_str().into()) {
                        continue;
                    }
                    if track.artists.is_empty() {
                        track.artists.extend(state.channel.clone());
                    }
                }
                self.attach_show(&mut track);
                if tracks.is_empty() {
                    let rem = (rows.len() - i).min(RESERVE_LIMIT);
                    tracks.reserve(rem);
                    entries.reserve(rem);
                    added.reserve(rem);
                }
                tracks.push(track);
                entries.push(
                    entry
                        .filter(|s| !s.is_empty())
                        .map(|s| EntryId(s.to_string())),
                );
                added.push(added_of_data(data));
            }
        }
        let token = if let Some(shelf) = shelf {
            let next = shelf_token_of(shelf);
            if let Some(token) = &next
                && !self.tokens.insert(token.clone())
            {
                return Err(ApiError::Parse("repeated episode continuation".into()));
            }
            if !first && tracks.is_empty() && gone_at.is_empty() {
                None
            } else {
                next
            }
        } else if !any_new && any_again {
            None
        } else {
            if any_new {
                self.empty_pages = 0;
            } else {
                self.empty_pages += 1;
            }
            if self.empty_pages >= 3 {
                None
            } else {
                continuation_token(rows).filter(|t| self.tokens.insert(t.clone()))
            }
        };
        Ok(PageRows {
            tracks,
            entries,
            added,
            gone: gone_at.len(),
            gone_at,
            token,
        })
    }
}

/// A playlist's first page, `raw`, read: the header and its songs, and where the list goes
/// on (`PlaylistRest`), if it does.
pub fn playlist_first(
    raw: &str,
    id: &PlaylistId,
) -> Result<(Playlist, Option<PlaylistRest>), ApiError> {
    first_page(raw, id, false)
}

/// `playlist_first`; with `signed_in`, a signed-out page (`logged_in`) is `AuthExpired`
/// first. The page is parsed once here, and read whole (rows, editable header, the header
/// ytmapi-rs may not read) before ytmapi-rs parses it for the header: one parsed page at a
/// time.
pub(crate) fn first_page(
    raw: &str,
    id: &PlaylistId,
    signed_in: bool,
) -> Result<(Playlist, Option<PlaylistRest>), ApiError> {
    read_first(raw, id, signed_in, None)
}

/// The library card supplies the missing header of a saved show's VL page.
/// Keep the show id for navigation, and the playlist protocol for more rows.
pub(crate) fn saved_show(
    raw: &str,
    card: &PlaylistSummary,
) -> Result<(Playlist, Option<PlaylistRest>), ApiError> {
    read_first(raw, &card.id, false, Some(card))
}

fn read_first(
    raw: &str,
    id: &PlaylistId,
    signed_in: bool,
    card: Option<&PlaylistSummary>,
) -> Result<(Playlist, Option<PlaylistRest>), ApiError> {
    let v = json(raw)?;
    if signed_in && logged_in_of(&v) == Some(false) {
        return Err(ApiError::AuthExpired);
    }
    if no_contents(&v) {
        return Err(ApiError::NotFound);
    }
    let bare = PlaylistId(bare_playlist_id(&id.0).to_string());
    let mut paging = PlaylistPaging {
        pages: 1,
        ..PlaylistPaging::default()
    };
    // A mix (`RD…`: the mixes on Home, radios) lists each song once.
    paging.listed.by_video = bare.0.starts_with("RD");
    let rows = paging.read_rows(&v, true);
    if card.is_some() && (v.pointer(PLAYLIST_SHELF_ROWS).is_none() || !bare.0.starts_with("MPSPPL"))
    {
        return Err(ApiError::NotFound);
    }
    let (editable, saved) = if card.is_some() {
        (false, Some(true))
    } else if super::podcast_playlist(&bare.0) {
        (false, show_saved(&v, &bare))
    } else {
        (editable(&v), saved(&v))
    };
    let header = card
        .cloned()
        .or_else(|| page_header(&v, &bare, rows.as_ref().ok().map(|r| r.tracks.as_slice())));
    let show_order = show_order(&v, &bare).map(Box::new);
    let privacy = privacy(&v, &bare);
    let missing_shelf = playlist_rows(&v).is_none();
    let square = if bare.0.starts_with("MPSP") {
        v.pointer(PLAYLIST_HEADER_ITEM)
            .and_then(|item| item.get("musicResponsiveHeaderRenderer"))
            .and_then(|h| square_cover(h.get("thumbnail")))
    } else {
        None
    };
    let summary = summary_or(v, bare, header)?;
    let PageRows {
        mut tracks,
        entries,
        added,
        gone,
        gone_at,
        token,
    } = rows?;
    if summary.id.0.starts_with("MPSP") {
        let show = Arc::new(ShowRef {
            id: summary.id.clone(),
            title: summary.title.clone(),
            thumbnail: square.or_else(|| card.and_then(|c| c.thumbnail.clone())),
        });
        paging.show = Some(show);
        for track in &mut tracks {
            paging.attach_show(track);
        }
    }
    let rest = token.map(|token| PlaylistRest {
        id: id.clone(),
        paging,
        token,
        songs: None,
    });
    let first = Playlist {
        show_order,
        from_show_card: card.is_some(),
        summary,
        tracks,
        pages: 1,
        missing_shelf,
        entries,
        added,
        gone,
        gone_at,
        editable,
        privacy,
        saved,
    };
    Ok((first, rest))
}

/// Only an explicit status settles an edit. A missing status leaves it unknown.
pub fn edit_outcome(raw: &str, what: &str) -> Result<(), ApiError> {
    let v = json(raw)?;
    match edit_status(&v, what)? {
        "STATUS_SUCCEEDED" => Ok(()),
        status => Err(ApiError::edit_refused(what, status)),
    }
}

fn edit_status<'a>(v: &'a Value, what: &str) -> Result<&'a str, ApiError> {
    check_error(v)?;
    v.get("status")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::Parse(format!("no status for {what}")))
}

/// A duplicate refusal offers to add the songs anyway. Without a status the
/// presence of that option alone cannot confirm a duplicate.
pub fn added(raw: &str) -> Result<Added, ApiError> {
    let v = json(raw)?;
    match edit_status(&v, "add")? {
        "STATUS_SUCCEEDED" => {}
        _ if find_first(&v, "dedupeOption").is_some() => return Ok(Added::There),
        status => return Err(ApiError::edit_refused("add", status)),
    }
    let results = v.get("playlistEditResults").and_then(Value::as_array);
    let results = results.ok_or_else(|| ApiError::Parse("no entries for what was added".into()))?;
    let entry = |result: &Value| {
        let of = result.get("playlistEditVideoAddedResultData")?;
        let field = |name: &str| Some(of.get(name)?.as_str()?.to_owned());
        Some(PlaylistRemove {
            entry: EntryId(field("setVideoId")?),
            track: TrackId(field("videoId")?),
        })
    };
    Ok(Added::Entries(results.iter().filter_map(entry).collect()))
}

/// The playlists that have the song asked about (`YtMusic::playlists_with`): `ALL`. Any other
/// word, and an option without an id or a word, says nothing.
pub fn playlists_with(raw: &str) -> Result<Vec<PlaylistId>, ApiError> {
    let v = json(raw)?;
    check_error(&v)?;
    let lists = find_first(&v, "addToPlaylistRenderer")
        .and_then(|r| r.get("playlists")?.as_array())
        .ok_or_else(|| ApiError::Parse("no playlists to add to".into()))?;
    let one = |list: &Value| {
        let option = list.get("playlistAddToOptionRenderer")?;
        let id = option
            .get("playlistId")?
            .as_str()
            .filter(|id| !id.is_empty())?;
        (option.get("containsSelectedVideos")?.as_str()? == "ALL")
            .then(|| PlaylistId(id.to_owned()))
    };
    Ok(lists.iter().filter_map(one).collect())
}

/// Whether a playlist's first page says it's in the library (its header's save toggle);
/// `None` without the toggle (the account's own, Liked songs, signed out).
pub fn playlist_saved(raw: &str) -> Option<bool> {
    saved(&json(raw).ok()?)
}

fn saved(first_page: &Value) -> Option<bool> {
    let item = first_page.pointer(PLAYLIST_HEADER_ITEM)?;
    super::library::header_save(item.pointer("/musicResponsiveHeaderRenderer/buttons"))
        .map(|(saved, _)| saved)
}

/// A missing toggle, a different list or a guest page cannot disprove a save.
pub(crate) fn saved_by_account(raw: &str, id: &PlaylistId) -> Result<Option<bool>, ApiError> {
    let page = json(raw)?;
    check_error(&page)?;
    if super::signed_out_of(&page) {
        return Err(ApiError::AuthExpired);
    }
    Ok(explicit_save(&page, bare_playlist_id(&id.0)))
}

fn privacy(page: &Value, id: &PlaylistId) -> Option<crate::PlaylistPrivacy> {
    let edit = details::editor(page, id)?;
    match edit.get("privacy")?.as_str()? {
        "PRIVATE" => Some(crate::PlaylistPrivacy::Private),
        "PUBLIC" => Some(crate::PlaylistPrivacy::Public),
        "UNLISTED" => Some(crate::PlaylistPrivacy::Unlisted),
        _ => None,
    }
}

/// A playlist's first page has the editable header: the account may edit the playlist
/// (its own, or one it collaborates on).
fn editable(first_page: &Value) -> bool {
    first_page
        .pointer(PLAYLIST_HEADER_ITEM)
        .is_some_and(|item| {
            item.get("musicEditablePlaylistDetailHeaderRenderer")
                .is_some()
        })
}

/// Where a playlist read so far goes on (`playlist_first`): the next page's token, and the
/// rows listed so far, so the pages after leave out the ones they hand out again. Read on
/// with `YtMusic::playlist_rest`, or a page at a time with `read`.
#[derive(Clone)]
pub struct PlaylistRest {
    id: PlaylistId,
    paging: PlaylistPaging,
    token: String,
    /// Only of the liked videos: the liked songs, where all of them are known.
    pub(crate) songs: Option<SongIds>,
}

impl PlaylistRest {
    /// Where the liked videos go on (`YtMusic::liked_videos`).
    pub(crate) fn of_videos(pages: usize, token: String, songs: Option<SongIds>) -> Self {
        Self {
            id: PlaylistId(super::LIKED_VIDEOS.into()),
            paging: PlaylistPaging {
                pages,
                ..PlaylistPaging::default()
            },
            token,
            songs,
        }
    }

    pub fn id(&self) -> &PlaylistId {
        &self.id
    }

    pub(crate) fn query_id(&self) -> PlaylistId {
        if self.paging.show.is_some() && self.paging.shelf.is_none() {
            PlaylistId(super::saved_playlist_id(&self.id.0).into())
        } else {
            self.id.clone()
        }
    }

    /// The pages read so far, the first included.
    pub fn pages(&self) -> usize {
        self.paging.pages
    }

    /// What the next page is asked for with.
    pub fn token(&self) -> &str {
        &self.token
    }

    /// Reads `raw`, the answer to `token`: its new songs with their entries
    /// (`PlaylistPaging::read`), and where the list goes on after it, if it does.
    pub fn read(mut self, raw: &str) -> Result<(PageRows, Option<PlaylistRest>), ApiError> {
        let rows = self
            .paging
            .read_as(raw, super::account_playlist(&self.id.0))?;
        let next = rows
            .token
            .clone()
            .map(|token| PlaylistRest { token, ..self });
        Ok((rows, next))
    }
}

impl std::fmt::Debug for PlaylistRest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlaylistRest")
            .field("id", &self.id)
            .field("pages", &self.pages())
            .finish_non_exhaustive()
    }
}

/// A first page's track shelf rows, or the rows a continuation page appends.
fn playlist_rows(v: &Value) -> Option<&[Value]> {
    v.pointer(PLAYLIST_SHELF_ROWS)
        .or_else(|| v.pointer(APPENDED_ROWS))
        .or_else(|| show_shelf(v)?.get("contents"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
}

/// One playlist row: a song, video or episode. `None` for anything else (the
/// continuation item), and for rows that can't play.
pub(super) fn playlist_row(item: &Value) -> Option<Track> {
    if let Some(r) = item.get("musicMultiRowListItemRenderer") {
        return episode(r, Vec::new());
    }
    let r = item.get("musicResponsiveListItemRenderer")?;
    responsive_row(r, r.get("playlistItemData"))
}

fn responsive_row(r: &Value, data: Option<&Value>) -> Option<Track> {
    if greyed_out(r) {
        return None;
    }
    listed_song(r, data)
}

/// A video that isn't music, as a playlist lists it: greyed out, since YouTube Music doesn't
/// play it, though it plays. A song that is gone or isn't available here is greyed out as well,
/// but it links to its artist or album, and its picture is a cover. A video that is gone has
/// no name or length. Whatever is in doubt stays out.
fn plain_video(r: &Value, data: Option<&Value>) -> Option<Track> {
    let linked = |run: &Value| get_path(run, &["navigationEndpoint", "browseEndpoint"]).is_some();
    if !greyed_out(r) || flex_columns(r).any(|c| runs_of(Some(c)).iter().any(linked)) {
        return None;
    }
    let mut video = listed_song(r, data)?;
    let still = video.thumbnail.as_deref()?.contains("ytimg.com/vi/");
    if !still || video.artists.is_empty() || video.duration.is_none() {
        return None;
    }
    video.video_type = VideoType::UserVideo;
    Some(video)
}

fn listed_song(r: &Value, data: Option<&Value>) -> Option<Track> {
    let flex = r.get("flexColumns").and_then(Value::as_array)?;
    let col0_runs = runs_of(flex.first().and_then(flex_column_text));
    let title = col0_runs.first()?.get("text")?.as_str()?;
    if title == "Song deleted" {
        return None;
    }
    let watch = get_path(r, PLAY_WATCH_KEYS);
    let id = watch
        .and_then(|w| w.get("videoId"))
        .or_else(|| data.and_then(|d| d.get("videoId")))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())?;
    let kind = watch
        .and_then(|w| get_path(w, MUSIC_VIDEO_TYPE_KEYS))
        .or_else(|| {
            col0_runs.first().and_then(|run| {
                get_path(run, &["navigationEndpoint", "watchEndpoint"])
                    .and_then(|w| get_path(w, MUSIC_VIDEO_TYPE_KEYS))
            })
        })
        .and_then(Value::as_str)
        .unwrap_or_default();
    // Uploads play from the owner's locker, which the stream resolver can't reach.
    if kind.ends_with("PRIVATELY_OWNED_TRACK") {
        return None;
    }
    let video_type = if col0_runs
        .first()
        .and_then(browse_target)
        .is_some_and(|(page, _)| page.strip_prefix("MPED") == Some(id))
    {
        VideoType::Episode
    } else {
        video_type(kind)
    };
    let col1 = flex.get(1).and_then(flex_column_text);
    let col1_runs = runs_of(col1);
    let (mut artists, _) = byline(col1_runs);
    let episode =
        (video_type == VideoType::Episode).then(|| episode_byline(col1_runs, &mut artists));
    if artists.is_empty()
        && episode.is_none()
        && let Some(name) = col1_runs
            .first()
            .and_then(|run| run.get("text"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        artists.push(ArtistRef {
            id: None,
            name: name.to_string(),
        });
    }
    let extra_skip = usize::from(col1.is_none());
    let tail_cols = || {
        flex.get(2..)
            .unwrap_or_default()
            .iter()
            .filter_map(flex_column_text)
            .skip(extra_skip)
    };
    let album = match video_type {
        VideoType::Song => tail_cols().find_map(|c| {
            runs_of(Some(c)).iter().find_map(|run| {
                let (id, page) = browse_target(run)?;
                (page == "MUSIC_PAGE_TYPE_ALBUM" || id.starts_with("MPRE")).then(|| AlbumRef {
                    id: AlbumId(id.to_string()),
                    title: run
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                })
            })
        }),
        _ => None,
    };
    let parse_len = if video_type == VideoType::Episode {
        episode_length
    } else {
        parse_duration
    };
    let duration = fixed_duration(r, parse_len).or_else(|| flex_duration(tail_cols(), parse_len));
    let video_type = if duration.is_none() && super::live_badge(r) {
        VideoType::Live
    } else {
        video_type
    };
    let rating = row_like(r);
    Some(Track {
        id: TrackId(id.to_string()),
        title: title.to_string(),
        artists,
        album,
        duration,
        video_type,
        thumbnail: best_raw(get_path(r, ROW_THUMBNAIL_KEYS)),
        like: rating.unwrap_or(LikeStatus::Indifferent),
        like_known: rating.is_some(),
        episode,
        counterpart: None,
        explicit: super::explicit::has_explicit_badge(r, "badges"),
        library: super::library::row_library(r),
    })
}

/// A podcast show's channel, as its header names it under its title: its episodes' artist.
fn show_channel(first_page: &Value) -> Option<ArtistRef> {
    let run = first_page
        .pointer(PLAYLIST_HEADER_ITEM)?
        .pointer(SHOW_CHANNEL)?;
    let (id, page) = browse_target(run)?;
    (page == "MUSIC_PAGE_TYPE_USER_CHANNEL" || page == "MUSIC_PAGE_TYPE_ARTIST").then(|| {
        ArtistRef {
            id: Some(ArtistId(id.to_string())),
            name: run
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        }
    })
}

/// A podcast episode's row on a show, channel or playlist. The play button can
/// supply a missing type, but only for the same recording as the tap target.
pub(super) fn episode(r: &Value, artists: Vec<ArtistRef>) -> Option<Track> {
    if greyed_out(r) {
        return None;
    }
    let tap = get_path(r, &["onTap", "watchEndpoint"]);
    let (id, kind) = if let Some(tap_id) = tap
        .and_then(|w| w.get("videoId"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        let kind = tap
            .and_then(|w| get_path(w, MUSIC_VIDEO_TYPE_KEYS))
            .and_then(Value::as_str)
            .or_else(|| {
                let play = get_path(r, PLAY_WATCH_KEYS)?;
                (play.get("videoId").and_then(Value::as_str) == Some(tap_id))
                    .then(|| get_path(play, MUSIC_VIDEO_TYPE_KEYS)?.as_str())
                    .flatten()
            });
        (tap_id, kind)
    } else {
        let play = get_path(r, PLAY_WATCH_KEYS)?;
        let play_id = play.get("videoId")?.as_str().filter(|s| !s.is_empty())?;
        let kind = get_path(play, MUSIC_VIDEO_TYPE_KEYS).and_then(Value::as_str);
        (play_id, kind)
    };
    let title = runs_of(r.get("title")).first()?.get("text")?.as_str()?;
    // Read the entire label. A run can contain only the hours or omit "left".
    let length = get_path(
        r,
        &[
            "playbackProgress",
            "musicPlaybackProgressRenderer",
            "durationText",
        ],
    )
    .and_then(|t| parse_text(t, episode_length));
    Some(Track {
        id: TrackId(id.to_string()),
        title: title.to_string(),
        artists,
        album: None,
        duration: length,
        video_type: kind.map_or(VideoType::Episode, video_type),
        thumbnail: square_cover(r.get("thumbnail"))
            .or_else(|| best_raw(get_path(r, ROW_THUMBNAIL_KEYS))),
        like: LikeStatus::Indifferent,
        like_known: false,
        episode: kind
            .is_none_or(|k| video_type(k) == VideoType::Episode)
            .then(|| {
                Arc::new(EpisodeRef {
                    date: episode_date(r),
                    show: linked_show(runs_of(r.get("subtitle"))),
                })
            }),
        counterpart: None,
        explicit: false,
        library: None,
    })
}

/// Episode labels may have a leading bullet. Only accept a clock with minutes
/// and seconds or a full length in words, never a bare number.
pub(super) fn episode_length(label: &str) -> Option<Duration> {
    let label = label.trim();
    let label = label.strip_prefix('•').unwrap_or(label).trim_start();
    let Some((first, rest)) = label.split_once(':') else {
        return parse_spoken_duration(label);
    };
    if !first.bytes().all(|b| b.is_ascii_digit())
        || !rest
            .split(':')
            .all(|part| matches!(part.as_bytes(), [b'0'..=b'5', b'0'..=b'9']))
    {
        return None;
    }
    parse_duration(label)
}

fn fixed_duration(r: &Value, parse: fn(&str) -> Option<Duration>) -> Option<Duration> {
    let fixed = first_item(r.get("fixedColumns")?)?;
    let t = get_path(
        fixed,
        &["musicResponsiveListItemFixedColumnRenderer", "text"],
    )?;
    parse_text(t, parse)
}

fn flex_duration<'a>(
    cols: impl Iterator<Item = &'a Value>,
    parse: fn(&str) -> Option<Duration>,
) -> Option<Duration> {
    cols.into_iter().find_map(|c| match runs_of(Some(c)) {
        [run] if run.get("navigationEndpoint").is_none() => {
            run.get("text").and_then(Value::as_str).and_then(parse)
        }
        _ => None,
    })
}

/// The fixed column's length, else a flex column after the artists that reads as one
/// and links nowhere (collaborative playlists).
pub(super) fn row_duration(r: &Value, kind: VideoType) -> Option<Duration> {
    let parse = if kind == VideoType::Episode {
        episode_length
    } else {
        parse_duration
    };
    fixed_duration(r, parse).or_else(|| flex_duration(flex_columns(r).skip(2), parse))
}

pub(super) fn row_like(r: &Value) -> Option<LikeStatus> {
    let status = get_path(r, &["menu", "menuRenderer", "topLevelButtons"])
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find_map(|b| get_path(b, &["likeButtonRenderer", "likeStatus"]))
        .and_then(Value::as_str);
    match status {
        Some("LIKE") => Some(LikeStatus::Like),
        Some("DISLIKE") => Some(LikeStatus::Dislike),
        Some("INDIFFERENT") => Some(LikeStatus::Indifferent),
        _ => None,
    }
}

pub(super) fn greyed_out(r: &Value) -> bool {
    r.get("musicItemRendererDisplayPolicy")
        .and_then(Value::as_str)
        == Some(GREY_OUT)
}

fn flex_column_text(col: &Value) -> Option<&Value> {
    get_path(col, &["musicResponsiveListItemFlexColumnRenderer", "text"])
}

/// A list row's flex column `i`: its `text`.
pub(super) fn flex_column(r: &Value, i: usize) -> Option<&Value> {
    flex_column_text(r.get("flexColumns")?.get(i)?)
}

/// Every flex column's `text`, in order.
fn flex_columns(r: &Value) -> impl Iterator<Item = &Value> {
    r.get("flexColumns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(flex_column_text)
}

pub(super) fn runs_of(t: Option<&Value>) -> &[Value] {
    t.and_then(|t| t.get("runs"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

pub(super) fn first_run_text(t: Option<&Value>) -> Option<String> {
    runs_of(t)
        .first()?
        .get("text")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// The header of a playlist's first page. `id` may carry the `VL` prefix.
///
/// ytmapi-rs 0.3.3 needs an author (strapline or facepile), which auto
/// playlists like Liked Music (`LM`) don't have. A header it can't parse is
/// read from the raw JSON instead.
pub fn playlist_summary(first_page: &str, id: &PlaylistId) -> Result<PlaylistSummary, ApiError> {
    let v = json(first_page)?;
    if no_contents(&v) {
        return Err(ApiError::NotFound);
    }
    let id = PlaylistId(bare_playlist_id(&id.0).to_string());
    let header = page_header(&v, &id, None);
    summary_or(v, id, header)
}

/// Prefers `header`, already extracted from the parsed page (`page_header`), avoiding a
/// second parse in ytmapi-rs; falls back to ytmapi-rs on `v` only when `header` is `None`.
/// `id` is bare.
fn summary_or(
    v: Value,
    id: PlaylistId,
    header: Option<PlaylistSummary>,
) -> Result<PlaylistSummary, ApiError> {
    check_error(&v)?;
    if let Some(summary) = header {
        return Ok(summary);
    }
    let q = GetPlaylistDetailsQuery::new(PlaylistID::from_raw(""));
    let d: GetPlaylistDetails = process_value(v, &q)?;
    Ok(PlaylistSummary {
        id,
        title: d.title,
        author: non_empty(d.author),
        count: parse_count(&d.track_count_text),
        views: None,
        avatar: None,
        thumbnail: best(&d.thumbnails),
        web_only: false,
        owned: false,
    })
}

/// The header of a playlist's first page, or a fallback for an automatic episode
/// list or an album (reusing `built` tracks when already parsed).
/// `id` is bare.
fn page_header(v: &Value, id: &PlaylistId, built: Option<&[Track]>) -> Option<PlaylistSummary> {
    raw_playlist_header(v, id.clone())
        .or_else(|| episode_list_header(v, id, built))
        .or_else(|| album_playlist_header(v, id.clone(), built))
}

/// The automatic feeds can have a shelf of episodes without a playlist header.
fn episode_list_header(
    v: &Value,
    id: &PlaylistId,
    built: Option<&[Track]>,
) -> Option<PlaylistSummary> {
    let title = match id.0.as_str() {
        "RDPN" => "New episodes",
        "SE" => "Episodes for later",
        _ => return None,
    };
    let rows = playlist_rows(v)?;
    let thumbnail = match built {
        Some(tracks) => tracks.iter().find_map(|t| t.thumbnail.clone()),
        None => rows
            .iter()
            .filter_map(playlist_row)
            .find_map(|t| t.thumbnail),
    };
    Some(PlaylistSummary {
        id: id.clone(),
        title: title.into(),
        author: None,
        count: None,
        views: None,
        avatar: None,
        thumbnail,
        web_only: false,
        owned: false,
    })
}

/// A fresh check before changing a playlist. An editable header also appears
/// for collaborators. Only a Delete command for this very ID proves ownership.
pub fn playlist_head(raw: &str, id: &PlaylistId) -> Result<PlaylistSummary, ApiError> {
    checked_head(raw, id).map(|(row, _)| row)
}

fn checked_head(raw: &str, id: &PlaylistId) -> Result<(PlaylistSummary, Value), ApiError> {
    let v = json(raw)?;
    check_error(&v)?;
    if super::signed_out_of(&v) {
        return Err(ApiError::AuthExpired);
    }
    if no_contents(&v) {
        return Err(ApiError::NotFound);
    }
    let id = PlaylistId(bare_playlist_id(&id.0).to_owned());
    let unknown = || ApiError::Parse("unrecognised playlist header".into());
    let item = v.pointer(PLAYLIST_HEADER_ITEM).ok_or_else(unknown)?;
    let row = raw_playlist_header(&v, id).ok_or_else(unknown)?;
    if row.owned || (!editable(&v) && find_first(item, "deletePlaylistEndpoint").is_none()) {
        Ok((row, v))
    } else {
        Err(unknown())
    }
}

/// The header ytmapi-rs reads (plain, or inside the editable header of an
/// owned playlist), with the author optional. `None` without a title.
fn raw_playlist_header(v: &Value, id: PlaylistId) -> Option<PlaylistSummary> {
    let item = v.pointer(PLAYLIST_HEADER_ITEM)?;
    let (h, owned) = if let Some(header) = item.get("musicResponsiveHeaderRenderer") {
        (header, false)
    } else {
        let edit = item.get("musicEditablePlaylistDetailHeaderRenderer")?;
        let command = find_first(edit, "deletePlaylistEndpoint");
        let matches = |value: &Value| value.as_str() == Some(id.0.as_str());
        let ours = command
            .and_then(|cmd| cmd.get("playlistId"))
            .is_some_and(matches)
            && edit.get("playlistId").is_none_or(matches);
        (edit.pointer("/header/musicResponsiveHeaderRenderer")?, ours)
    };
    // A name used for confirmation must be complete, including spaces and styled text.
    let title = details::complete(h.get("title")?)?;
    if title.trim().is_empty() {
        return None;
    }
    let author = text(h.get("straplineTextOne"))
        .or_else(|| {
            h.pointer("/facepile/avatarStackViewModel/text/content")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .and_then(non_empty);
    // `[views •] 41 songs • 2 hours`: the count is third from the end, as
    // ytmapi-rs reads it.
    let count = h
        .pointer("/secondSubtitle/runs")
        .and_then(Value::as_array)
        .and_then(|runs| runs.iter().rev().nth(2))
        .and_then(|run| run.get("text").and_then(Value::as_str))
        .and_then(parse_count);
    Some(PlaylistSummary {
        id,
        title,
        author,
        count,
        views: None,
        avatar: None,
        thumbnail: best_raw(h.pointer(ROW_THUMBNAILS)),
        web_only: false,
        owned,
    })
}

/// An album's own playlist (`OLAK5uy_…`, as a pasted link opens it) has no header, only
/// rows: its title, artists and cover are its album's, read from the rows. `None` unless
/// every row with an album is from the same one.
fn album_playlist_header(
    v: &Value,
    id: PlaylistId,
    built: Option<&[Track]>,
) -> Option<PlaylistSummary> {
    let parsed;
    let tracks: &[Track] = match built {
        Some(tracks) => tracks,
        None => {
            parsed = playlist_rows(v)?
                .iter()
                .filter_map(playlist_row)
                .collect::<Vec<_>>();
            &parsed
        }
    };
    let first = tracks.first()?;
    let album = first.album.as_ref()?;
    if tracks
        .iter()
        .filter_map(|t| t.album.as_ref())
        .any(|a| a.id != album.id)
    {
        return None;
    }
    let artists: Vec<&str> = first.artists.iter().map(|a| a.name.as_str()).collect();
    let count = v
        .pointer(PLAYLIST_SHELF)
        .and_then(|shelf| shelf.get("collapsedItemCount"))
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(tracks.len() as u32);
    Some(PlaylistSummary {
        id,
        title: album.title.clone(),
        author: non_empty(artists.join(", ")),
        count: Some(count),
        views: None,
        avatar: None,
        thumbnail: first.thumbnail.clone(),
        web_only: false,
        owned: false,
    })
}

/// Library playlists from raw JSON (first page, then grid continuations).
/// Liked Music and the two automatic episode lists have their own views.
pub fn library_playlists(pages: &[String]) -> Result<Vec<PlaylistSummary>, ApiError> {
    pages_items(pages, library_playlists_page)
}

/// The library's podcasts, including automatic episode lists when offered.
pub fn library_podcasts(pages: &[String]) -> Result<Vec<PlaylistSummary>, ApiError> {
    pages_items(pages, library_podcasts_page)
}

/// Library albums from raw JSON (first page, then grid continuations).
pub fn library_albums(pages: &[String]) -> Result<Vec<AlbumSummary>, ApiError> {
    pages_items(pages, library_albums_page)
}

/// Page `index` of the library's playlists (`library_playlists`), parsed once.
pub(crate) fn library_playlists_page(raw: &str, index: usize) -> Page<Vec<PlaylistSummary>> {
    grid_page(raw, index == 0, |item| library_playlist(item, false))
}

pub(crate) fn library_podcasts_page(raw: &str, index: usize) -> Page<Vec<PlaylistSummary>> {
    let mut unknown = 0;
    let page = grid_page(raw, index == 0, |item| {
        let row = library_playlist(item, true);
        // A creation tile has a title with no destination.
        let tile = item
            .get("musicTwoRowItemRenderer")
            .is_some_and(|r| r.get("title").is_some() && find_first(r, "browseEndpoint").is_none());
        if row.is_none() && !tile {
            unknown += 1;
        }
        row
    });
    if unknown != 0 {
        log::warn!("ytm: {unknown} unrecognised podcast grid entries");
    }
    page
}

/// Page `index` of the library's albums (`library_albums`), parsed once.
pub(crate) fn library_albums_page(raw: &str, index: usize) -> Page<Vec<AlbumSummary>> {
    grid_page(raw, index == 0, library_album)
}

/// The items of every page, each read by `page` (its raw JSON and its index).
fn pages_items<T>(
    pages: &[String],
    page: impl Fn(&str, usize) -> Page<Vec<T>>,
) -> Result<Vec<T>, ApiError> {
    let mut out = Vec::new();
    for (i, raw) in pages.iter().enumerate() {
        out.extend(page(raw, i).items?);
    }
    Ok(out)
}

/// A grid page, parsed once: its items, each converted by `f`, and the next page's token.
/// A first page without a grid is an empty library.
fn grid_page<T>(raw: &str, first: bool, f: impl FnMut(&Value) -> Option<T>) -> Page<Vec<T>> {
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return Page::not_json();
    };
    let items = check_error(&v).and_then(|()| {
        let grid = if first {
            first_grid(&v)
        } else {
            v.pointer(GRID_CONTINUATION)
        };
        let Some(grid) = grid else {
            if first {
                return Ok(Vec::new());
            }
            return Err(ApiError::Parse("library continuation has no grid".into()));
        };
        let items = grid
            .get("items")
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        Ok(items.filter_map(f).collect())
    });
    Page {
        logged_in: logged_in_of(&v),
        items,
        token: grid_token(&v),
    }
}

/// The grid's next-page token from a parsed first page or continuation page.
pub(super) fn grid_token(v: &Value) -> Option<String> {
    let grid = v.pointer(GRID_CONTINUATION).or_else(|| first_grid(v))?;
    grid.pointer("/continuations/0/nextContinuationData/continuation")
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn first_grid(v: &Value) -> Option<&Value> {
    first_in_section(v, "gridRenderer")
}

/// The first `renderer` in a library page's section list.
fn first_in_section<'v>(v: &'v Value, renderer: &str) -> Option<&'v Value> {
    let tabs = get_path(
        v,
        &["contents", "singleColumnBrowseResultsRenderer", "tabs"],
    )?;
    let tab0 = first_item(tabs)?;
    let section = get_path(tab0, &["tabRenderer", "content", "sectionListRenderer"])?;
    find_first(section, renderer)
}

fn library_playlist(item: &Value, podcasts: bool) -> Option<PlaylistSummary> {
    let r = item.get("musicTwoRowItemRenderer")?;
    let (browse, _) = runs_of(r.get("title"))
        .first()
        .and_then(browse_target)
        .or_else(|| browse_target(r))?;
    let id = bare_playlist_id(browse);
    // The creation tile has no show id. Identify the automatic lists by id, since
    // their titles are localized and a show can have the same title.
    let runs = runs_of(r.get("subtitle"));
    let (author, count) = if podcasts {
        if !super::podcast_playlist(browse) {
            return None;
        }
        let channel = if id.starts_with(super::SHOW) {
            super::home::card_author(runs)
                .or_else(|| first_run_text(r.get("subtitle")).and_then(non_empty))
        } else {
            None
        };
        (channel, None)
    } else {
        if !browse.starts_with("VL")
            || super::account_playlist(browse)
            || super::podcast_playlist(browse)
        {
            return None;
        }
        playlist_byline(runs)
    };
    Some(PlaylistSummary {
        id: PlaylistId(id.to_string()),
        title: text(r.get("title")).and_then(non_empty)?,
        author,
        count,
        views: None,
        avatar: None,
        thumbnail: best_raw(r.pointer(CARD_THUMBNAILS)),
        web_only: false,
        owned: !podcasts && !has_library_toggle(r),
    })
}

/// Subtitles vary: `Author • 12 tracks`, `12 tracks`, `Auto playlist`, ...
fn playlist_byline(runs: &[Value]) -> (Option<String>, Option<u32>) {
    let values: Vec<&Value> = runs.iter().step_by(2).collect();
    let starts_with_digit = |t: &str| t.chars().next().is_some_and(|c| c.is_ascii_digit());
    let count = values
        .iter()
        .map(|run| run_text(run))
        .find(|t| starts_with_digit(t))
        .and_then(parse_count);
    let author = values
        .iter()
        .find(|run| browse_target(run).is_some())
        .or_else(|| (values.len() == 2).then(|| values.first()).flatten())
        .map(|run| run_text(run))
        .filter(|t| !starts_with_digit(t))
        .and_then(|t| non_empty(t.to_string()));
    (author, count)
}

/// Playlist ids targeted by Save/Remove-from-library toggles in a card's menu.
fn menu_like_playlist_ids(r: &Value) -> impl Iterator<Item = &str> {
    r.pointer("/menu/menuRenderer/items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| item.get("toggleMenuServiceItemRenderer"))
        .flat_map(|t| ["defaultServiceEndpoint", "toggledServiceEndpoint"].map(|side| t.get(side)))
        .filter_map(|side| side?.pointer("/likeEndpoint/target/playlistId")?.as_str())
}

/// The item's menu saves the playlist to the library or removes it from there ("Remove
/// playlist from library"): someone else's playlist. The account's own have no such toggle
/// (their menu deletes them instead).
fn has_library_toggle(r: &Value) -> bool {
    menu_like_playlist_ids(r).next().is_some()
}

/// The library's songs from the pages of its list (the recorded fixtures).
pub fn library_songs(pages: &[String]) -> Result<Vec<Track>, ApiError> {
    pages_items(pages, library_songs_page)
}

/// The library's artists (the account's subscriptions) from the pages of their list: a
/// first page, then shelf continuations. A row that opens no artist is left out.
pub fn library_subscriptions(pages: &[String]) -> Result<Vec<ArtistSummary>, ApiError> {
    pages_items(pages, library_subscriptions_page)
}

/// The library shelf of a page (the songs, the subscriptions): a continuation's shelf or
/// the first page's.
fn find_shelf(v: &Value) -> Option<&Value> {
    get_path(v, SHELF_CONTINUATION).or_else(|| first_in_section(v, "musicShelfRenderer"))
}

/// Page `index` of the library's songs (`YtMusic::library_songs`): each row read as a
/// playlist's (`playlist_row`), so with its library tokens; the "Shuffle all" row has no
/// song and is left out.
pub(crate) fn library_songs_page(raw: &str, _index: usize) -> Page<Vec<Track>> {
    shelf_page(raw, "library songs", playlist_row)
}

/// Page `index` of the artists the account subscribes to (`YtMusic::library_subscriptions`),
/// read from each row: the artist page it opens, its name and photo.
pub(crate) fn library_subscriptions_page(raw: &str, _index: usize) -> Page<Vec<ArtistSummary>> {
    shelf_page(raw, "library subscriptions", subscription_row)
}

/// A library shelf page (`what` names it in an error), parsed once: its rows, each read by
/// `f` (a row it gives nothing for is left out), and the next page's token (`shelf_token_of`).
fn shelf_page<T>(raw: &str, what: &str, f: impl Fn(&Value) -> Option<T>) -> Page<Vec<T>> {
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return Page::not_json();
    };
    let shelf = find_shelf(&v);
    let items = check_error(&v).and_then(|()| {
        let rows = match shelf
            .and_then(|s| s.get("contents"))
            .and_then(Value::as_array)
        {
            Some(rows) => rows.as_slice(),
            None if no_contents(&v) || first_in_section(&v, "messageRenderer").is_some() => &[],
            None => {
                return Err(ApiError::Parse(format!(
                    "{what} in an unknown layout ({})",
                    layout(&v)
                )));
            }
        };
        let mut out = Vec::with_capacity(rows.len().min(RESERVE_LIMIT));
        out.extend(rows.iter().filter_map(f));
        Ok(out)
    });
    Page {
        logged_in: logged_in_of(&v),
        items,
        token: shelf.and_then(shelf_token_of),
    }
}

/// One artist row of the subscriptions: `None` for a row that opens no artist.
fn subscription_row(item: &Value) -> Option<ArtistSummary> {
    let r = item.get("musicResponsiveListItemRenderer")?;
    let id = get_path(r, &["navigationEndpoint", "browseEndpoint", "browseId"])
        .and_then(Value::as_str)
        .filter(|id| id.starts_with("UC"))?;
    Some(ArtistSummary {
        id: ArtistId(id.to_string()),
        name: first_run_text(flex_column(r, 0))?,
        thumbnail: best_raw(get_path(r, ROW_THUMBNAIL_KEYS)),
    })
}

fn shelf_token_of(shelf: &Value) -> Option<String> {
    first_item(shelf.get("continuations")?)
        .and_then(|c| get_path(c, &["nextContinuationData", "continuation"]))
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// Subtitle `Album • Artist • 1997`; the type word comes first.
pub(super) fn library_album(item: &Value) -> Option<AlbumSummary> {
    let r = item.get("musicTwoRowItemRenderer")?;
    let id = r
        .pointer("/title/runs/0/navigationEndpoint/browseEndpoint/browseId")
        .or_else(|| r.pointer("/navigationEndpoint/browseEndpoint/browseId"))
        .and_then(Value::as_str)
        .filter(|id| id.starts_with("MPRE"))?;
    let runs = r
        .pointer("/subtitle/runs")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let values: Vec<&Value> = runs.iter().step_by(2).collect();
    let is_year = |t: &str| t.len() == 4 && t.chars().all(|c| c.is_ascii_digit());
    let year = values
        .iter()
        .map(|r| run_text(r))
        .find(|t| is_year(t))
        .map(str::to_string);
    let mut artists: Vec<ArtistRef> = values
        .iter()
        .filter_map(|run| {
            let (id, page) = browse_target(run)?;
            (page == "MUSIC_PAGE_TYPE_ARTIST" || id.starts_with("UC")).then(|| ArtistRef {
                id: Some(ArtistId(id.to_string())),
                name: run_text(run).to_string(),
            })
        })
        .collect();
    if artists.is_empty() {
        artists = values
            .iter()
            .skip(1)
            .map(|r| run_text(r))
            .filter(|t| !t.trim().is_empty() && !is_year(t))
            .map(|name| ArtistRef {
                id: None,
                name: name.to_string(),
            })
            .collect();
    }
    Some(AlbumSummary {
        id: AlbumId(id.to_string()),
        title: text(r.get("title")).unwrap_or_default(),
        artists,
        year,
        thumbnail: best_raw(r.pointer(CARD_THUMBNAILS)),
        single: values.first().is_some_and(|r| run_text(r) == super::SINGLE),
        list: saved_list(r),
    })
}

/// What Save in the menu of an album's card names.
fn saved_list(card: &Value) -> Option<PlaylistId> {
    menu_like_playlist_ids(card)
        .find(|id| id.starts_with("OLAK5uy_"))
        .map(|id| PlaylistId(id.to_string()))
}

pub(super) fn episode_byline(runs: &[Value], artists: &mut Vec<ArtistRef>) -> Arc<EpisodeRef> {
    artists.retain(|a| a.id.is_some());
    let show = linked_show(runs);
    let date = runs
        .iter()
        .take_while(|r| browse_target(r).is_none())
        .filter_map(|r| r.get("text")?.as_str().map(str::trim))
        .find(|s| s.chars().any(|c| c.is_ascii_digit()) && !s.contains(':'))
        .map(str::to_owned);
    if artists.is_empty()
        && let Some(show) = &show
    {
        artists.push(ArtistRef {
            id: None,
            name: show.title.clone(),
        });
    }
    Arc::new(EpisodeRef { show, date })
}

pub(super) fn episode_date(row: &Value) -> Option<String> {
    let runs = runs_of(row.get("subtitle"));
    let last = runs.last()?;
    if last.get("navigationEndpoint").is_some() {
        return None;
    }
    non_empty(last.get("text")?.as_str()?.trim().to_owned())
}

/// Only a measured square from a show header or the episode's show byline.
/// The playlist summary may fall back to the first episode's still.
pub(super) fn square_cover(picture: Option<&Value>) -> Option<String> {
    picture?
        .pointer("/musicThumbnailRenderer/thumbnail/thumbnails")?
        .as_array()?
        .iter()
        .filter_map(|t| {
            let width = t.get("width")?.as_u64()?;
            let height = t.get("height")?.as_u64()?;
            let url = t.get("url")?.as_str()?.trim();
            (width > 0 && width == height && !url.is_empty()).then_some((width, url))
        })
        .max_by_key(|(width, _)| *width)
        .map(|(_, url)| url.to_owned())
}

pub(super) fn linked_show(runs: &[Value]) -> Option<Arc<ShowRef>> {
    runs.iter().find_map(|r| {
        let (id, _) = browse_target(r)?;
        let title = non_empty(r.get("text")?.as_str()?.trim().to_owned())?;
        (id.starts_with("MPSP") && id.len() > 4).then(|| {
            Arc::new(ShowRef {
                id: PlaylistId(id.into()),
                title,
                thumbnail: None,
            })
        })
    })
}

fn show_saved(page: &Value, id: &PlaylistId) -> Option<bool> {
    let list = id.0.strip_prefix("MPSP").filter(|s| !s.is_empty())?;
    explicit_save(page, list)
}

// Guest buttons open a sign-in prompt. Both directions must name this list.
fn explicit_save(page: &Value, list: &str) -> Option<bool> {
    let header = page
        .pointer(PLAYLIST_HEADER_ITEM)?
        .get("musicResponsiveHeaderRenderer")?;
    header.get("buttons")?.as_array()?.iter().find_map(|b| {
        let t = b.get("toggleButtonRenderer")?;
        for (endpoint, status) in [
            ("defaultServiceEndpoint", "LIKE"),
            ("toggledServiceEndpoint", "INDIFFERENT"),
        ] {
            let action = t.get(endpoint)?.get("likeEndpoint")?;
            if action.pointer("/target/playlistId")?.as_str()? != list
                || action.get("status")?.as_str()? != status
            {
                return None;
            }
        }
        t.get("isToggled")?.as_bool()
    })
}

fn show_order(page: &Value, id: &PlaylistId) -> Option<crate::ShowOrder> {
    if !id.0.starts_with("MPSP") {
        return None;
    }
    let chip = page
        .pointer(SHOW_LIST)?
        .pointer("/header/chipCloudRenderer/chips/0/chipCloudChipRenderer")?;
    let items = chip
        .pointer("/navigationEndpoint/openPopupAction/popup/menuPopupRenderer/items")?
        .as_array()?;
    let target = |label: &str| {
        items.iter().find_map(|item| {
            let row = item.get("menuNavigationItemRenderer")?;
            if text(row.get("text"))? != label {
                return None;
            }
            let command = row.pointer("/navigationEndpoint/browseSectionListReloadEndpoint")?;
            let token = command
                .pointer("/continuation/reloadContinuationData/continuation")?
                .as_str()?;
            let target = super::reload_target(token)?;
            if target.id != id.0 {
                return None;
            }
            target.params.filter(|p| !p.is_empty())
        })
    };
    let oldest_first = match text(chip.get("text"))?.as_str() {
        "Latest" => false,
        "Oldest" => true,
        _ => return None,
    };
    let newest = target("Latest")?;
    let oldest = target("Oldest")?;
    (oldest != newest).then_some(crate::ShowOrder {
        oldest_first,
        newest,
        oldest,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::time::Duration;

    use featherplay_core::model::VideoType;
    use proptest::prelude::*;
    use serde_json::{Value, json};

    use super::{Listed, PlaylistPaging, episode, find_first, parse_text};
    use crate::convert::text;

    #[test]
    fn only_a_matching_account_header_can_disprove_a_save() {
        let id = crate::PlaylistId("PLoQ2yyK6btZ8tlpaz4E2owmMT9yOUNM1q".into());
        let raw = include_str!("../../tests/fixtures/playlist.json");
        assert_eq!(super::saved_by_account(raw, &id), Ok(Some(false)));
        let wrong = crate::PlaylistId("PLAnotherList12".into());
        assert_eq!(super::saved_by_account(raw, &wrong), Ok(None));
        let mut page: Value = serde_json::from_str(raw).unwrap();
        let buttons = page
            .pointer_mut(super::PLAYLIST_HEADER_ITEM)
            .unwrap()
            .pointer_mut("/musicResponsiveHeaderRenderer/buttons")
            .unwrap()
            .as_array_mut()
            .unwrap();
        let toggle = buttons
            .iter_mut()
            .find_map(|b| b.get_mut("toggleButtonRenderer"))
            .unwrap();
        toggle["isToggled"] = Value::Null;
        let read = |page: &Value| super::saved_by_account(&page.to_string(), &id);
        assert_eq!(read(&page), Ok(None));
        page["responseContext"]["mainAppWebResponseContext"]["loggedOut"] = json!(true);
        assert_eq!(read(&page), Err(crate::ApiError::AuthExpired));
        assert!(super::saved_by_account("{", &id).is_err());
    }

    #[test]
    fn saved_podcast_uses_the_library_card_and_pages_the_backing_playlist() {
        let card = crate::PlaylistSummary {
            id: crate::PlaylistId("MPSPPLSoundings123".into()),
            title: "Soundings".into(),
            author: Some("Harbour Radio".into()),
            thumbnail: Some("cover".into()),
            count: None,
            avatar: None,
            views: None,
            web_only: false,
            owned: false,
        };
        let row = |id| {
            json!({"musicResponsiveListItemRenderer":{
                "playlistItemData":{"videoId":id},
                "flexColumns":[{"musicResponsiveListItemFlexColumnRenderer":{"text":{
                    "runs":[{"text":"Harbour lights"}]
                }}}]
            }})
        };
        let first = json!({"contents":{"twoColumnBrowseResultsRenderer":{
            "secondaryContents":{"sectionListRenderer":{"contents":[{"musicPlaylistShelfRenderer":{
                "contents":[row("one"),{"continuationItemRenderer":{"continuationEndpoint":{
                    "continuationCommand":{"token":"next"}
                }}}]
            }}]}}
        }}});
        let raw = first.to_string();
        assert!(super::playlist_first(&raw, &card.id).is_err());
        let (page, rest) = super::saved_show(&raw, &card).unwrap();
        assert!(page.from_show_card);
        assert_eq!(page.summary, card);
        assert_eq!(page.saved, Some(true));
        assert!(!page.editable);
        let rest = rest.unwrap();
        assert_eq!(rest.id(), &card.id);
        assert_eq!(rest.query_id().0, "PLSoundings123");
        let more = json!({"onResponseReceivedActions":[{"appendContinuationItemsAction":{
            "continuationItems":[row("two")]
        }}]});
        let (more, end) = rest.read(&more.to_string()).unwrap();
        assert!(end.is_none());
        for rows in [page.tracks, more.tracks] {
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].video_type, VideoType::Episode);
            let show = rows[0].episode.as_ref().unwrap().show.as_ref().unwrap();
            assert_eq!(show.id, card.id);
            assert_eq!(show.thumbnail, card.thumbnail);
        }
        assert!(super::saved_show("{}", &card).is_err());
    }

    #[test]
    fn a_song_again_as_a_new_entry_is_new_in_a_playlist_and_not_in_a_mix() {
        let mut playlist = Listed::default();
        assert!(playlist.add_ids(Some("e1"), Some("v1")));
        assert!(
            playlist.add_ids(Some("e2"), Some("v1")),
            "a playlist may have a song twice"
        );
        assert!(!playlist.add_ids(Some("e2"), Some("v1")));

        let mut mix = Listed {
            by_video: true,
            ..Listed::default()
        };
        assert!(mix.add_ids(Some("e1"), Some("v1")));
        assert!(
            !mix.add_ids(Some("e2"), Some("v1")),
            "a mix lists a song once"
        );
        assert!(mix.add_ids(Some("e3"), Some("v2")));
    }

    #[test]
    fn single_pass_paging_and_lookup_edge_cases() {
        fn row(entry: &str, video: &str) -> Value {
            json!({ "musicResponsiveListItemRenderer": { "playlistItemData": {
                "playlistSetVideoId": entry, "videoId": video
            } } })
        }

        let page1 = json!({
            "onResponseReceivedActions": [{ "appendContinuationItemsAction": {
                "continuationItems": [
                    { "musicResponsiveListItemRenderer": {
                        "playlistItemData": { "playlistSetVideoId": "e1", "videoId": "v1" },
                        "flexColumns": [
                            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Song" }] } } },
                            { "unexpectedRenderer": {} },
                            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Artist" }] } } },
                            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{
                                "text": "Album",
                                "navigationEndpoint": { "browseEndpoint": {
                                    "browseId": "MPREb_1",
                                    "browseEndpointContextSupportedConfigs": {
                                        "browseEndpointContextMusicConfig": { "pageType": "MUSIC_PAGE_TYPE_ALBUM" }
                                    }
                                } }
                            }] } } },
                            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "3:21" }] } } }
                        ],
                        "overlay": { "musicItemThumbnailOverlayRenderer": { "content": {
                            "musicPlayButtonRenderer": { "playNavigationEndpoint": {
                                "watchEndpoint": {
                                    "videoId": "v1",
                                    "watchEndpointMusicSupportedConfigs": {
                                        "watchEndpointMusicConfig": { "musicVideoType": "MUSIC_VIDEO_TYPE_ATV" }
                                    }
                                }
                            } }
                        } } }
                    } },
                    { "continuationItemRenderer": { "continuationEndpoint": {
                        "continuationCommand": { "token": "TOK1" }
                    } } }
                ]
            } }]
        });
        let mut paging = PlaylistPaging::default();
        let r1 = paging.read(&page1.to_string()).expect("page1");
        assert_eq!(r1.tracks.len(), 1);
        assert_eq!(
            r1.tracks[0].album.as_ref().map(|a| a.id.0.as_str()),
            Some("MPREb_1")
        );
        assert_eq!(r1.tracks[0].duration, Some(Duration::from_secs(201)));
        assert_eq!(r1.token.as_deref(), Some("TOK1"));

        // New-but-greyed-out row keeps token; all-duplicate page suppresses token.
        let page2 = json!({ "onResponseReceivedActions": [{ "appendContinuationItemsAction": {
            "continuationItems": [
                row("e1", "v1"),
                { "musicResponsiveListItemRenderer": {
                    "musicItemRendererDisplayPolicy": "MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT",
                    "playlistItemData": { "playlistSetVideoId": "e2", "videoId": "v2" }
                } },
                { "continuationItemRenderer": { "continuationEndpoint": { "continuationCommand": { "token": "TOK2" } } } }
            ]
        } }] });
        assert_eq!(
            paging
                .read(&page2.to_string())
                .expect("page2")
                .token
                .as_deref(),
            Some("TOK2")
        );
        let page3 = json!({ "onResponseReceivedActions": [{ "appendContinuationItemsAction": {
            "continuationItems": [
                row("e1", "v1"),
                { "continuationItemRenderer": { "continuationEndpoint": { "continuationCommand": { "token": "TOK3" } } } }
            ]
        } }] });
        assert_eq!(paging.read(&page3.to_string()).expect("page3").token, None);

        // A JSON pointer segment /0 also addresses object-backed pages.
        let shelf =
            json!({"continuations": {"0": {"nextContinuationData": {"continuation": "more"}}}});
        assert_eq!(super::shelf_token_of(&shelf).as_deref(), Some("more"));

        // Depth-first search descends into earlier sibling before later key match.
        let nested = json!({ "a": { "musicShelfRenderer": 1 }, "musicShelfRenderer": 2 });
        assert_eq!(find_first(&nested, "musicShelfRenderer"), Some(&json!(1)));

        // Episode play-button fallback when tap lacks videoId.
        let ep = json!({
            "title": { "runs": [{ "text": "Ep 1" }] },
            "onTap": { "watchEndpoint": {} },
            "overlay": { "musicItemThumbnailOverlayRenderer": { "content": {
                "musicPlayButtonRenderer": { "playNavigationEndpoint": {
                    "watchEndpoint": {
                        "videoId": "ep1",
                        "watchEndpointMusicSupportedConfigs": {
                            "watchEndpointMusicConfig": { "musicVideoType": "MUSIC_VIDEO_TYPE_ATV" }
                        }
                    }
                } }
            } } }
        });
        let parsed = episode(&ep, Vec::new()).expect("episode");
        assert_eq!(parsed.id.0, "ep1");
        assert_eq!(parsed.video_type, VideoType::Song);
    }

    #[test]
    fn episode_paging_stops_on_empty_duplicate_or_looping_continuations() {
        let ep_row = |id: &str| {
            json!({
                "musicMultiRowListItemRenderer": {
                    "title": {"runs": [{"text": id}]},
                    "onTap": {"watchEndpoint": {"videoId": id}}
                }
            })
        };
        let show_first = json!({
            "contents": {
                "twoColumnBrowseResultsRenderer": {
                    "secondaryContents": {
                        "sectionListRenderer": {
                            "contents": [{
                                "musicShelfRenderer": {
                                    "contents": [ep_row("ep1")],
                                    "continuations": [{"nextContinuationData": {"continuation": "tok1"}}]
                                }
                            }]
                        }
                    }
                }
            }
        });
        let show_cont = |items: Value, tok: &str| {
            json!({
                "continuationContents": {
                    "musicShelfContinuation": {
                        "contents": items,
                        "continuations": [{"nextContinuationData": {"continuation": tok}}]
                    }
                }
            })
            .to_string()
        };
        // Empty continuation with fresh token must stop instead of endless Load more.
        let mut paging = PlaylistPaging::default();
        assert_eq!(
            paging
                .read(&show_first.to_string())
                .unwrap()
                .token
                .as_deref(),
            Some("tok1")
        );
        assert_eq!(
            paging.read(&show_cont(json!([]), "tok2")).unwrap().token,
            None
        );

        // All-duplicate continuation with fresh token must stop.
        let mut paging = PlaylistPaging::default();
        let _ = paging.read(&show_first.to_string()).unwrap();
        assert_eq!(
            paging
                .read(&show_cont(json!([ep_row("ep1")]), "tok2"))
                .unwrap()
                .token,
            None
        );

        // Automatic episode list / playlist: self-looping cursor and empty continuation must stop.
        let cont_only = |tok: &str| {
            json!({
                "onResponseReceivedActions": [{
                    "appendContinuationItemsAction": {
                        "continuationItems": [{
                            "continuationItemRenderer": {
                                "continuationEndpoint": {"continuationCommand": {"token": tok}}
                            }
                        }]
                    }
                }]
            })
            .to_string()
        };
        let mut paging = PlaylistPaging::default();
        let first_list = json!({
            "onResponseReceivedActions": [{
                "appendContinuationItemsAction": {
                    "continuationItems": [
                        ep_row("ep1"),
                        {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "loop"}}}}
                    ]
                }
            }]
        })
        .to_string();
        assert_eq!(
            paging.read(&first_list).unwrap().token.as_deref(),
            Some("loop")
        );
        // Same cursor returned again with a row -> must not loop forever.
        let second_same_tok = json!({
            "onResponseReceivedActions": [{
                "appendContinuationItemsAction": {
                    "continuationItems": [
                        ep_row("ep2"),
                        {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "loop"}}}}
                    ]
                }
            }]
        })
        .to_string();
        assert_eq!(paging.read(&second_same_tok).unwrap().token, None);
        // Normal playlist survives empty pages in the middle, then stops after 3 empty pages in a row.
        let mut paging = PlaylistPaging::default();
        let _ = paging.read(&first_list).unwrap();
        assert_eq!(
            paging.read(&cont_only("e1")).unwrap().token.as_deref(),
            Some("e1")
        );
        assert_eq!(
            paging.read(&cont_only("e2")).unwrap().token.as_deref(),
            Some("e2")
        );
        // A new row resets the consecutive empty-page counter.
        let resume = json!({
            "onResponseReceivedActions": [{
                "appendContinuationItemsAction": {
                    "continuationItems": [
                        ep_row("ep2"),
                        {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "after"}}}}
                    ]
                }
            }]
        })
        .to_string();
        assert_eq!(
            paging.read(&resume).unwrap().token.as_deref(),
            Some("after")
        );
        assert_eq!(
            paging.read(&cont_only("e3")).unwrap().token.as_deref(),
            Some("e3")
        );
        assert_eq!(
            paging.read(&cont_only("e4")).unwrap().token.as_deref(),
            Some("e4")
        );
        assert_eq!(paging.read(&cont_only("e5")).unwrap().token, None);
    }

    proptest! {
        #[test]
        fn only_the_delete_command_for_this_playlist_counts(
            suffix in "[a-zA-Z0-9_-]{1,24}", title in "[A-Z][a-z ]{0,30}[a-z]",
            text in ".{0,80}",
        ) {
            let title = format!(" {title} 𝙍𝙤𝙖𝙙 ");
            let id = format!("PL{suffix}");
            let key = crate::PlaylistId(format!("VL{id}"));
            let command = json!({"deletePlaylistEndpoint": {"playlistId": id}});
            for (own, malformed) in [(false, false), (true, false), (true, true)] {
                let mut runs = vec![json!({"text": title})];
                if malformed {
                    runs.push(json!({"text": null}));
                }
                let header = json!({"musicResponsiveHeaderRenderer": {"title": {"runs": runs}}});
                let mut item = json!({"header": header, "playlistId": id});
                if own {
                    item["actions"] = command.clone();
                }
                item["editHeader"] = json!({"musicPlaylistEditHeaderRenderer": {
                    "playlistId":id, "title":{"simpleText":title},
                    "description":{"runs":[{"text":text},{"text":"\nend"}]}
                }});
                let mut page = json!({"musicEditablePlaylistDetailHeaderRenderer": item});
                for key in super::PLAYLIST_HEADER_ITEM.rsplit('/').filter(|key| !key.is_empty()) {
                    page = if key == "0" { json!([page]) } else { json!({ (key): page }) };
                }
                page["elsewhere"] = command.clone();
                let result = super::playlist_head(&page.to_string(), &key);
                let expected = (own && !malformed).then(|| (true, title.clone()));
                prop_assert_eq!(result.map(|row| (row.owned, row.title)).ok(), expected);
                let details = super::playlist_details(&page.to_string(), &key);
                prop_assert_eq!(details.ok().map(|d| d.description), (own && !malformed).then(|| format!("{text}\nend")));
                let item = page.pointer_mut(super::PLAYLIST_HEADER_ITEM).unwrap();
                item["musicEditablePlaylistDetailHeaderRenderer"]["editHeader"]["musicPlaylistEditHeaderRenderer"]["description"]["runs"][1]["text"] = Value::Null;
                prop_assert!(super::playlist_details(&page.to_string(), &key).is_err());
            }
        }

        #[test]
        fn a_missing_or_unknown_rating_is_not_an_explicit_neutral(
            status in prop_oneof![
                Just(Some("LIKE".to_owned())), Just(Some("DISLIKE".to_owned())),
                Just(Some("INDIFFERENT".to_owned())), prop::option::of(".{0,32}"),
            ],
            other in 0..8usize,
        ) {
            use featherplay_core::model::LikeStatus::*;
            let mut buttons = vec![json!({"buttonRenderer": {}}); other];
            if let Some(value) = &status {
                buttons.push(json!({"likeButtonRenderer":{"likeStatus":value}}));
            }
            let row = json!({"menu":{"menuRenderer":{"topLevelButtons":buttons}}});
            let expected = match status.as_deref() {
                Some("LIKE") => Some(Like),
                Some("DISLIKE") => Some(Dislike),
                Some("INDIFFERENT") => Some(Indifferent),
                _ => None,
            };
            prop_assert_eq!(super::row_like(&row), expected);
        }

        /// `Listed` matches the reference `(entries, videos)` duplicate rule for both
        /// regular playlists and mixes (`by_video`).
        #[test]
        fn listed_matches_reference_duplicate_rule(
            by_video in any::<bool>(),
            items in prop::collection::vec(
                (prop::option::of("[a-d]{1,2}"), prop::option::of("[1-4]{1,2}")),
                0..40,
            ),
        ) {
            let mut listed = Listed { by_video, ..Listed::default() };
            let mut ref_entries: HashSet<String> = HashSet::new();
            let mut ref_videos: HashSet<String> = HashSet::new();
            for (entry, video) in items {
                let got = listed.add_ids(entry.as_deref(), video.as_deref());
                let want = match (entry, video) {
                    (Some(e), Some(v)) => {
                        let new_e = ref_entries.insert(e);
                        let new_v = ref_videos.insert(v);
                        new_v || (new_e && !by_video)
                    }
                    _ => true,
                };
                prop_assert_eq!(got, want);
            }
        }

        /// `parse_text` yields the exact same text as `convert::text`.
        #[test]
        fn parse_text_matches_convert_text(
            mode in 0u8..4,
            parts in prop::collection::vec(prop::option::of("[a-z0-9 :•]{0,10}"), 0..6),
        ) {
            let v = match mode {
                0 => json!({ "simpleText": parts.first().and_then(|o| o.as_deref()).unwrap_or("") }),
                1 => json!({ "runs": parts.iter().map(|p| match p {
                    Some(s) => json!({ "text": s }),
                    None => json!({ "other": 1 }),
                }).collect::<Vec<_>>() }),
                2 => json!({}),
                _ => Value::Null,
            };
            prop_assert_eq!(parse_text(&v, |s| Some(s.to_string())), text(Some(&v)));
        }
    }

    #[test]
    fn library_subscriptions_page_keeps_continuation_with_unreadable_rows() {
        let first = json!({
            "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [{ "tabRenderer": {
                "content": { "sectionListRenderer": { "contents": [{ "musicShelfRenderer": {
                    "contents": [
                        { "musicResponsiveListItemRenderer": {
                            "navigationEndpoint": { "browseEndpoint": { "browseId": "UC0000000000000000000001" } },
                            "flexColumns": [{ "musicResponsiveListItemFlexColumnRenderer": {
                                "text": { "runs": [{ "text": "One" }] }
                            } }]
                        } },
                        { "musicResponsiveListItemRenderer": { "flexColumns": [] } }
                    ],
                    "continuations": [{ "nextContinuationData": { "continuation": "PAGE2" } }]
                } }] } }
            } }] } }
        })
        .to_string();
        let second = json!({
            "continuationContents": { "musicShelfContinuation": {
                "contents": [
                    { "musicResponsiveListItemRenderer": { "flexColumns": [] } },
                    { "musicResponsiveListItemRenderer": {
                        "navigationEndpoint": { "browseEndpoint": { "browseId": "UC0000000000000000000002" } },
                        "flexColumns": [{ "musicResponsiveListItemFlexColumnRenderer": {
                            "text": { "runs": [{ "text": "Two" }] }
                        } }]
                    } }
                ]
            } }
        })
        .to_string();

        let p1 = super::library_subscriptions_page(&first, 0);
        assert_eq!(p1.token.as_deref(), Some("PAGE2"));
        assert_eq!(p1.items.unwrap().len(), 1);
        let p2 = super::library_subscriptions_page(&second, 1);
        assert_eq!(p2.token, None);
        assert_eq!(p2.items.unwrap().len(), 1);
    }
}
