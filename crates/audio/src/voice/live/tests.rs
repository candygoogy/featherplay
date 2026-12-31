use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
    mpsc,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

const FRAMES: u64 = 216 * 1024;

// Synthetic stereo silence, made with ffmpeg -f lavfi -i anullsrc=r=44100:cl=stereo
// -frames:a 215 -c:a aac -movflags +empty_moov+default_base_moof+frag_keyframe
// -fflags +bitexact -flags:a +bitexact station.m4a
fn part(seq: u64) -> Fragment {
    let mut bytes = include_bytes!("../../../tests/fixtures/station.m4a").to_vec();
    let at = bytes.windows(4).position(|w| w == b"tfdt").unwrap() + 8;
    bytes[at..at + 8].copy_from_slice(&(seq * FRAMES).to_be_bytes());
    Fragment {
        seq,
        head: seq,
        bytes,
    }
}

#[test]
fn short_broadcast_boundary_still_requires_an_exact_successor() {
    // Limit the fixture's track run to the 212 packets seen on Sky News.
    let mut fragment = part(0).bytes;
    let at = fragment.windows(4).position(|w| w == b"trun").unwrap() + 8;
    fragment[at..at + 4].copy_from_slice(&212u32.to_be_bytes());
    let mut decoder = aac::Aac::default();
    let pcm = decoder.decode(fragment.clone()).unwrap();
    assert_eq!(pcm.len(), 212 * 1024 * 2);
    assert_eq!(decoder.decode(part(1).bytes), Err(Fault::Gap));

    fragment[at..at + 4].copy_from_slice(&100u32.to_be_bytes());
    assert_eq!(
        aac::Aac::default().decode(fragment),
        Err(Fault::Unsupported)
    );
}

fn station() -> VoiceShared {
    let mut v = VoiceShared::new(1, String::new());
    v.station = true;
    v
}

fn requested(url: &Url) -> Option<u64> {
    url.query_pairs()
        .find(|(k, _)| k == "sq")
        .map(|(_, n)| n.parse().unwrap())
}

fn address() -> Address {
    (
        Url::parse("https://example.invalid/radio").unwrap(),
        SystemTime::now() + Duration::from_secs(300),
    )
}

#[tokio::test(start_paused = true)]
async fn opening_uses_adjacent_history_once_or_falls_back_to_the_edge() {
    for contiguous in [true, false] {
        let v = station();
        let (tx, rx) = mpsc::channel();
        let mut requests = Vec::new();
        let start = Instant::now();
        let fetch = async |url: Url| {
            let seq = requested(&url);
            requests.push(seq);
            match seq {
                None => Ok(part(10)),
                Some(11) if !contiguous => Ok(part(11)),
                _ => Err(Fault::Stop(LiveState::NoLongerLive)),
            }
        };
        let prior = async |_: Url, edge: u64| {
            assert_eq!(edge, 10);
            let mut older = part(if contiguous { 8 } else { 1 });
            older.seq = 8;
            older.head = 10;
            Some([older, part(9)])
        };
        let resolve: LiveSource = Box::new(|| Box::pin(async { Ok(address()) }));
        let mut ready = None;
        let end = tokio::select! {
            result = listen(&v, &tx, resolve, LiveCursor::default(), fetch, prior) => result,
            () = async {
                loop {
                    sleep(Duration::from_millis(100)).await;
                    if rx.try_iter().any(|m| matches!(m, Msg::Ready { .. })) {
                        assert!(ready.replace(start.elapsed()).is_none());
                        assert_eq!(v.write.load(Ordering::Acquire), 4 * FRAMES);
                    }
                    v.read.store(v.write.load(Ordering::Acquire), Ordering::Release);
                }
            } => unreachable!(),
            () = sleep(Duration::from_secs(20)) => panic!("reader stalled"),
        };
        assert_eq!(end, LiveState::NoLongerLive);
        if contiguous {
            assert!(ready.unwrap() < Duration::from_secs(1));
            assert_eq!(requests, [None, Some(11)]);
            assert_eq!(v.write.load(Ordering::Acquire), 6 * FRAMES);
        } else {
            assert!(ready.unwrap() >= Duration::from_secs(6));
            assert_eq!(requests, [None, Some(11), Some(12)]);
        }
    }
}

