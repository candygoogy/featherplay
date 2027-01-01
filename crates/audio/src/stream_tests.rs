//! Progressive playback against a throttled local HTTP server: no output device and no
//! network. `tone-10s-frag.m4a` is `tone-10s.m4a` laid out like the DASH m4a streams
//! (`ftyp`, `moov`, `sidx`, then a `moof` + `mdat` per second), made with
//! `ffmpeg -i tone-10s.m4a -c:a copy -f mp4 -movflags +dash+global_sidx -frag_duration 1000000`.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::StreamSource;
use crate::head::HeadCache;
use crate::http::ErrorSlot;
use crate::media::{Media, Opened};

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    std::fs::read(path).unwrap()
}

#[derive(Default)]
struct Log {
    /// Requests received by the server, counted before any artificial response delay.
    received: AtomicU32,
    /// Start offsets of the `Range` requests, in order.
    starts: Mutex<Vec<u64>>,
    sent: AtomicU64,
    /// Replies which advertise a nonempty range but send a complete empty body.
    empty: AtomicU32,
    /// The server refuses requests with HTTP 429.
    limited: std::sync::atomic::AtomicBool,
    /// Break off every range after the first byte.
    truncate: std::sync::atomic::AtomicBool,
    /// Requests left to refuse with a 403 (the ad gate).
    refuse: AtomicU32,
    /// Refuse with a 403 every request from this byte on (0: none), as for a URL served
    /// only so far.
    refuse_from: AtomicU64,
    /// Answer with the whole file (200), as a server that ignores `Range` does.
    whole: std::sync::atomic::AtomicBool,
    /// Requests left that stall: they send the body up to byte `stall_at`, then nothing
    /// more, with the connection left open (as a half-open connection does).
    stall: AtomicU32,
    stall_at: AtomicU64,
}

struct Server {
    url: String,
    log: Arc<Log>,
}

/// Serves `data` with `Range` support at `rate` bytes/s on average (`answer`), after `delay`
/// per request.
fn serve(data: Vec<u8>, rate: u64, delay: Duration) -> Server {
    serve_with(data, Delivery::Throttled { rate, delay })
}

/// The download tests need small, separately flushed writes, with an optional gap.
pub(super) fn serve_chunks(
    data: Vec<u8>,
    size: usize,
    pause_after: Option<(usize, Duration)>,
) -> String {
    serve_with(data, Delivery::Chunks { size, pause_after }).url
}

#[derive(Clone, Copy)]
enum Delivery {
    Throttled {
        rate: u64,
        delay: Duration,
    },
    Chunks {
        size: usize,
        pause_after: Option<(usize, Duration)>,
    },
}

fn serve_with(data: Vec<u8>, delivery: Delivery) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/track.m4a", listener.local_addr().unwrap());
    let log = Arc::new(Log::default());
    let data = Arc::new(data);
    let l = log.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(conn) = conn else { return };
            let (data, log) = (data.clone(), l.clone());
            std::thread::spawn(move || answer(conn, &data, &log, delivery));
        }
    });
    Server { url, log }
}

