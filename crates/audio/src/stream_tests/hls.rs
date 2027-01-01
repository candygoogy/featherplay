//! A real 1 MiB boundary, a short tone and the same audio as packed AAC.

use std::io::Cursor;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::{Server, engine_tmp, fixture, serve, src, wait_event};
use crate::{AudioEngine, AudioEvent};

fn whole(data: Vec<u8>) -> Server {
    let server = serve(data, 10 << 20, Duration::ZERO);
    server.log.whole.store(true, Ordering::SeqCst);
    server
}

// Reframe the existing 44.1 kHz stereo fixture. Split between AAC packets.
pub(super) fn manifest(name: &str, pieces: u64, packets: u64, span: f64) -> Server {
    use symphonia::core::{io::MediaSourceStream, probe::Hint};
    let source = MediaSourceStream::new(Box::new(Cursor::new(fixture(name))), Default::default());
    let mut reader = symphonia::default::get_probe()
        .format(
            &Hint::new(),
            source,
            &Default::default(),
            &Default::default(),
        )
        .unwrap()
        .format;
    let mut playlist = String::from("#EXTM3U\n");
    for index in 0..pieces {
        let ticks = packets * 1024 * 90_000 * index / 44_100_u64;
        let mut bytes = b"ID3\x04\0\0\0\0\0\x3fPRIV\0\0\0\x35\0\0com.apple.streaming.transportStreamTimestamp\0".to_vec();
        bytes.extend_from_slice(&ticks.to_be_bytes());
        for _ in 0..packets {
            let packet = reader.next_packet().unwrap();
            let n = packet.data.len() + 7;
            bytes.extend_from_slice(&[
                0xff,
                0xf1,
                0x50,
                0x80 | (n >> 11) as u8,
                (n >> 3) as u8,
                (n << 5) as u8 | 31,
                0xfc,
            ]);
            bytes.extend_from_slice(&packet.data);
        }
        let piece = whole(bytes);
        playlist.push_str(&format!("#EXTINF:{span},\n{}\n", piece.url));
    }
    playlist.push_str("#EXT-X-ENDLIST\n");
    let audio = whole(playlist.into_bytes());
    whole(format!(
        "#EXTM3U\n#EXT-X-MEDIA:URI=\"{}/itag/234/audio\",TYPE=AUDIO,GROUP-ID=\"234\",LANGUAGE=\"en\",NAME=\"English - original\"\n#EXT-X-MEDIA:URI=\"https://example.invalid\",TYPE=AUDIO,GROUP-ID=\"234\",DEFAULT=YES,NAME=\"French - dubbed\"\n",
        audio.url
    ).into_bytes())
}

pub(super) fn sweep(side: &str) -> crate::StreamSource {
    let master = manifest(&format!("sweep-{side}.m4a"), 1, 88, 2.0);
    crate::StreamSource {
        mime: featherplay_core::model::HLS_MIME.into(),
        duration: Some(Duration::from_secs(2)),
        ..src(&master.url)
    }
}

fn cut_file(webm: bool) -> Server {
    let (data, rate) = if webm {
        // Put a Void element before the fifth Cluster. At 1 MiB/s the
        // 48 kHz voice is already playing when the next range is refused.
        let mut data = fixture("tone-10s.webm");
        let at = data
            .windows(4)
            .enumerate()
            .filter(|(_, s)| *s == [0x1f, 0x43, 0xb6, 0x75])
            .nth(4)
            .unwrap()
            .0;
        let size = (1 << 20) - at;
        let mut void = ((size as u32 - 4) | 0xec20_0000).to_be_bytes().to_vec();
        void.resize(size, 0);
        data.splice(at..at, void);
        let len = (data.len() as u64 - 48) | (1 << 56);
        data[40..48].copy_from_slice(&len.to_be_bytes());
        (data, 1 << 20)
    } else {
        // A free box leaves about four seconds of the MP4 below 1 MiB.
        let mut data = fixture("tone-10s-frag.m4a");
        let size = (1_u32 << 20) - 35000;
        let mut free = size.to_be_bytes().to_vec();
        free.extend_from_slice(b"free");
        free.resize(size as usize, 0);
        data.splice(32..32, free);
        (data, 16 << 20)
    };
    let server = serve(data, rate, Duration::ZERO);
    server.log.refuse_from.store(1 << 20, Ordering::SeqCst);
    server
}

