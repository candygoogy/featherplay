//! Parametric headphone correction: up to ten free filters (peak, low shelf, high shelf;
//! frequency, gain, Q) and a preamp, applied before the listener's five-band equalizer.
//!
//! Strength (`0.0..=1.0`) scales every filter gain and the preamp together. `prepare` sweeps
//! 20 Hz..20 kHz off the audio thread on every change and lowers the preamp by anything over
//! 0 dB (the safety limiter covers transients and sub-20 Hz peaks). `Compare` keeps the filters
//! warm while outputting flat audio matched to `On`'s K-weighted pink-noise loudness (< 0.5 dB).

use std::f64::consts::PI;
use std::fmt;

use super::biquad::{self, Coeffs, MAX_NYQUIST_RATIO};

/// Maximum number of parametric bands in one headphone correction curve.
pub const MAX_HEADPHONE_FILTERS: usize = 10;

/// Accepted parameter bounds (covering all OPRA curves).
const MIN_FREQ_HZ: f32 = 8.5;
const MAX_FREQ_HZ: f32 = 20_000.0;
const MAX_GAIN_DB: f32 = 20.0;
const MIN_Q: f32 = 0.15;
const MAX_Q: f32 = 12.0;
const MIN_PREAMP_DB: f32 = -20.0;
const MAX_PREAMP_DB: f32 = 2.0;

/// Shape of one parametric filter.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterKind {
    Peak = 1,
    LowShelf = 2,
    HighShelf = 3,
}

impl FilterKind {
    pub(super) fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::Peak),
            2 => Some(Self::LowShelf),
            3 => Some(Self::HighShelf),
            _ => None,
        }
    }
}

/// One free parametric filter: kind, centre or corner frequency (Hz), gain at 100 % strength
/// (dB), and quality factor Q.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeadphoneFilter {
    pub kind: FilterKind,
    pub freq_hz: f32,
    pub gain_db: f32,
    pub q: f32,
}

impl HeadphoneFilter {
    pub const fn new(kind: FilterKind, freq_hz: f32, gain_db: f32, q: f32) -> Self {
        Self {
            kind,
            freq_hz,
            gain_db,
            q,
        }
    }

    fn is_valid(&self) -> bool {
        (MIN_FREQ_HZ..=MAX_FREQ_HZ).contains(&self.freq_hz)
            && (-MAX_GAIN_DB..=MAX_GAIN_DB).contains(&self.gain_db)
            && (MIN_Q..=MAX_Q).contains(&self.q)
    }
}

/// Whether headphone correction is off, active, or in its loudness-matched comparison state.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HeadphoneMode {
    /// Bypassed: leaves samples bit-identical to no correction.
    #[default]
    Off = 0,
    /// Preamp and filters active, scaled by strength.
    On = 1,
    /// Filters stay warm; output is flat audio matched to `On`'s loudness within 0.5 dB.
    Compare = 2,
}

impl HeadphoneMode {
    pub(super) fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::On,
            2 => Self::Compare,
            _ => Self::Off,
        }
    }
}

/// Why a headphone correction setting was refused before reaching the audio thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeadphoneError {
    TooManyFilters,
    InvalidPreamp,
    InvalidStrength,
    InvalidFilter { index: usize },
}

impl fmt::Display for HeadphoneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooManyFilters => write!(f, "at most {MAX_HEADPHONE_FILTERS} filters allowed"),
            Self::InvalidPreamp => write!(f, "preamp outside {MIN_PREAMP_DB}..={MAX_PREAMP_DB} dB"),
            Self::InvalidStrength => write!(f, "strength outside 0.0..=1.0"),
            Self::InvalidFilter { index } => write!(f, "invalid headphone filter at index {index}"),
        }
    }
}

impl std::error::Error for HeadphoneError {}

/// Validated headphone correction settings: up to 10 parametric filters, a preamp, a strength
/// in `0.0..=1.0`, and the mode (`Off`, `On`, `Compare`). Can only be built via `off()` or
/// `new(...)`, so every value reaching the audio thread is already valid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeadphoneCorrection {
    pub(super) mode: HeadphoneMode,
    pub(super) preamp_db: f32,
    pub(super) strength: f32,
    pub(super) filters: [Option<HeadphoneFilter>; MAX_HEADPHONE_FILTERS],
    pub(super) count: usize,
}

