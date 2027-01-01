//! Conversions from recorded, scrubbed API responses (tests/fixtures).

use std::path::PathBuf;
use std::time::Duration;

use featherplay_core::model::{AlbumId, AlbumRef, ArtistId, PlaylistId, TrackId, VideoType};
use featherplay_ytm::SearchFilter::{Albums, All, Artists, Playlists, Songs, Videos};
use featherplay_ytm::convert::search_results as search;
use featherplay_ytm::{ApiError, EntryId, HomeItem, HomeShelf, Trend, convert};
use serde_json::{Value, json};

use crate::library::tokens;

const PANEL: &str = "/contents/singleColumnMusicWatchNextResultsRenderer/tabbedRenderer/watchNextTabbedResultsRenderer/tabs/0/tabRenderer/content/musicQueueRenderer/content/playlistPanelRenderer/contents";

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

pub(crate) fn fixture(name: &str) -> String {
    let path = fixtures_dir().join(format!("{name}.json"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[track_caller]
pub(crate) fn fixture_json(name: &str) -> Value {
    serde_json::from_str(&fixture(name)).expect(name)
}

#[test]
fn search_song_has_atv_and_duration() {
    let songs = search(&fixture("search_songs"), Songs).unwrap().songs;
    assert_eq!(songs.len(), 20);
    assert_eq!(tokens(&songs), (20, 0));
    let song = songs
        .iter()
        .find(|t| t.id == TrackId("Jb6gcoR266U".into()))
        .expect("Around the World in results");
    assert_eq!(song.title, "Around the World");
    assert_eq!(song.video_type, VideoType::Song);
    // The fixture shows 7:10.
    assert_eq!(song.duration, Some(Duration::from_secs(430)));
    assert_eq!(song.artists[0].name, "Daft Punk");
    assert_eq!(
        song.artists[0].id,
        Some(ArtistId("UCRr1xG_2WIDs18a6cIiCxeA".into()))
    );
    assert_eq!(
        song.album,
        Some(AlbumRef {
            id: AlbumId("MPREb_dMHztPsrDgN".into()),
            title: "Homework".into()
        })
    );
    assert!(song.thumbnail.is_some());
}

/// The Videos filter ("undertale ost", trimmed to 7 rows) lists uploads that aren't catalog
/// songs; each keeps its own type, and the byline gives the channel and the length.
#[test]
fn search_videos_keep_their_type() {
    let videos = search(&fixture("search_videos"), Videos).unwrap().songs;
    let ids: Vec<&str> = videos.iter().map(|t| t.id.0.as_str()).collect();
    assert_eq!(
        ids,
        [
            "5p_RO6hPrho",
            "lNQ0pQpNfLs",
            "GKiz8SvAqsY",
            "Lt7pB78SGbY",
            "KtC-pl9P3kE",
            "Y2Ow3eqFbLg",
            "ma96pZTHJBE",
        ]
    );
    let upload = &videos[1];
    assert_eq!(upload.video_type, VideoType::UserVideo);
    assert_eq!(upload.artists[0].name, "Taspell");
    assert_eq!(upload.duration, Some(Duration::from_secs(8 * 60 + 11)));
    assert_eq!(upload.album, None);
    assert!(upload.thumbnail.is_some());
    assert_eq!(videos[0].video_type, VideoType::MusicVideo);
    // An hour-long upload: 1:09:18.
    assert_eq!(videos[6].duration, Some(Duration::from_secs(4158)));
}

/// Web search for "pottery wheel demonstration", signed out, 2026-12-28.
/// Three rows with made-up titles, channels and ids. Tracking and tokens removed.
#[test]
fn web_video_search_keeps_uploads_in_order_including_long_ones() {
    let videos = convert::search_all_videos(&fixture("search_all_videos")).unwrap();
    assert_eq!(
        videos.iter().map(|t| t.id.0.as_str()).collect::<Vec<_>>(),
        ["clayWheel01", "clayWheel02", "clayWheel03"]
    );
    let first = &videos[0];
    assert_eq!(first.title, "Throwing a small bowl");
    assert_eq!(first.artists[0].name, "North Kiln");
    assert_eq!(first.artists[0].id, None);
    assert_eq!(first.duration, Some(Duration::from_secs(157)));
    assert_eq!(
        first.thumbnail.as_deref(),
        Some("https://i.ytimg.com/vi/clayWheel01/hq720.jpg")
    );
    assert_eq!(videos[2].duration, Some(Duration::from_secs(10833)));
    assert!(videos.iter().all(|t| t.video_type == VideoType::UserVideo
        && !t.like_known
        && t.album.is_none()
        && t.library.is_none()
        && t.counterpart.is_none()));
}

const WEB_ITEMS: &str = "/contents/twoColumnSearchResultsRenderer/primaryContents/sectionListRenderer/contents/0/itemSectionRenderer/contents";

#[test]
fn web_video_search_distinguishes_no_matches_from_changed_layouts() {
    let mut page = fixture_json("search_all_videos");
    let read = |rows: Value| {
        let mut reply = page.clone();
        *reply.pointer_mut(WEB_ITEMS).unwrap() = rows;
        convert::search_all_videos(&reply.to_string())
    };
    let empty = json!([{"didYouMeanRenderer":{}}, {"backgroundPromoRenderer":{"icon":{"iconType":"EMPTY_SEARCH"}}}]);
    assert!(read(empty).unwrap().is_empty());
    for changed in [
        json!([{"newRenderer":{}}]),
        json!([{"backgroundPromoRenderer":{"icon":{"iconType":"ERROR"}}}]),
        json!([{"channelRenderer":{}}, {"videoRenderer":{"videoId":"clayWheel01"}}]),
        json!([{"didYouMeanRenderer":{}}, {"adSlotRenderer":{}}]),
    ] {
        assert!(matches!(read(changed), Err(ApiError::Parse(_))));
    }
    page["contents"] = json!({"newLayout":{}});
    assert!(matches!(
        convert::search_all_videos(&page.to_string()),
        Err(ApiError::Parse(_))
    ));
}

#[test]
fn live_search_needs_current_evidence_and_no_conflicting_schedule_or_length() {
    let mut page = fixture_json("search_all_videos");
    let rows = page.pointer_mut(WEB_ITEMS).unwrap();
    let mut v = rows[0]["videoRenderer"].clone();
    v.as_object_mut().unwrap().remove("lengthText");
    v["badges"] = json!([{"metadataBadgeRenderer":{"style":"BADGE_STYLE_TYPE_LIVE_NOW"}}]);
    let mut upcoming = v.clone();
    upcoming["videoId"] = json!("upcoming123");
    upcoming["upcomingEventData"] = json!({"startTime":"2000000000"});
    let mut unknown = v.clone();
    unknown["videoId"] = json!("unknown4567");
    unknown["badges"] = json!([]);
    *rows = json!([{"videoRenderer":unknown},{"videoRenderer":upcoming},{"videoRenderer":v}]);
    let videos = convert::search_all_videos(&page.to_string()).unwrap();
    assert_eq!(videos.len(), 1);
    assert!(videos[0].is_live());
    assert!(!videos[0].allows_lyrics());
    assert_eq!(videos[0].duration, None);
}

#[test]
fn web_video_search_only_excludes_identified_formats() {
    let mut page = fixture_json("search_all_videos");
    let rows = page.pointer_mut(WEB_ITEMS).unwrap();
    let mut video = rows[0]["videoRenderer"].clone();
    video["ownerText"] = Value::Null;
    video["lengthText"]["simpleText"] = json!("0:11");
    let mut excluded = vec![];
    for mark in [
        json!({"badges":[{"metadataBadgeRenderer":{"style":"BADGE_STYLE_TYPE_LIVE_NOW"}}]}),
        json!({"upcomingEventData":{"startTime":"2000000000"}}),
        json!({"navigationEndpoint":{"reelWatchEndpoint":{}}}),
        json!({"navigationEndpoint":{"commandMetadata":{"webCommandMetadata":{"url":"/shorts/abc"}}}}),
        json!({"thumbnailOverlays":[{"thumbnailOverlayTimeStatusRenderer":{"style":"SHORTS"}}]}),
        json!({"thumbnailOverlays":[{"thumbnailOverlayTimeStatusRenderer":{"style":"LIVE"}}]}),
    ] {
        let mut item = video.clone();
        item.as_object_mut()
            .unwrap()
            .extend(mark.as_object().unwrap().clone());
        excluded.push(json!({"videoRenderer":item}));
    }
    *rows = json!(excluded);
    assert!(
        convert::search_all_videos(&page.to_string())
            .unwrap()
            .is_empty()
    );
    let rows = page.pointer_mut(WEB_ITEMS).unwrap().as_array_mut().unwrap();
    rows.push(json!({"videoRenderer": video}));
    for (field, bad) in [
        ("videoId", json!("bad/video01")),
        ("videoId", json!("short")),
        ("lengthText", json!({"simpleText":"0:00"})),
        ("lengthText", json!({"simpleText":"168:00:01"})),
    ] {
        let mut damaged = video.clone();
        damaged[field] = bad;
        rows.push(json!({"videoRenderer": damaged}));
    }
    let videos = convert::search_all_videos(&page.to_string()).unwrap();
    assert_eq!(videos.len(), 1);
    assert_eq!(videos[0].artists[0].name, "North Kiln");
    assert_eq!(videos[0].duration, Some(Duration::from_secs(11)));
    for code in [401, 403, 429] {
        let raw = json!({"error":{"code":code}}).to_string();
        assert!(matches!(
            convert::search_all_videos(&raw),
            Err(ApiError::Network(_))
        ));
    }
}

#[test]
fn web_video_search_deduplicates_ids_and_caps_results() {
    let mut page = fixture_json("search_all_videos");
    let template = {
        let rows = page.pointer_mut(WEB_ITEMS).unwrap().as_array_mut().unwrap();
        let template = rows[0].clone();
        rows.clear();
        for _ in 0..5 {
            rows.push(template.clone());
        }
        template
    };
    let videos = convert::search_all_videos(&page.to_string()).unwrap();
    assert_eq!(videos.len(), 1);

    {
        let rows = page.pointer_mut(WEB_ITEMS).unwrap().as_array_mut().unwrap();
        rows.clear();
        for i in 0..250 {
            let mut item = template.clone();
            item["videoRenderer"]["videoId"] = json!(format!("vid_{i:07}"));
            rows.push(item);
        }
    }
    let videos = convert::search_all_videos(&page.to_string()).unwrap();
    assert!(videos.len() <= 200, "got {} rows", videos.len());
}

proptest::proptest! {
    #[test]
    fn web_video_search_ignores_nested_and_excluded_results(
        inserts in proptest::collection::vec((0usize..4, 0usize..5), 0..15)
    ) {
        let mut page = fixture_json("search_all_videos");
        let rows = page.pointer_mut(WEB_ITEMS).unwrap().as_array_mut().unwrap();
        let other = [
            json!({"shelfRenderer":{"contents": rows}}),
            json!({"reelItemRenderer":rows[0]["videoRenderer"]}),
            json!({"shortsLockupViewModel": rows[1]}),
            json!({"playlistRenderer":{"preview":rows[2]}}),
            json!({"videoRenderer":{"upcomingEventData":{"startTime":"2000000000"}}}),
        ];
        for (at, kind) in inserts {
            rows.insert(at, other[kind].clone());
        }
        let videos = convert::search_all_videos(&page.to_string()).unwrap();
        proptest::prop_assert_eq!(videos.iter().map(|t| t.id.0.as_str()).collect::<Vec<_>>(),
            ["clayWheel01", "clayWheel02", "clayWheel03"]);
    }
}

#[test]
fn album_tracks_inherit_album_ref() {
    let id = AlbumId("MPREb_dMHztPsrDgN".into());
    let album = convert::album(&fixture("album"), &id).expect("parse");
    assert_eq!(album.summary.id, id);
    assert_eq!(album.summary.title, "Homework");
    assert_eq!(album.tracks.len(), 16);
    assert_eq!(album.plays.len(), album.tracks.len());
    assert!(album.artist_thumbnail.is_some());
    assert_eq!(album.plays[0], Some(4_600_000));
    assert_eq!(album.plays[11], Some(503_000));
    let mut old = serde_json::to_value(&album).unwrap();
    old.as_object_mut().unwrap().remove("plays");
    let restored: featherplay_ytm::Album = serde_json::from_value(old).unwrap();
    assert!(restored.plays.is_empty());
    assert_eq!(restored.tracks, album.tracks);
    let want = AlbumRef {
        id: id.clone(),
        title: "Homework".into(),
    };
    for t in &album.tracks {
        assert_eq!(t.album.as_ref(), Some(&want), "{}", t.id.0);
        assert_eq!(t.artists, album.summary.artists, "{}", t.id.0);
        assert_eq!(t.thumbnail, album.summary.thumbnail, "{}", t.id.0);
        assert!(t.duration.is_some(), "{}", t.id.0);
    }
    assert!(
        album
            .tracks
            .iter()
            .any(|t| t.id == TrackId("H9gERrxL78U".into()))
    );
}

#[test]
fn radio_skips_items_without_video_id() {
    let raw = fixture("radio");
    let plain = convert::radio(&raw).expect("parse");
    assert_eq!(plain.len(), 16);
    assert_eq!(tokens(&plain).1, 1);

    // Add two items without a video id: an automix preview, and a panel
    // renderer whose id fields are missing.
    let mut v: Value = serde_json::from_str(&raw).unwrap();
    let items = v.pointer_mut(PANEL).unwrap().as_array_mut().unwrap();
    let mut no_id = items
        .iter()
        .find(|i| i.get("playlistPanelVideoRenderer").is_some())
        .expect("a plain panel item")
        .clone();
    let r = no_id
        .get_mut("playlistPanelVideoRenderer")
        .unwrap()
        .as_object_mut()
        .unwrap();
    r.remove("videoId");
    r.remove("navigationEndpoint");
    items.insert(
        1,
        json!({ "automixPreviewVideoRenderer": { "content": {} } }),
    );
    items.push(no_id);

    let tracks = convert::radio(&v.to_string()).expect("parse");
    assert_eq!(tracks.len(), plain.len());
    assert_eq!(tracks, plain);
}

#[test]
fn music_video_has_song_version() {
    // Radio seeded on the music video: primaries are OMVs with ATV counterparts.
    let tracks = convert::radio(&fixture("radio_mv")).expect("parse");
    let mv = tracks
        .iter()
        .find(|t| t.id == TrackId("K0HSD_i2DvA".into()))
        .expect("seed music video");
    assert_eq!(mv.video_type, VideoType::MusicVideo);
    // The song comes whole: what plays in the video's place is shown as the song.
    let song = mv.song_version().expect("song version");
    assert_eq!(song.id, TrackId("Jb6gcoR266U".into()));
    assert_eq!(song.video_type, VideoType::Song);
    assert_eq!(song.title, "Around the World");
    assert!(song.thumbnail.is_some() && song.duration.is_some());
    // The counterpart's byline is unlinked; the artist link is the video's.
    assert_eq!(song.artists, mv.artists);
    assert!(song.artists[0].id.is_some());

    // Radio seeded on the song: an ATV primary keeps no counterpart.
    let tracks = convert::radio(&fixture("radio")).expect("parse");
    let song = tracks
        .iter()
        .find(|t| t.id == TrackId("Jb6gcoR266U".into()))
        .expect("seed song");
    assert_eq!(song.video_type, VideoType::Song);
    assert_eq!(song.counterpart, None);
}

#[test]
fn a_music_link_requires_a_current_live_badge_and_no_length() {
    let mut page = fixture_json("radio");
    let seed = TrackId("Jb6gcoR266U".into());
    let live = |page: &Value| {
        convert::seed_track(&page.to_string(), &seed)
            .unwrap()
            .unwrap()
            .is_live()
    };
    let mut row = json!({"videoId":seed.0, "title":{"simpleText":"Live radio"}});
    let add = |page: &mut Value, row: &Value| {
        *page.pointer_mut(PANEL).unwrap() = json!([{"playlistPanelVideoRenderer":row}]);
        live(page)
    };
    assert!(!add(&mut page, &row));
    row["badges"] = json!([{"liveBadge":{}}]);
    assert!(add(&mut page, &row));
    row["lengthText"] = json!({"simpleText":"3:15"});
    assert!(!add(&mut page, &row));
}

/// A watch response gives its seed track; a music video seed stays the video; a seed that
/// isn't in the response gives none.
#[test]
fn a_watch_response_gives_its_seed_track() {
    let radio = fixture("radio");
    let seed = TrackId("Jb6gcoR266U".into());
    let track = convert::seed_track(&radio, &seed)
        .expect("parse")
        .expect("the seed is in its own watch queue");
    assert_eq!(track.id, seed);
    assert_eq!(track.title, "Around the World");
    assert!(track.duration.is_some());
    assert!(track.thumbnail.is_some());
    assert!(!track.artists.is_empty());

    let seed = TrackId("K0HSD_i2DvA".into());
    let video = convert::seed_track(&fixture("radio_mv"), &seed)
        .expect("parse")
        .expect("seed music video");
    assert_eq!(video.id, seed);
    assert_eq!(
        video.video_type,
        VideoType::MusicVideo,
        "a music video seed"
    );

    let other = TrackId("zzzzzzzzzzz".into());
    assert_eq!(
        convert::seed_track(&radio, &other).expect("parse"),
        None,
        "a seed not in the queue"
    );
    // An unplayable id: the response has no queue at all.
    assert_eq!(
        convert::seed_track("{}", &other).expect("parse"),
        None,
        "no queue"
    );
}

/// A recording that is a list of answers, in the order they came.
fn fixture_pages(name: &str) -> Vec<String> {
    let pages: Vec<Value> = serde_json::from_str(&fixture(name)).expect(name);
    pages.iter().map(Value::to_string).collect()
}

/// The Home fixture holds three raw pages: the first page and one continuation, as `home`
/// fetches them, then the page after them, as Home fetches it on scroll.
fn home_fixture() -> [Value; 3] {
    serde_json::from_str(&fixture("home")).expect("three Home pages")
}

#[test]
fn home_parses_shelves_and_continuation_tokens() {
    let [first, second, _] = home_fixture();
    let pages = [first.to_string(), second.to_string()];
    let shelves = convert::home(&pages).expect("parse");
    assert!(
        pages[1].contains("Music videos for you"),
        "the fixture has it"
    );
    assert_home_shelves(&shelves);

    let first_feed = convert::home_feed(&pages[..1]).expect("first home feed");
    assert_eq!(first_feed.more.as_deref(), Some("FIRST_PAGE_TOKEN"));
    let feed = convert::home_feed(&pages).expect("home feed");
    assert_eq!(feed.shelves, shelves);
    assert_eq!(feed.more.as_deref(), Some("SECOND_PAGE_TOKEN"));
}

fn assert_home_shelves(shelves: &[HomeShelf]) {
    let expected = [
        ("Quick picks", None),
        ("Fresh finds, old favorites", None),
        ("Listen together", Some("STATION")),
        ("Ari Abdul", Some("SIMILAR TO")),
        ("Isabel LaRosa", Some("SIMILAR TO")),
        ("Albums for you", None),
    ];
    assert_eq!(shelves.len(), expected.len());
    for (s, (title, strap)) in shelves.iter().zip(expected) {
        assert_eq!(s.title, title);
        assert!(!s.items.is_empty(), "{title} has no items");
        // Never print a personal strapline if the recording wasn't scrubbed.
        assert!(
            s.strapline.as_deref() == strap,
            "unexpected strapline on {title}"
        );
    }

    let HomeItem::Track(pick) = &shelves[0].items[0] else {
        panic!("first quick pick is not a track");
    };
    assert_eq!(pick.id, TrackId("FZ_vOw0Q1gY".into()));
    assert_eq!(pick.title, "Sleepless");
    assert_eq!(pick.video_type, VideoType::Song);
    assert_eq!(pick.artists[0].name, "Dutch Melrose");
    assert_eq!(
        pick.artists[0].id,
        Some(ArtistId("UCPcIemLUpr25Ri-A4k9v7Tg".into()))
    );
    assert_eq!(
        pick.album,
        Some(AlbumRef {
            id: AlbumId("MPREb_jfaxomyyc6x".into()),
            title: "Sleepless".into()
        })
    );
    assert!(pick.thumbnail.is_some());
    assert_eq!(shelves[0].items.len(), 4);

    let playlists: Vec<_> = shelves[1]
        .items
        .iter()
        .map(|i| match i {
            HomeItem::Playlist(p) => p,
            other => panic!("not a playlist: {other:?}"),
        })
        .collect();
    assert_eq!(
        playlists[0].id,
        PlaylistId("RDTMAK5uy_mZtXeU08kxXJOUhL0ETdAuZTh1z7aAFAo".into())
    );
    assert_eq!(playlists[0].title, "Archive Mix");
    assert!(playlists[0].thumbnail.is_some());
    assert!(
        playlists
            .iter()
            .any(|p| p.id == PlaylistId("LM".into()) && p.title == "Liked Music")
    );

    // A live station: a user video, not a song.
    let HomeItem::Track(live) = &shelves[2].items[0] else {
        panic!("station is not a track");
    };
    assert_eq!(live.id, TrackId("S5CA1GnmSso".into()));
    assert_eq!(live.video_type, VideoType::UserVideo);

    let HomeItem::Playlist(community) = &shelves[3].items[0] else {
        panic!("not a playlist");
    };
    assert_eq!(community.author.as_deref(), Some("celine moradi"));

    let HomeItem::Artist(artist) = &shelves[4].items[0] else {
        panic!("not an artist");
    };
    assert_eq!(artist.id, ArtistId("UCn81HiOrP7OO3SkdGvR6HPA".into()));
    assert_eq!(artist.name, "Nessa Barrett");

    let HomeItem::Album(album) = &shelves[5].items[0] else {
        panic!("not an album");
    };
    assert_eq!(album.id, AlbumId("MPREb_Wp9Aj8HpTsB".into()));
    assert_eq!(album.title, "HIT ME HARD AND SOFT");
    assert_eq!(album.artists[0].name, "Billie Eilish");

    // "Music videos for you" (in the fixture's continuation, two of its cards) is left out,
    // as the titles above say: featherplay plays only the sound. It's told by its shape, a
    // Play all over videos on 16:9 thumbnails, since its title follows the UI language. Its
    // "Play all" goes with it.
    let ids = shelves
        .iter()
        .flat_map(|s| &s.items)
        .filter_map(|i| match i {
            HomeItem::Track(t) => Some(t.id.0.as_str()),
            _ => None,
        });
    assert!(
        ids.into_iter()
            .all(|id| id != "roPiy2JydwA" && id != "bzPr09snprY")
    );
}

/// A shelf with a music video among other cards (a genre's) stays.
#[test]
fn home_keeps_a_shelf_with_other_cards_beside_music_videos() {
    let [first, mut second, _] = home_fixture();
    let shelf = second
        .pointer_mut(
            "/continuationContents/sectionListContinuation/contents/1/musicCarouselShelfRenderer",
        )
        .unwrap();
    shelf["contents"][1]["musicTwoRowItemRenderer"]["aspectRatio"] =
        json!("MUSIC_TWO_ROW_ITEM_THUMBNAIL_ASPECT_RATIO_SQUARE");
    let pages = [first.to_string(), second.to_string()];
    let shelves = convert::home(&pages).expect("parse");
    assert!(shelves.iter().any(|s| s.title == "Music videos for you"));
}

/// "Forgotten favorites" on a first page and "Music videos for you" on its continuation,
/// both every card a video on a 16:9 thumbnail, cut to a few cards. The last music video
/// is a user upload, as in a feed where the shelf still showed.
fn video_shelves_pages() -> Vec<Value> {
    serde_json::from_str(&fixture("home_video_shelves")).expect("fixture")
}

fn video_shelves_titles(pages: &[Value]) -> Vec<String> {
    let pages: Vec<String> = pages.iter().map(Value::to_string).collect();
    let shelves = convert::home(&pages).expect("parse");
    shelves.into_iter().map(|s| s.title).collect()
}

/// "Music videos for you" goes with a user upload among its music videos too: it's told by
/// the Play all its header offers (a watch endpoint), which "Forgotten favorites" doesn't.
#[test]
fn home_leaves_out_the_music_videos_shelf_with_a_user_upload() {
    let pages = video_shelves_pages();
    let last_card = "/continuationContents/sectionListContinuation/contents/0/musicCarouselShelfRenderer/contents/3/musicTwoRowItemRenderer/navigationEndpoint/watchEndpoint/watchEndpointMusicSupportedConfigs/watchEndpointMusicConfig/musicVideoType";
    assert_eq!(
        pages[1].pointer(last_card),
        Some(&json!("MUSIC_VIDEO_TYPE_UGC")),
        "the fixture has a user upload in the shelf"
    );
    assert_eq!(video_shelves_titles(&pages), ["Forgotten favorites"]);
}

/// "Forgotten favorites" stays when every card is a music video on a 16:9 thumbnail: it
/// offers no Play all.
#[test]
fn home_keeps_forgotten_favorites_of_music_videos_only() {
    let mut pages = video_shelves_pages();
    let cards = pages[0]
        .pointer_mut("/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/0/musicCarouselShelfRenderer/contents")
        .and_then(Value::as_array_mut)
        .expect("Forgotten favorites' cards");
    for card in cards {
        card["musicTwoRowItemRenderer"]["navigationEndpoint"]["watchEndpoint"]["watchEndpointMusicSupportedConfigs"]
            ["watchEndpointMusicConfig"]["musicVideoType"] = json!("MUSIC_VIDEO_TYPE_OMV");
    }
    assert!(video_shelves_titles(&pages).contains(&"Forgotten favorites".to_string()));
}

/// A first Home page with one shelf of `cards`.
fn home_page_of(cards: Vec<Value>) -> String {
    json!({ "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [{ "tabRenderer": {
        "content": { "sectionListRenderer": { "contents": [{ "musicCarouselShelfRenderer": {
            "header": { "musicCarouselShelfBasicHeaderRenderer": {
                "title": { "runs": [{ "text": "Listen again" }] } } },
            "contents": cards
        } }] } }
    } }] } } })
    .to_string()
}

