//! One item ytmapi-rs 0.3.3 can't read must not fail its whole page: the item is read from
//! the raw JSON instead (a song row), or left out, and the rest of the list is kept.
//!
//! `search_songs_videos.json` is the "exciting" song search as the v0.1.0 release failed on
//! it (recorded 2026-11-03, scrubbed to its `contents`, without tracking tokens): rows 21 and
//! 23 are music videos, `Artists • 1.2M views • 2:36` with no album and no plays column.
//! `search_albums.json` and `search_artists.json` are the same query's other filters.

use std::time::Duration;

use featherplay_core::model::{ArtistId, PlaylistId, TrackId, VideoType};
use featherplay_ytm::convert::search_results as search;
use featherplay_ytm::{Artist, BrowseRef, SearchFilter, convert};
use serde_json::{Value, json};

use crate::convert::{fixture, fixture_json};

const SEARCH_ROWS: &str = "/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/1/musicShelfRenderer/contents";
const ARTIST_SECTIONS: &str = "/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents";

/// Keep the recording's ids before removing a required field from one row.
fn without_field(
    name: &str,
    rows: &str,
    index: usize,
    renderer: &str,
    field: &str,
) -> (String, Vec<String>) {
    let mut page = fixture_json(name);
    let ids = row_ids(&page, rows);
    let row = &mut page.pointer_mut(rows).expect(rows)[index];
    row[renderer]
        .as_object_mut()
        .expect(renderer)
        .remove(field)
        .expect(field);
    (page.to_string(), ids)
}

