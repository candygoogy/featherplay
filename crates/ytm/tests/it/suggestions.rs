//! The search suggestions under the top bar's field (`convert::search_suggestions`), from
//! the recorded, scrubbed reply for "daft pu" and from small hand-made replies.

use featherplay_core::model::{AlbumId, ArtistId, PlaylistId, TrackId, VideoType};
use featherplay_ytm::convert::search_results as search;
use featherplay_ytm::{HomeItem, QuerySuggestion, SearchFilter, SearchSuggestions, convert};
use serde_json::{Value, json};

use crate::convert::fixture;

fn recorded() -> SearchSuggestions {
    convert::search_suggestions(&fixture("search_suggestions")).expect("parse")
}

/// A reply with `queries` as the first section and `results` as the second.
fn reply(queries: Vec<Value>, results: Vec<Value>) -> String {
    let section =
        |items: Vec<Value>| json!({ "searchSuggestionsSectionRenderer": { "contents": items } });
    json!({ "contents": [section(queries), section(results)] }).to_string()
}

fn browse(id: &str, page: &str) -> Value {
    json!({ "browseEndpoint": {
        "browseId": id,
        "browseEndpointContextSupportedConfigs": {
            "browseEndpointContextMusicConfig": { "pageType": page }
        }
    } })
}

fn column(runs: Value) -> Value {
    json!({ "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": runs } } })
}

fn thumbnail() -> Value {
    json!({ "musicThumbnailRenderer": { "thumbnail": { "thumbnails": [
        { "url": "https://example.test/60", "width": 60, "height": 60 },
        { "url": "https://example.test/120", "width": 120, "height": 120 }
    ] } } })
}

/// The recorded reply reads whole: the completions in order with their full query, the
/// first marking the typed part; the direct results in the reply's order, an artist with
/// its channel photo and audience, a song with its artist and album.
#[test]
fn the_recorded_reply_reads_whole() {
    let recorded = recorded();
    let texts: Vec<&str> = recorded.queries.iter().map(|q| q.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "daft punk",
            "daft punk veridis quo",
            "daft punk instant crush",
            "daft punk around the world",
            "daft punk get lucky",
            "daft punk one more time"
        ]
    );
    assert_eq!(
        recorded.queries[0],
        QuerySuggestion {
            text: "daft punk".into(),
            typed: "daft pu".len(),
            history: false,
        },
        "the typed part"
    );

    let kinds: Vec<&str> = recorded
        .results
        .iter()
        .map(|r| match r.item {
            HomeItem::Track(_) => "track",
            HomeItem::Album(_) => "album",
            HomeItem::Playlist(_) => "playlist",
            HomeItem::Artist(_) => "artist",
        })
        .collect();
    assert_eq!(kinds, ["artist", "track", "track", "track", "track"]);

    let first = &recorded.results[0];
    let HomeItem::Artist(artist) = &first.item else {
        panic!("not an artist: {first:?}");
    };
    assert_eq!(artist.id, ArtistId("UCRr1xG_2WIDs18a6cIiCxeA".into()));
    assert_eq!(artist.name, "Daft Punk");
    assert!(
        artist
            .thumbnail
            .as_deref()
            .is_some_and(|u| u.contains("w120-h120"))
    );
    assert_eq!(first.subtitle, "68.2M monthly audience");

    let second = &recorded.results[1];
    let HomeItem::Track(track) = &second.item else {
        panic!("not a track: {second:?}");
    };
    assert_eq!(track.id, TrackId("qe8Q7mjxjig".into()));
    assert_eq!(track.title, "Veridis Quo");
    assert_eq!(track.video_type, VideoType::Song);
    assert_eq!(track.artists.len(), 1);
    assert_eq!(track.artists[0].name, "Daft Punk");
    assert_eq!(
        track.album.as_ref().map(|a| &a.id),
        Some(&AlbumId("MPREb_DYSzDJvUSDu".into()))
    );
    assert!(track.thumbnail.is_some());
    assert_eq!(second.subtitle, "Song • Daft Punk • 111M plays");
}

