//! Rendering at 3840 × 2160, 150% scaling. Headless Rune builds the real
//! paint instances but has no swapchain to report presented pixel damage.
use std::collections::HashSet;
use std::time::{Duration, Instant};

use featherplay_controller::{
    catalog::Source,
    controller::{PlayerState, QueueAction, QueueInfo, UiEvent, playing_from},
};
use featherplay_platform::{memory, thread};
use featherplay_store::{ReduceMotion, Renderer};
use rune::{Env, RenderTier, RendererKind, Runtime, tooling::HeadlessScopeGuard};

use crate::{State, art, queue::ROW, shell};

mod artwork;
mod at_rest;
mod backdrop_blur;
mod covered_library;
mod playback;
mod transitions;

const STEP: f64 = 1. / 60.;

fn counting_window(state: State, size: (f32, f32), dark: bool, scale: f32) -> Runtime<State> {
    let mut rt = shell::app(state).headless_runtime(size, Env::new(dark, scale));
    rt.check_live_only(false);
    rt.set_paint_keep_copies(true);
    rt.frame(0.);
    settle(&mut rt);
    rt
}

fn frosted_window(mut state: State, size: (f32, f32), dark: bool) -> Runtime<State> {
    state.settings.frosted_glass = true;
    state.settings.renderer = Renderer::Gpu;
    state.settings.reduce_motion = ReduceMotion::Off;
    if let Some(p) = state.player.as_mut() {
        p.playing = false;
    }
    let mut rt = shell::app(state).headless_runtime(size, Env::new(dark, 1.));
    rt.check_live_only(false);
    rt.set_paint_keep_copies(true);
    rt.set_renderer_kind(RendererKind::Gpu);
    rt.set_render_tier(Some(RenderTier::HardwareGpu));
    rt.frame(0.);
    settle(&mut rt);
    assert!(rt.state.frosted.get(), "frosted glass did not activate");
    rt
}

fn backdrop_blurs(rt: &Runtime<State>) -> usize {
    rt.instances()
        .iter()
        .filter(|inst| {
            rune::render::Kind::from_f32(inst.params[1]) == Some(rune::render::Kind::BackdropBlur)
        })
        .count()
}

pub(super) fn attach_demo_track(s: &mut State, start_ms: u64) {
    let Source::Fixtures(fixtures) = s.transport.catalog.source() else {
        panic!("no offline catalog");
    };
    let tracks = fixtures.radio().unwrap();
    let (track, upcoming) = tracks.split_first().unwrap();
    let mut first = track.clone();
    first.duration = Some(Duration::from_secs(240));
    let mut all = Vec::with_capacity(tracks.len());
    all.push(first.clone());
    all.extend_from_slice(upcoming);
    s.event(UiEvent::Player(Box::new(PlayerState {
        current: Some(first),
        upcoming: upcoming.to_vec().into(),
        playing: false,
        audible: false,
        loading: false,
        position: Duration::from_millis(start_ms),
        shuffle: false,
        repeat: Default::default(),
        radio: true,
        volume: 0.7,
        volume_asked: 0,
        queue: QueueInfo {
            playing_from: playing_from(&all, 0, true),
            ..QueueInfo::default()
        },
        speed: 1.,
        crossfade: None,
    })));
}

pub(super) fn start_playing(rt: &mut Runtime<State>, start_ms: u64) -> Instant {
    let mut p = rt.state.player.clone().expect("missing player state");
    p.playing = true;
    p.audible = true;
    p.loading = false;
    p.position = Duration::from_millis(start_ms);
    if let Some(track) = p.current.as_mut() {
        track.duration = Some(Duration::from_secs(240));
    }
    // As from the controller: the next frame builds a view.
    rt.update(|s, _| s.event(UiEvent::Player(p)));
    let started = Instant::now();
    rt.frame(0.);
    for _ in 0..30 {
        set_song_ms(rt, started, start_ms);
        rt.frame(STEP);
    }
    // Re-anchor at start_ms after settling the initial play-button morph.
    let mut p = rt.state.player.clone().unwrap();
    p.position = Duration::from_millis(start_ms);
    rt.update(|s, _| s.event(UiEvent::Player(p)));
    let started = Instant::now();
    rt.frame(0.);
    started
}