impl Default for HeadphoneCorrection {
    fn default() -> Self {
        Self::off()
    }
}

impl HeadphoneCorrection {
    /// Correction off, no filters.
    pub const fn off() -> Self {
        Self {
            mode: HeadphoneMode::Off,
            preamp_db: 0.0,
            strength: 1.0,
            filters: [None; MAX_HEADPHONE_FILTERS],
            count: 0,
        }
    }

    /// Validates all parameters once before anything can reach the audio thread.
    pub fn new(
        mode: HeadphoneMode,
        preamp_db: f32,
        strength: f32,
        filters: &[HeadphoneFilter],
    ) -> Result<Self, HeadphoneError> {
        if filters.len() > MAX_HEADPHONE_FILTERS {
            return Err(HeadphoneError::TooManyFilters);
        }
        if !preamp_db.is_finite() || !(MIN_PREAMP_DB..=MAX_PREAMP_DB).contains(&preamp_db) {
            return Err(HeadphoneError::InvalidPreamp);
        }
        if !strength.is_finite() || !(0.0..=1.0).contains(&strength) {
            return Err(HeadphoneError::InvalidStrength);
        }
        let mut slots = [None; MAX_HEADPHONE_FILTERS];
        for (index, &filter) in filters.iter().enumerate() {
            if !filter.is_valid() {
                return Err(HeadphoneError::InvalidFilter { index });
            }
            slots[index] = Some(filter);
        }
        Ok(Self {
            mode,
            preamp_db,
            strength,
            filters: slots,
            count: filters.len(),
        })
    }
}

/// Gains computed off the audio thread for one sample rate: the peak-clamped preamp and the
/// loudness-matched comparison gain.
#[derive(Clone, Copy, Debug)]
pub(super) struct Prepared {
    pub rate: u32,
    pub effective_preamp_db: f32,
    pub compare_gain: f32,
}

impl Default for Prepared {
    fn default() -> Self {
        Self {
            rate: 0,
            effective_preamp_db: 0.0,
            compare_gain: 1.0,
        }
    }
}

/// Validated correction and its off-thread `Prepared` gains, transferred via `BusControls`.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Snapshot {
    pub correction: HeadphoneCorrection,
    pub prepared: Prepared,
}

impl Snapshot {
    #[cfg(test)]
    pub fn from_correction(correction: HeadphoneCorrection, rate: u32) -> Self {
        Self {
            prepared: prepare(&correction, rate),
            correction,
        }
    }
}

/// Compiles active biquads for `c` at `rate`, skipping zero-gain bands and frequencies above
/// `0.48 * rate`.
fn compile_filters(
    c: &HeadphoneCorrection,
    rate: u32,
    coeffs: &mut [Coeffs; MAX_HEADPHONE_FILTERS],
    order: &mut [usize; MAX_HEADPHONE_FILTERS],
) -> usize {
    let strength = f64::from(c.strength);
    let mut active = 0;
    for (k, slot) in c.filters[..c.count].iter().enumerate() {
        let Some(f) = slot else { continue };
        let gain_db = f64::from(f.gain_db) * strength;
        if gain_db == 0.0 {
            continue;
        }
        if let Some(biquad) =
            Coeffs::for_filter(f.kind, rate, f64::from(f.freq_hz), f64::from(f.q), gain_db)
        {
            coeffs[k] = biquad;
            order[active] = k;
            active += 1;
        }
    }
    active
}

/// Log-spaced frequencies from `f_min` to `f_max` inclusive.
fn log_freqs(f_min: f64, f_max: f64, points: usize) -> impl Iterator<Item = f64> {
    let step = (f_max / f_min).powf(1.0 / (points - 1) as f64);
    (0..points).scan(f_min, move |f, _| {
        let cur = *f;
        *f *= step;
        Some(cur)
    })
}

