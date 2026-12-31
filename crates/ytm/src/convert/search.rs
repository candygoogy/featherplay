//! Search

use featherplay_core::model::{
    AlbumId, ArtistId, ArtistRef, LikeStatus, PlaylistId, Track, TrackId, VideoType,
};
use serde_json::Value;
use ytmapi_rs::common::{Explicit, YoutubeID};
use ytmapi_rs::parse::{
    SearchResultAlbum, SearchResultArtist, SearchResultPlaylist, SearchResultSong,
};
use ytmapi_rs::query::SearchQuery;
use ytmapi_rs::query::search::{
    AlbumsFilter, ArtistsFilter, FilteredSearch, PlaylistsFilter, SongsFilter,
};

use super::explicit::{
    album_bucket, has_explicit_badge, prefer_explicit, prefer_explicit_songs, same_album_edition,
    same_song_edition, song_bucket,
};
use super::home::{card_author, watch_track};
use super::playlists::{episode_byline, flex_column, playlist_row, runs_of};
use super::radio::{browse_target, byline};
use super::{
    Extra, PLAY_WATCH_ENDPOINT, ROW_THUMBNAILS, Skipped, album_ref, album_summary,
    bare_playlist_id, best, best_raw, check_error, json, log_left_out, merge_skipped, non_empty,
    parse_count, parse_duration, process_lenient_value, run_text, text,
};
use crate::{
    AlbumSummary, ApiError, ArtistSummary, HomeItem, PlaylistSummary, QuerySuggestion,
    SearchSuggestions, SuggestedResult,
};
use ytmapi_rs::auth::BrowserToken;
use ytmapi_rs::query::Query;

/// A row ytmapi-rs can't read is read from the raw JSON (`search_song_row`): the Songs
/// filter also lists music videos, which have no album and no plays column. When both an
/// explicit and clean song edition appear for the same recording, the explicit song moves
/// ahead of the clean one without dropping any row or touching video rows.
pub fn search_songs(raw: &str) -> Result<Vec<Track>, ApiError> {
    let Some((v, extra)) = results_extra(raw)? else {
        return Ok(Vec::new());
    };
    let q: SearchQuery<FilteredSearch<SongsFilter>> = "".into();
    let (songs, skipped): (Vec<SearchResultSong>, _) = process_lenient_value(raw, v, &q)?;
    let songs: Vec<(Track, bool)> = songs
        .into_iter()
        .map(|s| {
            let id = s.video_id.get_raw().to_string();
            let explicit = s.explicit == Explicit::IsExplicit || extra.is_explicit(&id);
            let track = Track {
                artists: extra.artists_or(&id, &s.artist),
                album: s.album.map(album_ref),
                duration: parse_duration(&s.duration),
                video_type: extra.video_type_or(&id, VideoType::Song),
                thumbnail: best(&s.thumbnails),
                like: LikeStatus::Indifferent,
                like_known: false,
                episode: None,
                counterpart: None,
                explicit,
                library: extra.rows.get(&id).and_then(|r| r.library.clone()),
                title: s.title,
                id: TrackId(id),
            };
            (track, explicit)
        })
        .collect();
    let mut merged = merge_skipped("search songs", songs, skipped, search_song_row_explicit);
    for (track, explicit) in &mut merged {
        track.explicit |= *explicit;
    }
    Ok(prefer_explicit_songs(merged))
}

/// The Videos filter's rows, read from the raw JSON as `search_song_row` reads a song row:
/// ytmapi-rs 0.3.3 reads a video's byline by position, which a second artist shifts. Each
/// track keeps its own type: an upload that isn't a catalog song is a `UserVideo`.
pub fn search_videos(raw: &str) -> Result<Vec<Track>, ApiError> {
    let v = json(raw)?;
    check_error(&v)?;
    if no_results(&v) {
        return Ok(Vec::new());
    }
    Ok(shelf_rows(&v).filter_map(search_song_row).collect())
}

