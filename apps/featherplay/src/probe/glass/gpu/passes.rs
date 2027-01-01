//! That a blur is kept while only the song's clock moves.
use featherplay_store::ReduceMotion;
use rune::tooling::{HeadlessScopeGuard, HeadlessStepperConfig};

use super::Rig;
use crate::probe::ceilings::{attach_demo_track, set_song_ms, start_playing};

#[test]
fn the_clock_alone_blurs_nothing_again() {
    let _scope = HeadlessScopeGuard::enter();
    for next in [false, true] {
        let mut s = crate::probe::start("home", true).unwrap();
        s.settings.reduce_motion = ReduceMotion::Off;
        s.settings.frosted_glass = true;
        s.settings.queue_open = next;
        s.settings.nowplaying_side_open = false;
        attach_demo_track(&mut s, 30_000);
        let config = HeadlessStepperConfig::default().size(1280., 800.);
        let mut rig = Rig::new(s, config).unwrap_or_else(|why| panic!("{why}"));
        rig.rest();
        start_playing(rig.rt(), 30_000);
        // The first time round, a figure that was never drawn may cost one.
        let mut again = 0;
        for _ in 0..2 {
            again = 0;
            for frame in 0..60 {
                set_song_ms(rig.rt(), 42_000 + frame * 100);
                let before = rig.stepper.renderer().backdrop_blur_pyramid_epoch();
                rig.step();
                let after = rig.stepper.renderer().backdrop_blur_pyramid_epoch();
                again += usize::from(before != after);
            }
        }
        let shown = rig.rt().elements().into_iter();
        let time = shown.filter(|e| e.key.as_deref() == Some("bar-time"));
        let time: Vec<_> = time.filter_map(|e| e.text).collect();
        assert_eq!(time, ["0:47"], "the clock stood still");
        assert_eq!(again, 0, "Up next {next}, on {}", rig.adapter);
    }
}
