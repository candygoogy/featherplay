//! The HTTP requests behind a stream: `Range` requests with retries, and the stream's
//! first request, which waits out a short ad gate.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use featherplay_core::failure::{FailKind, Failure};
use reqwest::StatusCode;
use reqwest::header::{CONTENT_RANGE, RANGE};

pub(crate) const CHUNK: u64 = 1 << 20;
/// Delays before the retries of one chunk. Client errors (403, 404, 410) are not retried:
/// they mean the URL expired or the track is gone, and the caller has to re-resolve.
pub(crate) const RETRY_DELAYS: [Duration; 3] = [
    Duration::from_millis(250),
    Duration::from_secs(1),
    Duration::from_secs(2),
];

/// A connection to a stream server opens in well under a second; after 5 s it isn't
/// coming, and the request is tried again (`RETRY_DELAYS`).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// The longest wait for the next bytes of a response. A stream comes at hundreds of times
/// realtime, so 15 s of silence is a dead connection (Wi-Fi switch, sleep, captive
/// portal), not a slow one.
pub(crate) const READ_TIMEOUT: Duration = Duration::from_secs(15);

/// The client for streams. No total timeout, as a whole song may take minutes on a slow
/// link: a request fails when no byte comes for `read_timeout`, and the download goes on
/// from the byte it reached (`download.rs`).
pub(crate) fn stream_client(read_timeout: Duration) -> reqwest::Result<reqwest::Client> {
    featherplay_proxy::client()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(read_timeout)
        .pool_max_idle_per_host(4)
        .build()
}

/// The path the stream servers answer with an empty 204: one round trip, and the
/// connection stays open (checked 2026-11-09).
const NO_CONTENT: &str = "/generate_204";
/// A connection ahead that isn't open and answered by then is given up, so it can't hold
/// up the next click's (`connect` runs one at a time).
const CONNECT_AHEAD_TIMEOUT: Duration = Duration::from_secs(3);

/// Opens a connection to the server of `url` and leaves it in `client`'s pool, where the
/// next request to that server finds it. The client opens a connection only for a request,
/// so this sends the smallest there is. With a connection to the server waiting in the
/// pool already, the request goes over that one and none is opened.
pub(crate) async fn connect(client: &reqwest::Client, url: &str) -> Result<(), String> {
    let mut server = reqwest::Url::parse(url).map_err(|e| e.to_string())?;
    server.set_path(NO_CONTENT);
    server.set_query(None);
    let failed = |e: reqwest::Error| e.without_url().to_string();
    let answer = client
        .get(server)
        .timeout(CONNECT_AHEAD_TIMEOUT)
        .send()
        .await
        .map_err(failed)?;
    // Read to its end (a 204 has no body), a response gives its connection back.
    answer.bytes().await.map_err(failed)?;
    Ok(())
}

/// The first failure that ended the download, shared with the reader so the engine can
/// report it instead of a generic I/O error.
pub(crate) type ErrorSlot = Arc<Mutex<Option<Failure>>>;

/// The first chunk of `url` and the stream's total length (`fallback` when the server
/// doesn't say).
pub(crate) async fn open(
    client: &reqwest::Client,
    url: &str,
    fallback: Option<u64>,
) -> Result<(reqwest::Response, u64), Failure> {
    let first = first_range(client, url).await?;
    let len = match first.status() {
        StatusCode::PARTIAL_CONTENT => partial_range(&first, 0).ok_or_else(|| bad_range(0))?.total,
        _ => first.content_length(),
    }
    .or(fallback)
    .ok_or_else(|| Failure::other("stream has no known length"))?;
    Ok((first, len))
}

/// Delays before re-trying a 403 on a stream's first request. A URL from a TV client is
/// refused until its `available_at`, and that time is only known to the second, so a
/// request just at it can come too early.
const GATE_RETRIES: [Duration; 3] = [
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_millis(1000),
];

