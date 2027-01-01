//! Queue travel in logical pixels, sampled from the original wheel::Glide
//! (995a2e1f). Use Rune's clock and observe the scroll view itself.

use featherplay_controller::controller::{Action, QueueAction};
use rune::{Runtime, WheelEvent, tooling::HeadlessScopeGuard};

use super::ceilings::{long_queue, settle, window};
use crate::State;

const QUEUE: &str = "queue-scroll";

const NOTCH: &[(u32, f64)] = &[
    (0, 0.),
    (45, 26.25),
    (90, 45.),
    (135, 56.25),
    (180, 60.),
    (400, 60.),
];

fn windows_wheel(rt: &Runtime<State>, ticks: f32) -> WheelEvent {
    // Mirror Rune's Windows host for WM_MOUSEWHEEL, including the default
    // three scroll lines if the app leaves the distance to the system.
    let points = rt.wheel_line().unwrap_or(100.) / rt.zoom();
    WheelEvent::new(0., points * ticks)
        .notch(ticks.fract() == 0.)
        .ticks(Some(ticks))
        .ticks_x(Some(0.))
}

/// Each sample is (ms since this input, travel since this input).
#[track_caller]
fn turn(rt: &mut Runtime<State>, ticks: f32, samples: &[(u32, f64)]) {
    trace(rt, QUEUE, windows_wheel(rt, ticks), samples);
}

#[track_caller]
fn trace(rt: &mut Runtime<State>, key: &str, event: WheelEvent, samples: &[(u32, f64)]) {
    let start = rt.scroll_offset_f64(key).unwrap().1;
    let (x, y) = rt.find(key).unwrap();
    rt.wheel_event(event.at(x, y));
    let mut previous = 0;
    for &(ms, expected) in samples {
        rt.frame(f64::from(ms - previous) / 1000.);
        previous = ms;
        let travel = rt.scroll_offset_f64(key).unwrap().1 - start;
        assert!(
            (travel - expected).abs() < 0.001,
            "{event:?} from {start} at {ms} ms moved {travel} px, expected {expected}"
        );
    }
}

fn check_rest(rt: &mut Runtime<State>) {
    rt.pointer_leave();
    settle(rt);
    assert!(!rt.frame(1. / 60.), "still animating after settling");
    assert_eq!(rt.wake_deadline(), None);
}

fn hover_and_click(rt: &mut Runtime<State>, prefix: &str, to: usize) {
    let lit = |rt: &Runtime<State>| {
        rt.elements().into_iter().find_map(|row| {
            let key = row.key?;
            let index = key.strip_prefix(prefix)?.parse::<usize>().ok()?;
            (row.effective_fill?.a > 0.001).then_some(index)
        })
    };
    let (x, y) = rt.find(&format!("{prefix}6")).unwrap();
    rt.pointer_move(x, y);
    settle(rt);
    assert_eq!(lit(rt), Some(6));
    rt.wheel_event(
        WheelEvent::new(0., -240.)
            .at(x, y)
            .notch(true)
            .ticks(Some(-4.)),
    );
    rt.frame(0.);
    rt.frame(0.075);
    rt.pointer_move(x + 3., y);
    rt.frame(0.075);
    assert_eq!(lit(rt), None, "a passing row lit up");
    settle(rt);
    assert_eq!(lit(rt), None, "a row lit up at rest");

    // At 4 px of movement, the row now under the pointer takes hover.
    rt.pointer_move(x + 4., y);
    settle(rt);
    assert_eq!(lit(rt), Some(to));
    rt.pointer_down(x + 4., y);
    rt.frame(0.);
    rt.pointer_up(x + 4., y);
    rt.frame(0.);
}

#[test]
fn queue_rows_wait_for_real_pointer_movement_after_scrolling() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(long_queue());
    let mut actions = rt.state.transport.capture_actions();
    // 240 px are five of its rows.
    hover_and_click(&mut rt, "upcoming-", 11);
    for _ in 0..120 {
        rt.frame(1. / 60.); // the list glides back to the top
    }
    assert_eq!(rt.scroll_offset_f64(QUEUE).unwrap().1, 0.);
    let rows = &rt.state.player.as_ref().unwrap().upcoming;
    let skips: Vec<_> = std::iter::from_fn(|| actions.try_recv().ok())
        .filter_map(|a| match a {
            Action::QueueFrom(QueueAction::SkipTo(id), ..) => rows.row(id),
            _ => None,
        })
        .collect();
    assert_eq!(skips, [11]);
}

