use std::path::{Path, PathBuf};

use super::*;
use crate::native::test_server;
use crate::sidecars::{DENO_EXE, YTDLP_EXE};

/// A fresh home of the test's own with an empty `sidecars` folder, removed on drop
/// (`crate::test_dir`).
fn test_home(name: &str) -> crate::TestDir {
    let home = crate::test_dir(name);
    std::fs::create_dir_all(home.join("sidecars")).unwrap();
    home
}

fn without_native(dir: impl Into<PathBuf>) -> YtDlpResolver {
    YtDlpResolver::with_native(Sidecars { dir: dir.into() }, None)
}

#[track_caller]
fn age_update_stamp(stamp: &Path) {
    let day_old = SystemTime::now() - Duration::from_secs(25 * 3600);
    std::fs::File::options()
        .write(true)
        .open(stamp)
        .unwrap()
        .set_modified(day_old)
        .unwrap();
}

/// The daily `yt-dlp -U` runs only when the last one is a day old (or there's none), and
/// only with the helpers there.
#[tokio::test]
async fn the_daily_update_runs_when_the_last_one_is_a_day_old() {
    let home = test_home("update-daily");
    let dir = home.join("sidecars");
    let r = without_native(dir.clone());
    assert!(!r.update_daily().await, "no helpers, nothing to update");

    // Not programs: an update fails at once, which still counts as one that ran.
    std::fs::write(dir.join(YTDLP_EXE), b"not a program").unwrap();
    std::fs::write(dir.join(DENO_EXE), b"not a program").unwrap();
    assert!(r.update_daily().await, "never updated");

    let stamp = dir.join("yt-dlp.updated");
    std::fs::write(&stamp, b"").unwrap();
    assert!(!r.update_daily().await, "updated today");

    age_update_stamp(&stamp);
    assert!(
        !r.update_daily().await,
        "the last one failed: not again within the hour"
    );
    *r.update_failed.lock().unwrap() = Some(Instant::now() - UPDATE_AGAIN_AFTER);
    assert!(r.update_daily().await, "a day later");
    assert!(
        !r.forced.load(Ordering::SeqCst),
        "a daily update isn't the one after a failure"
    );
}

/// The first failure of a session updates yt-dlp at once, however fresh the daily stamp;
/// after that, only once the stamp is a day old, and an hour after one that failed. No
/// update loop.
#[tokio::test]
async fn the_helpers_are_forced_up_to_date_once_a_session() {
    let home = test_home("update-once");
    let dir = home.join("sidecars");
    // Not a program: the update fails at once, which still counts as an update tried.
    std::fs::write(dir.join(YTDLP_EXE), b"not a program").unwrap();
    let stamp = dir.join("yt-dlp.updated");
    std::fs::write(&stamp, b"").unwrap();
    let r = without_native(dir);

    assert!(!r.helpers_tried());
    assert!(
        r.update_helpers().await,
        "forced, though the stamp is fresh"
    );
    assert!(r.helpers_tried());
    assert!(!r.update_helpers().await, "not twice in a session");

    age_update_stamp(&stamp);
    assert!(
        !r.update_helpers().await,
        "the last one failed (GitHub out of reach): not again within the hour"
    );
    *r.update_failed.lock().unwrap() = Some(Instant::now() - UPDATE_AGAIN_AFTER);
    assert!(r.update_helpers().await, "the daily update, a day later");
}