/// Works out the 20 Hz..20 kHz peak at `rate`, lowers the scaled preamp by anything over
/// 0 dB, and computes the ITU-R BS.1770 K-weighted pink-noise loudness match for `Compare`.
/// Called only off the audio thread.
pub(super) fn prepare(c: &HeadphoneCorrection, rate: u32) -> Prepared {
    if c.mode == HeadphoneMode::Off || rate == 0 {
        return Prepared {
            rate,
            ..Prepared::default()
        };
    }
    let scaled_preamp_db = f64::from(c.preamp_db) * f64::from(c.strength);
    let mut coeffs = [Coeffs::IDENTITY; MAX_HEADPHONE_FILTERS];
    let mut order = [0usize; MAX_HEADPHONE_FILTERS];
    let active = compile_filters(c, rate, &mut coeffs, &mut order);

    let rate_f = f64::from(rate);
    let f_min = 20.0f64;
    let f_max = 20_000.0f64.min(MAX_NYQUIST_RATIO * rate_f);
    let mag_at = |f: f64| cascade_mag_sq(&coeffs, &order[..active], 2.0 * PI * f / rate_f);

    // Peak sweep over 20 Hz..=min(20 kHz, 0.48 * rate), plus each active band's centre
    // frequency so even a Q = 12 peak cannot fall between grid points.
    let mut max_filter_sq = 0.0f64;
    if f_max > f_min {
        for f in log_freqs(f_min, f_max, 256) {
            max_filter_sq = max_filter_sq.max(mag_at(f));
        }
        for &k in &order[..active] {
            if let Some(f0) = c.filters[k].map(|fl| f64::from(fl.freq_hz))
                && (f_min..=f_max).contains(&f0)
            {
                max_filter_sq = max_filter_sq.max(mag_at(f0));
            }
        }
    }
    if max_filter_sq <= 0.0 || !max_filter_sq.is_finite() {
        max_filter_sq = 1.0;
    }
    let peak_db = scaled_preamp_db + 10.0 * max_filter_sq.log10();
    let effective_preamp_db = scaled_preamp_db - peak_db.max(0.0);
    let effective_preamp = 10f64.powf(effective_preamp_db / 20.0);

    // Loudness-matching gain for `Compare`: K-weighted pink-noise power ratio over 20..20 kHz.
    let (mut corr_pow, mut flat_pow) = (0.0, 0.0);
    if f_max > f_min {
        let preamp_sq = effective_preamp * effective_preamp;
        for f in log_freqs(f_min, f_max, 128) {
            let kw = k_weight_sq(f);
            corr_pow += kw * preamp_sq * mag_at(f);
            flat_pow += kw;
        }
    }
    let compare_gain = if flat_pow > 0.0 && corr_pow > 0.0 && corr_pow.is_finite() {
        (corr_pow / flat_pow).sqrt()
    } else {
        effective_preamp
    };

    Prepared {
        rate,
        effective_preamp_db: effective_preamp_db as f32,
        compare_gain: compare_gain as f32,
    }
}

fn cascade_mag_sq(coeffs: &[Coeffs; MAX_HEADPHONE_FILTERS], order: &[usize], w: f64) -> f64 {
    let s = (0.5 * w).sin();
    let phi = s * s;
    order
        .iter()
        .fold(1.0, |acc, &k| acc * coeffs[k].magnitude_sq(phi))
}

// ITU-R BS.1770-4 K-weighting prototype stage parameters (shelf + high-pass).
const K_F1: f64 = 1_681.974_450_955_533;
const K_Q1: f64 = 0.707_175_236_955_419_6;
const K_VH: f64 = 1.584_864_701_130_856;
const K_VB: f64 = 1.258_720_930_232_562;
const K_F2: f64 = 38.135_470_876_024_44;
const K_Q2: f64 = 0.500_327_037_323_877_3;

