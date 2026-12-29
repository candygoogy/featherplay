//! The worker samples the song clock only when it can send. The window shares
//! a sheet once and can read the last acknowledged line without a notification.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use featherplay_integrations::NowPlaying;
use featherplay_integrations::discord::Lyric;
use featherplay_store::DiscordOptions;

/// Discord takes about a quarter of a second to answer, so a line leaves that much early.
/// Never while the song buffers: its clock stands still.
pub(super) const LEAD: Duration = Duration::from_millis(250);

pub struct TimedLyrics {
    pub track_id: String,
    cues: Vec<(u64, String)>,
    shown: AtomicUsize,
}

impl std::fmt::Debug for TimedLyrics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TimedLyrics").finish_non_exhaustive()
    }
}

impl TimedLyrics {
    /// Song milliseconds, including blank cues to restore the usual card.
    pub fn new(track_id: String, mut cues: Vec<(u64, String)>) -> Self {
        cues.sort_by_key(|(start, _)| *start);
        cues.dedup_by(|b, a| a.1.is_empty() && b.1.is_empty());
        Self {
            track_id,
            cues,
            shown: AtomicUsize::new(0),
        }
    }

    pub fn preview(&self) -> Option<Lyric> {
        self.line(self.shown.load(Ordering::Relaxed))
    }

    pub(super) fn acknowledge(&self, index: usize) {
        self.shown.store(index, Ordering::Relaxed);
    }

    pub(super) fn line(&self, index: usize) -> Option<Lyric> {
        let (_, text) = self.cues.get(index.checked_sub(1)?)?;
        (!text.is_empty()).then(|| Lyric {
            track_id: self.track_id.clone(),
            text: text.clone(),
        })
    }

    /// The one-based cue at `at` and the next change, if any. Jump straight
    /// past the cues that fell inside a wait, including after sleep or a seek.
    pub(super) fn sample(
        &self,
        np: &NowPlaying,
        sampled: Instant,
        offset: i32,
        lead: Duration,
        at: Instant,
    ) -> (usize, Option<Instant>) {
        let (ms, speed) = song_time(np, sampled, offset, lead, at);
        let index = self
            .cues
            .partition_point(|(start, _)| i128::from(*start) <= ms);
        let next = self.cues.get(index);
        (
            index,
            next.and_then(|(start, _)| when(*start, ms, speed, at)),
        )
    }

    /// Whether the cue is a pause of at least `gap` in real time.
    pub(super) fn quiet(&self, index: usize, speed: f32, gap: Duration) -> bool {
        let Some((start, text)) = index.checked_sub(1).and_then(|i| self.cues.get(i)) else {
            return false;
        };
        let sung = self.cues[index..].iter().find(|(_, t)| !t.is_empty());
        text.is_empty()
            && sung.is_none_or(|(next, _)| {
                (next - start) as f64 >= gap.as_millis() as f64 * usable(speed)
            })
    }

    /// When the first such pause after `at` begins, or the next line if `lines` count too.
    pub(super) fn next_worth(
        &self,
        np: &NowPlaying,
        sampled: Instant,
        offset: i32,
        at: Instant,
        gap: Duration,
        lines: bool,
    ) -> Option<Instant> {
        let (ms, speed) = song_time(np, sampled, offset, LEAD, at);
        let after = self
            .cues
            .partition_point(|(start, _)| i128::from(*start) <= ms);
        let next = (after..self.cues.len())
            .find(|i| lines && !self.cues[*i].1.is_empty() || self.quiet(i + 1, np.speed, gap))?;
        when(self.cues[next].0, ms, speed, at)
    }

    /// Whether the cue at `at` began within `fresh` of real time before it.
    pub(super) fn began(
        &self,
        np: &NowPlaying,
        sampled: Instant,
        offset: i32,
        at: Instant,
        fresh: Duration,
    ) -> bool {
        let (ms, speed) = song_time(np, sampled, offset, LEAD, at);
        let index = self
            .cues
            .partition_point(|(start, _)| i128::from(*start) <= ms);
        index
            .checked_sub(1)
            .and_then(|i| self.cues.get(i))
            .is_some_and(|(start, _)| {
                (ms - i128::from(*start)) as f64 <= fresh.as_millis() as f64 * speed
            })
    }
}

/// The moment after `at`, with the song at `ms`, when it reaches `start`.
fn when(start: u64, ms: i128, speed: f64, at: Instant) -> Option<Instant> {
    let delta = i128::from(start).checked_sub(ms)?;
    if delta <= 0 {
        return None;
    }
    let ahead = (delta as f64 / speed).ceil();
    if !ahead.is_finite() || ahead <= 0.0 || ahead >= u64::MAX as f64 {
        return None;
    }
    at.checked_add(Duration::from_millis((ahead as u64).max(1)))
}

fn usable(speed: f32) -> f64 {
    if speed.is_finite() {
        f64::from(speed.clamp(0.1, 4.))
    } else {
        1.0
    }
}

/// Song milliseconds at `at` with the user's offset, and the speed they pass at.
fn song_time(
    np: &NowPlaying,
    sampled: Instant,
    offset: i32,
    lead: Duration,
    at: Instant,
) -> (i128, f64) {
    let limit = DiscordOptions::MAX_LYRIC_OFFSET_MS;
    let speed = usable(np.speed);
    let elapsed =
        Duration::try_from_secs_f64(at.saturating_duration_since(sampled).as_secs_f64() * speed)
            .unwrap_or(Duration::MAX);
    let shift = i128::from(offset.clamp(-limit, limit)) + (lead.as_millis() as f64 * speed) as i128;
    let ms = np.position.saturating_add(elapsed).as_millis() as i128 + shift;
    (ms, speed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn timed_lyrics_sample_handles_nan_speed_and_unsorted_cues() {
        let base = Instant::now();
        let sheet = TimedLyrics::new(
            "v1".into(),
            vec![(5_000, "second".into()), (1_000, "first".into())],
        );
        let np = NowPlaying {
            track_id: Some("v1".into()),
            playing: true,
            position: Duration::from_millis(2_000),
            speed: f32::NAN,
            ..Default::default()
        };
        let (index, next) = sheet.sample(&np, base, 0, LEAD, base + Duration::from_millis(100));
        assert_eq!(
            sheet.line(index).as_ref().map(|l| l.text.as_str()),
            Some("first")
        );
        assert!(next.is_some_and(|t| t > base + Duration::from_millis(100)));
    }

    proptest! {
        #[test]
        fn timed_lyrics_sample_is_bounded_and_always_advances(
            cues in prop::collection::vec((any::<u64>(), ".{0,32}"), 0..40),
            pos_ms in any::<u64>(),
            elapsed_ms in 0u64..86_400_000,
            offset in any::<i32>(),
            speed in prop_oneof![
                any::<f32>(),
                Just(f32::NAN),
                Just(f32::INFINITY),
                Just(f32::NEG_INFINITY),
                Just(0.0f32),
            ],
        ) {
            let base = Instant::now();
            let at = base + Duration::from_millis(elapsed_ms);
            let sheet = TimedLyrics::new("v1".into(), cues.clone());
            let np = NowPlaying {
                track_id: Some("v1".into()),
                playing: true,
                position: Duration::from_millis(pos_ms),
                speed,
                ..Default::default()
            };
            let (index, next) = sheet.sample(&np, base, offset, LEAD, at);
            prop_assert!(index <= cues.len());
            if let Some(wake) = next {
                prop_assert!(wake > at);
            }
        }
    }
}