#[test]
fn a_past_search_is_a_completion_marked_as_history() {
    let raw = reply(
        vec![json!({ "historySuggestionRenderer": {
            "suggestion": { "runs": [{ "text": "air", "bold": true }, { "text": " moon safari" }] },
            "navigationEndpoint": { "searchEndpoint": { "query": "air moon safari" } }
        } })],
        vec![],
    );
    let got = convert::search_suggestions(&raw).expect("parse");
    assert_eq!(
        got.queries,
        [QuerySuggestion {
            text: "air moon safari".into(),
            typed: 3,
            history: true,
        }]
    );
}

#[test]
fn an_album_result_opens_the_album() {
    let raw = reply(
        vec![],
        vec![json!({ "musicResponsiveListItemRenderer": {
            "thumbnail": thumbnail(),
            "navigationEndpoint": browse("MPREb_dMHztPsrDgN", "MUSIC_PAGE_TYPE_ALBUM"),
            "flexColumns": [
                column(json!([{ "text": "Homework" }])),
                column(json!([
                    { "text": "Album" }, { "text": " • " },
                    { "text": "Daft Punk", "navigationEndpoint": browse("UCRr1xG_2WIDs18a6cIiCxeA", "MUSIC_PAGE_TYPE_ARTIST") },
                    { "text": " • " }, { "text": "1997" }
                ]))
            ]
        } })],
    );
    let got = convert::search_suggestions(&raw).expect("parse");
    let HomeItem::Album(album) = &got.results[0].item else {
        panic!("not an album: {:?}", got.results);
    };
    assert_eq!(album.id, AlbumId("MPREb_dMHztPsrDgN".into()));
    assert_eq!(album.title, "Homework");
    assert_eq!(album.artists.len(), 1);
    assert_eq!(album.artists[0].name, "Daft Punk");
    assert_eq!(album.thumbnail.as_deref(), Some("https://example.test/120"));
    assert_eq!(got.results[0].subtitle, "Album • Daft Punk • 1997");
}

#[test]
fn a_playlist_result_opens_the_playlist() {
    let raw = reply(
        vec![],
        vec![json!({ "musicResponsiveListItemRenderer": {
            "thumbnail": thumbnail(),
            "navigationEndpoint": browse("VLPLabc123", "MUSIC_PAGE_TYPE_PLAYLIST"),
            "flexColumns": [
                column(json!([{ "text": "French Touch" }])),
                column(json!([{ "text": "Playlist" }, { "text": " • " }, { "text": "Someone" }]))
            ]
        } })],
    );
    let got = convert::search_suggestions(&raw).expect("parse");
    let HomeItem::Playlist(p) = &got.results[0].item else {
        panic!("not a playlist: {:?}", got.results);
    };
    assert_eq!(p.id, PlaylistId("PLabc123".into()));
    assert_eq!(p.title, "French Touch");
}

#[test]
fn a_row_it_cannot_open_is_left_out() {
    let raw = reply(
        vec![],
        vec![json!({ "musicResponsiveListItemRenderer": {
            "flexColumns": [column(json!([{ "text": "A podcast" }]))],
            "navigationEndpoint": browse("MPSPxyz", "MUSIC_PAGE_TYPE_PODCAST_SHOW_DETAIL_PAGE")
        } })],
    );
    assert!(
        convert::search_suggestions(&raw)
            .expect("parse")
            .results
            .is_empty()
    );
}