/// Squared magnitude of the ITU-R BS.1770-4 K-weighting analog prototype at `f` Hz.
fn k_weight_sq(f: f64) -> f64 {
    let (u, r) = (f / K_F1, f / K_F2);
    let (u2, r2) = (u * u, r * r);
    let w1 = ((1.0 - K_VH * u2).powi(2) + (K_VB * u / K_Q1).powi(2))
        / ((1.0 - u2).powi(2) + (u / K_Q1).powi(2));
    w1 * (r2 * r2) / ((1.0 - r2).powi(2) + (r / K_Q2).powi(2))
}

/// Headphone correction processor owned by `Chain`, one per output.
pub(crate) struct Headphone {
    rate: u32,
    mode: HeadphoneMode,
    coeffs: [Coeffs; MAX_HEADPHONE_FILTERS],
    /// Indices of active non-zero filters, `order[..active]`.
    order: [usize; MAX_HEADPHONE_FILTERS],
    active: usize,
    /// `(kind, freq_hz.to_bits())` per active slot so strength/Compare keep filter state.
    slots: [Option<(FilterKind, u32)>; MAX_HEADPHONE_FILTERS],
    preamp: f64,
    compare_gain: f64,
    /// Per channel, per filter slot.
    state: Vec<[[f64; 2]; MAX_HEADPHONE_FILTERS]>,
}

impl Headphone {
    /// Allocates filter state for `channels`; call off the audio thread.
    pub fn new(channels: usize, rate: u32) -> Self {
        Self {
            rate,
            mode: HeadphoneMode::Off,
            coeffs: [Coeffs::IDENTITY; MAX_HEADPHONE_FILTERS],
            order: [0; MAX_HEADPHONE_FILTERS],
            active: 0,
            slots: [None; MAX_HEADPHONE_FILTERS],
            preamp: 1.0,
            compare_gain: 1.0,
            state: vec![[[0.0; 2]; MAX_HEADPHONE_FILTERS]; channels.max(1)],
        }
    }

    /// True whenever the correction is active or in its loudness-matched comparison state.
    pub fn is_on(&self) -> bool {
        self.mode != HeadphoneMode::Off
    }

    /// Applies `snap` using its off-thread `Prepared` gains. Never sweeps on the audio
    /// thread. Keeps filter state across strength moves and `On <-> Compare` switches.
    /// Returns `true` when at least one active band started from zeroed state in `On` mode.
    pub fn set(&mut self, snap: &Snapshot) -> bool {
        let was_warm = self.mode != HeadphoneMode::Off;
        self.mode = snap.correction.mode;
        let mut next_coeffs = [Coeffs::IDENTITY; MAX_HEADPHONE_FILTERS];
        let mut next_order = [0usize; MAX_HEADPHONE_FILTERS];
        let mut next_slots = [None; MAX_HEADPHONE_FILTERS];
        let active = if self.mode == HeadphoneMode::Off {
            self.preamp = 1.0;
            self.compare_gain = 1.0;
            0
        } else {
            self.preamp = 10f64.powf(f64::from(snap.prepared.effective_preamp_db) / 20.0);
            self.compare_gain = f64::from(snap.prepared.compare_gain);
            let n = compile_filters(
                &snap.correction,
                self.rate,
                &mut next_coeffs,
                &mut next_order,
            );
            for &k in &next_order[..n] {
                next_slots[k] = snap.correction.filters[k].map(|f| (f.kind, f.freq_hz.to_bits()));
            }
            n
        };
        let mut started_cold = false;
        for (k, &slot) in next_slots.iter().enumerate() {
            if slot.is_none() || !was_warm || self.slots[k] != slot {
                for ch in &mut self.state {
                    ch[k] = [0.0; 2];
                }
                started_cold |= self.mode == HeadphoneMode::On && slot.is_some();
            }
        }
        self.coeffs = next_coeffs;
        self.order = next_order;
        self.active = active;
        self.slots = next_slots;
        started_cold
    }

