//! The play probe (`.github/workflows/play-probe.yml`, manual only): which resolver step
//! gets a playable stream from this machine, without sign-in. For each song it tries every
//! step on its own (`YtDlpResolver::probe`: the native request, yt-dlp as the app runs it,
//! yt-dlp's defaults, and single yt-dlp clients), then reads the URL the way the app does:
//! `0-262143` (head), `262144-1310719` (next 1 MiB), and a small read near the end of the
//! file, pausing between reads so midstream and aged-URL refusals show up.
//! A measurement, so it never fails on a step that's blocked or broken. Run with:
//! `FEATHERPLAY_HOME=<dir> cargo test -p featherplay-controller --test it -- play_probe:: --ignored --nocapture`
//! One line per (song, step) on stdout; the markdown table is appended to
//! `$GITHUB_STEP_SUMMARY` and to `$PLAY_PROBE_OUT`, when they're set.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use featherplay_core::model::TrackId;
use featherplay_streams::{Probe, ResolvedStream, Sidecars, YtDlpResolver};

/// Public Creative Commons songs, all Kevin MacLeod uploads on his own channel
/// ("Kevin MacLeod [Official] - … - incompetech.com"). He offers all his music under CC BY
/// 4.0 (incompetech.com's FAQ), and the channel says its uploads are CC BY 4.0.
/// `Yy-NyPTRYU8`'s YouTube licence field read "Creative Commons Attribution license (reuse
/// allowed)" on 2026-10-25.
const SONGS: &[(&str, &str)] = &[
    ("Yy-NyPTRYU8", "Exit the Premises"),
    ("9WQBzXr4gFc", "Fresh Air"),
    ("XgBPZ68L6TE", "Crypto"),
];

/// yt-dlp 2026.12.12's clients worth a try without sign-in (`INNERTUBE_CLIENTS` in its
/// `extractor/youtube/_base.py`). Its signed-out defaults are `tv_samsung, visionos`.
/// `tv_samsung`, `tv_downgraded` and `visionos` need no PO token upstream; `tv` is
/// DRM-only without cookies, and `web_safari`, `mweb`, `ios` and `android_vr` need a PO
/// token, so they can't give HTTPS audio ("Requested format is not available") but still
/// show whether their player request gets past the bot check.
const CLIENTS: &[&str] = &[
    "tv",
    "tv_samsung",
    "tv_downgraded",
    "visionos",
    "web_safari",
    "mweb",
    "ios",
    "android_vr",
];

/// The app's head prefetch (`crates/audio/src/head.rs`): `bytes=0-262143`.
const HEAD_BYTES: u64 = 256 << 10;
/// The app's continuation chunk (`crates/audio/src/http.rs`): `bytes=262144-1310719`.
const NEXT_BYTES: u64 = 1 << 20;
/// Small read near EOF to catch late-offset and aged-URL refusals.
const TAIL_BYTES: u64 = 64 << 10;
const FETCH_TIMEOUT: Duration = Duration::from_secs(30);
/// Between two steps, so the sweep isn't a burst.
const PAUSE: Duration = Duration::from_secs(2);
/// Pause between consecutive reads on one URL (`next` at ~20 s, `tail` at ~40 s). Two
/// pauses per working URL keep the 3-song sweep under ~15 min (~3.5 min of resolves plus
/// ~10 min of pauses across ~15 working URLs); a fourth longer-aged read would exceed that.
const READ_PAUSE: Duration = Duration::from_secs(20);
/// The TV clients' URLs answer 403 until `available_at` (a pre-roll ad, ~6 s).
const MAX_GATE_WAIT: Duration = Duration::from_secs(20);
const DETAIL_CHARS: usize = 160;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    /// A stream URL whose head, next 1 MiB and tail reads all returned 206 with the full length.
    Works,
    /// YouTube refused this machine: the bot check, a sign-in to confirm, HTTP 429.
    Blocked,
    /// Anything else.
    Broken,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Outcome::Works => "works",
            Outcome::Blocked => "blocked",
            Outcome::Broken => "broken",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RangeRead {
    name: &'static str,
    start: u64,
    end: u64,
}

impl RangeRead {
    fn len(self) -> u64 {
        self.end - self.start + 1
    }
}

#[derive(Debug, PartialEq, Eq)]
struct FetchSummary {
    reads: usize,
    bytes: usize,
    total: u64,
}

#[derive(Debug, PartialEq, Eq)]
struct ReadFailure {
    read: &'static str,
    offset: u64,
    reason: String,
}