#[test]
fn only_a_current_live_badge_without_a_length_marks_a_station() {
    let mut row = json!({
        "navigationEndpoint": {"watchEndpoint": {"videoId": "abcdefghijk"}},
        "badges": [{"liveBadge": {}}],
        "flexColumns": [column(json!([{"text": "Station"}]))]
    });
    let live = |row: &Value| {
        let raw = reply(
            vec![],
            vec![json!({"musicResponsiveListItemRenderer": row})],
        );
        let found = convert::search_suggestions(&raw).unwrap();
        matches!(&found.results[0].item, HomeItem::Track(t) if t.is_live())
    };
    assert!(live(&row));
    row["upcomingEventData"] = json!({});
    assert!(!live(&row));
    row.as_object_mut().unwrap().remove("upcomingEventData");
    row["fixedColumns"] = json!([{"musicResponsiveListItemFixedColumnRenderer":
        {"text": {"runs": [{"text": "3:07"}]}}}]);
    assert!(!live(&row));
}

#[test]
fn a_reply_without_sections_has_no_suggestions() {
    let got = convert::search_suggestions(&json!({ "responseContext": {} }).to_string());
    assert_eq!(got, Ok(SearchSuggestions::default()));
}

#[test]
fn unfiltered_search_takes_the_top_target_from_its_endpoint() {
    let mixed = search(&fixture("search_all_sections"), SearchFilter::All).unwrap();
    assert!(
        matches!(mixed.top, Some(HomeItem::Playlist(p)) if p.title == "I Wanna Know What Love Is")
    );
    assert_eq!(mixed.playlists[0].title, "Iraqi Love Songs");
    assert_eq!(mixed.songs[0].title, "L-O-V-E");
    assert_eq!(mixed.songs[0].artists[0].name, "Nat King Cole");
    assert_eq!(mixed.artists[0].name, "Love");
    assert_eq!(mixed.videos[0].title, "Sweet Love in Every Moment");
    assert_eq!(mixed.albums[0].title, "LOVEDREAMERS/Seisyunoaizu");
    let raw = fixture("search_all");
    let results = search(&raw, SearchFilter::All).unwrap();
    let Some(HomeItem::Artist(a)) = results.top else {
        panic!()
    };
    assert_eq!(a.name, "Daft Punk");
    assert_eq!(results.songs.len(), 3);
    assert_eq!(results.songs[0].artists[0].id.as_ref(), Some(&a.id));
    assert_eq!(
        results.songs[0].duration,
        Some(std::time::Duration::from_secs(323))
    );
    for (kind, expected) in [("ATV", VideoType::Song), ("OMV", VideoType::MusicVideo)] {
        let mut reply: Value = serde_json::from_str(&raw).unwrap();
        let card=reply.pointer_mut("/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/0/musicCardShelfRenderer").unwrap();
        card["title"]["runs"][0]["navigationEndpoint"] = json!({"watchEndpoint":{"videoId":"track","watchEndpointMusicSupportedConfigs":{"watchEndpointMusicConfig":{"musicVideoType":format!("MUSIC_VIDEO_TYPE_{kind}")}}}});
        assert!(
            matches!(search(&reply.to_string(), SearchFilter::All).unwrap().top,Some(HomeItem::Track(t)) if t.id.0=="track" && t.video_type==expected)
        );
    }
    for (page, id) in [
        ("ALBUM", "MPREone"),
        ("PLAYLIST", "VLPLone"),
        ("UNKNOWN", "missing"),
    ] {
        let raw = raw
            .replace("MUSIC_PAGE_TYPE_ARTIST", &format!("MUSIC_PAGE_TYPE_{page}"))
            .replace(&a.id.0, id);
        let got = search(&raw, SearchFilter::All).unwrap();
        match got.top {
            Some(HomeItem::Album(album)) => assert_eq!(album.id.0, "MPREone"),
            Some(HomeItem::Playlist(list)) => assert_eq!(list.id.0, "PLone"),
            None => assert_eq!(page, "UNKNOWN"),
            _ => panic!(),
        }
        assert_eq!(got.songs.len(), 3);
    }
}

