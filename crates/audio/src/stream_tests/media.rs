//! A stream opened and decoded over the throttled server: first audio, seeks, the head in
//! memory, a server that ignores `Range`, the ad gate and stalls.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use featherplay_core::failure::Failure;

use super::{Env, env, env_with_read_timeout, fixture, local, serve, src};
use crate::decoder::Decoder;
use crate::head;

/// Decodes to the end; returns the seconds of audio.
fn drain(dec: &mut Decoder) -> f64 {
    let per_s = dec.sample_rate().get() as f64 * dec.channels().get() as f64;
    dec.by_ref().count() as f64 / per_s
}

/// At 16 KiB/s the MP4 would take ~5 s to download and the WebM ~9 s.
#[track_caller]
pub(super) fn first_audio(env: &Env, name: &str, mime: &str) -> Decoder {
    let data = fixture(name);
    let len = data.len() as u64;
    let server = serve(data, 16 << 10, Duration::ZERO);
    let t = Instant::now();
    let (media, n, _) = env.open(&server.url);
    assert_eq!(n, len);
    let mut dec = Decoder::open(media, n, mime).expect("decoder");
    dec.next().expect("a first sample");
    let first = t.elapsed();
    let sent = server.log.sent.load(Ordering::SeqCst);
    assert!(
        first < Duration::from_millis(1500),
        "first sample after {first:?}"
    );
    assert!(
        sent < len / 3,
        "{sent} of {len} bytes sent before the first sample"
    );
    dec
}

/// The readers set memory aside for the sizes and counts the file gives. One damaged field
/// each: the song fails or ends early, where a request the system can't meet would end the
/// process (this test's included).
#[test]
fn a_damaged_size_or_count_costs_the_song_alone() {
    const WEBM: &str = "audio/webm; codecs=\"opus\"";
    const MP4: &str = "audio/mp4";
    const MOST: &[u8] = &[0xFF; 4];
    let env = env();
    for (name, mime, at, damage, refused) in [
        ("tone-10s.webm", WEBM, 145_148, &[0x01][..], false),
        ("tone-10s-frag.m4a", MP4, 43_596, MOST, false),
        ("tone-10s.m4a", MP4, 583, MOST, true),
        ("tone-10s.m4a", MP4, 551, MOST, true),
        ("tone-10s.m4a", MP4, 615, MOST, true),
        ("tone-10s.m4a", MP4, 2_359, MOST, true),
    ] {
        let mut data = fixture(name);
        data[at..at + damage.len()].copy_from_slice(damage);
        let server = serve(data, 1 << 20, Duration::ZERO);
        let (media, len, _) = env.open(&server.url);
        match Decoder::open(media, len, mime) {
            Ok(mut dec) => {
                let secs = drain(&mut dec);
                assert!(!refused && secs < 9.9, "{name} at {at}: {secs} s");
            }
            Err(e) => assert!(refused && e.contains("sample table"), "{name} at {at}: {e}"),
        }
    }
}

#[test]
fn first_audio_long_before_the_download_ends() {
    let env = env();
    let mut dec = first_audio(&env, "tone-10s-frag.m4a", "audio/mp4");
    let secs = drain(&mut dec);
    assert!((secs - 10.0).abs() < 0.1, "{secs} s decoded");
}