/// A daily `yt-dlp -U` that failed (GitHub out of reach) starts the one-hour cooldown for
/// `update_helpers` too: the first failing song doesn't run a second `-U` within the hour.
#[tokio::test]
async fn a_failed_daily_update_starts_the_cooldown_for_update_helpers() {
    let home = test_home("update-daily-cooldown");
    let dir = home.join("sidecars");
    std::fs::write(dir.join(YTDLP_EXE), b"not a program").unwrap();
    std::fs::write(dir.join(DENO_EXE), b"not a program").unwrap();
    let r = without_native(dir);

    assert!(r.update_daily().await, "daily update runs and fails");
    assert!(
        r.helpers_tried(),
        "within the hour, another update won't help (the stop notice says so)"
    );
    assert!(
        !r.update_helpers().await,
        "within the hour of a failed daily update: no second -U"
    );

    assert!(
        !r.forced.load(Ordering::SeqCst),
        "the cooldown keeps the session's forced update for later"
    );

    *r.update_failed.lock().unwrap() = Some(Instant::now() - UPDATE_AGAIN_AFTER);
    assert!(
        !r.helpers_tried(),
        "the hour over, an update may help again"
    );
    assert!(
        r.update_helpers().await,
        "once the hour is over, a failing song may try -U again"
    );
    assert!(
        r.forced.load(Ordering::SeqCst),
        "and that was the forced one"
    );
    assert!(
        !r.update_helpers().await,
        "failing again starts a fresh cooldown"
    );
}

/// yt-dlp says why a format is missing only in a warning ("n challenge solving failed",
/// "formats have been skipped"), so the stderr tail a failure logs must keep them.
#[test]
fn a_run_keeps_yt_dlps_warnings_for_the_failure_log() {
    let r = without_native("sidecars");
    let cmd = r.command(
        &TrackId("kXbeLiZY6jc".into()),
        Some(EMBEDDED_ARGS),
        Quality::Standard,
    );
    let args = command_args(&cmd);
    assert!(!args.iter().any(|a| a == "--no-warnings"), "{args:?}");
    let f = "ba[format_id~='^140(-[0-9]+)?$']";
    assert!(args.windows(2).any(|w| w == ["-f", f]), "{args:?}");
    assert_eq!(
        args.last().map(String::as_str),
        Some("https://music.youtube.com/watch?v=kXbeLiZY6jc")
    );
}

#[tokio::test]
async fn a_check_asks_for_the_first_byte_and_reads_the_answer() {
    let (base, log) = test_server::serve(|_, path, _| match path {
        "/plays" => (206, "x".into()),
        "/refused" => (403, String::new()),
        _ => (500, String::new()),
    });
    let http = reqwest::Client::new();
    let at = |path: &str| format!("{base}{path}");
    assert_eq!(first_byte(&http, &at("/plays")).await, Check::Plays);
    assert_eq!(first_byte(&http, &at("/refused")).await, Check::Refused);
    assert_eq!(first_byte(&http, &at("/broken")).await, Check::Unknown);
    assert_eq!(log.lock().unwrap().len(), 3, "one request each, no retry");
    // Nothing listens on port 1.
    assert_eq!(
        first_byte(&http, "http://127.0.0.1:1/x").await,
        Check::Unknown
    );
}

/// A first run: the helpers are missing, so resolves download them, from a local
/// server here (the pins and the GitHub-only policy are `Downloads::pinned`'s).
mod first_run {
    use std::io::Write;
    use std::sync::atomic::AtomicUsize;

    use featherplay_core::failure::HelperFault;
    use sha2::{Digest, Sha256};

    use super::*;
    use crate::native::test_server::Log;

    const YTDLP: &[u8] = b"not really yt-dlp";

    fn sha256(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// deno's release zip, with a stand-in `deno.exe` (`deno`).
    fn deno_zip() -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let stored = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zip.start_file(DENO_EXE, stored).unwrap();
        zip.write_all(b"not really deno").unwrap();
        zip.finish().unwrap().into_inner()
    }

    /// Serves the two helpers, each after `delay`; the first `failures` requests for
    /// yt-dlp answer 503. The embed page and a player for the native request too.
    fn helpers_server(failures: usize, delay: Duration) -> (Downloads, String, Log) {
        failing_server(failures, 503, delay)
    }

