//! What Up next costs with 20 songs and with 5,000. Every number is the median of one
//! step, the frame it leads to included.
use std::time::{Duration, Instant};

use featherplay_controller::controller::{PlayerState, UiEvent};
use featherplay_core::model::TrackId;
use featherplay_core::queue::Queue;
use rune::{Env, Key, KeyEvent, Mods, Runtime, tooling::HeadlessScopeGuard};

use crate::{State, shell};

const STEP: f64 = 1. / 60.;

#[allow(
    clippy::single_range_in_vec_init,
    reason = "there is one part, and it is a range"
)]
fn window(count: usize) -> (Runtime<State>, Box<PlayerState>) {
    let mut state = super::start("still-queue", true).unwrap();
    let mut player = state.player.clone().unwrap();
    let songs = player.upcoming.iter().cycle().take(count).cloned();
    let songs: Vec<_> = songs
        .enumerate()
        .map(|(i, mut song)| {
            song.id = TrackId(format!("long-{i}"));
            song.duration = Some(Duration::from_secs(200));
            song
        })
        .collect();
    player.upcoming = songs.into();
    player.radio = false;
    player.queue.added = vec![0..2];
    state.event(UiEvent::Player(player.clone()));
    let mut rt = shell::app(state).headless_runtime((1100., 760.), Env::new(true, 1.));
    rt.check_live_only(false);
    for _ in 0..60 {
        rt.frame(STEP);
    }
    (rt, player)
}

fn median(mut step: impl FnMut(usize)) -> f64 {
    let times: Vec<_> = (0..21)
        .map(|i| {
            let start = Instant::now();
            step(i);
            start.elapsed().as_secs_f64() * 1000.
        })
        .collect();
    middle(times)
}

fn middle(mut times: Vec<f64>) -> f64 {
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

#[test]
#[ignore = "timing diagnostic, run alone on an idle machine"]
#[allow(clippy::print_stderr, reason = "it is there to be read")]
fn a_long_up_next_costs_what_a_short_one_does() {
    let _scope = HeadlessScopeGuard::enter();
    for count in [20, 5_000] {
        let (mut rt, player) = window(count);
        // It comes to rest in between.
        let [mut open, mut close] = [Vec::new(), Vec::new()];
        for _ in 0..42 {
            let start = Instant::now();
            rt.update(|s, _| s.toggle_queue());
            rt.frame(STEP);
            let spent = start.elapsed().as_secs_f64() * 1000.;
            if rt.state.queue_visible() {
                &mut open
            } else {
                &mut close
            }
            .push(spent);
            for _ in 0..60 {
                rt.frame(STEP);
            }
        }
        let [open, close] = [open, close].map(middle);
        if !rt.state.queue_visible() {
            rt.update(|s, _| s.toggle_queue());
        }
        for _ in 0..60 {
            rt.frame(STEP);
        }
        let press = |rt: &mut Runtime<State>, key: Key, mods: Mods| {
            super::tap(rt, KeyEvent { key, mods });
            rt.frame(STEP);
        };
        rt.update(|_, tx| tx.focus("upcoming-3", true));
        rt.frame(STEP);
        let one = median(|_| press(&mut rt, Key::Text(" ".into()), Mods::NONE));
        let cmd = Mods {
            cmd: true,
            ..Mods::NONE
        };
        let all = median(|_| press(&mut rt, Key::Text("a".into()), cmd));
        press(&mut rt, Key::Escape, Mods::NONE);

        let at = |rt: &Runtime<State>, i: usize| rt.find(&format!("upcoming-{i}")).unwrap();
        let ((x, from), (_, to)) = (at(&rt, 2), at(&rt, 4));
        rt.pointer_down(x, from);
        rt.pointer_move(x, from + 8.);
        rt.frame(STEP);
        let drag = median(|i| {
            rt.pointer_move(x, if i % 2 == 0 { to } else { from + 48. });
            rt.frame(STEP);
        });
        rt.pointer_up(x, from + 48.);
        rt.frame(STEP);

        rt.update(|s, _| s.toggle_queue());
        for _ in 0..60 {
            rt.frame(STEP);
        }
        let mut shorter = player.clone();
        shorter.upcoming = player.upcoming[1..].to_vec().into();
        let hidden = median(|i| {
            let next = if i % 2 == 0 { &shorter } else { &player };
            rt.update(|s, _| s.event(UiEvent::Player(next.clone())));
            rt.frame(STEP);
        });
        let songs: Vec<_> = player.upcoming.iter().cloned().collect();
        let rows: Vec<_> = (0..count - 1).collect();
        let next = median(|_| {
            let mut queue = Queue::new();
            queue.replace(songs.clone(), 0, false);
            queue.set_shuffle(true, 7);
            assert!(queue.play_next_upcoming(&rows));
        });
        eprintln!(
            "{count} songs: open {open:.2} ms, close {close:.2}, pick {one:.2}, pick all {all:.2}, \
             drag over a row {drag:.2}, change while closed {hidden:.2}, \
             shuffle and play all next {next:.2}"
        );
    }
}