fn answer(conn: TcpStream, data: &[u8], log: &Log, delivery: Delivery) {
    let mut reader = BufReader::new(conn.try_clone().unwrap());
    let mut range = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some(v) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
            let (a, b) = v.split_once('-').unwrap();
            let a: u64 = a.parse().unwrap();
            let b = b.parse::<u64>().unwrap_or(data.len() as u64 - 1);
            range = Some((a, b.min(data.len() as u64 - 1)));
        }
    }
    let mut conn = conn;
    log.received.fetch_add(1, Ordering::SeqCst);
    if let Delivery::Throttled { delay, .. } = delivery {
        std::thread::sleep(delay);
    }
    let from = log.refuse_from.load(Ordering::SeqCst);
    let past = from > 0 && range.is_some_and(|(a, _)| a >= from);
    if past
        || log
            .refuse
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok()
    {
        let _ = conn
            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    }
    let whole = log.whole.load(Ordering::SeqCst);
    let (a, b) = match range {
        Some(r) if !whole => r,
        _ => (0, data.len() as u64 - 1),
    };
    log.starts.lock().unwrap().push(a);
    if log.limited.load(Ordering::SeqCst) {
        let _ = conn.write_all(
            b"HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        return;
    }
    if log
        .empty
        .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
        .is_ok()
    {
        let _ = write!(
            conn,
            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{b}/{}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            data.len()
        );
        return;
    }
    let head = if whole {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: audio/mp4\r\nContent-Length: {}\r\n\
             Connection: close\r\n\r\n",
            data.len()
        )
    } else {
        format!(
            "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/mp4\r\nContent-Length: {}\r\n\
             Content-Range: bytes {a}-{b}/{}\r\nConnection: close\r\n\r\n",
            b - a + 1,
            data.len()
        )
    };
    if conn.write_all(head.as_bytes()).is_err() {
        return;
    }
    if log.truncate.load(Ordering::SeqCst) {
        let _ = conn.write_all(&[data[a as usize]]);
        return;
    }
    let rate = match delivery {
        Delivery::Throttled { rate, .. } => rate,
        Delivery::Chunks {
            size,
            mut pause_after,
        } => {
            let mut sent = 0;
            for chunk in data[a as usize..=b as usize].chunks(size) {
                if conn.write_all(chunk).is_err() || conn.flush().is_err() {
                    return;
                }
                sent += chunk.len();
                if let Some((at, delay)) = pause_after
                    && sent >= at
                {
                    pause_after = None;
                    std::thread::sleep(delay);
                }
            }
            return;
        }
    };
    let stall = log
        .stall
        .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
        .is_ok();
    // The end of the body sent: the range's, or the stall's.
    let stop = if stall {
        (b + 1).min(log.stall_at.load(Ordering::SeqCst)).max(a)
    } else {
        b + 1
    };
    // A piece at once, then `rate` bytes a second from the body's start, in sends ~20 ms
    // apart. Each send is what's due by then, so a sleep that runs long (a crowded runner
    // stretched 20 ms to ~100) makes the next send bigger, not the stream slower.
    let piece = (rate / 50).max(1);
    let begun = Instant::now();
    let (mut at, stop) = (a, stop);
    while at < stop {
        let due = (a + piece + (begun.elapsed().as_secs_f64() * rate as f64) as u64).min(stop);
        if due > at {
            if conn.write_all(&data[at as usize..due as usize]).is_err() {
                return;
            }
            log.sent.fetch_add(due - at, Ordering::SeqCst);
            at = due;
        }
        // Until a whole piece more is due.
        let next = begun + Duration::from_secs_f64((at - a) as f64 / rate as f64);
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
    }
    if stall {
        // The connection stays open and silent for longer than any test runs.
        std::thread::sleep(Duration::from_secs(120));
    }
}

struct Env {
    rt: tokio::runtime::Runtime,
    client: reqwest::Client,
    tmp: PathBuf,
    heads: HeadCache,
}

fn env() -> Env {
    env_with_read_timeout(crate::http::READ_TIMEOUT)
}

pub(super) fn one_worker_rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap()
}

fn env_with_read_timeout(read_timeout: Duration) -> Env {
    Env {
        rt: one_worker_rt(),
        client: crate::http::stream_client(read_timeout).unwrap(),
        tmp: PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/tmp/featherplay-audio-unit"
        )),
        heads: HeadCache::default(),
    }
}

impl Env {
    fn open(&self, url: &str) -> (Media, u64, ErrorSlot) {
        let error = ErrorSlot::default();
        let Opened { media, len, .. } = self
            .rt
            .block_on(Media::open(
                &src(url),
                &self.client,
                &self.tmp,
                &self.heads,
                error.clone(),
                None,
            ))
            .expect("open");
        (media, len, error)
    }