fn home_track_artists(page: String) -> Vec<String> {
    let shelves = convert::home(&[page]).expect("parse");
    let HomeItem::Track(t) = &shelves[0].items[0] else {
        panic!("not a track: {:?}", shelves[0].items[0]);
    };
    t.artists.iter().map(|a| a.name.clone()).collect()
}

#[test]
fn a_song_cards_kind_word_is_not_an_artist() {
    let artist = |name: &str, id: &str| {
        json!({ "text": name, "navigationEndpoint": { "browseEndpoint": { "browseId": id,
            "browseEndpointContextSupportedConfigs": { "browseEndpointContextMusicConfig": {
                "pageType": "MUSIC_PAGE_TYPE_ARTIST" } } } } })
    };
    let plain = |t: &str| json!({ "text": t });
    let dot = || plain(" • ");
    let cases: Vec<(Vec<Value>, Vec<&str>)> = vec![
        (
            vec![plain("Song"), dot(), artist("Cece Natalie", "UCa")],
            vec!["Cece Natalie"],
        ),
        (
            vec![
                plain("Song"),
                dot(),
                artist("Petite Meller", "UCa"),
                plain(", "),
                artist("Marlon Hoffstadt", "UCb"),
            ],
            vec!["Petite Meller", "Marlon Hoffstadt"],
        ),
        (
            vec![
                plain("Video"),
                dot(),
                artist("The Marías", "UCa"),
                dot(),
                plain("3M views"),
            ],
            vec!["The Marías"],
        ),
        // The word follows the account's language.
        (
            vec![plain("Titel"), dot(), artist("Cece Natalie", "UCa")],
            vec!["Cece Natalie"],
        ),
        (vec![artist("Cece Natalie", "UCa")], vec!["Cece Natalie"]),
        (vec![plain("Cece Natalie")], vec!["Cece Natalie"]),
        // A video card's unlinked artist, then its views: no kind word.
        (
            vec![plain("Daft Punk"), dot(), plain("907M views")],
            vec!["Daft Punk"],
        ),
        (
            vec![artist("Daft Punk", "UCa"), dot(), plain("907M views")],
            vec!["Daft Punk"],
        ),
    ];
    for (runs, want) in cases {
        let card = json!({ "musicTwoRowItemRenderer": {
            "title": { "runs": [{ "text": "Exitin" }] },
            "subtitle": { "runs": runs.clone() },
            "navigationEndpoint": { "watchEndpoint": { "videoId": "v1" } }
        } });
        assert_eq!(
            home_track_artists(home_page_of(vec![card])),
            want,
            "{runs:?}"
        );
    }
}

#[test]
fn a_recorded_song_card_names_only_its_artist() {
    // The artist page's "From your library": `Song • Daft Punk`, as Listen again has them.
    let page = fixture_json("artist");
    let card = page
        .pointer("/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/5/musicCarouselShelfRenderer/contents/0")
        .unwrap()
        .clone();
    assert_eq!(
        card.pointer("/musicTwoRowItemRenderer/subtitle/runs/0/text"),
        Some(&json!("Song"))
    );
    assert_eq!(home_track_artists(home_page_of(vec![card])), ["Daft Punk"]);
}

/// The last page stands alone. Its first shelf has scrubbed creators, channels and photos.
fn community_playlists(page: &Value) -> Vec<featherplay_ytm::PlaylistSummary> {
    let more = convert::home_more(&page.to_string()).expect("parse");
    assert_eq!(more.more, None, "the recording ends here");
    assert_eq!(more.shelves[0].title, "Trending community playlists");
    more.shelves[0]
        .items
        .iter()
        .map(|i| match i {
            HomeItem::Playlist(p) => p.clone(),
            other => panic!("not a playlist: {other:?}"),
        })
        .collect()
}

