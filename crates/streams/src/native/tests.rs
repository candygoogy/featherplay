use super::*;
use crate::expiry::query_param;

pub(super) const EMBED: &str = include_str!("../../tests/fixtures/native/embed.html");
/// A recorded `player` answer for `h46YpWrg55Q` without cookies (2026-10-28), cut to
/// formats 140 and 251, with the CDN host, request ids and signatures scrubbed.
pub(super) const PLAYER: &str = include_str!("../../tests/fixtures/native/player-embedded.json");
/// The visionOS client's answer for the same song (2026-11-10), cut and scrubbed the
/// same way: its URLs have no `n` and no cipher.
pub(super) const VISIONOS_PLAYER: &str =
    include_str!("../../tests/fixtures/native/player-visionos.json");
pub(super) const VIDEO: &str = "h46YpWrg55Q";
/// Stands in for a preprocessed player: `n` reversed, `sig` without its first two
/// characters and reversed.
pub(super) const FAKE_PLAYER: &str = r#"_result.n = (n) => n.split("").reverse().join("");
_result.sig = (s) => s.slice(2).split("").reverse().join("");"#;

/// A fresh folder of the test's own, removed on drop (`crate::test_dir`).
pub(super) fn home(name: &str) -> crate::TestDir {
    crate::test_dir(&format!("native-{name}"))
}

pub(super) fn config() -> EmbedConfig {
    parse_embed_page(EMBED).unwrap()
}

/// A pre-roll ad slot as the embedded client got them from 2026-11-05: the URL answers
/// 403 until the ad could be skipped (seen live: 403 at once, 206 after the 5 s).
pub(super) const AD_SLOT: &str = r#""adSlots":[{"adSlotRenderer":{"adSlotMetadata":{"triggerEvent":"SLOT_TRIGGER_EVENT_BEFORE_CONTENT"},"fulfillmentContent":{"fulfilledLayout":{"playerBytesAdLayoutRenderer":{"renderingContent":{"instreamVideoAdRenderer":{"skipOffsetMilliseconds":5000,"playerVars":"length_seconds=15&x=1"}}}}}}},{"adSlotRenderer":{"adSlotMetadata":{"triggerEvent":"SLOT_TRIGGER_EVENT_LAYOUT_ID_ENTERED"}}}]"#;

/// A resolver over `base` whose state and player are already on disk, asking as the
/// embed alone: these tests are about that client.
fn seeded(name: &str, base: &str) -> (NativeResolver, crate::TestDir) {
    seeded_asking(name, base, &[&clients::EMBEDDED])
}

/// A resolver over `base` whose state and player are already on disk, asking visionOS
/// then the embed: these tests are about the two.
fn seeded_with_visionos(name: &str, base: &str) -> (NativeResolver, crate::TestDir) {
    seeded_asking(name, base, &[&clients::VISIONOS, &clients::EMBEDDED])
}

/// A resolver over `base` whose state and player are already on disk, asking `order`.
fn seeded_asking(
    name: &str,
    base: &str,
    order: &'static [&'static Client],
) -> (NativeResolver, crate::TestDir) {
    let dir = home(name);
    let player = install(&dir.join("players"), &config().player, 20752, FAKE_PLAYER).unwrap();
    // Its bytecode now, so no save runs beside the resolves and the folder can go.
    js::warm(&player.path).unwrap();
    let mut r = NativeResolver::with_dirs(dir.to_path_buf(), base).unwrap();
    r.set_order(order);
    r.inner.save(&Ready {
        config: config(),
        player: Some(player),
        fetched: SystemTime::now(),
        page: 0,
    });
    (r, dir)
}

#[tokio::test]
async fn a_native_resolve_is_one_request() {
    let (base, log) =
        test_server::serve(
            |method, path, body| match (method, path.split('?').next().unwrap()) {
                ("POST", "/youtubei/v1/player") if body.contains(VIDEO) => {
                    (200, PLAYER.to_string())
                }
                _ => (404, String::new()),
            },
        );
    let (r, _dir) = seeded("resolve", &base);
    let s = r.resolve(VIDEO, Quality::High).await.unwrap();
    assert_eq!(
        *log.lock().unwrap(),
        ["POST /youtubei/v1/player?prettyPrint=false"]
    );
    assert_eq!(
        query_param(&s.url, "n").as_deref(),
        Some("dEASjGHLUNUj7mJZgbt")
    );
    let s_in = parse_player_response(PLAYER, VIDEO, Quality::High.itags())
        .unwrap()
        .sig
        .unwrap()
        .1;
    let want: String = s_in[2..].chars().rev().collect();
    assert_eq!(query_param(&s.url, "sig"), Some(want));
    assert_eq!((s.itag, s.mime.as_str()), (251, "audio/webm"));
    assert_eq!(s.video_title.as_deref(), Some("affection"));
}

/// A server for both clients: `visionos` answers the visionOS client's requests that
/// come with the kept visitor, the recorded embedded answer the others.
fn two_clients(visionos: String) -> (String, test_server::Log) {
    let kept = config().visitor_data.unwrap();
    test_server::serve(
        move |method, path, body| match (method, path.split('?').next().unwrap()) {
            ("POST", "/youtubei/v1/player") if body.contains(r#""VISIONOS""#) => {
                if body.contains(&kept) {
                    (200, visionos.clone())
                } else {
                    (400, String::new())
                }
            }
            ("POST", "/youtubei/v1/player") => (200, PLAYER.to_string()),
            _ => (404, String::new()),
        },
    )
}

fn client(s: &ResolvedStream) -> String {
    query_param(&s.url, "c").unwrap_or_default()
}

/// The visionOS client is asked first, with the kept visitor: one request, and its URL
/// as it came.
#[tokio::test]
async fn a_resolve_asks_as_visionos_first() {
    let (base, log) = two_clients(VISIONOS_PLAYER.to_string());
    let (r, _dir) = seeded_asking("visionos", &base, clients::ORDER);
    let s = r.resolve(VIDEO, Quality::High).await.unwrap();
    assert_eq!(log.lock().unwrap().len(), 1, "one request");
    assert_eq!((client(&s).as_str(), s.itag), ("VISIONOS", 251));
    let want = parse_player_response(VISIONOS_PLAYER, VIDEO, Quality::High.itags());
    assert_eq!(s.url, want.unwrap().url);
    assert_eq!(s.available_at, None);
}

/// No stream from the visionOS client (here a sign-in it asks for): the embedded one
/// answers. Three in a row leave resolves to the embedded client alone for a while,
/// then one resolve tries it, and one more failure turns it off again.
#[tokio::test]
async fn without_a_visionos_stream_the_embedded_client_answers() {
    let bot = r#"{"playabilityStatus":{"status":"LOGIN_REQUIRED","reason":"Sign in to confirm you're not a bot"}}"#;
    let (base, log) = two_clients(bot.to_string());
    let (r, _dir) = seeded_with_visionos("no-visionos", &base);
    for asked in [2, 4, 6] {
        let s = r.resolve(VIDEO, Quality::High).await.unwrap();
        assert_eq!(client(&s), "WEB_EMBEDDED_PLAYER");
        assert_eq!(log.lock().unwrap().len(), asked, "visionOS, then the embed");
    }
    r.resolve(VIDEO, Quality::High).await.unwrap();
    assert_eq!(log.lock().unwrap().len(), 7, "the embed alone after three");
    r.clients().end_off(VISIONOS);
    r.resolve(VIDEO, Quality::High).await.unwrap();
    assert_eq!(
        log.lock().unwrap().len(),
        9,
        "tried once after the time off"
    );
    r.resolve(VIDEO, Quality::High).await.unwrap();
    assert_eq!(log.lock().unwrap().len(), 10, "off again after one failure");
}

/// A visionOS answer with ads before the song would wait as long as an embedded one,
/// which may come without: the embedded client answers.
#[tokio::test]
async fn a_visionos_answer_with_ads_goes_to_the_embedded_client() {
    let gated = VISIONOS_PLAYER.replacen('{', &format!("{{{AD_SLOT},"), 1);
    let (base, log) = two_clients(gated);
    let (r, _dir) = seeded_with_visionos("visionos-ads", &base);
    let s = r.resolve(VIDEO, Quality::High).await.unwrap();
    assert_eq!(client(&s), "WEB_EMBEDDED_PLAYER");
    assert_eq!(log.lock().unwrap().len(), 2);
}