    #[track_caller]
    fn decoder(&self, url: &str, mime: &str) -> crate::decoder::Decoder {
        let (media, len, _) = self.open(url);
        crate::decoder::Decoder::open(media, len, mime).expect("decoder")
    }
}

mod crossfade;
mod devices;
mod engine;
mod gapless;
mod hls;
mod media;
mod overs;
mod silence;
mod webm;

pub(super) fn two_piece_playlist() -> String {
    hls::manifest("tone-10s.m4a", 2, 216, 5.0).url
}

fn engine_tmp() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/tmp/featherplay-audio-engine"
    ))
}

fn src(url: &str) -> StreamSource {
    StreamSource {
        hls: None,
        url: url.into(),
        mime: "audio/mp4".into(),
        content_length: None,
        duration: None,
        loudness_db: None,
    }
}

/// Waits for `want` and panics on an error, an unexpected refusal or a timeout.
/// The panic lists earlier events with their arrival times to show where playback stopped.
fn wait_event(
    rx: &std::sync::mpsc::Receiver<crate::AudioEvent>,
    timeout: Duration,
    want: crate::AudioEvent,
) -> Duration {
    use std::fmt::Write as _;

    let t = Instant::now();
    let mut seen = String::new();
    loop {
        let left = timeout.saturating_sub(t.elapsed());
        match rx.recv_timeout(left) {
            Ok(crate::AudioEvent::Error(e)) => {
                panic!("engine error: {e}; before it:{}", or_none(&seen))
            }
            Ok(ev) if ev == want => return t.elapsed(),
            Ok(crate::AudioEvent::Refused { at_byte, .. }) => {
                panic!("refused at byte {at_byte}; before it:{}", or_none(&seen))
            }
            Ok(ev) => {
                let at = t.elapsed().as_secs_f64();
                let _ = match ev {
                    // Their payloads would bury the rest.
                    crate::AudioEvent::Silences { .. } => write!(seen, " Silences@{at:.2}s"),
                    crate::AudioEvent::PreloadRefused { .. } => {
                        write!(seen, " PreloadRefused@{at:.2}s")
                    }
                    ev => write!(seen, " {ev:?}@{at:.2}s"),
                };
            }
            Err(_) => panic!(
                "no {want:?} within {timeout:?}; received:{}",
                or_none(&seen)
            ),
        }
    }
}

fn or_none(seen: &str) -> &str {
    if seen.is_empty() { " nothing" } else { seen }
}

/// A local fixture as a `file://` stream.
pub(crate) fn local(name: &str) -> StreamSource {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    let url = format!(
        "file:///{}",
        path.to_string_lossy()
            .replace('\\', "/")
            .trim_start_matches('/')
    );
    src(&url)
}

/// Within a 10 ms block, an AAC frame (23 ms) and the encoder's padding.
#[track_caller]
fn near(got: Option<Duration>, want: f64) {
    let got = got.expect("an end").as_secs_f64();
    assert!((got - want).abs() < 0.05, "{got} s, want {want} s");
}

/// This process's CPU time so far, from its cycle count: `GetProcessTimes` moves in 15.6 ms
/// steps, too coarse for a few ms per second. The cycles are converted at the rate a busy
/// thread counts them, measured once.
fn process_cpu() -> Duration {
    use std::sync::OnceLock;

    use featherplay_platform::thread::{cycles, process_cycles};

    // Linux counts no cycles: the cost reads as zero there.
    if process_cycles().is_none() {
        return Duration::ZERO;
    }
    let thread = || cycles().unwrap_or(0);
    static PER_SECOND: OnceLock<f64> = OnceLock::new();
    let per_second = *PER_SECOND.get_or_init(|| {
        let (c0, t) = (thread(), Instant::now());
        while t.elapsed() < Duration::from_millis(300) {
            std::hint::spin_loop();
        }
        (thread() - c0) as f64 / t.elapsed().as_secs_f64()
    });
    let process = process_cycles().unwrap_or(0);
    Duration::from_secs_f64(process as f64 / per_second)
}