/// Every row's video id or browse id in the recording.
fn row_ids(v: &Value, rows: &str) -> Vec<String> {
    v.pointer(rows)
        .and_then(Value::as_array)
        .expect("rows")
        .iter()
        .map(|row| {
            let r = row
                .as_object()
                .and_then(|o| o.values().next())
                .expect("renderer");
            r.pointer("/playlistItemData/videoId")
                .or_else(|| r.pointer("/navigationEndpoint/browseEndpoint/browseId"))
                .or_else(|| r.pointer("/title/runs/0/navigationEndpoint/browseEndpoint/browseId"))
                .and_then(Value::as_str)
                .expect("row id")
                .to_string()
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Search

/// The v0.1.0 failure: a song search with music videos keeps every row in order, reads a
/// music video from its row, and still has ytmapi-rs read the songs around it.
#[test]
fn a_song_search_with_music_videos_keeps_every_row_in_order() {
    let raw = fixture("search_songs_videos");
    let songs = search(&raw, SearchFilter::Songs).expect("parse").songs;
    let ids: Vec<String> = songs.iter().map(|t| t.id.0.clone()).collect();
    let page = serde_json::from_str(&raw).expect("search_songs_videos");
    assert_eq!(ids, row_ids(&page, SEARCH_ROWS));

    let video = &songs[21];
    assert_eq!(video.id, TrackId("QXirCw8wwIA".into()));
    assert_eq!(
        video.title,
        "Super Slowed // EEYUH! X FLUXXWAVE (Irokz Remix)"
    );
    assert_eq!(video.video_type, VideoType::MusicVideo);
    let artists: Vec<&str> = video.artists.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(artists, ["Irokz", "Clovis Reyes", "HR"]);
    assert!(video.artists.iter().all(|a| a.id.is_some()));
    assert_eq!(video.album, None);
    assert_eq!(video.duration, Some(Duration::from_secs(156)));
    assert!(video.thumbnail.is_some());

    let song = &songs[20];
    assert_eq!(song.id, TrackId("KWEsdF57hB4".into()));
    assert_eq!(
        song.video_type,
        VideoType::Song,
        "the song before the video"
    );
    assert_eq!(song.duration, Some(Duration::from_secs(273)));
    assert!(song.album.is_some());
}

#[test]
fn rows_around_and_between_unreadable_ones_keep_their_places() {
    // Rows 4 and 5 unreadable by anyone, row 7 by ytmapi-rs only (no plays column).
    let mut v = fixture_json("search_songs");
    let mut want = row_ids(&v, SEARCH_ROWS);
    let rows = v
        .pointer_mut(SEARCH_ROWS)
        .and_then(Value::as_array_mut)
        .expect("rows");
    for i in [4, 5] {
        rows[i]["musicResponsiveListItemRenderer"]
            .as_object_mut()
            .unwrap()
            .remove("flexColumns")
            .expect("columns");
    }
    rows[7]["musicResponsiveListItemRenderer"]["flexColumns"]
        .as_array_mut()
        .expect("columns")
        .truncate(2);
    let songs = search(&v.to_string(), SearchFilter::Songs)
        .expect("parse")
        .songs;
    want.drain(4..6);
    let ids: Vec<String> = songs.iter().map(|t| t.id.0.clone()).collect();
    assert_eq!(ids, want);
}

/// The page is read once more for each row left out, so a huge one gives up sooner.
#[test]
fn a_huge_page_of_unreadable_rows_is_given_up() {
    let mut page = fixture_json("search_songs");
    let rows = page.pointer_mut(SEARCH_ROWS).and_then(Value::as_array_mut);
    let rows = rows.expect("rows");
    let broken = rows.len() - 1;
    for row in &mut rows[..broken] {
        row["musicResponsiveListItemRenderer"]
            .as_object_mut()
            .unwrap()
            .remove("flexColumns")
            .expect("columns");
    }
    assert!(broken > 9, "{broken}");
    assert_eq!(
        search(&page.to_string(), SearchFilter::Songs)
            .unwrap()
            .songs
            .len(),
        1
    );
    page["padding"] = "x".repeat(7 * 1024 * 1024).into();
    assert!(search(&page.to_string(), SearchFilter::Songs).is_err());
}

fn search_with_unreadable_row(name: &str, index: usize) -> (String, Vec<String>) {
    let (raw, mut want) = without_field(
        name,
        SEARCH_ROWS,
        index,
        "musicResponsiveListItemRenderer",
        "flexColumns",
    );
    want.remove(index);
    (raw, want)
}

#[test]
fn an_album_row_that_cant_be_read_is_left_out_and_the_rest_kept() {
    let (raw, want) = search_with_unreadable_row("search_albums", 2);
    let albums = search(&raw, SearchFilter::Albums).expect("parse").albums;
    let ids: Vec<String> = albums.iter().map(|a| a.id.0.clone()).collect();
    assert_eq!(ids, want);
}

#[test]
fn an_artist_row_that_cant_be_read_is_left_out_and_the_rest_kept() {
    let (raw, want) = search_with_unreadable_row("search_artists", 1);
    let artists = search(&raw, SearchFilter::Artists).expect("parse").artists;
    let ids: Vec<String> = artists.iter().map(|a| a.id.0.clone()).collect();
    assert_eq!(ids, want);
}

#[test]
fn a_playlist_row_that_cant_be_read_is_left_out_and_the_rest_kept() {
    let (raw, want) = search_with_unreadable_row("search_playlists", 3);
    let playlists = search(&raw, SearchFilter::Playlists)
        .expect("parse")
        .playlists;
    let want: Vec<_> = want
        .iter()
        .map(|id| convert::bare_playlist_id(id))
        .collect();
    let ids: Vec<String> = playlists.iter().map(|p| p.id.0.clone()).collect();
    assert_eq!(ids, want);
}

#[test]
fn a_search_page_that_isnt_a_list_still_fails() {
    let raw = json!({ "contents": { "tabbedSearchResultsRenderer": {} } }).to_string();
    assert!(search(&raw, SearchFilter::Songs).is_err());
}

// ---------------------------------------------------------------------------
// The library's artists (its subscriptions): a first page and a continuation, one row of
// each unreadable.

fn artist_row(id: &str, name: &str) -> Value {
    json!({ "musicResponsiveListItemRenderer": {
        "navigationEndpoint": { "browseEndpoint": { "browseId": id } },
        "flexColumns": [
            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": name }] } } },
            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "12 songs" }] } } },
        ],
    } })
}

fn unreadable_artist_row(id: &str) -> Value {
    json!({ "musicResponsiveListItemRenderer": {
        "navigationEndpoint": { "browseEndpoint": { "browseId": id } },
    } })
}

fn library_artist_pages() -> Vec<String> {
    let first = json!({ "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [{ "tabRenderer": { "content": {
        "sectionListRenderer": { "contents": [{ "musicShelfRenderer": {
            "contents": [
                artist_row("UC0000000000000000000001", "One"),
                unreadable_artist_row("UC0000000000000000000002"),
                artist_row("UC0000000000000000000003", "Three"),
            ],
            "continuations": [{ "nextContinuationData": { "continuation": "PAGE2" } }],
        } }] },
    } } }] } } });
    let second = json!({ "continuationContents": { "musicShelfContinuation": {
        "contents": [
            unreadable_artist_row("UC0000000000000000000004"),
            artist_row("UC0000000000000000000005", "Five"),
        ],
    } } });
    vec![first.to_string(), second.to_string()]
}

