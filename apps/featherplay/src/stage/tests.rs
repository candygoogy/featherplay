//! The stage's journeys on a clock the test holds: turned round, hurried,
//! interrupted by slow frames, and at rest. Only the last paints.
use std::time::{Duration, Instant};

use featherplay_store::ReduceMotion;
use rune::{Env, Runtime, tooling::HeadlessScopeGuard};

use crate::ui::motion::speed;
use crate::{Page, State, art};

const TICK: f64 = 1. / 240.;
const FRAME: f64 = 1. / 60.;

#[derive(Clone, Copy, Debug)]
enum Journey {
    NowPlaying,
    Lyrics,
    UpNext,
    /// It moves as every menu does.
    More,
}

impl Journey {
    fn turn(self, s: &mut State) {
        match self {
            Self::NowPlaying if s.page.is_stage() => s.back(),
            Self::NowPlaying => s.navigate(Page::NowPlaying),
            Self::Lyrics if s.page == Page::Lyrics => s.navigate(Page::NowPlaying),
            Self::Lyrics => s.navigate(Page::Lyrics),
            Self::UpNext => s.toggle_queue(),
            Self::More => crate::controls::toggle_more(s),
        }
    }

    /// The slowest it may be, from the frame that starts it.
    fn rest(self) -> f64 {
        match self {
            Self::NowPlaying => 0.61,
            _ => 0.485,
        }
    }

    /// There and back.
    fn speeds(self) -> [f32; 2] {
        match self {
            Self::NowPlaying => [speed::EXPAND, speed::REVEAL],
            Self::Lyrics => [speed::REVEAL; 2],
            Self::UpNext | Self::More => [speed::REVEAL, speed::CLOSE],
        }
    }

    /// The element that travels, and the axis it travels along.
    fn mover(self) -> (&'static str, usize) {
        match self {
            Self::NowPlaying => ("now-cover", 1),
            Self::Lyrics => ("now-cover", 0),
            Self::UpNext => ("queue-ground", 0),
            // Its width runs ahead of its height, which moves as all of these do.
            Self::More => ("bar-popup-ground", 1),
        }
    }
}

struct Rig {
    rt: Runtime<State>,
    journey: Journey,
    /// Where the mover rests, closed and open. Closed is where it leaves the
    /// tree when it does not stay.
    ends: [f32; 2],
    _scope: HeadlessScopeGuard,
}

impl Rig {
    fn new(journey: Journey, motion: ReduceMotion) -> Self {
        let scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-home", true).unwrap();
        s.settings.reduce_motion = motion;
        s.settings.queue_open = false;
        s.settings.nowplaying_side_open = false;
        s.player.as_mut().unwrap().playing = false;
        let rt = crate::shell::app(s).headless_runtime((1280., 800.), Env::new(true, 1.));
        let mut rig = Self {
            rt,
            journey,
            ends: [0.; 2],
            _scope: scope,
        };
        rig.settle();
        if matches!(journey, Journey::Lyrics) {
            rig.rt
                .state
                .post()
                .send(|s: &mut State| s.navigate(Page::NowPlaying));
            rig.settle();
        }
        let closed = rig.at();
        rig.turn(TICK);
        rig.settle();
        if matches!(journey, Journey::Lyrics) {
            // The cover only makes room once the words are there.
            crate::probe::wait(&mut rig.rt.state, |s| Ok(crate::lyrics::ready(s))).unwrap();
            rig.settle();
            let first = crate::lyrics::regressions::line_key(&rig.rt);
            assert!(first.is_some(), "no words");
        }
        let open = rig.at().expect("the mover is not there");
        rig.turn(TICK);
        rig.settle();
        let closed = closed.unwrap_or(match journey {
            // It is as large as its button then.
            Journey::UpNext => crate::controls::queue_middle((1280., 800.)).0 - 18.,
            Journey::More => crate::controls::queue_middle((1280., 800.)).1 - 18.,
            // The cover comes out of the bar.
            _ => crate::controls::cover_slot((1280., 800.))[1],
        });
        rig.ends = [closed, open];
        rig
    }