#[test]
fn a_community_playlist_keeps_its_collage_and_wears_its_creators_avatar() {
    let [_, _, mut page] = home_fixture();
    let playlists = community_playlists(&page);
    assert_eq!(playlists.len(), 3);
    let p = &playlists[0];
    assert_eq!(p.title, "Hit 2026 - Canzoni del Momento 2026");
    assert_eq!(p.author.as_deref(), Some("Creator 1"));
    assert_eq!(p.views.as_deref(), Some("1.6M views"));
    assert!(
        p.thumbnail
            .as_deref()
            .is_some_and(|u| u.contains("fixture-collage-0"))
    );
    assert!(
        p.avatar
            .as_deref()
            .is_some_and(|u| u.contains("fixture-avatar-0=s96"))
    );

    // Without an avatar the same card keeps its author and collage.
    let item = page
        .pointer_mut("/continuationContents/sectionListContinuation/contents/0/musicCarouselShelfRenderer/contents/0/musicTwoRowItemRenderer")
        .and_then(Value::as_object_mut)
        .expect("item");
    item.remove("thumbnailCornerOverlay")
        .expect("avatar overlay");
    let without_avatar = &community_playlists(&page)[0];
    assert_eq!(without_avatar.avatar, None);
    assert_eq!(without_avatar.author, p.author);
    assert_eq!(without_avatar.thumbnail, p.thumbnail);
}

#[test]
fn home_skips_unknown_items_and_empty_or_broken_shelves() {
    let [mut first, second, _] = home_fixture();
    let mut pages = [first.to_string(), second.to_string()];
    let plain = convert::home(&pages).expect("unmodified shelves");
    let mut with_unknowns = first.clone();
    let shelves = browse_sections(&mut with_unknowns);
    let unknown = json!({ "musicMultiRowListItemRenderer": { "title": { "runs": [{ "text": "Episode" }] } } });
    shelves[0]["musicCarouselShelfRenderer"]["contents"]
        .as_array_mut()
        .unwrap()
        .insert(1, unknown.clone());
    shelves.insert(
        1,
        json!({ "musicCarouselShelfRenderer": {
            "header": { "musicCarouselShelfBasicHeaderRenderer": { "title": { "runs": [{ "text": "Podcasts" }] } } },
            "contents": [unknown]
        } }),
    );
    shelves.push(json!({ "musicTastebuilderShelfRenderer": {} }));
    pages[0] = with_unknowns.to_string();
    assert_eq!(
        convert::home(&pages).expect("unknown items"),
        plain,
        "unknown items"
    );

    let shelves = browse_sections(&mut first);
    // A header that isn't an object, a shelf without a title, items that aren't a list.
    shelves.insert(
        1,
        json!({ "musicCarouselShelfRenderer": { "header": "broken", "contents": [] } }),
    );
    let mut untitled = shelves[0].clone();
    untitled["musicCarouselShelfRenderer"]["header"] =
        json!({ "musicCarouselShelfBasicHeaderRenderer": {} });
    shelves.insert(2, untitled);
    shelves.insert(
        3,
        json!({ "musicImmersiveCarouselShelfRenderer": {
            "header": { "musicImmersiveCarouselShelfBasicHeaderRenderer": { "title": { "runs": [{ "text": "Odd" }] } } },
            "contents": { "not": "a list" }
        } }),
    );
    pages[0] = first.to_string();
    assert_eq!(
        convert::home(&pages).expect("broken shelves"),
        plain,
        "broken shelves"
    );
}

const BROWSE_SECTION: &str =
    "/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer";

#[track_caller]
fn browse_sections(page: &mut Value) -> &mut Vec<Value> {
    page.pointer_mut(&format!("{BROWSE_SECTION}/contents"))
        .and_then(Value::as_array_mut)
        .expect("browse sections")
}

/// A fresh identity (no history yet) can have no shelves or no contents at all.
#[test]
fn home_without_shelves_is_empty_not_an_error() {
    let [mut first, _, _] = home_fixture();
    let mut only_tastebuilder = first.clone();
    let section = first.pointer_mut(BROWSE_SECTION).unwrap();
    section.as_object_mut().unwrap().remove("contents");
    section.as_object_mut().unwrap().remove("continuations");
    *browse_sections(&mut only_tastebuilder) = vec![json!({"musicTastebuilderShelfRenderer": {}})];
    for (case, raw) in [
        ("empty section", first.to_string()),
        ("only tastebuilder", only_tastebuilder.to_string()),
        ("no contents", fixture("playlist_unavailable")),
    ] {
        assert_eq!(convert::home(&[raw]), Ok(vec![]), "{case}");
    }
}

/// Only the first page decides: a continuation that doesn't read is dropped, and the
/// shelves already read are kept.
#[test]
fn home_keeps_the_first_page_when_a_continuation_is_broken() {
    let [first, mut empty_continuation, _] = home_fixture();
    let first = first.to_string();
    let shelves = convert::home(std::slice::from_ref(&first)).expect("first page");
    assert!(!shelves.is_empty());
    empty_continuation["continuationContents"]["sectionListContinuation"]
        .as_object_mut()
        .unwrap()
        .remove("contents");
    for (case, broken) in [
        ("not JSON", "<html>".into()),
        ("empty continuation", empty_continuation.to_string()),
        (
            "server error",
            json!({ "error": { "code": 500 } }).to_string(),
        ),
    ] {
        let home = convert::home(&[first.clone(), broken]).expect(case);
        assert_eq!(home, shelves, "{case}");
    }
}

/// A first page in a layout we don't know is still an error: it isn't shown as empty.
#[test]
fn home_in_an_unknown_layout_is_a_parse_error() {
    let raw = json!({ "contents": { "someNewBrowseResultsRenderer": {} } }).to_string();
    assert!(matches!(convert::home(&[raw]), Err(ApiError::Parse(_))));
    assert!(matches!(
        convert::home(&["<html>".into()]),
        Err(ApiError::Parse(_))
    ));
    // A later page read on its own must signal a failure so Home can offer a retry.
    for bad in ["<html>", r#"{"unexpected": 1}"#] {
        assert!(convert::home_more(bad).is_err(), "{bad}");
    }
}

/// The recording stops at a page without a next one, so no test met what the service sends
/// for the token of the last page: Home's outer page with an empty tab.
#[test]
fn the_page_after_homes_last_one_is_the_end() {
    let [mut page, ..] = home_fixture();
    page.pointer_mut("/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer")
        .and_then(Value::as_object_mut)
        .unwrap()
        .remove("content")
        .expect("content");
    let page = page.to_string();
    assert_eq!(convert::home_more(&page), Ok(Default::default()));
    let first = convert::home(&[page]).expect_err("a first page has content");
    assert!(first.to_string().contains("tabs > tabRenderer"), "{first}");
}

/// Reopening another identity's private playlist after a switch: the answer has no
/// contents at all (scrubbed recording). That's "not available", not a parse failure.
#[test]
fn a_playlist_this_identity_cannot_see_is_not_found() {
    let raw = fixture("playlist_unavailable");
    let id = PlaylistId("PLx".into());
    assert_eq!(convert::playlist_head(&raw, &id), Err(ApiError::NotFound));
    let missing = r#"{"responseContext":{},"microformat":{"microformatDataRenderer":{}}}"#;
    assert_eq!(
        convert::playlist_head(missing, &id),
        Err(ApiError::NotFound)
    );
    let signed_out = r#"{"responseContext":{"mainAppWebResponseContext":{"loggedOut":true}}}"#;
    assert_eq!(
        convert::playlist_head(signed_out, &id),
        Err(ApiError::AuthExpired)
    );
    assert_eq!(
        convert::playlist_summary(&raw, &id),
        Err(ApiError::NotFound)
    );
    assert_eq!(
        convert::PlaylistPaging::default().read(&raw),
        Err(ApiError::NotFound)
    );
    assert_eq!(convert::playlist_tracks(&[raw]), Err(ApiError::NotFound));
}

const PLAYLIST_HEADER: &str = "/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/0/musicResponsiveHeaderRenderer";

#[test]
fn liked_music_header_has_no_author() {
    let raw = fixture("liked_songs");
    let s = convert::playlist_summary(&raw, &PlaylistId("VLLM".into())).expect("parse");
    assert_eq!(s.id, PlaylistId("LM".into()));
    assert_eq!(s.title, "Liked Music");
    assert_eq!(s.author, None);
    // The fixture shows "41 songs • 2 hours, 11 minutes".
    assert_eq!(s.count, Some(41));
    assert!(
        s.thumbnail
            .as_deref()
            .is_some_and(|u| u.ends_with("-1200.png")),
        "largest cover expected, got {:?}",
        s.thumbnail
    );
}

#[test]
fn header_without_author_matches_typed_parse() {
    let raw = fixture("playlist");
    let id = PlaylistId("PLx".into());
    let typed = convert::playlist_summary(&raw, &id).expect("parse");
    assert_eq!(typed.author.as_deref(), Some("Carlos Antonio"));

    let mut v: Value = serde_json::from_str(&raw).unwrap();
    let header = v.pointer_mut(PLAYLIST_HEADER).unwrap();
    let header = header.as_object_mut().unwrap();
    header.remove("facepile");
    header.remove("straplineTextOne");
    let fallback = convert::playlist_summary(&v.to_string(), &id).expect("parse without author");
    assert_eq!(fallback.author, None);
    assert_eq!(fallback.title, typed.title);
    assert_eq!(fallback.count, typed.count);
    assert_eq!(fallback.thumbnail, typed.thumbnail);
}

#[test]
fn fixtures_contain_no_redacted_leaks() {
    let account = std::env::var("FEATHERPLAY_ACCOUNT_NAME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let mut checked = 0;
    for entry in std::fs::read_dir(fixtures_dir()).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            !text.contains("@gmail.com"),
            "{name} contains an email address"
        );
        if let Some(a) = &account {
            // The message names the file only, never the account.
            assert!(
                !text.contains(a.as_str()),
                "{name} contains the account name"
            );
        }
        serde_json::from_str::<Value>(&text).unwrap_or_else(|_| panic!("{name} is not valid JSON"));
        checked += 1;
    }
    assert!(
        checked >= 9,
        "expected the recorded fixtures, found {checked}"
    );
}

#[test]
fn account_info_reads_the_menu_header() {
    let info = convert::account_info(&fixture("account_menu")).expect("parse");
    // The recording is scrubbed: placeholders only.
    assert_eq!(info.name, "Test Listener");
    // The recorded account has no channel, so no handle.
    assert_eq!(info.handle, None);
    assert_eq!(
        info.photo.as_deref(),
        Some("https://yt3.ggpht.com/placeholder-account-photo=s108-c-k-c0x00ffffff-no-rj")
    );
}

#[test]
fn account_info_reads_handle_and_widest_photo() {
    let mut v = fixture_json("account_menu");
    let header = v
        .pointer_mut(
            "/actions/0/openPopupAction/popup/multiPageMenuRenderer/header/activeAccountHeaderRenderer",
        )
        .unwrap();
    header["channelHandle"] = json!({"runs": [{"text": "@testlistener"}]});
    header["accountPhoto"]["thumbnails"] = json!([
        {"url": "https://yt3.ggpht.com/p=s48", "width": 48, "height": 48},
        {"url": "https://yt3.ggpht.com/p=s176", "width": 176, "height": 176},
        {"url": "https://yt3.ggpht.com/p=s88", "width": 88, "height": 88}
    ]);
    let info = convert::account_info(&v.to_string()).expect("parse");
    assert_eq!(info.handle.as_deref(), Some("@testlistener"));
    assert_eq!(info.photo.as_deref(), Some("https://yt3.ggpht.com/p=s176"));
}

#[test]
fn account_info_signed_out_is_auth_expired() {
    let signed_out = json!({
        "responseContext": {"serviceTrackingParams": [
            {"service": "GFEEDBACK", "params": [{"key": "logged_in", "value": "0"}]}
        ]},
        "actions": []
    });
    assert_eq!(
        convert::account_info(&signed_out.to_string()),
        Err(featherplay_ytm::ApiError::AuthExpired)
    );
    let unknown = json!({"actions": []});
    assert!(matches!(
        convert::account_info(&unknown.to_string()),
        Err(featherplay_ytm::ApiError::Parse(_))
    ));
}

/// By the service's own id, wherever the account stands among the signed-in ones.
#[test]
fn an_account_is_the_same_one_after_another_sign_in() {
    use featherplay_ytm::Identity;
    let user = "100000000000000000003";
    let whose = |id: &str, identity: &Identity| {
        let mut v = fixture_json("account_switcher");
        v["data"]["responseContext"]["mainAppWebResponseContext"]["datasyncId"] = id.into();
        convert::whose(&v.to_string(), identity)
    };
    let [first, second] = [0, 2].map(|at| Identity::new(at, None).unwrap());
    let brand = Identity::new(2, Some("77")).unwrap();
    let raw = fixture("account_switcher");
    assert_eq!(convert::whose(&raw, &first).as_deref(), Ok(user));
    assert_eq!(convert::whose(&raw, &second).as_deref(), Ok(user));
    let own = format!("{user}/77");
    assert_eq!(whose(&format!("77||{user}"), &brand), Ok(own));
    assert!(matches!(whose("", &first), Err(ApiError::Parse(_))));
}

#[test]
fn accounts_lists_every_identity_once_in_switcher_order() {
    use featherplay_ytm::Identity;
    // The endpoint answers with the anti-hijacking prefix; the fixture is stored without it.
    let raw = format!(")]}}'\n{}", fixture("account_switcher"));
    let list = convert::accounts(&raw, &Identity::default()).expect("parse");
    let keys: Vec<String> = list.iter().map(|a| a.identity.key()).collect();
    // The active account's own section first, then each Google account's identities.
    assert_eq!(keys, ["2", "0", "0/100000000000000000002", "1"]);
    assert_eq!(
        list.iter().map(|a| a.premium).collect::<Vec<_>>(),
        [Some(false), Some(true), Some(true), Some(false)]
    );
    let names: Vec<&str> = list.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Test Listener",
            "Test Listener",
            "Test Channel",
            "Second Listener"
        ]
    );
    // Only the active identity carries its handle; the others have a byline.
    assert_eq!(list[0].handle.as_deref(), Some("@testlistener"));
    assert!(list[1..].iter().all(|a| a.handle.is_none()));
    assert_eq!(list[1].byline.as_deref(), Some("No channel"));
    assert!(!list[1].has_channel);
    assert_eq!(list[2].byline.as_deref(), Some("12 subscribers"));
    assert!(list[2].has_channel);
    assert_eq!(
        list[2].photo.as_deref(),
        Some("https://yt3.ggpht.com/placeholder-account-c=s36-c-k-c0x00ffffff-no-rj")
    );
    // Sent without an identity: the server's selection is the active one.
    let active: Vec<bool> = list.iter().map(|a| a.active).collect();
    assert_eq!(active, [true, false, false, false]);
    // Debug never shows the names.
    assert!(!format!("{list:?}").contains("Listener"));
}

