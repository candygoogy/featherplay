//! An HTTP stream downloaded into a temp file in 1 MiB `Range` requests, readable while it
//! downloads. A single plain GET is throttled to ~2x realtime; Range chunks run at
//! hundreds of times realtime.
//!
//! One task fetches the file front to back. A read blocks until its first byte is there
//! and returns only bytes that are, so it never sees a hole. When a read waits on a byte
//! the task won't reach soon (behind it, or more than `JUMP_AHEAD` in front of it), the
//! task drops its request and goes on from that byte: a seek into the undownloaded part
//! costs one request. Once the end is reached, the holes left behind are filled.

use std::io;
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use bytes::Bytes;
use featherplay_core::failure::Failure;
use featherplay_core::sync::{CondvarExt, LockExt};
use featherplay_platform::files::{read_exact_at, write_all_at};
use reqwest::StatusCode;
use tempfile::NamedTempFile;
use tokio::runtime::Handle;
use tokio::task::JoinHandle;

use crate::http::{
    CHUNK, ErrorSlot, READ_TIMEOUT, RETRY_DELAYS, bad_range, get_range, refused_at, response_end,
};

/// Told the byte a request the server refused (HTTP 403) started at, as the download stops
/// there: before a reader reaches the gap, which a voice not playing (preloaded, its ring
/// full) may never do.
pub(crate) type OnRefused = Box<dyn Fn(u64) + Send + Sync>;

/// A wanted byte further than this in front of the download is fetched by a new request
/// rather than waited for. A new request costs a connection (~0.3 s); the download covers
/// about 2 MB in that time.
const JUMP_AHEAD: u64 = 2 << 20;

/// Small HTTP chunks are coalesced up to this size before writing to the temp file on
/// Tokio's blocking pool, avoiding a blocking syscall per TLS record on the single-threaded
/// audio network runtime. Flushed earlier whenever a blocked reader waits on buffered bytes,
/// at the end of a Range response, on a seek jump, on error, or at EOF.
const WRITE_COALESCE: usize = 64 << 10;

/// One first retry's worth of audio at 128 kbit/s. A connection that breaks
/// after a trickle of bytes must not renew the retry budget indefinitely.
const RETRY_PROGRESS: u64 = 4 << 10;

/// How the download begins.
pub(crate) enum First {
    /// An already-sent response for the first chunk (it told the length).
    Response(reqwest::Response),
    /// The start of the file, from memory (`head.rs`).
    Head(Bytes),
    /// The start of the file so far, and the response it came on, which goes on from there
    /// (a head's request, taken over).
    Partial(Bytes, reqwest::Response),
}

#[derive(Default)]
struct State {
    /// Downloaded ranges, sorted, disjoint and not touching.
    have: Vec<Range<u64>>,
    /// The first byte a blocked read waits for.
    wanted: Option<u64>,
    failed: bool,
    cancelled: bool,
}

impl State {
    /// The end of the downloaded run that holds `pos`.
    fn run_end(&self, pos: u64) -> Option<u64> {
        let i = self.have.partition_point(|r| r.end <= pos);
        self.have.get(i).filter(|r| r.start <= pos).map(|r| r.end)
    }

    fn add(&mut self, r: Range<u64>) {
        if r.is_empty() {
            return;
        }
        // Merge with every range it overlaps or touches.
        let lo = self.have.partition_point(|h| h.end < r.start);
        let hi = self.have.partition_point(|h| h.start <= r.end);
        let start = self.have.get(lo).map_or(r.start, |h| h.start.min(r.start));
        let end = if hi > lo {
            self.have[hi - 1].end.max(r.end)
        } else {
            r.end
        };
        self.have.splice(lo..hi, std::iter::once(start..end));
    }

    /// Where the download goes on from `cursor`: the next missing byte at or after it,
    /// else the first missing byte of the file. `None` when it's all there.
    fn next_missing(&self, cursor: u64, len: u64) -> Option<u64> {
        let after = self.run_end(cursor).unwrap_or(cursor);
        if after < len {
            return Some(after);
        }
        let first = self.run_end(0).unwrap_or(0);
        (first < len).then_some(first)
    }