proptest::proptest! {
    #[test]
    fn unfiltered_search_keeps_shelves_without_a_readable_top_card(part in 0..4usize, other in "[a-z]{0,20}"){
        let mut reply:Value=serde_json::from_str(&fixture("search_all")).unwrap();
        let items=reply.pointer_mut("/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents").unwrap();
        let songs=items[0]["musicCardShelfRenderer"]["contents"].take();
        let card=&mut items[0]["musicCardShelfRenderer"];
        match part{
            0=>*card=Value::Null,
            1=>card["title"]=json!(other),
            2=>card["title"]["runs"]=json!([{},null,other]),
            _=>card["title"]["runs"][0]["navigationEndpoint"]=json!({other: {}}),
        }
        items.as_array_mut().unwrap().push(json!({"itemSectionRenderer":{"contents":[null,{"musicShelfRenderer":{"contents":songs}}]}}));
        let got=search(&reply.to_string(), SearchFilter::All).unwrap();
        assert!(got.top.is_none());
        assert_eq!(got.songs.len(),3);
    }
}

#[test]
fn unfiltered_search_distinguishes_empty_sections_from_an_unreadable_reply() {
    let raw = fixture("search_spelling");
    for filter in [SearchFilter::All, SearchFilter::Songs] {
        let hint = search(&raw, filter).unwrap();
        assert_eq!(hint.spelling.as_deref(), Some("radiohead"));
        assert!(hint.songs.is_empty());
    }
    let sections = "/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents";
    let mut hint: Value = serde_json::from_str(&raw).unwrap();
    let mut songs = crate::convert::fixture_json("search_songs");
    let list = songs.pointer_mut(sections).unwrap().as_array_mut().unwrap();
    list.insert(0, hint.pointer_mut(sections).unwrap()[1].take());
    let found = search(&songs.to_string(), SearchFilter::Songs).unwrap();
    assert_eq!(found.spelling.as_deref(), Some("radiohead"));
    assert!(!found.songs.is_empty());
    for bad in ["坂".repeat(257), "a\nb".into(), " ".into()] {
        let raw = raw.replace(r#""radiohead""#, &serde_json::to_string(&bad).unwrap());
        assert!(search(&raw, SearchFilter::All).unwrap().spelling.is_none());
    }
    let mut reply: Value = serde_json::from_str(&fixture("search_all")).unwrap();
    for contents in [
        json!([]),
        json!([{"itemSectionRenderer":{"contents":[]}}]),
        json!([{"musicShelfRenderer":{"contents":[]}}]),
        json!([{"itemSectionRenderer":{"contents":[{"messageRenderer":{}}]}}]),
    ] {
        *reply.pointer_mut(sections).unwrap() = contents;
        assert_eq!(
            search(&reply.to_string(), SearchFilter::All).unwrap(),
            featherplay_ytm::SearchResults::default()
        );
    }
    for raw in [json!({"contents":{"somethingNew":{}}}), {
        *reply.pointer_mut(sections).unwrap() = json!([{"somethingNew":{}}]);
        reply
    }] {
        assert!(matches!(
            search(&raw.to_string(), SearchFilter::All),
            Err(featherplay_ytm::ApiError::Parse(_))
        ));
    }
}

proptest::proptest! {
    #[test]
    fn unfiltered_search_lists_each_recording_once(copies in 1..6usize, top in 0..3usize) {
        let mut reply: Value = serde_json::from_str(&fixture("search_all")).unwrap();
        let items = reply.pointer_mut(
            "/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents"
        ).unwrap().as_array_mut().unwrap();
        let card = &mut items[0]["musicCardShelfRenderer"];
        let mut rows = card["contents"].take().as_array().unwrap().clone();
        let chosen = &rows[top]["musicResponsiveListItemRenderer"];
        card["title"] = chosen["flexColumns"][0]["musicResponsiveListItemFlexColumnRenderer"]["text"].clone();
        let id = chosen["playlistItemData"]["videoId"].as_str().unwrap().to_owned();

        // Give the two editions an artist, since the top card is no longer an artist.
        let row = &mut rows[(top + 1) % 3]["musicResponsiveListItemRenderer"];
        row["flexColumns"][1]["musicResponsiveListItemFlexColumnRenderer"]["text"]["runs"][2] =
            json!({"text":"Band"});
        let clean = row["playlistItemData"]["videoId"].as_str().unwrap().to_owned();
        let mut explicit: Value = serde_json::from_str(
            &row.to_string().replace(&clean, "other-edition")
        ).unwrap();
        explicit["badges"] = json!([{"musicInlineBadgeRenderer":{"icon":{"iconType":"MUSIC_EXPLICIT_BADGE"}}}]);
        card["contents"] = json!(rows);
        rows.push(json!({"musicResponsiveListItemRenderer":explicit}));
        for _ in 0..copies {
            items.push(json!({"musicShelfRenderer":{"contents":rows}}));
        }
        let got = search(&reply.to_string(), SearchFilter::All).unwrap();
        assert!(matches!(got.top, Some(HomeItem::Track(t)) if t.id.0 == id));
        let ids = got.songs.iter().map(|t| t.id.0.as_str()).collect::<Vec<_>>();
        assert_eq!(ids.len(), 3);
        assert!(!ids.contains(&id.as_str()));
        assert_eq!(ids.iter().collect::<std::collections::HashSet<_>>().len(), 3);
        let at = |id: &str| ids.iter().position(|v| *v == id).unwrap();
        assert!(at("other-edition") < at(&clean));
    }
}

#[test]
fn podcast_suggestions_keep_both_destinations_without_art() {
    let show = browse(
        "MPSPPLtest0000000",
        "MUSIC_PAGE_TYPE_PODCAST_SHOW_DETAIL_PAGE",
    );
    let row = |endpoint: Value, title: Value, by: Value| {
        json!({"musicResponsiveListItemRenderer":{
            "navigationEndpoint":endpoint,"flexColumns":[column(title),column(by)]
        }})
    };
    let raw = reply(
        vec![],
        vec![
            row(show.clone(), json!([{"text":"Voyages"}]), json!([])),
            row(
                json!({"watchEndpoint":{"videoId":"part1"}}),
                json!([{"text":"Crossing","navigationEndpoint":browse("MPEDpart1","MUSIC_PAGE_TYPE_PODCAST_EPISODE_DETAIL_PAGE")}]),
                json!([{"text":"Dec 12"},{"text":" · "},{"text":"Voyages","navigationEndpoint":show}]),
            ),
        ],
    );
    let out = convert::search_suggestions(&raw).unwrap();
    assert!(matches!(&out.results[0].item,HomeItem::Playlist(p) if p.id.0=="MPSPPLtest0000000"));
    let HomeItem::Track(t) = &out.results[1].item else {
        panic!("missing episode")
    };
    assert_eq!(t.video_type, VideoType::Episode);
    assert_eq!(t.episode.as_ref().unwrap().date.as_deref(), Some("Dec 12"));
    assert_eq!(t.artists[0].name, "Voyages");
}

#[test]
fn query_suggestion_typed_stays_on_utf8_boundary_after_trimming() {
    let raw = reply(
        vec![json!({
            "searchSuggestionRenderer": {
                "suggestion": { "runs": [
                    { "text": " é", "bold": true },
                    { "text": "é" }
                ] },
                "navigationEndpoint": { "searchEndpoint": { "query": " éé" } }
            }
        })],
        vec![],
    );
    let got = convert::search_suggestions(&raw).expect("parse");
    let q = &got.queries[0];
    assert_eq!(q.text, "éé");
    assert!(
        q.text.is_char_boundary(q.typed),
        "typed {} is mid-character in {:?}",
        q.typed,
        q.text
    );
}