/// The `c=` of the embedded player's and the visionOS app's URLs: a 403 there is final.
/// The resolver hands one over at once, or, when it had an ad gate, once a check found it
/// open (a visionOS one with a gate isn't handed over at all).
const UNGATED_CLIENTS: [&str; 2] = ["c=WEB_EMBEDDED_PLAYER", "c=VISIONOS"];

/// The first chunk of a stream. A 403 is tried again a few times (see `GATE_RETRIES`)
/// before it counts as an expired URL, except on a URL without an ad gate.
async fn first_range(client: &reqwest::Client, url: &str) -> Result<reqwest::Response, Failure> {
    let gated = !url.split_once('?').is_some_and(|(_, q)| {
        q.split('&')
            .any(|p| UNGATED_CLIENTS.contains(&p) || matches!(p, "itag=774" | "itag=141"))
    });
    let retries: &[Duration] = if gated { &GATE_RETRIES } else { &[] };
    let mut tries = retries.iter();
    loop {
        match get_range(client, url, 0, CHUNK).await {
            Err(e) if refused_at(&e.detail).is_some() => match tries.next() {
                Some(d) => tokio::time::sleep(*d).await,
                None => return Err(e),
            },
            other => return other,
        }
    }
}

/// One `Range: bytes=start-(end-1)` request, with retries for transport and server errors.
pub(crate) async fn get_range(
    client: &reqwest::Client,
    url: &str,
    start: u64,
    end: u64,
) -> Result<reqwest::Response, Failure> {
    let mut attempt = 0;
    loop {
        let res = client
            .get(url)
            .header(RANGE, format!("bytes={start}-{}", end - 1))
            .send()
            .await;
        let err = match res {
            Ok(r) if r.status().is_success() => return Ok(r),
            Ok(r) if r.status().is_client_error() => return Err(status_error(r.status(), start)),
            Ok(r) => status_error(r.status(), start),
            // Without the URL, which holds the user's address and goes to the log with this.
            Err(e) => Failure::network(format!(
                "request at byte {start} failed: {}",
                e.without_url()
            )),
        };
        let Some(delay) = RETRY_DELAYS.get(attempt) else {
            return Err(err);
        };
        tokio::time::sleep(*delay).await;
        attempt += 1;
    }
}

/// What `get_range` says of a request from byte `start` the server answered with `status`.
pub(crate) fn status_error(status: StatusCode, start: u64) -> Failure {
    let kind = match status {
        StatusCode::TOO_MANY_REQUESTS => FailKind::RateLimited,
        StatusCode::REQUEST_TIMEOUT => FailKind::Network,
        StatusCode::PROXY_AUTHENTICATION_REQUIRED => FailKind::ProxyLogin,
        _ if status.is_server_error() => FailKind::StreamServer,
        _ => FailKind::Other,
    };
    Failure {
        kind,
        detail: format!("HTTP {} at byte {start}", status.as_u16()),
    }
}

/// The byte a request the stream's server refused (HTTP 403) started at, read back from
/// the error `get_range` gave (`status_error`), also within a longer message; `None` for
/// any other failure. At 0 it's the stream's first request; later, a URL the server serves
/// only so far (2026-12-14: visionOS URLs refused from byte 262144, the request after the
/// first 256 KB).
pub(crate) fn refused_at(error: &str) -> Option<u64> {
    let (_, rest) = error.split_once("HTTP 403 at byte ")?;
    let digits = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..digits].parse().ok()
}

/// A single byte range starting where requested. The end is exclusive.
pub(crate) struct PartialRange {
    pub end: u64,
    pub total: Option<u64>,
}

pub(crate) fn partial_range(r: &reqwest::Response, start: u64) -> Option<PartialRange> {
    let header = r.headers().get(CONTENT_RANGE)?.to_str().ok()?;
    parse_range(header, start, r.content_length())
}

