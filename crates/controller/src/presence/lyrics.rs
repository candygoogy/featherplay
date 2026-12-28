//! The worker samples the song clock only when it can send. The window shares
//! a sheet once and can read the last acknowledged line without a notification.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use featherplay_integrations::NowPlaying;
use featherplay_integrations::discord::Lyric;
use featherplay_store::DiscordOptions;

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
    pub fn new(track_id: String, cues: Vec<(u64, String)>) -> Self {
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
        at: Instant,
    ) -> (usize, Option<Instant>) {
        let limit = DiscordOptions::MAX_LYRIC_OFFSET_MS;
        let shift = i128::from(offset.clamp(-limit, limit));
        let speed = f64::from(np.speed.clamp(0.1, 4.));
        let elapsed = at.saturating_duration_since(sampled).mul_f64(speed);
        let ms = np.position.saturating_add(elapsed).as_millis() as i128 + shift;
        let index = self
            .cues
            .partition_point(|(start, _)| i128::from(*start) <= ms);
        let next = self.cues.get(index).and_then(|(start, _)| {
            let ahead = (i128::from(*start) - ms) as f64 / speed;
            at.checked_add(Duration::from_millis(ahead.ceil() as u64))
        });
        (index, next)
    }
}