/// The rows of a filtered search page's result shelves.
fn shelf_rows(v: &Value) -> impl Iterator<Item = &Value> {
    v.pointer("/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|s| s.pointer("/musicShelfRenderer/contents"))
        .filter_map(Value::as_array)
        .flatten()
}

/// Parses a filtered search page once and reads what ytmapi-rs drops (`Extra`); `None` when
/// the search found nothing (`no_results`).
fn results_extra(raw: &str) -> Result<Option<(Value, Extra)>, ApiError> {
    let v = json(raw)?;
    if no_results(&v) {
        return Ok(None);
    }
    let extra = Extra::of(&v)?;
    Ok(Some((v, extra)))
}

/// What ytmapi-rs reads from a filtered search's page, parsed once, or nothing when the
/// search found nothing (`no_results`), which ytmapi-rs can't read.
fn results<T, Q>(raw: &str, q: &Q) -> Result<(Vec<T>, Vec<Skipped>), ApiError>
where
    Q: Query<BrowserToken, Output = Vec<T>>,
{
    let v = json(raw)?;
    if no_results(&v) {
        return Ok((Vec::new(), Vec::new()));
    }
    process_lenient_value(raw, v, q)
}

fn search_sections(value: &Value) -> Option<&[Value]> {
    value.pointer("/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents")
        .and_then(Value::as_array).map(Vec::as_slice)
}

/// A filtered search that found nothing: its page has no result shelf, only messages ("No
/// results for …"), which ytmapi-rs 0.3.3 can't read.
fn no_results(v: &Value) -> bool {
    search_sections(v).is_some_and(|s| {
        !s.is_empty()
            && s.iter().all(|section| {
                section
                    .pointer("/itemSectionRenderer/contents")
                    .and_then(Value::as_array)
                    .is_some_and(|items| items.iter().all(|i| i.get("messageRenderer").is_some()))
            })
    })
}

/// A song search row from the raw JSON: `playlist_row`, with the album and the length from
/// the byline (`Artists • Album • 3:20`, or `Artists • 1.2M views • 2:36` for a video).
fn search_song_row(item: &Value) -> Option<Track> {
    let mut track = playlist_row(item)?;
    let runs = runs_of(flex_column(item.get("musicResponsiveListItemRenderer")?, 1));
    if track.album.is_none() && track.video_type == VideoType::Song {
        track.album = byline(runs).1;
    }
    if !track.is_live() && track.duration.is_none() {
        track.duration = runs
            .last()
            .filter(|run| run.get("navigationEndpoint").is_none())
            .and_then(|run| run.get("text").and_then(Value::as_str))
            .and_then(parse_duration);
    }
    Some(track)
}

/// `search_song_row`, paired with whether the row carries `MUSIC_EXPLICIT_BADGE`.
fn search_song_row_explicit(item: &Value) -> Option<(Track, bool)> {
    let explicit = item
        .get("musicResponsiveListItemRenderer")
        .is_some_and(|r| has_explicit_badge(r, "badges"));
    Some((search_song_row(item)?, explicit))
}

pub fn search_albums(raw: &str) -> Result<Vec<AlbumSummary>, ApiError> {
    let Some((v, extra)) = results_extra(raw)? else {
        return Ok(Vec::new());
    };
    let q: SearchQuery<FilteredSearch<AlbumsFilter>> = "".into();
    let (albums, skipped): (Vec<SearchResultAlbum>, _) = process_lenient_value(raw, v, &q)?;
    log_left_out("search albums", &skipped);
    let tagged: Vec<(AlbumSummary, bool)> = albums
        .into_iter()
        .map(|a| {
            let id = a.album_id.get_raw();
            let explicit = a.explicit == Explicit::IsExplicit || extra.is_explicit(id);
            (album_summary(a, &extra), explicit)
        })
        .collect();
    Ok(prefer_explicit(tagged, album_bucket, same_album_edition))
}

pub fn search_artists(raw: &str) -> Result<Vec<ArtistSummary>, ApiError> {
    let q: SearchQuery<FilteredSearch<ArtistsFilter>> = "".into();
    let (artists, skipped): (Vec<SearchResultArtist>, _) = results(raw, &q)?;
    log_left_out("search artists", &skipped);
    Ok(artists
        .into_iter()
        .map(|a| ArtistSummary {
            id: ArtistId(a.browse_id.get_raw().to_string()),
            name: a.artist,
            thumbnail: best(&a.thumbnails),
        })
        .collect())
}

/// Podcasts in the results are dropped.
pub fn search_playlists(raw: &str) -> Result<Vec<PlaylistSummary>, ApiError> {
    let q: SearchQuery<FilteredSearch<PlaylistsFilter>> = "".into();
    let (playlists, skipped): (Vec<SearchResultPlaylist>, _) = results(raw, &q)?;
    log_left_out("search playlists", &skipped);
    Ok(playlists
        .into_iter()
        .filter_map(|p| match p {
            SearchResultPlaylist::Featured(f) => Some(PlaylistSummary {
                id: PlaylistId(bare_playlist_id(f.playlist_id.get_raw()).to_string()),
                title: f.title,
                author: non_empty(f.author),
                count: parse_count(&f.songs),
                views: None,
                avatar: None,
                thumbnail: best(&f.thumbnails),
                web_only: false,
                owned: false,
            }),
            SearchResultPlaylist::Community(c) => Some(PlaylistSummary {
                id: PlaylistId(bare_playlist_id(c.playlist_id.get_raw()).to_string()),
                title: c.title,
                author: non_empty(c.author),
                count: None,
                views: None,
                avatar: None,
                thumbnail: best(&c.thumbnails),
                web_only: false,
                owned: false,
            }),
            _ => None,
        })
        .collect())
}

/// The suggestions while a query is typed (`music/get_search_suggestions`): a section of
/// completions (predictions, and signed in, past searches), then one of direct results.
/// Read from raw JSON: ytmapi-rs 0.3.3 parses the completions only. A row that opens
/// nothing featherplay shows is left out; a reply without sections
/// (a query too short to suggest for) has none.
pub fn search_suggestions(raw: &str) -> Result<SearchSuggestions, ApiError> {
    let v = json(raw)?;
    check_error(&v)?;
    let mut out = SearchSuggestions::default();
    let items = v
        .get("contents")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|s| s.pointer("/searchSuggestionsSectionRenderer/contents"))
        .filter_map(Value::as_array)
        .flatten();
    let mut results: Vec<(SuggestedResult, bool)> = Vec::new();
    for item in items {
        if let Some(r) = item.get("searchSuggestionRenderer") {
            out.queries.extend(query_suggestion(r, false));
        } else if let Some(r) = item.get("historySuggestionRenderer") {
            out.queries.extend(query_suggestion(r, true));
        } else if let Some(r) = item.get("musicResponsiveListItemRenderer")
            && let Some(res) = suggested_result(r)
        {
            results.push((res, has_explicit_badge(r, "badges")));
        }
    }
    out.results = prefer_explicit(
        results,
        |res| match &res.item {
            HomeItem::Track(t) => song_bucket(t).map(|k| (0u8, k)),
            HomeItem::Album(a) => album_bucket(a).map(|k| (1u8, k)),
            _ => None,
        },
        |a, b| match (&a.item, &b.item) {
            (HomeItem::Track(x), HomeItem::Track(y)) => same_song_edition(x, y),
            (HomeItem::Album(x), HomeItem::Album(y)) => same_album_edition(x, y),
            _ => false,
        },
    );
    Ok(out)
}

