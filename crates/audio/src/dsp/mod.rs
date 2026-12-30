//! The master bus: what every output callback does to the mix before converting it to the
//! device's format. In order: headphone correction, the equalizer, the compressor ("Even out
//! loudness"), the volume, a safety limiter while any of the first three is on, then Mono and
//! the left/right balance (Settings > Sound), which only mix or lower the channels. One state
//! serves every voice, so a later crossfade gets one equalizer and one compressor, as a master
//! bus should.
//!
//! The settings reach the audio thread as atomics in `BusControls`, with a generation
//! counter (and a wait-free seqlock for the headphone filters): the bus looks at it once per
//! callback and recomputes its coefficients only when it moved. Nothing on the audio thread
//! locks, allocates or does I/O. With everything off and the volume at 1.0 the bus is a plain
//! copy. The bus only runs while the output stream does, so it costs nothing while paused.

mod biquad;
mod compressor;
#[cfg(test)]
mod cost;
mod eq;
mod headphone;
mod limiter;

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};

use featherplay_core::sync::LockExt;
use rodio::cpal::FromSample;

pub use compressor::Compressor;
pub use headphone::{
    FilterKind, HeadphoneCorrection, HeadphoneError, HeadphoneFilter, HeadphoneMode,
    MAX_HEADPHONE_FILTERS,
};

/// Frames the bus works on at once; a longer callback is done in several steps.
const STEP_FRAMES: usize = 1024;

/// One parametric filter slot stored atomically inside `BusControls`.
#[derive(Default)]
struct AtomicFilter {
    kind: AtomicU8,
    freq_hz: AtomicU32,
    gain_db: AtomicU32,
    q: AtomicU32,
}

/// What the master-bus safety limiter is doing right now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum LimiterReading {
    /// Bypassed because headphone correction, equalizer and loudness are all off.
    #[default]
    Off,
    /// Engaged in the master bus and not currently reducing peaks.
    Ready,
    /// Actively reducing peaks by `reduction_db` (negative dB, e.g. `-1.4`).
    Reducing { reduction_db: f32 },
}

/// Off-thread headphone spec and live local output-rate stack; NEVER touched on the audio
/// thread. Dropping a failed or closed output restores the previous living output's rate.
#[derive(Default)]
struct HeadphoneControl {
    spec: HeadphoneCorrection,
    /// Saved correction per local output key, looked up off the audio thread before a new
    /// output starts so it plays the right curve from sample 0.
    profiles: HashMap<String, HeadphoneCorrection>,
    /// True once per-output profile management is active (controller startup).
    profiles_active: bool,
    /// Stable key of the currently committed local output.
    active_key: Option<String>,
    live_rates: Vec<(u64, u32)>,
    next_bus_id: u64,
}

/// The bus's settings, written by the engine and read by the output callback.
pub(crate) struct BusControls {
    /// The volume as an amplitude gain (`perceptual_gain` of the slider), as `f32` bits.
    gain: AtomicU32,
    eq_on: AtomicBool,
    bands: [AtomicU32; 5],
    compressor: AtomicU8,
    /// Mono: both channels in each ear.
    mono: AtomicBool,
    /// The balance, -1.0 (left only) to 1.0 (right only), as `f32` bits.
    balance: AtomicU32,
    /// Authoritative headphone state and writer serialiser; NEVER touched on the audio thread.
    headphone_control: Mutex<HeadphoneControl>,
    /// A newly opened bus must not pick up its predecessor's settings before commit.
    committed_bus: AtomicU64,
    /// Active local output sample rate for off-thread preparation.
    output_rate: AtomicU32,
    /// Seqlock counter for the headphone atomics: odd while a write is in progress.
    headphone_seq: AtomicU32,
    headphone_mode: AtomicU8,
    headphone_preamp: AtomicU32,
    headphone_strength: AtomicU32,
    headphone_count: AtomicU8,
    headphone_filters: [AtomicFilter; MAX_HEADPHONE_FILTERS],
    headphone_prepared_rate: AtomicU32,
    headphone_eff_preamp: AtomicU32,
    headphone_compare_gain: AtomicU32,
    /// Bumped after each change of headphone correction, the equalizer or the compressor.
    generation: AtomicU32,
    /// True while someone is viewing the Sound path limiter meter; false skips all recording.
    limiter_watch: AtomicBool,
    /// Lowest limiter gain observed since the last read (`f32` bits in `0.0..=1.0`).
    limiter_min_gain: AtomicU32,
    /// True while playing to a network speaker (where headphone correction is skipped).
    limiter_remote: AtomicBool,
}

impl Default for BusControls {
    fn default() -> Self {
        BusControls {
            gain: AtomicU32::new(1.0f32.to_bits()),
            eq_on: AtomicBool::new(false),
            bands: Default::default(),
            compressor: AtomicU8::new(0),
            mono: AtomicBool::new(false),
            balance: AtomicU32::new(0.0f32.to_bits()),
            headphone_control: Mutex::new(HeadphoneControl::default()),
            committed_bus: AtomicU64::new(u64::MAX),
            output_rate: AtomicU32::new(48_000),
            headphone_seq: AtomicU32::new(0),
            headphone_mode: AtomicU8::new(HeadphoneMode::Off as u8),
            headphone_preamp: AtomicU32::new(0.0f32.to_bits()),
            headphone_strength: AtomicU32::new(1.0f32.to_bits()),
            headphone_count: AtomicU8::new(0),
            headphone_filters: std::array::from_fn(|_| AtomicFilter::default()),
            headphone_prepared_rate: AtomicU32::new(0),
            headphone_eff_preamp: AtomicU32::new(0.0f32.to_bits()),
            headphone_compare_gain: AtomicU32::new(1.0f32.to_bits()),
            generation: AtomicU32::new(0),
            limiter_watch: AtomicBool::new(false),
            limiter_min_gain: AtomicU32::new(1.0f32.to_bits()),
            limiter_remote: AtomicBool::new(false),
        }
    }
}

impl BusControls {
    pub fn set_gain(&self, g: f32) {
        self.gain.store(g.to_bits(), Ordering::Relaxed);
    }

    fn gain(&self) -> f32 {
        f32::from_bits(self.gain.load(Ordering::Relaxed))
    }

    /// Publishes `c` and its `Prepared` gains for `rate` through the wait-free seqlock.
    /// Caller holds `self.headphone_control` off the audio thread.
    fn publish_headphone(&self, c: &HeadphoneCorrection, rate: u32, bump_generation: bool) {
        let prepared = headphone::prepare(c, rate);
        self.headphone_seq.fetch_add(1, Ordering::Relaxed);
        std::sync::atomic::fence(Ordering::Release);
        self.headphone_mode.store(c.mode as u8, Ordering::Relaxed);
        self.headphone_preamp
            .store(c.preamp_db.to_bits(), Ordering::Relaxed);
        self.headphone_strength
            .store(c.strength.to_bits(), Ordering::Relaxed);
        self.headphone_count.store(c.count as u8, Ordering::Relaxed);
        for (af, slot) in self.headphone_filters.iter().zip(&c.filters) {
            match slot {
                Some(f) => {
                    af.kind.store(f.kind as u8, Ordering::Relaxed);
                    af.freq_hz.store(f.freq_hz.to_bits(), Ordering::Relaxed);
                    af.gain_db.store(f.gain_db.to_bits(), Ordering::Relaxed);
                    af.q.store(f.q.to_bits(), Ordering::Relaxed);
                }
                None => {
                    af.kind.store(0, Ordering::Relaxed);
                    af.freq_hz.store(0, Ordering::Relaxed);
                    af.gain_db.store(0, Ordering::Relaxed);
                    af.q.store(0, Ordering::Relaxed);
                }
            }
        }
        self.headphone_prepared_rate
            .store(prepared.rate, Ordering::Relaxed);
        self.headphone_eff_preamp
            .store(prepared.effective_preamp_db.to_bits(), Ordering::Relaxed);
        self.headphone_compare_gain
            .store(prepared.compare_gain.to_bits(), Ordering::Relaxed);
        self.headphone_seq.fetch_add(1, Ordering::Release);
        if bump_generation {
            self.generation.fetch_add(1, Ordering::Release);
        }
    }

    /// Sets the headphone correction (`None` turns it off). Computes the 20 Hz..20 kHz peak
    /// clamp and loudness-matched comparison gain off the audio thread.
    pub fn set_headphone_correction(&self, correction: Option<HeadphoneCorrection>) {
        let mut ctl = self.headphone_control.lock_or_recover();
        ctl.spec = correction.unwrap_or_else(HeadphoneCorrection::off);
        let rate = self.output_rate.load(Ordering::Acquire);
        self.publish_headphone(&ctl.spec, rate, true);
    }