async fn consume(v: &VoiceShared) {
    loop {
        sleep(Duration::from_secs(1)).await;
        let read = v.read.load(Ordering::Relaxed);
        let buffered = v.write.load(Ordering::Acquire) - read;
        assert!(buffered <= 12 * SAMPLES);
        v.read
            .store(read + buffered.min(SAMPLES), Ordering::Release);
    }
}

#[tokio::test(start_paused = true)]
async fn reconnect_at_the_same_edge_writes_each_fragment_once() {
    let v = station();
    let (tx, _) = mpsc::channel();
    let mut requests = Vec::new();
    let fetch = async |url: Url| {
        requests.push(requested(&url));
        match requests.len() {
            1 => Ok(part(40)),
            2 | 5 => Ok(part(41)),
            3 | 4 => Err(Fault::Refresh),
            6 => Ok(part(42)),
            _ => Err(Fault::Stop(LiveState::NoLongerLive)),
        }
    };
    let resolve: LiveSource = Box::new(|| Box::pin(async { Ok(address()) }));
    let end = tokio::select! {
        state = listen(&v, &tx, resolve, LiveCursor::default(), fetch, async |_, _| None) => state,
        () = sleep(Duration::from_secs(60)) => panic!("reader stalled"),
        () = consume(&v) => unreachable!(),
    };
    assert_eq!(end, LiveState::NoLongerLive);
    assert_eq!(
        requests,
        [None, Some(41), Some(42), Some(42), None, Some(42), Some(43)]
    );
    assert_eq!(v.write.load(Ordering::Acquire), 3 * FRAMES * 2);
}