#[test]
fn accounts_marks_the_identity_sent_as_active() {
    use featherplay_ytm::Identity;
    let raw = fixture("account_switcher");
    let brand = Identity::new(0, Some("100000000000000000002")).unwrap();
    let list = convert::accounts(&raw, &brand).expect("parse");
    let active: Vec<String> = list
        .iter()
        .filter(|a| a.active)
        .map(|a| a.identity.key())
        .collect();
    assert_eq!(active, ["0/100000000000000000002"]);
    // An identity the switcher doesn't list falls back to the server's selection.
    let gone = Identity::new(7, None).unwrap();
    let list = convert::accounts(&raw, &gone).expect("parse");
    assert!(list[0].active && list.iter().filter(|a| a.active).count() == 1);
}

#[test]
fn accounts_without_saved_identity_marks_the_google_account_the_session_acts_as() {
    use featherplay_ytm::Identity;
    let active_keys = |v: &Value, current: &Identity| -> Vec<String> {
        convert::accounts(&v.to_string(), current)
            .expect("parse")
            .into_iter()
            .filter(|a| a.active)
            .map(|a| a.identity.key())
            .collect()
    };
    let mut v = fixture_json("account_switcher");
    // Server's switcher marks the brand account (0/100000000000000000002) as isSelected,
    // while requests with Identity::default() send no X-Goog-PageId and act as Google account 0.
    v.pointer_mut("/data/actions/0/getMultiPageMenuAction/menu/multiPageMenuRenderer/sections/0/accountSectionListRenderer/contents/0/accountItemSectionRenderer/contents/0/accountItem")
        .unwrap()["isSelected"] = json!(false);
    v.pointer_mut("/data/actions/0/getMultiPageMenuAction/menu/multiPageMenuRenderer/sections/1/accountSectionListRenderer/contents/0/accountItemSectionRenderer/contents/1/accountItem")
        .unwrap()["isSelected"] = json!(true);

    // 1. Response datasyncId names Google account 0 ("100000000000000000001||").
    v["data"]["responseContext"]["mainAppWebResponseContext"]["datasyncId"] =
        json!("100000000000000000001||");
    assert_eq!(active_keys(&v, &Identity::default()), ["0"]);
    assert_eq!(
        convert::whose(&v.to_string(), &Identity::default()).unwrap(),
        "100000000000000000001"
    );

    // 2. Even if datasyncId carries "brand||user", default requests have no page_id and act as user.
    v["data"]["responseContext"]["mainAppWebResponseContext"]["datasyncId"] =
        json!("100000000000000000002||100000000000000000001");
    assert_eq!(active_keys(&v, &Identity::default()), ["0"]);

    // 3. Without datasyncId at all, fall back from the selected brand account to its Google account.
    v["data"]["responseContext"]["mainAppWebResponseContext"]
        .as_object_mut()
        .unwrap()
        .remove("datasyncId");
    assert_eq!(active_keys(&v, &Identity::default()), ["0"]);

    // 4. An explicit brand identity still marks the brand account.
    let brand = Identity::new(0, Some("100000000000000000002")).unwrap();
    assert_eq!(active_keys(&v, &brand), ["0/100000000000000000002"]);
}

#[test]
fn accounts_skips_disabled_items_and_reads_signed_out() {
    use featherplay_ytm::{ApiError, Identity};
    let mut v = fixture_json("account_switcher");
    let path = "/data/actions/0/getMultiPageMenuAction/menu/multiPageMenuRenderer/sections/2/accountSectionListRenderer/contents/0/accountItemSectionRenderer/contents/0/accountItem";
    for (badge, expected) in [
        (json!([{"simpleText": "YouTube Music Premium"}]), Some(true)),
        (json!([]), Some(false)),
        (json!(null), None),
        (json!([{"simpleText": "Unrecognized plan"}]), None),
    ] {
        v.pointer_mut(path).unwrap()["unlimitedStatus"] = badge;
        let list = convert::accounts(&v.to_string(), &Identity::default()).unwrap();
        assert_eq!(list.last().unwrap().premium, expected);
    }
    let item = v.pointer_mut(path).unwrap().as_object_mut().unwrap();
    item.remove("unlimitedStatus");
    item.remove("hasChannel");
    let list = convert::accounts(&v.to_string(), &Identity::default()).unwrap();
    assert_eq!(list.last().unwrap().premium, None);
    v.pointer_mut(path).unwrap()["isDisabled"] = json!(true);
    let list = convert::accounts(&v.to_string(), &Identity::default()).expect("parse");
    assert_eq!(list.len(), 3);
    assert!(list.iter().all(|a| a.identity.key() != "1"));

    let mut out = fixture_json("account_switcher");
    out["data"]["responseContext"]["mainAppWebResponseContext"]["loggedOut"] = json!(true);
    assert_eq!(
        convert::accounts(&out.to_string(), &Identity::default()),
        Err(ApiError::AuthExpired)
    );
    assert!(matches!(
        convert::accounts(r#"{"code":"SUCCESS","data":{}}"#, &Identity::default()),
        Err(ApiError::Parse(_))
    ));
}

#[test]
fn identity_keys_round_trip_and_reject_edits() {
    use featherplay_ytm::Identity;
    let brand = Identity::new(0, Some("100000000000000000002")).unwrap();
    assert_eq!(Identity::from_key(&brand.key()), Some(brand.clone()));
    assert_eq!(brand.auth_user(), Some(0));
    assert_eq!(brand.page_id(), Some("100000000000000000002"));
    let second = Identity::new(2, None).unwrap();
    assert_eq!(second.key(), "2");
    assert_eq!(Identity::from_key("2"), Some(second));
    assert_eq!(Identity::from_key(""), Some(Identity::default()));
    assert!(Identity::default().is_default());
    for bad in [
        "x",
        "-1",
        "0/",
        "0/12a",
        "1000",
        "0/1/2",
        "/5",
        "0/1\r\nX: y",
    ] {
        assert_eq!(Identity::from_key(bad), None, "{bad:?}");
    }
    // Debug shows the shape only, never the page id.
    assert!(!format!("{brand:?}").contains("1000"));
}

#[test]
fn plain_lyrics_come_from_the_watch_next_lyrics_tab_and_its_browse_page() {
    use featherplay_ytm::PlainLyrics;
    // The recorded watch-next response has a Lyrics tab among Up next, Comments and Related.
    let next = fixture("radio");
    assert_eq!(
        convert::lyrics_browse_id(&next).expect("parse"),
        Some("MPLYt_dMHztPsrDgN-7".to_string())
    );
    // A track without lyrics: the tab is there, unselectable, with no endpoint.
    let mut v: Value = serde_json::from_str(&next).unwrap();
    let tab = v
        .pointer_mut("/contents/singleColumnMusicWatchNextResultsRenderer/tabbedRenderer/watchNextTabbedResultsRenderer/tabs/1/tabRenderer")
        .unwrap();
    tab.as_object_mut().unwrap().remove("endpoint");
    tab["unselectable"] = json!(true);
    assert_eq!(
        convert::lyrics_browse_id(&v.to_string()).expect("parse"),
        None
    );

    // The lyrics browse page, in the shape ytmusicapi reads.
    let page = json!({"contents": {"sectionListRenderer": {"contents": [
        {"musicDescriptionShelfRenderer": {
            "description": {"runs": [{"text": "First line\nSecond line"}]},
            "footer": {"runs": [{"text": "Source: LyricFind"}]}
        }}
    ]}}});
    assert_eq!(
        convert::lyrics(&page.to_string()).expect("parse"),
        Some(PlainLyrics {
            text: "First line\nSecond line".into(),
            source: Some("Source: LyricFind".into()),
        })
    );
    let none = json!({"contents": {"messageRenderer": {"text": {"runs": [{"text": "Lyrics not available"}]}}}});
    assert_eq!(convert::lyrics(&none.to_string()).expect("parse"), None);
}

#[test]
fn timed_lyrics_come_from_the_mobile_lyrics_page_in_order_of_their_start() {
    // Recorded from the mobile client's Lyrics tab page, the words replaced by placeholders.
    let timed = convert::timed_lyrics(&fixture("timed_lyrics"))
        .expect("parse")
        .expect("timed lines");
    assert_eq!(timed.lines.len(), 51);
    assert_eq!(timed.lines[0].start, Duration::from_millis(250));
    assert_eq!(timed.lines[0].text, "Placeholder line 1");
    assert_eq!(timed.lines[50].start, Duration::from_millis(269_750));
    assert!(timed.lines.windows(2).all(|w| w[0].start <= w[1].start));
    assert_eq!(timed.source.as_deref(), Some("Source: Musixmatch"));
}

#[test]
fn a_timed_line_longer_than_a_songs_makes_the_lyrics_untimed() {
    let page = |len: usize| {
        let mut page = fixture_json("timed_lyrics");
        page.pointer_mut("/contents/elementRenderer/newElement/type/componentType/model/timedLyricsModel/lyricsData/timedLyricsData/3/lyricLine")
            .map(|line| *line = "é".repeat(len).into())
            .expect("a line");
        convert::timed_lyrics(&page.to_string()).expect("parse")
    };
    assert_eq!(page(5_000).expect("timed").lines.len(), 51);
    assert_eq!(page(5_001), None);
}

#[test]
fn untimed_mobile_lyrics_are_not_timed_lyrics() {
    // Most songs: the same lines with no cueRange, laid out static.
    let page = json!({"contents": {"elementRenderer": {"newElement": {"type": {"componentType": {
        "model": {"timedLyricsModel": {"lyricsData": {
            "timedLyricsData": [{"lyricLine": "First line"}, {"lyricLine": "Second line"}],
            "sourceMessage": "Source: LyricFind",
            "staticLayout": true
        }}}
    }}}}}});
    assert_eq!(
        convert::timed_lyrics(&page.to_string()).expect("parse"),
        None
    );
    let none = json!({"contents": {"messageRenderer": {"text": {"runs": [{"text": "Lyrics not available"}]}}}});
    assert_eq!(
        convert::timed_lyrics(&none.to_string()).expect("parse"),
        None
    );
}

const SHELF_ROWS: &str = "/contents/twoColumnBrowseResultsRenderer/secondaryContents/sectionListRenderer/contents/0/musicShelfRenderer/contents";

/// An album row without a duration column (or a plays column) is kept without a length;
/// the album's other rows are unchanged.
#[test]
fn an_album_row_without_a_duration_is_kept_without_one() {
    let id = AlbumId("MPREb_dMHztPsrDgN".into());
    let raw = fixture("album");
    let plain = convert::album(&raw, &id).expect("parse");
    let mut v: Value = serde_json::from_str(&raw).unwrap();
    let rows = v.pointer_mut(SHELF_ROWS).unwrap().as_array_mut().unwrap();
    let r = rows[3]["musicResponsiveListItemRenderer"]
        .as_object_mut()
        .unwrap();
    r.remove("fixedColumns");
    r["flexColumns"].as_array_mut().unwrap().truncate(1);
    let album = convert::album(&v.to_string(), &id).expect("parse");
    assert_eq!(album.summary, plain.summary);
    assert_eq!(album.tracks.len(), plain.tracks.len());
    assert_eq!(album.tracks[3].id, plain.tracks[3].id);
    assert_eq!(album.tracks[3].duration, None);
    assert_eq!(album.tracks[4], plain.tracks[4]);
}

const PLAYLIST_ROWS: &str = "/contents/twoColumnBrowseResultsRenderer/secondaryContents/sectionListRenderer/contents/0/musicPlaylistShelfRenderer/contents";

#[track_caller]
fn playlist_rows(page: &mut Value) -> &mut Vec<Value> {
    page.pointer_mut(PLAYLIST_ROWS)
        .and_then(Value::as_array_mut)
        .expect("playlist rows")
}

/// A collaborative playlist (recorded 2026-10-30, scrubbed): its rows carry votes and
/// contributor avatars, and the duration is the third flex column. There is no fixed
/// column at all, which failed the whole playlist. Its header reads too.
#[test]
fn a_collaborative_playlist_reads_rows_without_a_fixed_column() {
    let raw = fixture("playlist_collaborative");
    let s = convert::playlist_summary(&raw, &PlaylistId("VLPLzzTestColab".into())).expect("parse");
    assert_eq!(s.id, PlaylistId("PLzzTestColab".into()));
    assert_eq!(s.title, "Test Playlist");
    assert_eq!(s.count, Some(3));

    let tracks = convert::playlist_tracks(&[raw]).expect("parse");
    let ids: Vec<&str> = tracks.iter().map(|t| t.id.0.as_str()).collect();
    assert_eq!(ids, ["xJtqXz521mM", "I1OzfxybATE", "5khS_KwMC_g"]);
    let secs: Vec<Option<u64>> = tracks
        .iter()
        .map(|t| t.duration.map(|d| d.as_secs()))
        .collect();
    assert_eq!(secs, [Some(221), Some(268), Some(231)]);
    let first = &tracks[0];
    assert_eq!(first.title, "오늘부터 우리는 (Me Gustas tu)");
    assert_eq!(first.video_type, VideoType::Song);
    assert_eq!(first.artists.len(), 1);
    assert_eq!(first.artists[0].name, "GFRIEND");
    assert_eq!(
        first.artists[0].id,
        Some(ArtistId("UCKrKo2mifcYmM86K_suNz2Q".into()))
    );
    assert_eq!(
        first.album.as_ref().map(|a| a.id.clone()),
        Some(AlbumId("MPREb_JqteeWRhoVl".into()))
    );
    assert!(first.thumbnail.is_some());
}

/// An album's own playlist (`OLAK5uy_…`, recorded 2026-10-31 for pasted links, scrubbed of
/// its response context): no header at all, only the rows. The summary comes from them.
#[test]
fn an_album_playlist_without_a_header_reads_from_its_rows() {
    let raw = fixture("playlist_album");
    let id = PlaylistId("OLAK5uy_kfP7kUsS6hmTXdnO5JlTVRSn-LLt1bqtM".into());
    let tracks = convert::playlist_tracks(std::slice::from_ref(&raw)).expect("rows");
    assert_eq!(tracks.len(), 13);
    let s = convert::playlist_summary(&raw, &id).expect("summary");
    assert_eq!(s.id, id);
    assert_eq!(s.title, "OutRun");
    assert_eq!(s.author.as_deref(), Some("Kavinsky"));
    assert_eq!(s.count, Some(13));
    assert!(s.thumbnail.is_some());
}

/// A playlist page with neither a header nor rows is still a parse error.
#[test]
fn a_page_without_header_or_rows_is_a_parse_error() {
    let mut v = fixture_json("playlist_album");
    playlist_rows(&mut v).clear();
    let id = PlaylistId("OLAK5uy_x".into());
    assert!(matches!(
        convert::playlist_summary(&v.to_string(), &id),
        Err(ApiError::Parse(_))
    ));
}

/// Removes every duration from row `i`: the fixed column, and a flex column that reads
/// as a duration.
fn strip_duration(rows: &mut [Value], i: usize) {
    let r = rows[i]["musicResponsiveListItemRenderer"]
        .as_object_mut()
        .unwrap();
    r.remove("fixedColumns");
    let flex = r["flexColumns"].as_array_mut().unwrap();
    flex.retain(|c| {
        let t = c
            .pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs/0/text")
            .and_then(Value::as_str)
            .unwrap_or_default();
        convert::parse_duration(t).is_none()
    });
}

/// A row with no duration anywhere is still a track, shown without a length.
#[test]
fn a_row_without_any_duration_is_kept_without_one() {
    for name in ["playlist", "playlist_collaborative"] {
        let raw = fixture(name);
        let plain = convert::playlist_tracks(std::slice::from_ref(&raw)).expect("parse");
        let mut v: Value = serde_json::from_str(&raw).unwrap();
        strip_duration(playlist_rows(&mut v), 1);
        let tracks = convert::playlist_tracks(&[v.to_string()]).expect(name);
        assert_eq!(tracks.len(), plain.len(), "{name}");
        assert_eq!(tracks[1].id, plain[1].id, "{name}");
        assert_eq!(tracks[1].duration, None, "{name}");
        assert_eq!(tracks[1].album, plain[1].album, "{name}");
        assert_eq!(tracks[0], plain[0], "{name}");
    }
}

/// A greyed-out row is skipped, as before; the others stay.
#[test]
fn a_greyed_out_row_is_skipped() {
    let raw = fixture("playlist");
    let plain = convert::playlist_tracks(std::slice::from_ref(&raw)).expect("parse");
    let mut v: Value = serde_json::from_str(&raw).unwrap();
    let rows = playlist_rows(&mut v);
    rows[2]["musicResponsiveListItemRenderer"]["musicItemRendererDisplayPolicy"] =
        json!("MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT");
    let tracks = convert::playlist_tracks(&[v.to_string()]).expect("parse");
    assert_eq!(tracks.len(), plain.len() - 1);
    assert!(tracks.iter().all(|t| t.id != plain[2].id));
}

/// A playlist with a song, a video that isn't music and another song (recorded 2026-12-24,
/// scrubbed). The service greys the video out like a song that is gone, but it plays. What is
/// really gone stays out and is counted, whichever way it says so.
#[test]
fn a_greyed_out_video_that_is_not_music_stands_at_its_place_and_what_is_gone_is_counted() {
    let page = |change: &dyn Fn(&mut Vec<Value>)| {
        let mut v = fixture_json("playlist");
        let Value::Array(mut rows) = fixture_json("playlist_plain_video_rows") else {
            panic!("no rows");
        };
        change(&mut rows);
        *playlist_rows(&mut v) = rows;
        let id = PlaylistId("PLx".into());
        convert::playlist_first(&v.to_string(), &id).unwrap().0
    };
    let ids = |p: &featherplay_ytm::Playlist| {
        let ids = p.tracks.iter().map(|t| t.id.0.clone());
        ids.collect::<Vec<_>>().join(" ")
    };
    let all = page(&|_| {});
    assert_eq!(ids(&all), "lYBUbBu4W08 jNQXAC9IVRw 4D7u5KF7SP8");
    assert_eq!(all.gone, 0);
    let video = &all.tracks[1];
    assert_eq!(video.title, "Me at the zoo");
    assert_eq!(video.artists[0].name, "jawed");
    assert_eq!(video.duration, Some(Duration::from_secs(19)));
    assert_eq!(video.video_type, VideoType::UserVideo);
    assert!(video.thumbnail.is_some());
    assert_eq!(all.entries[1], Some(EntryId("ENTRY1".into())));

    const ROW: &str = "/musicResponsiveListItemRenderer";
    let at = |row: &mut Value, path: &str, to: Value| {
        *row.pointer_mut(&format!("{ROW}{path}")).unwrap() = to;
    };
    let grey = json!("MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT");
    let gone = page(&|rows| {
        rows[2]["musicResponsiveListItemRenderer"]["musicItemRendererDisplayPolicy"] = grey.clone();
    });
    assert_eq!(
        (ids(&gone).as_str(), gone.gone, &gone.gone_at[..]),
        ("lYBUbBu4W08 jNQXAC9IVRw", 1, &[2][..])
    );

    // A video that is gone, and a song without a link, which has a cover.
    let cover = json!([{ "url": "https://yt3.googleusercontent.com/x=w60-h60", "width": 60, "height": 60 }]);
    for (path, to) in [
        ("/fixedColumns", json!([])),
        (
            "/flexColumns/1/musicResponsiveListItemFlexColumnRenderer/text",
            json!({}),
        ),
        (
            "/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails",
            cover,
        ),
    ] {
        let gone = page(&|rows| at(&mut rows[1], path, to.clone()));
        assert_eq!(
            (ids(&gone).as_str(), gone.gone, &gone.gone_at[..]),
            ("lYBUbBu4W08 4D7u5KF7SP8", 1, &[1][..]),
            "{path}"
        );
    }
}

/// The first page ends with a continuation item; the next page comes as an
/// `appendContinuationItemsAction`, here with a row that has no duration. Both pages'
/// rows are read, in order, and the token is found on each page.
#[test]
fn a_continuation_with_a_row_without_duration_reads() {
    let mut first = fixture_json("playlist");
    let first_rows = playlist_rows(&mut first);
    let first_count = first_rows.len();
    first_rows.push(json!({ "continuationItemRenderer": { "continuationEndpoint": {
        "continuationCommand": { "token": "NEXT_PAGE_TOKEN", "request": "CONTINUATION_REQUEST_TYPE_BROWSE" }
    } } }));

    let mut liked = fixture_json("liked_songs");
    let rows = playlist_rows(&mut liked);
    strip_duration(rows, 0);
    let more = rows.len();
    let second = json!({ "onResponseReceivedActions": [ { "appendContinuationItemsAction": {
        "continuationItems": rows
    } } ] });

    let (first, second) = (first.to_string(), second.to_string());
    let mut paging = convert::PlaylistPaging::default();
    assert_eq!(
        paging.read(&first).expect("first").token.as_deref(),
        Some("NEXT_PAGE_TOKEN")
    );
    assert_eq!(paging.read(&second).expect("second").token, None);

    let tracks = convert::playlist_tracks(&[first, second]).expect("parse");
    assert_eq!(tracks.len(), first_count + more);
    let liked_first = convert::playlist_tracks(&[liked.to_string()]).expect("liked")[0].clone();
    let joined = &tracks[first_count];
    assert_eq!(joined.id, liked_first.id);
    assert_eq!(joined.duration, None);
}

/// The same mix read whole, by page and for its tokens alone. A repeated page can
/// carry a token that would send the reader round again, so check against the recording's
/// expected stopping point as well as comparing the readers.
#[track_caller]
fn mix_tracks(
    pages: &[String],
    expected: &[(usize, Option<&str>)],
) -> Vec<featherplay_core::model::Track> {
    assert_eq!(pages.len(), expected.len());
    let whole = convert::playlist_tracks(pages).expect("whole mix");
    let mut paging = convert::PlaylistPaging::default();
    let mut offset = 0;
    for (i, (page, &(count, token))) in pages.iter().zip(expected).enumerate() {
        let rows = paging
            .read(page)
            .unwrap_or_else(|e| panic!("page {i}: {e:?}"));
        assert_eq!(rows.entries.len(), count, "page {i} entries");
        assert_eq!(rows.tracks.len(), count, "page {i} tracks");
        assert_eq!(rows.tracks, whole[offset..offset + count], "page {i} order");
        assert_eq!(rows.token.as_deref(), token, "page {i} next");
        offset += count;
    }
    assert_eq!(offset, whole.len(), "all tracks accounted for");
    whole
}

fn ids(tracks: &[featherplay_core::model::Track]) -> Vec<&str> {
    tracks.iter().map(|t| t.id.0.as_str()).collect()
}

/// A mix ("Archive Mix", recorded 2026-11-09 and scrubbed, its id too, as a mix is made for
/// one listener; the first page is cut to five of its songs): a playlist page like any other, except that its last row always offers a
/// next page, and the answer to the last one has nothing in it. The list ends there. It
/// read as a page in an unknown layout, which failed the whole mix.
#[test]
fn a_mix_ends_at_the_empty_answer_to_its_last_continuation() {
    let pages = fixture_pages("playlist_mix");
    let id = PlaylistId("VLRDTMAK5uy_FIXTURE_MIX_100000000000000000000".into());
    let s = convert::playlist_summary(&pages[0], &id).expect("header");
    assert_eq!(s.title, "Archive Mix");
    assert_eq!(s.author.as_deref(), Some("YouTube Music"));
    // A mix's header doesn't say how many songs it has.
    assert_eq!(s.count, None);
    assert!(s.thumbnail.is_some());

    let (mix, _) = convert::playlist_first(&pages[0], &id).expect("mix first");
    assert_eq!(mix.added.len(), mix.tracks.len());
    assert!(
        mix.added.iter().all(Option::is_none),
        "mixes carry no date added"
    );

    let tracks = mix_tracks(
        &pages,
        &[
            (5, Some("CONTINUATION_1")),
            (3, Some("CONTINUATION_2")),
            (0, None),
        ],
    );
    assert_eq!(
        ids(&tracks),
        [
            "STsjU8qow-M",
            "0q2MYILxzpE",
            "XqJosdWocto",
            "GwiNZNJxTN8",
            "6ThfS7mQUqM",
            "-V817A5o_NM",
            "Vr68FBT8Jr0",
            "Ez-6-5E5H6c"
        ]
    );
    let first = &tracks[0];
    assert_eq!(first.video_type, VideoType::Song);
    assert!(first.duration.is_some() && !first.artists.is_empty() && first.album.is_some());
}

/// The end of another mix ("Discover Mix", recorded the same day, scrubbed): asked for
/// what follows its last four rows, the service hands out the first three of them again,
/// then the fourth, then the three again, with the same two tokens, round and round. Each
/// song is listed once.
#[test]
fn a_mix_whose_continuations_go_round_lists_each_song_once() {
    let pages = fixture_pages("playlist_mix_round");
    let tracks = mix_tracks(&pages, &[(4, Some("CONTINUATION_1")), (0, None), (0, None)]);
    assert_eq!(
        ids(&tracks),
        ["-GEf9-TtU10", "zt6R4ejez5Q", "o2OZLe2j9so", "OnGf-JgMaSU"]
    );
}

/// A library grid item, as the library's playlists page lists it, with `menu` as its
/// menu's items.
fn library_item(id: &str, title: &str, menu: Value) -> Value {
    json!({ "musicTwoRowItemRenderer": {
        "title": { "runs": [ { "text": title, "navigationEndpoint": {
            "browseEndpoint": { "browseId": format!("VL{id}") } } } ] },
        "subtitle": { "runs": [ { "text": "12 tracks" } ] },
        "menu": { "menuRenderer": { "items": menu } }
    } })
}

/// The library's playlists page with these grid items.
fn library_page(items: Vec<Value>) -> String {
    json!({ "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [ { "tabRenderer": {
        "content": { "sectionListRenderer": { "contents": [ { "gridRenderer": { "items": items } } ] } }
    } } ] } } })
    .to_string()
}