#[test]
fn seek_ahead_fetches_the_target_instead_of_waiting() {
    let data = fixture("tone-10s-frag.m4a");
    let server = serve(data, 16 << 10, Duration::ZERO);
    let env = env();
    let (mut media, n, _) = env.open(&server.url);
    // As if the file were large: a jump this far ahead is a new `Range` request.
    media.set_jump_ahead(0);
    let mut dec = Decoder::open(media, n, "audio/mp4").expect("decoder");
    let t = Instant::now();
    dec.try_seek(Duration::from_millis(8500)).expect("seek");
    dec.next().expect("a sample after the seek");
    let took = t.elapsed();
    // Reading through to 8.5 s at 16 KB/s would take ~4 s.
    assert!(took < Duration::from_millis(1500), "seek took {took:?}");
    let starts = server.log.starts.lock().unwrap().clone();
    assert!(
        starts.iter().any(|&s| s > n / 2),
        "no request near the target: {starts:?}"
    );
    let left = drain(&mut dec);
    assert!(
        (left - 1.5).abs() < 0.1,
        "{left} s left after seeking to 8.5 s"
    );
    // Back before the jump: the hole it left is fetched, never read as garbage.
    dec.try_seek(Duration::from_secs(1)).expect("seek back");
    let left = drain(&mut dec);
    assert!(
        (left - 9.0).abs() < 0.1,
        "{left} s left after seeking back to 1 s"
    );
}

#[test]
fn seek_back_and_past_the_end() {
    let data = fixture("tone-10s-frag.m4a");
    let server = serve(data, 1 << 20, Duration::ZERO);
    let env = env();
    let mut dec = env.decoder(&server.url, "audio/mp4");
    dec.try_seek(Duration::from_secs(6)).expect("seek");
    dec.next().unwrap();
    dec.try_seek(Duration::from_millis(2250))
        .expect("seek back");
    let left = drain(&mut dec);
    assert!(
        (left - 7.75).abs() < 0.1,
        "{left} s left after seeking to 2.25 s"
    );
    dec.try_seek(Duration::from_secs(30))
        .expect("seek past the end");
    assert_eq!(dec.next(), None);
    // So far that its samples can't be counted: the end as well.
    dec.try_seek(Duration::from_secs(1 << 48))
        .expect("seek far past the end");
    assert_eq!(dec.next(), None);
    dec.try_seek(Duration::ZERO).expect("seek to the start");
    let all = drain(&mut dec);
    assert!((all - 10.0).abs() < 0.1, "{all} s after seeking to 0");
}

#[test]
fn unfragmented_local_file_plays_and_seeks() {
    let env = env();
    let mut dec = env.decoder(&local("tone-10s.m4a").url, "audio/mp4");
    dec.try_seek(Duration::from_secs(9)).expect("seek");
    let left = drain(&mut dec);
    assert!(
        (left - 1.0).abs() < 0.1,
        "{left} s left after seeking to 9 s"
    );
}

/// Mono AAC: symphonia's MP4 reader sets no channel count for AAC and its decoder's
/// parameters keep that, so the count comes from the decoded audio, or a mono stream would
/// play as stereo frames, at twice the speed. `tone-3s-mono.m4a` is
/// `ffmpeg -f lavfi -i sine=frequency=440:duration=3:sample_rate=44100 -ac 1 -c:a aac -b:a 48k`.
#[test]
fn mono_aac_plays_as_mono_at_its_length() {
    let env = env();
    let mut dec = env.decoder(&local("tone-3s-mono.m4a").url, "audio/mp4");
    assert_eq!(dec.channels().get(), 1);
    assert_eq!(dec.sample_rate().get(), 44_100);
    let length = drain(&mut dec);
    assert!((length - 3.0).abs() < 0.1, "{length} s long");
}