#[test]
fn playlist_rows_wait_for_real_pointer_movement_after_scrolling() {
    let _scope = HeadlessScopeGuard::enter();
    let s = super::start("long-playlist", true).unwrap();
    let mut rt = crate::shell::app(s).headless_runtime((1440., 1080.), rune::Env::new(true, 1.));
    rt.frame(0.);
    settle(&mut rt);
    hover_and_click(&mut rt, "playlist-pick-", 10);
    assert!(crate::playlists::selected(&rt.state, 10));
}

#[test]
fn a_hand_that_drifts_while_the_wheel_turns_builds_no_view() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(long_queue());
    let lit = |rt: &Runtime<State>| {
        rt.elements().into_iter().any(|row| {
            row.key.is_some_and(|key| key.starts_with("upcoming-"))
                && row.effective_fill.is_some_and(|fill| fill.a > 0.001)
        })
    };
    let (x, y) = rt.find("upcoming-6").unwrap();
    rt.pointer_move(x, y);
    settle(&mut rt);
    assert!(lit(&rt));
    let step = |rt: &mut Runtime<State>, x: f32| {
        rt.wheel_event(WheelEvent::new(0., -15.).at(x, y).ticks(Some(-0.25)));
        rt.frame(1. / 120.);
    };
    step(&mut rt, x);
    let (top, rebuilds) = (rt.scroll_offset_f64(QUEUE).unwrap().1, rt.stats.rebuilds);
    let mut at = x;
    for i in 0..30 {
        if i % 3 == 1 {
            at += if i % 2 == 0 { 6. } else { -6. };
            rt.pointer_move(at, y);
        }
        step(&mut rt, at);
        assert!(rt.state.wheel.held());
    }
    assert!(rt.scroll_offset_f64(QUEUE).unwrap().1 > top + 200.);
    assert_eq!(
        rt.stats.rebuilds, rebuilds,
        "the drift built the view again"
    );

    // What moved after the last step counts once the list stands.
    rt.pointer_move(at + 5., y);
    rt.frame(1. / 120.);
    assert!(rt.state.wheel.held());
    settle(&mut rt);
    assert!(!rt.state.wheel.held());
    assert!(lit(&rt));

    // A hand on its way elsewhere is not held up by the list.
    step(&mut rt, at + 5.);
    assert!(rt.state.wheel.held());
    rt.pointer_move(at + 35., y);
    assert!(!rt.state.wheel.held());
}

