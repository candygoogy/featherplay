//! With no output device (the speakers switched off): the engine starts anyway, and `play()`
//! opens a device once there is one.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::{engine_tmp, fixture, serve, src, wait_event};

fn unplugged() -> (crate::AudioEngine, Arc<AtomicBool>) {
    let plugged = Arc::new(AtomicBool::new(false));
    let engine = crate::AudioEngine::new_fake_device(engine_tmp(), plugged.clone())
        .expect("an engine with no output device");
    (engine, plugged)
}

#[test]
fn engine_plays_on_a_device_that_appears_after_start() {
    let server = serve(fixture("tone-10s-frag.m4a"), 1 << 20, Duration::ZERO);
    let (engine, plugged) = unplugged();
    let events = engine.events();
    engine.load(src(&server.url), Duration::ZERO);
    engine.play();
    wait_event(&events, Duration::from_secs(3), crate::AudioEvent::NoDevice);
    plugged.store(true, Ordering::SeqCst);
    engine.play();
    wait_event(&events, Duration::from_secs(3), crate::AudioEvent::Started);
}

#[test]
#[cfg_attr(
    target_os = "linux",
    ignore = "Linux opens a new output instead (`REOPEN_IDLE`), which it doesn't start"
)]
fn engine_wake_starts_an_output_stopped_a_while_and_it_stops_again() {
    let engine = crate::AudioEngine::new_null(engine_tmp());
    let wake_to = |n: u32| {
        let until = Instant::now() + Duration::from_secs(2);
        while engine.output_starts() < n && Instant::now() < until {
            engine.wake();
            std::thread::sleep(Duration::from_millis(10));
        }
        engine.output_starts()
    };
    // Opened, never started: its device may be asleep.
    engine.wake();
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(engine.output_starts(), 1, "a new one not woken");
    // It stops `STOP_AFTER` (200 ms in tests) later, as in a pause, and its device is awake
    // for `WAKE_AFTER` (120 ms) more.
    std::thread::sleep(Duration::from_millis(190));
    engine.wake();
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(engine.output_starts(), 1, "woken while just stopped");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(wake_to(2), 2, "it didn't stop, or didn't wake again");
}

#[test]
fn engine_wake_does_nothing_while_playing() {
    let engine = crate::AudioEngine::new_null(engine_tmp());
    std::thread::sleep(Duration::from_millis(150));
    engine.play();
    let until = Instant::now() + Duration::from_secs(2);
    while engine.output_starts() == 0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    let started = engine.output_starts();
    engine.wake();
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(engine.output_starts(), started);
}

/// The tone playing on a fake device that's there, past its first sound, with "keep playing
/// when the output device changes" set to `keep_playing`. The server must outlive the engine.
fn playing_on_a_device(
    keep_playing: bool,
) -> (
    crate::AudioEngine,
    Arc<AtomicBool>,
    std::sync::mpsc::Receiver<crate::AudioEvent>,
    super::Server,
) {
    let server = serve(fixture("tone-10s-frag.m4a"), 1 << 20, Duration::ZERO);
    let (engine, plugged) = unplugged();
    plugged.store(true, Ordering::SeqCst);
    engine.set_keep_playing_on_output_device_change(keep_playing);
    let events = engine.events();
    engine.load(src(&server.url), Duration::ZERO);
    engine.play();
    wait_event(&events, Duration::from_secs(3), crate::AudioEvent::Started);
    (engine, plugged, events, server)
}