    fn settle(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut still = 0;
        while still < 8 {
            assert!(Instant::now() < deadline, "the window never came to rest");
            let before = self.rt.stats.commits;
            self.rt.step_headless(0.1);
            if !art::perf_ready(&self.rt.state) {
                std::thread::park_timeout(Duration::from_millis(1));
                still = 0;
            } else if self.rt.stats.commits == before && !self.rt.state.scene.moving() {
                still += 1;
            } else {
                still = 0;
            }
        }
    }

    /// Change the target and draw the frame that answers.
    fn turn(&mut self, dt: f64) {
        let journey = self.journey;
        self.rt
            .state
            .post()
            .send(move |s: &mut State| journey.turn(s));
        self.rt.step_headless(dt);
    }

    fn at(&self) -> Option<f32> {
        let (key, axis) = self.journey.mover();
        Some(self.rt.presented(key)?.0[axis])
    }

    fn span(&self) -> f32 {
        (self.ends[1] - self.ends[0]).abs()
    }

    /// How much of the way is done, from closed to open.
    fn done(&self) -> f32 {
        self.at()
            .map_or(0., |at| (at - self.ends[0]) / (self.ends[1] - self.ends[0]))
    }

    /// Turn, and let it have the time it may take. One more frame drops what
    /// only the movement needed.
    fn turn_and_wait(&mut self) {
        self.turn(FRAME);
        self.wait(0.);
    }

    fn wait(&mut self, mut spent: f64) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while spent < self.journey.rest() + FRAME {
            // Opening the song asks for its large cover again. The decoder
            // runs in real time. Keep the stage clock still until it answers
            // so the cover's own fade cannot start just as the stage rests.
            if !art::perf_ready(&self.rt.state) {
                assert!(Instant::now() < deadline, "a cover never came");
                std::thread::park_timeout(Duration::from_millis(1));
                self.rt.step_headless(0.);
                continue;
            }
            self.rt.step_headless(FRAME);
            spent += FRAME;
        }
    }

    /// It is there, the movement wants nothing more, and the window is silent
    /// soon after. Rune still sharpens text that was scaled, and a list that
    /// changed is read once 0.3 s later. Neither draws the view again.
    fn assert_rests(&mut self, open: f32, what: &str) {
        let what = format!("{:?}, {what}", self.journey);
        assert!((self.done() - open).abs() < 0.001, "{what}: not there");
        assert!(!self.rt.state.scene.moving(), "{what}: still moving");
        let commits = self.rt.stats.commits;
        assert_eq!(idle_wakes(&mut self.rt), 0, "{what}: woke for nothing");
        for _ in 0..4 {
            self.rt.frame(0.1);
        }
        assert!(!self.rt.frame(FRAME), "{what}: still drawing");
        assert_eq!(self.rt.wake_deadline(), None, "{what}: left a wake behind");
        assert_eq!(self.rt.stats.commits, commits, "{what}: drew after rest");
    }

    /// Back to the start, whichever way it was going.
    fn close(&mut self) {
        self.settle();
        if self.done() > 0.5 {
            self.turn(FRAME);
            self.settle();
        }
    }
}

/// Follow its wakes until it is silent, and count those that change no picture.
/// A list that changed is read once for the songs to prepare, and the answer to
/// that arrives soon after, once. Neither has to draw.
fn idle_wakes(rt: &mut Runtime<State>) -> usize {
    let mut idle = 0;
    // The first picture is painted whole.
    rt.frame(0.);
    let mut due = false;
    for _ in 0..16 {
        let Some(wait) = rt.next_wake() else {
            return idle;
        };
        let waited = rt.state.prepare.waits();
        let heard = rt.state.heard;
        // A wait is cut to nanoseconds. Not a hair too early, or it wakes twice.
        rt.frame((wait.as_secs_f64() + 1e-6).max(TICK));
        if waited && !rt.state.prepare.waits() {
            due = true;
        } else if rt.frame_cache_counts().paint_misses == 0 {
            // A wake that brings nothing is not the answer.
            let answer = due && rt.state.heard > heard;
            due &= !answer;
            idle += usize::from(!answer);
        }
    }
    panic!("it never fell silent");
}