    /// The end of the hole that starts at `pos`.
    fn hole_end(&self, pos: u64, len: u64) -> u64 {
        let i = self.have.partition_point(|r| r.start <= pos);
        self.have.get(i).map_or(len, |r| r.start)
    }
}

struct Shared {
    /// Locked with `lock_or_recover`: every update is a flag, a `wanted` byte or one
    /// `State::add`, whose single `splice` leaves `have` sorted, so a poisoned lock still
    /// holds a state the reads and the task can trust.
    state: Mutex<State>,
    /// Woken when bytes arrive, the download fails or it's cancelled.
    arrived: Condvar,
    /// Wakes the task when a read starts waiting.
    wake: tokio::sync::Notify,
    len: u64,
    jump_ahead: AtomicU64,
}

impl Shared {
    /// Whether the task should leave its position `cursor` for the wanted byte.
    fn should_jump(&self, st: &State, cursor: u64) -> Option<u64> {
        let w = st.wanted?;
        let ahead = self.jump_ahead.load(Ordering::Relaxed);
        (st.run_end(w).is_none() && (w < cursor || w > cursor.saturating_add(ahead))).then_some(w)
    }
}

/// A stream being downloaded; see the module docs. Cancelled on drop.
pub(crate) struct Download {
    shared: Arc<Shared>,
    file: Arc<NamedTempFile>,
    task: JoinHandle<()>,
}

/// Stops a download from any thread, waking its blocked reads.
#[derive(Clone)]
pub(crate) struct Canceller {
    shared: Arc<Shared>,
    task: tokio::task::AbortHandle,
}

impl Canceller {
    pub fn cancel(&self) {
        self.shared.state.lock_or_recover().cancelled = true;
        self.shared.arrived.notify_all();
        self.task.abort();
    }
}

impl Download {
    /// Starts downloading `url` (`len` bytes) into a temp file in `tmp_dir`, beginning with
    /// `first`. Failures go to `error` and fail the reads; a refusal is also told to
    /// `on_refused` at once.
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one of the download's own inputs; a struct would only rename them"
    )]
    pub fn start(
        rt: &Handle,
        client: reqwest::Client,
        url: String,
        len: u64,
        first: First,
        tmp_dir: &Path,
        error: ErrorSlot,
        on_refused: Option<OnRefused>,
    ) -> io::Result<Download> {
        let file = Arc::new(
            tempfile::Builder::new()
                .prefix(crate::tmp::TEMP_PREFIX)
                .tempfile_in(tmp_dir)?,
        );
        let shared = Arc::new(Shared {
            state: Mutex::new(State::default()),
            arrived: Condvar::new(),
            wake: tokio::sync::Notify::new(),
            len,
            jump_ahead: AtomicU64::new(JUMP_AHEAD),
        });
        let task = crate::task::spawn_boxed(
            rt,
            run(
                shared.clone(),
                file.clone(),
                client,
                url,
                first,
                error,
                on_refused,
            ),
        );
        Ok(Download { shared, file, task })
    }

    pub fn canceller(&self) -> Canceller {
        Canceller {
            shared: self.shared.clone(),
            task: self.task.abort_handle(),
        }
    }

    #[cfg(test)]
    pub fn set_jump_ahead(&self, n: u64) {
        self.shared.jump_ahead.store(n, Ordering::Relaxed);
    }

    /// Reads at `pos`, blocking until the byte there has arrived. Returns only downloaded
    /// bytes, so possibly fewer than asked for; `Ok(0)` at the end.
    pub fn read_at(&self, pos: u64, buf: &mut [u8]) -> io::Result<usize> {
        let s = &*self.shared;
        if pos >= s.len || buf.is_empty() {
            return Ok(0);
        }
        let mut st = s.state.lock_or_recover();
        let end = loop {
            if st.cancelled {
                // Permanent. Interrupted makes read_exact retry a cancelled
                // MP4 header forever, keeping the decoder thread and file alive.
                return Err(io::Error::other("download cancelled"));
            }
            if let Some(end) = st.run_end(pos) {
                if st.wanted == Some(pos) {
                    st.wanted = None;
                }
                break end;
            }
            if st.failed {
                return Err(io::Error::other("download failed"));
            }
            if st.wanted != Some(pos) {
                st.wanted = Some(pos);
                s.wake.notify_one();
            }
            st = s.arrived.wait_or_recover(st);
        };
        drop(st);
        let n = buf.len().min((end - pos) as usize);
        read_exact_at(self.file.as_file(), &mut buf[..n], pos)?;
        Ok(n)
    }
}

