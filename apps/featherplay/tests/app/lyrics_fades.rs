//! The lyrics fade where they used to pop. A song change: as the next song's lookup starts,
//! the lines of the song left fade out over `t-fast` (they were dropped in one frame); the
//! next song's lines fade in over `t-page` as they come (they appeared in one frame, over the
//! skeleton dropped in the same one). Now playing's full view, motion on, the clock
//! frozen; the test plays the lookup's part. No window is shown.

use crate::support::{far, idle, scene_at, shown, step};
use featherplay::ui::{LyricsData, LyricsState};
use slint::ComponentHandle;

/// The pixels that are another colour altogether in `b` than in `a`: text come or gone.
fn changed(a: &image::RgbaImage, b: &image::RgbaImage) -> usize {
    a.pixels()
        .zip(b.pixels())
        .filter(|(p, q)| far(p.0, q.0))
        .count()
}

#[test]
fn a_song_change_fades_the_lines_out_and_in() {
    let scene = scene_at(1280, 800, 1.0, "now-playing", false);
    let data = scene.ui.global::<LyricsData>();
    data.invoke_toggle_view();
    idle(&scene, 150);
    assert_eq!(data.get_state(), LyricsState::Synced);
    assert!(data.get_showing(), "the full view didn't open");
    let rest = shown(&scene);

    // The lookup starts: the lines are still there in its first frame, gone a moment later.
    data.set_state(LyricsState::Loading);
    step(&scene);
    let first = changed(&rest, &shown(&scene));
    idle(&scene, 60);
    let gone = changed(&rest, &shown(&scene));
    assert!(gone > 2000, "the lines didn't go ({gone} px changed)");
    assert!(
        first * 10 < gone,
        "the lines left dropped at once: {first} px changed in the first frame, {gone} once gone"
    );

    // The lines come: barely there in their first frame, then as they were.
    idle(&scene, 100);
    data.set_track_gen(data.get_track_gen() + 1);
    data.set_state(LyricsState::Synced);
    step(&scene);
    let coming = changed(&rest, &shown(&scene));
    idle(&scene, 150);
    let back = changed(&rest, &shown(&scene));
    assert!(
        coming > gone / 2,
        "the lines popped in: {coming} px off in their first frame, {gone} with none"
    );
    assert!(back * 10 < gone, "the lines didn't settle ({back} px off)");
}

