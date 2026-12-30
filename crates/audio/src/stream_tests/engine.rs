//! The engine end to end, on a null output: load, play, and the `Started` event.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::media::SHORT_READ_TIMEOUT;
use super::{engine_tmp, fixture, serve, src, wait_event};

/// Next can reach the controller before an event already queued by the engine.
/// A seek of the same load keeps its start. A replacement load or fade does not.
#[test]
fn queued_track_events_do_not_follow_a_replacement_load() {
    use crate::AudioEvent;

    let runtime = super::one_worker_rt();
    let (tx, rx) = std::sync::mpsc::channel();
    let engine = crate::AudioEngine::new_null_with_runtime_and_sink(
        engine_tmp(),
        runtime.handle().clone(),
        move |load, event| {
            let _ = tx.send((load, event));
        },
    );
    let started = || loop {
        let (load, event) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        if matches!(event, AudioEvent::OutputChanged(_)) {
            continue;
        }
        assert_eq!(event, AudioEvent::Started);
        assert!(engine.accepts_event(load, &event));
        return load;
    };
    engine.load(super::local("tone-10s.m4a"), Duration::ZERO);
    engine.play();
    let first = started();
    engine.seek(Duration::from_secs(1));
    assert!(engine.accepts_event(first, &AudioEvent::Started));
    // Load the same URL again. A check on the URL alone cannot tell these apart.
    engine.load(super::local("tone-10s.m4a"), Duration::ZERO);
    for late in [
        AudioEvent::Started,
        AudioEvent::Ended,
        AudioEvent::Joined,
        AudioEvent::Error(featherplay_core::failure::Failure::other("old")),
    ] {
        assert!(!engine.accepts_event(first, &late), "{late:?}");
    }
    assert!(engine.accepts_event(first, &AudioEvent::DeviceLost));
    assert!(engine.accepts_event(first, &AudioEvent::Buffering(false)));
    engine.play();
    let second = started();
    engine.crossfade_to(
        super::local("tone-10s-frag.m4a"),
        Duration::from_millis(200),
    );
    assert!(!engine.accepts_event(second, &AudioEvent::Ended));
    started();
}

#[test]
fn a_seek_supersedes_a_queued_end_but_the_next_end_still_arrives() {
    use crate::AudioEvent;

    let runtime = super::one_worker_rt();
    let (tx, rx) = std::sync::mpsc::channel();
    let engine = crate::AudioEngine::new_null_with_runtime_and_sink(
        engine_tmp(),
        runtime.handle().clone(),
        move |seq, event| {
            let _ = tx.send((seq, event));
        },
    );
    let receive = |want| loop {
        let (seq, event) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(!matches!(event, AudioEvent::Error(_)), "{event:?}");
        if event == want {
            break seq;
        }
    };
    let near_end = Duration::from_millis(9400);
    engine.load(super::local("tone-10s.m4a"), near_end);
    engine.play();
    let started = receive(AudioEvent::Started);
    let ended = receive(AudioEvent::Ended);
    assert!(engine.accepts_event(ended, &AudioEvent::Ended));
    engine.seek(near_end);
    assert!(engine.accepts_event(started, &AudioEvent::Started));
    assert!(!engine.accepts_event(ended, &AudioEvent::Ended));
    let again = receive(AudioEvent::Ended);
    assert!(engine.accepts_event(again, &AudioEvent::Ended));
}