    /// Filters `buf`, interleaved with as many channels as `new` was given.
    pub fn process(&mut self, buf: &mut [f32]) {
        let write_filtered = match self.mode {
            HeadphoneMode::Off => return,
            HeadphoneMode::On => true,
            HeadphoneMode::Compare => false,
        };
        if self.active == 0 {
            let g = if write_filtered {
                self.preamp
            } else {
                self.compare_gain
            };
            if g != 1.0 {
                buf.iter_mut().for_each(|s| *s = (f64::from(*s) * g) as f32);
            }
            return;
        }
        if self.state.len() == 2 {
            self.filter::<2>(buf, write_filtered);
        } else {
            self.filter::<1>(buf, write_filtered);
        }
        for st in &mut self.state {
            for &k in &self.order[..self.active] {
                biquad::flush(&mut st[k]);
            }
        }
    }

    // Mirrors `eq::Equalizer::filter`: stereo channels share one loop for auto-vectorisation
    // without mixing or reordering either ear. In `Compare` (`write_filtered == false`), the
    // biquads still run to keep their state warm while `buf` receives flat `compare_gain`.
    fn filter<const N: usize>(&mut self, buf: &mut [f32], write_filtered: bool) {
        const CHUNK: usize = 64;
        let channels = self.state.len();
        let mut lane = [[0.0f64; N]; CHUNK];
        for chunk in buf.chunks_mut(CHUNK * channels) {
            let frames = chunk.len() / channels;
            let lane = &mut lane[..frames];
            for (group, state) in self.state.as_chunks_mut::<N>().0.iter_mut().enumerate() {
                let start = group * N;
                for (i, dst) in lane.iter_mut().enumerate() {
                    for j in 0..N {
                        let sample = f64::from(chunk[i * channels + start + j]);
                        dst[j] = sample * self.preamp;
                        if !write_filtered {
                            chunk[i * channels + start + j] = (sample * self.compare_gain) as f32;
                        }
                    }
                }
                for &k in &self.order[..self.active] {
                    let mut history = state.each_ref().map(|st| st[k]);
                    for frame in &mut *lane {
                        for j in 0..N {
                            frame[j] = self.coeffs[k].run(&mut history[j], frame[j]);
                        }
                    }
                    for j in 0..N {
                        state[j][k] = history[j];
                    }
                }
                if write_filtered {
                    for (i, src) in lane.iter().enumerate() {
                        for j in 0..N {
                            chunk[i * channels + start + j] = src[j] as f32;
                        }
                    }
                }
            }
        }
    }

    /// Takes `other`'s settings and state without allocating. Both were made for the same
    /// output.
    pub fn copy_from(&mut self, other: &Headphone) {
        self.rate = other.rate;
        self.mode = other.mode;
        self.coeffs = other.coeffs;
        self.order = other.order;
        self.active = other.active;
        self.slots = other.slots;
        self.preamp = other.preamp;
        self.compare_gain = other.compare_gain;
        self.state.copy_from_slice(&other.state);
    }

    #[cfg(test)]
    pub fn state(&self) -> impl Iterator<Item = f64> + '_ {
        self.state.iter().flatten().flatten().copied()
    }
}

#[cfg(test)]
mod tests {
    use FilterKind::*;
    use HeadphoneMode::*;

    use super::*;

    const RATES: [u32; 3] = [44_100, 48_000, 96_000];