#[test]
fn queue_wheel_carries_speed_into_the_next_notch_and_reverses() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(long_queue());
    turn(&mut rt, -1., NOTCH);

    // A second notch halfway through adds to the remaining 15 px. The
    // 4 ms steps on either side of the turn test for a pause or a kick.
    turn(&mut rt, -1., &[(86, 43.63704), (90, 45.)]);
    turn(
        &mut rt,
        -1.,
        &[
            (0, 0.),
            (4, 1.3842),
            (45, 20.15625),
            (90, 45.),
            (180, 75.),
            (310, 75.),
        ],
    );

    // A second notch belongs to the original list until the glide lands,
    // even after the host's 100 ms timeout over the volume controls.
    let before = rt.scroll_offset_f64(QUEUE).unwrap().1;
    turn(&mut rt, -1., &[(120, 53.33333)]);
    let (bx, by) = rt.find("player-bar").unwrap();
    rt.pointer_move(bx, by);
    rt.wheel_event(
        WheelEvent::new(0., -60.)
            .at(bx, by)
            .ticks(Some(-1.))
            .notch(true),
    );
    rt.frame(0.);
    rt.frame(0.2);
    assert!((rt.scroll_offset_f64(QUEUE).unwrap().1 - before - 120.).abs() < 0.001);

    // Reverse away from the top so clipping cannot hide overshoot.
    turn(&mut rt, -1., &[(90, 45.)]);
    turn(
        &mut rt,
        1.,
        &[
            (4, -1.97778),
            (45, -19.6875),
            (90, -33.75),
            (180, -45.),
            (310, -45.),
        ],
    );
    check_rest(&mut rt);

    let (x, y) = rt.find(QUEUE).unwrap();
    rt.pointer_move(x, y);
    turn(&mut rt, -1., &NOTCH[..2]);
    let key = rune::KeyEvent::from(rune::Key::Home);
    rt.key(key.clone());
    rt.key_up(key);
    rt.frame(0.);
    rt.frame(0.18);
    assert_eq!(
        rt.scroll_offset_f64(QUEUE).unwrap().1,
        0.,
        "Home should cancel pending travel"
    );

    // Press the already selected tab during a glide. The press itself
    // stops the list, even outside the viewport. Release can't restart it.
    turn(&mut rt, -1., &[(45, 26.25)]);
    let stopped = rt.scroll_offset_f64(QUEUE).unwrap().1;
    let (x, y) = rt.find("queue-tab-up-next").unwrap();
    rt.pointer_down(x, y);
    rt.frame(0.);
    rt.frame(0.18);
    assert_eq!(rt.scroll_offset_f64(QUEUE).unwrap().1, stopped);
    rt.pointer_up(x, y);
    check_rest(&mut rt);
    assert_eq!(rt.scroll_offset_f64(QUEUE).unwrap().1, stopped);

    // Input callbacks can be batched. The earlier wheel action is still
    // pending when this press is delivered by the window observer.
    let (qx, qy) = rt.find(QUEUE).unwrap();
    rt.wheel_event(
        WheelEvent::new(0., -60.)
            .notch(true)
            .ticks(Some(-1.))
            .at(qx, qy),
    );
    rt.pointer_down(x, y);
    rt.frame(0.);
    rt.frame(0.18);
    assert_eq!(
        rt.scroll_offset_f64(QUEUE).unwrap().1,
        stopped,
        "wheel preceded a press in the same frame"
    );
    assert!(!rt.state.wheel.held());
    rt.pointer_up(x, y);
}

#[test]
fn queue_wheel_eases_fine_steps_for_a_shorter_time_and_respects_reduced_motion() {
    let _scope = HeadlessScopeGuard::enter();
    // At 120% zoom a 60-point notch reaches the handler as 50 points.
    // Rune can omit the tick count on whole steps in a fine stream.
    let mut state = long_queue();
    state.settings.zoom = 120;
    let mut rt = window(state);
    assert_eq!(rt.zoom(), 1.2);
    turn(
        &mut rt,
        -0.125,
        &[(0, 0.), (30, 5.625), (60, 7.5), (450, 7.5)],
    );
    // A whole notch inside the 500 ms fine stream still takes 60 ms.
    // At 550 ms that glide has landed and a notch takes 180 ms again.
    turn(&mut rt, -1., &[(30, 45.), (60, 60.), (100, 60.)]);
    turn(&mut rt, -1., &[(90, 45.), (180, 60.)]);

    // A fractional XI2 valuator on either axis marks the whole input as fine.
    trace(
        &mut rt,
        QUEUE,
        WheelEvent::new(-6.25, -50.)
            .ticks_x(Some(-0.125))
            .ticks(Some(-1.)),
        &[(30, 45.), (60, 60.), (600, 60.)],
    );

    // Switching from a wheel to a touchpad inside the fine interval must
    // not turn a phased, notch-sized pixel packet into another wheel step.
    turn(&mut rt, -0.125, &[(60, 7.5)]);
    trace(
        &mut rt,
        QUEUE,
        WheelEvent::new(0., -50.)
            .precise(true)
            .phase(rune::GesturePhase::Began),
        &[(0, 50.), (80, 50.)],
    );

    trace(
        &mut rt,
        QUEUE,
        WheelEvent::new(0., 0.)
            .precise(true)
            .phase(rune::GesturePhase::Ended),
        &[(0, 0.)],
    );

    // A precise pixel delta carries no tick count and needs no easing.
    trace(
        &mut rt,
        QUEUE,
        WheelEvent::new(0., -13.25).precise(true),
        &[(0, 13.25), (600, 13.25)],
    );
    // At rest even a pixel delta the size of one notch stays direct.
    trace(
        &mut rt,
        QUEUE,
        WheelEvent::new(0., -50.).precise(true),
        &[(0, 50.), (600, 50.)],
    );

    let start = rt.scroll_offset_f64(QUEUE).unwrap().1;
    turn(&mut rt, -1., &NOTCH[..2]);
    rt.set_system_reduced_motion(true);
    rt.frame(0.);
    assert!(rt.reduced_motion());
    assert!(
        (rt.scroll_offset_f64(QUEUE).unwrap().1 - start - 60.).abs() < 0.001,
        "enabling reduced motion must land immediately"
    );
    turn(&mut rt, 1., &[(0, -60.), (180, -60.)]);

    // Instant scroll has no remaining travel. A second notch over the
    // sibling control must land there, even within Rune's input latch.
    let before = rt.scroll_offset_f64(QUEUE).unwrap().1;
    let (bx, by) = rt.find("player-bar").unwrap();
    let (qx, qy) = rt.find(QUEUE).unwrap();
    for (x, y, expected) in [(bx, by, 0.), (qx, qy, 60.), (bx, by, 60.)] {
        rt.pointer_move(x, y);
        rt.frame(0.);
        rt.wheel_event(
            WheelEvent::new(0., -50.)
                .at(x, y)
                .notch(true)
                .ticks(Some(-1.))
                .ticks_x(Some(0.)),
        );
        rt.frame(0.);
        rt.frame(0.04);
        let distance = rt.scroll_offset_f64(QUEUE).unwrap().1 - before;
        assert!(
            (distance - expected).abs() < 0.001,
            "at {x}, {y} moved {distance}, expected {expected}"
        );
    }
    check_rest(&mut rt);
}

