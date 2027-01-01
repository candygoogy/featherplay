//! A stereo source played at another rate than its own.
//!
//! The same samples as rodio's `UniformSourceIterator` gives, bit for bit: a line between
//! the two frames around each moment. rodio takes every sample through a queue, a check of
//! the channels and three divisions of whole numbers, which was two thirds of the audio
//! thread's work whenever the device runs at another rate than the song.

use rodio::{Sample, SampleRate};

type Frame = [Sample; 2];

pub(crate) struct Resampled<I> {
    input: I,
    /// The rates in lowest terms.
    from: u32,
    to: u32,
    /// The frames around the next one that goes out. None at the end of the source.
    left: Option<Frame>,
    right: Option<Frame>,
    /// How far it is from `left` to `right`, in parts of `to`.
    part: u32,
}

impl<I: Iterator<Item = Sample>> Resampled<I> {
    pub fn new(mut input: I, from: SampleRate, to: SampleRate) -> Self {
        let (from, to) = (from.get(), to.get());
        let common = common(from, to);
        let (left, right) = (frame(&mut input), frame(&mut input));
        Self {
            input,
            from: from / common,
            to: to / common,
            left,
            right,
            part: 0,
        }
    }

    /// Adds the next frames onto `out`. False once the source has ended.
    pub fn add_to(&mut self, out: &mut [Sample]) -> bool {
        for out in out.as_chunks_mut::<2>().0 {
            let Some(now) = self.next().or_else(|| self.again()) else {
                return false;
            };
            out[0] += now[0];
            out[1] += now[1];
        }
        true
    }

    #[inline]
    pub(crate) fn next(&mut self) -> Option<Frame> {
        while self.part >= self.to {
            self.part -= self.to;
            self.left = std::mem::replace(&mut self.right, frame(&mut self.input));
        }
        let now = match (self.left, self.right) {
            (Some(left), Some(right)) => {
                let at =
                    |i: usize| left[i] + (right[i] - left[i]) * self.part as f32 / self.to as f32;
                Some([at(0), at(1)])
            }
            // The last frame goes out once, as it is.
            _ => self.left.take(),
        };
        self.part += self.from;
        now
    }

    /// A source that has ended is asked once more: a seek may have brought it back.
    #[cold]
    fn again(&mut self) -> Option<Frame> {
        self.left = frame(&mut self.input);
        self.right = frame(&mut self.input);
        self.part = 0;
        self.next()
    }
}

#[inline]
fn frame(input: &mut impl Iterator<Item = Sample>) -> Option<Frame> {
    Some([input.next()?, input.next()?])
}

/// The largest number that divides both.
fn common(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

#[cfg(test)]
mod tests {
    use std::num::NonZero;

    use rodio::buffer::SamplesBuffer;
    use rodio::source::UniformSourceIterator;

    use super::*;

    fn rate(hz: u32) -> SampleRate {
        NonZero::new(hz).unwrap()
    }

    /// Two channels of noise.
    fn noise(frames: usize) -> Vec<Sample> {
        let mut x = 0x2545_f491_u32;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as f32 / u32::MAX as f32 * 2.2 - 1.1
        };
        (0..frames * 2).map(|_| next()).collect()
    }

    /// Every sample is rodio's, up to the end and wherever a block ends.
    #[test]
    fn the_samples_are_those_of_rodio() {
        let two = NonZero::new(2).unwrap();
        let rates = [
            (48_000, 44_100),
            (44_100, 48_000),
            (48_000, 96_000),
            (48_000, 192_000),
            (44_100, 192_000),
            (96_000, 44_100),
            (48_000, 16_000),
            (22_050, 48_000),
        ];
        for (from, to) in rates {
            for frames in [0, 1, 2, 3, 147, 4_801] {
                let samples = noise(frames);
                let source = SamplesBuffer::new(two, rate(from), samples.clone());
                let mut theirs: Vec<Sample> =
                    UniformSourceIterator::new(source, two, rate(to)).collect();
                let mut ours = Vec::new();
                let mut source = Resampled::new(samples.into_iter(), rate(from), rate(to));
                for block in [2, 6, 960, 1_024].into_iter().cycle() {
                    let mut out = vec![0.; block];
                    let more = source.add_to(&mut out);
                    ours.extend(out);
                    if !more {
                        break;
                    }
                }
                // The block it ends in goes on with silence.
                assert!(
                    ours.len() >= theirs.len(),
                    "{from} to {to}, {frames} frames"
                );
                theirs.resize(ours.len(), 0.);
                let same = ours.iter().zip(&theirs).all(|(a, b)| a == b);
                assert!(same, "{from} to {to}, {frames} frames");
            }
        }
    }

    /// A source that gives nothing for a moment and then goes on.
    #[test]
    fn a_source_that_comes_back_plays_on() {
        let mut asked = 0;
        let back = std::iter::from_fn(move || {
            asked += 1;
            (asked != 9).then_some(0.5)
        });
        let mut source = Resampled::new(back, rate(48_000), rate(44_100));
        let mut out = [0.; 64];
        assert!(source.add_to(&mut out));
        assert!(out.iter().all(|&s| s == 0.5), "{out:?}");
    }
}
