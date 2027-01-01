use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant, SystemTime};

use featherplay_core::model::MAX_ANSWER;

use super::guest::web_client_version;
use super::http::{cookie_host, http_client_with};
use super::query::AccountSwitcherQuery;
use super::*;

/// A local port that takes connections and never answers.
fn silent_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}/browse", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for conn in listener.incoming() {
            held.push(conn);
        }
    });
    url
}

#[tokio::test]
async fn a_server_that_never_answers_times_out() {
    let url = silent_server();
    let client = http_client_with(&Identity::default(), Duration::from_millis(300)).unwrap();
    let t = Instant::now();
    let sent = tokio::time::timeout(Duration::from_secs(5), client.get(&url).send()).await;
    let err = sent
        .expect("neither an answer nor an error within 5 s")
        .expect_err("an answer from a silent server");
    assert!(err.is_timeout(), "{err}");
    assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
}

/// Whoever waits for a connection knows its absence by this, and nothing else.
#[tokio::test]
async fn only_a_request_that_nobody_answers_is_unanswered() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let closed = format!("http://{}/browse", listener.local_addr().unwrap());
    drop(listener);
    let error = async |url: &str| {
        let client = http_client(&Identity::default()).unwrap();
        let client = ytmapi_rs::Client::new_from_reqwest_client(client);
        let sent = client.get_query(url, [], &()).await;
        sent.err().map(map_error)
    };
    let away = error(&closed).await.expect("an answer from a closed port");
    assert!(away.unanswered(), "{away}");
    let busy = ApiError::Network("API error code 429".into());
    assert!(!busy.unanswered());
}

/// Serves one request on a local port and hands back its head, lower-cased.
fn one_request() -> (String, std::thread::JoinHandle<String>) {
    serve_once("HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}".into())
}

/// Serves one request on a local port with `reply`, and hands back its head,
/// lower-cased.
fn serve_once(reply: String) -> (String, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!(
        "http://{}/getAccountSwitcherEndpoint",
        listener.local_addr().unwrap()
    );
    let served = std::thread::spawn(move || answer(&listener, &reply));
    (url, served)
}

/// Sends one GET the way ytmapi-rs does (its `Client`, with per-request headers like
/// the browser token's) over the client built for `identity`.
async fn head_sent_as(identity: &Identity) -> String {
    let (url, served) = one_request();
    let client = ytmapi_rs::Client::new_from_reqwest_client(http_client(identity).unwrap());
    let headers = [
        ("Authorization", std::borrow::Cow::from("SAPISIDHASH 1_x")),
        ("Cookie", "SAPISID=x".into()),
    ];
    client.get_query(&url, headers, &()).await.expect("request");
    served.join().expect("server")
}

/// A brand account sends its index and page id, a Google account its index only, the
/// default identity neither.
#[tokio::test]
async fn an_identity_sends_its_index_and_page_id_headers() {
    let cases = [
        (
            "a brand account",
            Identity::new(0, Some("100000000000000000002")).unwrap(),
            Some("0"),
            Some("100000000000000000002"),
        ),
        (
            "a Google account",
            Identity::new(2, None).unwrap(),
            Some("2"),
            None,
        ),
        ("the default identity", Identity::default(), None, None),
    ];
    for (label, identity, authuser, pageid) in cases {
        let head = head_sent_as(&identity).await;
        for (name, want) in [("x-goog-authuser", authuser), ("x-goog-pageid", pageid)] {
            match want {
                Some(v) => assert!(
                    head.contains(&format!("\r\n{name}: {v}\r\n")),
                    "{label}: {name}"
                ),
                None => assert!(!head.contains(name), "{label}: {name} sent"),
            }
        }
        // ytmapi-rs's own headers still go out alongside.
        assert!(
            head.contains("\r\nauthorization: sapisidhash 1_x\r\n"),
            "{label}"
        );
        assert!(head.contains("\r\ncookie: sapisid=x\r\n"), "{label}");
    }
}

#[tokio::test]
async fn the_mobile_lyrics_request_goes_without_the_session() {
    // The mobile client is refused (400) with the web session's cookies; lyrics are public.
    let (url, served) = one_request();
    let public = http_client(&Identity::default()).unwrap();
    mobile_browse(&public, &url, "MPLYt_x")
        .await
        .expect("request");
    let head = served.join().expect("server");
    assert!(head.starts_with("post "), "{head}");
    assert!(!head.contains("\r\ncookie:"), "cookies sent");
    assert!(!head.contains("\r\nauthorization:"), "authorization sent");
    assert!(head.contains("\r\norigin: https://music.youtube.com\r\n"));
}

#[tokio::test]
async fn web_video_search_is_public_even_with_a_resumed_brand_account() {
    let brand = Identity::new(0, Some("100000000000000000002")).unwrap();
    let account = YtMusic::resume("SAPISID=abc;", &brand, "1.20261101.01.00").unwrap();
    for api in [YtMusic::guest().unwrap(), account] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let served = std::thread::spawn(move || {
            use std::io::{BufRead, BufReader};
            let (mut socket, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&mut socket);
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") {
                assert_ne!(reader.read_line(&mut head).unwrap(), 0);
            }
            let head = head.to_ascii_lowercase();
            let len = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length: "))
                .unwrap();
            let mut body = vec![0; len.parse().unwrap()];
            reader.read_exact(&mut body).unwrap();
            socket.write_all(reply("{}").as_bytes()).unwrap();
            (
                head,
                serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            )
        });
        assert_eq!(api.public_search("Two words", &origin).await.unwrap(), "{}");
        let (head, body) = served.join().unwrap();
        assert!(head.starts_with("post /youtubei/v1/search?prettyprint=false "));
        assert!(head.contains("\r\norigin: https://www.youtube.com\r\n"));
        for name in [
            "cookie",
            "authorization",
            "x-goog-authuser",
            "x-goog-pageid",
            "x-goog-visitor-id",
        ] {
            assert!(!head.contains(&format!("\r\n{name}:")));
        }
        assert_eq!(
            body,
            serde_json::json!({
                "query":"Two words", "params":"EgIQAQ==", "context":holding::web_context()
            })
        );
    }
}