/// A completion: the query its search endpoint runs (else its runs' text), and how much of
/// it was typed (the leading bold runs).
fn query_suggestion(r: &Value, history: bool) -> Option<QuerySuggestion> {
    let runs = r
        .pointer("/suggestion/runs")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let shown: String = runs.iter().map(run_text).collect();
    let raw = r
        .pointer("/navigationEndpoint/searchEndpoint/query")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or(shown);
    let leading = raw.len() - raw.trim_start().len();
    let typed: usize = runs
        .iter()
        .take_while(|run| run.get("bold").and_then(Value::as_bool) == Some(true))
        .map(|run| run_text(run).len())
        .sum();
    non_empty(raw).map(|text| {
        let typed = typed.saturating_sub(leading).min(text.len());
        let typed = if text.is_char_boundary(typed) {
            typed
        } else {
            0
        };
        QuerySuggestion {
            typed,
            text,
            history,
        }
    })
}

/// A direct result row: a song or video (a watch endpoint), or an album, artist or
/// playlist page. Its second column starts with the kind (`Song • Daft Punk • 111M
/// plays`), but for an artist (`68.2M monthly audience`).
fn suggested_result(r: &Value) -> Option<SuggestedResult> {
    let title = text(flex_column(r, 0)).unwrap_or_default();
    let subtitle = text(flex_column(r, 1)).unwrap_or_default();
    let runs = runs_of(flex_column(r, 1));
    // The byline past the kind word and its separator.
    let byline_runs = if runs.len() >= 3 && runs[0].get("navigationEndpoint").is_none() {
        &runs[2..]
    } else {
        runs
    };
    let thumbnail = best_raw(r.pointer(ROW_THUMBNAILS));
    let item = if let Some(track) = episode_result(r) {
        HomeItem::Track(track)
    } else if let Some(w) = r
        .pointer("/navigationEndpoint/watchEndpoint")
        .or_else(|| r.pointer(PLAY_WATCH_ENDPOINT))
    {
        let (artists, mut album) = byline(byline_runs);
        if album.is_none() {
            album = byline(runs_of(flex_column(r, 2))).1;
        }
        let mut track = watch_track(w, title, artists, album, thumbnail)?;
        if super::live_badge(r) && super::playlists::row_duration(r, track.video_type).is_none() {
            track.video_type = VideoType::Live;
        }
        HomeItem::Track(track)
    } else {
        let (id, page) = browse_target(r)?;
        browse_result(id, page, title, byline_runs, thumbnail)?
    };
    Some(SuggestedResult { item, subtitle })
}