    /// `helpers_server`, with the failures answering `status`.
    fn failing_server(failures: usize, status: u16, delay: Duration) -> (Downloads, String, Log) {
        let zip = deno_zip();
        let deno_sha = sha256(&zip);
        let failed = AtomicUsize::new(0);
        let (base, log) = test_server::serve_bytes(move |path| {
            if path == "/yt-dlp.exe" || path == "/deno.zip" {
                std::thread::sleep(delay);
            }
            match path {
                "/yt-dlp.exe" if failed.fetch_add(1, Ordering::SeqCst) < failures => {
                    (status, b"try later".to_vec())
                }
                "/yt-dlp.exe" => (200, YTDLP.to_vec()),
                "/deno.zip" => (200, zip.clone()),
                p if p.starts_with("/embed/") => (
                    200,
                    br#"<script src="/s/player/abcd1234/base.js">"#.to_vec(),
                ),
                _ => (200, b"var x={signatureTimestamp:20752};".to_vec()),
            }
        });
        let downloads = Downloads::local(&[&base], &sha256(YTDLP), &deno_sha);
        (downloads, base, log)
    }

    fn requests(log: &Log, path: &str) -> usize {
        let want = format!("GET {path}");
        log.lock().unwrap().iter().filter(|l| **l == want).count()
    }

    fn resolver(home: &Path, downloads: Downloads) -> YtDlpResolver {
        without_native(home.join("sidecars")).with_downloads(downloads)
    }

    #[tokio::test]
    async fn an_empty_helper_is_replaced_without_downloading_the_other() {
        let home = test_home("empty-helper");
        let (downloads, _, log) = helpers_server(0, Duration::ZERO);
        let r = resolver(&home, downloads);
        std::fs::write(r.sidecars.deno(), b"deno").unwrap();
        for path in [r.sidecars.ytdlp(), r.sidecars.deno()] {
            std::fs::write(path, b"").unwrap();
            assert!(!r.helpers_installed());
            r.install_helpers().await.unwrap();
            assert!(r.helpers_installed());
        }
        assert_eq!(std::fs::read(r.sidecars.ytdlp()).unwrap(), YTDLP);
        assert_eq!(
            std::fs::read(r.sidecars.deno()).unwrap(),
            b"not really deno"
        );
        assert_eq!(requests(&log, "/yt-dlp.exe"), 1);
        assert_eq!(requests(&log, "/deno.zip"), 1);
    }

    /// Past the helpers: the stand-ins aren't programs, so yt-dlp fails to start.
    fn went_on(result: &Result<ResolvedStream, ResolveError>) -> bool {
        matches!(result, Err(ResolveError::ToolFailed { .. }))
    }

    /// The native request needs no helper, so it goes first. The song waits for the
    /// helpers only once that gave nothing and yt-dlp is next, and says so then. Why the
    /// native step was left is told once.
    #[tokio::test]
    async fn a_resolve_waits_for_the_helpers_only_once_the_native_step_failed() {
        let home = test_home("first-run-wait");
        let (downloads, base, log) = helpers_server(0, Duration::ZERO);
        let dir = home.join("sidecars");
        // Its player can't be preprocessed (EJS finds nothing in it), so it fails.
        let native = NativeResolver::with_dirs(home.join("resolver"), &base);
        let told = std::sync::Arc::new(Mutex::new(Vec::new()));
        let waits = told.clone();
        let r = YtDlpResolver::with_native(Sidecars { dir: dir.clone() }, native)
            .with_downloads(downloads)
            .on_helpers_wait(move |id| waits.lock().unwrap().push(id.clone()));
        let id = TrackId("h46YpWrg55Q".into());

        let result = r.resolve(&id).await;

        assert!(went_on(&result), "got {result:?}");
        assert!(dir.join(YTDLP_EXE).is_file() && dir.join(DENO_EXE).is_file());
        assert_eq!(
            *log.lock().unwrap(),
            [
                "GET /embed/h46YpWrg55Q?html5=1",
                "GET /s/player/abcd1234/player_ias.vflset/en_US/base.js",
                "GET /yt-dlp.exe",
                "GET /deno.zip",
            ],
            "the native request comes before the downloads"
        );
        assert_eq!(
            *told.lock().unwrap(),
            std::slice::from_ref(&id),
            "told once"
        );
        assert!(!r.waits_for_helpers(&id), "the wait is over");
        let why = r.take_fallback_reason(&id).expect("a reason");
        assert!(why.contains("EJS"), "{why}");
        assert_eq!(r.take_fallback_reason(&id), None, "the reason told once");
    }