    /// Replaces the saved per-output headphone corrections used whenever a local output opens.
    /// Does not disturb a live `Compare` state on the currently playing output.
    pub fn set_headphone_profiles(&self, profiles: HashMap<String, HeadphoneCorrection>) {
        let mut ctl = self.headphone_control.lock_or_recover();
        ctl.profiles = profiles;
        ctl.profiles_active = true;
    }

    /// Updates or removes the saved headphone correction for one local output key.
    pub fn set_headphone_profile(&self, key: String, correction: Option<HeadphoneCorrection>) {
        let mut ctl = self.headphone_control.lock_or_recover();
        ctl.profiles_active = true;
        let current = ctl.active_key.as_deref() == Some(key.as_str());
        match correction {
            Some(mut c) => {
                if c.mode == HeadphoneMode::Compare {
                    c.mode = HeadphoneMode::On;
                }
                ctl.profiles.insert(key, c);
            }
            None => {
                ctl.profiles.remove(&key);
            }
        }
        if current {
            ctl.spec = correction.unwrap_or_default();
            self.publish_headphone(&ctl.spec, self.output_rate.load(Ordering::Acquire), true);
        }
    }

    /// Current live headphone correction specification.
    pub fn active_headphone_correction(&self) -> HeadphoneCorrection {
        self.headphone_control.lock_or_recover().spec
    }

    /// Effective peak-clamped preamp (dB) of the currently prepared headphone correction, or
    /// `None` while correction is off.
    pub fn headphone_effective_preamp_db(&self) -> Option<f32> {
        let ctl = self.headphone_control.lock_or_recover();
        if ctl.spec.mode == HeadphoneMode::Off {
            None
        } else {
            Some(f32::from_bits(
                self.headphone_eff_preamp.load(Ordering::Relaxed),
            ))
        }
    }

    /// Resolves the initial headphone snapshot for a candidate local output at `rate` without
    /// mutating the active output's live controls (so a failed open leaves it untouched).
    fn initial_headphone_for(&self, key: Option<&str>, rate: u32) -> headphone::Snapshot {
        let ctl = self.headphone_control.lock_or_recover();
        let correction = match key {
            None => ctl.spec,
            Some(k) if ctl.active_key.as_deref() == Some(k) => ctl.spec,
            Some(_) if ctl.active_key.is_none() && !ctl.profiles_active => ctl.spec,
            Some(k) => ctl
                .profiles
                .get(k)
                .copied()
                .unwrap_or_else(HeadphoneCorrection::off),
        };
        headphone::Snapshot {
            prepared: headphone::prepare(&correction, rate),
            correction,
        }
    }

    /// Commits `key` as the active local output after it opens (or after Linux's default sink
    /// moves while the stream stays open). When `bump_generation` is true, an already-running
    /// bus crossfades to the new output's saved curve.
    pub fn commit_local_output(&self, key: Option<String>, rate: u32, bump_generation: bool) {
        let mut ctl = self.headphone_control.lock_or_recover();
        let changed = ctl.active_key != key;
        if changed && (ctl.profiles_active || ctl.active_key.is_some()) {
            ctl.spec = key
                .as_deref()
                .and_then(|k| ctl.profiles.get(k))
                .copied()
                .unwrap_or_else(HeadphoneCorrection::off);
        }
        ctl.active_key = key;
        self.limiter_remote.store(false, Ordering::Relaxed);
        self.output_rate.store(rate, Ordering::Release);
        self.publish_headphone(&ctl.spec, rate, bump_generation && changed);
        if let Some(&(id, _)) = ctl.live_rates.last() {
            self.committed_bus.store(id, Ordering::Release);
        }
    }

    /// Clears the active local output when playback moves to a network speaker or no device.
    pub fn clear_local_output(&self, remote: bool) {
        let mut ctl = self.headphone_control.lock_or_recover();
        ctl.active_key = None;
        if ctl.profiles_active {
            ctl.spec = HeadphoneCorrection::off();
            self.publish_headphone(&ctl.spec, self.output_rate.load(Ordering::Acquire), false);
        }
        self.limiter_remote.store(remote, Ordering::Relaxed);
    }

    /// Turns live limiter reduction metering on or off. Off, the audio thread skips recording.
    pub fn watch_limiter(&self, on: bool) {
        self.limiter_min_gain
            .store(1.0f32.to_bits(), Ordering::Relaxed);
        self.limiter_watch.store(on, Ordering::Release);
    }

    fn limiter_watched(&self) -> bool {
        self.limiter_watch.load(Ordering::Relaxed)
    }

    /// Records the lowest limiter gain seen in one audio callback (positive `0.0..=1.0` float
    /// bits compare in the same order as `f32`).
    fn record_limiter_gain(&self, gain: f32) {
        let bits = gain.clamp(0.0, 1.0).to_bits();
        let _ = self.limiter_min_gain.fetch_min(bits, Ordering::Relaxed);
    }

    /// Current safety limiter reading, consuming any recorded peak reduction since the last
    /// call. Reports `Ready` (never stale peaks) when not watched.
    pub fn limiter_reading(&self) -> LimiterReading {
        let shaped = self.eq_on.load(Ordering::Relaxed)
            || self.compressor.load(Ordering::Relaxed) != 0
            || (!self.limiter_remote.load(Ordering::Relaxed)
                && self.headphone_mode.load(Ordering::Relaxed) != HeadphoneMode::Off as u8);
        if !shaped {
            return LimiterReading::Off;
        }
        if !self.limiter_watch.load(Ordering::Relaxed) {
            return LimiterReading::Ready;
        }
        let gain = f32::from_bits(
            self.limiter_min_gain
                .swap(1.0f32.to_bits(), Ordering::Relaxed),
        );
        // Below -0.05 dB counts as active peak reduction.
        if gain > 0.0 && gain < 0.994 {
            LimiterReading::Reducing {
                reduction_db: 20.0 * gain.log10(),
            }
        } else {
            LimiterReading::Ready
        }
    }

    /// Registers a live local output at `rate` (off the audio thread) and precomputes the
    /// peak-clamped preamp and comparison gain for that rate.
    fn register_output(&self, rate: u32, key: Option<&str>) -> u64 {
        let mut ctl = self.headphone_control.lock_or_recover();
        let id = ctl.next_bus_id;
        ctl.next_bus_id += 1;
        ctl.live_rates.push((id, rate));
        if key.is_none() || ctl.active_key.as_deref() == key {
            self.output_rate.store(rate, Ordering::Release);
            self.publish_headphone(&ctl.spec, rate, false);
        }
        id
    }

    /// Unregisters a local output when it drops (e.g. a device that failed to open, or an old
    /// output replaced by a new one), restoring the surviving live output's rate if any.
    fn unregister_output(&self, id: u64) {
        let mut ctl = self.headphone_control.lock_or_recover();
        let prev_active = ctl.live_rates.last().map(|&(_, r)| r);
        ctl.live_rates.retain(|&(bus_id, _)| bus_id != id);
        if let Some(&(_, restored)) = ctl.live_rates.last()
            && prev_active != Some(restored)
        {
            self.output_rate.store(restored, Ordering::Release);
            let bump = ctl.spec.mode != HeadphoneMode::Off;
            self.publish_headphone(&ctl.spec, restored, bump);
        }
    }

    /// The equalizer's bands in dB, `None` for off.
    pub fn set_equalizer(&self, bands: Option<[f32; 5]>) {
        let active = bands.is_some_and(|b| b.iter().any(|&v| v.is_finite() && v != 0.0));
        self.eq_on.store(active, Ordering::Relaxed);
        for (a, b) in self.bands.iter().zip(bands.unwrap_or_default()) {
            a.store(b.to_bits(), Ordering::Relaxed);
        }
        self.generation.fetch_add(1, Ordering::Release);
    }

    /// Mono and the balance (-1.0 left only, 1.0 right only; clamped, NaN centred). Each
    /// output glides to them within `FADE_FRAMES`.
    pub fn set_stereo(&self, mono: bool, balance: f32) {
        let balance = if balance.is_nan() {
            0.0
        } else {
            balance.clamp(-1.0, 1.0)
        };
        self.mono.store(mono, Ordering::Relaxed);
        self.balance.store(balance.to_bits(), Ordering::Relaxed);
    }

    /// The channel gains and mono amount the balance and Mono ask for: `[left, right, mono]`.
    fn stereo(&self) -> [f32; 3] {
        let b = f32::from_bits(self.balance.load(Ordering::Relaxed));
        let mono = if self.mono.load(Ordering::Relaxed) {
            1.0
        } else {
            0.0
        };
        [(1.0 - b).min(1.0), (1.0 + b).min(1.0), mono]
    }

    pub fn set_compressor(&self, c: Compressor) {
        let v = match c {
            Compressor::Off => 0,
            Compressor::Light => 1,
            Compressor::Strong => 2,
        };
        self.compressor.store(v, Ordering::Relaxed);
        self.generation.fetch_add(1, Ordering::Release);
    }