/// What the visionOS client won't give for the song's sake (a song that's unavailable)
/// doesn't turn it off, nor do songs prepared aside: after as many as would turn it off,
/// the next click still asks it first. (An age check: `the_answer_without_a_stream_...`.)
#[tokio::test]
async fn song_refusals_and_resolves_aside_leave_visionos_on() {
    let gone = r#"{"playabilityStatus":{"status":"ERROR","reason":"This video is unavailable"}}"#;
    let bot = r#"{"playabilityStatus":{"status":"LOGIN_REQUIRED","reason":"Sign in to confirm you're not a bot"}}"#;
    for (name, answer, aside) in [("gone", gone, false), ("aside", bot, true)] {
        let (base, log) = two_clients(answer.to_string());
        let (r, _dir) = seeded_with_visionos(&format!("visionos-{name}"), &base);
        for _ in 0..crate::health::FAILURES {
            let s = if aside {
                r.resolve_aside(VIDEO, Quality::High).await
            } else {
                r.resolve(VIDEO, Quality::High).await
            };
            assert_eq!(client(&s.unwrap()), "WEB_EMBEDDED_PLAYER", "{name}");
        }
        let n = log.lock().unwrap().len();
        r.resolve(VIDEO, Quality::High).await.unwrap();
        assert_eq!(
            log.lock().unwrap().len(),
            n + 2,
            "{name}: visionOS wasn't asked"
        );
    }
}

const VISIONOS_REFUSAL: &str =
    r#"{"playabilityStatus":{"status":"UNPLAYABLE","reason":"This video is not available"}}"#;

/// The embed always refuses this song. The other client's answer varies.
fn refusing_embed(visionos: &'static str) -> (String, test_server::Log) {
    let embed = r#"{"playabilityStatus":{"status":"UNPLAYABLE","reason":"Video unavailable"}}"#;
    test_server::serve(
        move |method, path, body| match (method, path.split('?').next().unwrap()) {
            ("POST", "/youtubei/v1/player") if body.contains(r#""VISIONOS""#) => {
                (200, visionos.to_string())
            }
            ("POST", "/youtubei/v1/player") => (200, embed.to_string()),
            _ => (404, String::new()),
        },
    )
}

/// YouTube's refusal of a song since 2026-11-11: visionOS says it isn't available and the
/// embed that it's unavailable, which ends the native step as `NotAvailable`. The embed
/// alone saying so (a song visionOS didn't refuse, or with visionOS off) stays a `Skip`, for
/// yt-dlp's default clients to decide.
#[tokio::test]
async fn both_clients_refusing_a_song_is_not_available() {
    let (base, log) = refusing_embed(VISIONOS_REFUSAL);
    let (r, _dir) = seeded_with_visionos("not-available", &base);
    let e = r.resolve(VIDEO, Quality::High).await.unwrap_err();
    assert_eq!(
        e,
        NativeError::NotAvailable("UNPLAYABLE: This video is not available".into())
    );
    assert_eq!(log.lock().unwrap().len(), 2, "visionOS, then the embed");

    let (base, _) = refusing_embed(VISIONOS_REFUSAL);
    let (r, _dir) = seeded("not-available-embed", &base);
    let e = r.resolve(VIDEO, Quality::High).await.unwrap_err();
    assert_eq!(e, NativeError::Skip("UNPLAYABLE: Video unavailable".into()));
}

/// "This video is unavailable" for one song is the song's, but for different songs in a
/// row it's how YouTube answers a client config it no longer takes: that turns it off.
#[test]
fn unavailable_for_different_songs_in_a_row_turns_visionos_off() {
    let gone = Err(failed("ERROR: This video is unavailable"));
    let h = Clients::load(None);
    for _ in 0..crate::health::FAILURES {
        h.answered(VISIONOS, "aaaaaaaaaaa", &gone, true);
    }
    assert!(h.on(VISIONOS), "off for one song");
    h.answered(VISIONOS, "bbbbbbbbbbb", &gone, true);
    assert!(h.on(VISIONOS), "off for two songs");
    h.answered(VISIONOS, "ccccccccccc", &gone, true);
    assert!(!h.on(VISIONOS), "still on after three songs");
}

/// Two refused visionOS URLs in a row leave resolves to the embedded client for a while,
/// at once.
#[tokio::test]
async fn a_refused_visionos_url_twice_leaves_resolves_to_the_embedded_client() {
    let (base, log) = two_clients(VISIONOS_PLAYER.to_string());
    let (r, _dir) = seeded_with_visionos("visionos-refused", &base);
    r.clients().refused_at_start(VISIONOS);
    r.clients().refused_at_start(VISIONOS);
    let s = r.resolve(VIDEO, Quality::High).await.unwrap();
    assert_eq!(client(&s), "WEB_EMBEDDED_PLAYER");
    assert_eq!(log.lock().unwrap().len(), 1, "no visionOS request");
}

/// One refused visionOS URL (2026-11-18: one of 22 from one visitor) leaves visionOS on:
/// its next URL is checked first. One that plays ends the checks; one refused there goes
/// on to the embedded client in the same resolve, and turns visionOS off.
#[tokio::test]
async fn after_one_refused_visionos_url_the_next_is_checked_first() {
    for (name, check, want, requests) in [
        ("visionos-checked", Check::Plays, "VISIONOS", 1),
        (
            "visionos-checked-refused",
            Check::Refused,
            "WEB_EMBEDDED_PLAYER",
            2,
        ),
    ] {
        let (base, log) = two_clients(VISIONOS_PLAYER.to_string());
        let (r, _dir) = seeded_with_visionos(name, &base);
        r.clients().refused_at_start(VISIONOS);
        assert!(r.clients().on(VISIONOS), "{name}");
        *r.inner.check_as.lock().unwrap() = Some(check);
        let s = r.resolve(VIDEO, Quality::High).await.unwrap();
        assert_eq!(client(&s), want, "{name}");
        assert_eq!(log.lock().unwrap().len(), requests, "{name}");
        assert_eq!(*r.inner.check_as.lock().unwrap(), None, "{name}: checked");
        let refused = check == Check::Refused;
        assert_eq!(r.clients().on(VISIONOS), !refused, "{name}");
        assert!(!r.clients().on_probation(VISIONOS), "{name}");
        if refused {
            r.clients().end_off(VISIONOS);
            assert!(
                r.clients().on_probation(VISIONOS),
                "{name}: back on probation"
            );
        }
    }
}

/// A fresh answer asks with a new embed page's visitor, and leaves the kept page to
/// the resolves after it.
#[tokio::test]
async fn a_fresh_resolve_uses_a_new_embed_page_once() {
    let kept = config().visitor_data.unwrap();
    let page = EMBED.replace(&kept, "fresh-visitor");
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = bodies.clone();
    let (base, log) = test_server::serve(move |method, path, body| {
        match (method, path.split('?').next().unwrap()) {
            ("GET", p) if p == format!("/embed/{VIDEO}") => (200, page.clone()),
            ("POST", "/youtubei/v1/player") => {
                seen.lock().unwrap().push(body.to_string());
                (200, PLAYER.to_string())
            }
            _ => (404, String::new()),
        }
    });
    let (r, _dir) = seeded("fresh", &base);
    r.resolve_fresh(VIDEO, Quality::High).await.unwrap();
    r.resolve(VIDEO, Quality::High).await.unwrap();
    assert_eq!(
        *log.lock().unwrap(),
        [
            format!("GET /embed/{VIDEO}?html5=1"),
            "POST /youtubei/v1/player?prettyPrint=false".into(),
            "POST /youtubei/v1/player?prettyPrint=false".into(),
        ]
    );
    let bodies = bodies.lock().unwrap();
    assert!(bodies[0].contains("fresh-visitor"), "{}", bodies[0]);
    assert!(bodies[1].contains(&kept), "{}", bodies[1]);
}

/// A failed request drops the kept page; three pages in a row that can't be fetched turn
/// the step off, so no request goes out after them.
#[tokio::test]
async fn a_failed_request_forgets_the_config_and_three_turn_it_off() {
    let (base, log) = test_server::serve(|_, _, _| (500, String::new()));
    let (r, _dir) = seeded("fails", &base);
    let e = r.resolve(VIDEO, Quality::High).await.unwrap_err();
    assert!(matches!(e, NativeError::Failed(_)), "{e:?}");
    assert!(
        r.inner.forget.lock().unwrap().is_some(),
        "the next resolve fetches the embed page"
    );
    for _ in 0..MAX_FAILURES {
        let _ = r.resolve(VIDEO, Quality::High).await;
    }
    let n = log.lock().unwrap().len();
    assert!(r.resolve(VIDEO, Quality::High).await.is_err());
    assert_eq!(
        log.lock().unwrap().len(),
        n,
        "off: no request after three failures"
    );
    // Once the time off is over, one resolve tries; failing, it turns it off again.
    r.inner.health.lock().unwrap().off_until = Some(Instant::now());
    assert!(r.resolve(VIDEO, Quality::High).await.is_err());
    let n = log.lock().unwrap().len();
    assert!(r.resolve(VIDEO, Quality::High).await.is_err());
    assert_eq!(log.lock().unwrap().len(), n, "off again after one failure");
}