    #[tokio::test]
    async fn resolves_at_once_share_one_download() {
        let home = test_home("first-run-share");
        let (downloads, _, log) = helpers_server(0, Duration::from_millis(300));
        let r = resolver(&home, downloads);

        let (one, two) = (TrackId("aaaaaaaaaaa".into()), TrackId("bbbbbbbbbbb".into()));
        let (started, a, b) = tokio::join!(r.install_helpers(), r.resolve(&one), r.resolve(&two));

        assert_eq!(started, Ok(()));
        assert!(went_on(&a) && went_on(&b), "got {a:?} and {b:?}");
        assert_eq!(
            (requests(&log, "/yt-dlp.exe"), requests(&log, "/deno.zip")),
            (1, 1)
        );
    }

    /// A server error is tried twice more, after a pause, before the download fails.
    #[tokio::test]
    async fn a_download_that_fails_twice_is_tried_again() {
        let home = test_home("first-run-again");
        let (downloads, _, log) = helpers_server(2, Duration::ZERO);
        let r = resolver(&home, downloads);

        let result = r.resolve(&TrackId("h46YpWrg55Q".into())).await;

        assert!(went_on(&result), "got {result:?}");
        assert_eq!(requests(&log, "/yt-dlp.exe"), 3);
    }

    /// GitHub can't be reached for yt-dlp and sends a damaged Deno: both come from the
    /// second source instead, after GitHub's own tries.
    #[tokio::test]
    async fn what_github_cant_give_comes_from_the_second_source() {
        let home = test_home("first-run-second");
        let (github, github_log) = test_server::serve_bytes(|path| match path {
            "/yt-dlp.exe" => (503, b"down".to_vec()),
            _ => (200, b"not the zip".to_vec()),
        });
        let (_, second, second_log) = helpers_server(0, Duration::ZERO);
        let downloads = Downloads::local(&[&github, &second], &sha256(YTDLP), &sha256(&deno_zip()));
        let r = resolver(&home, downloads);

        let result = r.resolve(&TrackId("h46YpWrg55Q".into())).await;

        assert!(went_on(&result), "got {result:?}");
        assert_eq!(
            (
                requests(&github_log, "/yt-dlp.exe"),
                requests(&github_log, "/deno.zip")
            ),
            (3, 1),
            "a server error is tried again, a damaged file isn't"
        );
        assert_eq!(
            (
                requests(&second_log, "/yt-dlp.exe"),
                requests(&second_log, "/deno.zip")
            ),
            (1, 1)
        );
    }

    /// Both sources failing: the toast says what GitHub's failure was.
    #[tokio::test]
    async fn a_file_neither_source_gives_fails_with_githubs_fault() {
        let home = test_home("first-run-neither");
        let (github, _) = test_server::serve_bytes(|_| (503, b"down".to_vec()));
        let (second, _) = test_server::serve_bytes(|_| (404, b"gone".to_vec()));
        let r = resolver(&home, Downloads::local(&[&github, &second], "00", "00"));

        let result = r.resolve(&TrackId("h46YpWrg55Q".into())).await;

        let Err(ResolveError::Sidecar(e)) = &result else {
            panic!("got {result:?}");
        };
        assert_eq!((e.fault, e.status), (HelperFault::Unreachable, Some(503)));
    }

    /// A file that doesn't match its pin is deleted, and said to be damaged.
    #[tokio::test]
    async fn a_download_that_doesnt_match_its_pin_is_damaged() {
        let home = test_home("first-run-damaged");
        let (_, base, _) = helpers_server(0, Duration::ZERO);
        let wrong = sha256(b"another file");
        let r = resolver(&home, Downloads::local(&[&base], &wrong, &wrong));

        let result = r.resolve(&TrackId("h46YpWrg55Q".into())).await;

        let Err(ResolveError::Sidecar(e)) = &result else {
            panic!("got {result:?}");
        };
        assert_eq!(e.fault, HelperFault::Damaged, "{e:?}");
        assert!(
            !home
                .join("sidecars")
                .join(format!("{YTDLP_EXE}.part"))
                .exists()
        );
    }