fn episode_result(row: &Value) -> Option<Track> {
    let run = runs_of(flex_column(row, 0)).first()?;
    let page = browse_target(run)
        .or_else(|| browse_target(row))
        .and_then(|(id, _)| id.strip_prefix("MPED"));
    let watch = row
        .pointer(PLAY_WATCH_ENDPOINT)
        .or_else(|| row.pointer("/navigationEndpoint/watchEndpoint"));
    let id = watch
        .and_then(|w| w.get("videoId"))
        .or_else(|| row.pointer("/playlistItemData/videoId"))?
        .as_str()?;
    let kind = watch
        .and_then(|w| {
            w.pointer("/watchEndpointMusicSupportedConfigs/watchEndpointMusicConfig/musicVideoType")
        })
        .and_then(Value::as_str);
    if id.is_empty()
        || page.is_some_and(|p| p != id)
        || (page.is_none() && kind != Some("MUSIC_VIDEO_TYPE_PODCAST_EPISODE"))
    {
        return None;
    }
    if super::playlists::greyed_out(row) {
        return None;
    }
    let runs = runs_of(flex_column(row, 1));
    let mut artists = byline(runs).0;
    let episode = episode_byline(runs, &mut artists);
    Some(Track {
        id: TrackId(id.into()),
        title: non_empty(text(flex_column(row, 0))?)?,
        artists,
        album: None,
        duration: super::playlists::row_duration(row, VideoType::Episode).or_else(|| {
            runs.last()
                .and_then(|r| super::playlists::episode_length(run_text(r)))
        }),
        video_type: VideoType::Episode,
        thumbnail: best_raw(row.pointer(ROW_THUMBNAILS)),
        like: LikeStatus::Indifferent,
        like_known: false,
        episode: Some(episode),
        counterpart: None,
        explicit: has_explicit_badge(row, "badges"),
        library: None,
    })
}

pub(super) fn public_show(id: &str) -> bool {
    id.strip_prefix("MPSP")
        .is_some_and(|bare| bare.starts_with("PL") && super::shaped_playlist(bare))
}