    /// Wait-free snapshot read for the audio callback. Returns `None` if a headphone write is
    /// in flight so the callback keeps its previous state and picks up the new one next block.
    fn try_read(&self) -> Option<(u32, headphone::Snapshot, Option<[f32; 5]>, Compressor)> {
        let generation = self.generation.load(Ordering::Acquire);
        let s1 = self.headphone_seq.load(Ordering::Acquire);
        if s1 & 1 != 0 {
            return None;
        }
        let mode = HeadphoneMode::from_u8(self.headphone_mode.load(Ordering::Relaxed));
        let preamp_db = f32::from_bits(self.headphone_preamp.load(Ordering::Relaxed));
        let strength = f32::from_bits(self.headphone_strength.load(Ordering::Relaxed));
        let count =
            usize::from(self.headphone_count.load(Ordering::Relaxed)).min(MAX_HEADPHONE_FILTERS);
        let mut filters = [None; MAX_HEADPHONE_FILTERS];
        for (slot, af) in filters[..count]
            .iter_mut()
            .zip(&self.headphone_filters[..count])
        {
            if let Some(kind) = FilterKind::from_u8(af.kind.load(Ordering::Relaxed)) {
                *slot = Some(HeadphoneFilter {
                    kind,
                    freq_hz: f32::from_bits(af.freq_hz.load(Ordering::Relaxed)),
                    gain_db: f32::from_bits(af.gain_db.load(Ordering::Relaxed)),
                    q: f32::from_bits(af.q.load(Ordering::Relaxed)),
                });
            }
        }
        let prepared = headphone::Prepared {
            rate: self.headphone_prepared_rate.load(Ordering::Relaxed),
            effective_preamp_db: f32::from_bits(self.headphone_eff_preamp.load(Ordering::Relaxed)),
            compare_gain: f32::from_bits(self.headphone_compare_gain.load(Ordering::Relaxed)),
        };
        std::sync::atomic::fence(Ordering::Acquire);
        if self.headphone_seq.load(Ordering::Relaxed) != s1 {
            return None;
        }
        let hp = headphone::Snapshot {
            correction: HeadphoneCorrection {
                mode,
                preamp_db,
                strength,
                filters,
                count,
            },
            prepared,
        };
        let bands = self.eq_on.load(Ordering::Relaxed).then(|| {
            self.bands
                .each_ref()
                .map(|b| f32::from_bits(b.load(Ordering::Relaxed)))
        });
        let compressor = match self.compressor.load(Ordering::Relaxed) {
            1 => Compressor::Light,
            2 => Compressor::Strong,
            _ => Compressor::Off,
        };
        Some((generation, hp, bands, compressor))
    }

    /// Blocking read for `Bus::new` (off the audio thread).
    fn read_blocking(&self) -> (u32, headphone::Snapshot, Option<[f32; 5]>, Compressor) {
        loop {
            if let Some(snap) = self.try_read() {
                return snap;
            }
            std::hint::spin_loop();
        }
    }
}

/// The DSP chain, without the controls: pure processing on interleaved `f32` blocks.
pub(crate) struct Chain {
    channels: usize,
    headphone: headphone::Headphone,
    eq: eq::Equalizer,
    compressor: compressor::State,
    limiter: limiter::Limiter,
}

impl Chain {
    /// Allocates everything for `channels` at `rate`; call it off the audio thread.
    pub fn new(channels: usize, rate: u32) -> Self {
        let channels = channels.max(1);
        Chain {
            channels,
            headphone: headphone::Headphone::new(channels, rate),
            eq: eq::Equalizer::new(channels, rate),
            compressor: compressor::State::new(channels, rate),
            limiter: limiter::Limiter::new(rate),
        }
    }

    fn shaped(&self) -> bool {
        self.headphone.is_on() || self.eq.is_on() || self.compressor.is_on()
    }

    fn set(
        &mut self,
        headphone: &headphone::Snapshot,
        bands: Option<[f32; 5]>,
        c: Compressor,
    ) -> bool {
        let was = self.shaped();
        let cold = self.headphone.set(headphone);
        self.eq.set(bands);
        self.compressor.set(c);
        if !was {
            self.limiter.reset();
        }
        cold
    }

    /// Updates only the five-band equalizer and compressor, leaving the headphone stage as
    /// it is (when a bus sees a headphone snapshot prepared for another sample rate).
    fn set_eq_and_compressor(&mut self, bands: Option<[f32; 5]>, c: Compressor) {
        let was = self.shaped();
        self.eq.set(bands);
        self.compressor.set(c);
        if !was {
            self.limiter.reset();
        }
    }

    /// Takes `other`'s settings and state, without allocating. Both were made for the same
    /// output.
    fn copy_from(&mut self, other: &Chain) {
        self.headphone.copy_from(&other.headphone);
        self.eq.copy_from(&other.eq);
        self.compressor.copy_from(&other.compressor);
        self.limiter = other.limiter;
    }

    /// Runs `buf` (whole frames) through the chain at volume `gain`. Not inlined: one copy
    /// of the chain in the exe, not one per caller.
    #[inline(never)]
    pub fn process(&mut self, buf: &mut [f32], gain: f32) {
        let shaped = self.shaped();
        if shaped {
            self.headphone.process(buf);
            self.eq.process(buf);
            self.compressor.process(buf, self.channels);
        }
        if gain != 1.0 {
            for s in buf.iter_mut() {
                *s *= gain;
            }
        }
        if shaped {
            self.limiter.process(buf, self.channels);
        }
    }
}

/// The bus of one output: the chain, fed from its controls, with room for one step of the
/// mix in `f32`.
///
/// A change of the equalizer or the compressor mid-song would jump the output (the preamp,
/// a band coming in or out, the compressor's makeup), so for `FADE_FRAMES` after one the bus
/// runs the chain as it was beside the new one and crossfades from the first to the second.
pub(crate) struct Bus {
    controls: std::sync::Arc<crate::voice::Controls>,
    channels: usize,
    chain: Chain,
    /// The chain as it was before the latest change, while the crossfade runs.
    old: Chain,
    /// Frames of silent warmup for cold-started headphone bands (`Off -> On` or curve swap)
    /// before the crossfade begins, so low-frequency bands settle below −50 dB of the signal.
    warming: usize,
    /// Frames of the crossfade still to go.
    fading: usize,
    seen: u32,
    /// The output's sample rate, for the visualizer's tap (`scope`).
    rate: u32,
    /// Local outputs apply headphone correction; network speakers (`new_remote`) omit it.
    allow_headphone: bool,
    /// Registration id in `BusControls` for local outputs so `Drop` restores any surviving
    /// output's sample rate if opening a new device failed.
    bus_id: Option<u64>,
    pending_output: bool,
    scratch: Vec<f32>,
    old_scratch: Vec<f32>,
    /// Where Mono and the balance are now (`BusControls::stereo`'s order), gliding to the
    /// controls' values a step a frame.
    stereo: [f32; 3],
}

/// The crossfade after a change: about 5 ms.
const FADE_FRAMES: usize = 256;
/// Silent warmup before fading in a cold-started headphone stage (`Off -> On`): 120 ms lets
/// narrow low-frequency bass filters settle well below −50 dB before their output enters.
const HEADPHONE_WARM_MS: usize = 120;

impl Bus {
    /// Allocates the bus for a local output of `channels` at `rate`; call off the audio thread.
    #[cfg(test)]
    pub fn new(controls: std::sync::Arc<crate::voice::Controls>, channels: u16, rate: u32) -> Self {
        Self::build(controls, channels, rate, true, None)
    }

    /// Allocates the bus for the local output identified by `output_key`, applying that
    /// output's saved headphone correction from sample 0 without disturbing any currently
    /// playing output if opening fails.
    pub fn new_for_output(
        controls: std::sync::Arc<crate::voice::Controls>,
        channels: u16,
        rate: u32,
        output_key: Option<&str>,
    ) -> Self {
        Self::build(controls, channels, rate, true, output_key)
    }

    /// Allocates the bus for a network speaker (`open_remote`): omits headphone correction
    /// and never overwrites the local output's prepared sample rate.
    pub fn new_remote(
        controls: std::sync::Arc<crate::voice::Controls>,
        channels: u16,
        rate: u32,
    ) -> Self {
        Self::build(controls, channels, rate, false, None)
    }

