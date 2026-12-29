//! Lyrics synced by tapping: the user marks when lines start as they hear them, and the
//! taps give the mapping from the lyrics' own times to the song's,
//! `song = speed × lyric + offset`.
//!
//! One tap, or taps all within `SPAN_FOR_SPEED` of each other, only move the lines: the speed
//! stays what it was and the offset is the taps' mean. Taps further apart also give the speed,
//! for lyrics timed for another cut of the song at another tempo (a VIP or a sped-up version
//! whose record carries the original's times, so they drift): a least-squares line through
//! every tap, its speed kept within `NEAR_SPEEDS`, or with more taps further apart within
//! `MIN_SPEED..=MAX_SPEED`. Least squares rather than the two farthest taps, so one tap a
//! little late or early is evened out by the others instead of tilting the whole song; a tap
//! on a line tapped before replaces it (the app keeps one per line), so a slip is undone by
//! tapping that line again. Close taps that can't both be right (offsets more than `AGREE`
//! apart) aren't averaged: the newest and those that agree with it count.

use std::time::Duration;

/// The least and most the lines may be stretched: past these the lyrics are for another
/// song, not another tempo. "Slowed" versions run at up to 1.25 times the original's length,
/// "super slowed" ones at up to 1.56, sped-up ones down to 0.79.
pub const MIN_SPEED: f64 = 0.6;
pub const MAX_SPEED: f64 = 1.7;
/// What fewer than `TAPS_FOR_WIDE` taps, or taps within `SPAN_FOR_WIDE`, may stretch them by:
/// two careless ones half a minute apart mustn't throw the song off by more.
pub const NEAR_SPEEDS: std::ops::RangeInclusive<f64> = 0.8..=1.25;
const TAPS_FOR_WIDE: usize = 3;
const SPAN_FOR_WIDE: Duration = Duration::from_secs(60);
/// How far apart, in the lyrics' time, the taps must be to set the speed: closer, a
/// reaction-time slip of a tenth of a second would tilt it by percents.
pub const SPAN_FOR_SPEED: Duration = Duration::from_secs(30);
/// How far apart two taps' offsets may be, within `SPAN_FOR_SPEED`, and still both count: further
/// apart they can't both be right (two lines 6 s apart tapped 1 s apart), so the newest tap
/// and those that agree with it count, and the rest are left out, not averaged in.
pub const AGREE: Duration = Duration::from_millis(1500);

/// When the lyrics' lines play in the song: `song = speed × lyric + offset_ms`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timing {
    pub speed: f64,
    pub offset_ms: i64,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing {
            speed: 1.0,
            offset_ms: 0,
        }
    }
}

impl Timing {
    /// Only moved, `offset_ms` later (sooner when negative), at the lyrics' own speed.
    pub fn shifted(offset_ms: i64) -> Timing {
        Timing {
            speed: 1.0,
            offset_ms,
        }
    }

    /// When a line at `lyric` in the lyrics' time plays in the song; never before it starts.
    #[inline]
    pub fn to_song(self, lyric: Duration) -> Duration {
        if self.speed == 1.0 {
            let ms = i64::try_from(round_ms(lyric))
                .unwrap_or(i64::MAX)
                .saturating_add(self.offset_ms);
            return Duration::from_millis(u64::try_from(ms).unwrap_or(0));
        }
        let ms = self.speed * lyric.as_secs_f64() * 1000.0 + self.offset_ms as f64;
        Duration::from_millis(if ms > 0.0 { ms.round() as u64 } else { 0 })
    }

    /// Whether the lines play as timed.
    pub fn is_identity(self) -> bool {
        self == Timing::default()
    }
}

/// `d` rounded to the nearest whole millisecond, without floating-point arithmetic.
#[inline]
fn round_ms(d: Duration) -> u64 {
    d.as_secs()
        .saturating_mul(1000)
        .saturating_add(u64::from(d.subsec_nanos() + 500_000) / 1_000_000)
}

/// One tap: the line starting at `lyric` in the lyrics' time was heard start at `song`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tap {
    pub lyric: Duration,
    pub song: Duration,
}