fn browse_result(
    id: &str,
    page: &str,
    title: String,
    byline_runs: &[Value],
    thumbnail: Option<String>,
) -> Option<HomeItem> {
    if id.starts_with("MPSP") && !public_show(id) {
        return None;
    }
    Some(match page {
        "MUSIC_PAGE_TYPE_ALBUM" | "MUSIC_PAGE_TYPE_AUDIOBOOK" => HomeItem::Album(AlbumSummary {
            id: AlbumId(id.to_string()),
            title,
            artists: byline(byline_runs).0,
            year: None,
            thumbnail,
            single: false,
            list: None,
        }),
        "MUSIC_PAGE_TYPE_ARTIST" => HomeItem::Artist(ArtistSummary {
            id: ArtistId(id.to_string()),
            name: title,
            thumbnail,
        }),
        _ if id.starts_with("MPSP") => HomeItem::Playlist(PlaylistSummary {
            id: PlaylistId(id.into()),
            title,
            author: byline_runs
                .iter()
                .find(|r| browse_target(r).is_some_and(|(id, _)| id.starts_with("UC")))
                .map(|r| run_text(r).to_owned())
                .or_else(|| card_author(byline_runs)),
            count: None,
            views: None,
            avatar: None,
            thumbnail,
            web_only: false,
            owned: false,
        }),
        "MUSIC_PAGE_TYPE_PLAYLIST" => HomeItem::Playlist(PlaylistSummary {
            id: PlaylistId(bare_playlist_id(id).to_string()),
            title,
            author: card_author(byline_runs),
            count: None,
            views: None,
            avatar: None,
            thumbnail,
            web_only: false,
            owned: false,
        }),
        _ => return None,
    })
}

/// The unfiltered response is a card and shelves, all from one request.
/// Only the card can identify the top result. A new renderer may stand
/// beside recognised shelves without making them unreadable.
pub fn search_all(raw: &str) -> Result<crate::SearchResults, ApiError> {
    let value = json(raw)?;
    check_error(&value)?;
    let mut out = crate::SearchResults::default();
    let sections = search_sections(&value)
        .ok_or_else(|| ApiError::Parse("search has no section list".into()))?;
    let mut empty = sections.is_empty() || no_results(&value);
    for section in sections {
        if let Some(card) = section.get("musicCardShelfRenderer") {
            out.top = search_card(card);
            for row in contents(Some(card)) {
                add_result(&mut out, row, true);
            }
        } else if let Some(group) = section.get("itemSectionRenderer") {
            for part in contents(Some(group)) {
                empty |= read_shelf(&mut out, part);
            }
        } else {
            empty |= read_shelf(&mut out, section);
        }
    }
    if !empty && out == crate::SearchResults::default() {
        return Err(ApiError::Parse("search has no readable results".into()));
    }
    // A card can repeat its own rows in a later shelf. Keep the top
    // target and first occurrence, then order editions as in Songs.
    let mut seen = std::collections::HashSet::new();
    if let Some(HomeItem::Track(t)) = &out.top {
        seen.insert(t.id.clone());
    }
    out.episodes.retain(|t| seen.insert(t.id.clone()));
    let mut shows = std::collections::HashSet::new();
    out.podcasts.retain(|p| shows.insert(p.id.clone()));
    let songs = out
        .songs
        .into_iter()
        .filter(|t| seen.insert(t.id.clone()))
        .map(|t| {
            let explicit = t.explicit;
            (t, explicit)
        })
        .collect();
    out.songs = prefer_explicit_songs(songs);
    out.videos.retain(|t| seen.insert(t.id.clone()));
    Ok(out)
}