impl ReadFailure {
    fn describe(&self) -> String {
        format!("{} at byte {}: {}", self.read, self.offset, self.reason)
    }
}

struct Row {
    song: &'static str,
    step: String,
    outcome: Outcome,
    resolve_ms: u128,
    total_ms: u128,
    detail: String,
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: one sweep of resolves and multi-range fetches, per song and step"]
async fn play_probe_sweeps_every_step() {
    let home = PathBuf::from(std::env::var("FEATHERPLAY_HOME").expect("set FEATHERPLAY_HOME"));
    let sidecars = || Sidecars {
        dir: home.join("sidecars"),
    };
    sidecars()
        .ensure(|_, _, _| {})
        .await
        .expect("download the sidecars");
    let (ytdlp, deno) = sidecars().versions().await;
    println!(
        "yt-dlp {}, deno {}",
        ytdlp.as_deref().unwrap_or("?"),
        deno.as_deref().unwrap_or("?")
    );

    let client_args: Vec<(String, String)> = CLIENTS
        .iter()
        .map(|c| (format!("yt-dlp {c}"), format!("youtube:player_client={c}")))
        .collect();
    let mut steps: Vec<(String, Probe<'_>)> = vec![
        ("native".into(), Probe::Native),
        ("yt-dlp embedded (app)".into(), Probe::Embedded),
        ("yt-dlp default".into(), Probe::Default),
    ];
    steps.extend(
        client_args
            .iter()
            .map(|(name, args)| (name.clone(), Probe::Args(args))),
    );

    let http = reqwest::Client::new();
    let mut rows = Vec::new();
    for &(song, _) in SONGS {
        for (name, step) in &steps {
            if !rows.is_empty() {
                tokio::time::sleep(PAUSE).await;
            }
            // A fresh resolver each time: no step inherits another's health or state.
            let resolver = YtDlpResolver::new(sidecars());
            let row = probe_one(&resolver, &http, song, name, *step).await;
            println!(
                "PROBE {} | {} | {} | resolve {} ms | total {} ms | {}",
                row.song,
                row.step,
                row.outcome.as_str(),
                row.resolve_ms,
                row.total_ms,
                row.detail
            );
            rows.push(row);
        }
    }

    let table = markdown(&rows, ytdlp.as_deref(), deno.as_deref());
    println!("\n{table}");
    for var in ["GITHUB_STEP_SUMMARY", "PLAY_PROBE_OUT"] {
        if let Ok(path) = std::env::var(var) {
            append(&path, &table).unwrap_or_else(|e| panic!("write {var}: {e}"));
        }
    }
}

fn append(path: &str, text: &str) -> std::io::Result<()> {
    use std::io::Write as _;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(text.as_bytes())
}

async fn probe_one(
    resolver: &YtDlpResolver,
    http: &reqwest::Client,
    song: &'static str,
    step_name: &str,
    step: Probe<'_>,
) -> Row {
    let t = Instant::now();
    let resolved = resolver.probe(&TrackId(song.into()), step).await;
    let resolve_ms = t.elapsed().as_millis();
    let (outcome, detail) = match resolved {
        Err(e) => (classify(&e), one_line(&e)),
        Ok(s) => {
            let client = url_param(&s.url, "c").unwrap_or("?");
            match fetch_stream(http, &s, READ_PAUSE).await {
                Ok(done) => (
                    Outcome::Works,
                    format!(
                        "itag {}, c={}, {} reads ({} bytes of {})",
                        s.itag, client, done.reads, done.bytes, done.total
                    ),
                ),
                Err(fail) => {
                    let desc = fail.describe();
                    (
                        classify(&desc),
                        one_line(&format!(
                            "itag {}, c={}, {}",
                            s.itag,
                            client,
                            one_line(&desc)
                        )),
                    )
                }
            }
        }
    };
    Row {
        song,
        step: step_name.to_string(),
        outcome,
        resolve_ms,
        total_ms: t.elapsed().as_millis(),
        detail,
    }
}

/// The first range (`0-262143`, clamped to `content_length` when known).
fn head_range(content_length: Option<u64>) -> Result<RangeRead, ReadFailure> {
    let want = match content_length {
        Some(0) => {
            return Err(ReadFailure {
                read: "head",
                offset: 0,
                reason: "the stream is empty".into(),
            });
        }
        Some(len) => len.min(HEAD_BYTES),
        None => HEAD_BYTES,
    };
    Ok(RangeRead {
        name: "head",
        start: 0,
        end: want - 1,
    })
}

/// The ranges after `head` for a stream of `total` bytes: `next` (`262144-1310719`, clamped
/// to `total - 1`) and `tail` (the last `TAIL_BYTES` after `next`, without overlapping).
fn later_ranges(total: u64) -> Vec<RangeRead> {
    let mut out = Vec::new();
    if total <= HEAD_BYTES {
        return out;
    }
    let next_end = (HEAD_BYTES + NEXT_BYTES).min(total) - 1;
    out.push(RangeRead {
        name: "next",
        start: HEAD_BYTES,
        end: next_end,
    });
    let after_next = HEAD_BYTES + NEXT_BYTES;
    if total > after_next {
        let tail_start = total.saturating_sub(TAIL_BYTES).max(after_next);
        out.push(RangeRead {
            name: "tail",
            start: tail_start,
            end: total - 1,
        });
    }
    out
}

/// Total stream length from a `206 Partial Content` `Content-Range` header
/// (`bytes <start>-<end>/<total>`).
fn total_from_content_range(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    let value = headers.get(reqwest::header::CONTENT_RANGE)?.to_str().ok()?;
    let (_, total) = value.trim().strip_prefix("bytes ")?.split_once('/')?;
    total.trim().parse().ok()
}

/// Fetches one byte range, requiring HTTP 206 and the full expected length. When
/// `allow_short_eof` is set (head read with unknown `content_length`), a shorter file
/// declared in `Content-Range` is accepted as the full length.
async fn fetch_one(
    http: &reqwest::Client,
    url: &str,
    read: RangeRead,
    allow_short_eof: bool,
) -> Result<(usize, Option<u64>), ReadFailure> {
    let fail = |reason: String| ReadFailure {
        read: read.name,
        offset: read.start,
        reason,
    };
    let resp = http
        .get(url)
        .header("Range", format!("bytes={}-{}", read.start, read.end))
        .timeout(FETCH_TIMEOUT)
        .send()
        .await
        .map_err(|e| fail(format!("fetch: {e}")))?;
    let status = resp.status();
    if status.as_u16() != 206 {
        return Err(fail(format!("fetch answered HTTP {status}")));
    }
    let total = total_from_content_range(resp.headers());
    let body = resp
        .bytes()
        .await
        .map_err(|e| fail(format!("fetch body: {e}")))?;
    let expected = if allow_short_eof {
        total.map_or(read.len(), |t| t.min(read.len()))
    } else {
        read.len()
    };
    if expected == 0 {
        return Err(fail("the stream is empty".into()));
    }
    if body.len() as u64 != expected {
        return Err(fail(format!(
            "fetch gave {} of {expected} bytes",
            body.len()
        )));
    }
    Ok((body.len(), total))
}

/// Reads the stream the way the app does (`head`, `next`, `tail`), after its ad gate if it
/// has one, sleeping `read_pause` between reads. Every read must return HTTP 206 with the
/// full expected length.
async fn fetch_stream(
    http: &reqwest::Client,
    s: &ResolvedStream,
    read_pause: Duration,
) -> Result<FetchSummary, ReadFailure> {
    if let Some(at) = s.available_at
        && let Ok(left) = at.duration_since(SystemTime::now())
    {
        tokio::time::sleep((left + Duration::from_millis(200)).min(MAX_GATE_WAIT)).await;
    }
    let head = head_range(s.content_length)?;
    let (head_len, header_total) =
        fetch_one(http, &s.url, head, s.content_length.is_none()).await?;
    let total = header_total
        .or(s.content_length)
        .ok_or_else(|| ReadFailure {
            read: "head",
            offset: 0,
            reason: "stream length unknown".into(),
        })?;
    let mut reads = 1;
    let mut bytes = head_len;
    for range in later_ranges(total) {
        if !read_pause.is_zero() {
            tokio::time::sleep(read_pause).await;
        }
        let (n, _) = fetch_one(http, &s.url, range, false).await?;
        reads += 1;
        bytes += n;
    }
    Ok(FetchSummary {
        reads,
        bytes,
        total,
    })
}

/// YouTube's challenge for suspected bots, as yt-dlp reports it.
fn is_bot_check(error: &str) -> bool {
    error.contains("confirm you") && error.contains("not a bot")
}

/// `blocked` when YouTube refused this machine, as yt-dlp words it ("Sign in to confirm
/// you're not a bot"), as the native request gets it (a `LOGIN_REQUIRED` answer with the
/// same reason, or an HTTP 429 to its GETs), or as Google's "unusual traffic" page says it.
fn classify(error: &str) -> Outcome {
    let low = error.to_ascii_lowercase();
    let blocked = is_bot_check(error)
        || low.contains("not a robot")
        || low.contains("too many requests")
        || low.contains("http error 429")
        || low.contains("answered 429")
        || low.contains("http 429")
        || low.contains("unusual traffic");
    if blocked {
        Outcome::Blocked
    } else {
        Outcome::Broken
    }
}

/// The line that says why: yt-dlp's last `ERROR:` line, else the last line, cut to
/// `DETAIL_CHARS` and safe in a table cell.
fn one_line(error: &str) -> String {
    let lines = || error.lines().map(str::trim).filter(|l| !l.is_empty());
    let line = lines()
        .rfind(|l| l.contains("ERROR:"))
        .or_else(|| lines().next_back())
        .unwrap_or("");
    let line = line.split_once("ERROR: ").map_or(line, |(_, rest)| rest);
    let mut out: String = line.chars().take(DETAIL_CHARS).collect();
    if line.chars().count() > DETAIL_CHARS {
        out.push('…');
    }
    out.replace('|', "/")
}

fn url_param<'a>(url: &'a str, key: &str) -> Option<&'a str> {
    let query = url.split_once('?')?.1;
    query
        .split('&')
        .find_map(|kv| kv.strip_prefix(key)?.strip_prefix('='))
}