/// A request nobody answers is the network's failure, and keeps the page: the chain asks
/// again once the network is back (`Chain::native_again`).
#[tokio::test]
async fn a_request_without_an_answer_is_the_networks_and_keeps_the_page() {
    // A port nobody listens on any more.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let (r, _dir) = seeded("no-answer", &format!("http://127.0.0.1:{port}"));
    let e = r.resolve(VIDEO, Quality::High).await.unwrap_err();
    assert!(matches!(e, NativeError::Network(_)), "{e:?}");
    assert!(r.inner.forget.lock().unwrap().is_none(), "the page is kept");
}

/// A page or a player answer larger than any real one is read no further.
#[tokio::test]
async fn an_answer_larger_than_any_real_one_is_refused() {
    let (base, _log) = test_server::serve(|_, path, _| {
        let len = MAX_ANSWER + usize::from(!path.contains("fits"));
        (200, "x".repeat(len))
    });
    let (r, _dir) = seeded("too-large", &base);
    let wait = Duration::from_secs(10);
    let page = |path: &str| {
        let url = format!("{base}/{path}");
        let r = r.inner.clone();
        async move { r.get_text(&url, None, wait).await }
    };
    assert_eq!(page("fits").await.unwrap().len(), MAX_ANSWER);
    assert!(matches!(page("over").await, Err(NativeError::Failed(_))));
    let answer = r.inner.post_player(&Value::Null, &[], wait).await;
    assert!(matches!(answer, Err(NativeError::Failed(_))));
}

/// Songs prepared in case they're clicked fail without counting: a page of them can't
/// turn the step off for the clicks.
#[tokio::test]
async fn failures_of_songs_prepared_aside_do_not_turn_it_off() {
    let (base, log) = test_server::serve(|_, _, _| (500, String::new()));
    let (r, _dir) = seeded("aside", &base);
    for _ in 0..MAX_FAILURES {
        assert!(r.resolve_aside(VIDEO, Quality::High).await.is_err());
    }
    let n = log.lock().unwrap().len();
    assert!(r.resolve(VIDEO, Quality::High).await.is_err());
    assert!(log.lock().unwrap().len() > n, "still on: the click asks");
}

/// Some new visitors get answers without URLs, every time, while the kept one and other
/// new ones get URLs for the same song (2026-11-09). An answer without a URL drops the
/// kept page from disk at once, so a start after a short session doesn't load it again.
#[tokio::test]
async fn an_answer_without_a_url_drops_the_kept_page_for_the_next_start() {
    let answer = without_urls();
    let page = EMBED.replace(&config().visitor_data.unwrap(), "fresh-visitor");
    let (base, _log) = test_server::serve(move |_, path, _| {
        if path.starts_with("/embed/") {
            (200, page.clone())
        } else {
            (200, answer.clone())
        }
    });
    let (r, dir) = seeded("no-url", &base);
    let e = r.resolve(VIDEO, Quality::High).await.unwrap_err();
    assert!(matches!(e, NativeError::NoUrl(_)), "{e:?}");
    let next_start = NativeResolver::with_dirs(dir.to_path_buf(), &base).unwrap();
    assert!(
        next_start.inner.load().is_none(),
        "the next start fetches a fresh embed page"
    );
}

/// A kept state whose time is past what the clock can hold (damaged) is read as none,
/// without a panic: the next start fetches the page again.
#[test]
fn a_kept_state_fetched_too_far_ahead_is_not_loaded() {
    let (_r, dir) = seeded("far-fetched", "http://127.0.0.1:9");
    let path = dir.join("state.json");
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    v["fetched"] = u64::MAX.into();
    std::fs::write(&path, v.to_string()).unwrap();
    let next_start = NativeResolver::with_dirs(dir.to_path_buf(), "http://127.0.0.1:9").unwrap();
    assert!(next_start.inner.load().is_none());
}

/// `PLAYER` with its formats' URLs taken out (a SABR-only answer).
fn without_urls() -> String {
    let mut answer: Value = serde_json::from_str(PLAYER).unwrap();
    for f in answer["streamingData"]["adaptiveFormats"]
        .as_array_mut()
        .unwrap()
    {
        let f = f.as_object_mut().unwrap();
        f.remove("url");
        f.remove("signatureCipher");
    }
    answer.to_string()
}

/// The three resolves a start fires at once all got answers without URLs from the kept
/// visitor, which turned the native step off for 30 min (2026-11-09 13:42), while
/// yt-dlp's fresh visitors got URLs. Each asks once more, from one fresh page they share.
#[tokio::test]
async fn answers_without_urls_from_the_kept_page_ask_again_from_one_fresh_page() {
    let kept = config().visitor_data.unwrap();
    let page = EMBED.replace(&kept, "fresh-visitor");
    let bad = without_urls();
    let (base, log) = test_server::serve(move |method, path, body| {
        match (method, path.split('?').next().unwrap()) {
            ("GET", p) if p.starts_with("/embed/") => (200, page.clone()),
            ("POST", "/youtubei/v1/player") if body.contains(&kept) => (200, bad.clone()),
            ("POST", "/youtubei/v1/player") => (200, PLAYER.to_string()),
            _ => (404, String::new()),
        }
    });
    let (r, _dir) = seeded("no-url-again", &base);
    let (a, b, c) = tokio::join!(
        r.resolve(VIDEO, Quality::High),
        r.resolve(VIDEO, Quality::High),
        r.resolve(VIDEO, Quality::High),
    );
    for s in [a, b, c] {
        assert_eq!(s.unwrap().itag, 251);
    }
    let pages = log
        .lock()
        .unwrap()
        .iter()
        .filter(|l| l.starts_with("GET /embed/"))
        .count();
    assert_eq!(pages, 1, "one fresh page for the three");
    assert_eq!(r.inner.health.lock().unwrap().failures, 0);
}

/// Answers without URLs from fresh pages too: the failures of one page count once, so
/// a start's three resolves at once don't turn the native step off. The kept page's
/// answers come one after each resolve's end (as on a busy machine, or behind visionOS
/// answers that took longer): the later two still share the first one's fresh page,
/// though its answer failed meanwhile.
#[tokio::test]
async fn the_failures_of_one_page_count_once() {
    let kept = config().visitor_data.unwrap();
    let fetched = std::sync::atomic::AtomicUsize::new(0);
    let asked = std::sync::atomic::AtomicUsize::new(0);
    let (done, held) = std::sync::mpsc::channel::<()>();
    let held = Mutex::new(held);
    let bad = without_urls();
    let (base, log) = test_server::serve(move |_, path, body| {
        if path.starts_with("/embed/") {
            let n = fetched.fetch_add(1, Ordering::Relaxed);
            (200, EMBED.replace(&kept, &format!("visitor-{n}")))
        } else {
            if body.contains(&kept) && asked.fetch_add(1, Ordering::Relaxed) > 0 {
                let _ = held.lock().unwrap().recv();
            }
            (200, bad.clone())
        }
    });
    let (r, _dir) = seeded("no-url-once", &base);
    let resolve = || async {
        let e = r.resolve(VIDEO, Quality::High).await;
        let _ = done.send(());
        e
    };
    let (a, b, c) = tokio::join!(resolve(), resolve(), resolve());
    for e in [a, b, c] {
        assert!(matches!(e, Err(NativeError::NoUrl(_))), "{e:?}");
    }
    let pages = log
        .lock()
        .unwrap()
        .iter()
        .filter(|l| l.starts_with("GET /embed/"))
        .count();
    assert_eq!(pages, 1, "one fresh page for the three");
    let n = log.lock().unwrap().len();
    let _ = r.resolve(VIDEO, Quality::High).await;
    assert!(
        log.lock().unwrap().len() > n,
        "still on: the next resolve asks"
    );
}