/// Feed recorded Music cards to the two library readers. The signed web
/// grid need not invent a second playlist for either kind.
#[test]
fn music_library_recognises_curated_playlists_and_album_save_targets() {
    let source = fixture_json("artist");
    let shelves = source
        .pointer("/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents")
        .unwrap().as_array().unwrap();
    let cards = shelves
        .iter()
        .filter_map(|s| {
            s.pointer("/musicCarouselShelfRenderer/contents")?
                .as_array()
        })
        .flatten()
        .cloned()
        .collect();
    let page = [library_page(cards)];
    assert!(
        convert::library_playlists(&page)
            .unwrap()
            .iter()
            .any(|p| p.id.0.starts_with("RDCLAK5uy_"))
    );
    assert!(convert::library_albums(&page).unwrap().iter().any(|a| {
        a.list
            .as_ref()
            .is_some_and(|id| id.0.starts_with("OLAK5uy_"))
    }));
}

#[test]
fn podcast_library_follows_grid_pages_and_identifies_feeds_by_id() {
    let first = library_page(vec![json!({"musicTwoRowItemRenderer": {}})]);
    assert!(
        convert::library_podcasts(std::slice::from_ref(&first))
            .unwrap()
            .is_empty()
    );
    let next = json!({"continuationContents":{"gridContinuation":{"items":[
        library_item("RDPN", "Nuovi episodi", json!([])),
        library_item("PLother", "Other playlist", json!([])),
        {"musicTwoRowItemRenderer":{
            "title":{"runs":[{"text": "New episodes"}]},
            "navigationEndpoint":{"browseEndpoint":{"browseId":"MPSPPLshow"}}
        }}
    ]}}})
    .to_string();
    let pages = [first, next];
    let podcasts = convert::library_podcasts(&pages).unwrap();
    assert_eq!(podcasts.len(), 2);
    assert_eq!(podcasts[0].id.0, "RDPN");
    assert_eq!(podcasts[1].id.0, "MPSPPLshow");
    let music = convert::library_playlists(&pages).unwrap();
    assert_eq!(music.len(), 1);
    assert_eq!(music[0].id.0, "PLother");
}

/// The library toggle a saved playlist's menu carries ("Remove playlist from library"),
/// shaped as search results have it (search_playlists.json).
fn library_toggle(id: &str) -> Value {
    json!({ "toggleMenuServiceItemRenderer": {
        "defaultIcon": { "iconType": "BOOKMARK_BORDER" },
        "defaultServiceEndpoint": { "likeEndpoint": { "status": "LIKE", "target": { "playlistId": id } } },
        "isToggled": true,
        "toggledIcon": { "iconType": "BOOKMARK" },
        "toggledServiceEndpoint": { "likeEndpoint": { "status": "INDIFFERENT", "target": { "playlistId": id } } }
    } })
}

/// A library playlist with a library toggle is saved, not owned; one without it is the
/// account's own.
#[test]
fn a_library_playlist_is_owned_unless_it_has_a_library_toggle() {
    let delete = json!({ "menuNavigationItemRenderer": {
        "icon": { "iconType": "DELETE" },
        "navigationEndpoint": { "confirmDialogEndpoint": {} }
    } });
    let cases = [
        (
            "with a library toggle: saved",
            library_item(
                "PLsaved",
                "Someone's mix",
                json!([library_toggle("PLsaved")]),
            ),
            false,
        ),
        (
            "without one: the account's own",
            library_item("PLmine", "Mine", json!([delete])),
            true,
        ),
    ];
    for (label, item, owned) in cases {
        let playlists = convert::library_playlists(&[library_page(vec![item])]).expect(label);
        assert_eq!(playlists[0].owned, owned, "{label}");
    }
}