#[tokio::test]
async fn web_video_search_refusals_do_not_ask_for_sign_in() {
    let api = YtMusic::guest().unwrap();
    for code in [401, 403, 429] {
        let (url, served) = serve_once(format!(
            "HTTP/1.1 {code} refused\r\ncontent-length: 0\r\n\r\n"
        ));
        let err = api.public_search("test", &url).await.unwrap_err();
        assert!(matches!(&err, ApiError::Network(_)));
        assert_eq!(err.too_many(), code == 429);
        served.join().unwrap();
    }
    let (url, served) = serve_once(reply(&"x".repeat(MAX_ANSWER + 1)));
    assert!(matches!(
        api.public_search("test", &url).await,
        Err(ApiError::Parse(_))
    ));
    let _ = served.join();
}

/// An answer of the largest size there is counts; one byte more is refused, whether it was
/// read by us or by ytmapi-rs.
#[tokio::test]
async fn an_answer_larger_than_any_page_is_refused() {
    let public = http_client(&Identity::default()).unwrap();
    for (len, fits) in [(MAX_ANSWER, true), (MAX_ANSWER + 1, false)] {
        let body = "x".repeat(len);
        let (url, served) = serve_once(format!(
            "HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n{body}"
        ));
        let read = mobile_browse(&public, &url, "MPLYt_x").await;
        assert_eq!(read.is_ok(), fits, "{len}");
        assert_eq!(sized(body).is_ok(), fits, "{len}");
        // The refusing side hangs up while the rest is still being sent.
        let _ = served.join();
    }
}

#[test]
fn a_continuation_asks_for_the_same_page_with_its_token() {
    let browse = Browse {
        id: "FEmusic_charts",
        params: None,
        country: Some("ZZ"),
    };
    let first = Post::of(&browse);
    let next = first.next("tok".into());
    assert_eq!(PostQuery::path(&next), "browse");
    assert_eq!(PostQuery::header(&next), browse.header());
    let params: Vec<_> = PostQuery::params(&next)
        .into_iter()
        .map(|(k, v)| (k, v.into_owned()))
        .collect();
    assert_eq!(
        params,
        [
            ("ctoken", "tok".to_string()),
            ("continuation", "tok".to_string())
        ]
    );
}

#[test]
fn a_visitor_sends_the_web_client_version_for_the_day() {
    let at = |days: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(days * 86_400 + 3_600);
    assert_eq!(web_client_version(at(20_763)), "1.20261106.01.00");
    assert_eq!(web_client_version(at(11_016)), "1.20000229.01.00");
}

#[test]
fn a_refusal_to_a_visitor_asks_to_sign_in_never_ends_a_session() {
    // ytmapi-rs hands back the body whatever the status: the refusal is in the JSON.
    let refused = r#"{"error":{"code":403,"message":"The caller does not have permission"}}"#;
    assert_eq!(guest_reply(refused.into()), Err(ApiError::SignInRequired));
    let fine = r#"{"responseContext":{},"contents":{}}"#;
    assert_eq!(guest_reply(fine.into()).as_deref(), Ok(fine));
    let other = r#"{"error":{"code":500}}"#;
    assert_eq!(guest_reply(other.into()).as_deref(), Ok(other));
}

#[test]
fn a_resumed_session_sends_the_kept_client_version() {
    // Not async: building it sends nothing.
    let api = YtMusic::resume(
        "A=1; SAPISID=abc/def; B=2",
        &Identity::default(),
        "1.20261101.01.00",
    )
    .expect("resume");
    assert!(api.signed_in());
    assert_eq!(api.client_version().as_deref(), Some("1.20261101.01.00"));
    assert_eq!(YtMusic::guest().unwrap().client_version(), None);
}

#[test]
fn a_session_resumes_only_with_its_sapisid_and_a_version_that_looks_like_one() {
    let id = Identity::default();
    assert_eq!(
        YtMusic::resume("A=1; B=2", &id, "1.20261101.01.00").map(drop),
        Err(ApiError::AuthExpired)
    );
    for odd in ["", "1.2026\"x", "<html>", &"1".repeat(40)] {
        assert!(YtMusic::resume("SAPISID=abc;", &id, odd).is_err(), "{odd}");
    }
}

#[test]
fn another_identity_of_a_resumed_session_is_resumed_too() {
    let api =
        YtMusic::resume("SAPISID=abc;", &Identity::default(), "1.20261101.01.00").expect("resume");
    let other = api.as_identity(&Identity::new(2, None).unwrap()).unwrap();
    assert!(other.is_resumed());
    assert_eq!(other.client_version().as_deref(), Some("1.20261101.01.00"));
    // The same sign-in, and so is the same cookie session again (a reconnect); another
    // sign-in is another, whatever its identity.
    assert_eq!(other.session_number(), api.session_number());
    let again =
        YtMusic::resume("A=1; SAPISID=abc; B=2", &Identity::default(), "1.2").expect("resume");
    assert_eq!(again.session_number(), api.session_number());
    let another =
        YtMusic::resume("SAPISID=xyz;", &Identity::default(), "1.20261101.01.00").expect("resume");
    assert_ne!(another.session_number(), api.session_number());
    assert_ne!(api.session_number(), 0);
    assert_eq!(YtMusic::guest().unwrap().session_number(), 0);
}