/// It starts from the last frame and its speed.
fn turns_round(rig: &mut Rig) {
    let journey = rig.journey;
    for opening in [true, false] {
        // The closing stage leaves the tree before it is all the way home.
        for frames in [8, 14, 28] {
            rig.turn(TICK);
            let mut last = [rig.at().unwrap_or(rig.ends[0]); 2];
            for _ in 0..frames {
                rig.rt.step_headless(TICK);
                last = [last[1], rig.at().expect("left early")];
            }
            let name = format!("{journey:?}, opening {opening}, {frames} frames");
            assert!(last[0] != last[1], "{name}: it never set off");
            rig.turn(TICK);
            let turned = rig.at().expect("left on turning round");
            assert!(
                (turned - last[1]).abs() <= 1.,
                "{name}: jumped from {} to {turned}",
                last[1]
            );
            rig.rt.step_headless(TICK);
            let (before, after) = (last[1] - last[0], rig.at().unwrap() - turned);
            // What the two springs can pull between these frames, from where it
            // was and how fast it went: half of the time belongs to each.
            let (far, fast) = (rig.span(), before.abs() / TICK as f32);
            let done = ((last[1] - rig.ends[0]) / (rig.ends[1] - rig.ends[0])).abs();
            let left = if opening { 1. - done } else { done };
            let [there, back] = journey.speeds();
            let [old, new] = if opening {
                [there, back]
            } else {
                [back, there]
            };
            let pull = |omega: f32, left: f32| omega * (omega * left * far + 2. * fast);
            let pull = 0.5 * (pull(old, left) + pull(new, 1. - left)) * (TICK * TICK) as f32;
            assert!(
                (after - before).abs() <= pull + 0.05,
                "{name}: moved {before} px a frame, then {after}, with {pull} allowed"
            );
            rig.settle();
            assert!((rig.done() - f32::from(!opening)).abs() < 0.001, "{name}");
        }
        rig.turn(TICK);
        rig.settle();
    }
}

fn ten_quick_reversals_end_where_the_last_one_points(rig: &mut Rig) {
    for turns in [10, 11] {
        for i in 0..turns {
            rig.turn(FRAME);
            for _ in 0..i % 4 {
                rig.rt.step_headless(FRAME);
                assert!((-0.001..=1.001).contains(&rig.done()), "{:?}", rig.journey);
            }
        }
        rig.wait(0.);
        rig.assert_rests(f32::from(turns % 2 == 1), &format!("{turns} turns"));
    }
}

fn a_slow_first_frame_delays_the_start(rig: &mut Rig) {
    for late in [0.1, 0.25] {
        rig.close();
        rig.turn(FRAME);
        rig.rt.step_headless(late);
        let done = rig.done();
        // One frame of a spring from rest.
        let way = rig.journey.speeds()[0] * FRAME as f32;
        let most = 1. - (1. + way) * (-way).exp();
        assert!(
            done > 0. && done < most + 0.002,
            "{:?}: a {late} s frame used up {done} of the way",
            rig.journey
        );
    }
}

fn a_slow_frame_midway_keeps_time_and_never_overshoots(rig: &mut Rig) {
    for late in [0.1, 0.25] {
        let [slow, steady] = [true, false].map(|slow| {
            rig.close();
            rig.turn(FRAME);
            for _ in 0..4 {
                rig.rt.step_headless(FRAME);
            }
            let before = rig.done();
            if slow {
                rig.rt.step_headless(late);
            } else {
                for _ in 0..(late * 240.).round() as usize {
                    rig.rt.step_headless(TICK);
                }
            }
            let after = rig.done();
            assert!(before < after && after <= 1., "{before} to {after}");
            rig.wait(4. * FRAME + late);
            rig.assert_rests(1., &format!("{late} s frame"));
            after * rig.span()
        });
        assert!((slow - steady).abs() < 1., "{slow}, {steady}");
    }
}

