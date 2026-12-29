//! Windowed-sinc interpolation on the stretcher's source clock. Keep the 12 ms of
//! history WSOLA needs, also enough for the left wing at the lowest rate (8 kHz).
use super::{Continuation, Stretch, flush_tiny};

const TAPS: usize = 128;
const HALF: usize = TAPS / 2;
const PHASES: usize = 64;

pub(super) struct Filter {
    pub(super) speed: f32,
    bank: Box<[[f32; TAPS]]>,
}

impl Filter {
    pub(super) fn new() -> Self {
        Self {
            speed: 0.,
            bank: vec![[0.; TAPS]; PHASES + 1].into_boxed_slice(),
        }
    }

    fn tune(&mut self, speed: f32) {
        if speed == self.speed {
            return;
        }
        self.speed = speed;
        // A Blackman window. Leave room for the transition band below the lower
        // Nyquist limit, even at 2x. Normalise each phase for unity DC gain.
        let cutoff = 1. / f64::from(speed.max(1.)) - 0.05;
        for (phase, taps) in self.bank.iter_mut().enumerate() {
            let centre = (HALF - 1) as f64 + phase as f64 / PHASES as f64;
            for (i, tap) in taps.iter_mut().enumerate() {
                let x = std::f64::consts::PI * (i as f64 - centre);
                let sinc = if x == 0. {
                    cutoff
                } else {
                    (cutoff * x).sin() / x
                };
                let c = (x / HALF as f64).cos();
                *tap = (sinc * (0.34 + c * (0.5 + 0.16 * c))) as f32;
            }
            let sum = taps.iter().sum::<f32>();
            for tap in taps {
                *tap /= sum;
            }
        }
    }

    fn render(&self, input: &[f32], pos: f64, channels: usize, out: &mut [f32]) {
        for (i, frame) in out.chunks_exact_mut(channels).enumerate() {
            let at = pos + i as f64 * f64::from(self.speed);
            let phase = at.fract() * PHASES as f64;
            let a = &self.bank[phase as usize];
            let b = &self.bank[phase as usize + 1];
            let mix = phase.fract() as f32;
            let end = at as usize + HALF + 1;
            let samples = &input[end.saturating_sub(TAPS) * channels..end * channels];
            match channels {
                1 if end >= TAPS => frame.copy_from_slice(&dot::<1>(samples, a, b, mix)),
                2 if end >= TAPS => frame.copy_from_slice(&dot::<2>(samples, a, b, mix)),
                _ => {
                    // At a start or seek, there is no history before the first sample.
                    frame.fill(0.);
                    for (j, src) in samples.chunks_exact(channels).enumerate() {
                        let k = TAPS.saturating_sub(end) + j;
                        let weight = a[k] + (b[k] - a[k]) * mix;
                        for (dst, x) in frame.iter_mut().zip(src) {
                            *dst += weight * x;
                        }
                    }
                }
            }
        }
    }
}

// Independent accumulators let the compiler vectorise the interleaved dot product.
fn dot<const C: usize>(samples: &[f32], a: &[f32; TAPS], b: &[f32; TAPS], mix: f32) -> [f32; C] {
    let mut sum = [[0.; C]; 4];
    let (frames, _) = samples.as_chunks::<C>();
    for (i, group) in frames.as_chunks::<4>().0.iter().enumerate() {
        for lane in 0..4 {
            let k = 4 * i + lane;
            let weight = a[k] + (b[k] - a[k]) * mix;
            for ch in 0..C {
                sum[lane][ch] += weight * group[lane][ch];
            }
        }
    }
    std::array::from_fn(|ch| sum.iter().map(|lane| lane[ch]).sum())
}

impl Stretch {
    /// Make the old sound's next 10 ms only when changing mode or rate. WSOLA
    /// already uses this same tail for matching and the half-Hann crossfade.
    pub(super) fn resampled_tail(&mut self) -> bool {
        let start = self.pos as usize;
        let need = self.lookahead(self.resampler.speed);
        if !self.ensure(start, need) {
            return false;
        }
        self.resampler
            .render(&self.input, self.pos, self.channels, &mut self.tail);
        self.continuation = Continuation::Buffered;
        true
    }

    fn lookahead(&self, speed: f32) -> usize {
        (self.pos + (self.overlap - 1) as f64 * f64::from(speed)) as usize + HALF + 1
    }

    /// One block on exactly the same timeline as WSOLA. Only the end of the last
    /// filter window is padded. Never append whole silent blocks to a song.
    pub(super) fn resample(&mut self) -> bool {
        let speed = f64::from(self.speed);
        // After 1x there's no filter history. Blend from the original sound
        // until the filter has both wings, without saving any samples at 1x.
        let mut need = self.lookahead(self.speed);
        if self.continuation == Continuation::Plain {
            need = need.max(self.overlap);
        }
        if !self.ensure(self.pos as usize, need) {
            return self.fade_out_tail();
        }
        let frames = self
            .overlap
            .min(((self.real as f64 - self.pos) / speed).ceil() as usize);
        self.resampler.tune(self.speed);
        self.out_start = 0;
        self.out_end = frames * self.channels;
        let out = &mut self.out[..self.out_end];
        self.resampler
            .render(&self.input, self.pos, self.channels, out);
        let previous = match self.continuation {
            Continuation::Plain => Some(&self.input),
            Continuation::Buffered => Some(&self.tail),
            _ => None,
        };
        if let Some(previous) = previous {
            for ((frame, old), &rise) in out
                .chunks_exact_mut(self.channels)
                .zip(previous.chunks_exact(self.channels))
                .zip(self.fade_in.iter())
            {
                for (x, y) in frame.iter_mut().zip(old) {
                    *x = y * (1. - rise) + *x * rise;
                }
            }
        }
        flush_tiny(out);
        self.continuation = Continuation::Resampled;
        self.pos += frames as f64 * speed;
        self.discard((self.pos as usize).saturating_sub(self.seek));
        true
    }
}