/// An embed page that names player `abcd1234`, that player's JS (which has an `sts`),
/// and the player API's recorded answer.
fn new_player_server() -> (String, test_server::Log) {
    test_server::serve(|method, path, _| {
        if path.starts_with("/embed/") {
            (200, EMBED.replace("096efeec", "abcd1234"))
        } else if method == "POST" {
            (200, PLAYER.to_string())
        } else {
            (200, "var x={signatureTimestamp:20760};".into())
        }
    })
}

/// Stands in for the preprocessing: gives `player` for any JS.
fn stub(player: &'static str) -> Preprocessor {
    Preprocessor::Stub(Arc::new(move |_: &str| Ok(player.to_string())))
}

/// YouTube moves on to a new player a few times a week, and preprocessing one takes
/// seconds: the song is answered with the older player meanwhile, and the new one
/// takes over once it's installed.
#[tokio::test]
async fn a_new_player_is_installed_behind_the_older_ones_answer() {
    /// `n` in upper case: not what the older player answers.
    const NEW_PLAYER: &str = "_result.n = (n) => n.toUpperCase(); _result.sig = (s) => s;";
    let (base, log) = new_player_server();
    let (mut r, dir) = seeded("new-player", &base);
    // Preprocessing ends when the test lets it.
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    r.set_preprocessor(Preprocessor::Stub(Arc::new(move |_: &str| {
        let _ = wait.lock().unwrap().recv();
        Ok(NEW_PLAYER.to_string())
    })));
    // The kept page goes: the next one names `abcd1234`.
    r.refused();
    let s = r.resolve(VIDEO, Quality::High).await.unwrap();
    assert_eq!(
        query_param(&s.url, "n").as_deref(),
        Some("dEASjGHLUNUj7mJZgbt"),
        "the older player's answer, while the new one is being made"
    );
    go.send(()).unwrap();
    for _ in 0..500 {
        let st = r.inner.state.lock().await;
        if st.as_ref().is_some_and(|st| {
            st.player
                .as_ref()
                .is_some_and(|p| p.key == st.config.player)
        }) {
            break;
        }
        drop(st);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let s = r.resolve(VIDEO, Quality::High).await.unwrap();
    assert_eq!(
        query_param(&s.url, "n").as_deref(),
        Some("TBGZJM7JUNULHGJSAED")
    );
    let new = installed(
        &dir.join("players"),
        &PlayerKey::parse("abcd1234-main").unwrap(),
    )
    .unwrap();
    assert!(
        js::bytecode_path(&new.path).is_file(),
        "the install saved its bytecode"
    );
    let log = log.lock().unwrap();
    let fetched = log.iter().filter(|l| l.contains("/s/player/"));
    assert_eq!(fetched.count(), 1);
}

/// A player whose challenges couldn't be solved isn't the one answering from then on,
/// though the kept state names it: the next resolve fetches a page and answers with the
/// player that page names, installed now.
#[tokio::test]
async fn a_player_that_couldnt_be_solved_gives_way_to_the_next_one() {
    let (base, log) = new_player_server();
    let (mut r, _dir) = seeded("bad-player", &base);
    r.set_preprocessor(stub(FAKE_PLAYER));
    r.inner
        .health
        .lock()
        .unwrap()
        .bad
        .insert(config().player, String::new());
    r.resolve(VIDEO, Quality::High).await.unwrap();
    assert!(
        log.lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("/s/player/abcd1234/")),
        "the page's player wasn't installed: {:?}",
        log.lock().unwrap()
    );
}

/// A player whose challenges throw or run past the solver's limit can't be solved; one
/// the solver once didn't answer for (a busy machine) or that stopped (a thread that
/// couldn't start) is tried again, but not after it didn't answer again.
#[test]
fn a_player_is_set_aside_for_its_own_failures_and_repeated_timeouts() {
    let bad = |errors: &[&str]| {
        let mut h = Health::default();
        let player = config().player;
        for e in errors {
            h.solve_failed(&player, e);
        }
        h.bad.contains_key(&player)
    };
    assert!(bad(&["n: TypeError: not a function"]));
    assert!(bad(&[js::OVER_LIMIT]), "a run past the limit");
    assert!(!bad(&[js::STOPPED, js::STOPPED, js::STOPPED]));
    assert!(!bad(&[js::TIMED_OUT]), "one timeout");
    assert!(bad(&[js::TIMED_OUT, js::TIMED_OUT]), "timed out again");
}

/// A first run has no player. The app's start fetches a page and starts installing its
/// player (`prepare`); a client that needs it waits for that install instead of making it
/// again, so the first song is one request more, as any other.
#[tokio::test]
async fn a_first_run_has_its_player_before_the_first_song() {
    let (base, log) = new_player_server();
    let dir = home("first-run");
    let mut r = NativeResolver::with_dirs(dir.to_path_buf(), &base).unwrap();
    r.set_order(&[&clients::EMBEDDED]);
    r.set_preprocessor(stub(FAKE_PLAYER));
    r.prepare().await;
    assert_eq!(log.lock().unwrap()[0], "GET /embed/?html5=1");
    r.resolve(VIDEO, Quality::High).await.unwrap();
    assert_eq!(
        *log.lock().unwrap(),
        [
            "GET /embed/?html5=1",
            "GET /s/player/abcd1234/player_ias.vflset/en_US/base.js",
            "POST /youtubei/v1/player?prettyPrint=false"
        ],
        "the player installed once, then the song asked the player API"
    );
    // With a player there, a start asks nothing.
    let next_start = NativeResolver::with_dirs(dir.to_path_buf(), &base).unwrap();
    next_start.prepare().await;
    assert_eq!(log.lock().unwrap().len(), 3);
}

/// A kept main player must not answer for a page that now needs the TCL variant
/// of the same version, even while the new player is being installed.
#[tokio::test]
async fn a_tcl_page_uses_its_own_player_and_timestamp_across_restarts() {
    let (base, log) = test_server::serve(|method, path, body| {
        if path.starts_with("/embed/") {
            (
                200,
                format!(
                    r#"<link href="/s/player/096efeec/www-player.css">{}"#,
                    EMBED.replace("player_embed_es6.", "player_embed_es6_tcl.")
                ),
            )
        } else if path == "/s/player/096efeec/player_ias_tcl.vflset/en_US/base.js" {
            (200, "var x={signatureTimestamp:20752001};".into())
        } else if method == "POST" && body.contains(r#""signatureTimestamp":20752001"#) {
            (200, PLAYER.to_string())
        } else {
            (404, String::new())
        }
    });
    let (mut r, dir) = seeded("tcl", &base);
    r.set_preprocessor(stub(FAKE_PLAYER));
    r.refused();
    r.resolve(VIDEO, Quality::High).await.unwrap();
    let mut next = NativeResolver::with_dirs(dir.to_path_buf(), &base).unwrap();
    next.set_order(&[&clients::EMBEDDED]);
    next.resolve(VIDEO, Quality::High).await.unwrap();
    assert_eq!(
        log.lock().unwrap().len(),
        4,
        "one page, one player, two requests"
    );
}

/// A child that can't be started (an antivirus may refuse it) leaves the preprocessing
/// to this process: EJS itself answers, here that the stand-in player has nothing to
/// find.
#[tokio::test]
async fn a_preprocessor_that_cannot_start_leaves_the_work_to_this_process() {
    let (base, _log) = new_player_server();
    let dir = home("no-child");
    let mut r = NativeResolver::with_dirs(dir.to_path_buf(), &base).unwrap();
    r.set_preprocessor(Preprocessor::Child(dir.join("no-such-program.exe")));
    let key = PlayerKey::new("abcd1234", players::Variant::Main).unwrap();
    let e = r.inner.install_player(&key).await.unwrap_err();
    assert!(e.to_string().contains("EJS"), "{e}");
}

/// This process's private bytes, in MB.
fn private_mb() -> f64 {
    let ask = format!(
        "(Get-Process -Id {}).PrivateMemorySize64",
        std::process::id()
    );
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &ask])
        .output()
        .unwrap();
    let bytes: f64 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
    bytes / 1_048_576.0
}