#[test]
fn a_playlists_radio_is_its_bare_id_after_rdampl() {
    assert_eq!(convert::playlist_radio_id("PLabc"), "RDAMPLPLabc");
    assert_eq!(convert::playlist_radio_id("VLPLabc"), "RDAMPLPLabc");
}

#[test]
fn search_results_are_never_owned() {
    let found = search(&fixture("search_playlists"), Playlists)
        .expect("parse")
        .playlists;
    assert!(found.iter().all(|p| !p.owned));
}

/// "No results for …" (the Artists tab for "in love with myself", recorded signed out
/// 2026-11-06): an empty tab, not an unexpected answer.
#[test]
fn a_search_with_no_results_is_empty() {
    let raw = fixture("search_no_results");
    assert!(search(&raw, Artists).unwrap().artists.is_empty());
    assert!(search(&raw, Songs).unwrap().songs.is_empty());
}

// ---------------------------------------------------------------------------
// Explore and the history. New releases, charts, moods and a mood's playlists were recorded
// signed out (2026-10-30, so the charts are the IP's country); the history is ytmapi-rs's
// public `get_history_20240713.json` (ytmapi-rs, MIT, (c) nick42d), trimmed to six rows a
// day; it holds no account data.

#[test]
fn new_releases_are_albums_and_singles_then_music_videos() {
    let shelves = convert::new_releases(&fixture("explore_new_releases")).expect("parse");
    let titles: Vec<&str> = shelves.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["Albums & singles", "Music videos"]);
    assert!(
        shelves[0]
            .items
            .iter()
            .all(|i| matches!(i, HomeItem::Album(_)))
    );
    let HomeItem::Album(first) = &shelves[0].items[0] else {
        unreachable!()
    };
    assert_eq!(first.title, "Te Amo");
    assert_eq!(first.artists[0].name, "DJ TYNA");
    assert!(
        shelves[1]
            .items
            .iter()
            .all(|i| matches!(i, HomeItem::Track(t) if t.video_type == VideoType::MusicVideo))
    );
}

/// The charts name the country shown and offer the others by code, have the video charts
/// as playlists, and rank the artists with their trend.
#[test]
fn charts_read_whole() {
    let charts = convert::charts(&fixture("explore_charts")).expect("parse");
    assert_eq!(charts.country.as_deref(), Some("IT"));
    let codes: Vec<&str> = charts.countries.iter().map(|c| c.code.as_str()).collect();
    assert_eq!(&codes[..3], ["IT", "ZZ", "AR"]);
    assert_eq!(charts.countries[1].name, "Global");
    assert_eq!(charts.countries.last().map(|c| c.code.as_str()), Some("ZW"));

    assert_eq!(charts.shelves.len(), 1);
    let shelf = &charts.shelves[0];
    assert_eq!(shelf.title, "Video charts");
    let ids: Vec<&str> = shelf
        .items
        .iter()
        .map(|i| match i {
            HomeItem::Playlist(p) => p.id.0.as_str(),
            _ => "?",
        })
        .collect();
    assert_eq!(ids.len(), 3);
    assert!(ids.iter().all(|id| !id.starts_with("VL")), "{ids:?}");

    assert_eq!(charts.artists.len(), 20);
    let first = &charts.artists[0];
    assert_eq!(first.rank, 1);
    assert_eq!(first.artist.name, "Geolier");
    assert_eq!(first.artist.id, ArtistId("UCcVStX6y07F8-euPi0A7hLA".into()));
    assert_eq!(first.subscribers.as_deref(), Some("1.35M subscribers"));
    assert_eq!(first.trend, Trend::Same);
    assert!(first.artist.thumbnail.is_some());
    let ranks: Vec<u32> = charts.artists.iter().map(|a| a.rank).collect();
    assert_eq!(ranks, (1..=20).collect::<Vec<_>>());
    assert!(charts.artists.iter().any(|a| a.trend == Trend::Up));
    assert!(charts.artists.iter().any(|a| a.trend == Trend::Down));
}

#[test]
fn moods_come_in_their_sections_with_the_params_that_open_them() {
    let sections = convert::moods(&fixture("explore_moods")).expect("parse");
    let titles: Vec<&str> = sections.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["Moods & moments", "Genres"]);
    assert_eq!(sections[0].moods.len(), 12);
    assert_eq!(sections[1].moods.len(), 25);
    assert_eq!(sections[0].moods[0].title, "Chill");
    assert_eq!(sections[0].moods[0].params, "ggMPOg1uX1JOQWZFeDByc2Jm");
}

#[test]
fn a_moods_page_has_its_title_and_shelves_of_playlists() {
    let page = convert::mood_playlists(&fixture("explore_mood_playlists")).expect("parse");
    assert_eq!(page.title, "Chill");
    assert_eq!(page.shelves.len(), 4);
    assert_eq!(page.shelves[0].title, "Coffee shop blends");
    let HomeItem::Playlist(p) = &page.shelves[0].items[0] else {
        panic!("not a playlist");
    };
    assert_eq!(p.title, "Coffee Shop Blend");
    assert_eq!(
        p.id,
        PlaylistId("RDCLAK5uy_nBE4bLuBHUXWZrF59ZrkPEToKt8M_I3Vc".into())
    );
}

#[test]
fn the_history_is_grouped_by_day_newest_first() {
    let days = convert::history(&fixture("history")).expect("parse");
    let titles: Vec<&str> = days.iter().map(|d| d.title.as_str()).collect();
    assert_eq!(
        titles,
        ["Today", "Yesterday", "This week", "Last week", "June 2024"]
    );
    // Six rows a day, but yesterday's first is an upload, which can't play here.
    let counts: Vec<usize> = days.iter().map(|d| d.tracks.len()).collect();
    assert_eq!(counts, [6, 5, 6, 6, 6]);
    // The older books glyph still means not saved, with both tokens.
    assert_eq!(tokens(days.iter().flat_map(|d| &d.tracks)), (29, 0));
    let first = &days[0].tracks[0];
    assert_eq!(first.id, TrackId("UofrSj07rnI".into()));
    assert_eq!(first.title, "Backwards Marathon");
    assert_eq!(first.artists[0].name, "Between The Buried And Me");
    assert_eq!(
        first.album.as_ref().map(|a| a.title.as_str()),
        Some("Alaska")
    );
    assert_eq!(first.duration, Some(Duration::from_secs(8 * 60 + 28)));
}

/// Signed out and signed in with empty history both show a message. The sign-in
/// button distinguishes them.
#[test]
fn empty_history_requires_login_only_with_a_sign_in_button() {
    let sign_in = json!({
        "text": { "runs": [{ "text": "Sign in to view your history" }] },
        "button": { "buttonRenderer": { "navigationEndpoint": { "signInEndpoint": {} } } }
    });
    let empty = json!({ "text": { "runs": [{ "text": "Your history is empty" }] } });
    for (case, message, want) in [
        ("signed out", Some(sign_in), Err(ApiError::AuthExpired)),
        ("empty message", Some(empty), Ok(Vec::new())),
        ("no shelves", None, Ok(Vec::new())),
    ] {
        let contents = match message {
            Some(m) => json!([{ "itemSectionRenderer": {
                "contents": [{ "messageRenderer": m }]
            } }]),
            None => json!([]),
        };
        let page = json!({
            "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [{ "tabRenderer": {
                "content": { "sectionListRenderer": { "contents": contents } }
            } }] } }
        });
        assert_eq!(convert::history(&page.to_string()), want, "{case}");
    }
}

/// What a move needs: each song's entry in the list, and whether the account may edit it.
/// The collaborative fixture has the editable header (the account's own playlist); the
/// plain one is someone else's. A song a list has twice has two entries.
#[test]
fn a_playlists_first_page_gives_each_songs_entry_and_whether_it_can_be_edited() {
    let id = PlaylistId("VLPLzzTestColab".into());
    let (own, rest) =
        convert::playlist_first(&fixture("playlist_collaborative"), &id).expect("own");
    assert!(own.editable && rest.is_none());
    assert!(own.summary.owned);
    let raw = fixture("playlist_collaborative");
    assert_eq!(convert::playlist_head(&raw, &id).unwrap(), own.summary);
    assert!(matches!(
        convert::playlist_head(&raw, &PlaylistId("other".into())),
        Err(ApiError::Parse(_))
    ));
    assert!(
        !convert::playlist_head(&fixture("playlist"), &id)
            .unwrap()
            .owned
    );
    assert_eq!(own.privacy, Some(featherplay_ytm::PlaylistPrivacy::Public));
    let (other, _) = convert::playlist_first(
        &fixture("playlist_collaborative"),
        &PlaylistId("other".into()),
    )
    .unwrap();
    assert_eq!(other.privacy, None);
    assert!(!other.summary.owned);
    let entries: Vec<Option<&str>> = own
        .entries
        .iter()
        .map(|e| e.as_ref().map(|e| e.0.as_str()))
        .collect();
    assert_eq!(
        entries,
        [
            Some("56B44F6D10557CC6"),
            Some("289F4A46DF0A30D2"),
            Some("017208FAA85233F9")
        ]
    );

    let whole = fixture("playlist");
    let (theirs, theirs_rest) =
        convert::playlist_first(&whole, &PlaylistId("PLx".into())).expect("plain");
    assert!(theirs_rest.is_none(), "single page");
    assert!(!theirs.editable);
    assert_eq!(theirs.entries.len(), theirs.tracks.len());
    assert!(theirs.entries.iter().all(Option::is_some));
    let unique: std::collections::HashSet<_> = theirs.entries.iter().collect();
    assert_eq!(unique.len(), theirs.entries.len(), "one entry per row");
    assert_eq!(
        own.added,
        [Some(1789814018), Some(1789814164), Some(1789814436)],
        "collaborative playlist rows carry voteSortValue timestamps"
    );
    assert_eq!(theirs.added.len(), theirs.tracks.len());
    assert_eq!(
        theirs.added[..3],
        [Some(1560015015), Some(1560015046), Some(1560015077)]
    );
}

/// An edit's answer: taken when its status says so, else refused, and an error page is
/// the error it is.
#[test]
fn a_playlist_edit_is_taken_only_when_its_status_succeeded() {
    let answer = |status: &str| json!({ "status": status }).to_string();
    assert_eq!(
        convert::edit_outcome(&answer("STATUS_SUCCEEDED"), "move"),
        Ok(())
    );
    assert!(matches!(
        convert::edit_outcome(&answer("STATUS_FAILED"), "move"),
        Err(ApiError::Parse(e)) if e.contains("move") && e.contains("STATUS_FAILED")
    ));
    assert!(matches!(
        convert::edit_outcome("{}", "move"),
        Err(ApiError::Parse(_))
    ));
    let denied = json!({ "error": { "code": 403, "status": "PERMISSION_DENIED" } }).to_string();
    assert!(convert::edit_outcome(&denied, "move").is_err());
    assert_eq!(
        convert::edit_outcome(&fixture("playlist_remove_ok"), "remove"),
        Ok(())
    );
    assert!(matches!(
        convert::edit_outcome(&answer("STATUS_FAILED"), "remove"),
        Err(ApiError::Parse(e)) if e.contains("remove") && e.contains("STATUS_FAILED")
    ));
}

proptest::proptest! {
    /// `edit_outcome` never panics on arbitrary input, and accepts only valid JSON whose
    /// status is `STATUS_SUCCEEDED` without a top-level `error`.
    #[test]
    fn edit_outcome_never_panics_and_accepts_only_succeeded_status(
        status in "[A-Z_]{0,24}",
        junk in ".*",
    ) {
        let _ = convert::edit_outcome(&junk, "remove");
        let body = json!({ "status": status }).to_string();
        let res = convert::edit_outcome(&body, "remove");
        proptest::prop_assert_eq!(res.is_ok(), status == "STATUS_SUCCEEDED");
    }
}

/// A podcast channel (linked from an episode as its "artist") has a picture header that
/// ytmapi-rs can't read: it opens as an artist page, its latest episodes as the rows.
#[test]
fn a_podcast_channel_opens_with_its_episodes() {
    let channel = convert::artist(&fixture("podcast_channel")).expect("parse");
    let id = ArtistId("UCibHcQBBHXXatExFS6DHrhA".into());
    assert_eq!(channel.summary.id, id);
    assert_eq!(channel.summary.name, "The Group Chat");
    // The banner, as an artist's photo is.
    assert!(
        channel
            .summary
            .thumbnail
            .as_deref()
            .is_some_and(|u| u.contains("w2560"))
    );
    assert!(channel.podcast);
    assert_eq!(channel.channel, None);
    assert_eq!(channel.subscribers.as_deref(), Some("215K subscribers"));
    assert_eq!(channel.top_songs.len(), 10);
    let first = &channel.top_songs[0];
    assert_eq!(first.id, TrackId("jzzV1Hcj2b4".into()));
    assert_eq!(
        first.title,
        "WE WENT TO ANOTHER HAUNTED HOUSE!! | The Group Chat Podcast #176"
    );
    assert_eq!(first.video_type, VideoType::Episode);
    assert_eq!(first.duration, Some(Duration::from_secs(72 * 60)));
    assert!(first.thumbnail.is_some());
    assert_eq!(first.artists[0].id, Some(id));
    assert!(!channel.no_subscribe);
    // Its shows, as playlists that open on the show's page.
    assert_eq!(channel.playlists.len(), 3);
    assert_eq!(
        channel.playlists[0].id,
        PlaylistId("MPSPPLLIpuogIsAZQ".into())
    );
    assert_eq!(
        channel.playlists[0].title,
        "THE GROUP CHAT PODCAST SEASON 4"
    );
    assert!(channel.featured_on.is_empty());
}

/// Subscribe is offered only when the channel's header has the button.
#[test]
fn a_channel_without_the_button_offers_no_subscribe() {
    let mut v = fixture_json("podcast_channel");
    v["header"]["musicVisualHeaderRenderer"]
        .as_object_mut()
        .expect("header")
        .remove("subscriptionButton");
    let channel = convert::artist(&v.to_string()).expect("parse");
    assert!(channel.no_subscribe);
    // The page's own id stands in for the button's channel.
    assert_eq!(
        channel.summary.id,
        ArtistId("UCibHcQBBHXXatExFS6DHrhA".into())
    );
}