#[test]
fn a_spinning_wheel_keeps_its_pace_through_whole_steps() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(long_queue());
    let (x, y) = rt.find(QUEUE).unwrap();
    let offset = |rt: &Runtime<State>| rt.scroll_offset_f64(QUEUE).unwrap().1;
    let start = offset(&rt);
    // Half a notch, then one notch every six frames at 240 Hz. Rune
    // reports those whole packets as precise while the wheel keeps turning.
    for packet in 0..=28 {
        let ticks = if packet == 0 { -0.5 } else { -1. };
        rt.wheel_event(windows_wheel(&rt, ticks).at(x, y));
        for _ in 0..6 {
            let before = offset(&rt);
            rt.frame(1. / 240.);
            let moved = offset(&rt) - before;
            // Once at speed the list travels 60 points in six frames,
            // including when the half-second hold on the first step expires.
            if packet >= 12 {
                assert!((9.0..=11.0).contains(&moved), "packet {packet}: {moved}");
            }
        }
    }
    rt.frame(0.25);
    assert!((offset(&rt) - start - 28.5 * 60.).abs() < 0.001);
    // Rune can still strip this notch, but the spin has stopped.
    turn(&mut rt, -1., NOTCH);
}

#[test]
fn the_same_notch_moves_home_and_a_long_playlist_and_stops_on_navigation() {
    use rune::Env;
    let _scope = HeadlessScopeGuard::enter();
    for page in ["home", "long-playlist"] {
        let s = super::start(page, true).unwrap();
        let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), Env::new(true, 1.));
        rt.frame(0.);
        settle(&mut rt);
        let key = rt
            .elements()
            .into_iter()
            .filter_map(|row| row.key)
            .find(|key| {
                key == "home-feed"
                    || key
                        .strip_prefix("browse-")
                        .is_some_and(|id| id.parse::<u64>().is_ok())
            })
            .unwrap_or_else(|| panic!("{page} scroll view"));
        let wheel = WheelEvent::new(0., -60.).notch(true).ticks(Some(-1.));
        trace(&mut rt, &key, wheel, NOTCH);
        trace(&mut rt, &key, wheel, &NOTCH[..2]);
        let (x, y) = rt.find("settings").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.);
        rt.frame(0.25);
        assert!(rt.state.page == crate::Page::Settings);
        assert!(rt.scroll_offset_f64(&key).is_none());
        assert_eq!(rt.scroll_offset_f64("preferences-scroll").unwrap().1, 0.);
    }
}
