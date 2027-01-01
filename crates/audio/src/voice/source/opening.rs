//! A preloaded song's silent lead-in, passed only at the start of an overlap.

use super::{NO_SKIP, Ordering, RingSource, VoiceShared};

impl RingSource {
    /// Only the initial handover can pass silence. A manual skip already
    /// released its old voice, and a late preload starts without this scan.
    pub(crate) fn fade_from(&mut self, overlap: Option<&VoiceShared>) {
        let Some(old) = overlap else { return };
        if self.attach != 1
            || !old.started.load(Ordering::Relaxed)
            || old.is_starved()
            || old.is_episode()
            || old.stopped.load(Ordering::Relaxed)
            || self.voice.is_episode()
            || self.controls.skip_silence.load(Ordering::Relaxed) != 0
        {
            return;
        }
        let Some(slots) = self.voice.slots.get() else {
            return;
        };
        let ch = u64::from(self.channels.get());
        let block = crate::silence::Sizes::new(self.rate).block;
        let buffered = self.voice.write.load(Ordering::Acquire) / ch;
        let reserve = crate::stretch::startup_frames(self.rate.get(), self.controls.speed());
        let mut quiet = 0;
        while quiet + block <= buffered {
            self.input.clear();
            slots.load(quiet * ch, (block * ch) as usize, &mut self.input);
            // Be more conservative than explicit Skip silence for soft intros.
            if crate::silence::has_sound(&self.input, crate::silence::THRESHOLD / 10.0) {
                break;
            }
            quiet += block;
        }
        self.input.clear();
        // Keep 100 ms before the first sound, including any soft attack, and
        // the usual startup buffer even when the preload ends in silence.
        let frames = quiet
            .saturating_sub(10 * block)
            .min(buffered.saturating_sub(u64::from(reserve)));
        if frames > 0 {
            self.opening = Some((old.ended.clone(), frames));
        }
    }

    pub(super) fn opening_frames(&self, read: u64, seq: u64, skip_at: u64) -> u64 {
        if read != 0 || seq != 0 || skip_at != NO_SKIP {
            return 0;
        }
        if let Some((ended, frames)) = &self.opening
            && self.fade_seen == 1
            && self.phase_step > 0.0
            && !ended.load(Ordering::SeqCst)
            && self.controls.skip_silence.load(Ordering::Relaxed) == 0
        {
            return *frames;
        }
        0
    }
}