/// A measurement on a real player, against a local server that answers at once, so a
/// resolve's time is the solver's: 50 resolves and the memory after them, then a page
/// that names a new player. `MEASURE_PLAYER`: a preprocessed player (a file of
/// `{home}/resolver/players`); `MEASURE_BASE`: a player's JS as YouTube serves it;
/// `MEASURE_PREPROCESSOR`: featherplay.exe, to preprocess in a child as the app does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "a measurement: set MEASURE_PLAYER and MEASURE_BASE"]
async fn measure_resolves_and_a_new_player() {
    let pre = std::fs::read_to_string(std::env::var("MEASURE_PLAYER").unwrap()).unwrap();
    let (head, body) = pre.split_once('\n').unwrap();
    let sts: u64 = head.split(' ').nth(5).unwrap().parse().unwrap();
    let base_js = std::fs::read_to_string(std::env::var("MEASURE_BASE").unwrap()).unwrap();
    let page = EMBED.replace("096efeec", "abcd1234");
    let (base, _log) = test_server::serve(move |method, path, _| {
        match (method, path.split('?').next().unwrap()) {
            ("POST", "/youtubei/v1/player") => (200, PLAYER.to_string()),
            ("GET", p) if p.starts_with("/embed/") => (200, page.clone()),
            ("GET", p) if p.starts_with("/s/player/abcd1234/") => (200, base_js.clone()),
            _ => (404, String::new()),
        }
    });
    let dir = home("measure");
    let player = install(&dir.join("players"), &config().player, sts, body).unwrap();
    let mut r = NativeResolver::with_dirs(dir.to_path_buf(), &base).unwrap();
    r.set_order(&[&clients::EMBEDDED]);
    if let Ok(exe) = std::env::var("MEASURE_PREPROCESSOR") {
        r.set_preprocessor(Preprocessor::Child(exe.into()));
    }
    r.inner.save(&Ready {
        config: config(),
        player: Some(player),
        fetched: SystemTime::now(),
        page: 0,
    });
    println!("private at start: {:.1} MB", private_mb());
    let mut times = Vec::new();
    for i in 0..50 {
        let t = Instant::now();
        let s = r.resolve(VIDEO, Quality::High).await.unwrap();
        times.push(t.elapsed().as_secs_f64() * 1000.0);
        if i == 0 {
            println!("n = {:?}", query_param(&s.url, "n"));
        }
        if i % 10 == 9 {
            println!("private after {} resolves: {:.1} MB", i + 1, private_mb());
        }
    }
    let (first, second) = (times[0], times[1]);
    times.sort_by(f64::total_cmp);
    println!(
        "50 resolves: first {first:.1} ms (from the source), second {second:.1} ms, \
         median {:.1} ms, min {:.1} ms, max {:.1} ms",
        times[25], times[0], times[49]
    );
    tokio::time::sleep(Duration::from_secs(2)).await;
    println!("private after 50 resolves: {:.1} MB", private_mb());
    // A new player appears: the kept page is dropped, the next page names `abcd1234`.
    r.refused();
    let appeared = Instant::now();
    let mut peak = private_mb();
    for i in 0.. {
        let t = Instant::now();
        r.resolve(VIDEO, Quality::High).await.unwrap();
        let took = t.elapsed().as_secs_f64() * 1000.0;
        let player = r
            .inner
            .state
            .lock()
            .await
            .as_ref()
            .and_then(|st| st.player.as_ref())
            .unwrap()
            .key
            .to_string();
        peak = peak.max(private_mb());
        println!(
            "new player, resolve {i} at {:.1} s: {took:.1} ms (player {player}), private {peak:.1} MB at most",
            appeared.elapsed().as_secs_f64()
        );
        if player == "abcd1234-main" || appeared.elapsed() > Duration::from_secs(60) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    println!("private at the end: {:.1} MB", private_mb());
}

/// The anonymous answer for an age-restricted song (`TxEHAQ7-bms`, 2026-11-27, music web
/// client), cut to its playability status. An account that isn't age-verified gets such
/// an answer too.
const AGE_GATED_PLAYER: &str = include_str!("../../tests/fixtures/native/player-age-gated.json");

/// An age check is the client's refusal. The signed-in account's own answer is asked with
/// the kept player's `sts`, and solved with that player; nothing goes out anonymously.
#[tokio::test]
async fn an_age_restricted_song_is_asked_as_the_account() {
    let e = parse_player_response(AGE_GATED_PLAYER, "TxEHAQ7-bms", Quality::High.itags());
    assert_eq!(
        e.unwrap_err(),
        NativeError::Skip("LOGIN_REQUIRED: Sign in to confirm your age".into())
    );
    let (base, log) = test_server::serve(|_, _, _| (404, String::new()));
    let (r, _dir) = seeded("signed", &base);
    let asked = Arc::new(Mutex::new(Vec::new()));
    let ask = |body: &'static str| -> SignedPlayer {
        let asked = asked.clone();
        Box::new(move |video: &str, sts: u64, _| {
            asked.lock().unwrap().push((video.to_string(), sts));
            Box::pin(async move { Some(Ok(body.to_string())) })
        })
    };
    let s = r
        .resolve_signed(VIDEO, Quality::High.itags(), &ask(PLAYER), None)
        .await;
    let s = s.unwrap().unwrap();
    assert_eq!(s.via, Via::NativeSigned);
    assert_eq!(
        query_param(&s.url, "n").as_deref(),
        Some("dEASjGHLUNUj7mJZgbt")
    );
    // Not age-verified: the account's answer is an age check too.
    let e = r
        .resolve_signed(
            "TxEHAQ7-bms",
            Quality::High.itags(),
            &ask(AGE_GATED_PLAYER),
            None,
        )
        .await;
    assert!(matches!(e, Some(Err(NativeError::Skip(_)))), "{e:?}");
    assert_eq!(
        *asked.lock().unwrap(),
        [
            (VIDEO.to_string(), 20752),
            ("TxEHAQ7-bms".to_string(), 20752)
        ]
    );
    let signed_out: SignedPlayer = Box::new(|_, _, _| Box::pin(async { None }));
    assert!(
        r.resolve_signed(VIDEO, Quality::High.itags(), &signed_out, None)
            .await
            .is_none()
    );
    assert!(log.lock().unwrap().is_empty(), "nothing anonymous");
}

#[tokio::test]
async fn premium_falls_back_through_both_formats_then_high() {
    use crate::{Sidecars, StreamResolver, YtDlpResolver};
    use featherplay_core::model::TrackId;

    let premium = PLAYER.replace("251", "774").replace("140", "141");
    let reply = Arc::new(Mutex::new(premium.clone()));
    let body = reply.clone();
    let (base, log) = test_server::serve(move |method, path, _| match (method, path) {
        ("GET", "/signed") => (200, body.lock().unwrap().clone()),
        ("GET", "/774" | "/141") => (403, String::new()),
        ("POST", _) => (200, VISIONOS_PLAYER.to_string()),
        _ => (404, String::new()),
    });
    let (native, dir) = seeded_with_visionos("premium", &base);
    let signed = format!("{base}/signed");
    let r = YtDlpResolver::with_native(
        Sidecars {
            dir: dir.join("sidecars"),
        },
        Some(native),
    )
    .with_signed_player(Box::new(move |_, _, _| {
        let url = signed.clone();
        Box::pin(async move { Some(Ok(reqwest::get(url).await.unwrap().text().await.unwrap())) })
    }));
    let id = TrackId(VIDEO.into());
    r.set_quality(Quality::Premium);
    for itag in [774, 141] {
        let s = r.resolve(&id).await.unwrap();
        assert_eq!(s.itag, itag);
        assert_eq!(s.via, Via::NativeSigned);
        assert!(s.hls.is_none());
        let reply = reqwest::get(format!("{base}/{itag}")).await.unwrap();
        assert_eq!(reply.status(), 403);
        assert_eq!(crate::premium_format(&s.url), Some(itag));
        r.refused(&id, &s.url, 1_048_576);
    }
    let high = r.resolve(&id).await.unwrap();
    assert_eq!((high.itag, high.via), (251, Via::NativeVisionOs));
    assert_eq!(
        *log.lock().unwrap(),
        [
            "GET /signed",
            "GET /774",
            "GET /signed",
            "GET /141",
            "POST /youtubei/v1/player?prettyPrint=false"
        ]
    );

    for (answer, expected) in [
        (premium.replace("774", "251"), 141),
        (PLAYER.to_owned(), 251),
        (AGE_GATED_PLAYER.to_owned(), 251),
    ] {
        r.set_quality(Quality::High);
        r.set_quality(Quality::Premium);
        *reply.lock().unwrap() = answer;
        let s = r
            .resolve_for_play(
                &id,
                None,
                Some((&tokio::sync::Notify::new(), crate::Ahead::Later)),
            )
            .await
            .unwrap();
        assert_eq!(s.itag, expected);
    }
    log.lock().unwrap().clear();
    r.set_quality(Quality::High);
    assert_eq!(r.resolve(&id).await.unwrap().itag, 251);
    assert_eq!(
        *log.lock().unwrap(),
        ["POST /youtubei/v1/player?prettyPrint=false"]
    );
}