#[test]
fn a_dropped_backup_mid_song_is_a_network_error() {
    let file = cut_file(true);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut song = src(&file.url);
    song.mime = "audio/webm".into();
    song.hls = Some(format!("http://{}/master", listener.local_addr().unwrap()));
    std::thread::spawn(move || drop(listener.accept().unwrap()));
    let engine = AudioEngine::new_null(engine_tmp());
    let events = engine.events();
    engine.load(song, Duration::ZERO);
    engine.play();
    let end = Instant::now() + Duration::from_secs(8);
    loop {
        match events
            .recv_timeout(end.saturating_duration_since(Instant::now()))
            .unwrap()
        {
            AudioEvent::Error(e) => {
                assert_eq!(e.kind, featherplay_core::failure::FailKind::Network);
                break;
            }
            event @ (AudioEvent::PlayingHls { .. }
            | AudioEvent::RefusedAhead { .. }
            | AudioEvent::Refused { .. }) => panic!("{event:?}"),
            _ => {}
        }
    }
}

#[test]
fn hls_plays_across_a_refused_mib_and_seeks_both_ways() {
    for webm in [true, false] {
        let file = cut_file(webm);
        let master = manifest("tone-10s.m4a", 2, 216, 5.0);
        let mut song = src(&format!("{}?c=VISIONOS", file.url));
        song.hls = Some(master.url.clone());
        if webm {
            song.mime = "audio/webm".into();
        }
        let engine = AudioEngine::new_null(engine_tmp());
        let events = engine.events();
        engine.capture();
        engine.load(song, Duration::ZERO);
        engine.play();
        wait_event(&events, Duration::from_secs(3), AudioEvent::Started);
        if webm {
            wait_event(
                &events,
                Duration::from_secs(3),
                AudioEvent::SwitchingToHls {
                    url: format!("{}?c=VISIONOS", file.url),
                    at_byte: 1 << 20,
                },
            );
            assert!(engine.position() > Duration::ZERO);
            wait_event(
                &events,
                Duration::from_secs(3),
                AudioEvent::PlayingHls {
                    url: format!("{}?c=VISIONOS", file.url),
                },
            );
        }
        let until = Instant::now() + Duration::from_secs(7);
        while engine.position() < Duration::from_secs(5) {
            assert!(Instant::now() < until, "stopped at {:?}", engine.position());
            if let Ok(event) = events.recv_timeout(Duration::from_millis(20)) {
                assert!(
                    !matches!(
                        event,
                        AudioEvent::Refused { .. } | AudioEvent::Error(_) | AudioEvent::Ended
                    ),
                    "{event:?}"
                );
            }
        }
        assert_eq!(file.log.received.load(Ordering::SeqCst), 2);
        assert_eq!(master.log.received.load(Ordering::SeqCst), 1);
        let sound = engine.take_capture();
        let first = sound.iter().position(|v| v.abs() > 0.01).unwrap();
        assert!(
            sound[first..]
                .as_chunks::<4800>()
                .0
                .iter()
                .all(|c| c.iter().any(|v| v.abs() > 0.01)),
            "gap during switch"
        );
        for sec in [8, 2, 9] {
            let target = Duration::from_secs(sec);
            engine.seek(target);
            let until = Instant::now() + Duration::from_secs(1);
            while engine.position() <= target || engine.position() > target + Duration::from_secs(1)
            {
                assert!(
                    Instant::now() < until,
                    "seek to {sec} stayed at {:?}",
                    engine.position()
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        wait_event(&events, Duration::from_secs(3), AudioEvent::Ended);
        assert!(engine.position().abs_diff(Duration::from_secs(10)) < Duration::from_millis(80));
    }
}

#[test]
fn a_good_file_never_requests_hls_and_two_refusals_keep_the_file_error() {
    let file = serve(fixture("tone-10s-frag.m4a"), 1 << 20, Duration::ZERO);
    let master = manifest("tone-10s.m4a", 2, 216, 5.0);
    let mut song = src(&format!("{}?c=VISIONOS", file.url));
    song.hls = Some(master.url.clone());
    let engine = AudioEngine::new_null(engine_tmp());
    let events = engine.events();
    engine.load(song.clone(), Duration::ZERO);
    engine.play();
    wait_event(&events, Duration::from_secs(3), AudioEvent::Started);
    assert_eq!(file.log.received.load(Ordering::SeqCst), 1);
    assert_eq!(master.log.received.load(Ordering::SeqCst), 0);
    file.log.refuse.store(1, Ordering::SeqCst);
    master.log.refuse.store(1, Ordering::SeqCst);
    engine.load(song.clone(), Duration::ZERO);
    engine.play();
    wait_event(
        &events,
        Duration::from_secs(3),
        AudioEvent::Refused {
            url: song.url.clone(),
            at_byte: 0,
        },
    );
    assert_eq!(master.log.received.load(Ordering::SeqCst), 1);
    file.log.refuse.store(1, Ordering::SeqCst);
    engine.load(song, Duration::from_secs(8));
    engine.play();
    wait_event(&events, Duration::from_secs(3), AudioEvent::Started);
    assert!(engine.position() >= Duration::from_secs(8));
    assert_eq!(master.log.received.load(Ordering::SeqCst), 2);
}