fn markdown(rows: &[Row], ytdlp: Option<&str>, deno: Option<&str>) -> String {
    let mut t = format!(
        "### Play probe\n\nyt-dlp {}, deno {}. `works`: a stream URL whose head (`0-262143`), \
         next 1 MiB (`262144-1310719`) and tail reads all returned 206 with the full length \
         ({} s pause between reads); `blocked`: bot check, sign-in to confirm or HTTP 429; \
         `broken`: anything else (with the failing read and byte offset).\n\n\
         | song | step | outcome | resolve ms | total ms | detail |\n|---|---|---|---:|---:|---|\n",
        ytdlp.unwrap_or("?"),
        deno.unwrap_or("?"),
        READ_PAUSE.as_secs()
    );
    for r in rows {
        let _ = writeln!(
            t,
            "| {} | {} | {} | {} | {} | {} |",
            r.song,
            r.step,
            r.outcome.as_str(),
            r.resolve_ms,
            r.total_ms,
            r.detail
        );
    }
    t.push('\n');
    t
}

#[test]
fn refusals_of_this_machine_are_told_apart_from_breakages() {
    let cases = [
        (
            "yt-dlp exited with code 1: WARNING: [youtube] x\nERROR: [youtube] Yy-NyPTRYU8: Sign in to confirm you\u{2019}re not a bot. Use --cookies-from-browser or --cookies for the authentication.",
            Outcome::Blocked,
        ),
        (
            "not with the embedded client: LOGIN_REQUIRED: Sign in to confirm you're not a bot",
            Outcome::Blocked,
        ),
        (
            "native resolve failed: GET answered 429 Too Many Requests",
            Outcome::Blocked,
        ),
        (
            "yt-dlp exited with code 1: ERROR: [youtube] x: Unable to download API page: HTTP Error 429: Too Many Requests",
            Outcome::Blocked,
        ),
        (
            "yt-dlp exited with code 1: ERROR: [youtube] Yy-NyPTRYU8: Requested format is not available",
            Outcome::Broken,
        ),
        ("fetch answered HTTP 403 Forbidden", Outcome::Broken),
        (
            "next at byte 262144: fetch answered HTTP 403 Forbidden",
            Outcome::Broken,
        ),
        (
            "tail at byte 3596852: fetch answered HTTP 429 Too Many Requests",
            Outcome::Blocked,
        ),
    ];
    for (error, want) in cases {
        assert_eq!(classify(error), want, "{error}");
    }
}