fn keeps_its_word(journey: Journey) {
    let mut rig = Rig::new(journey, ReduceMotion::Off);
    turns_round(&mut rig);
    rig.close();
    for open in [1., 0.] {
        rig.turn_and_wait();
        rig.assert_rests(open, "in time");
    }
    ten_quick_reversals_end_where_the_last_one_points(&mut rig);
    a_slow_first_frame_delays_the_start(&mut rig);
    a_slow_frame_midway_keeps_time_and_never_overshoots(&mut rig);
}

#[test]
fn the_song_keeps_time_however_it_is_turned() {
    keeps_its_word(Journey::NowPlaying);
}

#[test]
fn the_lyrics_keep_time_however_they_are_turned() {
    keeps_its_word(Journey::Lyrics);
}

#[test]
fn up_next_keeps_time_however_it_is_turned() {
    keeps_its_word(Journey::UpNext);
}

#[test]
fn explore_and_history_share_the_page_edge_on_both_sides_of_a_fold() {
    let _scope = HeadlessScopeGuard::enter();
    for (page, key, reach) in [
        (
            "still-explore",
            "home-releases",
            crate::ui::size::Class::Wide.inset(),
        ),
        (
            "still-history",
            "home-history",
            crate::ui::tokens::space::ROW_REACH,
        ),
    ] {
        let mut s = crate::probe::start(page, true).unwrap();
        crate::probe::wait(&mut s, crate::home::perf_ready).unwrap();
        s.settings.queue_open = false;
        s.settings.reduce_motion = ReduceMotion::Off;
        let mut rt = crate::shell::app(s).headless_runtime((1100., 960.), Env::new(true, 1.));
        for (width, shut, open) in [
            (1100., 272., 112.),
            (1568., 272., 272.),
            (2560., 272., 272.),
            (3840., 272., 272.),
        ] {
            rt.set_viewport((width, 960.), 1.);
            rt.frame(0.);
            for target in [open, shut] {
                rt.update(|s, _| s.toggle_queue());
                for _ in 0..40 {
                    rt.frame(FRAME);
                    let left = rt.presented(key).unwrap().0[0] + reach;
                    let expected = shut + (open - shut) * rt.state.scene.beside();
                    if page == "still-explore" {
                        let [x, _, w, _] = rt.presented("shelf-window").unwrap().0;
                        let right = width - super::PANEL * rt.state.scene.beside();
                        assert!(
                            (x + w - right).abs() <= 1.,
                            "shelf at {width}: {} vs {right}",
                            x + w
                        );
                    }
                    assert!(
                        (left - expected).abs() <= 1.,
                        "{page} {width}: {left} vs {expected}"
                    );
                }
                assert_eq!(rt.presented(key).unwrap().0[0] + reach, target);
            }
        }
    }
}