#[test]
fn library_artists_keep_the_rows_around_one_that_cant_be_read() {
    let pages = library_artist_pages();
    let artists = convert::library_subscriptions(&pages).expect("parse");
    let ids: Vec<&str> = artists.iter().map(|a| a.id.0.as_str()).collect();
    assert_eq!(
        ids,
        [
            "UC0000000000000000000001",
            "UC0000000000000000000003",
            "UC0000000000000000000005"
        ]
    );
}

// ---------------------------------------------------------------------------
// The artist page

#[test]
fn an_artist_top_song_ytmapi_cant_read_is_read_from_its_row() {
    // Without its menu, ytmapi-rs finds no like status; the row itself is fine.
    let rows = format!("{ARTIST_SECTIONS}/0/musicShelfRenderer/contents");
    let (raw, want) = without_field(
        "artist",
        &rows,
        1,
        "musicResponsiveListItemRenderer",
        "menu",
    );
    let artist = convert::artist(&raw).expect("parse");
    let ids: Vec<_> = artist.top_songs.iter().map(|t| t.id.0.as_str()).collect();
    assert_eq!(ids, want);
    let song = &artist.top_songs[1];
    assert_eq!(song.id, TrackId("Rgrt_8mXrK8".into()));
    assert!(!song.title.is_empty());
    // Linked as ytmapi-rs links the other rows' artist.
    assert_eq!(
        song.artists[0].id,
        Some(ArtistId("UCRr1xG_2WIDs18a6cIiCxeA".into()))
    );
    assert_eq!(song.artists[0], artist.top_songs[0].artists[0]);
}

#[test]
fn an_artist_album_that_cant_be_read_is_left_out_and_the_rest_kept() {
    let albums = format!("{ARTIST_SECTIONS}/1/musicCarouselShelfRenderer/contents");
    let (raw, mut want) = without_field("artist", &albums, 4, "musicTwoRowItemRenderer", "menu");
    let artist = convert::artist(&raw).expect("parse");
    want.remove(4);
    let ids: Vec<String> = artist.albums.iter().map(|a| a.id.0.clone()).collect();
    assert_eq!(ids, want);
}

/// The ids of the cards of the artist fixture's carousel `section` (its place on the page):
/// what each plays or opens.
fn shelf_ids(v: &Value, section: usize) -> Vec<&str> {
    v.pointer(&format!(
        "{ARTIST_SECTIONS}/{section}/musicCarouselShelfRenderer/contents"
    ))
    .and_then(Value::as_array)
    .expect("cards")
    .iter()
    .map(|card| {
        let nav = card
            .pointer("/musicTwoRowItemRenderer/navigationEndpoint")
            .expect("card");
        nav.pointer("/watchEndpoint/videoId")
            .or_else(|| nav.pointer("/browseEndpoint/browseId"))
            .and_then(Value::as_str)
            .expect("card id")
    })
    .collect()
}

/// The recorded page (Daft Punk, English) has "Singles & EPs", which ytmapi-rs 0.3.3 never
/// reads, and the shelves after it: each is read in full, in the page's order, and "From
/// your library" (the account's own) is left out.
#[test]
fn an_artist_page_lists_each_shelf_and_where_it_continues() {
    let raw = fixture("artist");
    let artist = convert::artist(&raw).expect("parse");
    let recording = serde_json::from_str(&raw).expect("artist recording");
    let ids = |section| shelf_ids(&recording, section);
    assert!(!artist.podcast);
    // Songs and albums link to the page id. The header's Subscribe button names
    // another channel in this recording.
    let page = ArtistId("UCRr1xG_2WIDs18a6cIiCxeA".into());
    assert_eq!(artist.summary.id, page);
    assert_eq!(artist.albums[0].artists[0].id, Some(page));
    assert_eq!(
        artist
            .singles
            .iter()
            .map(|a| a.id.0.as_str())
            .collect::<Vec<_>>(),
        ids(2)
    );
    let single = &artist.singles[0];
    assert_eq!(single.title, "GLBTM (Studio Outtakes)");
    assert_eq!(single.year.as_deref(), Some("2023"));
    assert_eq!(single.artists[0].name, "Daft Punk", "the page's artist");
    assert!(single.single && single.thumbnail.is_some());

    let videos: Vec<&str> = artist
        .videos
        .iter()
        .map(|v| v.track.id.0.as_str())
        .collect();
    assert_eq!(videos, ids(3));
    let video = &artist.videos[0];
    assert_eq!(video.track.video_type, VideoType::MusicVideo);
    assert_eq!(video.track.artists[0].name, "Daft Punk");
    assert_eq!(video.views.as_deref(), Some("907M views"));
    let live: Vec<&str> = artist.live.iter().map(|v| v.track.id.0.as_str()).collect();
    assert_eq!(live, ids(4));

    // Playlist ids are bare: the cards' browse ids without `VL`.
    let bare = |section| {
        ids(section)
            .into_iter()
            .map(|id| id.trim_start_matches("VL"))
            .collect::<Vec<_>>()
    };
    let featured: Vec<&str> = artist.featured_on.iter().map(|p| p.id.0.as_str()).collect();
    assert_eq!(featured, bare(6));
    assert_eq!(artist.featured_on[0].title, "Presenting Daft Punk");
    let own: Vec<&str> = artist.playlists.iter().map(|p| p.id.0.as_str()).collect();
    assert_eq!(own, bare(7));
    assert_eq!(artist.playlists[0].title, "Daft Punk Essentials");
    let related: Vec<&str> = artist.related.iter().map(|a| a.id.0.as_str()).collect();
    assert_eq!(related, ids(8));
    assert_eq!(artist.related[0].name, "Gesaffelstein");
    // The albums are still ytmapi-rs's, and no release is listed twice.
    assert_eq!(
        artist
            .albums
            .iter()
            .map(|a| a.id.0.as_str())
            .collect::<Vec<_>>(),
        ids(1)
    );
    assert_shelf_links(&artist);
}