#[test]
fn the_detail_is_the_error_line_on_one_line() {
    assert_eq!(
        one_line(
            "yt-dlp exited with code 1: WARNING: a | b\nERROR: [youtube] x: Requested format is not available\nWARNING: later"
        ),
        "[youtube] x: Requested format is not available"
    );
    assert_eq!(
        one_line("native resolve failed: player API answered 500"),
        "native resolve failed: player API answered 500"
    );
}

#[test]
fn planned_ranges_cover_head_next_and_tail_without_overlap() {
    assert_eq!(
        head_range(Some(3_662_388)),
        Ok(RangeRead {
            name: "head",
            start: 0,
            end: 262_143,
        })
    );
    assert_eq!(
        head_range(Some(100_000)),
        Ok(RangeRead {
            name: "head",
            start: 0,
            end: 99_999,
        })
    );
    assert!(head_range(Some(0)).is_err());

    assert_eq!(later_ranges(262_144), Vec::new());
    assert_eq!(
        later_ranges(500_000),
        vec![RangeRead {
            name: "next",
            start: 262_144,
            end: 499_999,
        }]
    );
    assert_eq!(
        later_ranges(1_330_000),
        vec![
            RangeRead {
                name: "next",
                start: 262_144,
                end: 1_310_719,
            },
            RangeRead {
                name: "tail",
                start: 1_310_720,
                end: 1_329_999,
            },
        ]
    );
    assert_eq!(
        later_ranges(3_662_388),
        vec![
            RangeRead {
                name: "next",
                start: 262_144,
                end: 1_310_719,
            },
            RangeRead {
                name: "tail",
                start: 3_596_852,
                end: 3_662_387,
            },
        ]
    );
}