#[tokio::test]
async fn only_a_resumed_session_refreshes() {
    // Nothing listens anywhere here: a request would fail as a network error instead.
    let cookies = Cookies::new("SAPISID=abc;");
    let id = Identity::default();
    let http = http_client(&id).unwrap();
    let connected =
        YtMusic::account_session(cookies, &id, "1.20261101.01.00", false, http).unwrap();
    assert!(!connected.is_resumed());
    assert_eq!(connected.refresh().await, Ok(None));
    assert_eq!(YtMusic::guest().unwrap().refresh().await, Ok(None));
}

#[test]
fn an_error_answer_but_a_refused_session_may_be_the_client_version() {
    assert!(refused(
        r#"{"error":{"code":400,"message":"Precondition check failed."}}"#
    ));
    assert!(refused(r#"{"error":{"code":404}}"#));
    assert!(
        !refused(r#"{"error":{"code":401}}"#),
        "a session check is needed"
    );
    assert!(
        !refused(r#"{"error":{"code":403}}"#),
        "a session check is needed"
    );
    assert!(!refused(r#"{"responseContext":{},"contents":{}}"#));
    let page = format!(
        r#"{{"contents":"{}","error":{{"code":400}}}}"#,
        "x".repeat(5000)
    );
    assert!(!refused(&page), "a page isn't parsed for it");
}

#[tokio::test]
async fn a_visitor_is_asked_to_sign_in_for_the_account_without_a_request() {
    // Nothing listens anywhere here: a request would fail as a network error instead.
    let guest = YtMusic::guest().expect("guest");
    assert!(!guest.signed_in());
    let id = TrackId("x".into());
    assert_eq!(
        guest.library_playlists().await,
        Err(ApiError::SignInRequired)
    );
    assert_eq!(
        guest.library_podcasts().await,
        Err(ApiError::SignInRequired)
    );
    assert_eq!(guest.history().await, Err(ApiError::SignInRequired));
    assert_eq!(
        guest.playlist(&PlaylistId("LM".into())).await.map(drop),
        Err(ApiError::SignInRequired)
    );
    assert_eq!(
        guest.rate(&id, LikeStatus::Like).await,
        Err(ApiError::SignInRequired)
    );
    assert_eq!(
        guest.as_identity(&Identity::default()).map(drop),
        Err(ApiError::SignInRequired)
    );
}

#[test]
fn cookies_may_only_go_to_youtube_and_google_over_https() {
    let ok = |u: &str| cookie_host(&reqwest::Url::parse(u).unwrap());
    assert!(ok("https://music.youtube.com/youtubei/v1/browse"));
    assert!(ok("https://youtube.com/"));
    assert!(ok("https://consent.youtube.com/m"));
    assert!(ok("https://accounts.google.com/ServiceLogin"));
    assert!(!ok("http://music.youtube.com/"), "plain HTTP");
    assert!(!ok("https://music.youtube.com.example.net/"));
    assert!(!ok("https://notyoutube.com/"));
    assert!(!ok("https://youtube.com.example/"));
    assert!(!ok("https://example.net/?u=music.youtube.com"));
}

#[tokio::test]
async fn a_redirect_away_from_youtube_is_not_followed() {
    // Stands for any other host: it must never see the request.
    let (target, elsewhere) = one_request();
    let (url, served) = serve_once(format!(
        "HTTP/1.1 307 Temporary Redirect\r\nlocation: {target}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
    ));
    let client =
        ytmapi_rs::Client::new_from_reqwest_client(http_client(&Identity::default()).unwrap());
    let headers = [("Cookie", std::borrow::Cow::from("SAPISID=x"))];
    let sent = client.get_query(&url, headers, &()).await;
    served.join().expect("server");
    assert!(sent.is_err(), "the redirect was followed");
    assert!(
        !elsewhere.is_finished(),
        "the redirect target was contacted"
    );
}

/// The recorded mix's three pages (`tests/fixtures/playlist_mix.json`).
fn mix_pages() -> Vec<String> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/playlist_mix.json"
    );
    let raw = std::fs::read_to_string(path).expect("fixture");
    let pages: Vec<serde_json::Value> = serde_json::from_str(&raw).expect("pages");
    pages.iter().map(serde_json::Value::to_string).collect()
}

/// Follows the mix's continuation pages with the recording answering, and notes in order
/// each page asked for and each page handed on (its song count). `stop` stops after the
/// first continuation page.
async fn follow_mix(stop: bool) -> Vec<String> {
    let pages = mix_pages();
    let id = PlaylistId("VLRDTMAK5uy_FIXTURE_MIX_100000000000000000000".into());
    let (_, rest) = convert::playlist_first(&pages[0], &id).expect("first page");
    let log = std::sync::Mutex::new(Vec::new());
    let note = |s: String| log.lock().unwrap().push(s);
    let mut asked = 0;
    let fetch = |_token: String| {
        asked += 1;
        note(format!("fetch {asked}"));
        let page = pages[asked].clone();
        async move { Ok(page) }
    };
    let mut each = |part: PlaylistPart| {
        let n = match &part {
            PlaylistPart::First(p) => p.tracks.len(),
            PlaylistPart::More { tracks, .. } => tracks.len(),
        };
        note(format!("page {n}"));
        if stop {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let read = follow_rest(rest.expect("more pages"), fetch, &mut each)
        .await
        .expect("follow");
    note(format!("{read} pages"));
    log.into_inner().unwrap()
}

#[tokio::test]
async fn a_playlists_page_is_handed_on_before_the_next_is_asked_for() {
    assert_eq!(
        follow_mix(false).await,
        ["fetch 1", "page 3", "fetch 2", "page 0", "3 pages"]
    );
}

#[tokio::test]
async fn no_page_is_asked_for_once_the_reader_has_stopped() {
    assert_eq!(follow_mix(true).await, ["fetch 1", "page 3", "2 pages"]);
}

/// A guest can't read automatic lists, including their continuation pages.
#[tokio::test]
async fn automatic_playlists_require_the_account_on_every_page() {
    let guest = YtMusic::guest().unwrap();
    let pages = mix_pages();
    for name in ["VLLM", "RDPN", "VLSE"] {
        let id = PlaylistId(name.into());
        assert_eq!(
            guest.playlist_first(&id).await.map(drop),
            Err(ApiError::SignInRequired)
        );
        let (_, rest) = convert::playlist_first(&pages[0], &id).expect("first page");
        let read = guest
            .playlist_rest(rest.expect("more pages"), |_| ControlFlow::Continue(()))
            .await;
        assert_eq!(read, Err(ApiError::SignInRequired));
    }
    // The existing playlist path makes the same single read as the pinned query.
    let feed = playlist_query(&PlaylistId("RDPN".into()));
    assert_eq!(
        feed.header(),
        ytmapi_rs::query::GetNewEpisodesQuery.header()
    );
}

#[test]
fn a_playlist_edit_sends_each_change_only_once() {
    use serde_json::json;
    let id = PlaylistId("VLPLmine".into());
    let name = json!({"action": "ACTION_SET_PLAYLIST_NAME", "playlistName": "Piano"});
    let desc = json!({"action": "ACTION_SET_PLAYLIST_DESCRIPTION", "playlistDescription": "1\n2"});
    let clear = json!({"action": "ACTION_SET_PLAYLIST_DESCRIPTION", "playlistDescription": ""});
    assert!(PlaylistChange::default().query(&id).is_none());
    for (title, text, actions) in [
        (Some("Piano"), None, json!([name])),
        (None, Some(""), json!([clear])),
        (None, Some("1\n2"), json!([desc])),
        (Some("Piano"), Some("1\n2"), json!([name, desc])),
    ] {
        let change = PlaylistChange {
            title: title.map(String::from),
            description: text.map(String::from),
        };
        let query = change.query(&id).unwrap();
        let post = Post::of(&query);
        assert_eq!(post.path(), "browse/edit_playlist");
        assert_eq!(
            serde_json::Value::Object(post.header()),
            json!({"playlistId":"PLmine","actions":actions})
        );
    }

    let query = EditPlaylistQuery::new_privacy_status(
        PlaylistID::from_raw("PLmine"),
        PrivacyStatus::Private,
    );
    assert_eq!(
        serde_json::Value::Object(Post::of(&query).header()),
        serde_json::json!({
            "playlistId": "PLmine",
            "actions": [{"action": "ACTION_SET_PLAYLIST_PRIVACY", "playlistPrivacy": "PRIVATE"}]
        })
    );
}

/// A move goes as the web player sends a dragged song: `ACTION_MOVE_VIDEO_BEFORE` with the
/// entry and the one it now comes before, or no successor for the end of the list; several
/// moves are that many actions, in order, in one request, to the bare playlist id.
#[test]
fn a_move_names_the_entry_and_its_successor_or_none_at_the_end() {
    use crate::{EntryId, PlaylistMove};
    let entry = |s: &str| EntryId(s.into());
    let moves = [
        PlaylistMove {
            entry: entry("A1"),
            before: Some(entry("C3")),
        },
        PlaylistMove {
            entry: entry("B2"),
            before: None,
        },
    ];
    let query = query::MoveInPlaylist {
        playlist: convert::bare_playlist_id("VLPLmine"),
        moves: &moves,
    };
    let post = Post::of(&query);
    assert_eq!(post.path(), "browse/edit_playlist");
    assert!(post.params().is_empty());
    assert_eq!(
        serde_json::Value::Object(post.header()),
        serde_json::json!({
            "playlistId": "PLmine",
            "actions": [
                {
                    "action": "ACTION_MOVE_VIDEO_BEFORE",
                    "setVideoId": "A1",
                    "movedSetVideoIdSuccessor": "C3",
                },
                { "action": "ACTION_MOVE_VIDEO_BEFORE", "setVideoId": "B2" },
            ],
        })
    );
}

#[tokio::test]
async fn a_guest_moves_nothing_and_no_moves_send_nothing() {
    let guest = YtMusic::guest().expect("guest");
    let id = PlaylistId("PLmine".into());
    assert_eq!(guest.move_in_playlist(&id, &[]).await, Ok(()));
    let one = [crate::PlaylistMove {
        entry: crate::EntryId("A1".into()),
        before: None,
    }];
    assert_eq!(
        guest.move_in_playlist(&id, &one).await,
        Err(ApiError::SignInRequired)
    );
    assert_eq!(
        guest
            .create_playlist("x", &[], crate::PlaylistPrivacy::Unlisted)
            .await,
        Err(ApiError::SignInRequired)
    );
    assert_eq!(
        guest.remove_from_playlist(&id, &[]).await,
        Ok(String::new())
    );
    let one_remove = [crate::PlaylistRemove {
        entry: crate::EntryId("A1".into()),
        track: TrackId("v1".into()),
    }];
    assert_eq!(
        guest.remove_from_playlist(&id, &one_remove).await,
        Err(ApiError::SignInRequired)
    );
}

/// A removal goes as the web player's "Remove from playlist" sends it: `ACTION_REMOVE_VIDEO`
/// with each row's `setVideoId` and `removedVideoId`, several at once in one request, to the
/// bare playlist id.
#[test]
fn a_removal_names_each_entry_and_video_in_one_request() {
    use crate::{EntryId, PlaylistRemove};
    let items = [
        PlaylistRemove {
            entry: EntryId("56B44F6D10557CC6".into()),
            track: TrackId("xJtqXz521mM".into()),
        },
        PlaylistRemove {
            entry: EntryId("289F4A46DF0A30D2".into()),
            track: TrackId("I1OzfxybATE".into()),
        },
    ];
    let query = query::RemoveFromPlaylist {
        playlist: convert::bare_playlist_id("VLPLmine"),
        items: &items,
    };
    let post = Post::of(&query);
    assert_eq!(post.path(), "browse/edit_playlist");
    assert!(post.params().is_empty());
    assert_eq!(
        serde_json::Value::Object(post.header()),
        serde_json::json!({
            "playlistId": "PLmine",
            "actions": [
                {
                    "action": "ACTION_REMOVE_VIDEO",
                    "setVideoId": "56B44F6D10557CC6",
                    "removedVideoId": "xJtqXz521mM",
                },
                {
                    "action": "ACTION_REMOVE_VIDEO",
                    "setVideoId": "289F4A46DF0A30D2",
                    "removedVideoId": "I1OzfxybATE",
                },
            ],
        })
    );
}

/// A discography card for album `n`.
fn release_card(n: usize) -> serde_json::Value {
    serde_json::json!({ "musicTwoRowItemRenderer": {
        "title": { "runs": [{ "text": format!("Album {n}"), "navigationEndpoint": {
            "browseEndpoint": { "browseId": format!("MPREb_{n}") } } }] },
        "subtitle": { "runs": [{ "text": "Album" }, { "text": " • " }, { "text": "2020" }] },
    } })
}

fn next(token: Option<String>) -> serde_json::Value {
    match token {
        Some(t) => serde_json::json!([{ "nextContinuationData": { "continuation": t } }]),
        None => serde_json::json!([]),
    }
}

/// A discography page with albums `cards`, going on to `token`: the first page, or a grid
/// continuation.
fn release_page(first: bool, cards: &[usize], token: Option<String>) -> String {
    let grid = serde_json::json!({
        "items": cards.iter().map(|&n| release_card(n)).collect::<Vec<_>>(),
        "continuations": next(token),
    });
    if !first {
        return serde_json::json!({ "continuationContents": { "gridContinuation": grid } })
            .to_string();
    }
    serde_json::json!({ "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [{
        "tabRenderer": { "content": { "sectionListRenderer": {
            "contents": [{ "gridRenderer": grid }] } } } }] } } })
    .to_string()
}

/// Follows a discography whose page `n` (after the first) `page` makes; returns the albums
/// and the tokens asked for.
async fn follow_discography(page: impl Fn(usize) -> String) -> (Vec<String>, Vec<String>) {
    let asked = std::sync::Mutex::new(Vec::new());
    let first = release_page(true, &[0, 1], Some("t1".into()));
    let releases = follow_releases(first, |token: String| {
        let mut asked = asked.lock().unwrap();
        asked.push(token);
        let reply = page(asked.len());
        async move { Ok(reply) }
    })
    .await
    .expect("follow");
    let ids = releases
        .items
        .iter()
        .map(|r| r.album.id.0.clone())
        .collect();
    (ids, asked.into_inner().unwrap())
}

#[tokio::test]
async fn a_discography_is_followed_to_the_end_of_its_grid() {
    let (ids, asked) = follow_discography(|n| match n {
        1 => release_page(false, &[2, 3], Some("t2".into())),
        _ => release_page(false, &[4], None),
    })
    .await;
    assert_eq!(ids, ["MPREb_0", "MPREb_1", "MPREb_2", "MPREb_3", "MPREb_4"]);
    assert_eq!(asked, ["t1", "t2"]);
}

/// A grid that never ends stops at `RELEASE_PAGES`, and one whose page adds nothing new
/// (the same albums again) stops there.
#[tokio::test]
async fn a_discography_that_goes_on_or_repeats_stops() {
    let (ids, asked) =
        follow_discography(|n| release_page(false, &[n + 1], Some(format!("t{}", n + 1)))).await;
    assert_eq!(asked.len(), RELEASE_PAGES - 1);
    assert_eq!(ids.len(), RELEASE_PAGES + 1);
    let (ids, asked) = follow_discography(|_| release_page(false, &[1], Some("t1".into()))).await;
    assert_eq!((ids.len(), asked.len()), (2, 1));
}

fn answer(listener: &TcpListener, reply: &str) -> String {
    let (mut stream, _) = listener.accept().expect("accept");
    let mut head = Vec::new();
    let mut buf = [0; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut buf).expect("read");
        assert_ne!(n, 0);
        head.extend_from_slice(&buf[..n]);
    }
    stream.write_all(reply.as_bytes()).expect("write");
    String::from_utf8_lossy(&head).to_lowercase()
}

/// A pair of GETs to the same endpoint, as on a refusal and a retry.
fn read_twice(first: &str, second: &str) -> (String, std::thread::JoinHandle<[String; 2]>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/browse", listener.local_addr().unwrap());
    let replies =
        [first, second].map(|body| format!("HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n{body}"));
    let served = std::thread::spawn(move || replies.map(|reply| answer(&listener, &reply)));
    (url, served)
}

fn renewal_page() -> (String, std::thread::JoinHandle<String>) {
    serve_once("HTTP/1.1 200 OK\r\nSet-Cookie: __Secure-1PSIDTS=new==; Domain=.youtube.com; Path=/; Secure\r\nSet-Cookie: SIDCC=next; Path=/\r\nConnection: close\r\n\r\n{\"INNERTUBE_CLIENT_VERSION\":\"1.2\"}".into())
}

const REFUSED: &str = r#"{"error":{"code":403}}"#;
const LOGGED_OUT: &str = r#"{"responseContext":{"serviceTrackingParams":[{"params":[{"key":"logged_in","value":"0"}]}]}}"#;

#[tokio::test]
async fn a_denied_player_request_is_not_replayed() {
    let api = YtMusic::resume("SAPISID=a", &Identity::default(), "1.2").unwrap();
    for (status, body, limited) in [
        (403, "", false),
        (200, REFUSED, false),
        (200, LOGGED_OUT, false),
        (429, "", true),
        (200, r#"{"error":{"code":429}}"#, true),
    ] {
        let (url, served) = serve_once(reply(body).replacen("200", &status.to_string(), 1));
        let error = api.stream_player_at(&url, "song", 123).await.unwrap_err();
        let request = served.join().unwrap();
        assert!(request.starts_with("post ") && request.contains("cookie: sapisid=a"));
        assert!(error.refused() && !error.unanswered(), "{error}");
        assert_eq!(error.too_many(), limited);
    }
}

#[tokio::test]
async fn a_refused_read_retries_with_the_renewed_header_and_saves_it_once() {
    let old = "SAPISID=a; __Secure-1PSIDTS=old; PREF=x";
    let next = "SAPISID=a; __Secure-1PSIDTS=new==; PREF=x; SIDCC=next";
    let api = YtMusic::resume(old, &Identity::default(), "1.2").unwrap();
    let other = api.as_identity(&Identity::new(1, None).unwrap()).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    api.on_cookie_change(old, move |previous, header| {
        tx.send((previous, header)).unwrap()
    });
    let (page, served) = renewal_page();
    let (url, reads) = read_twice(REFUSED, "{}");
    let query = AccountSwitcherQuery(&url);
    assert_eq!(
        api.read_account(
            &query,
            Need::Catalogue,
            &page,
            Check::Switcher(&url),
            http::denied
        )
        .await
        .as_deref(),
        Ok("{}")
    );
    let requests = reads.join().unwrap();
    assert!(requests[0].contains(&old.to_lowercase()));
    assert!(requests[1].contains(&next.to_lowercase()));
    assert!(served.join().unwrap().contains(&old.to_lowercase()));
    assert_eq!(rx.try_recv().unwrap(), (old.to_string(), next.to_string()));
    assert!(rx.try_recv().is_err());
    let (url, sent) = one_request();
    other
        .raw_account(&AccountSwitcherQuery(&url))
        .await
        .unwrap();
    assert!(sent.join().unwrap().contains(&next.to_lowercase()));
}

const SIGNED_IN: &str = include_str!("../../tests/fixtures/account_switcher.json");
const SIGNED_OUT: &str = include_str!("../../tests/fixtures/account_switcher_signed_out.json");

fn reply(body: &str) -> String {
    format!("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{body}")
}

const LOGIN: &str = "https://accounts.google.com/v3/signin/identifier?continue=music";
const CONSENT: &str = "https://consent.youtube.com/m?continue=music";
const CONSENT_PAGE: &str = r#"<html><form action="https://consent.youtube.com/save"><input name="continue"></form></html>"#;

#[tokio::test]
async fn session_check_requires_a_complete_successful_page_at_the_right_address() {
    let api = YtMusic::resume("SAPISID=a", &Identity::default(), "1.2").unwrap();
    let cases = [
        (LOGIN, reply(LOGIN_PAGE), Some(Evidence::SignedOut)),
        (CONSENT, reply(CONSENT_PAGE), Some(Evidence::Consent)),
        (LOGIN, reply(CONSENT_PAGE), None),
        (CONSENT, reply(LOGIN_PAGE), None),
        (LOGIN, reply("<html>Proxy sign in</html>"), None),
        (LOGIN, reply(&LOGIN_PAGE.replace("id=", "data-id=")), None),
        (
            "https://accounts.google.com.example.org/v3/signin/identifier",
            reply(LOGIN_PAGE),
            None,
        ),
        (
            "https://accounts.google.com/preferences",
            reply(LOGIN_PAGE),
            None,
        ),
        (
            "http://accounts.google.com/v3/signin/identifier",
            reply(LOGIN_PAGE),
            None,
        ),
        (
            "https://accounts.google.com:444/v3/signin/identifier",
            reply(LOGIN_PAGE),
            None,
        ),
        (LOGIN, reply(LOGIN_PAGE.trim_end_matches("</html>")), None),
        (
            LOGIN,
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: 5000\r\nConnection: close\r\n\r\n{LOGIN_PAGE}"
            ),
            None,
        ),
        (
            LOGIN,
            reply(LOGIN_PAGE).replacen("200 OK", "429 Too Many Requests", 1),
            None,
        ),
        (
            LOGIN,
            reply(LOGIN_PAGE).replacen("200 OK", "500 Server Error", 1),
            None,
        ),
        (
            query::SWITCHER.0,
            reply(SIGNED_OUT).replacen("200 OK", "500 Server Error", 1),
            None,
        ),
        (
            query::SWITCHER.0,
            reply(&format!(")]}}'\n{SIGNED_IN}")),
            Some(Evidence::SignedIn),
        ),
    ];
    for (to, response, expected) in cases {
        let (url, _) = serve_once(response.clone());
        assert_eq!(
            api.check_account(Check::Recorded(&url, to)).await,
            expected,
            "{to}"
        );
        if expected.is_none() {
            let (page, _) = serve_once(reply("no version"));
            let (url, _) = serve_once(response);
            assert_eq!(
                write_once(&api, &page, Check::Recorded(&url, to)).await,
                refusal()
            );
        }
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/closed", listener.local_addr().unwrap());
    drop(listener);
    assert_eq!(api.check_account(Check::Switcher(&url)).await, None);
    let menu = include_str!("../../tests/fixtures/account_menu.json");
    let (url, served) = serve_once(reply(menu));
    assert_eq!(
        api.check_account(Check::Menu(&url)).await,
        Some(Evidence::SignedIn)
    );
    let head = served.join().unwrap();
    assert!(head.starts_with("post ") && head.contains("cookie: sapisid=a"));
}

#[tokio::test]
async fn session_check_after_a_failed_renewal_and_a_write_agrees_with_a_read() {
    let api = YtMusic::resume("SAPISID=a", &Identity::default(), "1.2").unwrap();
    for (to, body, expected) in [
        (LOGIN, LOGIN_PAGE, ApiError::AuthExpired),
        (CONSENT, CONSENT_PAGE, ApiError::ConsentRequired),
        (query::SWITCHER.0, LOGIN_PAGE, refusal()),
    ] {
        for renews in [false, true] {
            let (page, _) = serve_once(reply(if renews {
                r#"{"INNERTUBE_CLIENT_VERSION":"1.2"}"#
            } else {
                "no version"
            }));
            let read = if renews {
                read_twice(LOGGED_OUT, LOGGED_OUT).0
            } else {
                serve_once(reply(LOGGED_OUT)).0
            };
            let (url, _) = serve_once(reply(body));
            let got = api
                .read_account(
                    &AccountSwitcherQuery(&read),
                    Need::Account,
                    &page,
                    Check::Recorded(&url, to),
                    http::denied,
                )
                .await;
            if to == query::SWITCHER.0 {
                assert!(matches!(
                    got,
                    Err(ApiError::Network(_) | ApiError::Parse(_))
                ));
            } else {
                assert_eq!(got, Err(expected.clone()));
            }
        }

        let (page, _) = serve_once(reply("no version"));
        let (url, _) = serve_once(reply(body));
        let got = write_once(&api, &page, Check::Recorded(&url, to)).await;
        assert_eq!(got, expected);
        assert_eq!(api.cookie_header().as_deref(), Some("SAPISID=a"));
    }
}

const LOGIN_PAGE: &str = r#"<!doctype html><html><head><base href="https://accounts.google.com/v3/signin/"></head><body><input id="identifierId" type="email" name="identifier"></body></html>"#;

#[tokio::test]
async fn a_second_refusal_ends_the_session_only_if_the_account_check_says_signed_out() {
    let cases = [
        (SIGNED_OUT, Need::Account, Err(ApiError::AuthExpired)),
        (REFUSED, Need::Catalogue, Err(ApiError::AuthExpired)),
        (
            ")]}'\n{\"code\":\"SUCCESS\",\"data\":{}}",
            Need::Account,
            Err(ApiError::AuthExpired),
        ),
        (SIGNED_IN, Need::Account, Err(refusal())),
        (SIGNED_IN, Need::Catalogue, Ok(LOGGED_OUT.to_string())),
        (
            "<html>Consent</html>",
            Need::Catalogue,
            Ok(LOGGED_OUT.to_string()),
        ),
    ];
    for (answer, need, expected) in cases {
        let api = YtMusic::resume("SAPISID=a", &Identity::default(), "1.2").unwrap();
        let (page, _) = renewal_page();
        let (url, _) = read_twice(REFUSED, LOGGED_OUT);
        let (check, _) = serve_once(reply(answer));
        let got = api
            .read_account(
                &AccountSwitcherQuery(&url),
                need,
                &page,
                Check::Switcher(&check),
                http::denied,
            )
            .await;
        assert_eq!(got, expected, "{answer:.40}");
    }
}

#[tokio::test]
async fn an_unclear_account_check_keeps_the_session() {
    let api = YtMusic::resume("SAPISID=a", &Identity::default(), "1.2").unwrap();
    let (page, _) = renewal_page();
    let (url, _) = read_twice(REFUSED, REFUSED);
    let (check, _) = serve_once(reply("<html>Consent</html>"));
    let got = api
        .read_account(
            &AccountSwitcherQuery(&url),
            Need::Account,
            &page,
            Check::Switcher(&check),
            http::denied,
        )
        .await;
    assert!(
        matches!(&got, Err(ApiError::Network(m)) if m.contains("API error code 403")),
        "{got:?}"
    );
}

/// A second 401/403 to a catalogue read has no catalogue in it to hand on: while the account
/// checks out, or the check is unclear, it's a refused request, never an ended session.
#[tokio::test]
async fn a_refused_catalogue_read_keeps_a_passing_session() {
    for (answer, said) in [
        (SIGNED_IN, "refused the request"),
        ("<html>Consent</html>", "API error code 403"),
    ] {
        let api = YtMusic::resume("SAPISID=a", &Identity::default(), "1.2").unwrap();
        let (page, _) = renewal_page();
        let (url, _) = read_twice(REFUSED, REFUSED);
        let (check, _) = serve_once(reply(answer));
        let got = api
            .read_account(
                &AccountSwitcherQuery(&url),
                Need::Catalogue,
                &page,
                Check::Switcher(&check),
                http::denied,
            )
            .await;
        assert!(
            matches!(&got, Err(ApiError::Network(m)) if m.contains(said)),
            "{answer:.20}: {got:?}"
        );
    }
}

/// A history page that only asks to sign in, with no signed-out flag in it.
fn history_asking_to_sign_in() -> String {
    serde_json::json!({ "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [{
        "tabRenderer": { "content": { "sectionListRenderer": { "contents": [{
            "itemSectionRenderer": { "contents": [{ "messageRenderer": {
                "text": { "runs": [{ "text": "Sign in to view your history" }] },
                "button": { "buttonRenderer": { "navigationEndpoint": { "signInEndpoint": {} } } }
            } }] } }] } } }
    }] } } })
    .to_string()
}