fn contents(renderer: Option<&Value>) -> &[Value] {
    renderer
        .and_then(|r| r.get("contents"))
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// Returns true for an explicitly empty shelf or a service message.
fn read_shelf(out: &mut crate::SearchResults, section: &Value) -> bool {
    if let Some(shelf) = section
        .get("musicShelfRenderer")
        .or_else(|| section.get("musicCarouselShelfRenderer"))
    {
        for row in contents(Some(shelf)) {
            add_result(out, row, false);
        }
        shelf
            .get("contents")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
    } else {
        add_result(out, section, false);
        section.get("messageRenderer").is_some()
    }
}

fn search_card(card: &Value) -> Option<HomeItem> {
    let title = non_empty(text(card.get("title"))?)?;
    let run = card.pointer("/title/runs/0")?;
    let by = runs_of(card.get("subtitle"));
    let by = by.get(2..).unwrap_or_default();
    let art = best_raw(card.pointer(ROW_THUMBNAILS));
    if let Some((id, _)) = browse_target(run)
        && let Some(video) = id.strip_prefix("MPED")
    {
        let w = card
            .pointer("/onTap/watchEndpoint")
            .or_else(|| card.pointer(PLAY_WATCH_ENDPOINT))?;
        let mut t = watch_track(w, title, byline(by).0, None, art)?;
        if video != t.id.0 {
            return None;
        }
        t.video_type = VideoType::Episode;
        t.episode = Some(episode_byline(by, &mut t.artists));
        return Some(HomeItem::Track(t));
    }
    if let Some((id, page)) = browse_target(run) {
        return (!id.trim().is_empty())
            .then(|| browse_result(id, page, title, by, art))
            .flatten();
    }
    let watch = run
        .pointer("/navigationEndpoint/watchEndpoint")
        .or_else(|| card.pointer("/onTap/watchEndpoint"))?;
    let (artists, album) = byline(by);
    let mut track = watch_track(watch, title, artists, album, art)?;
    if track.video_type == VideoType::Episode {
        track.episode = Some(episode_byline(by, &mut track.artists));
    }
    if track.episode.is_none() && super::live_badge(card) {
        track.video_type = VideoType::Live;
    }
    track.explicit = has_explicit_badge(card, "badges");
    Some(HomeItem::Track(track))
}

fn add_result(out: &mut crate::SearchResults, row: &Value, inside_top: bool) {
    let item = if let Some(r) = row.get("musicResponsiveListItemRenderer") {
        let title = flex_column(r, 0);
        let first = runs_of(title).first();
        let runs = runs_of(flex_column(r, 1));
        if let Some(track) = episode_result(r) {
            Some(HomeItem::Track(track))
        } else if let Some((id, page)) = browse_target(r).or_else(|| first.and_then(browse_target))
        {
            let Some(name) = text(title).and_then(non_empty) else {
                return;
            };
            browse_result(id, page, name, runs, best_raw(r.pointer(ROW_THUMBNAILS)))
        } else {
            search_song_row(row).map(|mut track| {
                // An artist card omits the artist from its songs' bylines.
                if matches!(runs.first().map(run_text), Some("Song" | "Video")) {
                    let by = runs.get(2..).unwrap_or_default();
                    track.artists = if by
                        .first()
                        .is_some_and(|run| parse_duration(run_text(run)).is_some())
                    {
                        match &out.top {
                            Some(HomeItem::Artist(a)) if inside_top => vec![ArtistRef {
                                id: Some(a.id.clone()),
                                name: a.name.clone(),
                            }],
                            _ => Vec::new(),
                        }
                    } else {
                        byline(by).0
                    };
                }
                HomeItem::Track(track)
            })
        }
    } else {
        super::home::home_item(row)
    };
    match item {
        Some(HomeItem::Track(t))
            if matches!(t.video_type, VideoType::MusicVideo | VideoType::UserVideo) =>
        {
            out.videos.push(t)
        }
        Some(HomeItem::Track(t)) if t.video_type == VideoType::Episode => out.episodes.push(t),
        Some(HomeItem::Playlist(p)) if p.id.0.starts_with("MPSP") => out.podcasts.push(p),
        Some(HomeItem::Track(t)) => out.songs.push(t),
        Some(HomeItem::Album(a)) => out.albums.push(a),
        Some(HomeItem::Playlist(p)) => out.playlists.push(p),
        Some(HomeItem::Artist(a)) => out.artists.push(a),
        None => {}
    }
}