/// A podcast show's page (`MPSP…`) reads as a playlist: its header, and its episodes as
/// rows, each its channel's.
#[test]
fn a_podcast_show_reads_as_a_playlist() {
    let id = PlaylistId("MPSPPLLIpuogIsAZQ".into());
    assert_eq!(convert::browse_playlist_id(&id.0), "MPSPPLLIpuogIsAZQ");
    let (show, rest) = convert::playlist_first(&fixture("podcast_show"), &id).expect("show");
    assert!(rest.is_none());
    assert_eq!(show.summary.id, id);
    // Its own page saves it by the id of its playlist.
    let saves = fixture_json("podcast_show");
    let menu = "/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content\
                /sectionListRenderer/contents/0/musicResponsiveHeaderRenderer/buttons/2\
                /menuRenderer/items/1/toggleMenuServiceItemRenderer/toggledServiceEndpoint\
                /likeEndpoint/target/playlistId";
    let named = saves.pointer(menu).and_then(Value::as_str);
    assert_eq!(named, Some(convert::saved_playlist_id(&id.0)));
    assert_eq!(show.summary.title, "THE GROUP CHAT PODCAST SEASON 4");
    assert_eq!(show.summary.author.as_deref(), Some("The Group Chat"));
    assert_eq!(show.tracks.len(), 8);
    let first = &show.tracks[0];
    assert_eq!(first.video_type, VideoType::Episode);
    assert!(first.duration.is_some() && first.thumbnail.is_some());
    assert_eq!(first.square_thumbnail(), show.summary.thumbnail.as_deref());
    assert_ne!(first.square_thumbnail(), first.thumbnail.as_deref());
    assert_eq!(
        first.artists[0].id,
        Some(ArtistId("UCibHcQBBHXXatExFS6DHrhA".into()))
    );
}

#[test]
fn a_show_without_square_art_keeps_the_episode_picture() {
    let mut page = fixture_json("podcast_show");
    let path = "/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/0/musicResponsiveHeaderRenderer/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails";
    let id = PlaylistId("MPSPPLLIpuogIsAZQ".into());
    for art in [
        json!([]),
        json!([{"url":"wide","width":640,"height":360}]),
        json!([{"url":"unknown"}]),
    ] {
        *page.pointer_mut(path).unwrap() = art;
        let (show, _) = convert::playlist_first(&page.to_string(), &id).unwrap();
        let first = &show.tracks[0];
        assert!(first.thumbnail.is_some());
        assert_eq!(first.square_thumbnail(), first.thumbnail.as_deref());
    }
}

#[test]
fn a_show_continues_on_its_own_shelf() {
    let rows = |range: std::ops::Range<u32>| {
        range
            .map(|n| {
                json!({
                    "musicMultiRowListItemRenderer": {
                        "title": {"runs":[{"text": format!("Episode {n}")}]},
                        "onTap": {"watchEndpoint":{"videoId":format!("episode{n}")}}
                    }
                })
            })
            .collect::<Vec<_>>()
    };
    let mut page = fixture_json("podcast_show");
    let shelf = page
        .pointer_mut(SHELF_ROWS.strip_suffix("/contents").unwrap())
        .unwrap();
    shelf["contents"] = json!(rows(0..20));
    shelf["continuations"] = json!([{"nextContinuationData":{"continuation":"older"}}]);
    let id = PlaylistId("MPSPPLLIpuogIsAZQ".into());
    let (first, rest) = convert::playlist_first(&page.to_string(), &id).unwrap();
    assert_eq!(first.tracks.len(), 20);
    let rest = rest.expect("20 episodes and the next shelf");
    assert_eq!(rest.token(), "older");
    let page = json!({"continuationContents":{"musicShelfContinuation":{
        "contents":rows(19..120)
    }}});
    let (more, end) = rest.read(&page.to_string()).unwrap();
    assert_eq!(more.tracks.len(), 100);
    assert_eq!(more.tracks[0].id.0, "episode20");
    assert_eq!(
        more.tracks[0]
            .episode
            .as_ref()
            .unwrap()
            .show
            .as_ref()
            .unwrap()
            .id,
        id
    );
    assert_eq!(more.tracks[99].artists, first.tracks[0].artists);
    assert!(end.is_none());
}

#[test]
fn show_order_requires_both_reloads_on_the_same_show() {
    let mut page = fixture_json("podcast_show");
    let id = PlaylistId("MPSPPLtest".into());
    let item = |title: &str, show: &str, params: &str| {
        json!({"menuNavigationItemRenderer":{
            "text":{"simpleText":title},
            "navigationEndpoint":{"browseSectionListReloadEndpoint":{"continuation":{"reloadContinuationData":{
                "continuation":crate::discography::token(show,params,None)
            }}}}
        }})
    };
    for (target, params, available) in [
        ("MPSPPLother", "earlier", false),
        ("MPSPPLtest", "latest", false),
        ("MPSPPLtest", "earlier", true),
    ] {
        let list = page
            .pointer_mut(
                "/contents/twoColumnBrowseResultsRenderer/secondaryContents/sectionListRenderer",
            )
            .unwrap();
        list["header"] = json!({"chipCloudRenderer":{"chips":[{"chipCloudChipRenderer":{
            "text":{"simpleText":"Oldest"},
            "navigationEndpoint":{"openPopupAction":{"popup":{"menuPopupRenderer":{"items":[
                item("Latest",&id.0,"latest"),item("Oldest",target,params)
            ]}}}}
        }}]}});
        let order = convert::playlist_first(&page.to_string(), &id)
            .unwrap()
            .0
            .show_order;
        assert_eq!(order.is_some(), available);
        if let Some(o) = order {
            assert!(o.oldest_first);
            assert_eq!(o.oldest, "earlier");
            assert_eq!(o.newest, "latest");
        }
    }
}

#[test]
fn show_saves_need_both_writes_for_this_list() {
    let mut page = fixture_json("podcast_show");
    let id = PlaylistId("MPSPPLtest".into());
    let saved = |page: &Value| {
        convert::playlist_first(&page.to_string(), &id)
            .unwrap()
            .0
            .saved
    };
    assert_eq!(saved(&page), None);
    let buttons = "/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/0/musicResponsiveHeaderRenderer/buttons";
    for on in [true, false] {
        *page.pointer_mut(buttons).unwrap() = json!([{"toggleButtonRenderer":{
            "isToggled":on,
            "defaultServiceEndpoint":{"likeEndpoint":{"status":"LIKE","target":{"playlistId":"PLtest"}}},
            "toggledServiceEndpoint":{"likeEndpoint":{"status":"INDIFFERENT","target":{"playlistId":"PLtest"}}}
        }}]);
        assert_eq!(saved(&page), Some(on));
        page.pointer_mut(buttons).unwrap()[0]["toggleButtonRenderer"]["defaultServiceEndpoint"]["likeEndpoint"]
            ["target"]["playlistId"] = json!("other");
        assert_eq!(saved(&page), None);
    }
}

#[test]
fn new_episodes_can_be_a_shelf_without_a_playlist_header() {
    let mut page = fixture_json("podcast_show");
    page["contents"]["twoColumnBrowseResultsRenderer"]["tabs"] = Value::Null;
    let id = PlaylistId("VLRDPN".into());
    let (feed, _) = convert::playlist_first(&page.to_string(), &id).expect("feed");
    assert_eq!(feed.summary.id.0, "RDPN");
    assert_eq!(feed.tracks.len(), 8);
    assert_eq!(feed.summary.thumbnail, feed.tracks[0].thumbnail);
    assert!(
        feed.tracks
            .iter()
            .all(|t| t.video_type == VideoType::Episode)
    );
}

#[test]
fn episode_lengths_use_the_whole_duration_and_ignore_progress() {
    let mut page = fixture_json("podcast_show");
    let rows = page.pointer_mut(SHELF_ROWS).unwrap();
    for (i, label) in [
        json!({"runs":[{"text":" • "},{"text":"1 hr "},{"text":"12 min"}]}),
        json!({"simpleText":"1:12:43"}),
        json!({"runs":[{"text":" • 1時間12分"}]}),
        json!({"runs":[{"text":"12 min"},{"text":" left"}]}),
        json!({"simpleText":"1:72"}),
        json!({"simpleText":"2026"}),
        Value::Null,
    ]
    .into_iter()
    .enumerate()
    {
        rows[i]["musicMultiRowListItemRenderer"]["playbackProgress"]["musicPlaybackProgressRenderer"]
            ["durationText"] = label;
    }
    let tracks = convert::playlist_tracks(&[page.to_string()]).unwrap();
    let lengths: Vec<_> = tracks
        .iter()
        .map(|t| t.duration.map(|d| d.as_secs()))
        .collect();
    assert_eq!(
        lengths,
        [
            Some(4320),
            Some(4363),
            Some(4320),
            None,
            None,
            None,
            None,
            Some(5220)
        ]
    );
}

#[test]
fn a_mixed_feed_keeps_the_kind_and_length_of_each_playable_item() {
    let mut page = fixture_json("podcast_show_vl");
    let rows = playlist_rows(&mut page);
    rows[1]["musicResponsiveListItemRenderer"]["fixedColumns"][0]["musicResponsiveListItemFixedColumnRenderer"]
        ["text"] = json!({"simpleText":"1 Std. 7 Min."});
    let show = fixture_json("podcast_show");
    let mut item = show.pointer(SHELF_ROWS).unwrap()[2].clone();
    let row = &mut item["musicMultiRowListItemRenderer"];
    row["onTap"]["watchEndpoint"]["watchEndpointMusicSupportedConfigs"] = Value::Null;
    let play = &mut row["overlay"]["musicItemThumbnailOverlayRenderer"]["content"]["musicPlayButtonRenderer"]
        ["playNavigationEndpoint"]["watchEndpoint"];
    play["watchEndpointMusicSupportedConfigs"]["watchEndpointMusicConfig"]["musicVideoType"] =
        json!("MUSIC_VIDEO_TYPE_ATV");
    rows.push(item.clone());
    item["musicMultiRowListItemRenderer"]["onTap"]["watchEndpoint"]["videoId"] = json!("other");
    rows.push(item.clone());
    item["musicMultiRowListItemRenderer"]["musicItemRendererDisplayPolicy"] =
        json!("MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT");
    rows.push(item);
    let tracks = convert::playlist_tracks(&[page.to_string()]).unwrap();
    let items: Vec<_> = tracks
        .iter()
        .map(|t| (t.video_type, t.duration.map(|d| d.as_secs())))
        .collect();
    assert_eq!(
        items,
        [
            (VideoType::Episode, Some(4363)),
            (VideoType::Episode, Some(4020)),
            (VideoType::Song, Some(3960)),
            (VideoType::Episode, Some(3960))
        ]
    );
    assert_eq!(tracks[3].id.0, "other");
}

/// A podcast's list asked for by its `PL…` id (a pasted link) has no header on its `VL`
/// page: it fails as a playlist, and names its show page to ask instead. Other playlists
/// don't.
#[test]
fn a_podcasts_list_goes_to_its_show_page() {
    let vl = fixture("podcast_show_vl");
    assert!(convert::playlist_first(&vl, &PlaylistId("PLLIpuogIsAZQ".into())).is_err());
    assert_eq!(
        convert::podcast_show(&vl, "PLLIpuogIsAZQ").as_deref(),
        Some("MPSPPLLIpuogIsAZQ")
    );
    assert_eq!(convert::podcast_show(&fixture("playlist"), "PLx"), None);
    assert_eq!(convert::browse_playlist_id("PLx"), "VLPLx");
}

#[test]
fn an_artist_page_is_not_a_podcast() {
    let music = fixture("podcast_channel")
        .replace("MUSIC_VIDEO_TYPE_PODCAST_EPISODE", "MUSIC_VIDEO_TYPE_ATV");
    let channel = convert::artist(&music).unwrap();
    assert!(!channel.podcast);
    assert_eq!(channel.top_songs[0].video_type, VideoType::Song);
}

#[test]
fn spoken_durations() {
    let d = |s| convert::parse_spoken_duration(s).map(|d| d.as_secs());
    assert_eq!(d("1 hr 12 min"), Some(4320));
    assert_eq!(d(" 45 min"), Some(2700));
    assert_eq!(d("2 hrs"), Some(7200));
    assert_eq!(d("30 sec"), Some(30));
    assert_eq!(d("•"), None);
    assert_eq!(d(""), None);
    assert_eq!(d("12 min left"), None);
    for label in [
        "1 h 12 min",
        "1 hora 12 minutos",
        "1 Std. 12 Min.",
        "1 h 12 min.",
        "1時間12分",
    ] {
        assert_eq!(d(label), Some(4320), "{label}");
    }
    for label in [
        "12 m",
        "1 day",
        "2 min 1 min",
        "1 min 2 h",
        "18446744073709551615 hr",
        "169 hr",
    ] {
        assert_eq!(d(label), None, "{label}");
    }
    assert_eq!(d("168 hr"), Some(604_800));
}

#[test]
fn a_length_no_song_has_is_unknown() {
    let d = |s| convert::parse_duration(s).map(|d| d.as_secs());
    assert_eq!(d("7:10"), Some(430));
    assert_eq!(d("168:00:00"), Some(604_800));
    for text in [
        "168:00:01",
        "604801",
        "18446744073709551615",
        "307445734561825860:15",
        "5124095576030431:00:15",
    ] {
        assert_eq!(d(text), None, "{text}");
    }
}

proptest::proptest! {
    /// Any length worded as an episode words it reads back as that length.
    #[test]
    fn spoken_durations_read_back(h in 0u64..100, m in 0u64..60, s in 0u64..60, form in 0usize..6) {
        let worded = match form {
            0 => format!("{h} hr {m} min"),
            1 => format!("{m} min {s} sec"),
            2 => format!("{h} hours {m} minutes {s} seconds"),
            3 => format!("{h}時間{m}分{s}秒"),
            4 => format!("{h} Std.\u{a0}{m} Min. {s} Sek."),
            _ => format!("{h} horas {m} minutos {s} segundos"),
        };
        let want = match form {
            0 => h * 3600 + m * 60,
            1 => m * 60 + s,
            _ => h * 3600 + m * 60 + s,
        };
        proptest::prop_assert_eq!(
            convert::parse_spoken_duration(&worded),
            Some(Duration::from_secs(want))
        );
    }
}

fn explicit_badge() -> Value {
    json!({
        "musicInlineBadgeRenderer": {
            "accessibilityData": { "accessibilityData": { "label": "Explicit" } },
            "icon": { "iconType": "MUSIC_EXPLICIT_BADGE" },
            "trackingParams": ""
        }
    })
}

#[track_caller]
fn search_rows(page: &mut Value) -> &mut Vec<Value> {
    page.pointer_mut("/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents")
        .and_then(Value::as_array_mut)
        .unwrap()
        .iter_mut()
        .find_map(|s| s.pointer_mut("/musicShelfRenderer/contents")?.as_array_mut())
        .expect("search results")
}

/// Copy a search result with a different video id, updating both ways to play it.
fn song_twin(row: &Value, id: &str, video_type: Option<&str>) -> (String, Value) {
    let mut twin = row.clone();
    let r = twin.get_mut("musicResponsiveListItemRenderer").unwrap();
    let original = r["playlistItemData"]["videoId"]
        .as_str()
        .unwrap()
        .to_string();
    r["playlistItemData"]["videoId"] = json!(id);
    for path in [
        "/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint",
        "/flexColumns/0/musicResponsiveListItemFlexColumnRenderer/text/runs/0/navigationEndpoint/watchEndpoint",
    ] {
        if let Some(w) = r.pointer_mut(path) {
            w["videoId"] = json!(id);
            if let Some(kind) = video_type {
                w["watchEndpointMusicSupportedConfigs"]["watchEndpointMusicConfig"]["musicVideoType"] =
                    json!(kind);
            }
        }
    }
    (original, twin)
}