#[tokio::test]
async fn fetch_stream_catches_midstream_refusals_and_reports_offset() {
    use std::io::{Read, Write};

    fn serve_ranges(total: u64, refuse_at: Option<u64>, status_line: &'static str) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(3) {
                let mut s = stream.unwrap();
                let mut req = Vec::new();
                let mut byte = [0u8; 1];
                while !req.ends_with(b"\r\n\r\n") && s.read(&mut byte).unwrap_or(0) == 1 {
                    req.push(byte[0]);
                }
                let text = String::from_utf8_lossy(&req);
                let range = text
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case("range")
                            .then(|| v.trim().strip_prefix("bytes="))?
                    })
                    .expect("Range header");
                let (a, b) = range.split_once('-').unwrap();
                let start: u64 = a.parse().unwrap();
                let end: u64 = b.parse().unwrap();
                if refuse_at == Some(start) {
                    let resp = format!(
                        "HTTP/1.1 {status_line}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = s.write_all(resp.as_bytes());
                    break;
                }
                let len = (end - start + 1) as usize;
                let header = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{total}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
                );
                let _ = s.write_all(header.as_bytes());
                let _ = s.write_all(&vec![0x55u8; len]);
            }
        });
        format!("http://{addr}/videoplayback?c=VISIONOS")
    }

    let make_stream = |url: String, content_length: Option<u64>| ResolvedStream {
        hls: None,
        url,
        mime: "audio/webm".into(),
        itag: 251,
        bitrate_kbps: 128,
        content_length,
        expires_at: SystemTime::now() + Duration::from_secs(3600),
        duration: None,
        available_at: None,
        video_title: None,
        first_tag: None,
        loudness_db: None,
        via: featherplay_streams::Via::NativeVisionOs,
    };

    let http = reqwest::Client::new();
    let total = 2_000_000;

    // Every read returns 206 with the full length -> Ok with 3 reads.
    let ok_url = serve_ranges(total, None, "200 OK");
    let summary = fetch_stream(&http, &make_stream(ok_url, None), Duration::ZERO)
        .await
        .expect("all three reads should succeed");
    assert_eq!(
        summary,
        FetchSummary {
            reads: 3,
            bytes: (HEAD_BYTES + NEXT_BYTES + TAIL_BYTES) as usize,
            total,
        }
    );

    // Head passes at byte 0, next fails with 403 at byte 262144 -> Broken with read and offset.
    let fail_next = serve_ranges(total, Some(HEAD_BYTES), "403 Forbidden");
    let err = fetch_stream(&http, &make_stream(fail_next, Some(total)), Duration::ZERO)
        .await
        .unwrap_err();
    assert_eq!(err.read, "next");
    assert_eq!(err.offset, 262_144);
    assert!(err.reason.contains("403"), "{}", err.reason);
    assert_eq!(classify(&err.describe()), Outcome::Broken);

    // Head and next pass, tail gets 429 -> Blocked with tail offset.
    let tail_offset = total - TAIL_BYTES;
    let fail_tail = serve_ranges(total, Some(tail_offset), "429 Too Many Requests");
    let err = fetch_stream(&http, &make_stream(fail_tail, Some(total)), Duration::ZERO)
        .await
        .unwrap_err();
    assert_eq!(err.read, "tail");
    assert_eq!(err.offset, tail_offset);
    assert_eq!(classify(&err.describe()), Outcome::Blocked);
}