    fn build(
        controls: std::sync::Arc<crate::voice::Controls>,
        channels: u16,
        rate: u32,
        allow_headphone: bool,
        output_key: Option<&str>,
    ) -> Self {
        let channels = usize::from(channels.max(1));
        let bus_id = allow_headphone.then(|| controls.bus.register_output(rate, output_key));
        let mut chain = Chain::new(channels, rate);
        let (seen, _, bands, c) = controls.bus.read_blocking();
        let hp = if allow_headphone {
            controls.bus.initial_headphone_for(output_key, rate)
        } else {
            headphone::Snapshot::default()
        };
        chain.set(&hp, bands, c);
        let stereo = controls.bus.stereo();
        Bus {
            controls,
            channels,
            chain,
            old: Chain::new(channels, rate),
            warming: 0,
            fading: 0,
            seen,
            rate,
            allow_headphone,
            bus_id,
            pending_output: output_key.is_some(),
            scratch: vec![0.0; STEP_FRAMES * channels],
            old_scratch: vec![0.0; STEP_FRAMES * channels],
            stereo,
        }
    }

    fn warm_frames(&self) -> usize {
        (self.rate as usize * HEADPHONE_WARM_MS) / 1000
    }

    /// Fills `out` (whole frames) through the chain from `mix`, which fills a block of
    /// whole frames with the mix (`MixerSource::fill`). On the audio thread.
    pub fn fill<T: FromSample<f32>>(&mut self, mut mix: impl FnMut(&mut [f32]), out: &mut [T]) {
        debug_assert!(
            out.len().is_multiple_of(self.channels),
            "a callback of whole frames"
        );
        self.update();
        let watched = self.controls.bus.limiter_watched();
        if watched {
            self.chain.limiter.begin_reading();
        }
        let gain = self.controls.bus.gain();
        let stereo = self.controls.bus.stereo();
        for chunk in out.chunks_mut(self.scratch.len()) {
            let buf = &mut self.scratch[..chunk.len()];
            mix(buf);
            for s in buf.iter_mut() {
                // A sample that isn't a number would stay in the filters' state.
                if !s.is_finite() {
                    *s = 0.0;
                }
            }
            self.step(chunk.len(), gain);
            self.stereo_step(chunk.len(), stereo);
            crate::scope::feed(&self.scratch[..chunk.len()], self.channels, gain, self.rate);
            for (d, &s) in chunk.iter_mut().zip(self.scratch.iter()) {
                *d = T::from_sample_(s);
            }
        }
        if watched {
            let gain = self.chain.limiter.end_reading();
            if self.chain.shaped() {
                self.controls.bus.record_limiter_gain(gain);
            }
        }
    }

    /// Takes the controls' settings if they changed once any running transition has finished,
    /// and starts the crossfade (with warmup whenever any headphone filter started cold).
    fn update(&mut self) {
        if self.warming > 0 || self.fading > 0 {
            return;
        }
        if self.controls.bus.generation.load(Ordering::Acquire) == self.seen {
            return;
        }
        if self.pending_output {
            if Some(self.controls.bus.committed_bus.load(Ordering::Acquire)) != self.bus_id {
                return;
            }
            self.pending_output = false;
        }
        let Some((seen, hp, bands, c)) = self.controls.bus.try_read() else {
            return;
        };
        self.old.copy_from(&self.chain);
        let cold = if !self.allow_headphone {
            self.chain.set(&headphone::Snapshot::default(), bands, c)
        } else if hp.correction.mode == HeadphoneMode::Off || hp.prepared.rate == self.rate {
            self.chain.set(&hp, bands, c)
        } else {
            // Prepared for another rate: never sweep on the audio thread, and never hold
            // back the equalizer or the compressor; keep the current headphone state.
            self.chain.set_eq_and_compressor(bands, c);
            false
        };
        self.seen = seen;
        self.warming = if cold { self.warm_frames() } else { 0 };
        self.fading = FADE_FRAMES;
    }

    /// Mono and the balance on the first `len` samples of `scratch` (the first two channels),
    /// gliding from where they were to `target` by `1 / FADE_FRAMES` a frame. Centred and
    /// not mono, the samples stay bit-identical.
    #[inline(never)]
    fn stereo_step(&mut self, len: usize, target: [f32; 3]) {
        if self.channels < 2 || (self.stereo == [1.0, 1.0, 0.0] && target == self.stereo) {
            return;
        }
        if self.stereo == target {
            let [lg, rg, mono] = target;
            let dry = 1.0 - mono;
            for frame in self.scratch[..len].chunks_exact_mut(self.channels) {
                let (l, r) = (frame[0], frame[1]);
                let mid = 0.5 * (l + r);
                frame[0] = (l * dry + mid * mono) * lg;
                frame[1] = (r * dry + mid * mono) * rg;
            }
            return;
        }
        let step = 1.0 / FADE_FRAMES as f32;
        let mut now = self.stereo;
        for frame in self.scratch[..len].chunks_exact_mut(self.channels) {
            for (n, t) in now.iter_mut().zip(target) {
                *n = if (t - *n).abs() <= step {
                    t
                } else {
                    *n + step.copysign(t - *n)
                };
            }
            let [lg, rg, mono] = now;
            let (l, r) = (frame[0], frame[1]);
            let mid = 0.5 * (l + r);
            frame[0] = (l * (1.0 - mono) + mid * mono) * lg;
            frame[1] = (r * (1.0 - mono) + mid * mono) * rg;
        }
        self.stereo = now;
    }