/// Whether the position moves on by 200 ms within 2 s: the output is playing.
fn plays_on(engine: &crate::AudioEngine) -> bool {
    let from = engine.position();
    let until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < until {
        if engine.position() >= from + Duration::from_millis(200) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

#[test]
fn engine_pauses_on_a_lost_output_with_keep_playing_off() {
    let (engine, _plugged, events, _server) = playing_on_a_device(false);
    engine.lose_output();
    wait_event(
        &events,
        Duration::from_secs(2),
        crate::AudioEvent::DeviceLost,
    );
    let at = engine.position();
    std::thread::sleep(Duration::from_millis(250));
    assert_eq!(
        engine.position(),
        at,
        "it played on after the output went away"
    );
}

/// An output is only switched when the default changed and the old one is still there a moment
/// later. Headphones pulled out are lost, though Windows may tell of the new default first and
/// list them a little longer. Until that's known nothing plays on the new output, whoever asks.
#[test]
fn engine_tells_a_switched_output_from_a_lost_one() {
    use crate::AudioEvent::{DeviceLost, OutputSwitched};
    use crate::engine::STAYS;
    use rodio::cpal::ErrorKind::{DeviceNotAvailable, StreamInvalidated};

    let mut wrong = Vec::new();
    for (kind, name, right) in [
        (StreamInvalidated, STAYS, OutputSwitched),
        (StreamInvalidated, "Pulled out", DeviceLost),
        (DeviceNotAvailable, STAYS, DeviceLost),
    ] {
        let (engine, _plugged, events, _server) = playing_on_a_device(false);
        let (starts, since) = (engine.output_starts(), Instant::now());
        engine.fail_named_output(kind, name);
        engine.play();
        let told = std::iter::from_fn(|| events.recv_timeout(Duration::from_secs(2)).ok())
            .find(|e| matches!(e, DeviceLost | OutputSwitched));
        let looked_again = since.elapsed() >= Duration::from_millis(300);
        let quiet = engine.output_starts() == starts;
        if told != Some(right) || kind == StreamInvalidated && !(looked_again && quiet) {
            wrong.push((kind, name, told, looked_again, quiet));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn engine_plays_on_from_where_it_was_after_a_lost_output_with_keep_playing_on() {
    let (engine, _plugged, events, _server) = playing_on_a_device(true);
    assert!(plays_on(&engine), "the tone didn't play");
    let before = engine.position();
    let starts = engine.output_starts();
    engine.lose_output();
    assert!(plays_on(&engine), "it stopped after the output went away");
    assert!(
        engine.position() > before,
        "the position went back on the reopened output"
    );
    assert!(
        engine.output_starts() > starts,
        "the reopened output never started"
    );
    let told: Vec<_> = events.try_iter().collect();
    assert!(
        !told.contains(&crate::AudioEvent::DeviceLost),
        "the app was told to pause: {told:?}"
    );
}

#[test]
fn engine_with_keep_playing_on_stays_paused_quietly_and_pauses_when_nothing_reopens() {
    let (engine, plugged, events, _server) = playing_on_a_device(true);
    // Already paused (or a song still loading): it stays paused and the app isn't told,
    // since `DeviceLost` would cancel a loading song's play intent.
    engine.pause();
    let starts = engine.output_starts();
    engine.lose_output();
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        engine.output_starts() == starts,
        "the reopened output started while paused"
    );
    let told: Vec<_> = events.try_iter().collect();
    assert!(
        !told.contains(&crate::AudioEvent::DeviceLost),
        "a paused engine told the app: {told:?}"
    );
    engine.play();
    assert!(plays_on(&engine), "play didn't start the reopened output");
    // Playing, with no device left to reopen.
    plugged.store(false, Ordering::SeqCst);
    engine.lose_output();
    wait_event(
        &events,
        Duration::from_secs(2),
        crate::AudioEvent::DeviceLost,
    );
}

#[test]
fn engine_reopens_an_output_after_any_stream_error_but_an_xrun() {
    let (engine, _plugged, events, _server) = playing_on_a_device(true);
    assert!(plays_on(&engine), "the tone didn't play");
    let starts = engine.output_starts();
    // An xrun leaves the stream playing: nothing reopens.
    engine.fail_output(rodio::cpal::ErrorKind::Xrun);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        engine.output_starts(),
        starts,
        "an xrun reopened the output"
    );
    // A backend error (on Windows, cpal's stream thread has exited): reopened, playing on.
    engine.fail_output(rodio::cpal::ErrorKind::BackendError);
    assert!(plays_on(&engine), "it stopped after the stream failed");
    assert!(
        engine.output_starts() > starts,
        "the output wasn't reopened"
    );
    let told: Vec<_> = events.try_iter().collect();
    assert!(
        !told.contains(&crate::AudioEvent::DeviceLost),
        "the app was told to pause: {told:?}"
    );
}

#[test]
fn engine_pauses_instead_of_reopening_an_output_lost_each_time_it_opens() {
    let (engine, _plugged, events, _server) = playing_on_a_device(true);
    for _ in 0..3 {
        engine.fail_output(rodio::cpal::ErrorKind::DeviceBusy);
    }
    wait_event(
        &events,
        Duration::from_secs(2),
        crate::AudioEvent::DeviceLost,
    );
    // The next play opens one again.
    engine.play();
    // A fresh start gets its own attempts, even if the first stream fails again.
    #[cfg(target_os = "linux")]
    engine.fail_output(rodio::cpal::ErrorKind::DeviceBusy);
    assert!(plays_on(&engine), "play didn't open a new output");
}

#[test]
fn engine_says_no_device_when_a_picked_device_finds_none() {
    let (engine, _plugged) = unplugged();
    let events = engine.events();
    engine.set_device(Some("Speakers that went away"));
    wait_event(&events, Duration::from_secs(2), crate::AudioEvent::NoDevice);
}