#[test]
fn a_fetched_head_starts_without_the_network() {
    let data = fixture("tone-10s-frag.m4a");
    let server = serve(data, 1 << 20, Duration::ZERO);
    let env = env();
    head::prefetch(
        &env.heads,
        env.rt.handle(),
        &env.client,
        server.url.clone(),
        |_| {},
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while env.heads.get(&server.url).is_none() {
        assert!(Instant::now() < deadline, "the head never arrived");
        std::thread::sleep(Duration::from_millis(20));
    }
    // Nothing more comes from the server: what is asked of it from here on is refused.
    server.log.refuse.store(u32::MAX, Ordering::SeqCst);
    let mut dec = env.decoder(&server.url, "audio/mp4");
    dec.next().expect("a first sample");
    // The whole fixture fits in the head. No other request should be needed.
    let secs = drain(&mut dec);
    assert!((secs - 10.0).abs() < 0.1, "{secs} s decoded");
    assert_eq!(*server.log.starts.lock().unwrap(), [0], "only the prefetch");
    let left = server.log.refuse.load(Ordering::SeqCst);
    assert_eq!(left, u32::MAX, "the server was asked again");
}

/// The listener pressed Play while the head was being fetched. A rate limit
/// on that request should stop the load before it asks the same server again.
#[tokio::test]
async fn a_claimed_head_passes_its_rate_limit_on_to_the_load() {
    let server = serve(vec![0], 1024, Duration::ZERO);
    server.log.limited.store(true, Ordering::SeqCst);
    let heads = head::HeadCache::default();
    let client = crate::http::stream_client(crate::http::READ_TIMEOUT).unwrap();
    head::prefetch(
        &heads,
        &tokio::runtime::Handle::current(),
        &client,
        server.url.clone(),
        |_| {},
    );
    let source = src(&server.url);
    let tmp = super::engine_tmp();
    let open = super::Media::open(&source, &client, &tmp, &heads, Default::default(), None);
    let error = tokio::time::timeout(Duration::from_secs(3), open)
        .await
        .expect("waiting for a rate limit")
        .err()
        .expect("HTTP 429 stopped the load");
    assert_eq!(error.kind, featherplay_core::failure::FailKind::RateLimited);
    assert_eq!(*server.log.starts.lock().unwrap(), [0]);
}

#[test]
fn a_server_that_ignores_range_still_plays() {
    let data = fixture("tone-10s-frag.m4a");
    let server = serve(data, 1 << 20, Duration::ZERO);
    server.log.whole.store(true, Ordering::SeqCst);
    let env = env();
    let mut dec = env.decoder(&server.url, "audio/mp4");
    let secs = drain(&mut dec);
    assert!((secs - 10.0).abs() < 0.1, "{secs} s decoded");
}

#[test]
fn a_short_gate_is_waited_out() {
    let data = fixture("tone-10s-frag.m4a");
    let server = serve(data, 1 << 20, Duration::ZERO);
    // Refused twice, as a URL is just before its `available_at`.
    server.log.refuse.store(2, Ordering::SeqCst);
    let env = env();
    let mut dec = env.decoder(&server.url, "audio/mp4");
    assert!(dec.next().is_some());
}

/// None of these has an ad gate. A 403 must reach the app on the first attempt.
#[test]
fn a_refused_url_without_an_ad_gate_fails_at_once() {
    let env = env();
    for query in [
        "c=WEB_EMBEDDED_PLAYER&n=x",
        "n=x&c=VISIONOS",
        "c=IOS_PRODUCER",
        "c=WEB_REMIX&itag=774",
        "itag=141&c=WEB_REMIX",
    ] {
        let server = serve(vec![42], 1 << 20, Duration::ZERO);
        server.log.refuse.store(2, Ordering::SeqCst);
        let url = format!("{}?{query}", server.url);
        let opened = env.rt.block_on(crate::http::open(&env.client, &url, None));
        let err = opened.expect_err("refused");
        assert!(err.detail.starts_with("HTTP 403"), "{query}: {err}");
        assert_eq!(
            server.log.refuse.load(Ordering::SeqCst),
            1,
            "{query} retried"
        );
    }
}

/// Read timeout for the stall tests: short, so they take seconds.
/// It must stay well above how long the local server takes to answer on a loaded machine:
/// with 200 ms, 32 busy loops on 16 cores made requests time out before their first byte,
/// so the retries (and even the open) depended on scheduling.
pub(super) const SHORT_READ_TIMEOUT: Duration = Duration::from_secs(1);

/// Opens `url` with `SHORT_READ_TIMEOUT` and decodes it to the end on another thread.
/// Gives the seconds decoded and the recorded failure; `Timeout` if it took longer than
/// `limit` (the stream hung), `Disconnected` if the thread panicked (the open failed).
fn decode_with_short_timeout(
    url: String,
    limit: Duration,
) -> Result<(f64, Option<Failure>), std::sync::mpsc::RecvTimeoutError> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let env = env_with_read_timeout(SHORT_READ_TIMEOUT);
        let (media, n, error) = env.open(&url);
        let mut dec = Decoder::open(media, n, "audio/mp4").expect("decoder");
        let secs = drain(&mut dec);
        let _ = tx.send((secs, error.lock().unwrap().take()));
    });
    rx.recv_timeout(limit)
}