#[test]
fn pages_follow_only_a_retreating_sidebar_even_when_the_panel_turns_around() {
    let _scope = HeadlessScopeGuard::enter();
    for (page, key) in [
        ("album", "browse-head"),
        ("artist", "browse-head"),
        ("search", "browse-head"),
        ("history", "home-history"),
        ("still-home", "home-feed"),
        ("explore", "home-releases"),
        ("library", "library-shelf"),
        ("playlist", "browse-head"),
        ("stats", "stats-periods"),
        ("import", "import-page"),
        ("job", "import-head"),
        ("settings", "preferences-title"),
    ] {
        let import = matches!(page, "import" | "job");
        let mut state =
            crate::probe::start(if import { "still-home" } else { page }, true).unwrap();
        state.settings.reduce_motion = ReduceMotion::Off;
        let mut rt = crate::shell::app(state).headless_runtime((2560., 850.), Env::new(true, 1.));
        if import {
            let what = if page == "job" { "done" } else { "start" };
            rt.update(|s, tx| crate::imports::preview(s, what, tx).unwrap());
        }
        // Every page in the widest window. The folds below it are the same column.
        let widths: &[_] = match page {
            "settings" => &[(2560., 0.), (1100., 368.), (985., 224.), (800., 224.)],
            "history" => &[
                (2560., 0.),
                (2120., 0.),
                (1800., 0.),
                (985., 0.),
                (800., 72.),
            ],
            "explore" | "still-home" => &[(2560., 0.), (800., 72.)],
            _ => &[(2560., 0.)],
        };
        for &(width, travel) in widths {
            rt.set_viewport((width, 850.), 1.);
            rt.frame(0.);
            rt.frame(0.25);
            crate::browse::tests::wait_for(&mut rt, key, |rt| rt.presented(key).is_some());
            let x = |rt: &Runtime<State>| rt.presented(key).unwrap().0[0];
            let rest = x(&rt);
            let sheet = rt.presented("page-sheet").unwrap().0;
            for frames in [5, 30, 30, 30] {
                rt.update(|s, _| s.toggle_queue());
                for _ in 0..frames {
                    let prev = x(&rt);
                    rt.step_headless(FRAME);
                    let expected = rest - travel * rt.state.scene.page_slide();
                    assert!(
                        (x(&rt) - expected).abs() <= 1.,
                        "{page} at {width}: {} instead of {expected}",
                        x(&rt)
                    );
                    assert!(
                        (prev - x(&rt)).abs() < 80_f32.max(travel * 0.4),
                        "{page} jumped"
                    );
                    if width >= 1800. {
                        assert_eq!(rt.presented("page-sheet").unwrap().0, sheet);
                    } else {
                        let at = rt.presented("page-sheet").unwrap().0[0];
                        assert!(
                            (at - (sheet[0] + expected - rest)).abs() <= 1.,
                            "{page} sheet at {width}"
                        );
                        if travel > 0. && at >= 1. {
                            let side = if page == "settings" {
                                "preferences-side"
                            } else {
                                "sidebar-slot"
                            };
                            let [start, _, w, _] = rt.presented(side).unwrap().0;
                            assert!(
                                (start + w - at).abs() <= 1.,
                                "{side} crossed the page at {width}"
                            );
                        }
                    }
                }
            }
            assert_eq!(x(&rt), rest);
        }
    }
}

#[test]
fn a_menu_keeps_time_however_it_is_turned() {
    keeps_its_word(Journey::More);
}

#[test]
fn a_wake_that_draws_nothing_is_found() {
    let mut rig = Rig::new(Journey::UpNext, ReduceMotion::Off);
    assert_eq!(idle_wakes(&mut rig.rt), 0);
    let soon = Duration::from_millis(30);
    rig.rt.update(move |_, tx| {
        tx.live_only();
        tx.wake_after(soon);
    });
    assert_eq!(idle_wakes(&mut rig.rt), 1);
}

#[test]
fn nothing_travels_with_reduced_motion() {
    use Journey::{Lyrics, More, NowPlaying, UpNext};
    for journey in [NowPlaying, Lyrics, UpNext, More] {
        let mut rig = Rig::new(journey, ReduceMotion::On);
        for open in [1., 0.] {
            rig.turn(FRAME);
            // What dissolves stands at one of its ends all the way.
            let mut was = rig.done();
            for _ in 0..12 {
                let done = rig.done();
                assert!(
                    done.abs() < 0.001 || (done - 1.).abs() < 0.001,
                    "{journey:?} travelled"
                );
                assert!(
                    (done - open).abs() <= (was - open).abs(),
                    "{journey:?} went back"
                );
                was = done;
                rig.rt.step_headless(FRAME);
            }
            rig.settle();
            rig.assert_rests(open, "reduced");
        }
    }
}