impl Download {
    /// Another reader over the same bytes (`DownloadView`).
    pub fn view(&self) -> DownloadView {
        DownloadView {
            shared: self.shared.clone(),
            file: self.file.clone(),
        }
    }
}

/// Another reader over a download's bytes, for a second decoder (`tail`). It doesn't keep
/// the download going, and a read where bytes are missing fails instead of waiting.
#[derive(Clone)]
pub(crate) struct DownloadView {
    shared: Arc<Shared>,
    file: Arc<NamedTempFile>,
}

impl DownloadView {
    /// Every byte has arrived.
    pub fn is_complete(&self) -> bool {
        let s = &*self.shared;
        s.state
            .lock_or_recover()
            .run_end(0)
            .is_some_and(|end| end >= s.len)
    }

    pub fn read_at(&self, pos: u64, buf: &mut [u8]) -> io::Result<usize> {
        let s = &*self.shared;
        if pos >= s.len || buf.is_empty() {
            return Ok(0);
        }
        let end = s
            .state
            .lock_or_recover()
            .run_end(pos)
            .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "not downloaded yet"))?;
        let n = buf.len().min((end - pos) as usize);
        read_exact_at(self.file.as_file(), &mut buf[..n], pos)?;
        Ok(n)
    }
}

impl Drop for Download {
    fn drop(&mut self) {
        self.canceller().cancel();
    }
}

/// Writes `data` to `file` at `offset` on Tokio's blocking pool so the single-threaded audio
/// network runtime never blocks on temp-file I/O.
async fn write_bytes(file: &Arc<NamedTempFile>, data: Bytes, offset: u64) -> io::Result<()> {
    if data.is_empty() {
        return Ok(());
    }
    let file = Arc::clone(file);
    crate::task::on_disk(move || write_all_at(file.as_file(), &data, offset)).await
}

/// Writes `data` at `cursor`, then publishes the range in `have` and wakes waiting readers.
/// `have` advances only after `write_all_at` completes on the blocking pool.
async fn commit_bytes(
    shared: &Shared,
    file: &Arc<NamedTempFile>,
    data: Bytes,
    cursor: &mut u64,
) -> io::Result<()> {
    if data.is_empty() {
        return Ok(());
    }
    let offset = *cursor;
    let n = data.len() as u64;
    write_bytes(file, data, offset).await?;
    let next = offset + n;
    shared.state.lock_or_recover().add(offset..next);
    shared.arrived.notify_all();
    *cursor = next;
    Ok(())
}

/// Flushes `buf` to `file` at `cursor` on Tokio's blocking pool, publishes the range in `have`,
/// advances `cursor`, and wakes waiting readers. Reuses `buf`'s allocation across flushes.
async fn flush_buf(
    shared: &Shared,
    file: &Arc<NamedTempFile>,
    buf: &mut Vec<u8>,
    cursor: &mut u64,
) -> io::Result<()> {
    if buf.is_empty() {
        return Ok(());
    }
    let offset = *cursor;
    let n = buf.len() as u64;
    let data = std::mem::take(buf);
    let file = Arc::clone(file);
    let mut returned = crate::task::on_disk(move || {
        write_all_at(file.as_file(), &data, offset)?;
        Ok(data)
    })
    .await?;
    returned.clear();
    *buf = returned;
    let next = offset + n;
    shared.state.lock_or_recover().add(offset..next);
    shared.arrived.notify_all();
    *cursor = next;
    Ok(())
}