    /// A missing file stays missing: no second try.
    #[tokio::test]
    async fn a_download_that_isnt_there_is_not_tried_again() {
        let home = test_home("first-run-404");
        let (downloads, _, log) = failing_server(1, 404, Duration::ZERO);
        let r = resolver(&home, downloads);

        let result = r.resolve(&TrackId("h46YpWrg55Q".into())).await;

        assert!(
            matches!(result, Err(ResolveError::Sidecar(_))),
            "got {result:?}"
        );
        assert_eq!(requests(&log, "/yt-dlp.exe"), 1);
    }

    #[tokio::test]
    async fn a_failed_download_fails_the_resolve_and_the_next_resolve_tries_again() {
        let home = test_home("first-run-retry");
        let (downloads, _, log) = helpers_server(3, Duration::ZERO);
        let r = resolver(&home, downloads);
        let id = TrackId("h46YpWrg55Q".into());

        let first = r.resolve(&id).await;
        let Err(ResolveError::Sidecar(e)) = &first else {
            panic!("got {first:?}");
        };
        assert_eq!(
            (e.fault, e.host.as_deref(), e.status),
            (HelperFault::Unreachable, Some("127.0.0.1"), Some(503))
        );
        assert!(e.message.contains("503"), "{e:?}");
        assert_eq!(requests(&log, "/yt-dlp.exe"), 3, "three tries, no loop");

        let second = r.resolve(&id).await;
        assert!(went_on(&second), "got {second:?}");
        assert_eq!(requests(&log, "/yt-dlp.exe"), 4);
    }

    #[tokio::test]
    async fn resolves_waiting_on_a_failed_download_share_its_error() {
        let home = test_home("first-run-fail-shared");
        let (downloads, _, log) = helpers_server(usize::MAX, Duration::from_millis(300));
        let r = resolver(&home, downloads);

        let (one, two) = (TrackId("aaaaaaaaaaa".into()), TrackId("bbbbbbbbbbb".into()));
        let (a, b) = tokio::join!(r.resolve(&one), r.resolve(&two));

        assert!(matches!(a, Err(ResolveError::Sidecar(_))), "got {a:?}");
        assert_eq!(a, b);
        assert_eq!(
            requests(&log, "/yt-dlp.exe"),
            3,
            "one download, tried three times"
        );
    }

    #[tokio::test]
    async fn a_fresh_download_counts_as_todays_update() {
        let home = test_home("first-run-stamp");
        let (downloads, _, _) = helpers_server(0, Duration::ZERO);
        let r = resolver(&home, downloads);

        assert_eq!(r.install_helpers().await, Ok(()));

        // The pinned release is new enough today: no `yt-dlp -U` right after it.
        assert!(!r.update_daily().await);
    }

    #[tokio::test]
    async fn nothing_downloads_when_the_helpers_are_there() {
        let home = test_home("first-run-present");
        let dir = home.join("sidecars");
        std::fs::write(dir.join(YTDLP_EXE), YTDLP).unwrap();
        std::fs::write(dir.join(DENO_EXE), b"not really deno").unwrap();
        let (downloads, _, log) = helpers_server(0, Duration::ZERO);
        let r = resolver(&home, downloads);

        assert_eq!(r.install_helpers().await, Ok(()));
        let result = r.resolve(&TrackId("h46YpWrg55Q".into())).await;

        assert!(went_on(&result), "got {result:?}");
        assert!(log.lock().unwrap().is_empty(), "{:?}", log.lock().unwrap());
    }
}

/// Behind a proxy, yt-dlp goes through the one the HTTP clients take when its run
/// starts: a script's or auto-detection's answer may have come since the resolver was made.
#[test]
fn a_proxy_is_handed_to_yt_dlp() {
    let mut r = without_native("sidecars");
    let id = TrackId("kXbeLiZY6jc".into());
    let args = command_args(&r.command(&id, None, Quality::High));
    assert!(!args.iter().any(|a| a == "--proxy"), "{args:?}");

    r.proxy = || Proxy::parse("http://proxy.corp:3128");
    let args = command_args(&r.command(&id, None, Quality::High));
    assert!(
        args.windows(2)
            .any(|w| w == ["--proxy", "http://proxy.corp:3128/"]),
        "{args:?}"
    );
}