/// A bot-check `LOGIN_REQUIRED` (with straight or curly apostrophe) is parsed as `Skip`,
/// treated as a client/IP refusal rather than a song-specific error, and `route_changed`
/// clears kept embed pages and route-bound backoff.
#[tokio::test]
async fn bot_check_login_required_and_route_changed() {
    for body in [
        r#"{"playabilityStatus":{"status":"LOGIN_REQUIRED","reason":"Sign in to confirm you're not a bot"}}"#,
        "{\"playabilityStatus\":{\"status\":\"LOGIN_REQUIRED\",\"reason\":\"Sign in to confirm you\u{2019}re not a bot\"}}",
    ] {
        let e = parse_player_response(body, VIDEO, Quality::High.itags()).unwrap_err();
        assert!(
            matches!(e, NativeError::Skip(ref m) if m.starts_with("LOGIN_REQUIRED:")),
            "{e:?}"
        );
        assert!(!song_not_client(&e), "bot check is client/IP-side: {e:?}");
    }
    let age =
        parse_player_response(AGE_GATED_PLAYER, "TxEHAQ7-bms", Quality::High.itags()).unwrap_err();
    assert!(song_not_client(&age), "age check stays song-side");

    let (base, log) = test_server::serve(|method, path, _| match (method, path) {
        ("GET", p) if p.starts_with("/embed/") => (200, EMBED.to_string()),
        ("POST", p) if p.starts_with("/youtubei/v1/player") => (200, PLAYER.to_string()),
        _ => (404, String::new()),
    });
    let (r, _dir) = seeded("route-changed", &base);
    {
        let mut h = r.inner.health.lock().unwrap();
        h.off_until = Some(Instant::now() + Duration::from_secs(600));
        h.failures = MAX_FAILURES;
    }
    r.route_changed();
    assert!(r.inner.health.lock().unwrap().off_until.is_none());
    let s = r.resolve(VIDEO, Quality::High).await.unwrap();
    assert_eq!(s.itag, 251);
    assert!(
        log.lock()
            .unwrap()
            .iter()
            .any(|req| req.starts_with("GET /embed/")),
        "route_changed drops the old embed page: {:?}",
        log.lock().unwrap()
    );
}

/// The recorded embedded answer as the TV client's: the same formats, its URLs' `c=`.
fn tv_player() -> String {
    PLAYER.replace("c%3DWEB_EMBEDDED_PLAYER", "c%3DTVHTML5")
}

/// Each client answers by its `clientName`. Logs each client asked.
fn client_server(visionos: String, ios: String, tv: String) -> (String, Arc<Mutex<Vec<String>>>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    let (base, _log) = test_server::serve(move |method, path, body| {
        match (method, path.split('?').next().unwrap()) {
            ("GET", p) if p.starts_with("/embed/") => (200, EMBED.to_string()),
            ("POST", "/youtubei/v1/player") => {
                let v: Value = serde_json::from_str(body).unwrap();
                let name = v["context"]["client"]["clientName"]
                    .as_str()
                    .unwrap()
                    .to_string();
                seen.lock().unwrap().push(name.clone());
                match name.as_str() {
                    "VISIONOS" => (200, visionos.clone()),
                    "IOS_PRODUCER" => (200, ios.clone()),
                    "TVHTML5" => (200, tv.clone()),
                    _ => (200, PLAYER.to_string()),
                }
            }
            _ => (404, String::new()),
        }
    });
    (base, asked)
}

const BOT: &str = r#"{"playabilityStatus":{"status":"LOGIN_REQUIRED","reason":"Sign in to confirm you're not a bot"}}"#;

#[tokio::test]
async fn a_song_visionos_calls_unavailable_gets_ungated_aac_and_its_playlist() {
    let master = "https://manifest.googlevideo.com/api/manifest/hls_playlist/expire/2012345678";
    let mut ios: Value =
        serde_json::from_str(&VISIONOS_PLAYER.replace("c=VISIONOS", "c=IOS_PRODUCER")).unwrap();
    let data = &mut ios["streamingData"];
    data["hlsManifestUrl"] = master.into();
    data["adaptiveFormats"]
        .as_array_mut()
        .unwrap()
        .retain(|f| f["itag"] == 140);
    let (base, asked) = client_server(VISIONOS_REFUSAL.into(), ios.to_string(), tv_player());
    let (r, _dir) = seeded_asking("kids", &base, clients::ORDER);
    for quality in [Quality::High, Quality::Standard] {
        let s = r.resolve(VIDEO, quality).await.unwrap();
        assert_eq!(*asked.lock().unwrap(), ["VISIONOS", "IOS_PRODUCER"]);
        assert_eq!((client(&s).as_str(), s.itag), ("IOS_PRODUCER", 140));
        assert_eq!(s.via.label(), "native IOS_PRODUCER");
        assert_eq!(s.hls.as_deref(), Some(master));
        assert_eq!(s.available_at, None);
        asked.lock().unwrap().clear();
    }
}

#[tokio::test]
async fn after_a_producer_refusal_the_tv_still_gets_its_turn() {
    let (base, asked) = client_server(
        VISIONOS_REFUSAL.into(),
        VISIONOS_REFUSAL.into(),
        tv_player(),
    );
    let (r, _dir) = seeded_asking("kids-refused", &base, clients::ORDER);
    let s = r.resolve(VIDEO, Quality::High).await.unwrap();
    assert_eq!(
        *asked.lock().unwrap(),
        ["VISIONOS", "IOS_PRODUCER", "TVHTML5"]
    );
    assert_eq!(s.via, Via::NativeTv);
    asked.lock().unwrap().clear();
    r.clients().set_off("IOS_PRODUCER", Duration::from_secs(60));
    r.resolve(VIDEO, Quality::High).await.unwrap();
    assert_eq!(*asked.lock().unwrap(), ["VISIONOS", "TVHTML5"]);
}

#[tokio::test]
async fn a_region_restriction_goes_straight_to_the_tv() {
    let region = VISIONOS_REFUSAL.replace("not available", "not available in your country");
    let (base, asked) = client_server(region, VISIONOS_PLAYER.into(), tv_player());
    let (r, _dir) = seeded_asking("region", &base, clients::ORDER);
    let s = r.resolve(VIDEO, Quality::High).await.unwrap();
    assert_eq!(*asked.lock().unwrap(), ["VISIONOS", "TVHTML5"]);
    assert_eq!(s.via, Via::NativeTv);
}

/// A resolve asks visionOS, then the TV client, then the embed, skipping each one that's
/// off: with visionOS off the TV client is the first asked, with both off the embed.
#[tokio::test]
async fn a_resolve_asks_visionos_then_the_tv_then_the_embed_while_each_is_on() {
    let (base, asked) = client_server(BOT.into(), BOT.into(), tv_player());
    let (r, _dir) = seeded_asking("three-clients", &base, clients::ORDER);
    let s = r.resolve(VIDEO, Quality::High).await.unwrap();
    assert_eq!((client(&s).as_str(), s.via), ("TVHTML5", Via::NativeTv));
    assert_eq!(*asked.lock().unwrap(), ["VISIONOS", "TVHTML5"]);

    asked.lock().unwrap().clear();
    r.clients().set_off(VISIONOS, Duration::from_secs(60));
    r.resolve(VIDEO, Quality::High).await.unwrap();
    assert_eq!(*asked.lock().unwrap(), ["TVHTML5"], "visionOS off");

    asked.lock().unwrap().clear();
    r.clients().set_off("TVHTML5", Duration::from_secs(60));
    let s = r.resolve(VIDEO, Quality::High).await.unwrap();
    assert_eq!(s.via, Via::NativeEmbedded);
    assert_eq!(*asked.lock().unwrap(), ["WEB_EMBEDDED_PLAYER"], "both off");

    asked.lock().unwrap().clear();
    r.clients().set_off(EMBEDDED, Duration::from_secs(60));
    let e = r.resolve(VIDEO, Quality::High).await.unwrap_err();
    assert!(
        matches!(e, NativeError::Failed(ref m) if m.contains("off")),
        "{e:?}"
    );
    assert!(asked.lock().unwrap().is_empty(), "no request");
    assert_eq!(r.inner.health.lock().unwrap().failures, 0, "not counted");
}

