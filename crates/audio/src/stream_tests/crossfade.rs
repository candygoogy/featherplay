//! Crossfade: two voices at once for the fade, on the null output.

use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use super::webm::WEBM;
use super::{engine_tmp, env, fixture, local, near, process_cpu, serve, src, wait_event};
use crate::StreamSource;

/// Polls `done` every 10 ms until it returns `true`, failing with `msg` after `timeout`.
#[track_caller]
fn wait_until(timeout: Duration, mut done: impl FnMut() -> bool, msg: &str) {
    let deadline = Instant::now() + timeout;
    while !done() {
        assert!(Instant::now() < deadline, "{msg}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// An engine playing `tone-10s.m4a` from `at`, with `tone-10s-frag.m4a` preloaded and its
/// ring filled.
fn playing_with_next(
    at: Duration,
) -> (
    crate::AudioEngine,
    std::sync::mpsc::Receiver<crate::AudioEvent>,
) {
    let engine = crate::AudioEngine::new_null(engine_tmp());
    let events = engine.events();
    engine.load(local("tone-10s.m4a"), at);
    // Before it plays, so that none of the track goes by meanwhile.
    engine.preload(local("tone-10s-frag.m4a"));
    wait_until(
        Duration::from_secs(2),
        || engine.preloaded_ready(),
        "preload ring never filled",
    );
    engine.play();
    wait_event(&events, Duration::from_secs(3), crate::AudioEvent::Started);
    (engine, events)
}

#[test]
fn engine_crossfade_sounds_both_tracks_then_only_the_new_one() {
    // Far enough from the end that a slow machine still gets to the fade in time.
    let (engine, events) = playing_with_next(Duration::from_millis(8500));
    assert_eq!(engine.sources(), 1);
    // Longer than what's left of the old track (~1.5 s), so its stream ends inside the fade.
    engine.crossfade_to(local("tone-10s-frag.m4a"), Duration::from_secs(2));
    wait_event(&events, Duration::from_secs(1), crate::AudioEvent::Started);
    wait_until(
        Duration::from_millis(200),
        || engine.sources() == 2,
        "both tracks sound during the fade",
    );
    let at = engine.position();
    assert!(at < Duration::from_secs(1), "{at:?}");
    wait_until(
        Duration::from_secs(4),
        || engine.sources() == 1,
        "the old track is gone",
    );
    // The old track's end, inside the fade, wasn't told: the first `Ended` is the new one's.
    engine.seek(Duration::from_millis(9800));
    let t = Instant::now();
    wait_event(&events, Duration::from_secs(3), crate::AudioEvent::Ended);
    let after = t.elapsed();
    assert!(
        after > Duration::from_millis(80),
        "Ended {after:?} after the seek"
    );
}

#[test]
fn only_an_overlapping_crossfade_passes_the_buffered_opening() {
    use crate::{AudioEngine, AudioEvent, SkipSilence};
    use featherplay_core::model::VideoType;

    let wait = Duration::from_secs(3);
    let fade = Duration::from_secs(2);
    // Two seconds of silence exceed the ring. Even a full preload must leave
    // the unbuffered part to play, unless Skip silence already took it out.
    for (case, expected_ms) in [
        ("play", 0..500),
        ("click with fade on skip", 0..500),
        ("episode", 0..500),
        ("album join", 0..500),
        ("skip silence", 1900..2450),
        ("automatic", 1000..1750),
    ] {
        let engine = AudioEngine::new_null(engine_tmp());
        let events = engine.events();
        engine.set_crossfade(true);
        if case == "skip silence" {
            engine.set_skip_silences(SkipSilence::StartAndEnd);
        }
        let next = local("silence-ends.m4a");
        engine.load(local("tone-10s.m4a"), Duration::from_millis(9400));
        engine.preload(next.clone());
        wait_until(wait, || engine.preloaded_full(), "preload never filled");
        engine.play();
        wait_event(&events, wait, AudioEvent::Started);
        match case {
            "play" => {
                engine.load(next, Duration::ZERO);
                engine.play();
            }
            "click with fade on skip" => {
                engine.fade_out(fade);
                engine.crossfade_to(next, fade);
            }
            "episode" => engine.crossfade_to_track(next, fade, VideoType::Episode),
            "album join" => {
                engine.join_next(Some(&next.url));
                wait_event(&events, wait, AudioEvent::Joined);
            }
            _ => engine.crossfade_to(next, fade),
        }
        wait_event(&events, wait, AudioEvent::Started);
        let at = engine.position().as_millis();
        assert!(expected_ms.contains(&at), "{case} started at {at} ms");
        if case == "automatic" {
            wait_event(&events, wait, AudioEvent::Skipped);
            engine.seek(Duration::ZERO);
            wait_until(
                wait,
                || engine.sources() == 1 && !engine.position().is_zero(),
                "seek did not restart playback",
            );
            assert!(engine.position() < Duration::from_millis(500));
        }
    }
}

#[test]
fn engine_crossfade_holds_no_third_ring() {
    let (engine, events) = playing_with_next(Duration::ZERO);
    engine.crossfade_to(local("tone-10s-frag.m4a"), Duration::from_millis(250));
    // The track after next, asked for as soon as the new one starts, waits for the fade.
    engine.preload(local("silence-ends.m4a"));
    wait_event(&events, Duration::from_secs(1), crate::AudioEvent::Started);
    // Watched through the fade until the next track's ring is in, rather than counted once
    // mid-fade: on a slow runner `Started` can arrive when the fade is already over.
    let mut most = 0;
    wait_until(
        Duration::from_secs(2),
        || {
            most = most.max(crate::voice::rings());
            engine.sources() == 1 && engine.preloaded_ready()
        },
        "the old ring went, the next one came",
    );
    assert!(most <= 2, "{most} rings at once");
    assert_eq!(engine.sources(), 1);
    assert_eq!(
        crate::voice::rings(),
        2,
        "the old ring went, the next one came"
    );
}

#[test]
fn engine_crossfade_to_the_waiting_preload_downloads_it_once() {
    let (engine, events) = playing_with_next(Duration::ZERO);
    engine.crossfade_to(local("tone-10s-frag.m4a"), Duration::from_millis(300));
    wait_event(&events, Duration::from_secs(2), crate::AudioEvent::Started);
    // The track after next waits for the fade; then Fade on skip goes straight to it.
    engine.preload(local("silence-ends.m4a"));
    engine.fade_out(Duration::from_millis(150));
    engine.crossfade_to(local("silence-ends.m4a"), Duration::from_millis(150));
    wait_event(&events, Duration::from_secs(2), crate::AudioEvent::Started);
    wait_until(
        Duration::from_secs(2),
        || engine.sources() == 1 && crate::voice::rings() == 1,
        "a second ring for the same track",
    );
    // Confirm no deferred preload spawns a second ring after the fade completes.
    std::thread::sleep(Duration::from_millis(40));
    assert_eq!(engine.sources(), 1);
    assert_eq!(crate::voice::rings(), 1, "a second ring for the same track");
}

/// An address the app has retired (an account left) is never requested again.
#[test]
fn a_song_faded_out_is_fetched_for_previous_only_while_the_app_keeps_it() {
    for (asks, keeps) in [(true, true), (true, false), (false, true)] {
        let old = serve(fixture("tone-10s-frag.m4a"), 1 << 20, Duration::ZERO);
        let engine = crate::AudioEngine::new_null(engine_tmp());
        let events = engine.events();
        engine.load(src(&old.url), Duration::ZERO);
        engine.play();
        wait_event(&events, Duration::from_secs(3), crate::AudioEvent::Started);
        engine.crossfade_to(local("tone-10s.m4a"), Duration::from_millis(250));
        if asks {
            engine.prefetch(&src(&old.url));
        }
        engine.retain_preloads(if keeps {
            vec![old.url.clone()]
        } else {
            Vec::new()
        });
        wait_event(&events, Duration::from_secs(3), crate::AudioEvent::Started);
        wait_until(Duration::from_secs(3), || engine.sources() == 1, "the fade");
        std::thread::sleep(Duration::from_millis(150));
        let starts = old.log.starts.lock().unwrap().clone();
        let heads = starts.iter().filter(|at| **at == 0).count();
        let most = 1 + usize::from(asks && keeps);
        assert_eq!(heads, most, "{asks} {keeps}: {starts:?}");
    }
}

#[test]
fn engine_device_change_during_a_crossfade_drops_the_old_track() {
    let (engine, events) = playing_with_next(Duration::ZERO);
    engine.crossfade_to(local("tone-10s-frag.m4a"), Duration::from_secs(5));
    wait_event(&events, Duration::from_secs(1), crate::AudioEvent::Started);
    engine.set_device(None);
    wait_until(
        Duration::from_secs(2),
        || engine.sources() == 1 && crate::voice::rings() == 1,
        "old track dropped on device change",
    );
}

#[test]
fn engine_rapid_faded_skips_keep_two_fading_tracks_at_most() {
    let (engine, _events) = playing_with_next(Duration::ZERO);
    for name in [
        "tone-10s-frag.m4a",
        "silence-ends.m4a",
        "tone-10s.webm",
        "tone-10s.m4a",
    ] {
        engine.fade_out(Duration::from_millis(400));
        let mut next = local(name);
        if name.ends_with(".webm") {
            next.mime = WEBM.into();
        }
        engine.crossfade_to(next, Duration::from_millis(400));
        std::thread::sleep(Duration::from_millis(50));
    }
    // Evicted fading voices finish their short declick ramp (~10 ms) before leaving the mixer.
    wait_until(
        Duration::from_millis(150),
        || engine.sources() <= 3,
        "more than two fading tracks stayed in the mixer",
    );
    wait_until(
        Duration::from_secs(2),
        || engine.sources() == 1,
        "all faded tracks retired",
    );
}

#[test]
fn engine_crossfade_without_a_preload_fades_in_once_loaded() {
    let engine = crate::AudioEngine::new_null(engine_tmp());
    let events = engine.events();
    engine.load(local("tone-10s.m4a"), Duration::ZERO);
    engine.play();
    wait_event(&events, Duration::from_secs(3), crate::AudioEvent::Started);
    engine.crossfade_to(local("tone-10s-frag.m4a"), Duration::from_millis(200));
    wait_event(&events, Duration::from_secs(3), crate::AudioEvent::Started);
    wait_until(
        Duration::from_secs(2),
        || engine.sources() == 1,
        "fade finished",
    );
}

#[test]
fn engine_load_during_a_crossfade_stops_both_tracks() {
    let (engine, events) = playing_with_next(Duration::ZERO);
    engine.crossfade_to(local("tone-10s-frag.m4a"), Duration::from_secs(5));
    wait_event(&events, Duration::from_secs(1), crate::AudioEvent::Started);
    engine.load(local("silence-ends.m4a"), Duration::ZERO);
    engine.play();
    wait_event(&events, Duration::from_secs(3), crate::AudioEvent::Started);
    wait_until(
        Duration::from_secs(2),
        || engine.sources() == 1,
        "both tracks stopped",
    );
}

#[test]
fn engine_seek_during_a_crossfade_ends_the_fade_on_the_new_track() {
    let (engine, events) = playing_with_next(Duration::ZERO);
    engine.crossfade_to(local("tone-10s-frag.m4a"), Duration::from_secs(5));
    wait_event(&events, Duration::from_secs(1), crate::AudioEvent::Started);
    engine.seek(Duration::from_secs(5));
    wait_until(
        Duration::from_secs(2),
        || engine.sources() == 1,
        "fade ended on seek",
    );
    let at = engine.position();
    assert!(
        at >= Duration::from_secs(5) && at < Duration::from_secs(6),
        "{at:?}"
    );
}

// Where the music ends: the tail scan.

#[test]
fn the_tail_scan_finds_the_music_end_with_or_without_a_silent_outro() {
    let env = env();
    for (name, mime, secs, end) in [
        ("silence-ends.m4a", "audio/mp4", 6, 4.0),
        ("tone-10s.m4a", "audio/mp4", 10, 10.0),
        ("tone-10s.webm", WEBM, 10, 10.0),
    ] {
        let (media, n, _) = env.open(&local(name).url);
        eprintln!("tail scan of {name}");
        let length = Duration::from_secs(secs);
        let got = crate::tail::music_end(media, n, mime, length, &AtomicBool::new(false));
        near(got, end);
    }
}

/// `silence-ends.m4a` as a 6 s stream.
fn silent_outro() -> StreamSource {
    StreamSource {
        duration: Some(Duration::from_secs(6)),
        loudness_db: None,
        ..local("silence-ends.m4a")
    }
}

#[test]
fn engine_finds_where_the_music_ends_while_crossfade_is_on() {
    let engine = crate::AudioEngine::new_null(engine_tmp());
    engine.set_crossfade(true);
    let events = engine.events();
    engine.load(silent_outro(), Duration::ZERO);
    engine.play();
    wait_event(&events, Duration::from_secs(3), crate::AudioEvent::Started);
    wait_until(
        Duration::from_secs(2),
        || engine.playhead().music_end.is_some(),
        "music_end not scanned",
    );
    near(engine.playhead().music_end, 4.0);
}

#[test]
fn engine_scans_nothing_with_crossfade_off() {
    let engine = crate::AudioEngine::new_null(engine_tmp());
    let events = engine.events();
    engine.load(silent_outro(), Duration::ZERO);
    engine.play();
    wait_event(&events, Duration::from_secs(3), crate::AudioEvent::Started);
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(engine.playhead().music_end, None);
}

#[test]
fn engine_scans_a_download_once_it_is_complete() {
    // ~0.4 s for the whole file on Windows timer ticks: slow enough that Started fires first.
    let server = serve(fixture("tone-10s-frag.m4a"), 320 << 10, Duration::ZERO);
    let engine = crate::AudioEngine::new_null(engine_tmp());
    engine.set_crossfade(true);
    let events = engine.events();
    let stream = StreamSource {
        duration: Some(Duration::from_secs(10)),
        loudness_db: None,
        ..src(&server.url)
    };
    engine.load(stream, Duration::ZERO);
    engine.play();
    wait_event(&events, Duration::from_secs(3), crate::AudioEvent::Started);
    assert_eq!(
        engine.playhead().music_end,
        None,
        "scanned before the download ended"
    );
    wait_until(
        Duration::from_secs(6),
        || engine.playhead().music_end.is_some(),
        "music_end not scanned after download",
    );
    near(engine.playhead().music_end, 10.0);
}

/// What a crossfade costs, on the null output with crossfade on: the process's CPU per
/// second with the AAC tone playing alone, during a 5 s crossfade into the Opus tone (two
/// decoders and the ramps), then with the Opus tone alone; and one tail scan of each. A
/// measurement, run by hand in release on an otherwise quiet machine:
/// `cargo nextest run -p featherplay-audio --lib --release -E 'test(crossfade_cpu)' --run-ignored only --no-capture`
#[test]
#[ignore = "a measurement; run it in release"]
fn crossfade_cpu() {
    let opus = StreamSource {
        mime: WEBM.into(),
        duration: Some(Duration::from_secs(10)),
        loudness_db: None,
        ..local("tone-10s.webm")
    };
    let aac = StreamSource {
        duration: Some(Duration::from_secs(10)),
        loudness_db: None,
        ..local("tone-10s.m4a")
    };
    let engine = crate::AudioEngine::new_null(engine_tmp());
    engine.set_crossfade(true);
    let events = engine.events();
    engine.load(aac.clone(), Duration::ZERO);
    engine.play();
    wait_event(&events, Duration::from_secs(3), crate::AudioEvent::Started);
    engine.preload(opus.clone());
    // Both rings full and both tails scanned.
    std::thread::sleep(Duration::from_millis(1000));
    let per_s = |span: Duration| {
        let cpu = process_cpu();
        std::thread::sleep(span);
        (process_cpu() - cpu).as_secs_f64() * 1000.0 / span.as_secs_f64()
    };
    let alone = per_s(Duration::from_secs(3));
    engine.crossfade_to(opus, Duration::from_secs(5));
    let fading = per_s(Duration::from_secs(5));
    std::thread::sleep(Duration::from_millis(200));
    let after = per_s(Duration::from_secs(3));
    println!(
        "process CPU, ms per second: AAC alone {alone:.2}, crossfading {fading:.2}, Opus alone {after:.2}"
    );
    for (name, mime) in [("tone-10s.m4a", "audio/mp4"), ("tone-10s.webm", WEBM)] {
        let env = env();
        let (media, n, _) = env.open(&local(name).url);
        let cpu = process_cpu();
        let wall = Instant::now();
        let end = crate::tail::music_end(
            media,
            n,
            mime,
            Duration::from_secs(10),
            &AtomicBool::new(false),
        );
        println!(
            "tail scan of 10 s of {name}: {:.1} ms CPU, {:.1} ms wall, music ends at {end:?}",
            (process_cpu() - cpu).as_secs_f64() * 1000.0,
            wall.elapsed().as_secs_f64() * 1000.0
        );
    }
}

#[test]
fn engine_fade_out_then_crossfade_brings_the_next_track_in() {
    let (engine, events) = playing_with_next(Duration::ZERO);
    // Fade on skip: the old track goes, and the next one comes.
    engine.fade_out(Duration::from_millis(250));
    engine.crossfade_to(local("tone-10s-frag.m4a"), Duration::from_millis(250));
    wait_event(&events, Duration::from_secs(1), crate::AudioEvent::Started);
    wait_until(
        Duration::from_millis(150),
        || engine.sources() == 2,
        "both tracks sound during the fade",
    );
    wait_until(
        Duration::from_secs(2),
        || engine.sources() == 1,
        "fade finished",
    );
}
