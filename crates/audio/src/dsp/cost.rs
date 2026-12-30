//! What the bus costs with the equalizer (Bass) and the compressor (Strong) on: 60 s of
//! 48 kHz stereo noise through it in 10 ms callbacks, timed on this thread's CPU clock. The
//! 60 s go through `PASSES` times: the clock ticks in 15.6 ms steps, and one pass takes only
//! about two of them. A measurement, run by hand in release on an otherwise quiet machine:
//!
//! ```text
//! cargo nextest run -p featherplay-audio --lib --release \
//!     -E 'test(dsp::cost::)' --run-ignored only --no-capture
//! ```

use std::time::{Duration, Instant};

use super::{
    Chain, Compressor, FilterKind, HeadphoneCorrection, HeadphoneFilter, HeadphoneMode, headphone,
};

const RATE: u32 = 48_000;
const SECONDS: usize = 60;
const PASSES: usize = 10;
/// A 10 ms callback.
const CALLBACK_FRAMES: usize = 480;

/// This thread's CPU time so far.
fn cpu_time() -> Duration {
    featherplay_platform::thread::cpu_time().expect("this thread's CPU time")
}

#[test]
#[ignore = "a measurement: run it in release, see the module docs"]
fn bass_and_strong_cost_per_second_of_audio() {
    // White noise at about −10 dBFS from a xorshift generator: no dependency, and the same
    // every run.
    let mut x = 0x2545_F491_4F6C_DD1Du64;
    let mut noise = vec![0f32; RATE as usize * 2];
    for s in &mut noise {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *s = ((x >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.6;
    }
    // Bass, as asked; then every band moved, the most the equalizer does; plus 10 headphone
    // correction filters alone and combined with the full equalizer + compressor chain.
    let hp_filters = [
        HeadphoneFilter::new(FilterKind::LowShelf, 105.0, 5.5, 0.71),
        HeadphoneFilter::new(FilterKind::Peak, 180.0, -2.5, 1.2),
        HeadphoneFilter::new(FilterKind::Peak, 420.0, 1.5, 0.9),
        HeadphoneFilter::new(FilterKind::Peak, 1000.0, -2.0, 2.0),
        HeadphoneFilter::new(FilterKind::Peak, 2100.0, 3.0, 3.0),
        HeadphoneFilter::new(FilterKind::Peak, 3800.0, -3.5, 4.0),
        HeadphoneFilter::new(FilterKind::Peak, 5600.0, 2.5, 2.8),
        HeadphoneFilter::new(FilterKind::Peak, 8200.0, -4.0, 5.0),
        HeadphoneFilter::new(FilterKind::HighShelf, 10_000.0, 2.0, 0.71),
        HeadphoneFilter::new(FilterKind::Peak, 14_000.0, -1.5, 2.0),
    ];
    let hp_on = headphone::Snapshot::from_correction(
        HeadphoneCorrection::new(HeadphoneMode::On, -6.5, 1.0, &hp_filters).unwrap(),
        RATE,
    );
    let hp_off = headphone::Snapshot::default();
    for (name, hp, bands, comp) in [
        (
            "Bass + Strong",
            &hp_off,
            Some([8.0, 0.0, 0.0, 0.0, 0.0]),
            Compressor::Strong,
        ),
        (
            "five bands + Strong",
            &hp_off,
            Some([6.0, -3.0, 2.0, 4.0, 5.0]),
            Compressor::Strong,
        ),
        ("10 headphone filters", &hp_on, None, Compressor::Off),
        (
            "10 headphone filters + five bands + Strong",
            &hp_on,
            Some([6.0, -3.0, 2.0, 4.0, 5.0]),
            Compressor::Strong,
        ),
    ] {
        let mut chain = Chain::new(2, RATE);
        chain.set(hp, bands, comp);
        let (cpu0, wall0) = (cpu_time(), Instant::now());
        for _ in 0..SECONDS * PASSES {
            for chunk in noise.as_chunks::<{ CALLBACK_FRAMES * 2 }>().0 {
                let mut block = *chunk;
                chain.process(&mut block, 0.7);
                std::hint::black_box(&block);
            }
        }
        let (cpu, wall) = (cpu_time() - cpu0, wall0.elapsed());
        let per_s = |d: Duration| d.as_secs_f64() * 1000.0 / (SECONDS * PASSES) as f64;
        println!(
            "bus, {name}, 48 kHz stereo: {:.2} ms of CPU per second of audio ({:.2} ms wall)",
            per_s(cpu),
            per_s(wall)
        );
    }
}