/// Never append a different piece of the file at the requested offset.
/// A short body still goes through the normal interrupted-download retries.
fn parse_range(header: &str, start: u64, size: Option<u64>) -> Option<PartialRange> {
    let (unit, range) = header.split_once(' ')?;
    let (bytes, total) = range.trim().split_once('/')?;
    let (first, last) = bytes.split_once('-')?;
    if !unit.eq_ignore_ascii_case("bytes") || first.parse::<u64>().ok()? != start {
        return None;
    }
    let end = last.parse::<u64>().ok()?.checked_add(1)?;
    let total = if total == "*" {
        None
    } else {
        Some(total.parse::<u64>().ok()?)
    };
    if end <= start || size.is_some_and(|n| n > end - start) || total.is_some_and(|n| end > n) {
        return None;
    }
    Some(PartialRange { end, total })
}

/// Where the next response must end at the latest, even with chunked transfer.
/// A full reply to a later request must name the same file length.
pub(crate) fn response_end(r: &reqwest::Response, start: u64, len: u64) -> Result<u64, Failure> {
    match r.status() {
        StatusCode::OK if r.content_length().map_or(start == 0, |n| n == len) => Ok(len),
        StatusCode::PARTIAL_CONTENT => partial_range(r, start)
            .filter(|range| range.end <= len && range.total.is_none_or(|n| n == len))
            .map(|range| range.end)
            .ok_or_else(|| bad_range(start)),
        _ => Err(bad_range(start)),
    }
}

pub(crate) fn bad_range(start: u64) -> Failure {
    Failure {
        kind: FailKind::StreamServer,
        detail: format!("inconsistent stream response at byte {start}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_partial_reply_must_match_the_position_and_fit_the_file() {
        let range = parse_range("bytes 4-11/12", 4, Some(8)).unwrap();
        assert_eq!((range.end, range.total), (12, Some(12)));
        assert!(parse_range("bytes 0-7/12", 4, Some(8)).is_none());
        assert!(parse_range("bytes 4-5/12", 4, Some(8)).is_none());
        assert!(parse_range("bytes 4-12/12", 4, None).is_none());
        assert!(parse_range("bytes 4-3/12", 4, None).is_none());
        assert!(parse_range("bytes 4-18446744073709551615/*", 4, None).is_none());
        assert!(parse_range("bytes 4-11/*", 4, None).is_some());
    }

    /// A stream that can't be reached says so without its link.
    #[tokio::test]
    async fn a_failed_request_keeps_the_link_out_of_its_error() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "http://{}/videoplayback?ip=203.0.113.7",
            l.local_addr().unwrap()
        );
        drop(l);
        let error = get_range(&reqwest::Client::new(), &url, 5, 9)
            .await
            .unwrap_err();
        assert_eq!(error.kind, FailKind::Network);
        assert!(
            error.detail.starts_with("request at byte 5 failed: "),
            "{error}"
        );
        assert!(!error.detail.contains("videoplayback"), "{error}");
    }

    #[test]
    fn a_proxy_login_problem_asks_for_a_settings_change() {
        let e = status_error(StatusCode::PROXY_AUTHENTICATION_REQUIRED, 0);
        let cause = e.kind.immediate_stop().expect("stay on this song");
        let text = featherplay_core::failure::notice(cause, false).text();
        assert!(text.contains("proxy") && text.contains("Play"), "{text}");
    }

    /// A refusal's byte is read back from the error `get_range` gives for it; no other
    /// failure reads as one.
    #[test]
    fn a_refusal_is_read_back_with_its_byte() {
        for start in [0, 262_144, u64::MAX] {
            let e = status_error(StatusCode::FORBIDDEN, start);
            assert_eq!(refused_at(&e.detail), Some(start), "{e}");
        }
        for other in [
            status_error(StatusCode::NOT_FOUND, 262_144).detail,
            status_error(StatusCode::SERVICE_UNAVAILABLE, 0).detail,
            "request at byte 0 failed: timed out".to_string(),
            "HTTP 403 at byte ".to_string(),
        ] {
            assert_eq!(refused_at(&other), None, "{other}");
        }
        let wrapped = "stream read failed: HTTP 403 at byte 5 (gone)";
        assert_eq!(refused_at(wrapped), Some(5));
    }
}
