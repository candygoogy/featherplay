//! End-to-end tests of a stream URL refused partway (HTTP 403 at byte 262144, as YouTube's
//! visionOS URLs did on 2026-12-14), through the real `Controller`, `Player`, `Streams`,
//! `AudioEngine` (null output) and a local HTTP/1.1 range server. Zero requests to Google.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

use featherplay_controller::catalog::Catalog;
use featherplay_controller::controller::{
    Action, Aside, Controller, PlayerState, ResolveFuture, TestResolver, UiEvent, UiLink,
};
use featherplay_core::model::{
    AlbumId, AlbumRef, LikeStatus, RepeatMode, Track, TrackId, VideoType,
};
use featherplay_store::{Paths, Settings};
use featherplay_streams::{ResolvedStream, Via};
use tokio::sync::mpsc;

use crate::test_home;

/// The exact byte offset YouTube refused visionOS streams at (the 256 KiB head boundary).
const REFUSE_AT: u64 = 262_144;
const TIMEOUT: Duration = Duration::from_secs(12);

/// Builds a valid fragmented AAC-in-MP4 (> 262,144 bytes) from `tone-10s-frag.m4a`:
/// fragments 0..=2 (the first 3 s of audio) stay inside `0..262144`, a `free` box pads
/// to exact byte 262,144, and fragments 3..9 (7 s of audio) follow from byte 262,144 on
/// with `sidx` updated so both linear playback and seeks land on the right fragments.
pub(crate) fn padded_frag_m4a() -> Vec<u8> {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../audio/tests/fixtures/tone-10s-frag.m4a");
    let raw = std::fs::read(&path).expect("tone-10s-frag.m4a fixture");

    // Walk top-level boxes: ftyp, moov, sidx, then (moof, mdat) pairs.
    let mut pos = 0usize;
    let mut sidx_off = None;
    let mut mdat_seen = 0usize;
    let mut split_at = None;
    while pos + 8 <= raw.len() {
        let size = u32::from_be_bytes(raw[pos..pos + 4].try_into().unwrap()) as usize;
        let kind = &raw[pos + 4..pos + 8];
        assert!(size >= 8 && pos + size <= raw.len(), "valid mp4 box");
        if kind == b"sidx" {
            sidx_off = Some(pos);
        } else if kind == b"mdat" {
            mdat_seen += 1;
            // After fragment 2's mdat (3 s of audio, well past the 1.5 s decoder ring).
            if mdat_seen == 3 {
                split_at = Some(pos + size);
                break;
            }
        }
        pos += size;
    }
    let sidx_off = sidx_off.expect("sidx box in tone-10s-frag.m4a");
    let split_at = split_at.expect("at least 3 fragments in tone-10s-frag.m4a");
    let cutoff = REFUSE_AT as usize;
    assert!(
        split_at + 8 <= cutoff,
        "first three fragments ({split_at} B) must fit before {cutoff} B"
    );
    let pad = cutoff - split_at;

    let mut out = Vec::with_capacity(raw.len() + pad);
    out.extend_from_slice(&raw[..split_at]);
    // Standard ISO BMFF `free` skip box of exact size `pad`.
    out.extend_from_slice(&(pad as u32).to_be_bytes());
    out.extend_from_slice(b"free");
    out.resize(cutoff, 0);
    out.extend_from_slice(&raw[split_at..]);

    // Update sidx entry #2 (third fragment) referenced_size by +pad so fragments 3..9
    // point to their shifted offsets starting at exact byte 262,144.
    let sidx_body = sidx_off + 8;
    let version = out[sidx_body];
    let entries_start = sidx_body + if version == 0 { 24 } else { 32 };
    let entry2_size_off = entries_start + 2 * 12;
    let old_size = u32::from_be_bytes(
        out[entry2_size_off..entry2_size_off + 4]
            .try_into()
            .unwrap(),
    );
    let new_size = old_size + pad as u32;
    out[entry2_size_off..entry2_size_off + 4].copy_from_slice(&new_size.to_be_bytes());
    out
}

#[derive(Clone, Debug)]
struct HttpReq {
    path: String,
    range_start: u64,
    range_end: u64,
    status: u16,
}

/// Hold later ranges so a test can arrange a seek or an ahead-fetch before the reply.
struct Gate {
    status: Mutex<Option<u16>>,
    cv: Condvar,
}

impl Gate {
    fn new(open: bool) -> Self {
        Self {
            status: Mutex::new(open.then_some(403)),
            cv: Condvar::new(),
        }
    }

    fn release(&self) {
        self.answer(403);
    }

    fn answer(&self, status: u16) {
        *self.status.lock().unwrap() = Some(status);
        self.cv.notify_all();
    }

