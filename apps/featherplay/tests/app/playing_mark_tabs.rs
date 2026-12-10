//! The playing mark's clock steps for Up next's current row only while Up next is the tab
//! shown: on Now playing's side card, not with the card closed or on Related or Lyrics, but
//! again with the full lyrics view taking the Lyrics tab's place; in the frame's panel, not on
//! its Related or Lyrics tab. The song plays with sound, the clock frozen; no window is shown.

use crate::support::{idle, long_lyrics, scene_at};
use featherplay::snapshot::Scene;
use featherplay::ui::{Frame, LyricsData, Mark, NowPlayingData};
use slint::ComponentHandle;

/// The mark's steps over half a second of frames.
fn steps(scene: &Scene) -> i32 {
    let mark = scene.ui.global::<Mark>();
    let before = mark.get_frame();
    idle(scene, 125);
    mark.get_frame() - before
}

fn tab(scene: &Scene, i: i32) {
    let np = scene.ui.global::<NowPlayingData>();
    np.set_tab(i);
    np.invoke_tab_selected(i);
    idle(scene, 200);
}

/// One test: the platform can be installed once per process.
#[test]
fn the_clock_steps_only_with_up_next_shown() {
    long_lyrics();
    let scene = scene_at(1280, 800, 1.0, "now-playing", true);
    let frame = scene.ui.global::<Frame>();
    frame.set_queue_open(false);
    idle(&scene, 200);
    assert!(steps(&scene) >= 10, "Now playing's Up next doesn't step");

    frame.set_side_open(false);
    idle(&scene, 200);
    assert_eq!(steps(&scene), 0, "stepped with Now playing's card closed");
    frame.set_side_open(true);
    idle(&scene, 200);

    tab(&scene, 1);
    assert_eq!(steps(&scene), 0, "stepped on the Related tab");
    tab(&scene, 2);
    assert_eq!(steps(&scene), 0, "stepped on the Lyrics tab");
    // The full view shows the lyrics: Up next takes the Lyrics tab's place.
    let lyrics = scene.ui.global::<LyricsData>();
    lyrics.invoke_toggle_view();
    idle(&scene, 400);
    assert!(lyrics.get_shown(), "the full view didn't open");
    assert!(
        steps(&scene) >= 10,
        "Up next in the Lyrics tab's place doesn't step"
    );
    lyrics.invoke_toggle_view();
    idle(&scene, 400);

    // The frame's panel, beside a page with no song row marked.
    scene.open("settings").expect("settings");
    frame.set_queue_open(true);
    idle(&scene, 400);
    assert_eq!(steps(&scene), 0, "stepped on the panel's Lyrics tab");
    tab(&scene, 0);
    assert!(steps(&scene) >= 10, "the panel's Up next doesn't step");
}