/// Such a page is a refusal as a 401/403 is: renewed and asked again, and asked twice, the
/// account check decides; it never ends a session on its own.
#[tokio::test]
async fn a_history_that_asks_to_sign_in_is_retried_and_checked() {
    let asks = history_asking_to_sign_in();
    let api = YtMusic::resume("SAPISID=a", &Identity::default(), "1.2").unwrap();
    let (page, _) = renewal_page();
    let (url, reads) = read_twice(&asks, "{}");
    let query = AccountSwitcherQuery(&url);
    let got = api
        .read_account(
            &query,
            Need::Account,
            &page,
            Check::Switcher(&url),
            history_denied,
        )
        .await;
    assert_eq!(got.as_deref(), Ok("{}"));
    reads.join().unwrap();
    for (answer, expected) in [
        (SIGNED_IN, Err(refusal())),
        (SIGNED_OUT, Err(ApiError::AuthExpired)),
    ] {
        let api = YtMusic::resume("SAPISID=a", &Identity::default(), "1.2").unwrap();
        let (page, _) = renewal_page();
        let (url, _) = read_twice(&asks, &asks);
        let (check, _) = serve_once(reply(answer));
        let got = api
            .read_account(
                &AccountSwitcherQuery(&url),
                Need::Account,
                &page,
                Check::Switcher(&check),
                history_denied,
            )
            .await;
        assert_eq!(got, expected, "{answer:.20}");
    }
}