async fn run(
    shared: Arc<Shared>,
    file: Arc<NamedTempFile>,
    client: reqwest::Client,
    url: String,
    first: First,
    error: ErrorSlot,
    on_refused: Option<OnRefused>,
) {
    let fail = |e: Failure| {
        let refused = refused_at(&e.detail);
        error.lock_or_recover().get_or_insert(e);
        shared.state.lock_or_recover().failed = true;
        shared.arrived.notify_all();
        if let (Some(at_byte), Some(tell)) = (refused, &on_refused) {
            tell(at_byte);
        }
    };
    let write_failed = |e| fail(crate::tmp::failure("writing the audio cache file", e));
    let len = shared.len;
    let mut cursor = 0u64;
    let (start, mut response) = match first {
        First::Response(r) => (None, Some(r)),
        First::Head(b) => (Some(b), None),
        First::Partial(b, r) => (Some(b), Some(r)),
    };
    if let Some(b) = start {
        let n = (b.len() as u64).min(len);
        if let Err(e) = commit_bytes(&shared, &file, b.slice(..n as usize), &mut cursor).await {
            return write_failed(e);
        }
    }
    let mut failures = 0;
    let mut buf = Vec::new();
    loop {
        debug_assert!(buf.is_empty());
        // Where to go on from: the wanted byte if it's out of reach, else the next hole.
        let (start, end) = {
            let st = shared.state.lock_or_recover();
            if st.cancelled {
                return;
            }
            if let Some(w) = shared.should_jump(&st, cursor) {
                cursor = w;
                response = None;
            }
            match st.next_missing(cursor, len) {
                Some(s) => {
                    if s != cursor {
                        response = None;
                    }
                    cursor = s;
                    (s, s.saturating_add(CHUNK).min(st.hole_end(s, len)))
                }
                None => return, // all downloaded
            }
        };
        // A claimed head may have supplied the entire first range already.
        let handed_over = response.is_some() && start > 0;
        // A shorter range (the tail or a small hole after a seek) counts in full.
        let progress = start.saturating_add(RETRY_PROGRESS).min(end);
        let mut resp = match response.take() {
            Some(r) => r,
            None => match get_range(&client, &url, start, end).await {
                Ok(r) => r,
                Err(e) => return fail(e),
            },
        };
        // A claimed head is still on the response that started at byte zero.
        let from = if handed_over { 0 } else { start };
        let limit = match response_end(&resp, from, len) {
            Ok(limit) => limit,
            Err(e) => return fail(e),
        };
        // A proxy can ignore Range after we already have the head. Discard
        // the repeated prefix without renewing the deadline for useful audio.
        let whole = resp.status() == StatusCode::OK;
        let mut discard = if whole { start } else { 0 };
        // A byte every few seconds keeps the client's read timeout alive, but
        // cannot play even the lowest quality. Give each 4 KiB its own deadline.
        let mut goal = progress;
        let mut deadline = tokio::time::Instant::now() + READ_TIMEOUT;
        loop {
            let piece = tokio::select! {
                p = tokio::time::timeout_at(deadline, resp.chunk()) => p,
                // A read started waiting: flush buffered bytes if they satisfy it, or jump.
                () = shared.wake.notified() => {
                    let (wants_buf, jump) = {
                        let st = shared.state.lock_or_recover();
                        let buffered_end = cursor + buf.len() as u64;
                        let wants_buf = !buf.is_empty()
                            && st.wanted.is_some_and(|w| w >= cursor && w < buffered_end);
                        let jump = !whole && !wants_buf && shared.should_jump(&st, buffered_end).is_some();
                        (wants_buf, jump)
                    };
                    if wants_buf {
                        if let Err(e) = flush_buf(&shared, &file, &mut buf, &mut cursor).await {
                            return write_failed(e);
                        }
                        continue;
                    }
                    if jump {
                        if let Err(e) = flush_buf(&shared, &file, &mut buf, &mut cursor).await {
                            return write_failed(e);
                        }
                        break;
                    }
                    continue;
                }
            };
            match piece {
                Ok(Ok(Some(mut b))) => {
                    if discard > 0 {
                        let skip = discard.min(b.len() as u64);
                        discard -= skip;
                        b = b.slice(skip as usize..);
                    }
                    if b.is_empty() {
                        continue;
                    }
                    let buffered_end = cursor + buf.len() as u64;
                    let take = b.len();
                    if take as u64 > limit.saturating_sub(buffered_end) {
                        return fail(bad_range(start));
                    }
                    let new_end = buffered_end + take as u64;
                    let reader_waiting = shared
                        .state
                        .lock_or_recover()
                        .wanted
                        .is_some_and(|w| w >= cursor && w < new_end);
                    let should_flush =
                        buf.len() + take >= WRITE_COALESCE || new_end >= len || reader_waiting;
                    if buf.is_empty() && should_flush {
                        if let Err(e) = commit_bytes(&shared, &file, b, &mut cursor).await {
                            return write_failed(e);
                        }
                    } else {
                        if buf.capacity() < WRITE_COALESCE {
                            buf.reserve(WRITE_COALESCE - buf.len());
                        }
                        buf.extend_from_slice(&b);
                        if should_flush
                            && let Err(e) = flush_buf(&shared, &file, &mut buf, &mut cursor).await
                        {
                            return write_failed(e);
                        }
                    }
                    if new_end >= goal {
                        failures = 0;
                        goal = new_end.saturating_add(RETRY_PROGRESS).min(len);
                        deadline = tokio::time::Instant::now() + READ_TIMEOUT;
                    }
                    if cursor >= len {
                        break;
                    }
                }
                Ok(Ok(None)) if handed_over || cursor + buf.len() as u64 >= progress => {
                    if let Err(e) = flush_buf(&shared, &file, &mut buf, &mut cursor).await {
                        return write_failed(e);
                    }
                    break;
                }
                empty_or_error => {
                    // A clean EOF with little or no data can also start a request loop.
                    if let Err(we) = flush_buf(&shared, &file, &mut buf, &mut cursor).await {
                        return write_failed(we);
                    }
                    // The body broke off: go on from the current position.
                    let Some(delay) = RETRY_DELAYS.get(failures) else {
                        return fail(Failure::network(match empty_or_error {
                            Err(_) => format!("stream too slow at byte {cursor}"),
                            Ok(Err(e)) => {
                                format!("stream read failed at byte {cursor}: {}", e.without_url())
                            }
                            _ if cursor > start => {
                                format!("short stream response at byte {cursor}")
                            }
                            _ => format!("empty stream response at byte {cursor}"),
                        }));
                    };
                    tokio::time::sleep(*delay).await;
                    failures += 1;
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream_tests::{one_worker_rt, serve_chunks};

    fn state(have: &[Range<u64>]) -> State {
        State {
            have: have.to_vec(),
            ..Default::default()
        }
    }

    #[test]
    fn ranges_merge() {
        let mut s = State::default();
        s.add(10..20);
        s.add(30..40);
        s.add(20..25);
        assert_eq!(s.have, vec![10..25, 30..40]);
        s.add(24..31);
        assert_eq!(s.have, vec![10..40]);
        s.add(0..5);
        s.add(50..60);
        assert_eq!(s.have, vec![0..5, 10..40, 50..60]);
        s.add(0..100);
        assert_eq!(s.have, vec![0..100]);
    }

    #[test]
    fn runs_and_holes() {
        let s = state(&[0..10, 20..30]);
        assert_eq!(s.run_end(0), Some(10));
        assert_eq!(s.run_end(9), Some(10));
        assert_eq!(s.run_end(10), None);
        assert_eq!(s.run_end(25), Some(30));
        assert_eq!(s.next_missing(0, 50), Some(10));
        assert_eq!(s.next_missing(22, 50), Some(30));
        assert_eq!(s.next_missing(35, 50), Some(35));
        assert_eq!(s.hole_end(10, 50), 20);
        assert_eq!(s.hole_end(30, 50), 50);
        let s = state(&[0..10, 20..50]);
        assert_eq!(s.next_missing(25, 50), Some(10), "wraps to the hole behind");
        let mut all = State::default();
        all.add(0..50);
        assert_eq!(all.next_missing(10, 50), None);
    }

    #[track_caller]
    fn read_prefix(dl: &Download, expected: &[u8]) {
        let mut out = vec![0; expected.len()];
        let mut pos = 0;
        while pos < out.len() {
            let n = dl.read_at(pos as u64, &mut out[pos..]).unwrap();
            assert!(n > 0);
            pos += n;
        }
        assert_eq!(out, expected);
    }

    #[test]
    fn coalesced_small_chunks_round_trip() {
        let len: usize = 200 * 1024;
        let data: Vec<u8> = (0..len)
            .map(|i| (i.wrapping_mul(31) ^ (i >> 7)) as u8)
            .collect();
        let url = serve_chunks(data.clone(), 4 * 1024, None);
        let rt = one_worker_rt();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let head = Bytes::copy_from_slice(&data[..10 * 1024]);
        let dl = Download::start(
            rt.handle(),
            client,
            url,
            len as u64,
            First::Head(head),
            tmp.path(),
            ErrorSlot::default(),
            None,
        )
        .unwrap();
        let view = dl.view();
        read_prefix(&dl, &data);
        assert!(view.is_complete());
        drop(dl);
        assert!(view.is_complete());
        // A second decoder can still read the completed file after the first closes.
        let mut tail = [0; 16];
        assert_eq!(view.read_at((len - 8) as u64, &mut tail).unwrap(), 8);
        assert_eq!(tail[..8], data[len - 8..]);
        assert_eq!(view.read_at(len as u64, &mut tail).unwrap(), 0);
    }

    /// One byte cannot keep a whole range open when the client's per-read
    /// timeout is never reached. Drive only the download's clock, synchronized
    /// with each attempt so a busy machine cannot starve the retries.
    #[tokio::test(start_paused = true)]
    async fn a_stream_must_deliver_more_than_the_first_byte_in_time() {
        use std::time::Duration;
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::TcpListener;
        use tokio::sync::{Notify, mpsc};

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/track.m4a", listener.local_addr().unwrap());
        let shutdown = Arc::new(Notify::new());
        let (sent_tx, mut sent_rx) = mpsc::unbounded_channel::<u64>();
        let server_stop = shutdown.clone();
        let server = tokio::spawn(async move {
            loop {
                let (mut socket, _) = tokio::select! {
                    () = server_stop.notified() => break,
                    res = listener.accept() => match res {
                        Ok(pair) => pair,
                        Err(_) => break,
                    },
                };
                let sent_tx = sent_tx.clone();
                let hold = server_stop.clone();
                tokio::spawn(async move {
                    let mut reader = BufReader::new(&mut socket);
                    let mut start = 0u64;
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                            return;
                        }
                        let trimmed = line.trim_end();
                        if trimmed.is_empty() {
                            break;
                        }
                        if let Some(v) = trimmed.to_ascii_lowercase().strip_prefix("range: bytes=")
                            && let Some((a, _)) = v.split_once('-')
                            && let Ok(parsed) = a.parse::<u64>()
                        {
                            start = parsed;
                        }
                    }
                    let mut reply = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/mp4\r\n\
                         Content-Length: {}\r\nContent-Range: bytes {start}-8191/8192\r\n\
                         Connection: close\r\n\r\n",
                        8192 - start
                    )
                    .into_bytes();
                    reply.push(0);
                    if socket.write_all(&reply).await.is_err() || socket.flush().await.is_err() {
                        return;
                    }
                    let _ = sent_tx.send(start);
                    hold.notified().await;
                });
            }
        });

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let error = ErrorSlot::default();
        let dl = Download::start(
            &Handle::current(),
            client,
            url,
            8192,
            First::Head(Bytes::new()),
            tmp.path(),
            error.clone(),
            None,
        )
        .unwrap();
        let view = dl.view();
        let limit = std::time::Instant::now() + Duration::from_secs(10);
        let attempts = RETRY_DELAYS.len() + 1;
        for attempt in 0..attempts {
            let start = sent_rx.recv().await.expect("download sent a range request");
            assert_eq!(start, attempt as u64);
            let mut byte = [0u8; 1];
            while view.read_at(start, &mut byte).is_err() {
                assert!(
                    std::time::Instant::now() < limit,
                    "still waiting for range attempt {attempt}"
                );
                assert!(
                    !dl.task.is_finished(),
                    "download ended before committing byte {start}"
                );
                tokio::time::advance(Duration::from_secs(5)).await;
                std::thread::yield_now();
            }
            if let Some(&delay) = RETRY_DELAYS.get(attempt) {
                tokio::time::advance(delay).await;
            }
        }
        while !dl.task.is_finished() {
            assert!(
                std::time::Instant::now() < limit,
                "still waiting for download task to exit"
            );
            tokio::task::yield_now().await;
        }
        shutdown.notify_waiters();
        let _ = server.await;
        let failure = error.lock_or_recover().clone().expect("a reason");
        assert_eq!(failure.kind, featherplay_core::failure::FailKind::Network);
        assert_eq!(
            failure.detail,
            format!("stream too slow at byte {attempts}")
        );
    }

    /// A stream that breaks off again and again fails without its link in the message.
    #[test]
    fn a_broken_stream_keeps_the_link_out_of_its_error() {
        use std::io::{Read, Write};

        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "http://{}/videoplayback?ip=203.0.113.7",
            server.local_addr().unwrap()
        );
        std::thread::spawn(move || {
            for conn in server.incoming() {
                let mut conn = conn.unwrap();
                let _ = conn.read(&mut [0; 1024]);
                // A body is promised and never comes.
                let _ = conn.write_all(
                    b"HTTP/1.1 206 Partial Content\r\ncontent-length: 64\r\ncontent-range: bytes 0-63/64\r\n\r\n",
                );
            }
        });
        let rt = one_worker_rt();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let first = rt.block_on(get_range(&client, &url, 0, 64)).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let error = ErrorSlot::default();
        let dl = Download::start(
            rt.handle(),
            client,
            url,
            64,
            First::Response(first),
            tmp.path(),
            error.clone(),
            None,
        )
        .unwrap();
        assert!(dl.read_at(0, &mut [0; 8]).is_err());
        let error = error.lock_or_recover().clone().expect("a reason");
        assert!(
            error.detail.starts_with("stream read failed at byte 0: "),
            "{error}"
        );
        assert_eq!(error.kind, featherplay_core::failure::FailKind::Network);
        assert!(!error.detail.contains("videoplayback"), "{error}");
    }

    #[test]
    fn reader_wakes_on_unflushed_buffered_bytes_and_cancels_cleanly() {
        use std::time::{Duration, Instant};

        let len = 128 * 1024;
        let data: Vec<u8> = (0..len).map(|i| (i & 0xff) as u8).collect();
        // Send 8 KiB (< WRITE_COALESCE) immediately, then pause 2 s before sending the rest.
        let first_burst = 8 * 1024;
        let url = serve_chunks(
            data.clone(),
            4 * 1024,
            Some((first_burst, Duration::from_secs(2))),
        );
        let rt = one_worker_rt();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let resp = rt
            .block_on(get_range(&client, &url, 0, len as u64))
            .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let dl = Download::start(
            rt.handle(),
            client,
            url,
            len as u64,
            First::Response(resp),
            tmp.path(),
            ErrorSlot::default(),
            None,
        )
        .unwrap();
        // Let the 8 KiB burst arrive into the download's coalesce buffer before reading.
        std::thread::sleep(Duration::from_millis(80));
        let t = Instant::now();
        read_prefix(&dl, &data[..first_burst]);
        assert!(
            t.elapsed() < Duration::from_millis(500),
            "reader waited too long for buffered bytes: {:?}",
            t.elapsed()
        );
        let view = dl.view();
        assert!(!view.is_complete());
        let err = view.read_at(first_burst as u64, &mut [0]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
        // Cancel while a read is blocked on the stalled second part.
        let canceller = dl.canceller();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            canceller.cancel();
        });
        let mut more = [0u8; 64];
        let err = dl.read_at(first_burst as u64, &mut more).unwrap_err();
        assert_ne!(err.kind(), io::ErrorKind::Interrupted);
    }
}