/// When Search (Songs) lists both a clean version and an explicit version of the same song,
/// the explicit one moves ahead of the clean one without dropping any row; clean-only songs
/// stay as they were (so restricted accounts aren't emptied).
#[test]
fn search_songs_prefers_explicit_over_clean_duplicate() {
    let mut v = fixture_json("search_songs");
    let rows = search_rows(&mut v);
    // Make an explicit twin at index 2 (after a clean copy at index 0).
    let exp_id = "EXPLICIT_ID";
    let (clean_id, mut explicit_row) = song_twin(&rows[0], exp_id, None);
    explicit_row["musicResponsiveListItemRenderer"]["badges"] = json!([explicit_badge()]);
    rows.insert(2, explicit_row);

    let songs = search(&v.to_string(), Songs).expect("parse").songs;
    assert_eq!(songs.len(), 21, "no row is dropped");
    assert_eq!(songs[0].id.0, exp_id, "explicit moved to slot 0");
    assert_eq!(
        songs[2].id.0, clean_id,
        "clean edition shifted into the explicit row's old slot"
    );
}

/// Make the first card clean, add its explicit twin at index 1 and return the clean id.
fn insert_explicit_album(cards: &mut Vec<Value>, explicit_id: &str) -> String {
    let clean = cards[0].get_mut("musicTwoRowItemRenderer").unwrap();
    clean.as_object_mut().unwrap().remove("subtitleBadges");
    let clean_id = clean
        .pointer("/navigationEndpoint/browseEndpoint/browseId")
        .and_then(Value::as_str)
        .unwrap()
        .to_string();
    let mut twin = cards[0].clone();
    let r = twin.get_mut("musicTwoRowItemRenderer").unwrap();
    r["navigationEndpoint"]["browseEndpoint"]["browseId"] = json!(explicit_id);
    if let Some(b) = r.pointer_mut("/title/runs/0/navigationEndpoint/browseEndpoint") {
        b["browseId"] = json!(explicit_id);
    }
    r["subtitleBadges"] = json!([explicit_badge()]);
    cards.insert(1, twin);
    clean_id
}

/// When Search (Albums) or an Artist page lists both clean and explicit editions of the same
/// album, the explicit edition moves ahead of the clean one without dropping any row.
#[test]
fn search_albums_and_artist_prefer_explicit_over_clean_duplicate() {
    // Search albums: clean at 0, explicit twin at 2.
    let raw = fixture("search_albums");
    let before = search(&raw, Albums).expect("parse").albums.len();
    let mut v: Value = serde_json::from_str(&raw).expect("search_albums");
    let rows = search_rows(&mut v);
    let clean = rows[0].get_mut("musicResponsiveListItemRenderer").unwrap();
    clean.as_object_mut().unwrap().remove("badges");
    let clean_id = clean
        .pointer("/navigationEndpoint/browseEndpoint/browseId")
        .and_then(Value::as_str)
        .unwrap()
        .to_string();
    let mut explicit_row = rows[0].clone();
    let exp_id = "MPREb_EXPLICIT_TEST";
    let r = explicit_row
        .get_mut("musicResponsiveListItemRenderer")
        .unwrap();
    r["navigationEndpoint"]["browseEndpoint"]["browseId"] = json!(exp_id);
    r["badges"] = json!([explicit_badge()]);
    rows.insert(2, explicit_row);

    let albums = search(&v.to_string(), Albums).expect("parse").albums;
    assert_eq!(albums.len(), before + 1, "no album row is dropped");
    assert_eq!(albums[0].id.0, exp_id, "explicit album moved to slot 0");
    assert_eq!(
        albums[2].id.0, clean_id,
        "clean edition kept after explicit"
    );

    // Artist page: clean album card at 0, explicit twin at 1.
    let raw = fixture("artist");
    let before_artist = convert::artist(&raw).expect("parse").albums.len();
    let mut av: Value = serde_json::from_str(&raw).expect("artist");
    let cards = browse_sections(&mut av)
        .iter_mut()
        .find_map(|s| {
            let sh = s.get_mut("musicCarouselShelfRenderer")?;
            let title = sh
                .pointer("/header/musicCarouselShelfBasicHeaderRenderer/title/runs/0/text")
                .and_then(Value::as_str)?;
            (title == "Albums").then(|| sh.get_mut("contents")?.as_array_mut())?
        })
        .unwrap();
    let exp_card_id = "MPREb_ARTIST_EXPLICIT";
    let clean_card_id = insert_explicit_album(cards, exp_card_id);

    let artist = convert::artist(&av.to_string()).expect("parse");
    assert_eq!(
        artist.albums.len(),
        before_artist + 1,
        "no artist album dropped"
    );
    assert_eq!(artist.albums[0].id.0, exp_card_id);
    assert_eq!(artist.albums[1].id.0, clean_card_id);
}

/// Search suggestions move an explicit ATV song ahead of a clean duplicate without dropping
/// rows or reordering music videos.
#[test]
fn search_suggestions_moves_explicit_song_ahead_without_dropping() {
    let song = |id: &str| {
        json!({
            "musicResponsiveListItemRenderer": {
                "flexColumns": [
                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Without Me" }] } } },
                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [
                        { "text": "Song" }, { "text": " • " }, { "text": "Eminem" }
                    ] } } }
                ],
                "navigationEndpoint": {
                    "watchEndpoint": {
                        "videoId": id,
                        "watchEndpointMusicSupportedConfigs": {
                            "watchEndpointMusicConfig": { "musicVideoType": "MUSIC_VIDEO_TYPE_ATV" }
                        }
                    }
                }
            }
        })
    };
    let mut explicit = song("EXPLICIT_ID");
    explicit["musicResponsiveListItemRenderer"]["badges"] = json!([explicit_badge()]);
    let raw = json!({
        "contents": [{
            "searchSuggestionsSectionRenderer": {
                "contents": [song("CLEAN_ID"), explicit]
            }
        }]
    });
    let sugg = convert::search_suggestions(&raw.to_string()).expect("parse");
    assert_eq!(sugg.results.len(), 2, "both editions kept");
    let ids: Vec<&str> = sugg
        .results
        .iter()
        .map(|r| match &r.item {
            HomeItem::Track(t) => t.id.0.as_str(),
            other => panic!("expected track, got {other:?}"),
        })
        .collect();
    assert_eq!(ids, ["EXPLICIT_ID", "CLEAN_ID"]);
}

/// Search (Songs) never reorders or drops music video (OMV) rows relative to song (ATV) rows;
/// switching from a video to its song happens at play time through "Prefer song versions".
#[test]
fn search_songs_leaves_music_video_rows_untouched() {
    let mut v = fixture_json("search_songs");
    let rows = search_rows(&mut v);
    let omv_id = "OMV_VIDEO_ID";
    let (atv_id, omv_row) = song_twin(&rows[0], omv_id, Some("MUSIC_VIDEO_TYPE_OMV"));
    rows[0]["musicResponsiveListItemRenderer"]["badges"] = json!([explicit_badge()]);
    rows.insert(0, omv_row);

    let songs = search(&v.to_string(), Songs).expect("parse").songs;
    assert_eq!(songs.len(), 21, "neither video nor song dropped");
    assert_eq!(songs[0].id.0, omv_id, "video stays where YouTube listed it");
    assert_eq!(songs[0].video_type, VideoType::MusicVideo);
    assert_eq!(songs[1].id.0, atv_id, "song stays right behind it");
    assert_eq!(songs[1].video_type, VideoType::Song);
    assert!(!songs[0].explicit && songs[1].explicit);
    assert_eq!(songs[0].title, songs[1].title);
    assert!(!songs[0].artists.is_empty());
    assert_eq!(songs[0].artists, songs[1].artists);
    assert_eq!(songs[0].duration, songs[1].duration);
}

/// An artist's discography grid moves the explicit edition ahead of a clean edition without
/// dropping any row.
#[test]
fn discography_prefers_explicit_release_over_clean_duplicate() {
    let raw = fixture("artist_releases");
    let before = convert::artist_releases(&raw).expect("parse").items.len();
    let mut v: Value = serde_json::from_str(&raw).expect("artist_releases");
    let items = browse_sections(&mut v)
        .iter_mut()
        .find_map(|s| s.pointer_mut("/gridRenderer/items")?.as_array_mut())
        .unwrap();
    let exp_id = "MPREb_DISCOG_EXPLICIT";
    let clean_id = insert_explicit_album(items, exp_id);

    let releases = convert::artist_releases(&v.to_string()).expect("parse");
    assert_eq!(releases.items.len(), before + 1, "no release row dropped");
    assert_eq!(releases.items[0].album.id.0, exp_id);
    assert_eq!(releases.items[1].album.id.0, clean_id);
    // The menu of every recorded card names the list that a removal needs.
    let lists = releases.items.iter().filter_map(|r| r.album.list.as_ref());
    let lists: std::collections::HashSet<_> = lists.map(|list| &list.0).collect();
    assert!(lists.len() >= before);
}

/// The answer is made up from what other open projects read, as it isn't documented. Real
/// ones, seen on 2026-12-24, have the same shape and say `ALL` or `NONE`.
#[test]
fn only_a_playlist_that_surely_has_the_song_is_named_and_an_odd_answer_is_an_error() {
    let found = convert::playlists_with(&fixture("playlist_membership_made_up")).unwrap();
    assert_eq!(found, [PlaylistId("PLmadeup-has-it".into())]);
    let of = |option: serde_json::Value| {
        let lists = json!([{ "playlistAddToOptionRenderer": option }, 7, null]);
        let answer = json!({ "contents": [{ "addToPlaylistRenderer": { "playlists": lists } }] });
        convert::playlists_with(&answer.to_string())
    };
    for option in [
        json!({ "playlistId": "PLx" }),
        json!({ "containsSelectedVideos": "ALL" }),
        json!({ "playlistId": "", "containsSelectedVideos": "ALL" }),
        json!({ "playlistId": "PLx", "containsSelectedVideos": true }),
        json!("PLx"),
    ] {
        assert_eq!(of(option), Ok(vec![]));
    }
    for odd in [
        "",
        "[]",
        "{}",
        r#"{"contents":[{"addToPlaylistRenderer":{}}]}"#,
    ] {
        assert!(convert::playlists_with(odd).is_err(), "{odd}");
    }
}

/// The refusal is made up as well: the offer to add the song anyway is what tells it from
/// the others.
#[test]
fn a_song_that_is_there_already_is_told_apart_from_other_refusals() {
    use featherplay_ytm::Added;
    let result =
        json!({ "playlistEditVideoAddedResultData": { "videoId": "v", "setVideoId": "e" } });
    let taken = json!({ "status": "STATUS_SUCCEEDED", "playlistEditResults": [result] });
    let entry = featherplay_ytm::PlaylistRemove {
        entry: featherplay_ytm::EntryId("e".into()),
        track: TrackId("v".into()),
    };
    assert_eq!(
        convert::added(&taken.to_string()),
        Ok(Added::Entries(vec![entry]))
    );
    let anyway =
        json!({ "actions": [{ "addedVideoId": "v", "dedupeOption": "DEDUPE_OPTION_SKIP" }] });
    let there = json!({ "status": "STATUS_FAILED", "actions": [{ "button": anyway }] });
    assert_eq!(convert::added(&there.to_string()), Ok(Added::There));
    let refused = json!({ "status": "STATUS_FAILED" });
    assert!(matches!(
        convert::added(&refused.to_string()),
        Err(ApiError::Parse(_))
    ));
}

#[test]
fn an_unrecognized_song_shelf_is_cut_but_an_empty_one_is_complete() {
    let id = PlaylistId("VLPLzzTestColab".into());
    let mut page = fixture_json("playlist_collaborative");
    let section = page.pointer_mut("/contents/twoColumnBrowseResultsRenderer/secondaryContents/sectionListRenderer/contents").unwrap().as_array_mut().unwrap();
    section.insert(0, json!({"messageRenderer":{}}));
    let (unknown, _) = convert::playlist_first(&page.to_string(), &id).unwrap();
    assert!(unknown.cut());
    let (empty, _) = convert::playlist_first(&fixture("playlist_recap"), &id).unwrap();
    assert!(empty.tracks.is_empty() && !empty.cut());
}

#[test]
fn podcast_search_keeps_the_episode_in_one_group_and_the_date_out_of_the_credit() {
    let link = |id: &str| json!({"browseEndpoint":{"browseId":id}});
    let col =
        |runs: Value| json!({"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":runs}}});
    let show = json!({"musicResponsiveListItemRenderer":{
        "navigationEndpoint":link("MPSPPLshow0000000"),
        "flexColumns":[col(json!([{"text":"Soundings"}]))]
    }});
    let episode = json!({"musicResponsiveListItemRenderer":{
        "playlistItemData":{"videoId":"track"},
        "flexColumns":[col(json!([{"text":"The lightship","navigationEndpoint":link("MPEDtrack")}])),
        col(json!([{"text":"Jan 5"},{"text":" • "},{"text":"Soundings","navigationEndpoint":link("MPSPPLshow0000000")}]))]
    }});
    for rows in [
        vec![show.clone()],
        vec![episode.clone()],
        vec![show.clone(), episode.clone(), episode.clone()],
    ] {
        let page = json!({"contents":{"tabbedSearchResultsRenderer":{"tabs":[{"tabRenderer":{"content":{"sectionListRenderer":{"contents":[{"musicShelfRenderer":{"contents":rows}}]}}}}]}}});
        let found = search(&page.to_string(), All).unwrap();
        assert!(found.songs.is_empty());
        assert_eq!(found.podcasts.len(), usize::from(rows.contains(&show)));
        assert_eq!(found.episodes.len(), usize::from(rows.contains(&episode)));
        if let Some(t) = found.episodes.first() {
            assert_eq!(t.artists[0].name, "Soundings");
            assert!(t.artists[0].id.is_none());
            let ep = t.episode.as_ref().unwrap();
            assert_eq!(ep.date.as_deref(), Some("Jan 5"));
            assert_eq!(ep.show.as_ref().unwrap().id.0, "MPSPPLshow0000000");
        }
    }
    let suggested =
        json!({"contents":[{"searchSuggestionsSectionRenderer":{"contents":[show,episode]}}]});
    let results = convert::search_suggestions(&suggested.to_string())
        .unwrap()
        .results;
    assert_eq!(results.len(), 2);
    assert!(matches!(
        results[0].item,
        featherplay_ytm::HomeItem::Playlist(_)
    ));
    assert!(
        matches!(&results[1].item,featherplay_ytm::HomeItem::Track(t) if t.video_type==VideoType::Episode)
    );
}