    fn wait(&self) -> u16 {
        let (status, _) = self
            .cv
            .wait_timeout_while(self.status.lock().unwrap(), TIMEOUT, |status| {
                status.is_none()
            })
            .unwrap();
        status.expect("test did not release a pending range")
    }
}

pub(crate) struct StreamServer {
    pub(crate) base: String,
    requests: Arc<Mutex<Vec<HttpReq>>>,
    gate: Arc<Gate>,
    stop: Arc<AtomicBool>,
}

impl StreamServer {
    /// Serves `data` over HTTP/1.1 with `Range` support. Any `c=VISIONOS` request for
    /// `refuse_track` (or any track when `None`) answers up to `REFUSE_AT - 1` and returns
    /// HTTP 403 for `range_start >= REFUSE_AT` once `gate` is open.
    pub(crate) fn start(data: Vec<u8>, gate_open: bool, refuse_track: Option<&str>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local stream server");
        listener
            .set_nonblocking(true)
            .expect("nonblocking listener");
        let base = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let gate = Arc::new(Gate::new(gate_open));
        let stop = Arc::new(AtomicBool::new(false));
        let data = Arc::new(data);
        let refuse_track = refuse_track.map(|id| Arc::new(format!("id={id}&")));

        let (reqs, g, st) = (requests.clone(), gate.clone(), stop.clone());
        std::thread::spawn(move || {
            while !st.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((conn, _)) => {
                        let _ = conn.set_nonblocking(false);
                        let (data, reqs, g, rt) =
                            (data.clone(), reqs.clone(), g.clone(), refuse_track.clone());
                        std::thread::spawn(move || {
                            serve_conn(conn, &data, &reqs, &g, rt.as_deref().map(String::as_str))
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            base,
            requests,
            gate,
            stop,
        }
    }

    fn url(&self, track: &str, client: &str) -> String {
        format!("{}/videoplayback?id={track}&c={client}", self.base)
    }

    fn requests(&self) -> Vec<HttpReq> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for StreamServer {
    fn drop(&mut self) {
        self.gate.release();
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn serve_conn(
    mut conn: TcpStream,
    data: &[u8],
    requests: &Mutex<Vec<HttpReq>>,
    gate: &Gate,
    refuse_track: Option<&str>,
) {
    let mut reader = BufReader::new(conn.try_clone().unwrap());
    let mut first_line = String::new();
    if reader.read_line(&mut first_line).unwrap_or(0) == 0 {
        return;
    }
    let path = first_line
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .to_string();
    let mut range: Option<(u64, u64)> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some(v) = line.to_ascii_lowercase().strip_prefix("range: bytes=")
            && let Some((a, b)) = v.split_once('-')
            && let Ok(a) = a.parse::<u64>()
        {
            let b = b
                .parse::<u64>()
                .unwrap_or(data.len() as u64 - 1)
                .min(data.len() as u64 - 1);
            range = Some((a, b));
        }
    }

    if path.starts_with("/generate_204") {
        let _ = conn.write_all(
            b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        return;
    }

    let refuses = path.contains("c=VISIONOS") && refuse_track.is_none_or(|pat| path.contains(pat));
    let (a, mut b) = range.unwrap_or((0, data.len() as u64 - 1));

    if refuses && a >= REFUSE_AT {
        let status = gate.wait();
        if status != 206 {
            requests.lock().unwrap().push(HttpReq {
                path,
                range_start: a,
                range_end: b,
                status,
            });
            let _ = write!(
                conn,
                "HTTP/1.1 {status} Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            return;
        }
    }

    // For refused VISIONOS URLs, serve only up to byte REFUSE_AT - 1 (the 256 KiB head)
    // even when the caller asked for a 1 MiB first chunk, so the next range request starts
    // at REFUSE_AT.
    if refuses && a < REFUSE_AT && b >= REFUSE_AT {
        b = REFUSE_AT - 1;
    }

    requests.lock().unwrap().push(HttpReq {
        path,
        range_start: a,
        range_end: b,
        status: 206,
    });
    let body = &data[a as usize..=b as usize];
    let head = format!(
        "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/mp4\r\nContent-Length: {}\r\n\
         Content-Range: bytes {a}-{b}/{}\r\nConnection: close\r\n\r\n",
        body.len(),
        data.len()
    );
    let _ = conn.write_all(head.as_bytes());
    let _ = conn.write_all(body);
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RefusalRecord {
    id: TrackId,
    url: String,
    at_byte: u64,
}

#[derive(Clone, Debug)]
struct ResolveRecord {
    id: TrackId,
    client: String,
}

pub(crate) struct FakeResolver {
    server_base: String,
    content_length: u64,
    /// The length it says its songs have; the tone's.
    duration: Duration,
    /// Per-track starting client override; defaults to `VISIONOS` while on, else `TVHTML5`.
    initial_client: Mutex<HashMap<String, &'static str>>,
    visionos_off: AtomicBool,
    epoch: AtomicU64,
    refusals: Mutex<Vec<RefusalRecord>>,
    resolves: Mutex<Vec<ResolveRecord>>,
}

impl FakeResolver {
    pub(crate) fn new(server_base: String, content_length: u64) -> Self {
        Self {
            server_base,
            content_length,
            duration: Duration::from_secs(10),
            initial_client: Mutex::default(),
            visionos_off: AtomicBool::new(false),
            epoch: AtomicU64::new(0),
            refusals: Mutex::new(Vec::new()),
            resolves: Mutex::new(Vec::new()),
        }
    }

    pub(crate) fn saying(mut self, duration: Duration) -> Self {
        self.duration = duration;
        self
    }

    fn with_initial_client(mut self, track: &str, client: &'static str) -> Self {
        self.initial_client
            .get_mut()
            .unwrap()
            .insert(track.into(), client);
        self
    }

    fn refusals(&self) -> Vec<RefusalRecord> {
        self.refusals.lock().unwrap().clone()
    }

    fn resolves_for(&self, id: &str) -> Vec<ResolveRecord> {
        self.resolves
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.id.0 == id)
            .cloned()
            .collect()
    }
}

impl TestResolver for FakeResolver {
    fn resolve<'a>(&'a self, id: &'a TrackId) -> ResolveFuture<'a> {
        let id = id.clone();
        Box::pin(async move {
            let client = if let Some(&c) = self.initial_client.lock().unwrap().get(&id.0) {
                if c == "VISIONOS" && self.visionos_off.load(Ordering::SeqCst) {
                    "TVHTML5"
                } else {
                    c
                }
            } else if self.visionos_off.load(Ordering::SeqCst) {
                "TVHTML5"
            } else {
                "VISIONOS"
            };
            let via = if client == "VISIONOS" {
                Via::NativeVisionOs
            } else {
                Via::NativeTv
            };
            let url = format!("{}/videoplayback?id={}&c={client}", self.server_base, id.0);
            self.resolves.lock().unwrap().push(ResolveRecord {
                id,
                client: client.into(),
            });
            Ok(ResolvedStream {
                hls: None,
                url,
                mime: "audio/mp4".into(),
                itag: 140,
                bitrate_kbps: 128,
                content_length: Some(self.content_length),
                expires_at: SystemTime::now() + Duration::from_secs(6 * 3600),
                duration: Some(self.duration),
                available_at: None,
                video_title: None,
                first_tag: None,
                loudness_db: None,
                via,
            })
        })
    }

    fn refused(&self, id: &TrackId, url: &str, at_byte: u64) {
        self.refusals.lock().unwrap().push(RefusalRecord {
            id: id.clone(),
            url: url.to_string(),
            at_byte,
        });
        if url.contains("c=VISIONOS") && !self.visionos_off.swap(true, Ordering::SeqCst) {
            self.epoch.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn usable(&self, url: &str) -> bool {
        !(url.contains("c=VISIONOS") && self.visionos_off.load(Ordering::SeqCst))
    }

    fn health_epoch(&self) -> u64 {
        self.epoch.load(Ordering::SeqCst)
    }
}

pub(crate) fn track(id: &str) -> Track {
    Track {
        id: TrackId(id.into()),
        title: format!("Track {id}"),
        artists: Vec::new(),
        album: Some(AlbumRef {
            id: AlbumId("MPREb_test".into()),
            title: "Test Album".into(),
        }),
        duration: Some(Duration::from_secs(10)),
        video_type: VideoType::Song,
        thumbnail: None,
        like: LikeStatus::Indifferent,
        like_known: false,
        episode: None,
        counterpart: None,
        explicit: false,
        library: None,
    }
}

pub(crate) fn quiet_settings() -> Settings {
    Settings {
        notifications: false,
        sponsorblock: false,
        discord: false,
        lastfm_enabled: false,
        listenbrainz_enabled: false,
        autoplay: false,
        prefer_song_versions: false,
        check_for_updates: false,
        local_api: false,
        amuse: false,
        ..Settings::default()
    }
}

pub(crate) struct Harness {
    pub(crate) actions: mpsc::UnboundedSender<Action>,
    _commands: mpsc::UnboundedSender<featherplay_integrations::UiCommand>,
    states: Arc<Mutex<Vec<(Instant, PlayerState)>>>,
    stops: Arc<Mutex<Vec<&'static str>>>,
    pub(crate) asides: Arc<Mutex<Vec<Option<Aside>>>>,
    thread: Option<std::thread::JoinHandle<()>>,
    _home: crate::TestHome,
}

impl Harness {
    pub(crate) async fn start(name: &str, resolver: Arc<FakeResolver>) -> Self {
        let home = test_home(name);
        let paths = Paths {
            config: home.join("config"),
            cache: home.join("cache"),
            state: home.join("cache"),
        };
        let (actions, actions_rx) = mpsc::unbounded_channel();
        let (commands, commands_rx) = mpsc::unbounded_channel();
        let controls = commands.downgrade();
        let states: Arc<Mutex<Vec<(Instant, PlayerState)>>> = Arc::default();
        let asides: Arc<Mutex<Vec<Option<Aside>>>> = Arc::default();
        let (seen, heard) = (states.clone(), asides.clone());
        let stops = Arc::new(Mutex::new(Vec::new()));
        let notices = stops.clone();
        let rt = tokio::runtime::Handle::current();
        let ui = UiLink {
            actions: actions_rx,
            commands: commands_rx,
            controls,
            catalog: Catalog::new(rt.clone()).expect("catalog"),
            events: Box::new(move |ev| match ev {
                UiEvent::Player(state) => seen.lock().unwrap().push((Instant::now(), *state)),
                UiEvent::Aside(aside) => heard.lock().unwrap().push(aside.map(|a| *a)),
                UiEvent::Stopped { text, .. } => notices.lock().unwrap().push(text),
                _ => {}
            }),
        };
        let controller =
            Controller::start_with_test_resolver(paths, ui, quiet_settings(), resolver)
                .await
                .expect("start controller");
        let thread = std::thread::Builder::new()
            .name(format!("test-ctrl-{name}"))
            .spawn(move || rt.block_on(controller.run()))
            .expect("spawn controller thread");
        let h = Self {
            actions,
            _commands: commands,
            states,
            stops,
            asides,
            thread: Some(thread),
            _home: home,
        };
        // End the queue cleanly when the last track finishes.
        h.actions.send(Action::SetRepeat(RepeatMode::Off)).unwrap();
        h
    }

    pub(crate) fn latest_state(&self) -> Option<PlayerState> {
        self.states.lock().unwrap().last().map(|(_, s)| s.clone())
    }

    pub(crate) fn states(&self) -> Vec<(Instant, PlayerState)> {
        self.states.lock().unwrap().clone()
    }

    pub(crate) async fn quit(mut self) {
        let _ = self.actions.send(Action::Quit);
        if let Some(t) = self.thread.take() {
            let _ = tokio::task::spawn_blocking(move || {
                let _ = t.join();
            })
            .await;
        }
    }
}

pub(crate) async fn wait_until(what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    while Instant::now() < deadline {
        if cond() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    panic!("timed out waiting for: {what}");
}

/// The cache path became unwritable after startup. Retrying once it is writable
/// again should play the original song, even if the directory itself went away.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unwritable_cache_does_not_skip_through_the_queue() {
    let data = padded_frag_m4a();
    let len = data.len() as u64;
    let server = StreamServer::start(data, true, Some("never"));
    let resolver = Arc::new(FakeResolver::new(server.base.clone(), len));
    let h = Harness::start("cache-blocked", resolver).await;
    let cache = h._home.join("cache");
    std::fs::create_dir_all(&cache).unwrap();
    let tmp = cache.join("tmp");
    std::fs::write(&tmp, "not a directory").unwrap();
    h.actions
        .send(Action::Play {
            tracks: vec![track("a"), track("b"), track("c")],
            start: 0,
            radio: false,
        })
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        wait_until("cache error", || {
            !h.stops.lock().unwrap().is_empty() && h.latest_state().is_some_and(|s| !s.playing)
        })
        .await;
        let s = h.latest_state().unwrap();
        assert_eq!(s.current.unwrap().id.0, "a", "cache error skipped songs");
        assert_eq!(s.upcoming.len(), 2);
        let messages = h.stops.lock().unwrap().clone();
        assert_eq!(messages.len(), 1);
        assert!(
            messages[0].contains("Play") && messages[0].contains("cache"),
            "{messages:?}"
        );
        std::fs::remove_file(tmp).unwrap();
        h.actions.send(Action::Toggle).unwrap();
        wait_until("Play after repairing the cache", || {
            h.latest_state().is_some_and(|s| s.audible)
        })
        .await;
        assert_eq!(h.latest_state().unwrap().current.unwrap().id.0, "a");
    })
    .await
    .expect("cache error did not stop and recover");
    h.quit().await;
}

/// A rate limit affects the connection, not just this song. A seek into the missing
/// part must survive the stop and the next Play.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rate_limit_during_a_seek_keeps_the_song_and_target() {
    let data = padded_frag_m4a();
    let len = data.len() as u64;
    let server = StreamServer::start(data, false, Some("a"));
    let resolver = Arc::new(FakeResolver::new(server.base.clone(), len));
    let h = Harness::start("rate-limited", resolver.clone()).await;
    h.actions
        .send(Action::Play {
            tracks: vec![track("a"), track("b")],
            start: 0,
            radio: false,
        })
        .unwrap();
    let target = Duration::from_secs(7);
    tokio::time::timeout(Duration::from_secs(5), async {
        wait_until("first sound", || {
            h.latest_state().is_some_and(|s| s.audible)
        })
        .await;
        h.actions.send(Action::SeekTo(target)).unwrap();
        wait_until("seek sent", || {
            h.latest_state().is_some_and(|s| s.position == target)
        })
        .await;
        server.gate.answer(429);
        wait_until("rate limit reached the player", || {
            h.latest_state()
                .is_some_and(|s| !s.playing || s.current.is_some_and(|t| t.id.0 != "a"))
        })
        .await;
        let stopped = h.latest_state().unwrap();
        assert_eq!(stopped.current.unwrap().id.0, "a", "skipped on HTTP 429");
        assert_eq!(stopped.upcoming[0].id.0, "b");
        assert!(!stopped.loading);
        assert_eq!(stopped.position, target);
        assert!(resolver.refusals().is_empty());
        assert_eq!(
            server.requests().iter().filter(|r| r.status == 429).count(),
            1
        );
        let messages = h.stops.lock().unwrap().clone();
        assert_eq!(messages.len(), 1);
        assert!(messages[0].contains("Play"), "{messages:?}");
        server.gate.answer(206);
        h.actions.send(Action::Toggle).unwrap();
        wait_until("Play after the rate limit", || {
            h.latest_state().is_some_and(|s| s.audible)
        })
        .await;
        let resumed = h.latest_state().unwrap();
        assert_eq!(resumed.current.unwrap().id.0, "a");
        assert!(resumed.position.abs_diff(target) < Duration::from_millis(500));
    })
    .await
    .expect("the rate-limited stream did not stop and recover");
    h.quit().await;
}

/// Only the first address of song A fails. Neither the service nor the connection
/// is down: A has a working replacement and B has always been available.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_bad_stream_address_is_replaced_without_losing_the_song() {
    let data = padded_frag_m4a();
    let len = data.len() as u64;
    let server = StreamServer::start(data, false, Some("a"));
    let resolver = Arc::new(FakeResolver::new(server.base.clone(), len));
    let h = Harness::start("stream-server", resolver.clone()).await;
    h.actions
        .send(Action::Play {
            tracks: vec![track("a"), track("b")],
            start: 0,
            radio: false,
        })
        .unwrap();
    let target = Duration::from_secs(7);
    tokio::time::timeout(Duration::from_secs(7), async {
        wait_until("first sound", || {
            h.latest_state().is_some_and(|s| s.audible)
        })
        .await;
        h.actions.send(Action::SeekTo(target)).unwrap();
        wait_until("seek sent", || {
            h.latest_state().is_some_and(|s| s.position == target)
        })
        .await;
        // The resolver can hand out a different URL but still considers both clients usable.
        resolver
            .initial_client
            .lock()
            .unwrap()
            .insert("a".into(), "TVHTML5");
        server.gate.answer(503);
        wait_until("the old address failed", || {
            !h.stops.lock().unwrap().is_empty()
                || (server
                    .requests()
                    .iter()
                    .any(|r| r.path.contains("id=a&c=TVHTML5"))
                    && h.latest_state().is_some_and(|s| s.audible))
        })
        .await;
        let after = h.latest_state().unwrap();
        h.actions.send(Action::Next).unwrap();
        wait_until("the next song still works", || {
            h.latest_state()
                .is_some_and(|s| s.audible && s.current.is_some_and(|t| t.id.0 == "b"))
        })
        .await;
        assert_eq!(
            server.requests().iter().filter(|r| r.status == 503).count(),
            4
        );
        assert!(
            after.audible,
            "A stopped on a bad address even though B played"
        );
        assert_eq!(after.current.unwrap().id.0, "a");
        assert!(after.position.abs_diff(target) < Duration::from_millis(500));
        assert_eq!(resolver.resolves_for("a").len(), 2);
        assert!(resolver.refusals().is_empty());
        assert!(h.stops.lock().unwrap().is_empty());
    })
    .await
    .expect("an exhausted stream request did not settle");
    h.quit().await;
}

/// Finds a reload cycle (`!audible` while loading, followed by `audible`) for `track_id`
/// in `states[from..]`, returning `(loading_at, resumed_at, resumed_state)`.
fn find_reload(
    states: &[(Instant, PlayerState)],
    from: usize,
    track_id: &str,
) -> Option<(Instant, Instant, PlayerState)> {
    let slice = states.get(from..)?;
    let (load_idx, (load_at, _)) = slice.iter().enumerate().find(|(_, (_, s))| {
        s.current.as_ref().is_some_and(|t| t.id.0 == track_id) && s.loading && !s.audible
    })?;
    let (resumed_at, resumed) = slice[load_idx + 1..]
        .iter()
        .find(|(_, s)| s.current.as_ref().is_some_and(|t| t.id.0 == track_id) && s.audible)?;
    Some((*load_at, *resumed_at, resumed.clone()))
}

/// A playing stream answers the 256 KiB head range and then 403s the next range at byte
/// 262,144 (as YouTube's visionOS URLs did on 2026-12-14):
/// - `refused(id, url, 262144)` reaches the resolver once with the exact byte;
/// - the playing song is re-resolved through the fallback client while its sound plays on;
/// - the refused client's ahead-fetched streams (next track's preload and the one after) are
///   dropped and re-resolved through the fallback client;
/// - when the decoder reaches the gap, playback resumes from where the sound stopped (not
///   from 0) with only the local reload cost, plays past the cutoff, and moves on to the
///   next song on its replacement stream.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn midstream_refusal_resumes_where_sound_stopped_and_drops_ahead_streams() {
    let data = padded_frag_m4a();
    let len = data.len() as u64;
    // Gate the 403 on song-a at byte 262,144 until song-a is playing and song-b/song-c have
    // both resolved ahead via VISIONOS. Only song-a 403s, so song-b and song-c are dropped
    // strictly by the turned-off client's health sweep rather than their own 403s.
    let server = StreamServer::start(data, false, Some("song-a"));
    let resolver = Arc::new(FakeResolver::new(server.base.clone(), len));
    let h = Harness::start("midstream-resume", resolver.clone()).await;

    // 1. Prefetch song-a so its 256 KiB head range (`0-262143`) is fetched into HeadCache.
    h.actions
        .send(Action::Prefetch {
            id: TrackId("song-a".into()),
            track: Some(track("song-a")),
        })
        .unwrap();
    wait_until("song-a head prefetch (0..262143)", || {
        server.requests().iter().any(|r| {
            r.path.contains("id=song-a&c=VISIONOS")
                && r.range_start == 0
                && r.range_end == REFUSE_AT - 1
                && r.status == 206
        })
    })
    .await;

    // 2. Play [song-a, song-b, song-c].
    h.actions
        .send(Action::Play {
            tracks: vec![track("song-a"), track("song-b"), track("song-c")],
            start: 0,
            radio: false,
        })
        .unwrap();

    // Wait until song-a is audible and both ahead songs resolved through VISIONOS.
    wait_until(
        "song-a audible and song-b/song-c resolved via VISIONOS",
        || {
            let playing = h.latest_state().is_some_and(|s| {
                s.current.as_ref().is_some_and(|t| t.id.0 == "song-a") && s.audible
            });
            let b_v = resolver
                .resolves_for("song-b")
                .iter()
                .any(|r| r.client == "VISIONOS");
            let c_v = resolver
                .resolves_for("song-c")
                .iter()
                .any(|r| r.client == "VISIONOS");
            playing && b_v && c_v
        },
    )
    .await;
    let before_refusal = h.states().len();

    // 3. Release the 403 at byte 262,144 on VISIONOS streams.
    server.gate.release();

    // Refusal reaches the resolver with exact byte 262,144.
    let song_a_visionos = server.url("song-a", "VISIONOS");
    wait_until("resolver.refused(song-a, url, 262144)", || {
        resolver
            .refusals()
            .iter()
            .any(|r| r.id.0 == "song-a" && r.url == song_a_visionos && r.at_byte == REFUSE_AT)
    })
    .await;

    // Song-a is re-resolved via TVHTML5 WHILE its first 3 s are still playing (before
    // TVHTML5 is loaded), and both ahead tracks (song-b, song-c) are dropped and re-resolved.
    wait_until("song-a, song-b, song-c re-resolved via TVHTML5", || {
        ["song-a", "song-b", "song-c"].iter().all(|id| {
            resolver
                .resolves_for(id)
                .iter()
                .any(|r| r.client == "TVHTML5")
        })
    })
    .await;
    let tv_loaded_yet = server
        .requests()
        .iter()
        .any(|r| r.path.contains("id=song-a&c=TVHTML5"));
    assert!(
        !tv_loaded_yet,
        "song-a must be re-resolved ahead while its VISIONOS sound plays on"
    );

    // 4. Wait for the VISIONOS decoder to reach byte 262,144 (~1.5 s in, 1.5 s ahead of
    // the 3 s cutoff), reload TVHTML5, and resume audible playback.
    wait_until("song-a reloads TVHTML5 and resumes audible", || {
        let tv_served_past_cutoff = server.requests().iter().any(|r| {
            r.path.contains("id=song-a&c=TVHTML5") && r.range_end >= REFUSE_AT && r.status == 206
        });
        tv_served_past_cutoff && find_reload(&h.states(), before_refusal, "song-a").is_some()
    })
    .await;

    let (load_at, resumed_at, resumed) =
        find_reload(&h.states(), before_refusal, "song-a").expect("reload cycle");
    assert!(
        resumed.position >= Duration::from_secs(1) && resumed.position <= Duration::from_secs(3),
        "must resume where the sound stopped (~1.5 s), not from 0: {:?}",
        resumed.position
    );
    let gap = resumed_at.saturating_duration_since(load_at);
    assert!(
        gap < Duration::from_millis(500),
        "reload gap too long ({gap:?}); replacement stream was already resolved ahead"
    );
    // Only song-a's VISIONOS URL was refused, and it reached the resolver exactly once.
    assert_eq!(
        resolver.refusals(),
        vec![RefusalRecord {
            id: TrackId("song-a".into()),
            url: song_a_visionos,
            at_byte: REFUSE_AT,
        }],
        "only song-a was refused, and each refused URL is told once"
    );

    // 5. Seek near the end of song-a and verify it transitions cleanly to song-b using
    // song-b's replacement TVHTML5 stream (not its dropped VISIONOS stream).
    h.actions
        .send(Action::SeekTo(Duration::from_millis(8500)))
        .unwrap();
    wait_until("transition to song-b audible", || {
        h.latest_state()
            .is_some_and(|s| s.current.as_ref().is_some_and(|t| t.id.0 == "song-b") && s.audible)
    })
    .await;
    assert!(
        server.requests().iter().any(|r| {
            r.path.contains("id=song-b&c=TVHTML5") && r.range_end >= REFUSE_AT && r.status == 206
        }),
        "song-b must play its replacement TVHTML5 stream past byte 262,144"
    );

    h.quit().await;
}

/// Seeking into the refused part of a playing stream (past byte 262,144) reloads the
/// replacement stream at the seek target, not from 0 and not from before the seek, and
/// plays to the end of the song.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn midstream_refusal_after_seek_resumes_at_seek_target() {
    let data = padded_frag_m4a();
    let len = data.len() as u64;
    let server = StreamServer::start(data, true, Some("song-a"));
    let resolver = Arc::new(FakeResolver::new(server.base.clone(), len));
    let h = Harness::start("midstream-seek", resolver.clone()).await;

    h.actions
        .send(Action::Play {
            tracks: vec![track("song-a")],
            start: 0,
            radio: false,
        })
        .unwrap();

    // Wait for playback to start, the 403 at byte 262,144 to reach the resolver, and the
    // replacement TVHTML5 stream to be resolved while the first 3 s play.
    let song_a_visionos = server.url("song-a", "VISIONOS");
    wait_until("song-a audible and TVHTML5 re-resolved ahead", || {
        let audible = h.latest_state().is_some_and(|s| s.audible);
        let refused = resolver
            .refusals()
            .iter()
            .any(|r| r.id.0 == "song-a" && r.url == song_a_visionos && r.at_byte == REFUSE_AT);
        let re_resolved = resolver
            .resolves_for("song-a")
            .iter()
            .any(|r| r.client == "TVHTML5");
        audible && refused && re_resolved
    })
    .await;

    // Seek past the refused cutoff (to 7.0 s).
    let target = Duration::from_secs(7);
    let before_seek = h.latest_state().unwrap().position;
    assert!(
        before_seek < Duration::from_secs(2),
        "should still be near start before seek: {before_seek:?}"
    );
    let before_seek_idx = h.states().len();
    h.actions.send(Action::SeekTo(target)).unwrap();

    // The engine hits the 403 gap on the seek, keeps the 7 s target, and reloads TVHTML5 at 7 s.
    wait_until("song-a reloads TVHTML5 at seek target", || {
        let tv_served = server.requests().iter().any(|r| {
            r.path.contains("id=song-a&c=TVHTML5") && r.range_end >= REFUSE_AT && r.status == 206
        });
        tv_served && find_reload(&h.states(), before_seek_idx, "song-a").is_some()
    })
    .await;

    let (load_at, resumed_at, resumed) =
        find_reload(&h.states(), before_seek_idx, "song-a").expect("seek reload cycle");
    assert!(
        resumed.position >= Duration::from_millis(6800)
            && resumed.position <= Duration::from_millis(7500),
        "must resume at the 7 s seek target, not 0 or {before_seek:?}: {:?}",
        resumed.position
    );
    let gap = resumed_at.saturating_duration_since(load_at);
    assert!(
        gap < Duration::from_millis(500),
        "reload gap too long: {gap:?}"
    );

    // Plays the remaining 3 s to the real end of the track (ListEnd::Restart loops back to 0 s).
    let after_resume_idx = h.states().len();
    wait_until("song-a plays to the end after seek reload", || {
        h.states()[after_resume_idx..].iter().any(|(_, s)| {
            s.current.as_ref().is_some_and(|t| t.id.0 == "song-a")
                && s.audible
                && s.position == Duration::ZERO
        })
    })
    .await;
    let played = resumed_at.elapsed();
    assert!(
        played >= Duration::from_millis(2400),
        "song-a ended too early after 7 s resume ({played:?}); expected ~3 s left"
    );

    h.quit().await;
}

/// A next song whose preloaded stream 403s at byte 262,144 while being prepared is noticed
/// immediately (`PreloadRefused`), told to the resolver with the exact byte, and replaced
/// with a working stream before the current song finishes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn preload_refused_midstream_is_replaced_before_next_track_plays() {
    let data = padded_frag_m4a();
    let len = data.len() as u64;
    let server = StreamServer::start(data, true, Some("song-b"));
    // song-a plays cleanly on TVHTML5; song-b starts on VISIONOS (403 at byte 262,144) so
    // the refusal happens while song-b is preloaded in the background.
    let resolver = Arc::new(
        FakeResolver::new(server.base.clone(), len)
            .with_initial_client("song-a", "TVHTML5")
            .with_initial_client("song-b", "VISIONOS"),
    );
    let h = Harness::start("midstream-preload", resolver.clone()).await;

    h.actions
        .send(Action::Play {
            tracks: vec![track("song-a"), track("song-b")],
            start: 0,
            radio: false,
        })
        .unwrap();

    // While song-a is still playing, song-b's preload hits 403 at byte 262,144, reports it
    // to the resolver, drops the refused preload, re-resolves song-b via TVHTML5, and
    // preloads the working TVHTML5 stream.
    let song_b_visionos = server.url("song-b", "VISIONOS");
    wait_until(
        "song-b preload refused and replaced while song-a plays",
        || {
            let refused = resolver
                .refusals()
                .iter()
                .any(|r| r.id.0 == "song-b" && r.url == song_b_visionos && r.at_byte == REFUSE_AT);
            let replaced = resolver
                .resolves_for("song-b")
                .iter()
                .any(|r| r.client == "TVHTML5");
            let preloaded_tv = server.requests().iter().any(|r| {
                r.path.contains("id=song-b&c=TVHTML5")
                    && r.range_end >= REFUSE_AT
                    && r.status == 206
            });
            refused && replaced && preloaded_tv
        },
    )
    .await;

    // All of that happened before song-b ever started playing.
    assert_eq!(
        h.latest_state().and_then(|s| s.current).map(|t| t.id.0),
        Some("song-a".to_string()),
        "song-b's refused preload must be replaced while song-a is still playing"
    );

    // Finish song-a and verify song-b joins and plays cleanly to the end on TVHTML5.
    h.actions
        .send(Action::SeekTo(Duration::from_millis(8500)))
        .unwrap();
    wait_until("song-b plays cleanly after song-a ends", || {
        h.latest_state()
            .is_some_and(|s| s.current.as_ref().is_some_and(|t| t.id.0 == "song-b") && s.audible)
    })
    .await;
    // Seek near the end of song-b so it finishes cleanly past byte 262,144 with no refusal
    // (ListEnd::Restart wraps back to song-a once song-b reaches EOF).
    h.actions
        .send(Action::SeekTo(Duration::from_millis(8500)))
        .unwrap();
    wait_until("song-b finishes cleanly and wraps back to song-a", || {
        h.latest_state()
            .is_some_and(|s| s.current.as_ref().is_some_and(|t| t.id.0 == "song-a") && s.audible)
    })
    .await;
    assert_eq!(
        resolver.refusals().len(),
        1,
        "no further refusals once song-b switched to TVHTML5"
    );

    h.quit().await;
}