/// High asks yt-dlp for Opus (251), else AAC (140); Standard for AAC only. Each also as one
/// of several audio tracks (`251-3`), whose best yt-dlp ranks the original (issue #37).
#[test]
fn the_quality_setting_picks_the_format_yt_dlp_is_asked_for() {
    let r = without_native("sidecars");
    let id = TrackId("kXbeLiZY6jc".into());
    let format = |r: &YtDlpResolver| {
        let args = command_args(&r.command(&id, None, r.quality()));
        let i = args.iter().position(|a| a == "-f").expect("-f");
        args[i + 1].clone()
    };
    let high = "ba[format_id~='^251(-[0-9]+)?$']/ba[format_id~='^140(-[0-9]+)?$']";
    assert_eq!(format(&r), high, "High by default");
    r.set_quality(Quality::Standard);
    assert_eq!(format(&r), "ba[format_id~='^140(-[0-9]+)?$']");
    r.set_quality(Quality::High);
    assert_eq!(format(&r), high);
    // The user's own yt-dlp config and plugins stay out.
    let args = command_args(&r.command(&id, None, r.quality()));
    assert!(args.iter().any(|a| a == "--ignore-config"));
    assert!(args.iter().any(|a| a == "--no-plugin-dirs"));
}

fn command_args(cmd: &tokio::process::Command) -> Vec<String> {
    cmd.as_std()
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}

/// yt-dlp bot-check stderr (straight or curly apostrophe) stays a `ToolFailed` carrying the
/// message so `Chain` detects it and falls back to `Steps::signed` instead of marking the
/// track permanently unavailable.
#[test]
fn bot_check_stderr_is_not_classified_as_unavailable() {
    for stderr in [
        "ERROR: [youtube] x: Sign in to confirm you're not a bot. Use --cookies",
        "ERROR: [youtube] x: Sign in to confirm you\u{2019}re not a bot. Use --cookies",
    ] {
        match classify_failure(1, stderr) {
            ResolveError::ToolFailed { stderr_tail, .. } => {
                assert!(crate::chain::bot_words(&stderr_tail), "{stderr_tail}");
            }
            other => panic!("expected ToolFailed, got {other:?}"),
        }
    }
}