pub(super) fn set_song_ms(rt: &mut Runtime<State>, started: Instant, target_ms: u64) {
    let target_ms = target_ms.max(rt.state.position_ms);
    if let Some(p) = rt.state.player.as_mut() {
        p.position = Duration::from_millis(target_ms).saturating_sub(started.elapsed());
    }
}

/// Ten seconds of playback from `start_ms`, with a look at every frame. Returns
/// how often the view was built. The bar's clock must show each second as it
/// comes, without a view of its own.
fn play_ten_seconds(
    rt: &mut Runtime<State>,
    start_ms: u64,
    label: &str,
    mut look: impl FnMut(&Runtime<State>),
) -> u64 {
    let started = start_playing(rt, start_ms);
    let (first, from) = (rt.stats.commits, rt.state.position_ms);
    for frame in 1..=600 {
        set_song_ms(
            rt,
            started,
            start_ms + (f64::from(frame) * 1000. / 60.).round() as u64,
        );
        rt.step_headless(STEP);
        assert!(rt.panic_report().is_none() && !rt.state.quit);
        assert!(
            clock_current(rt),
            "{label}: the clock fell behind on frame {frame}"
        );
        look(rt);
    }
    let advanced = rt.state.position_ms.saturating_sub(from);
    assert!(advanced >= 9_500, "{label}: only advanced {advanced} ms");
    rt.stats.commits - first
}

/// Whether the bar's clock shows the second the song is at.
fn clock_current(rt: &Runtime<State>) -> bool {
    let sec = rt.state.position_ms / 1_000;
    let shown = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("bar-time"))
        .and_then(|e| e.text);
    shown == Some(format!("{}:{:02}", sec / 60, sec % 60))
}

/// How many elements the library has, and how many covers they show.
fn library_nodes(rt: &Runtime<State>) -> (usize, usize) {
    let nodes = &rt.core().tree.nodes;
    let within = |i| {
        std::iter::successors(Some(i), |&i: &usize| nodes[i].parent())
            .any(|i| nodes[i].key.as_deref() == Some("library-layer"))
    };
    let kept: Vec<_> = (0..nodes.len()).filter(|&i| within(i)).collect();
    let covers: HashSet<_> = kept
        .iter()
        .filter_map(|&i| nodes[i].vis.pixels.as_ref())
        .filter(|pixels| pixels.size().0 > 0)
        .map(|pixels| pixels.signature())
        .collect();
    (kept.len(), covers.len())
}

pub(super) fn window(state: State) -> Runtime<State> {
    let mut rt = shell::app(state).headless_runtime((2560., 1440.), Env::new(true, 1.5));
    // Exclude the debug-only self-check commits for live_only handlers.
    rt.check_live_only(false);
    rt.frame(0.);
    settle(&mut rt);
    assert!(art::accent(&rt.state).is_some(), "missing demo cover");
    rt
}

pub(crate) fn settle(rt: &mut Runtime<State>) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut frames = 0;
    loop {
        let before = rt.stats.commits;
        let moving = rt.frame(STEP);
        assert!(rt.panic_report().is_none() && !rt.state.quit);
        assert!(
            Instant::now() < deadline,
            "timed out settling {:?}",
            rt.state.page
        );
        // Fixture decoding runs on worker threads. Keep polling while covers
        // arrive, then bound the remaining motion using only Rune's clock.
        if !art::perf_ready(&rt.state) {
            std::thread::park_timeout(Duration::from_millis(2));
            continue;
        }
        if !moving && rt.stats.commits == before && rt.wake_deadline().is_none() {
            return;
        }
        frames += 1;
        assert!(
            frames <= 120,
            "still active after two seconds, next wake {:?}",
            rt.next_wake()
        );
    }
}