#[test]
fn repeated_empty_ranges_fail_after_the_normal_retry_budget() {
    use std::io::Read;

    let server = serve(vec![42], 1 << 20, Duration::ZERO);
    let attempts = 1 + crate::http::RETRY_DELAYS.len();
    // A buggy downloader would spin through the extra reply and get the real byte.
    server
        .log
        .empty
        .store(attempts as u32 + 1, Ordering::SeqCst);
    let env = env();
    let (mut media, _, error) = env.open(&server.url);
    assert!(media.read_exact(&mut [0]).is_err());
    assert_eq!(
        *error.lock().unwrap(),
        Some(Failure::network("empty stream response at byte 0"))
    );
    assert_eq!(server.log.starts.lock().unwrap().len(), attempts);
}

#[test]
fn repeated_truncated_ranges_cannot_buy_another_retry_with_one_byte() {
    use std::io::Read;

    let server = serve(vec![42; 8], 1 << 20, Duration::ZERO);
    server.log.truncate.store(true, Ordering::SeqCst);
    let url = server.url.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let env = env();
        let (mut media, _, error) = env.open(&url);
        let _ = media.read_exact(&mut [0; 8]);
        let _ = tx.send(error.lock().unwrap().take());
    });
    let failure = rx
        .recv_timeout(Duration::from_secs(6))
        .expect("truncated stream hung");
    let starts = server.log.starts.lock().unwrap();
    assert_eq!(
        starts.len(),
        1 + crate::http::RETRY_DELAYS.len(),
        "{starts:?}"
    );
    assert_eq!(
        failure.expect("no error").kind,
        featherplay_core::failure::FailKind::Network
    );
}

#[test]
fn a_full_reply_after_a_stall_plays_only_the_missing_audio() {
    let data = fixture("tone-10s-frag.m4a");
    let half = data.len() as u64 / 2;
    let server = serve(data, 1 << 20, Duration::ZERO);
    server.log.whole.store(true, Ordering::SeqCst);
    server.log.stall.store(1, Ordering::SeqCst);
    server.log.stall_at.store(half, Ordering::SeqCst);
    let (secs, error) = decode_with_short_timeout(server.url.clone(), Duration::from_secs(6))
        .expect("a full reply after a stall hung");
    assert_eq!(error, None);
    assert!((secs - 10.0).abs() < 0.1, "{secs} s decoded");
    assert!(server.log.starts.lock().unwrap().len() >= 2);
}

#[test]
fn a_stream_that_stalls_once_resumes_where_it_stopped() {
    let data = fixture("tone-10s-frag.m4a");
    let half = data.len() as u64 / 2;
    let server = serve(data, 1 << 20, Duration::ZERO);
    server.log.stall.store(1, Ordering::SeqCst);
    server.log.stall_at.store(half, Ordering::SeqCst);
    let (secs, error) = decode_with_short_timeout(server.url.clone(), Duration::from_secs(20))
        .expect("the stalled stream didn't play to the end");
    assert_eq!(error, None);
    assert!((secs - 10.0).abs() < 0.1, "{secs} s decoded");
    // How many requests it takes depends on scheduling (a retry that also times out asks
    // again from the same byte); the first one past the start must begin at the stall.
    let starts = server.log.starts.lock().unwrap().clone();
    let resumed = starts.iter().copied().find(|&s| s != 0);
    assert_eq!(resumed, Some(half), "requests: {starts:?}");
}