/// A TV answer with ads before the song is a stream that opens later (the chain waits
/// it out), not a failure: the embed isn't asked.
#[tokio::test]
async fn a_tv_answer_with_ads_is_handed_over_with_its_gate() {
    let gated = tv_player().replacen('{', &format!("{{{AD_SLOT},"), 1);
    let (base, asked) = client_server(BOT.into(), BOT.into(), gated);
    let (r, _dir) = seeded_asking("tv-ads", &base, clients::ORDER);
    let s = r.resolve(VIDEO, Quality::High).await.unwrap();
    assert_eq!(client(&s), "TVHTML5");
    assert!(s.available_at.is_some());
    assert_eq!(*asked.lock().unwrap(), ["VISIONOS", "TVHTML5"]);
}

/// The embedded client's answers without URLs (SABR only) for three songs in a row turn it
/// off for hours, kept for the next start: no request, nor fresh page, per song after.
#[tokio::test]
async fn answers_without_urls_for_three_songs_turn_the_embed_off_across_restarts() {
    let bare = without_urls();
    let (base, log) = test_server::serve(move |method, path, body| {
        match (method, path.split('?').next().unwrap()) {
            ("GET", p) if p.starts_with("/embed/") => (200, EMBED.to_string()),
            ("POST", "/youtubei/v1/player") => {
                let v: Value = serde_json::from_str(body).unwrap();
                let video = v["videoId"].as_str().unwrap().to_string();
                (200, bare.replace(VIDEO, &video))
            }
            _ => (404, String::new()),
        }
    });
    let (r, dir) = seeded("sabr", &base);
    for video in ["aaaaaaaaaaa", "bbbbbbbbbbb", "ccccccccccc"] {
        let e = r.resolve(video, Quality::High).await.unwrap_err();
        assert!(matches!(e, NativeError::NoUrl(_)), "{e:?}");
    }
    assert!(!r.clients().on(EMBEDDED));
    let n = log.lock().unwrap().len();
    assert!(r.resolve("ddddddddddd", Quality::High).await.is_err());
    assert_eq!(log.lock().unwrap().len(), n, "no request once off");
    let next = NativeResolver::with_dirs(dir.to_path_buf(), &base).unwrap();
    assert!(!next.clients().on(EMBEDDED), "still off at the next start");
}

/// A URL refused past its first byte: its visitor is dropped (the next resolve fetches a
/// fresh embed page), the other URLs that visitor got aren't usable, and the client's next
/// URL is checked past its first MiB before it's handed over.
#[tokio::test]
async fn a_url_refused_partway_drops_its_visitor_and_checks_the_next_one() {
    let kept = config().visitor_data.unwrap();
    let page = EMBED.replace(&kept, "fresh-visitor");
    let (base, log) = test_server::serve(move |method, path, body| {
        match (method, path.split('?').next().unwrap()) {
            ("GET", p) if p.starts_with("/embed/") => (200, page.clone()),
            // The fresh visitor's URLs aren't the dropped one's.
            ("POST", "/youtubei/v1/player") if body.contains("fresh-visitor") => {
                (200, VISIONOS_PLAYER.replace("c=VISIONOS", "c=VISIONOS&v=2"))
            }
            ("POST", "/youtubei/v1/player") => (200, VISIONOS_PLAYER.to_string()),
            _ => (404, String::new()),
        }
    });
    let (r, _dir) = seeded_with_visionos("partway", &base);
    let refused = r.resolve(VIDEO, Quality::High).await.unwrap();
    let ahead = r.resolve(VIDEO, Quality::High).await.unwrap();
    assert!(r.clients().usable(&ahead.url));
    let epoch = r.clients().epoch();
    // As `YtDlpResolver::refused` does for `at_byte > 0`.
    r.drop_visitor(&refused.url);
    r.clients().refused_midstream(VISIONOS);
    assert!(r.clients().epoch() > epoch);
    assert!(!r.clients().usable(&ahead.url), "the dropped visitor's URL");
    assert!(r.clients().on(VISIONOS) && r.clients().on_probation(VISIONOS));
    *r.inner.check_as.lock().unwrap() = Some(Check::Plays);
    let s = r.resolve(VIDEO, Quality::High).await.unwrap();
    assert_eq!(client(&s), "VISIONOS");
    assert_eq!(s.itag, 251, "a refusal must not lower the next song");
    assert_eq!(*r.inner.check_as.lock().unwrap(), None, "checked");
    assert!(!r.clients().on_probation(VISIONOS));
    assert!(r.clients().usable(&s.url), "a fresh visitor's URL");
    let log = log.lock().unwrap();
    assert_eq!(
        log.iter().filter(|l| l.starts_with("GET /embed/")).count(),
        1,
        "{log:?}"
    );
}

/// Live, signed out, a few requests: `song` through `order` from the resolver in
/// `{FEATHERPLAY_HOME}/resolver`, then 4 KiB past its first 1.25 MiB once its gate is over
/// (`ytdlp::far_check`). Prints the client, the resolve's time, the gate and the read.
async fn live_once(
    home: &std::path::Path,
    label: &str,
    order: &'static [&'static Client],
    song: &str,
) {
    let mut r =
        NativeResolver::with_clients(home.join("resolver"), ORIGIN, Arc::new(Clients::load(None)))
            .unwrap();
    r.set_order(order);
    r.prepare().await;
    let t = Instant::now();
    let s = r.resolve(song, Quality::High).await;
    let took = t.elapsed();
    let s = match s {
        Ok(s) => s,
        Err(e) => {
            println!("{label} {song}: {e} after {took:.2?}");
            return;
        }
    };
    let gate = s
        .available_at
        .and_then(|at| at.duration_since(SystemTime::now()).ok());
    if let Some(gate) = gate {
        tokio::time::sleep(gate + Duration::from_millis(200)).await;
    }
    let t2 = Instant::now();
    let http = crate::ytdlp::check_client().unwrap();
    let check = crate::ytdlp::far_check(&http, &s.url).await.check;
    println!(
        "{label} {song}: c={} itag {} resolved in {took:.2?}, gate {gate:.2?}, far read {check:?} in {:.2?}",
        client(&s),
        s.itag,
        t2.elapsed()
    );
}

/// The live check of the clients (2026-12-14): visionOS, then the TV clients with visionOS
/// left out (the Samsung one featherplay asks, and the spare). Run by hand, signed out:
/// `FEATHERPLAY_HOME=... cargo nextest run -p featherplay-streams
/// live_clients --run-ignored only --no-capture`.
#[tokio::test]
#[ignore = "live: a few YouTube requests"]
async fn live_clients_read_past_the_first_mib() {
    let home = PathBuf::from(std::env::var("FEATHERPLAY_HOME").expect("FEATHERPLAY_HOME"));
    live_once(&home, "visionos", &[&clients::VISIONOS], "9WQBzXr4gFc").await;
    for song in ["Jb6gcoR266U", "XgBPZ68L6TE"] {
        live_once(&home, "tv_samsung", &[&clients::TV_SAMSUNG], song).await;
        live_once(&home, "tv_downgraded", &[&clients::TV_DOWNGRADED], song).await;
    }
}

/// A first start after an update has no player of the page's variant yet, and making one
/// takes up to a minute: visionOS, which needs none, answers meanwhile.
#[tokio::test]
async fn visionos_answers_while_the_first_player_is_made() {
    let kept = config().visitor_data.unwrap();
    let (base, _log) = test_server::serve(move |method, path, body| {
        if path.starts_with("/embed/") {
            (200, EMBED.replace("096efeec", "abcd1234"))
        } else if method == "POST" && body.contains(r#""VISIONOS""#) && body.contains(&kept) {
            (200, VISIONOS_PLAYER.to_string())
        } else if method == "POST" {
            (200, PLAYER.to_string())
        } else {
            (200, "var x={signatureTimestamp:20760};".into())
        }
    });
    let dir = home("first-run-visionos");
    let mut r = NativeResolver::with_dirs(dir.to_path_buf(), &base).unwrap();
    r.set_order(&[&clients::VISIONOS, &clients::EMBEDDED]);
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    r.set_preprocessor(Preprocessor::Stub(Arc::new(move |_: &str| {
        let _ = wait.lock().unwrap().recv();
        Ok(FAKE_PLAYER.to_string())
    })));
    r.prepare().await;
    let s = tokio::time::timeout(Duration::from_secs(5), r.resolve(VIDEO, Quality::High))
        .await
        .expect("visionOS didn't wait for the player")
        .unwrap();
    assert_eq!(client(&s), "VISIONOS");
    go.send(()).unwrap();
}