/// End-to-end `YtDlpResolver` test: native bot-check falls back automatically to
/// `with_signed_player`, remembers the bot-checked route for subsequent tracks, and
/// `route_changed()` clears that state so anonymous native is tried again.
#[tokio::test]
async fn resolver_bot_check_falls_back_to_signed_and_resets_on_route_changed() {
    use std::sync::atomic::AtomicBool;

    const EMBED: &str = include_str!("../../tests/fixtures/native/embed.html");
    const PLAYER: &str = include_str!("../../tests/fixtures/native/player-embedded.json");
    const BOT_CHECK: &str = "{\"playabilityStatus\":{\"status\":\"LOGIN_REQUIRED\",\"reason\":\"Sign in to confirm you\u{2019}re not a bot\"}}";
    const VIDEO: &str = "h46YpWrg55Q";

    let home = test_home("bot-check-e2e");
    let resolver_dir = home.join("resolver");
    let bot_mode = std::sync::Arc::new(AtomicBool::new(true));
    let bot_flag = bot_mode.clone();
    let (base, log) = test_server::serve(move |method, path, _| match (method, path) {
        ("GET", p) if p.starts_with("/embed/") => (200, EMBED.to_string()),
        ("POST", p) if p.starts_with("/youtubei/v1/player") => {
            if bot_flag.load(Ordering::SeqCst) {
                (200, BOT_CHECK.to_string())
            } else {
                (200, PLAYER.to_string())
            }
        }
        _ => (404, String::new()),
    });

    // Seed a preprocessed fake player on disk (same header format as `native::players::install`).
    let players_dir = resolver_dir.join("players");
    std::fs::create_dir_all(&players_dir).unwrap();
    let player_js = format!(
        "// featherplay player 096efeec-main sts 20752 ejs {}\n\
         _result.n = (n) => n.split(\"\").reverse().join(\"\");\n\
         _result.sig = (s) => s.slice(2).split(\"\").reverse().join(\"\");",
        crate::js::EJS_VERSION
    );
    std::fs::write(players_dir.join("096efeec-main.js"), player_js).unwrap();

    // Signed out: clear BotCheck error without touching yt-dlp.
    let native = NativeResolver::with_dirs(resolver_dir.clone(), &base);
    let r_out = YtDlpResolver::with_native(
        Sidecars {
            dir: home.join("sidecars"),
        },
        native,
    );
    let err = r_out.resolve(&TrackId(VIDEO.into())).await.unwrap_err();
    assert!(
        matches!(
            err,
            ResolveError::BotCheck {
                signed_in: false,
                ..
            }
        ),
        "{err:?}"
    );

    // Signed in: native bot-check -> signed fallback -> subsequent track skips anonymous ->
    // route_changed() tries anonymous again.
    let signed_calls = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
    let sc = signed_calls.clone();
    let native = NativeResolver::with_dirs(resolver_dir, &base);
    let r = YtDlpResolver::with_native(
        Sidecars {
            dir: home.join("sidecars"),
        },
        native,
    )
    .with_signed_player(Box::new(move |video, _sts, _| {
        sc.lock().unwrap().push(video.to_string());
        let body = PLAYER.replace(VIDEO, video);
        Box::pin(async move { Some(Ok(body)) })
    }));

    let s1 = r.resolve(&TrackId(VIDEO.into())).await.unwrap();
    assert_eq!(s1.via, Via::NativeSigned);
    assert_eq!(signed_calls.lock().unwrap().len(), 1);

    // Next track goes straight to signed without hitting anonymous /youtubei/v1/player.
    let before = log.lock().unwrap().len();
    let s2 = r.resolve(&TrackId("aaaaaaaaaaa".into())).await.unwrap();
    assert_eq!(s2.via, Via::NativeSigned);
    assert_eq!(log.lock().unwrap().len(), before, "no anonymous requests");
    assert_eq!(signed_calls.lock().unwrap().len(), 2);

    // Route changes (off VPN): bot_checked is cleared and anonymous native works again.
    bot_mode.store(false, Ordering::SeqCst);
    r.route_changed();
    let s3 = r.resolve(&TrackId(VIDEO.into())).await.unwrap();
    // visionOS can't take the recorded answer's challenges: the TV client's next.
    assert_eq!(s3.via, Via::NativeTv);
    assert_eq!(signed_calls.lock().unwrap().len(), 2, "no signed call");
}

/// What a check did goes with its verdict: a first-byte read that plays says nothing of the
/// client's health, even if the client went on probation while it ran; a far read that was
/// refused counts, even if the probation ended meanwhile.
#[test]
fn a_checks_verdict_counts_by_the_read_it_made() {
    let home = test_home("health-reach");
    let r = without_native(home.join("sidecars"));
    let live = Live {
        r: &r,
        session: None,
        signed: None,
        quality: Quality::High,
        aside: false,
    };
    let id = TrackId("h46YpWrg55Q".into());
    let tv = "https://r1.example/videoplayback?c=TVHTML5&id=1";
    // The probe was a first-byte read; a refusal partway came in before its verdict.
    r.refused(&id, tv, 262_144);
    let first = Probed {
        check: Check::Plays,
        reach: Reach::First,
    };
    live.checked(tv, first);
    assert!(
        r.clients.on_probation("TVHTML5"),
        "a first byte ends nothing"
    );

    let visionos = "https://r1.example/videoplayback?c=VISIONOS&id=2";
    let far = Probed {
        check: Check::Refused,
        reach: Reach::Far,
    };
    live.checked(visionos, far);
    live.checked(visionos, far);
    assert!(
        !r.usable(visionos),
        "far reads refused count, probation or not"
    );
}