#[tokio::test(start_paused = true)]
async fn reconnect_behind_the_edge_neither_replays_audio_nor_refills_retries() {
    for (edge, recovers) in [(40, true), (40, false), (39, true)] {
        let v = station();
        let (tx, _) = mpsc::channel();
        let mut attempts = 0;
        let fetch = async |url: Url| match requested(&url) {
            None => Ok(Fragment {
                head: 41,
                ..part(edge)
            }),
            Some(seq @ 40..=41) => Ok(part(seq)),
            Some(42) => {
                attempts += 1;
                assert!(attempts <= 4, "overlap replenished the retry budget");
                if recovers && attempts == 3 {
                    Ok(part(42))
                } else {
                    Err(Fault::Refresh)
                }
            }
            Some(43) => Err(Fault::Stop(LiveState::NoLongerLive)),
            other => panic!("unexpected request {other:?}"),
        };
        let resolve: LiveSource = Box::new(|| Box::pin(async { Ok(address()) }));
        let end = tokio::select! {
            state = listen(&v, &tx, resolve, LiveCursor::default(), fetch, async |_, _| None) => state,
            () = sleep(Duration::from_secs(90)) => panic!("reader stalled"),
            () = consume(&v) => unreachable!(),
        };
        if recovers {
            assert_eq!((attempts, end), (3, LiveState::NoLongerLive));
            assert_eq!(v.write.load(Ordering::Acquire), (43 - edge) * FRAMES * 2);
        } else {
            assert_eq!((attempts, end), (4, LiveState::Unavailable));
            assert_eq!(v.write.load(Ordering::Acquire), (42 - edge) * FRAMES * 2);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn resume_skips_overlapping_history_but_accepts_a_new_station_or_clock() {
    // Drop the reader after the first two commits, with the live edge
    // fetched but still waiting for room. No samples leave this ring.
    async fn open(cursor: LiveCursor, edge: u64, origin: u64) -> u64 {
        let v = station();
        let (tx, _) = mpsc::channel();
        let resolve: LiveSource = Box::new(|| Box::pin(async { Ok(address()) }));
        let mark = cursor.clone();
        let fetch = async |url| {
            let seq = requested(&url).unwrap_or(edge);
            let mut f = part(seq - origin);
            f.seq = seq;
            f.head = seq;
            Ok(f)
        };
        let prior = async |_, n| Some([part(n - 2), part(n - 1)]);
        tokio::select! {
            end = listen(&v, &tx, resolve, cursor, fetch, prior) => panic!("early stop {end:?}"),
            () = sleep(Duration::from_secs(7)) => {}
        }
        assert_eq!(v.write.load(Ordering::Acquire), 4 * FRAMES);
        mark.0.lock_or_recover().recent[0].unwrap().seq
    }

    let mut previous = None;
    let id = TrackId("a".into());
    let first = LiveCursor::resume(&mut previous, id.clone());
    assert_eq!(open(first, 42, 0).await, 41);
    for (name, edge, origin, committed) in [
        ("a", 40, 0, 43),  // lagging edge, resume at 42
        ("a", 40, 40, 41), // lagging sequence, new clock
        ("a", 41, 0, 43),  // unchanged edge, resume at 42
        ("a", 42, 0, 43),  // both earlier fragments overlap
        ("a", 43, 0, 44),  // one overlaps
        ("a", 44, 0, 43),  // both fresh, fast start
        ("b", 41, 0, 40),  // another station has its own clock
        ("a", 41, 41, 42), // sequence reused after restart
    ] {
        let cursor = LiveCursor::resume(&mut previous.clone(), TrackId(name.into()));
        assert_eq!(open(cursor, edge, origin).await, committed);
    }

    let cursor = LiveCursor::resume(&mut previous, id);
    let mut attempts = 0;
    let (tx, _) = mpsc::channel();
    let end = listen(
        &station(),
        &tx,
        Box::new(|| Box::pin(async { Ok(address()) })),
        cursor,
        async |url| match requested(&url) {
            None => Ok(part(41)),
            Some(42) => Ok(part(42)), // staged, then dropped on refresh
            Some(n) => {
                assert_eq!(n, 43);
                attempts += 1;
                assert!(attempts <= 4, "stale edge replenished the retry budget");
                Err(Fault::Refresh)
            }
        },
        async |_, _| panic!("history would overlap"),
    )
    .await;
    assert_eq!((attempts, end), (4, LiveState::Unavailable));
}

#[tokio::test(start_paused = true)]
async fn paced_fragments_survive_a_slow_read_cut_gap_restart_and_end() {
    use LiveState::*;
    let v = station();
    let (tx, rx) = mpsc::channel();
    let count = Arc::new(AtomicUsize::new(0));
    let calls = count.clone();
    let resolve: LiveSource = Box::new(move || {
        let n = calls.fetch_add(1, Ordering::Relaxed);
        Box::pin(async move {
            let mut addr = address();
            // The very first address must be replaced before its next read.
            if n == 0 {
                addr.1 = SystemTime::now() + PERIOD;
            }
            Ok(addr)
        })
    });
    let mut seen = Vec::new();
    let mut times = Vec::new();
    let start = Instant::now();
    let fetch = async |url: Url| {
        let seq = requested(&url);
        seen.push(seq);
        times.push(start.elapsed().as_secs());
        match seen.len() {
            1 => Ok(part(40)),
            2 => Err(Fault::Cut),
            3 => {
                sleep(Duration::from_secs(3)).await;
                Ok(part(41))
            }
            4 => Ok(part(42)),
            5 => Ok(part(45)), // gap
            6 => Ok(part(50)),
            7 => Ok(part(51)),
            8 => {
                let mut reset = part(0);
                reset.seq = 52;
                reset.head = 52;
                Ok(reset)
            }
            9 => Ok(part(1)),
            10 => Ok(part(2)),
            11 => Err(Fault::Stop(NoLongerLive)),
            _ => panic!("continued after end"),
        }
    };
    let end = tokio::select! {
        state = listen(&v, &tx, resolve, LiveCursor::default(), fetch, async |_, _| None) => state,
        () = sleep(Duration::from_secs(80)) => panic!("reader stalled"),
        () = consume(&v) => unreachable!(),
    };
    assert_eq!(end, NoLongerLive);
    assert_eq!(count.load(Ordering::Relaxed), 4);
    assert_eq!(
        seen,
        [
            None,
            Some(41),
            Some(41),
            Some(42),
            Some(43),
            None,
            Some(51),
            Some(52),
            None,
            Some(2),
            Some(3)
        ]
    );
    assert_eq!(&times[..3], &[0, 6, 7]);
    assert_eq!(v.write.load(Ordering::Acquire), 7 * FRAMES * 2);
    let mut ready = 0;
    let states: Vec<_> = rx
        .try_iter()
        .filter_map(|m| match m {
            Msg::Live { state, .. } => Some(state),
            Msg::Ready { .. } => {
                ready += 1;
                None
            }
            _ => None,
        })
        .collect();
    assert_eq!(ready, 1);
    assert!(states.contains(&WeakNetwork));
    assert_eq!(states.iter().filter(|&&s| s == Reconnecting).count(), 3);
    assert_eq!(states.last(), Some(&Live));
}

#[tokio::test(start_paused = true)]
async fn no_response_has_a_retry_limit_and_changed_delivery_stops_at_once() {
    let resolve = || -> LiveSource { Box::new(|| Box::pin(async { Ok(address()) })) };
    let (tx, _) = mpsc::channel();
    let mut attempts = 0;
    let end = listen(
        &station(),
        &tx,
        resolve(),
        LiveCursor::default(),
        async |_| {
            attempts += 1;
            Err(Fault::Cut)
        },
        async |_, _| None,
    )
    .await;
    assert_eq!((attempts, end), (4, LiveState::Offline));
    let end = listen(
        &station(),
        &tx,
        resolve(),
        LiveCursor::default(),
        async |_| {
            attempts += 1;
            Ok(Fragment {
                seq: 1,
                head: 1,
                bytes: vec![0; 64],
            })
        },
        async |_, _| None,
    )
    .await;
    assert_eq!((attempts, end), (5, LiveState::Unavailable));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pause_closes_an_unfinished_body_and_resume_opens_at_the_edge() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("http://{}/radio", listener.local_addr().unwrap())).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let audio = crate::AudioEngine::new_null_with_runtime_and_sink(
        dir.path(),
        tokio::runtime::Handle::current(),
        |_, _| {},
    );
    let start = || {
        let url = url.clone();
        audio.load_live(
            TrackId("a".into()),
            Box::new(move || {
                let url = url.clone();
                Box::pin(async move { Ok((url, address().1)) })
            }),
        );
        audio.play();
    };
    let test = async {
        for _ in 0..2 {
            start();
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut first = [0; 16];
            socket.read_exact(&mut first).await.unwrap();
            assert!(first.starts_with(b"GET /radio HTTP/"));
            let mut tail = Vec::new();
            while !tail.ends_with(b"\r\n\r\n") {
                tail.push(socket.read_u8().await.unwrap());
            }
            socket.write_all(b"HTTP/1.1 200 OK\r\nX-Sequence-Num: 10\r\nX-Head-Seqnum: 10\r\nContent-Length: 8192\r\n\r\npartial").await.unwrap();
            sleep(Duration::from_millis(40)).await;
            audio.pause();
            let closed = timeout(Duration::from_secs(1), socket.read_u8())
                .await
                .unwrap()
                .unwrap_err();
            assert!(matches!(
                closed.kind(),
                std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset
            ));
        }
    };
    timeout(Duration::from_secs(4), test).await.unwrap();
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}