/// A page's player that fails to install (here: its JS has no `sts`) is tried once per
/// resolve: the next client that needs a player doesn't wait for the same install again.
#[tokio::test]
async fn a_failed_player_install_is_tried_once_per_resolve() {
    let (base, log) = test_server::serve(|method, path, _| {
        if path.starts_with("/embed/") {
            (200, EMBED.replace("096efeec", "abcd1234"))
        } else if method == "POST" {
            (200, PLAYER.to_string())
        } else {
            (200, "var x=1;".into())
        }
    });
    let dir = home("player-fails");
    let mut r = NativeResolver::with_dirs(dir.to_path_buf(), &base).unwrap();
    r.set_order(&[&clients::EMBEDDED, &clients::TV_SAMSUNG]);
    r.set_preprocessor(stub(FAKE_PLAYER));
    // No install in the background: only the resolve's own attempts are counted.
    let key = PlayerKey::parse("abcd1234-main").unwrap();
    r.inner.installing.lock().unwrap().insert(key);
    assert!(r.resolve(VIDEO, Quality::High).await.is_err());
    let log = log.lock().unwrap();
    let fetched = log.iter().filter(|l| l.contains("/s/player/"));
    assert_eq!(fetched.count(), 1, "{log:?}");
}

/// Repeated transient install failures of one player key back off for `OFF_FOR` (never
/// longer than the step's own backoff), stay isolated per key, reset on success, and keep
/// their table bounded.
#[test]
fn player_install_backoff_is_bounded_per_key_and_resets_on_success() {
    let mut h = Health::default();
    let key = PlayerKey::parse("abcd1234-main").unwrap();
    let other = PlayerKey::parse("deadbeef-main").unwrap();
    let t0 = Instant::now();

    for _ in 0..MAX_FAILURES - 1 {
        h.install_failed(&key, t0);
        assert!(!h.install_off(&key, t0));
    }
    h.install_failed(&key, t0);
    assert!(h.install_off(&key, t0));
    assert!(h.install_off(&key, t0 + OFF_FOR - Duration::from_secs(1)));
    assert!(!h.install_off(&key, t0 + OFF_FOR));
    assert!(!h.install_off(&other, t0), "another player key stays on");

    // Once the wait ends, one more failure backs off again for `OFF_FOR`.
    let t1 = t0 + OFF_FOR;
    h.install_failed(&key, t1);
    assert!(h.install_off(&key, t1));
    assert!(!h.install_off(&key, t1 + OFF_FOR));

    // Success clears the backoff completely.
    h.install_cleared(&key);
    assert!(!h.install_off(&key, t1));
    h.install_failed(&key, t1);
    assert!(!h.install_off(&key, t1), "needs MAX_FAILURES again");

    // Many failing keys stay within `INSTALL_BACKOFF_KEPT`.
    for i in 0..(INSTALL_BACKOFF_KEPT * 2) {
        let k = PlayerKey::parse(&format!("{i:08x}-main")).unwrap();
        h.install_failed(&k, t1);
    }
    assert!(h.install_failures.len() <= INSTALL_BACKOFF_KEPT);
}

/// With visionOS off and a player failing to download transiently, `MAX_FAILURES` resolves
/// back off that player key so later songs skip straight to yt-dlp without repeating the
/// install wait. VisionOS stays unaffected, a retry runs once the wait ends, and success or
/// `route_changed` clears the backoff.
#[tokio::test]
async fn repeated_player_install_failures_back_off_without_blocking_visionos() {
    let fail_player = Arc::new(AtomicBool::new(true));
    let fail = fail_player.clone();
    let (base, log) = test_server::serve(move |method, path, body| {
        if path.starts_with("/embed/") {
            (200, EMBED.replace("096efeec", "abcd1234"))
        } else if method == "POST" && body.contains(r#""VISIONOS""#) {
            (200, VISIONOS_PLAYER.to_string())
        } else if method == "POST" {
            (200, PLAYER.to_string())
        } else if fail.load(Ordering::SeqCst) {
            (500, String::new())
        } else {
            (200, "var x={signatureTimestamp:20760};".into())
        }
    });
    let dir = home("player-install-backoff");
    let mut r = NativeResolver::with_dirs(dir.to_path_buf(), &base).unwrap();
    r.set_order(&[&clients::VISIONOS, &clients::EMBEDDED]);
    r.set_preprocessor(stub(FAKE_PLAYER));
    // Suppress background installs so only foreground resolve attempts are counted.
    let key = PlayerKey::parse("abcd1234-main").unwrap();
    r.inner.installing.lock().unwrap().insert(key.clone());
    r.clients().set_off(VISIONOS, Duration::from_secs(300));

    let player_fetches = || {
        log.lock()
            .unwrap()
            .iter()
            .filter(|l| l.contains("/s/player/"))
            .count()
    };

    for expected in 1..=MAX_FAILURES as usize {
        assert!(r.resolve(VIDEO, Quality::High).await.is_err());
        assert_eq!(player_fetches(), expected);
    }
    // Backed off now: later resolves fail immediately without downloading the player.
    assert!(r.resolve(VIDEO, Quality::High).await.is_err());
    assert_eq!(player_fetches(), MAX_FAILURES as usize);
    assert!(
        r.inner.health.lock().unwrap().off_until.is_none(),
        "embed page succeeded, so the whole step is still on"
    );

    // VisionOS needs no player, so it still answers while the player key is backed off.
    r.clients().route_changed();
    let s = r.resolve(VIDEO, Quality::High).await.unwrap();
    assert_eq!(client(&s), "VISIONOS");
    assert_eq!(player_fetches(), MAX_FAILURES as usize);

    // VisionOS off again; once the backoff ends, one failure backs off again.
    r.clients().set_off(VISIONOS, Duration::from_secs(300));
    r.inner
        .health
        .lock()
        .unwrap()
        .install_failures
        .get_mut(&key)
        .unwrap()
        .off_until = Some(Instant::now());
    assert!(r.resolve(VIDEO, Quality::High).await.is_err());
    assert_eq!(player_fetches(), MAX_FAILURES as usize + 1);
    assert!(r.resolve(VIDEO, Quality::High).await.is_err());
    assert_eq!(
        player_fetches(),
        MAX_FAILURES as usize + 1,
        "backed off again after one failure"
    );

    // A route change clears the player install backoff immediately.
    r.route_changed();
    assert!(r.inner.health.lock().unwrap().install_failures.is_empty());

    // Once the player downloads, it installs, clears any backoff, and answers.
    fail_player.store(false, Ordering::SeqCst);
    let s = r.resolve(VIDEO, Quality::High).await.unwrap();
    assert_eq!(client(&s), "WEB_EMBEDDED_PLAYER");
    assert!(r.inner.health.lock().unwrap().install_failures.is_empty());
}

/// What the native step answers when no client gives a stream: visionOS alone refusing
/// a song isn't `NotAvailable` (no second client said so); an age check ends the resolve
/// at once; a bot check from visionOS isn't hidden by the embed's answer after it.
#[tokio::test]
async fn the_answer_without_a_stream_follows_what_the_clients_said() {
    let age = r#"{"playabilityStatus":{"status":"LOGIN_REQUIRED","reason":"Sign in to confirm your age"}}"#;
    let bot = r#"{"playabilityStatus":{"status":"LOGIN_REQUIRED","reason":"Sign in to confirm you're not a bot"}}"#;

    let (base, _) = refusing_embed(VISIONOS_REFUSAL);
    let (r, _dir) = seeded_with_visionos("visionos-alone", &base);
    r.clients().set_off(EMBEDDED, Duration::from_secs(60));
    let e = r.resolve(VIDEO, Quality::High).await.unwrap_err();
    assert!(matches!(e, NativeError::Skip(_)), "{e:?}");

    let (base, log) = refusing_embed(age);
    let (r, _dir) = seeded_with_visionos("visionos-age", &base);
    for asked in 1..=crate::health::FAILURES as usize + 1 {
        let e = r.resolve(VIDEO, Quality::High).await.unwrap_err();
        assert!(crate::chain::age_check(&e).is_some(), "{e:?}");
        assert_eq!(
            log.lock().unwrap().len(),
            asked,
            "visionOS alone, and still on: the song's doing"
        );
    }

    let (base, log) = refusing_embed(bot);
    let (r, _dir) = seeded_with_visionos("visionos-bot", &base);
    let e = r.resolve(VIDEO, Quality::High).await.unwrap_err();
    assert!(crate::chain::bot_check(&e).is_some(), "{e:?}");
    assert_eq!(log.lock().unwrap().len(), 2);
}