fn assert_idle(rt: &mut Runtime<State>) {
    let position = rt.state.position_ms;
    assert!(position > 0 && !rt.state.player.as_ref().unwrap().playing);
    assert!(rt.find("seek").is_some());
    let commits = rt.stats.commits;
    for frame in 1..=100 {
        assert!(!rt.frame(STEP), "animation on idle frame {frame}");
        assert_eq!(rt.wake_deadline(), None, "wake on idle frame {frame}");
        assert_eq!(rt.stats.commits, commits, "new view on idle frame {frame}");
        assert_eq!(
            rt.frame_cache_counts().paint_misses,
            0,
            "fresh paint on idle frame {frame}"
        );
        assert_eq!(rt.state.position_ms, position);
    }
    assert!(rt.panic_report().is_none() && !rt.state.quit);
    check_memory(150);
}

// Keep the 150 MiB private-memory limit. This measures the test process
// including its controller and decoders, without a desktop swapchain.
#[allow(
    clippy::print_stderr,
    reason = "report the measured gate to the test runner"
)]
fn check_memory(limit_mib: u64) {
    let bytes = memory::private_bytes();
    eprintln!("4K probe private bytes: {bytes}");
    if cfg!(all(windows, target_arch = "x86_64")) {
        assert!(
            (1..=limit_mib * 1024 * 1024).contains(&bytes),
            "{bytes} private bytes, limit {limit_mib} MiB"
        );
    }
}

#[test]
fn paused_now_playing_stops_drawing() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(super::start("now-playing", true).unwrap());
    assert!(rt.find("now-stage").is_some());
    assert_idle(&mut rt);

    // Drive the same visibility transition as the tray. Keep the 4K runtime
    // alive while the controller decodes all six songs in the demo queue.
    use featherplay_controller::controller::Action;
    rt.state.desktop.hidden = true;
    rt.frame(STEP);
    assert!(rt.state.hidden);
    check_memory(80);
    for song in 0..6 {
        let before = rt.state.current().unwrap().id.clone();
        let action = if song == 0 {
            Action::Toggle
        } else {
            Action::Next
        };
        assert!(rt.state.send(action));
        super::wait(&mut rt.state, |s| {
            Ok(s.player.as_ref().is_some_and(|p| p.audible && p.playing)
                && s.current().is_some_and(|t| song == 0 || t.id != before))
        })
        .unwrap();
        rt.frame(STEP);
        assert!(rt.state.hidden);
        check_memory(80);
    }
    rt.state.desktop.hidden = false;
    rt.frame(STEP);
    assert!(!rt.state.hidden && rt.find("now-stage").is_some());
}

fn check_rows(rt: &Runtime<State>) {
    let ([_, top, _, height], _) = rt.presented("queue-scroll").unwrap();
    let mut mounted = 0;
    let mut visible = 0;
    for row in rt.elements() {
        if !row
            .key
            .as_deref()
            .is_some_and(|key| key.starts_with("upcoming-"))
        {
            continue;
        }
        mounted += 1;
        let [_, y, _, h] = row.rect;
        if y + h > top && y < top + height {
            visible += 1;
        }
    }
    // At most one extra viewport on either side while
    // scrolling, and a partial row at each edge.
    let limit = 3 * (height / ROW).ceil() as usize + 2;
    assert!(
        mounted <= limit,
        "{mounted} queue rows mounted, limit {limit}"
    );
    // At the top, the source, options and current track precede the list.
    // Allow a clipped row at either edge of the remaining viewport.
    let ([_, list_top, _, _], _) = rt.presented("queue-rows").unwrap();
    let available = top + height - top.max(list_top);
    assert!(
        visible > 0 && (visible + 2) as f32 * ROW >= available,
        "only {visible} queue rows visible in {available} points, {mounted} mounted"
    );
}