/// The decoder thread takes samples in batches (`Decoder::fill`), the tests and the tail
/// scan a sample or a block at a time (`Decoder::run`): the same samples either way, from
/// the start and after a seek, for MP4 (an edit list, fragments) and WebM (pre-skip, end
/// padding).
#[test]
fn batches_hold_the_same_samples_as_reads_one_at_a_time() {
    let env = env();
    for (name, mime) in [
        ("tone-10s-frag.m4a", "audio/mp4"),
        ("tone-10s.webm", super::webm::WEBM),
    ] {
        let url = local(name).url;
        let open = || env.decoder(&url, mime);
        for seek in [None, Some(Duration::from_millis(3_300))] {
            let (mut one, mut batched) = (open(), open());
            if let Some(to) = seek {
                one.try_seek(to).expect("seek");
                batched.try_seek(to).expect("seek");
            }
            let mut batch = Vec::new();
            let mut count = 0;
            loop {
                batch.clear();
                let more = batched.fill(&mut batch, 4096);
                assert_eq!(more, batch.len() == 4096, "{name} from {seek:?}");
                for &sample in &batch {
                    assert_eq!(
                        one.next().map(f32::to_bits),
                        Some(sample.to_bits()),
                        "{name} from {seek:?} at sample {count}"
                    );
                    count += 1;
                }
                if !more {
                    break;
                }
            }
            assert!(count > 0, "{name}");
            assert_eq!(one.next(), None, "{name} from {seek:?} ended early");
        }
    }
}

#[test]
fn a_stopped_decoder_drops_its_last_engine_sender() {
    use crate::{
        engine::{AudioRuntime, Msg},
        voice,
    };
    use std::sync::mpsc::{RecvTimeoutError, channel};

    let env = env();
    let start = |src| {
        let (tx, rx) = channel();
        let fetch = voice::Fetch {
            rt: AudioRuntime::Borrowed(env.rt.handle().clone()),
            client: env.client.clone(),
            tmp_dir: env.tmp.clone(),
            heads: env.heads.clone(),
        };
        let v = voice::spawn(
            1,
            voice::Source::Song(src),
            fetch,
            voice::Controls::new().into(),
            tx,
            true,
            None,
        );
        (v, rx)
    };
    let limit = Duration::from_secs(5);
    let (v, rx) = start(local("tone-10s.m4a"));
    assert!(matches!(
        rx.recv_timeout(limit),
        Ok(Msg::Ready { voice: 1 })
    ));
    v.stop();
    assert!(
        matches!(rx.recv_timeout(limit), Err(RecvTimeoutError::Disconnected)),
        "after Ready"
    );

    // The first HTTP request has connected but no headers have arrived.
    // Stop should close the voice without waiting for any network timeout.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let (v, rx) = start(src(&format!(
        "http://{}/track.m4a",
        listener.local_addr().unwrap()
    )));
    let (tx, accepted) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(listener.accept().unwrap());
    });
    let _peer = accepted.recv_timeout(limit).unwrap();
    v.stop();
    assert!(
        matches!(rx.recv_timeout(limit), Err(RecvTimeoutError::Disconnected)),
        "before headers"
    );
}

/// A decoder thread that panics fails its voice as an error does, so the app moves on
/// instead of waiting on a voice loading for good.
#[test]
fn a_panicking_decoder_fails_the_track() {
    let engine = crate::AudioEngine::new_null(super::engine_tmp());
    let events = engine.events();
    // The test panic fires before the decoder opens the stream.
    engine.load(src("file:///track.m4a#panic"), Duration::ZERO);
    engine.play();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match events.recv_timeout(left) {
            Ok(crate::AudioEvent::Error(e)) => {
                assert!(e.detail.contains("panicked"), "{e}");
                break;
            }
            Ok(_) => {}
            Err(e) => panic!("no error event: {e}"),
        }
    }
}
