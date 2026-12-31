//! What a long page does in the frames where new rows come in. A screen at 240 Hz
//! gives each of them 4 ms, so these count the work, on any machine.

use rune::{Env, RendererKind, Runtime, WheelEvent, tooling::HeadlessScopeGuard};

use super::ceilings::settle;
use crate::{State, browse, scene, shell};

/// A frame that only mounted rows.
#[derive(Debug)]
struct Mount {
    /// Text laid out, or looked at again because its place changed.
    text: usize,
    /// Boxes drawn anew, and those taken over from the frame before.
    drawn: u32,
    kept: u32,
}

/// Turn the wheel fast, down and back up.
fn mounts(state: State) -> Vec<Mount> {
    let mut rt: Runtime<State> =
        shell::app(state).headless_runtime((2560., 1440.), Env::new(true, 1.5));
    rt.set_paint_keep_copies(true);
    rt.set_renderer_kind(RendererKind::Gpu);
    rt.frame(0.);
    settle(&mut rt);
    let key = scene::list(&rt.state);
    let (x, y) = rt.find(&key).unwrap();
    let points = rt.wheel_line().unwrap_or(100.) / rt.zoom();
    let mut found = Vec::new();
    for ticks in [-0.5, 0.5] {
        for _ in 0..300 {
            let was = rt.stats;
            let wheel = WheelEvent::new(0., points * ticks).at(x, y);
            rt.wheel_event(wheel.ticks(Some(ticks)).ticks_x(Some(0.)));
            rt.frame(1. / 240.);
            if rt.stats.remounts > was.remounts && rt.stats.rebuilds == was.rebuilds {
                let paint = rt.frame_cache_counts();
                found.push(Mount {
                    text: rt.stats.layout_text_visited_nodes,
                    drawn: paint.paint_misses,
                    kept: paint.paint_hits,
                });
            }
        }
    }
    found
}

#[test]
fn a_new_row_of_cards_leaves_the_others_drawn() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = super::start("library", true).unwrap();
    assert!(browse::perf_library(&mut s, 3));
    super::wait(&mut s, browse::perf_ready).unwrap();
    // At this size a card is an uneven fraction of a point wide.
    browse::repeat_cards(&mut s, 300);
    let mounts = mounts(s);
    assert!(mounts.len() >= 8, "only {} mounts", mounts.len());
    let anew: Vec<_> = mounts.iter().filter(|m| m.drawn > m.kept).collect();
    assert!(anew.is_empty(), "all cards were drawn anew: {anew:?}");
    // One row, with two lines a card. It was up to two rows.
    let most = mounts.iter().map(|m| m.text).max();
    assert!(most < Some(60), "{most:?} texts in one frame");
}

#[test]
fn a_long_playlist_mounts_a_few_songs_at_a_time() {
    let _scope = HeadlessScopeGuard::enter();
    let mounts = mounts(super::start("long-playlist", true).unwrap());
    assert!(mounts.len() >= 8, "only {} mounts", mounts.len());
    // Two or three songs. It was a dozen, with 47 texts.
    let most = mounts.iter().map(|m| m.text).max();
    assert!(most < Some(30), "{most:?} texts in one frame");
}