#[test]
fn growing_the_window_places_the_new_queue_rows_in_one_pass() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = super::start("still-recorded-now-playing", true).unwrap();
    s.player.as_mut().unwrap().playing = false;
    s.settings.nowplaying_side_open = true;
    let mut rt = counting_window(s, (1280., 720.), true, 1.);
    assert!(rt.presented("upcoming-14").is_none());
    rt.set_viewport((1920., 1080.), 1.);
    rt.frame(STEP);
    assert!(rt.find("upcoming-14").is_some());
    let stats = rt.stats;
    assert!(
        stats.layout_placed_nodes <= stats.layout_total_nodes,
        "placed the queue twice ({} placements for {} nodes)",
        stats.layout_placed_nodes,
        stats.layout_total_nodes
    );
}

pub(super) fn long_queue() -> State {
    let mut s = super::start("queue", true).unwrap();
    let player = s.player.as_ref().unwrap();
    assert!((1..300).contains(&player.upcoming.len()));
    let tracks = player
        .upcoming
        .iter()
        .cycle()
        .take(300 - player.upcoming.len())
        .cloned()
        .collect();
    assert!(s.edit_queue(QueueAction::Enqueue(tracks), s.source()));
    super::wait(&mut s, |s| {
        Ok(s.player.as_ref().unwrap().upcoming.len() == 300)
    })
    .unwrap();

    s
}

/// The first row of Up next that a screen reader finds.
fn heard<'a>(node: &'a rune::rune_json::Value, key: &str) -> Option<&'a rune::rune_json::Value> {
    if node["key"].as_str().is_some_and(|k| k.starts_with(key)) {
        return Some(node);
    }
    node["children"]
        .as_array()?
        .iter()
        .find_map(|n| heard(n, key))
}

#[test]
#[allow(
    clippy::print_stderr,
    reason = "record scroll cost in the performance log"
)]
fn scrolling_a_long_queue_keeps_only_the_nearby_rows_mounted() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(long_queue());
    let (x, y) = rt.find("queue-scroll").unwrap();
    let height = rt.presented("queue-scroll").unwrap().0[3];
    assert!(rt.find("upcoming-0").is_some());
    check_rows(&rt);
    let mut cpu = Duration::ZERO;
    for direction in [-1., 1.] {
        // Windows reports CPU in coarse steps. Measure a whole sweep,
        // including the visible-row checks, as a diagnostic.
        let start = thread::cpu_time();
        for _ in 0..8 {
            rt.wheel(x, y, direction * height * 0.75);
            rt.frame(STEP);
            check_rows(&rt);
        }
        if let (Some(start), Some(end)) = (start, thread::cpu_time()) {
            cpu += end.saturating_sub(start);
        }
        check_memory(150);
        rt.pointer_leave();
        settle(&mut rt);
        check_rows(&rt);
        let offset = rt.scroll_offset_f64("queue-scroll").unwrap().1;
        if direction < 0. {
            // A reader hears where it is among all of them, drawn or not.
            let tree = rt.accessibility_json();
            let list = heard(&tree, "queue-rows").unwrap();
            assert_eq!(list["setSize"].as_u64(), Some(300));
            let row = heard(list, "upcoming-").unwrap();
            let key = row["key"].as_str().unwrap();
            let i: usize = key["upcoming-".len()..].parse().unwrap();
            assert!(i > 20);
            assert_eq!(row["position"].as_u64(), Some(i as u64 + 1));
            assert!(
                offset > 3. * f64::from(height),
                "only scrolled {offset} points"
            );
            assert!(rt.find("upcoming-0").is_none());
        } else {
            assert!(
                offset.abs() < 1.,
                "failed to return to the top, offset {offset}"
            );
            assert!(rt.find("upcoming-0").is_some());
        }
    }
    eprintln!("4K queue, CPU time for 16 scroll steps: {cpu:?}");
    assert_idle(&mut rt);
}