/// The bar and what stands over it end at the same distance from the window's edges.
#[test]
fn the_bar_is_as_wide_as_what_it_belongs_to() {
    for width in [480., 800., 1040., 1280., 1919., 1920., 2560., 3840.] {
        let class = crate::ui::size::Class::of(width);
        let gap = class.bar_gap();
        let [x, _, wide, _] = crate::controls::outer((width, 900.));
        assert_eq!([x, x + wide], [gap, width - gap], "{width}");
        if class > crate::ui::size::Class::Medium {
            assert_eq!(super::next_at(width) + 400., x + wide, "{width}");
        }
    }
}

#[test]
fn a_narrow_page_ends_where_up_next_begins() {
    let _scope = HeadlessScopeGuard::enter();
    for size in [(480., 600.), (480., 1100.), (1000., 760.)] {
        let mut s = crate::probe::start("still-home", true).unwrap();
        s.settings.reduce_motion = ReduceMotion::Off;
        s.settings.queue_open = false;
        let mut rt = crate::shell::app(s).headless_runtime(size, Env::new(true, 1.));
        let narrow = size.0 < 800.;
        let foot = |rt: &Runtime<State>| {
            let [_, y, _, h] = rt.presented("page-body").unwrap().0;
            y + h
        };
        let top = |rt: &Runtime<State>| Some(rt.presented("queue-ground")?.0[1]);
        rt.frame(0.);
        assert_eq!(foot(&rt), size.1);
        for opens in [true, false] {
            rt.update(|s, _| s.toggle_queue());
            let mut on_its_way = 0;
            for _ in 0..60 {
                rt.frame(FRAME);
                let foot = foot(&rt);
                let Some(top) = top(&rt).filter(|_| narrow) else {
                    assert_eq!(foot, size.1, "{size:?}");
                    continue;
                };
                // It comes out of the bar, and the page goes with it from its
                // own foot.
                let over = foot - top;
                assert!((19.5..90.).contains(&over), "{size:?}: {foot}, {top}");
                on_its_way += usize::from(over > 20.5);
            }
            let top = top(&rt);
            assert_eq!(top.is_some(), opens);
            if narrow {
                assert!(on_its_way > 3, "{size:?}: it jumped");
                let end = top.map_or(size.1, |top| top + 20.);
                assert!((foot(&rt) - end).abs() < 0.5, "{size:?}: not at {end}");
            }
        }
    }
}

/// Rune leaves live values out of what it draws while other windows cover this one, and that
/// picture is still there when they go.
#[cfg(windows)]
#[test]
fn up_next_opened_under_another_window_is_drawn_in_its_place() {
    let mut rig = Rig::new(Journey::UpNext, ReduceMotion::Off);
    rig.turn_and_wait();
    let place = |rig: &Rig| rig.rt.presented("queue-ground").unwrap().0;
    let open = place(&rig);
    rig.turn_and_wait();
    rig.rt.set_live_visible(false);
    rig.turn(FRAME);
    // It was built for this picture. Once Rune puts it in its place itself, `covered` can go.
    assert_ne!(place(&rig), open);
    crate::renderer::covered::place(rig.rt.core_mut());
    rig.rt.core_mut().settle_reveal();
    rig.rt.frame(0.);
    assert_eq!(place(&rig), open);
}

#[cfg(windows)]
#[test]
fn a_covered_resize_places_up_next_in_the_first_frame() {
    let mut rig = Rig::new(Journey::UpNext, ReduceMotion::Off);
    rig.turn_and_wait();
    rig.rt.set_live_visible(false);
    for (width, height) in [(2560., 1392.), (1280., 830.)] {
        rig.rt.set_viewport((width, height), 1.);
        // The new view binds the panel's position during this frame.
        let hidden = crate::renderer::covered::sample(rig.rt.core_mut()).unwrap();
        rig.rt.core_mut().settle_reveal();
        rig.rt.frame(FRAME);
        rig.rt.core_mut().frame.live.state = hidden;
        assert_eq!(rig.at(), Some(width - crate::scene::PANEL));
    }
}