    /// Independent RBJ Audio EQ Cookbook complex frequency response (dB) of one filter at
    /// `hz`, checking `biquad.rs` independently of `Coeffs::magnitude_sq`.
    fn formula_filter_db(f: HeadphoneFilter, rate: u32, strength: f64, hz: f64) -> f64 {
        let gain_db = f64::from(f.gain_db) * strength;
        if gain_db == 0.0 {
            return 0.0;
        }
        let w0 = 2.0 * PI * f64::from(f.freq_hz) / f64::from(rate);
        let a = 10f64.powf(gain_db / 40.0);
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * f64::from(f.q));
        let (b, aa) = match f.kind {
            Peak => (
                [1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a],
                [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a],
            ),
            LowShelf | HighShelf => {
                let s = if f.kind == HighShelf { 1.0 } else { -1.0 };
                let (k, p, m) = (2.0 * a.sqrt() * alpha, a + 1.0, a - 1.0);
                let (smc, spc) = (s * m * cos, s * p * cos);
                (
                    [
                        a * (p + smc + k),
                        -s * 2.0 * a * (m + spc),
                        a * (p + smc - k),
                    ],
                    [p - smc + k, s * 2.0 * (m - spc), p - smc - k],
                )
            }
        };
        let w = 2.0 * PI * hz / f64::from(rate);
        let ((s1, c1), (s2, c2)) = ((-w).sin_cos(), (-2.0 * w).sin_cos());
        let (nr, ni) = (b[0] + b[1] * c1 + b[2] * c2, b[1] * s1 + b[2] * s2);
        let (dr, di) = (aa[0] + aa[1] * c1 + aa[2] * c2, aa[1] * s1 + aa[2] * s2);
        10.0 * ((nr * nr + ni * ni) / (dr * dr + di * di)).log10()
    }

    /// Steady-state sine gain in dB through `hp` (stereo, 10 ms callbacks) at `hz`.
    fn measured_gain_db(hp: &mut Headphone, rate: u32, hz: f64) -> f64 {
        let (frames, block) = (rate as usize, (rate as usize / 100).max(64));
        let mut buf = vec![0f32; frames * 2];
        for i in 0..frames {
            let x = (0.25 * (2.0 * PI * hz * i as f64 / f64::from(rate)).sin()) as f32;
            buf[2 * i] = x;
            buf[2 * i + 1] = x;
        }
        let sq = |s: &[f32]| {
            s.iter()
                .step_by(2)
                .map(|&v| f64::from(v).powi(2))
                .sum::<f64>()
        };
        let inp_sq = sq(&buf[frames..]);
        for chunk in buf.chunks_mut(block * 2) {
            hp.process(chunk);
        }
        10.0 * (sq(&buf[frames..]) / inp_sq).log10()
    }

    /// Discrete ITU-R BS.1770-4 K-weighting power over the second half of `stereo`'s left ear.
    fn k_weighted_power(rate: u32, stereo: &[f32]) -> f64 {
        let r = f64::from(rate);
        let blt = |f0: f64, q: f64, num: [f64; 3]| {
            let k = (PI * f0 / r).tan();
            let (k2, kq) = (k * k, k / q);
            let a0 = 1.0 + kq + k2;
            let b = [
                (num[0] + num[1] * kq + num[2] * k2) / a0,
                2.0 * (num[2] * k2 - num[0]) / a0,
                (num[0] - num[1] * kq + num[2] * k2) / a0,
            ];
            (b, [2.0 * (k2 - 1.0) / a0, (1.0 - kq + k2) / a0])
        };
        let (b1, a1) = blt(K_F1, K_Q1, [K_VH, K_VB, 1.0]);
        let (b2, a2) = blt(K_F2, K_Q2, [1.0, 0.0, 0.0]);
        let step = |b: [f64; 3], a: [f64; 2], s: &mut [f64; 2], x: f64| {
            let y = b[0] * x + s[0];
            s[0] = b[1] * x - a[0] * y + s[1];
            s[1] = b[2] * x - a[1] * y;
            y
        };
        let (frames, mut s1, mut s2, mut sum) = (stereo.len() / 2, [0.0; 2], [0.0; 2], 0.0);
        let skip = frames / 2;
        for (i, &x) in stereo.iter().step_by(2).enumerate() {
            let y = step(b2, a2, &mut s2, step(b1, a1, &mut s1, f64::from(x)));
            if i >= skip {
                sum += y * y;
            }
        }
        sum / (frames - skip) as f64
    }

    /// Rate-independent pink-spectrum reference (60 log-spaced equal-power tones, 25..18 kHz).
    fn pink_reference(rate: u32) -> Vec<f32> {
        let (frames, amp) = (rate as usize, 0.12 / 60.0f64.sqrt());
        let mut out = vec![0f32; frames * 2];
        for (t, f) in log_freqs(25.0, 18_000.0, 60).enumerate() {
            let phase = (t.wrapping_mul(2_654_435_761) & 0xFFFF) as f64 / 65536.0 * 2.0 * PI;
            let w = 2.0 * PI * f / f64::from(rate);
            for i in 0..frames {
                let s = (amp * (w * i as f64 + phase).sin()) as f32;
                out[2 * i] += s;
                out[2 * i + 1] += s;
            }
        }
        out
    }

    #[test]
    fn response_matches_formula_within_0_1_db_at_all_three_rates() {
        let f = HeadphoneFilter::new;
        // Ten bands: peak, low/high shelves with non-0.707 Q (2.2, 0.4), and 20 kHz at 44.1 kHz.
        let filters = [
            f(LowShelf, 90.0, 5.5, 2.2),
            f(Peak, 180.0, -3.0, 1.4),
            f(Peak, 420.0, 1.8, 0.9),
            f(Peak, 1000.0, -2.5, 2.0),
            f(Peak, 2100.0, 3.2, 3.0),
            f(Peak, 3800.0, -4.0, 4.5),
            f(Peak, 6000.0, 2.0, 2.5),
            f(Peak, 8500.0, -3.5, 5.0),
            f(HighShelf, 10_000.0, 3.0, 0.4),
            f(LowShelf, 20_000.0, -1.5, 0.71),
        ];
        let preamp_db = -12.0;
        let freqs = [
            40.0, 90.0, 180.0, 420.0, 1000.0, 2100.0, 3800.0, 6000.0, 10_000.0, 16_000.0,
        ];
        for rate in RATES {
            for s in [1.0f32, 0.5] {
                let corr = HeadphoneCorrection::new(On, preamp_db, s, &filters).unwrap();
                let snap = Snapshot::from_correction(corr, rate);
                assert!((snap.prepared.effective_preamp_db - preamp_db * s).abs() < 1e-4);
                for &hz in &freqs {
                    let mut hp = Headphone::new(2, rate);
                    hp.set(&snap);
                    let got = measured_gain_db(&mut hp, rate, hz);
                    let want = f64::from(preamp_db) * f64::from(s)
                        + filters
                            .iter()
                            .map(|&fl| formula_filter_db(fl, rate, f64::from(s), hz))
                            .sum::<f64>();
                    assert!(
                        (got - want).abs() <= 0.1,
                        "{rate} Hz, s={s}, {hz} Hz: {got:.3} vs {want:.3}"
                    );
                }
            }
        }
    }

    #[test]
    fn peak_above_zero_db_lowers_preamp_without_changing_shape() {
        let f = HeadphoneFilter::new;
        let filters = [f(Peak, 1500.0, 4.0, 6.0), f(HighShelf, 8000.0, 2.0, 0.71)];
        for rate in RATES {
            let corr = HeadphoneCorrection::new(On, 0.5, 1.0, &filters).unwrap();
            let snap = Snapshot::from_correction(corr, rate);
            assert!(snap.prepared.effective_preamp_db <= -3.9, "rate {rate}");
            let mut hp = Headphone::new(2, rate);
            hp.set(&snap);
            let at_peak = measured_gain_db(&mut hp, rate, 1500.0);
            assert!(
                (-0.15..=0.05).contains(&at_peak),
                "rate {rate}: {at_peak:.3} dB"
            );
        }
    }

    #[test]
    fn compare_state_is_flat_and_matches_loudness_within_0_5_db() {
        let (f, mk) = (HeadphoneFilter::new, HeadphoneCorrection::new);
        let harman = [
            f(LowShelf, 105.0, 5.5, 0.71),
            f(Peak, 180.0, -2.0, 0.8),
            f(Peak, 1600.0, 1.5, 1.5),
            f(Peak, 3200.0, 2.0, 2.5),
            f(HighShelf, 10_000.0, 1.5, 0.71),
        ];
        let cut = [
            f(LowShelf, 105.0, -4.5, 0.71),
            f(Peak, 200.0, -5.0, 0.9),
            f(Peak, 3000.0, 4.0, 1.8),
            f(HighShelf, 8000.0, 2.0, 0.71),
        ];
        let cases: &[(&str, f32, f32, &[HeadphoneFilter])] = &[
            ("harman", -5.9, 1.0, &harman),
            ("bass-cut", -4.2, 1.0, &cut),
            ("half-strength", -5.9, 0.5, &harman[..2]),
            ("preamp-only", -6.0, 1.0, &[]),
        ];
        for rate in RATES {
            let sig = pink_reference(rate);
            for &(name, preamp, s, filters) in cases {
                let (mut hp_on, mut hp_cmp) = (Headphone::new(2, rate), Headphone::new(2, rate));
                hp_on.set(&Snapshot::from_correction(
                    mk(On, preamp, s, filters).unwrap(),
                    rate,
                ));
                hp_cmp.set(&Snapshot::from_correction(
                    mk(Compare, preamp, s, filters).unwrap(),
                    rate,
                ));
                let (mut buf_on, mut buf_cmp) = (sig.clone(), sig.clone());
                hp_on.process(&mut buf_on);
                hp_cmp.process(&mut buf_cmp);

                let ratio = k_weighted_power(rate, &buf_on) / k_weighted_power(rate, &buf_cmp);
                let diff = 10.0 * ratio.log10();
                assert!(diff.abs() <= 0.5, "{name} @ {rate}: diff {diff:+.3} dB");
                let (gl, gm, gh) = (
                    measured_gain_db(&mut hp_cmp, rate, 100.0),
                    measured_gain_db(&mut hp_cmp, rate, 1000.0),
                    measured_gain_db(&mut hp_cmp, rate, 8000.0),
                );
                assert!(
                    (gl - gm).abs() < 0.01 && (gh - gm).abs() < 0.01,
                    "{name} @ {rate}"
                );
            }
        }
    }

    #[test]
    fn bad_input_is_refused_or_skipped_safely() {
        let f = HeadphoneFilter::new;
        let ok = f(Peak, 1000.0, 3.0, 1.0);
        let err = |p, s, flts: &[HeadphoneFilter], want| {
            assert_eq!(HeadphoneCorrection::new(On, p, s, flts), Err(want));
        };
        err(-3.0, 1.0, &[ok; 11], HeadphoneError::TooManyFilters);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -20.1, 2.1] {
            err(bad, 1.0, &[ok], HeadphoneError::InvalidPreamp);
        }
        for bad in [f32::NAN, f32::INFINITY, -0.01, 1.01] {
            err(-3.0, bad, &[ok], HeadphoneError::InvalidStrength);
        }
        let p = |hz, g, q| f(Peak, hz, g, q);
        for bad in [
            p(f32::NAN, 3.0, 1.0),
            p(1000.0, f32::NAN, 1.0),
            p(1000.0, 3.0, f32::NAN),
            p(1000.0, 3.0, 0.0),
            p(1000.0, 3.0, -1.0),
            f(HighShelf, 1000.0, 3.0, 0.1),
            p(1000.0, 3.0, 12.1),
            p(0.0, 3.0, 1.0),
            p(8.0, 3.0, 1.0),
            p(25_000.0, 3.0, 1.0),
            p(1000.0, 20.1, 1.0),
        ] {
            err(
                -3.0,
                1.0,
                &[ok, bad],
                HeadphoneError::InvalidFilter { index: 1 },
            );
        }

        // Valid 18 kHz band on a 16 kHz output (above half the sample rate) is skipped safely.
        let mixed = [
            f(Peak, 1000.0, -4.0, 1.0),
            f(HighShelf, 18_000.0, 6.0, 0.71),
        ];
        let corr = HeadphoneCorrection::new(On, -2.0, 1.0, &mixed).unwrap();
        let mut hp = Headphone::new(2, 16_000);
        hp.set(&Snapshot::from_correction(corr, 16_000));
        assert_eq!(hp.active, 1, "above-Nyquist filter must be skipped");
        let got = measured_gain_db(&mut hp, 16_000, 1000.0);
        let want = -2.0 + formula_filter_db(mixed[0], 16_000, 1.0, 1000.0);
        assert!((got - want).abs() <= 0.1, "got {got:.3}, want {want:.3}");
    }
}