async fn write_once(api: &YtMusic, page: &str, check: Check<'_>) -> ApiError {
    let writes = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/write", writes.local_addr().unwrap());
    let served = std::thread::spawn(move || {
        answer(&writes, &reply(REFUSED));
        writes
    });
    let got = api
        .write_to(AccountSwitcherQuery(&url), page, check)
        .await
        .unwrap_err();
    let writes = served.join().unwrap();
    writes.set_nonblocking(true).unwrap();
    assert!(writes.accept().is_err(), "the write was sent again");
    assert!(got.refused());
    got
}

#[tokio::test]
async fn a_refused_write_is_sent_once() {
    let api = YtMusic::resume("SAPISID=a", &Identity::default(), "1.2").unwrap();
    let (page, _) = renewal_page();
    let (check, _) = serve_once(reply(SIGNED_IN));
    assert_eq!(
        write_once(&api, &page, Check::Switcher(&check)).await,
        refusal()
    );

    for (answer, expired) in [(SIGNED_IN, false), (SIGNED_OUT, true), ("<html/>", false)] {
        let (page, _) = serve_once(reply("no version"));
        let (check, _) = serve_once(reply(answer));
        let error = api.refused_write(&page, Check::Switcher(&check)).await;
        assert!(error.refused(), "{error}");
        assert_eq!(error == ApiError::AuthExpired, expired);
    }
}