/// The contract with the controller: a URL refused past its first byte puts its client on
/// probation (usable, the epoch up, as its visitor goes), a second turns it off (not usable,
/// the epoch up again); at the first byte, visionOS's second refusal turns it off, while an
/// embedded one only puts the embedded URLs in doubt (`Chain::refused`).
#[test]
fn refusals_turn_a_client_off_for_usable_and_the_epoch() {
    let home = test_home("health-contract");
    let r = without_native(home.join("sidecars"));
    let id = TrackId("h46YpWrg55Q".into());
    let tv = "https://r1.example/videoplayback?c=TVHTML5&id=1";
    let visionos = "https://r1.example/videoplayback?c=VISIONOS&id=2";
    let embedded = "https://r1.example/videoplayback?c=WEB_EMBEDDED_PLAYER&id=3";
    r.refused(&id, tv, 262_144);
    assert_eq!(r.health_epoch(), 1);
    assert!(r.usable(tv), "on probation");
    r.refused(&id, tv, 1_048_576);
    assert_eq!(r.health_epoch(), 2);
    assert!(!r.usable(tv) && r.usable(visionos));
    r.refused(&id, embedded, 0);
    assert_eq!(
        r.health_epoch(),
        2,
        "an embedded URL at its first byte: doubt only"
    );
    r.refused(&id, visionos, 0);
    assert!(r.usable(visionos), "one refusal");
    r.refused(&id, visionos, 0);
    assert!(!r.usable(visionos));
    assert_eq!(r.health_epoch(), 3);
    r.route_changed();
    assert!(r.usable(tv) && r.usable(visionos));
}

/// The signed-in account's URLs (`WEB_REMIX`, the only route for its songs) are left out of
/// the clients' health: refused, they turn nothing off and stay usable.
#[test]
fn a_refused_signed_in_url_turns_nothing_off() {
    let home = test_home("health-signed");
    let r = without_native(home.join("sidecars"));
    let id = TrackId("h46YpWrg55Q".into());
    let signed = "https://r1.example/videoplayback?c=WEB_REMIX&id=1";
    for at_byte in [262_144, 1_048_576, 0, 0, 0] {
        r.refused(&id, signed, at_byte);
    }
    assert!(r.usable(signed));
    assert_eq!(r.health_epoch(), 0);
}

/// A URL from a visitor dropped already, refused past its first byte too (the song playing
/// while the next one's preload was refused), says nothing new: its client stays on
/// probation, not off, until a fresh visitor's URL is refused.
#[test]
fn a_refusal_from_a_visitor_dropped_already_counts_once() {
    let home = test_home("health-dropped");
    let native = NativeResolver::with_dirs(home.join("resolver"), "http://127.0.0.1:1").unwrap();
    let r = YtDlpResolver::with_native(
        Sidecars {
            dir: home.join("sidecars"),
        },
        Some(native),
    );
    let id = TrackId("h46YpWrg55Q".into());
    let preload = "https://r1.example/videoplayback?c=VISIONOS&id=1";
    let playing = "https://r1.example/videoplayback?c=VISIONOS&id=2";
    let fresh = "https://r1.example/videoplayback?c=VISIONOS&id=3";
    r.clients.issued(preload, 1);
    r.clients.issued(playing, 1);
    r.clients.issued(fresh, 2);
    r.refused(&id, preload, 262_144);
    let epoch = r.health_epoch();
    r.refused(&id, playing, 262_144);
    assert!(r.usable(fresh), "on probation, not off");
    assert_eq!(r.health_epoch(), epoch, "nothing new");
    r.refused(&id, fresh, 262_144);
    assert!(!r.usable(fresh), "a fresh visitor's refusal turns it off");

    let ios = "https://r1.example/videoplayback?c=IOS_PRODUCER&id=4";
    r.clients.issued(ios, 3);
    r.refused(&id, ios, 0);
    assert!(!r.usable(ios), "a first-byte refusal drops the iOS visitor");
    assert!(r.clients.on_probation("IOS_PRODUCER"));
}

#[test]
fn a_file_the_system_cant_run_is_not_a_program() {
    let code = if cfg!(windows) { 193 } else { 8 };
    assert!(super::not_a_program(&std::io::Error::from_raw_os_error(
        code
    )));
    assert!(!super::not_a_program(&std::io::Error::from(
        std::io::ErrorKind::PermissionDenied
    )));
}