/// The timing `taps` give, starting from `speed` (the song's speed so far, kept unless the
/// taps span `SPAN_FOR_SPEED`); `None` without a tap.
pub fn fit(taps: &[Tap], speed: f64) -> Option<Timing> {
    let newest = *taps.last()?;
    let lo = taps.iter().map(|t| t.lyric).min()?;
    let hi = taps.iter().map(|t| t.lyric).max()?;
    let span = hi - lo;
    let kept: Vec<Tap>;
    let taps = if span < SPAN_FOR_SPEED {
        // Only moved: the taps that agree with the newest, by their offset at `speed`.
        let offset = |t: &Tap| t.song.as_secs_f64() - speed * t.lyric.as_secs_f64();
        let at = offset(&newest);
        kept = taps
            .iter()
            .filter(|t| (offset(t) - at).abs() <= AGREE.as_secs_f64())
            .copied()
            .collect();
        if kept.is_empty() {
            return None;
        }
        &kept
    } else {
        taps
    };
    let (mut sum_lyric, mut sum_song) = (0.0, 0.0);
    for t in taps {
        sum_lyric += t.lyric.as_secs_f64();
        sum_song += t.song.as_secs_f64();
    }
    let n = taps.len() as f64;
    let mean_lyric = sum_lyric / n;
    let mean_song = sum_song / n;
    let speed = if span >= SPAN_FOR_SPEED {
        let (mut cov, mut var) = (0.0, 0.0);
        for t in taps {
            let dl = t.lyric.as_secs_f64() - mean_lyric;
            cov += dl * (t.song.as_secs_f64() - mean_song);
            var += dl * dl;
        }
        if taps.len() >= TAPS_FOR_WIDE && span >= SPAN_FOR_WIDE {
            cov / var
        } else {
            // As far as the speed so far, which more taps may have given.
            let (min, max) = NEAR_SPEEDS.into_inner();
            (cov / var).clamp(speed.min(min), speed.max(max))
        }
    } else {
        speed
    };
    let speed = if speed.is_finite() { speed } else { 1.0 }.clamp(MIN_SPEED, MAX_SPEED);
    let offset = (mean_song - speed * mean_lyric) * 1000.0;
    Some(Timing {
        speed,
        offset_ms: offset.round() as i64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tap(lyric_ms: u64, song_ms: u64) -> Tap {
        Tap {
            lyric: Duration::from_millis(lyric_ms),
            song: Duration::from_millis(song_ms),
        }
    }

    #[test]
    fn no_tap_gives_nothing_and_one_tap_only_moves_the_lines() {
        assert_eq!(fit(&[], 1.0), None);
        let t = fit(&[tap(12_480, 14_430)], 1.0).expect("a fit");
        assert_eq!(t, Timing::shifted(1_950));
        // The speed found before is kept: one tap moves the lines at it.
        let t = fit(&[tap(10_000, 12_000)], 1.1).expect("a fit");
        assert!((t.speed - 1.1).abs() < 1e-12);
        assert_eq!(t.to_song(Duration::from_secs(10)), Duration::from_secs(12));
        // Never before the song starts.
        assert_eq!(
            Timing::shifted(-2_000).to_song(Duration::from_secs(1)),
            Duration::ZERO
        );
    }

    #[test]
    fn two_taps_far_apart_give_the_speed_and_close_ones_dont() {
        // 30 s of lyrics heard over 33 s: 10 % slower, 2 s late at the first.
        let t = fit(&[tap(10_000, 12_000), tap(40_000, 45_000)], 1.0).expect("a fit");
        assert!((t.speed - 1.1).abs() < 1e-9, "{t:?}");
        assert_eq!(t.to_song(Duration::from_secs(10)), Duration::from_secs(12));
        assert_eq!(t.to_song(Duration::from_secs(40)), Duration::from_secs(45));
        // 20 s apart: too close to judge the speed, the mean offset only.
        let t = fit(&[tap(10_000, 12_000), tap(30_000, 32_400)], 1.0).expect("a fit");
        assert_eq!(t, Timing::shifted(2_200));
    }

    #[test]
    fn close_taps_that_disagree_keep_the_newest() {
        // The owner's Heartbeat: two lines 6.3 s apart in the lyrics tapped 1 s apart. The
        // newest tap counts, not the mean of the two.
        let t = fit(&[tap(107_700, 97_570), tap(114_000, 98_560)], 1.0).expect("a fit");
        assert_eq!(t, Timing::shifted(98_560 - 114_000));
        // A third tap agreeing with the second: both count, the first still left out.
        let t = fit(
            &[
                tap(107_700, 97_570),
                tap(114_000, 98_560),
                tap(120_000, 104_760),
            ],
            1.0,
        )
        .expect("a fit");
        assert_eq!(
            t,
            Timing::shifted(((98_560 - 114_000) + (104_760 - 120_000)) / 2)
        );
        // Within `AGREE`, a reaction-time slip: the mean, as before.
        let t = fit(&[tap(10_000, 12_000), tap(20_000, 22_400)], 1.0).expect("a fit");
        assert_eq!(t, Timing::shifted(2_200));
    }

    #[test]
    fn the_speed_stays_within_its_bounds() {
        let speed = |taps: &[Tap]| fit(taps, 1.0).expect("a fit").speed;
        // Two taps, or three within a minute, don't make a song super slowed.
        assert_eq!(speed(&[tap(0, 0), tap(90_000, 180_000)]), 1.25);
        let close = [tap(0, 0), tap(20_000, 40_000), tap(40_000, 80_000)];
        assert_eq!(speed(&close), 1.25);
        let far = [tap(0, 0), tap(30_000, 45_900), tap(60_000, 91_800)];
        assert!((speed(&far) - 1.53).abs() < 1e-9);
        // The speed they gave stays when one or two are tapped again.
        for taps in [&far[..1], &far[..2]] {
            let t = fit(taps, 1.53).expect("a fit");
            assert!((t.speed - 1.53).abs() < 1e-9);
        }
        let far = [tap(0, 0), tap(30_000, 60_000), tap(60_000, 120_000)];
        assert_eq!(speed(&far), MAX_SPEED);
        let t = fit(&[tap(0, 0), tap(40_000, 10_000)], 1.0).expect("a fit");
        assert_eq!(t.speed, 0.8);
        // Clamped, the line goes through the taps' middle.
        assert_eq!(t.offset_ms, 5_000 - 16_000);
    }

    #[test]
    fn more_taps_even_out_a_slip() {
        // Truth: speed 1.05, 1.5 s late; the middle tap is 0.3 s late.
        let truth = |l: u64| (1.05 * l as f64 + 1_500.0) as u64;
        let taps = [
            tap(10_000, truth(10_000)),
            tap(90_000, truth(90_000) + 300),
            tap(170_000, truth(170_000)),
        ];
        let t = fit(&taps, 1.0).expect("a fit");
        assert!((t.speed - 1.05).abs() < 0.001, "{t:?}");
        for l in [10_000, 90_000, 170_000] {
            let off = t.to_song(Duration::from_millis(l)).as_millis() as i64 - truth(l) as i64;
            assert!(off.abs() <= 200, "{off} ms off at {l}");
        }
    }
}