/// On a slow link the engine plays from the first part of the download. The server sends
/// a third of the file and holds the rest back, so the start and a moving position can
/// only come before the download ends.
#[test]
fn engine_sounds_long_before_the_download_ends() {
    let data = fixture("tone-10s-frag.m4a");
    let third = data.len() as u64 / 3;
    let server = serve(data, 16 << 10, Duration::ZERO);
    // Every request stops at a third of the file and hangs there.
    server.log.stall.store(u32::MAX, Ordering::SeqCst);
    server.log.stall_at.store(third, Ordering::SeqCst);
    let engine = crate::AudioEngine::new_null(engine_tmp());
    let events = engine.events();
    engine.load(src(&server.url), Duration::ZERO);
    engine.play();
    wait_event(&events, Duration::from_secs(10), crate::AudioEvent::Started);
    let t = Instant::now();
    while engine.position() == Duration::ZERO {
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "started, but the position never moved"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// How a track is fetched ahead of its load.
#[derive(Clone, Copy, Debug)]
enum Ahead {
    /// Its head only, as for a track resolved ahead.
    Prefetch,
    /// Opened and decoding, as the next track.
    Preload,
}

impl Ahead {
    fn fetch(self, engine: &crate::AudioEngine, url: &str) {
        match self {
            Ahead::Prefetch => engine.prefetch(&src(url)),
            Ahead::Preload => engine.preload(src(url)),
        }
    }
}

/// A track fetched ahead, then loaded and played: how soon it starts after the load, and
/// whether the load made a request of its own. Each case has an engine and a server of its
/// own, on a thread named after it, and they run side by side.
#[test]
fn engine_starts_a_track_fetched_ahead_without_waiting() {
    struct Case {
        label: &'static str,
        /// The server's rate in bytes/s, and how long it takes to answer each request.
        rate: u64,
        delay: Duration,
        ahead: Ahead,
        /// From the fetch ahead to the load.
        then: Duration,
        /// How long to wait for `Started`, and the bound it must come within.
        wait: Duration,
        within: Duration,
        /// The only request is the one ahead (from byte 0): the load sent none.
        one_request: bool,
    }
    let ms = Duration::from_millis;
    let cases = [
        // The head is in memory before the load: it starts without the network.
        Case {
            label: "a prefetched stream starts without the network",
            rate: 1 << 20,
            delay: ms(1500),
            ahead: Ahead::Prefetch,
            then: ms(2500),
            wait: ms(3000),
            within: ms(300),
            one_request: true,
        },
        // A click on a song resolved just before it: its head is on its way. The load
        // waits for that response instead of sending a second request, which would start
        // later and come later (on a second connection, over the network). The head comes
        // ~300 ms after the load (well inside `HEAD_WAIT = 500 ms`); a request of its
        // own would take 800 ms.
        Case {
            label: "the load takes the head that is on its way",
            rate: 1 << 20,
            delay: ms(800),
            ahead: Ahead::Prefetch,
            then: ms(500),
            wait: ms(3000),
            within: ms(650),
            one_request: true,
        },
        // On a slow link (~5 s for the whole file) the head takes seconds to come in
        // whole: the load takes its request over and plays from its first bytes, as a
        // request of its own would.
        Case {
            label: "on a slow link the load takes the head request over",
            rate: 16 << 10,
            delay: Duration::ZERO,
            ahead: Ahead::Prefetch,
            then: ms(250),
            wait: ms(3000),
            within: ms(500),
            one_request: true,
        },
        // A head's answer that comes late (1.3 s, longer than a load waits for it) still
        // wins if it beats the request the load then sends of its own: the load never
        // comes later than it would have without the head. The head answers ~1.2 s after
        // the load; a request of its own would answer later.
        Case {
            label: "the load takes a late head if it answers first",
            rate: 1 << 20,
            delay: ms(1300),
            ahead: Ahead::Prefetch,
            then: ms(100),
            wait: ms(4000),
            within: ms(1600),
            one_request: false,
        },
        Case {
            label: "a preloaded stream starts at once",
            rate: 1 << 20,
            delay: ms(1000),
            ahead: Ahead::Preload,
            then: ms(2000),
            wait: ms(3000),
            within: ms(300),
            one_request: false,
        },
    ];
    std::thread::scope(|scope| {
        for case in &cases {
            std::thread::Builder::new()
                .name(case.label.into())
                .spawn_scoped(scope, move || {
                    let label = case.label;
                    let server = serve(fixture("tone-10s-frag.m4a"), case.rate, case.delay);
                    let engine = crate::AudioEngine::new_null(engine_tmp());
                    let events = engine.events();
                    case.ahead.fetch(&engine, &server.url);
                    // Start `then` once the prefetch/preload request has actually reached the
                    // server, so thread startup and TCP connect overhead under load cannot eat
                    // into the remaining delay or push the response past `HEAD_WAIT`.
                    let arrive_by = Instant::now() + Duration::from_secs(3);
                    while server.log.received.load(Ordering::SeqCst) == 0 {
                        assert!(
                            Instant::now() < arrive_by,
                            "{label}: {:?} request never reached the server",
                            case.ahead
                        );
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    std::thread::sleep(case.then);
                    let t = Instant::now();
                    engine.load(src(&server.url), Duration::ZERO);
                    engine.play();
                    wait_event(&events, case.wait, crate::AudioEvent::Started);
                    let started = t.elapsed();
                    if case.one_request {
                        let starts = server.log.starts.lock().unwrap().clone();
                        assert_eq!(starts, [0], "{label}: one request, the {:?}'s", case.ahead);
                    }
                    assert!(
                        started < case.within,
                        "{label}: Started after {started:?}, want under {:?}",
                        case.within
                    );
                })
                .unwrap();
        }
    });
}

/// A server that keeps its connections open between requests, as the stream servers do,
/// and counts them.
struct KeepAlive {
    url: String,
    connections: Arc<AtomicU32>,
    /// The paths asked for, in the order they were answered.
    answered: Arc<Mutex<Vec<String>>>,
}

impl KeepAlive {
    /// Waits until `n` requests are answered, and a moment more for the client to take
    /// the last answer in.
    fn wait_answered(&self, n: usize) {
        let t = Instant::now();
        while self.answered.lock().unwrap().len() < n {
            assert!(
                t.elapsed() < Duration::from_secs(5),
                "answer {n} never came"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Serves `data` to `Range` requests and an empty 204 to any other, as the stream servers'
/// `/generate_204`, each after `delay`.
fn serve_keep_alive(data: Vec<u8>, delay: Duration) -> KeepAlive {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/track.m4a", listener.local_addr().unwrap());
    let connections = Arc::new(AtomicU32::new(0));
    let answered = Arc::new(Mutex::new(Vec::new()));
    let data = Arc::new(data);
    let (count, log) = (connections.clone(), answered.clone());
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(conn) = conn else { return };
            count.fetch_add(1, Ordering::SeqCst);
            let (data, log) = (data.clone(), log.clone());
            std::thread::spawn(move || keep_answering(conn, &data, &log, delay));
        }
    });
    KeepAlive {
        url,
        connections,
        answered,
    }
}

fn keep_answering(mut conn: TcpStream, data: &[u8], log: &Mutex<Vec<String>>, delay: Duration) {
    let mut reader = BufReader::new(conn.try_clone().unwrap());
    loop {
        let mut path = None;
        let mut range = None;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                // The client closed the connection.
                return;
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if path.is_none() {
                // `GET /track.m4a HTTP/1.1`
                path = line.split(' ').nth(1).map(str::to_owned);
            } else if let Some(v) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                let (a, b) = v.split_once('-').unwrap();
                range = Some((a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap()));
            }
        }
        std::thread::sleep(delay);
        log.lock().unwrap().push(path.unwrap_or_default());
        let sent = match range {
            Some((a, b)) => {
                let b = b.min(data.len() - 1);
                let head = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/mp4\r\n\
                     Content-Length: {}\r\nContent-Range: bytes {a}-{b}/{}\r\n\r\n",
                    b - a + 1,
                    data.len()
                );
                conn.write_all(head.as_bytes())
                    .and_then(|()| conn.write_all(&data[a..=b]))
            }
            None => conn.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n"),
        };
        if sent.is_err() {
            return;
        }
    }
}

/// A click on a song that isn't resolved yet: while its resolve runs, the app has the
/// engine open a connection to the server the stream will likely come from. The stream's
/// first request then goes over it instead of opening its own (~100 ms over TLS).
#[test]
fn engine_load_uses_the_connection_opened_ahead() {
    let server = serve_keep_alive(fixture("tone-10s-frag.m4a"), Duration::ZERO);
    let engine = crate::AudioEngine::new_null(engine_tmp());
    let events = engine.events();
    // The server alone, as the app names it.
    engine.connect(server.url.trim_end_matches("/track.m4a"));
    server.wait_answered(1);
    engine.load(src(&server.url), Duration::ZERO);
    engine.play();
    wait_event(&events, Duration::from_secs(3), crate::AudioEvent::Started);
    assert_eq!(
        *server.answered.lock().unwrap(),
        ["/generate_204", "/track.m4a"]
    );
    assert_eq!(
        server.connections.load(Ordering::SeqCst),
        1,
        "the stream's request opened no connection"
    );
}

/// Clicks in a row each ask for a connection: the one on its way or waiting in the pool
/// serves them all, and no second one opens.
#[test]
fn engine_opens_no_second_connection_ahead() {
    // Each answer takes 300 ms, so the second call comes while the first is on its way.
    let server = serve_keep_alive(Vec::new(), Duration::from_millis(300));
    let engine = crate::AudioEngine::new_null(engine_tmp());
    engine.connect(&server.url);
    engine.connect(&server.url);
    server.wait_answered(1);
    // The connection waits in the pool now: the next call's request goes over it.
    engine.connect(&server.url);
    server.wait_answered(2);
    assert_eq!(
        server.answered.lock().unwrap().len(),
        2,
        "the second call sent nothing"
    );
    assert_eq!(server.connections.load(Ordering::SeqCst), 1);
}

/// A 429 can arrive just before the song changes. The incoming voice
/// reports it without issuing another request. A later Play can retry.
#[test]
fn a_rate_limit_just_before_a_fade_waits_for_play() {
    use crate::AudioEvent;
    use featherplay_core::failure::FailKind;

    for ahead in [Ahead::Prefetch, Ahead::Preload] {
        let server = serve(fixture("tone-10s-frag.m4a"), 1 << 20, Duration::ZERO);
        let engine = crate::AudioEngine::new_null(engine_tmp());
        let events = engine.events();
        server.log.limited.store(true, Ordering::SeqCst);
        ahead.fetch(&engine, &server.url);
        let until = Instant::now() + Duration::from_secs(3);
        while server.log.starts.lock().unwrap().is_empty() {
            assert!(Instant::now() < until, "no {ahead:?} request");
            std::thread::sleep(Duration::from_millis(5));
        }
        // Give the reply time to arrive before loading the song.
        assert!(events.recv_timeout(Duration::from_millis(200)).is_err());
        engine.crossfade_to(src(&server.url), Duration::from_millis(300));
        let event = events.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(matches!(event, AudioEvent::Error(e) if e.kind == FailKind::RateLimited));
        assert_eq!(*server.log.starts.lock().unwrap(), [0], "{ahead:?}");
        server.log.limited.store(false, Ordering::SeqCst);
        engine.load(src(&server.url), Duration::ZERO);
        engine.play();
        wait_event(&events, Duration::from_secs(3), AudioEvent::Started);
        assert_eq!(*server.log.starts.lock().unwrap(), [0, 0]);
    }
}

/// A restored track's preload and a newly resolved track's prefetch both report
/// an expired URL before the app tries to play it.
#[test]
fn engine_reports_a_refused_preload_or_prefetch() {
    for ahead in [Ahead::Preload, Ahead::Prefetch] {
        let server = serve(vec![42], 1 << 20, Duration::ZERO);
        server.log.refuse.store(u32::MAX, Ordering::SeqCst);
        let engine = crate::AudioEngine::new_null(engine_tmp());
        let events = engine.events();
        let url = format!("{}?c=WEB_EMBEDDED_PLAYER", server.url);
        ahead.fetch(&engine, &url);
        let event = events.recv_timeout(Duration::from_secs(3));
        assert_eq!(
            event,
            Ok(crate::AudioEvent::PreloadRefused { url, at_byte: 0 }),
            "{ahead:?}"
        );
    }
}

/// Serve the first few seconds of the ten-second fixture, stall, then refuse the retry.
fn refused_partway(seconds: u64) -> (crate::AudioEngine, String, u64) {
    let data = fixture("tone-10s-frag.m4a");
    let at = data.len() as u64 * seconds / 10;
    let server = serve(data, 1 << 20, Duration::ZERO);
    server.log.stall.store(1, Ordering::SeqCst);
    server.log.stall_at.store(at, Ordering::SeqCst);
    server.log.refuse_from.store(at, Ordering::SeqCst);
    let engine = crate::AudioEngine::new_null_with_read_timeout(engine_tmp(), SHORT_READ_TIMEOUT);
    (engine, format!("{}?c=VISIONOS", server.url), at)
}

/// A preloaded stream whose server stops serving it partway (2026-12-14: visionOS URLs
/// refused from byte 262144) says so with the byte as the download stops, so the app
/// resolves it again before the song reaches the gap. The gap is well past the voice's
/// 1.5 s ring: its decoder, waiting on a full ring, never gets there by itself.
#[test]
fn engine_reports_a_preload_refused_past_its_ring() {
    let (engine, url, at) = refused_partway(5);
    let events = engine.events();
    engine.preload(src(&url));
    let event = events.recv_timeout(Duration::from_secs(5));
    assert_eq!(
        event,
        Ok(crate::AudioEvent::PreloadRefused { url, at_byte: at })
    );
}

/// The playing track's stream refused partway is told twice: ahead as its download stops
/// (the app gets a new URL meanwhile), then once the decoder reaches the gap, with the
/// position the sound is at then (it played on meanwhile).
#[test]
fn engine_tells_a_refusal_ahead_then_where_the_sound_stopped() {
    let (engine, url, at) = refused_partway(3);
    let events = engine.events();
    engine.load(src(&url), Duration::ZERO);
    engine.play();
    let ahead = crate::AudioEvent::RefusedAhead {
        url: url.clone(),
        at_byte: at,
    };
    let to_gap = wait_event(&events, Duration::from_secs(5), ahead);
    let stopped = wait_event(
        &events,
        Duration::from_secs(10),
        crate::AudioEvent::Refused { url, at_byte: at },
    );
    let position = engine.position();
    assert!(
        position >= Duration::from_millis(500),
        "told ahead after {to_gap:?}, stopped {stopped:?} later at {position:?}"
    );
}

/// A seek into a part of the stream the server refuses keeps the seek's position: the
/// app's new stream goes on from there, not from where the sound was.
#[test]
fn engine_keeps_a_refused_seeks_position() {
    let (engine, url, at) = refused_partway(3);
    let events = engine.events();
    engine.load(src(&url), Duration::ZERO);
    engine.play();
    let ahead = crate::AudioEvent::RefusedAhead {
        url: url.clone(),
        at_byte: at,
    };
    wait_event(&events, Duration::from_secs(5), ahead);
    let to = Duration::from_secs(8);
    engine.seek(to);
    wait_event(
        &events,
        Duration::from_secs(5),
        crate::AudioEvent::Refused { url, at_byte: at },
    );
    assert_eq!(engine.position(), to);
    // Told once: the decoder's end of its bytes after the seek isn't told again.
    let deadline = Instant::now() + Duration::from_secs(3);
    while let Some(left) = deadline.checked_duration_since(Instant::now())
        && let Ok(event) = events.recv_timeout(left)
    {
        assert!(
            !matches!(
                event,
                crate::AudioEvent::Refused { .. }
                    | crate::AudioEvent::Error(_)
                    | crate::AudioEvent::Ended
            ),
            "after refusal: {event:?}"
        );
    }
}

#[test]
fn engine_seek_into_the_undownloaded_part_plays_on() {
    let data = fixture("tone-10s-frag.m4a");
    let len = data.len();
    // ~2.6 s for the whole file. A target this close is waited for (a jump costs more).
    let server = serve(data, 32 << 10, Duration::ZERO);
    let t = Instant::now();
    let engine = crate::AudioEngine::new_null(engine_tmp());
    let events = engine.events();
    engine.load(src(&server.url), Duration::ZERO);
    engine.play();
    wait_event(&events, Duration::from_secs(3), crate::AudioEvent::Started);
    engine.seek(Duration::from_secs(8));
    assert_eq!(engine.position(), Duration::from_secs(8));
    // The stall shows as buffering, then the last 2 s play to the end.
    wait_event(
        &events,
        Duration::from_secs(3),
        crate::AudioEvent::Buffering(true),
    );
    // Shown on a failure: how fast the server really sent, as the time to `Ended` grows
    // if it falls behind (`answer` keeps its average when its sleeps run long).
    let (sent, s) = (server.log.sent.load(Ordering::SeqCst), t.elapsed());
    eprintln!(
        "at the stall: the server had sent {sent} of {len} bytes in {:.2} s, {:.1} KiB/s of 32",
        s.as_secs_f64(),
        sent as f64 / 1024.0 / s.as_secs_f64()
    );
    let ended = wait_event(&events, Duration::from_secs(7), crate::AudioEvent::Ended);
    assert!(
        ended > Duration::from_millis(1500),
        "Ended {ended:?} after the seek"
    );
}

#[test]
fn engine_reports_a_stream_that_stays_stalled() {
    let data = fixture("tone-10s-frag.m4a");
    let half = data.len() as u64 / 2;
    let server = serve(data, 1 << 20, Duration::ZERO);
    server.log.stall.store(u32::MAX, Ordering::SeqCst);
    server.log.stall_at.store(half, Ordering::SeqCst);
    let engine = crate::AudioEngine::new_null_with_read_timeout(engine_tmp(), SHORT_READ_TIMEOUT);
    let events = engine.events();
    engine.load(src(&server.url), Duration::ZERO);
    engine.play();
    let t = Instant::now();
    let limit = Duration::from_secs(20);
    loop {
        match events.recv_timeout(limit.saturating_sub(t.elapsed())) {
            Ok(crate::AudioEvent::Error(e)) => {
                assert_eq!(e.kind, featherplay_core::failure::FailKind::Network);
                break;
            }
            Ok(crate::AudioEvent::Ended) => panic!("half a file ended as if whole"),
            Ok(_) => {}
            Err(_) => panic!("no error within {limit:?}: the stalled stream hung"),
        }
    }
}

/// Playing on a speaker: the mix waits for a listener, then goes to it as sound, and the
/// device takes over again with the track where it was.
#[test]
fn engine_plays_to_a_speakers_listener_once_it_listens() {
    let engine = crate::AudioEngine::new_null(engine_tmp());
    let out = crate::RemoteOut::new();
    engine.play_to(Some(out.clone()), false);
    engine.load(super::local("tone-10s.m4a"), Duration::ZERO);
    engine.play();
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(
        engine.position(),
        Duration::ZERO,
        "the mix stands still with nobody listening"
    );
    let mut rx = out.listen();
    let t = Instant::now();
    let mut loud = false;
    while !loud {
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "no sound reached the listener"
        );
        match rx.try_recv() {
            Ok(chunk) => {
                assert_eq!(chunk.len() % 4, 0, "whole stereo frames of 16-bit samples");
                loud = chunk
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .any(|s| i16::from_le_bytes(*s).unsigned_abs() > 1000);
            }
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    assert!(engine.position() > Duration::ZERO);
    engine.play_to(None, false);
    let at = engine.position();
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        engine.position() > at,
        "the device plays on from where the speaker was"
    );
}

/// Paused on a speaker: once the output stops, nothing more is sent (no silence every
/// step), and the play sends the music again on the same listener.
#[test]
fn engine_sends_nothing_to_a_speaker_while_paused() {
    let engine = crate::AudioEngine::new_null(engine_tmp());
    let out = crate::RemoteOut::new();
    engine.play_to(Some(out.clone()), false);
    engine.load(super::local("tone-10s.m4a"), Duration::ZERO);
    let mut rx = out.listen();
    engine.play();
    let t = Instant::now();
    while engine.position() == Duration::ZERO {
        assert!(t.elapsed() < Duration::from_secs(10), "it never played");
        while rx.try_recv().is_ok() {}
        std::thread::sleep(Duration::from_millis(10));
    }
    engine.pause();
    // Past `STOP_AFTER` (200 ms in tests) the output has stopped; drain what came before.
    std::thread::sleep(Duration::from_millis(500));
    while rx.try_recv().is_ok() {}
    std::thread::sleep(Duration::from_millis(400));
    assert!(rx.try_recv().is_err(), "nothing is sent while paused");
    assert!(out.listening(), "the speaker's connection stays");
    let at = engine.position();
    engine.play();
    let t = Instant::now();
    while rx.try_recv().is_err() {
        assert!(
            t.elapsed() < Duration::from_secs(5),
            "the play sent nothing"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(200));
    while rx.try_recv().is_ok() {}
    assert!(engine.position() > at, "the music goes on from the pause");
}