#[test]
fn the_account_check_reads_the_switcher_and_the_menu() {
    let menu = include_str!("../../tests/fixtures/account_menu.json");
    assert_eq!(convert::account_check(SIGNED_IN), Some(true));
    assert_eq!(
        convert::account_check(&format!(")]}}'\n{SIGNED_IN}")),
        Some(true)
    );
    assert_eq!(convert::account_check(menu), Some(true));
    assert_eq!(convert::account_check(SIGNED_OUT), Some(false));
    assert_eq!(convert::account_check(REFUSED), Some(false));
    assert_eq!(convert::account_check(r#"{"error":{"code":500}}"#), None);
    assert_eq!(convert::account_check("<html></html>"), None);
    // JSON that isn't the endpoint's says nothing; the endpoint's own reply with no account
    // is a sign-out.
    assert_eq!(convert::account_check("{}"), None);
    assert_eq!(convert::account_check(r#"{"code":"ERROR"}"#), None);
    assert_eq!(
        convert::account_check(r#"{"code":"SUCCESS","data":{"responseContext":{},"actions":[]}}"#),
        Some(false)
    );
    assert!(http::denied(SIGNED_OUT));
    assert!(!http::denied(SIGNED_IN));
}

#[tokio::test]
async fn a_consent_page_is_not_an_expired_session() {
    let api = YtMusic::resume("SAPISID=a", &Identity::default(), "1.2").unwrap();
    let (page, _) =
        serve_once("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n<html>Consent</html>".into());
    assert!(matches!(api.renew(&page).await, Err(ApiError::Parse(_))));
}

#[tokio::test]
async fn a_show_stops_at_a_repeat_or_bad_page_without_requesting_another() {
    use serde_json::json;
    let mut page: serde_json::Value =
        serde_json::from_str(include_str!("../../tests/fixtures/podcast_show.json")).unwrap();
    let shelf=page.pointer_mut("/contents/twoColumnBrowseResultsRenderer/secondaryContents/sectionListRenderer/contents/0/musicShelfRenderer").unwrap();
    let repeat = json!([{"nextContinuationData":{"continuation":"next"}}]);
    shelf["continuations"] = repeat.clone();
    let first = page.to_string();
    for answer in [
        Ok(json!({"continuationContents":{"musicShelfContinuation":{"contents":[], "continuations":repeat}}}).to_string()),
        Ok(json!({"onResponseReceivedActions":[{"appendContinuationItemsAction":{"continuationItems":[]}}]}).to_string()),
        Err(ApiError::Network("offline".into())),
    ]{
        let (_, rest) = convert::playlist_first(&first, &PlaylistId("MPSPPLtest".into())).unwrap();
        let mut once = Some(answer);
        let mut parts = 0;
        let result = follow_rest(
            rest.expect("continuation"),
            |token| {
                assert_eq!(token, "next");
                std::future::ready(once.take().expect("asked twice"))
            },
            &mut |_| {
                parts += 1;
                ControlFlow::Continue(())
            },
        )
        .await;
        assert!(result.is_err());
        assert_eq!(parts, 0);
    }
}
