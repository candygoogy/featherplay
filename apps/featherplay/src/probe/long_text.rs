//! What long comments and long lyrics do in the frames that bring something new. A
//! screen at 240 Hz gives each of them 4 ms, so these count the views, on any machine.

use rune::{Env, RendererKind, Runtime, WheelEvent, tooling::HeadlessScopeGuard};

use super::ceilings::{set_song_ms, settle, start_playing};
use crate::{State, lyrics, queue::comments::long, shell};

const FRAME: f64 = 1. / 240.;

fn window(state: State) -> Runtime<State> {
    let mut rt: Runtime<State> =
        shell::app(state).headless_runtime((2560., 1440.), Env::new(true, 1.5));
    rt.set_renderer_kind(RendererKind::Gpu);
    // That check builds the view once more, which is counted too.
    rt.check_live_only(false);
    rt.frame(0.);
    // The discussion opens for about as long as `settle` waits in all.
    for _ in 0..60 {
        rt.frame(1. / 60.);
    }
    settle(&mut rt);
    rt
}

fn comments() -> Runtime<State> {
    window(super::start("still-long-comments", true).unwrap())
}

/// Everybody on screen has their picture.
fn answered(rt: &mut Runtime<State>) {
    let mut n = 0;
    while long::waits(&rt.state) {
        n += 1;
        rt.state.post().send(move |s| {
            long::picture(s, n);
        });
        rt.frame(FRAME);
    }
    assert!(n > 0, "nobody had a picture to wait for");
    settle(rt);
}

/// Turn the wheel over this list for so many frames, and count the whole views.
fn turn(rt: &mut Runtime<State>, list: &str, ticks: f32, frames: usize) -> (u64, u64) {
    let [x, y, w, h] = rt.presented(list).unwrap().0;
    let was = rt.stats;
    for _ in 0..frames {
        let wheel = WheelEvent::new(0., 60. * ticks).at(x + w * 0.5, y + h * 0.5);
        rt.wheel_event(wheel.ticks(Some(ticks)).ticks_x(Some(0.)));
        rt.frame(FRAME);
    }
    let now = rt.stats;
    (now.rebuilds - was.rebuilds, now.remounts - was.remounts)
}

#[test]
fn a_picture_beside_a_comment_asks_for_no_view() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = comments();
    assert!(long::waits(&rt.state), "nobody waits for a picture");
    let was = rt.stats.rebuilds;
    for n in 0..4 {
        rt.state.post().send(move |s| {
            assert!(long::picture(s, n));
        });
        rt.frame(FRAME);
        rt.frame(FRAME);
    }
    assert_eq!(rt.stats.rebuilds, was, "views for four pictures");
}

#[test]
fn comments_come_in_without_a_view_of_the_whole_window() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = comments();
    answered(&mut rt);
    let (views, mounts) = turn(&mut rt, "comments-scroll", -0.5, 240);
    assert!(mounts > 5, "only {mounts} mounts");
    assert!(views <= 2, "{views} views, {mounts} mounts");
}

#[test]
fn the_words_scroll_without_a_view_of_the_whole_window() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = super::start("still-lyrics", true).unwrap();
    lyrics::preview_words(&mut s, "long");
    let mut rt = window(s);
    let list = lyrics::page_list(&rt.state);
    let was = rt.retained_stats();
    let (views, _) = turn(&mut rt, &list, -0.5, 240);
    let now = rt.retained_stats();
    assert!(
        rt.scroll_offset_f64(&list).unwrap().1 > 1000.,
        "never scrolled"
    );
    let alone = now.splices - was.splices;
    assert!(alone > 4, "only {alone} drawings of the page by itself");
    // The first turn of the wheel lets go of the song and brings the way back to it.
    assert!(views <= 5, "{views} views, {:?}", now.last_fallback);
}

#[test]
fn the_next_line_lights_up_without_a_view_of_the_whole_window() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = super::start("still-lyrics", true).unwrap();
    lyrics::preview_words(&mut s, "long");
    let mut rt = window(s);
    let started = start_playing(&mut rt, 20_500);
    let mut ms = 20_500.;
    let mut play = |rt: &mut Runtime<State>, frames| {
        for _ in 0..frames {
            ms += 1000. / 60.;
            set_song_ms(rt, started, ms as u64);
            rt.frame(1. / 60.);
        }
    };
    play(&mut rt, 30);
    let (was, alone) = (rt.stats.rebuilds, rt.retained_stats().splices);
    // Four lines of two seconds each.
    play(&mut rt, 480);
    let (views, stats) = (rt.stats.rebuilds - was, rt.retained_stats());
    assert!(stats.splices - alone >= 4, "{stats:?}");
    assert!(views <= 2, "{views} views, {:?}", stats.last_fallback);
}