/// Each shelf shows its first items; its header says where the rest are. Top songs and
/// videos go on as playlists (bare ids), the albums and singles on the discography page
/// with the params for each kind.
fn assert_shelf_links(artist: &Artist) {
    assert_eq!(artist.top_songs.len(), 5);
    assert_eq!(
        artist.songs_all,
        Some(PlaylistId(
            "OLAK5uy_lNVBcjNtiCwq-n95uoxJ-Gd4vsfMkyZNs".into()
        ))
    );
    assert_eq!(
        artist.videos_all,
        Some(PlaylistId(
            "OLAK5uy_mvGpNqcAglCR8WbCLLHnIitRBdLjho0ZI".into()
        ))
    );
    let discography = |params: &str| {
        Some(BrowseRef {
            id: "MPADUCRr1xG_2WIDs18a6cIiCxeA".into(),
            params: Some(params.into()),
        })
    };
    assert_eq!(artist.albums_all, discography("ggMIegYIARoCAQI%3D"));
    assert_eq!(artist.singles_all, discography("ggMIegYIAhoCAQI%3D"));
}

/// The page follows the account's language, and ytmapi-rs knows the shelves by their
/// English titles only. Under other titles, and with the albums' title linking nowhere (as
/// an artist with a few albums has it), each shelf is told by its shape: the same page.
#[test]
fn an_artist_page_in_another_language_reads_the_same() {
    let raw = fixture("artist");
    let english = convert::artist(&raw).expect("english");
    let mut v: Value = serde_json::from_str(&raw).expect("artist");
    let sections = v
        .pointer_mut(ARTIST_SECTIONS)
        .and_then(Value::as_array_mut)
        .expect("sections");
    for (i, section) in sections.iter_mut().enumerate() {
        let title = section.pointer_mut(
            "/musicCarouselShelfRenderer/header/musicCarouselShelfBasicHeaderRenderer/title/runs/0",
        );
        if let Some(Value::Object(run)) = title {
            run.insert("text".into(), json!(format!("Regal {i}")));
            if i == 1 {
                run.remove("navigationEndpoint");
            }
        }
    }
    let other = convert::artist(&v.to_string()).expect("other language");
    assert!(other.albums.len() == english.albums.len() && !other.albums.is_empty());
    assert_eq!(
        other.albums.iter().map(|a| &a.id).collect::<Vec<_>>(),
        english.albums.iter().map(|a| &a.id).collect::<Vec<_>>()
    );
    assert_eq!(other.singles, english.singles);
    assert_eq!(other.videos, english.videos);
    assert_eq!(other.live, english.live);
    assert_eq!(other.featured_on, english.featured_on);
    assert_eq!(other.playlists, english.playlists);
    assert_eq!(other.related, english.related);
    // The albums' title links nowhere here; its "More" button still does.
    assert!(english.albums_all.is_some() && english.songs_all.is_some());
    assert_eq!(other.albums_all, english.albums_all);
    assert_eq!(other.singles_all, english.singles_all);
    assert_eq!(other.songs_all, english.songs_all);
    assert_eq!(other.videos_all, english.videos_all);
}