    /// Runs the first `len` samples of `scratch` through the chain, warming a cold-started
    /// headphone stage and crossfading from the old chain while a transition is in progress.
    /// Not generic over the device's format, so the exe holds it once.
    #[inline(never)]
    fn step(&mut self, len: usize, gain: f32) {
        let buf = &mut self.scratch[..len];
        if self.warming == 0 && self.fading == 0 {
            self.chain.process(buf, gain);
            return;
        }
        let old = &mut self.old_scratch[..len];
        old.copy_from_slice(buf);
        self.old.process(old, gain);
        self.chain.process(buf, gain);
        let total_frames = len / self.channels;
        let warm_frames = self.warming.min(total_frames);
        if warm_frames > 0 {
            let warm_samples = warm_frames * self.channels;
            buf[..warm_samples].copy_from_slice(&old[..warm_samples]);
            self.warming -= warm_frames;
        }
        let rem_frames = total_frames - warm_frames;
        if self.warming == 0 && self.fading > 0 && rem_frames > 0 {
            let done = FADE_FRAMES - self.fading;
            let frames = self.fading.min(rem_frames);
            let off = warm_frames * self.channels;
            for (i, (new, old)) in buf[off..]
                .chunks_exact_mut(self.channels)
                .zip(old[off..].chunks_exact(self.channels))
                .take(frames)
                .enumerate()
            {
                let w = (done + i + 1) as f32 / FADE_FRAMES as f32;
                for (n, o) in new.iter_mut().zip(old) {
                    *n = o + (*n - o) * w;
                }
            }
            self.fading -= frames;
        }
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        if let Some(id) = self.bus_id {
            self.controls.bus.unregister_output(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::perceptual_gain;
    use crate::voice::Controls;

    const RATE: u32 = 48_000;

    /// A mix that plays `samples`, then silence.
    fn from(mut samples: impl Iterator<Item = f32>) -> impl FnMut(&mut [f32]) {
        move |buf| {
            for s in buf {
                *s = samples.next().unwrap_or(0.0);
            }
        }
    }

    /// `frames` of a stereo signal: a 440 Hz sine left, a 3 kHz one right, at `amp`.
    fn signal(frames: usize, amp: f32) -> Vec<f32> {
        let w =
            |hz: f32, i: usize| (2.0 * std::f32::consts::PI * hz * i as f32 / RATE as f32).sin();
        (0..frames)
            .flat_map(|i| [amp * w(440.0, i), amp * w(3000.0, i)])
            .collect()
    }

    #[test]
    fn a_flat_equalizer_and_no_compressor_leave_the_samples_bit_identical() {
        let mut chain = Chain::new(2, RATE);
        chain.set(
            &headphone::Snapshot::default(),
            Some([0.0; 5]),
            Compressor::Off,
        );
        let input = signal(4800, 0.99);
        let mut buf = input.clone();
        chain.process(&mut buf, 1.0);
        assert!(
            buf.iter()
                .zip(&input)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        );
    }

    #[test]
    fn stereo_eq_matches_two_independent_channels_across_callbacks() {
        let equalizer = |channels| {
            let mut eq = eq::Equalizer::new(channels, RATE);
            eq.set(Some([6.0, -3.0, 2.0, 4.0, 5.0]));
            eq
        };
        let mut stereo = equalizer(2);
        let mut mono = [equalizer(1), equalizer(1)];
        for block in signal(500, 0.8).chunks_mut(2 * 129) {
            let reference = block.to_vec();
            stereo.process(block);
            for (ch, filter) in mono.iter_mut().enumerate() {
                let mut lane: Vec<_> = reference.iter().skip(ch).step_by(2).copied().collect();
                filter.process(&mut lane);
                for (i, sample) in lane.into_iter().enumerate() {
                    assert_eq!(block[i * 2 + ch], sample, "channel {ch}, frame {i}");
                }
            }
        }
    }

    #[test]
    fn a_long_silence_after_a_loud_burst_leaves_no_subnormal_in_the_filters() {
        let mut chain = Chain::new(2, RATE);
        let corr = HeadphoneCorrection::new(
            HeadphoneMode::On,
            -8.0,
            1.0,
            &[
                HeadphoneFilter::new(FilterKind::LowShelf, 105.0, 6.0, 0.71),
                HeadphoneFilter::new(FilterKind::Peak, 1000.0, -5.0, 2.5),
                HeadphoneFilter::new(FilterKind::HighShelf, 10_000.0, 4.0, 0.71),
            ],
        )
        .unwrap();
        chain.set(
            &headphone::Snapshot::from_correction(corr, RATE),
            Some([12.0, -12.0, 6.0, -6.0, 12.0]),
            Compressor::Strong,
        );
        let mut burst = signal(4800, 1.0);
        chain.process(&mut burst, 1.0);
        // A second of silence, in 10 ms callbacks.
        for _ in 0..100 {
            let mut quiet = vec![0f32; 960];
            chain.process(&mut quiet, 1.0);
        }
        let eq_state: Vec<f64> = chain.eq.state().collect();
        assert!(eq_state.iter().all(|&v| v == 0.0), "{eq_state:?}");
        let hp_state: Vec<f64> = chain.headphone.state().collect();
        assert!(hp_state.iter().all(|&v| v == 0.0), "{hp_state:?}");
    }

    #[test]
    fn the_volume_scales_the_mix_exactly_as_before() {
        // Before, each voice multiplied its samples by the gain, and the mixer summed them;
        // with one voice the output was `sample * perceptual_gain(slider)`.
        let controls = Arc::new(Controls::new());
        controls.bus.set_gain(perceptual_gain(0.6));
        let input = signal(3000, 0.8);
        let mut bus = Bus::new(controls, 2, RATE);
        let mut out = vec![0f32; input.len()];
        bus.fill(from(input.clone().into_iter()), &mut out);
        let want: Vec<f32> = input.iter().map(|s| s * perceptual_gain(0.6)).collect();
        assert_eq!(out, want);
    }

    #[test]
    fn mono_puts_both_channels_in_each_ear_and_balance_lowers_one_side() {
        let controls = Arc::new(Controls::new());
        controls.bus.set_stereo(true, 0.0);
        let input = signal(2000, 0.8);
        let mut bus = Bus::new(controls.clone(), 2, RATE);
        let mut out = vec![0f32; input.len()];
        bus.fill(from(input.clone().into_iter()), &mut out);
        for (o, i) in out.as_chunks::<2>().0.iter().zip(input.as_chunks::<2>().0) {
            let mid = 0.5 * (i[0] + i[1]);
            assert_eq!((o[0], o[1]), (mid, mid));
        }
        // Balance 0.5 right: the left at half, the right as it was; the change glides in.
        controls.bus.set_stereo(false, 0.5);
        let mut source = from(std::iter::repeat(0.4f32));
        bus.fill(&mut source, &mut out);
        let first = (out[0], out[1]);
        assert!(
            first.0 > 0.39 && first.1 > 0.39,
            "glides from mono, no jump: {first:?}"
        );
        let last = &out[out.len() - 2..];
        assert_eq!(last, [0.4 * 0.5, 0.4]);
        // Left only.
        controls.bus.set_stereo(false, -1.0);
        bus.fill(&mut source, &mut out);
        assert_eq!(&out[out.len() - 2..], [0.4, 0.0]);
    }

    #[test]
    fn a_centred_balance_without_mono_leaves_the_samples_bit_identical() {
        let controls = Arc::new(Controls::new());
        controls.bus.set_stereo(true, 0.3);
        controls.bus.set_stereo(false, f32::NAN);
        let input = signal(1500, 0.7);
        let mut bus = Bus::new(controls, 2, RATE);
        let mut out = vec![0f32; input.len()];
        bus.fill(from(input.clone().into_iter()), &mut out);
        assert_eq!(out, input);
    }

    #[test]
    fn a_change_reaches_the_bus_on_its_next_callback() {
        let controls = Arc::new(Controls::new());
        let mut bus = Bus::new(controls.clone(), 2, RATE);
        let mut source = from(std::iter::repeat(0.5f32));
        let mut out = vec![0f32; 960];
        bus.fill(&mut source, &mut out);
        assert!(out.iter().all(|&s| s == 0.5));
        controls.bus.set_equalizer(Some([0.0, 0.0, 0.0, 0.0, 6.0]));
        bus.fill(&mut source, &mut out);
        // The preamp turns the level down by the boost (−6 dB), which the 12 kHz shelf
        // doesn't give back at DC; by the callback's end the crossfade is done.
        let last = out[out.len() - 1];
        assert!((last - 0.5 * 0.501).abs() < 0.01, "{last}");
    }

    #[test]
    fn a_change_mid_song_doesnt_jump() {
        let controls = Arc::new(Controls::new());
        let mut bus = Bus::new(controls.clone(), 2, RATE);
        let mut source = from(signal(RATE as usize, 0.9).into_iter());
        // Callbacks of 484 frames: the changes land at frames 484 and 1452, where the 3 kHz
        // sine (16 frames a period) is at a peak.
        let n = 2 * 484;
        let mut out = vec![0f32; 4 * n];
        bus.fill(&mut source, &mut out[..n]);
        controls.bus.set_equalizer(Some([12.0, 0.0, 0.0, 0.0, 0.0]));
        bus.fill(&mut source, &mut out[n..2 * n]);
        controls.bus.set_compressor(Compressor::Strong);
        bus.fill(&mut source, &mut out[2 * n..3 * n]);
        controls.bus.set_equalizer(None);
        controls.bus.set_compressor(Compressor::Off);
        bus.fill(&mut source, &mut out[3 * n..]);
        // The 3 kHz sine on the right moves at most 0.9 × 2π × 3000 / 48000 ≈ 0.35 per
        // sample; a jump of the level (the −12 dB preamp, the makeup) would add to that.
        let right: Vec<f32> = out.iter().skip(1).step_by(2).copied().collect();
        let step = right
            .windows(2)
            .fold(0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(step < 0.4, "a step of {step}");
    }

    #[test]
    fn headphone_off_gives_bit_identical_samples_alone_and_with_eq() {
        let input = signal(4800, 0.99);
        // Plain pass-through when everything is off (0.99 stays above limiter ceiling).
        let controls = Arc::new(Controls::new());
        let mut bus = Bus::new(controls.clone(), 2, RATE);
        let mut out = vec![0f32; input.len()];
        bus.fill(from(input.clone().into_iter()), &mut out);
        assert!(
            out.iter()
                .zip(&input)
                .all(|(a, b)| a.to_bits() == b.to_bits()),
            "headphone off must be bit-identical"
        );

        // With 5-band EQ on, headphone Off must match a chain that never set headphone filters.
        let mut baseline = Chain::new(2, RATE);
        baseline.set(
            &headphone::Snapshot::default(),
            Some([6.0, -3.0, 2.0, 4.0, 5.0]),
            Compressor::Light,
        );
        let mut want = input.clone();
        baseline.process(&mut want, 0.8);

        let mut after_off = Chain::new(2, RATE);
        let corr = HeadphoneCorrection::new(
            HeadphoneMode::On,
            -6.0,
            1.0,
            &[HeadphoneFilter::new(FilterKind::LowShelf, 105.0, 5.0, 0.71)],
        )
        .unwrap();
        after_off.set(
            &headphone::Snapshot::from_correction(corr, RATE),
            None,
            Compressor::Off,
        );
        let mut warmup = input.clone();
        after_off.process(&mut warmup, 1.0);
        // Now turn headphone correction off and run with the same 5-band EQ + compressor.
        after_off.set(
            &headphone::Snapshot::from_correction(HeadphoneCorrection::off(), RATE),
            Some([6.0, -3.0, 2.0, 4.0, 5.0]),
            Compressor::Light,
        );
        let mut got = input.clone();
        after_off.process(&mut got, 0.8);
        assert!(
            got.iter()
                .zip(&want)
                .all(|(a, b)| a.to_bits() == b.to_bits()),
            "turning headphone off must leave 5-band EQ + compressor bit-identical"
        );
    }

    #[test]
    fn headphone_correction_engages_safety_limiter_and_precedes_five_band_eq() {
        // Sub-20 Hz boost (like OPRA's capsule3_pro) isn't clamped by the 20 Hz..20 kHz peak
        // check, so a loud sub-20 Hz sine proves the safety limiter is active with correction
        // alone (5-band EQ and compressor both off).
        let filters = [HeadphoneFilter::new(FilterKind::Peak, 12.0, 12.0, 2.0)];
        let corr = HeadphoneCorrection::new(HeadphoneMode::On, 0.0, 1.0, &filters).unwrap();
        let mut chain = Chain::new(2, RATE);
        chain.set(
            &headphone::Snapshot::from_correction(corr, RATE),
            None,
            Compressor::Off,
        );
        let mut buf: Vec<f32> = (0..RATE as usize)
            .flat_map(|i| {
                let s = 0.8 * (2.0 * std::f32::consts::PI * 12.0 * i as f32 / RATE as f32).sin();
                [s, s]
            })
            .collect();
        for block in buf.chunks_mut(960) {
            chain.process(block, 1.0);
        }
        let peak = buf.iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!(peak <= limiter::CEILING, "limiter did not cap peak {peak}");
        assert!(peak > 0.5 * limiter::CEILING, "limiter muted signal {peak}");

        // Combined with the listener's 5-band EQ: both stages apply in series.
        let hp_only = HeadphoneCorrection::new(
            HeadphoneMode::On,
            -6.0,
            1.0,
            &[HeadphoneFilter::new(FilterKind::Peak, 1000.0, 4.0, 1.0)],
        )
        .unwrap();
        let mut both = Chain::new(2, RATE);
        both.set(
            &headphone::Snapshot::from_correction(hp_only, RATE),
            Some([0.0, 0.0, 4.0, 0.0, 0.0]),
            Compressor::Off,
        );
        // 5-band EQ adds -4 dB auto-preamp + 4 dB at 1 kHz (0 dB net at 1 kHz);
        // headphone adds -6 dB preamp + 4 dB at 1 kHz (-2 dB net at 1 kHz).
        let frames = RATE as usize;
        let mut tone: Vec<f32> = (0..frames)
            .flat_map(|i| {
                let s = 0.25 * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / RATE as f32).sin();
                [s, s]
            })
            .collect();
        let inp_sq: f64 = tone[frames..]
            .iter()
            .step_by(2)
            .map(|&s| f64::from(s) * f64::from(s))
            .sum();
        for block in tone.chunks_mut(960) {
            both.process(block, 1.0);
        }
        let out_sq: f64 = tone[frames..]
            .iter()
            .step_by(2)
            .map(|&s| f64::from(s) * f64::from(s))
            .sum();
        let db = 10.0 * (out_sq / inp_sq).log10();
        assert!((db - (-2.0)).abs() < 0.15, "combined 1 kHz gain {db:.2} dB");
    }

    #[test]
    fn headphone_switching_strength_and_rate_changes_do_not_step() {
        let controls = Arc::new(Controls::new());
        let filters = [
            HeadphoneFilter::new(FilterKind::LowShelf, 105.0, 6.0, 0.71),
            HeadphoneFilter::new(FilterKind::Peak, 1000.0, -4.0, 1.5),
            HeadphoneFilter::new(FilterKind::HighShelf, 10_000.0, 3.0, 0.71),
        ];
        let make =
            |mode, strength| HeadphoneCorrection::new(mode, -7.0, strength, &filters).unwrap();

        let mut bus = Bus::new(controls.clone(), 2, RATE);
        let mut source = from(signal(RATE as usize, 0.9).into_iter());
        // 484-frame callbacks land switches at peaks of the 3 kHz sine on the right channel.
        let n = 2 * 484;
        let mut out = vec![0f32; 36 * n];
        bus.fill(&mut source, &mut out[..n]);
        controls
            .bus
            .set_headphone_correction(Some(make(HeadphoneMode::On, 1.0)));
        // Leave enough callbacks for the 120 ms cold warmup + 5 ms fade to finish.
        for chunk in out[n..16 * n].chunks_mut(n) {
            bus.fill(&mut source, chunk);
        }
        controls
            .bus
            .set_headphone_correction(Some(make(HeadphoneMode::On, 0.5)));
        bus.fill(&mut source, &mut out[16 * n..17 * n]);
        controls
            .bus
            .set_headphone_correction(Some(make(HeadphoneMode::On, 0.0)));
        bus.fill(&mut source, &mut out[17 * n..18 * n]);
        controls
            .bus
            .set_headphone_correction(Some(make(HeadphoneMode::On, 1.0)));
        // Coming back from 0.0 starts bands cold again, so let the warmup + fade finish.
        for chunk in out[18 * n..33 * n].chunks_mut(n) {
            bus.fill(&mut source, chunk);
        }
        controls
            .bus
            .set_headphone_correction(Some(make(HeadphoneMode::Compare, 1.0)));
        bus.fill(&mut source, &mut out[33 * n..34 * n]);
        controls
            .bus
            .set_headphone_correction(Some(make(HeadphoneMode::On, 1.0)));
        bus.fill(&mut source, &mut out[34 * n..35 * n]);
        controls.bus.set_headphone_correction(None);
        bus.fill(&mut source, &mut out[35 * n..]);

        let right: Vec<f32> = out.iter().skip(1).step_by(2).copied().collect();
        let step = right
            .windows(2)
            .fold(0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(step < 0.4, "a step of {step}");

        // Changing output sample rate (44.1 -> 48 -> 96 kHz) recomputes off the audio thread
        // with no NaNs and accurate response at every rate.
        drop(bus);
        controls
            .bus
            .set_headphone_correction(Some(make(HeadphoneMode::On, 1.0)));
        for rate in [44_100u32, 48_000, 96_000] {
            let mut rate_bus = Bus::new(controls.clone(), 2, rate);
            let (_, hp, _, _) = controls.bus.read_blocking();
            assert_eq!(hp.prepared.rate, rate);
            let frames = rate as usize;
            let sine: Vec<f32> = (0..frames)
                .flat_map(|i| {
                    let s =
                        0.25 * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / rate as f32).sin();
                    [s, s]
                })
                .collect();
            let mut buf = vec![0f32; sine.len()];
            rate_bus.fill(from(sine.iter().copied()), &mut buf);
            assert!(buf.iter().all(|s| s.is_finite()), "non-finite at {rate} Hz");
            let inp_sq: f64 = sine[frames..]
                .iter()
                .step_by(2)
                .map(|&s| f64::from(s) * f64::from(s))
                .sum();
            let out_sq: f64 = buf[frames..]
                .iter()
                .step_by(2)
                .map(|&s| f64::from(s) * f64::from(s))
                .sum();
            let db = 10.0 * (out_sq / inp_sq).log10();
            assert!((db - (-11.0)).abs() < 0.3, "rate {rate}: {db:.2} dB");
        }
        controls
            .bus
            .set_headphone_correction(Some(make(HeadphoneMode::On, 0.5)));
        let (_, hp, _, _) = controls.bus.read_blocking();
        assert_eq!(hp.prepared.rate, 96_000);
    }

    #[test]
    fn headphone_short_callbacks_finish_fade_without_stepping_and_reach_final_value() {
        let filters = [
            HeadphoneFilter::new(FilterKind::LowShelf, 105.0, 6.0, 0.71),
            HeadphoneFilter::new(FilterKind::Peak, 3000.0, -6.0, 1.2),
        ];
        let make = |strength| {
            HeadphoneCorrection::new(HeadphoneMode::On, -7.0, strength, &filters).unwrap()
        };
        let input = signal(RATE as usize, 0.9);
        let right_in: Vec<f32> = input.iter().skip(1).step_by(2).copied().collect();
        let base_step = right_in
            .windows(2)
            .fold(0f32, |m, w| m.max((w[1] - w[0]).abs()));

        for cb_frames in [64usize, 128] {
            let controls = Arc::new(Controls::new());
            controls.bus.set_headphone_correction(Some(make(0.1)));
            let mut bus = Bus::new(controls.clone(), 2, RATE);
            let mut src = from(input.iter().copied());
            let step_samples = cb_frames * 2;
            let total_cbs = 64;
            let mut out = vec![0f32; total_cbs * step_samples];

            // Change strength on every single short callback for 20 callbacks, ending on 0.75.
            for cb in 0..total_cbs {
                if cb < 19 {
                    let s = 0.1 + 0.045 * (cb + 1) as f32;
                    controls.bus.set_headphone_correction(Some(make(s)));
                } else if cb == 19 {
                    controls.bus.set_headphone_correction(Some(make(0.75)));
                }
                bus.fill(
                    &mut src,
                    &mut out[cb * step_samples..(cb + 1) * step_samples],
                );
            }

            let right: Vec<f32> = out.iter().skip(1).step_by(2).copied().collect();
            let max_step = right
                .windows(2)
                .fold(0f32, |m, w| m.max((w[1] - w[0]).abs()));
            assert!(
                max_step <= base_step + 0.05,
                "cb {cb_frames}: max step {max_step} exceeded baseline {base_step}"
            );

            // Final callbacks must match a settled chain at strength = 0.75.
            let mut want_chain = Chain::new(2, RATE);
            want_chain.set(
                &headphone::Snapshot::from_correction(make(0.75), RATE),
                None,
                Compressor::Off,
            );
            let mut want = input[..out.len()].to_vec();
            want_chain.process(&mut want, 1.0);
            let tail = out.len() - 4 * step_samples;
            let peak_diff = out[tail..]
                .iter()
                .zip(&want[tail..])
                .fold(0f32, |m, (a, b)| m.max((a - b).abs()));
            assert!(
                peak_diff < 1e-3,
                "cb {cb_frames}: final strength 0.75 not reached (peak diff {peak_diff})"
            );
        }
    }

    #[test]
    fn bass_switch_compare_to_on_and_off_to_on_stay_under_minus_50_db_error() {
        let filters = [
            HeadphoneFilter::new(FilterKind::LowShelf, 105.0, 5.5, 0.71),
            HeadphoneFilter::new(FilterKind::Peak, 45.0, 4.0, 2.5),
            HeadphoneFilter::new(FilterKind::Peak, 180.0, -2.0, 0.8),
            HeadphoneFilter::new(FilterKind::Peak, 3200.0, 2.0, 2.5),
            HeadphoneFilter::new(FilterKind::HighShelf, 10_000.0, 1.5, 0.71),
        ];
        let other_filters = [
            HeadphoneFilter::new(FilterKind::LowShelf, 85.0, 6.5, 1.4),
            HeadphoneFilter::new(FilterKind::Peak, 55.0, -5.0, 3.0),
            HeadphoneFilter::new(FilterKind::Peak, 140.0, 3.5, 1.2),
            HeadphoneFilter::new(FilterKind::Peak, 2800.0, -3.0, 2.0),
            HeadphoneFilter::new(FilterKind::HighShelf, 8000.0, 2.5, 0.71),
        ];
        let on = HeadphoneCorrection::new(HeadphoneMode::On, -9.5, 1.0, &filters).unwrap();
        let other = HeadphoneCorrection::new(HeadphoneMode::On, -9.0, 1.0, &other_filters).unwrap();
        let cmp = HeadphoneCorrection::new(HeadphoneMode::Compare, -9.5, 1.0, &filters).unwrap();
        let amp = 0.5f32;

        for rate in [44_100u32, 48_000, 96_000] {
            let frames = rate as usize;
            let tone: Vec<f32> = (0..2 * frames)
                .flat_map(|i| {
                    let s =
                        amp * (2.0 * std::f32::consts::PI * 50.0 * i as f32 / rate as f32).sin();
                    [s, s]
                })
                .collect();
            let cb = (rate as usize / 100) * 2;

            // Reference settled chains over the full 2 s tone.
            let run_settled = |corr: HeadphoneCorrection| {
                let c = Arc::new(Controls::new());
                c.bus.set_headphone_correction(Some(corr));
                let mut bus = Bus::new(c, 2, rate);
                let mut out = vec![0f32; tone.len()];
                let mut src = from(tone.iter().copied());
                for chunk in out.chunks_mut(cb) {
                    bus.fill(&mut src, chunk);
                }
                out
            };
            let settled_on = run_settled(on);
            let settled_other = run_settled(other);
            let settled_cmp = run_settled(cmp);

            // 1. Compare -> On: filters stay warm during Compare, so 5 ms crossfade matches
            //    the ideal crossfade of two settled chains well under -50 dB.
            let c_cmp = Arc::new(Controls::new());
            c_cmp.bus.set_headphone_correction(Some(cmp));
            let mut bus_cmp = Bus::new(c_cmp.clone(), 2, rate);
            let mut actual_cmp = vec![0f32; tone.len()];
            let mut src = from(tone.iter().copied());
            let switch_at = frames * 2;
            for chunk in actual_cmp[..switch_at].chunks_mut(cb) {
                bus_cmp.fill(&mut src, chunk);
            }
            c_cmp.bus.set_headphone_correction(Some(on));
            for chunk in actual_cmp[switch_at..].chunks_mut(cb) {
                bus_cmp.fill(&mut src, chunk);
            }
            let mut peak_cmp = 0.0f32;
            for f in 0..frames {
                let w = ((f + 1) as f32 / FADE_FRAMES as f32).min(1.0);
                let idx = switch_at + 2 * f;
                let ideal = settled_cmp[idx] + (settled_on[idx] - settled_cmp[idx]) * w;
                peak_cmp = peak_cmp.max((actual_cmp[idx] - ideal).abs());
            }
            let err_cmp_db = 20.0 * (peak_cmp / amp).max(1e-12).log10();
            assert!(
                err_cmp_db < -50.0,
                "rate {rate} Compare->On error {err_cmp_db:.2} dB >= -50 dB"
            );

            // 2. Off -> On: silent warmup settles the bass filters before the 5 ms crossfade.
            let c_off = Arc::new(Controls::new());
            let mut bus_off = Bus::new(c_off.clone(), 2, rate);
            let mut actual_off = vec![0f32; tone.len()];
            let mut src = from(tone.iter().copied());
            for chunk in actual_off[..switch_at].chunks_mut(cb) {
                bus_off.fill(&mut src, chunk);
            }
            c_off.bus.set_headphone_correction(Some(on));
            for chunk in actual_off[switch_at..].chunks_mut(cb) {
                bus_off.fill(&mut src, chunk);
            }
            let warm = (rate as usize * HEADPHONE_WARM_MS) / 1000;
            let mut peak_off = 0.0f32;
            for f in 0..frames {
                let w = if f < warm {
                    0.0
                } else {
                    ((f - warm + 1) as f32 / FADE_FRAMES as f32).min(1.0)
                };
                let idx = switch_at + 2 * f;
                let ideal = tone[idx] + (settled_on[idx] - tone[idx]) * w;
                peak_off = peak_off.max((actual_off[idx] - ideal).abs());
            }
            let err_off_db = 20.0 * (peak_off / amp).max(1e-12).log10();
            assert!(
                err_off_db < -50.0,
                "rate {rate} Off->On error {err_off_db:.2} dB >= -50 dB"
            );

            // 3. On (curve A) -> On (curve B): new model's cold bands warm up before fading.
            let c_ab = Arc::new(Controls::new());
            c_ab.bus.set_headphone_correction(Some(on));
            let mut bus_ab = Bus::new(c_ab.clone(), 2, rate);
            let mut actual_ab = vec![0f32; tone.len()];
            let mut src = from(tone.iter().copied());
            for chunk in actual_ab[..switch_at].chunks_mut(cb) {
                bus_ab.fill(&mut src, chunk);
            }
            c_ab.bus.set_headphone_correction(Some(other));
            for chunk in actual_ab[switch_at..].chunks_mut(cb) {
                bus_ab.fill(&mut src, chunk);
            }
            let mut peak_ab = 0.0f32;
            for f in 0..frames {
                let w = if f < warm {
                    0.0
                } else {
                    ((f - warm + 1) as f32 / FADE_FRAMES as f32).min(1.0)
                };
                let idx = switch_at + 2 * f;
                let ideal = settled_on[idx] + (settled_other[idx] - settled_on[idx]) * w;
                peak_ab = peak_ab.max((actual_ab[idx] - ideal).abs());
            }
            let err_ab_db = 20.0 * (peak_ab / amp).max(1e-12).log10();
            assert!(
                err_ab_db < -50.0,
                "rate {rate} On(A)->On(B) error {err_ab_db:.2} dB >= -50 dB"
            );
            println!(
                "bass switch @ {rate} Hz: Compare->On {err_cmp_db:.2} dB, Off->On {err_off_db:.2} dB, On(A)->On(B) {err_ab_db:.2} dB"
            );

            // 4. On -> Off: once the 5 ms fade finishes, Off is bit-identical and costs nothing.
            c_off.bus.set_headphone_correction(None);
            let mut fade_out = vec![0f32; FADE_FRAMES * 2];
            bus_off.fill(from(tone[..FADE_FRAMES * 2].iter().copied()), &mut fade_out);
            let tail_in = &tone[..cb];
            let mut tail_out = vec![0f32; cb];
            bus_off.fill(from(tail_in.iter().copied()), &mut tail_out);
            assert!(
                tail_out
                    .iter()
                    .zip(tail_in)
                    .all(|(a, b)| a.to_bits() == b.to_bits()),
                "rate {rate}: Off after fade must be bit-identical"
            );
        }
    }

    #[test]
    fn dropped_second_bus_at_another_rate_does_not_block_eq_or_strength() {
        let controls = Arc::new(Controls::new());
        let filters = [HeadphoneFilter::new(FilterKind::Peak, 1000.0, -4.0, 1.5)];
        let make = |strength| {
            HeadphoneCorrection::new(HeadphoneMode::On, -6.0, strength, &filters).unwrap()
        };
        controls.bus.set_headphone_correction(Some(make(1.0)));
        let mut bus_48 = Bus::new(controls.clone(), 2, 48_000);

        let frames = 48_000usize;
        let sine: Vec<f32> = (0..frames)
            .flat_map(|i| {
                let s = 0.25 * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 48_000.0).sin();
                [s, s]
            })
            .collect();
        let gain_db = |buf: &[f32]| {
            let sq = |s: &[f32]| {
                s[frames..]
                    .iter()
                    .step_by(2)
                    .map(|&v| f64::from(v) * f64::from(v))
                    .sum::<f64>()
            };
            10.0 * (sq(buf) / sq(&sine)).log10()
        };

        // Open a 96 kHz bus (e.g. a device switch attempt). While it is live, a rate mismatch
        // must still not hold back the five-band equalizer on the surviving 48 kHz bus.
        let bus_96 = Bus::new(controls.clone(), 2, 96_000);
        controls.bus.set_equalizer(Some([0.0, 0.0, 0.0, 0.0, 6.0]));
        let mut while_96 = vec![0f32; sine.len()];
        bus_48.fill(from(sine.iter().copied()), &mut while_96);
        // -6 dB preamp + -4 dB headphone peak + -6 dB EQ auto-preamp ≈ -16 dB at 1 kHz.
        let db_while = gain_db(&while_96);
        assert!(
            (db_while - (-16.0)).abs() < 0.3,
            "rate mismatch held back EQ: got {db_while:.2} dB"
        );

        // Now drop the 96 kHz bus (failed device open): 48 kHz rate is restored, and the first
        // bus takes both a new equalizer setting and a new headphone strength.
        drop(bus_96);
        controls.bus.set_equalizer(Some([0.0, 0.0, 4.0, 0.0, 0.0]));
        controls.bus.set_headphone_correction(Some(make(0.5)));
        let mut after_drop = vec![0f32; sine.len()];
        bus_48.fill(from(sine.iter().copied()), &mut after_drop);
        // Headphone at 0.5 strength: -3 dB preamp + -2 dB peak = -5 dB at 1 kHz;
        // 5-band EQ (+4 dB at 1 kHz with -4 dB auto-preamp) = 0 dB net at 1 kHz.
        let db_after = gain_db(&after_drop);
        assert!(
            (db_after - (-5.0)).abs() < 0.3,
            "48 kHz bus did not take EQ + strength after 96 kHz bus dropped: got {db_after:.2} dB"
        );
    }

    #[test]
    fn remote_bus_leaves_headphone_correction_out() {
        let controls = Arc::new(Controls::new());
        let corr = HeadphoneCorrection::new(
            HeadphoneMode::On,
            -8.0,
            1.0,
            &[HeadphoneFilter::new(FilterKind::LowShelf, 105.0, 6.0, 0.71)],
        )
        .unwrap();
        let _local = Bus::new(controls.clone(), 2, 44_100);
        controls.bus.set_headphone_correction(Some(corr));

        // Opening a 48 kHz remote speaker must ignore headphone correction and keep 44.1 kHz
        // prepared for the local output.
        let mut remote = Bus::new_remote(controls.clone(), 2, 48_000);
        assert_eq!(controls.bus.read_blocking().1.prepared.rate, 44_100);

        let input = signal(2000, 0.99);
        let mut out = vec![0f32; input.len()];
        remote.fill(from(input.iter().copied()), &mut out);
        assert!(
            out.iter()
                .zip(&input)
                .all(|(a, b)| a.to_bits() == b.to_bits()),
            "remote speaker must bypass headphone correction and stay bit-identical"
        );

        // Five-band EQ still reaches the remote speaker without headphone correction.
        controls.bus.set_equalizer(Some([6.0, 0.0, 0.0, 0.0, 0.0]));
        let mut eq_out = vec![0f32; input.len()];
        remote.fill(from(input.iter().copied()), &mut eq_out);
        let mut ref_bus = Bus::new_remote(Arc::new(Controls::new()), 2, 48_000);
        ref_bus
            .controls
            .bus
            .set_equalizer(Some([6.0, 0.0, 0.0, 0.0, 0.0]));
        let mut want = vec![0f32; input.len()];
        ref_bus.fill(from(input.iter().copied()), &mut want);
        assert!(
            eq_out
                .iter()
                .zip(&want)
                .all(|(a, b)| a.to_bits() == b.to_bits()),
            "remote speaker EQ must match without headphone correction"
        );
    }

    #[test]
    fn limiter_meter_reports_off_ready_and_reduction_only_while_watched() {
        let controls = Arc::new(Controls::new());
        let mut bus = Bus::new(controls.clone(), 2, RATE);
        assert_eq!(controls.bus.limiter_reading(), LimiterReading::Off);

        // Flat EQ leaves the limiter off; a non-zero band engages it immediately.
        controls.bus.set_equalizer(Some([0.0, 0.0, 0.0, 0.0, 0.0]));
        assert_eq!(controls.bus.limiter_reading(), LimiterReading::Off);
        controls.bus.set_equalizer(Some([0.0, 0.0, -0.5, 0.0, 0.0]));
        assert_eq!(controls.bus.limiter_reading(), LimiterReading::Ready);
        let mut quiet = vec![0f32; 960];
        bus.fill(from(signal(480, 0.2).into_iter()), &mut quiet);
        assert_eq!(controls.bus.limiter_reading(), LimiterReading::Ready);

        // Drive hard enough to limit while unwatched, then let the 50 ms release settle
        // while still unwatched: min_gain must NOT leak stale peaks once watch turns on.
        let loud = signal(480, 2.0);
        let mut out = vec![0f32; loud.len()];
        bus.fill(from(loud.iter().copied()), &mut out);
        assert_eq!(controls.bus.limiter_reading(), LimiterReading::Ready);
        for _ in 0..40 {
            bus.fill(from(signal(480, 0.2).into_iter()), &mut quiet);
        }

        // Turn watch on and run a quiet block: stale peak from before watch must be cleared.
        controls.bus.watch_limiter(true);
        bus.fill(from(signal(480, 0.2).into_iter()), &mut quiet);
        assert_eq!(controls.bus.limiter_reading(), LimiterReading::Ready);

        // Now drive peaks over ceiling while watched: reports negative dB reduction.
        bus.fill(from(loud.iter().copied()), &mut out);
        match controls.bus.limiter_reading() {
            LimiterReading::Reducing { reduction_db } => {
                assert!(
                    reduction_db < -3.0 && reduction_db > -10.0,
                    "unexpected reduction {reduction_db:.2} dB"
                );
            }
            other => panic!("expected LimiterReading::Reducing, got {other:?}"),
        }
        // Reading consumes the peak; turning watch off returns to Ready.
        controls.bus.watch_limiter(false);
        bus.fill(from(loud.iter().copied()), &mut out);
        assert_eq!(controls.bus.limiter_reading(), LimiterReading::Ready);
    }

    #[test]
    fn switching_local_outputs_applies_the_new_outputs_curve_from_sample_zero() {
        let controls = Arc::new(Controls::new());
        let dac_corr = HeadphoneCorrection::new(
            HeadphoneMode::On,
            -6.0,
            1.0,
            &[HeadphoneFilter::new(FilterKind::Peak, 1000.0, -6.0, 1.0)],
        )
        .unwrap();
        let mut profiles = HashMap::new();
        profiles.insert("dac".to_owned(), dac_corr);
        controls.bus.set_headphone_profiles(profiles);

        // Open DAC: plays DAC correction from sample 0 (non-zero DC/step verifies sample 0).
        let mut dac_bus = Bus::new_for_output(controls.clone(), 2, RATE, Some("dac"));
        controls
            .bus
            .commit_local_output(Some("dac".to_owned()), RATE, false);
        let input = vec![0.5f32; 960];
        let mut dac_out = vec![0f32; input.len()];
        dac_bus.fill(from(input.iter().copied()), &mut dac_out);
        assert!(
            dac_out[0] < 0.3,
            "DAC sample 0 should already be attenuated by -6 dB preamp, got {}",
            dac_out[0]
        );

        // Open Speakers (no saved profile): must play bit-identical unmodified audio from sample 0
        // (zero moment of DAC's correction).
        let mut spk_bus = Bus::new_for_output(controls.clone(), 2, RATE, Some("speakers"));
        // A live edit to the DAC while the new stream starts in silence.
        controls.bus.set_equalizer(None);
        spk_bus.fill(|buf| buf.fill(0.0), &mut vec![0.0f32; 14_000]);
        controls
            .bus
            .commit_local_output(Some("speakers".to_owned()), RATE, false);
        controls
            .bus
            .set_headphone_profile("dac".into(), Some(dac_corr));
        assert_eq!(
            controls.bus.active_headphone_correction(),
            HeadphoneCorrection::off()
        );
        let mut spk_out = vec![0f32; input.len()];
        spk_bus.fill(from(input.iter().copied()), &mut spk_out);
        assert!(
            spk_out
                .iter()
                .zip(&input)
                .all(|(a, b)| a.to_bits() == b.to_bits()),
            "new output with no profile played the previous output's headphone correction"
        );
    }
}
