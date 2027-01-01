//! Output device lookup and opening.

use std::num::NonZero;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[cfg(not(target_os = "linux"))]
use rodio::cpal::traits::HostTrait;
use rodio::cpal::traits::{DeviceTrait, StreamTrait};
use rodio::cpal::{self, BufferSize, Device, SampleFormat, SizedSample, StreamConfig};
use rodio::stream::supported_output_configs;

use crate::dsp::Bus;
use crate::glitches::{CallbackClock, Glitches};
use crate::mix::{Mixer, MixerSource, mixer};
use crate::voice::Controls;

#[cfg(any(target_os = "linux", test))]
mod linux;

#[cfg(target_os = "linux")]
pub(crate) use linux::StreamError;
#[cfg(not(target_os = "linux"))]
pub(crate) type StreamError = cpal::Error;

/// An output device as the lists show it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputDevice {
    /// What `AudioEngine::new` and `set_device` take and the settings keep: the device's
    /// name on Windows and macOS, on Linux the sound server's name for the output (or,
    /// without a server, ALSA's PCM), which stays the same across restarts.
    pub id: String,
    /// What the lists show.
    pub name: String,
}

/// What output the audio engine is actually playing on right now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ActiveOutput {
    /// A local sound output on this computer.
    Local {
        /// Stable OS-level identity, empty when the host cannot identify the endpoint: Windows WASAPI endpoint ID
        /// (`IMMDevice::GetId`), macOS CoreAudio `DeviceUID`, Linux PulseAudio/PipeWire sink
        /// name (even when playing through ALSA's `default` or `pulse:`/`pipewire:` PCM), or
        /// ALSA PCM ID for an explicitly selected hardware device.
        key: String,
        /// Human-readable display name of the actual output.
        name: String,
        /// Output stream sample rate in Hz.
        sample_rate: u32,
        /// True when Settings asked for a specific device that was unavailable and playback
        /// fell back to the system default.
        fallback: bool,
    },
    /// A speaker on the network (DLNA). Headphone correction is never applied here.
    NetworkSpeaker,
    /// No output device is currently open.
    #[default]
    None,
}

impl ActiveOutput {
    /// Stable key only when the host identified an open local output.
    pub fn local_key(&self) -> Option<&str> {
        match self {
            Self::Local { key, .. } => (!key.is_empty()).then_some(key),
            Self::NetworkSpeaker | Self::None => None,
        }
    }
}

/// Simulated local output devices for null-engine tests.
#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Debug)]
pub(crate) struct TestOutputs {
    pub default: (String, String),
    pub available: Vec<(String, String)>,
}

/// The output devices, besides the system default (`AudioEngine::new` with `None`).
pub fn output_devices() -> Vec<OutputDevice> {
    #[cfg(target_os = "linux")]
    return linux::output_devices();
    #[cfg(not(target_os = "linux"))]
    {
        let Ok(devices) = cpal::default_host().output_devices() else {
            return Vec::new();
        };
        devices
            .filter_map(|d| device_name(&d))
            .map(|name| OutputDevice {
                id: name.clone(),
                name,
            })
            .collect()
    }
}

/// Whether the output called `name` (`Output::device`) is still there. Never on Linux, where
/// an output's stream follows the sound server's default by itself, so one that failed says
/// nothing of a switch.
pub(crate) fn is_there(name: &str) -> bool {
    !cfg!(target_os = "linux") && output_devices().iter().any(|d| d.name == name)
}

fn device_name(d: &Device) -> Option<String> {
    d.description().ok().map(|desc| desc.name().to_owned())
}

/// Stable OS-level identity `(key, display_name)` of `d` on Windows (WASAPI `IMMDevice::GetId`)
/// and macOS (CoreAudio `DeviceUID`). A display name can be shared by two devices. Never use it as a key.
#[cfg(not(target_os = "linux"))]
fn device_identity(d: &Device) -> (String, String) {
    let name = device_name(d);
    let key = d.id().ok().map(|id| id.id().to_owned()).unwrap_or_default();
    let name = name.unwrap_or_else(|| key.clone());
    (key, name)
}

/// Queries the system's current default local output `(key, display_name)` without opening a
/// stream. Used on Linux where ALSA's `default` PCM follows default-sink switches silently.
pub(crate) fn current_default_identity() -> Option<(String, String)> {
    #[cfg(target_os = "linux")]
    return linux::default_sink_identity();
    #[cfg(not(target_os = "linux"))]
    {
        let d = cpal::default_host().default_output_device()?;
        let (key, name) = device_identity(&d);
        (!key.is_empty()).then_some((key, name))
    }
}

struct Candidate {
    device: Device,
    key: String,
    name: String,
}

/// The devices that play on the output `id` names (`OutputDevice::id`), to try in turn.
fn find_candidates(id: &str) -> Vec<Candidate> {
    #[cfg(target_os = "linux")]
    return linux::find_devices_with_info(id)
        .into_iter()
        .map(|f| Candidate {
            device: f.device,
            key: f.key,
            name: f.name,
        })
        .collect();
    #[cfg(not(target_os = "linux"))]
    cpal::default_host()
        .output_devices()
        .ok()
        .and_then(|mut all| {
            all.find(|d| {
                device_name(d).as_deref() == Some(id)
                    || d.id().ok().is_some_and(|did| did.id() == id)
            })
        })
        .map(|device| {
            let (key, name) = device_identity(&device);
            Candidate { device, key, name }
        })
        .into_iter()
        .collect()
}

fn default_candidate() -> Option<Candidate> {
    #[cfg(target_os = "linux")]
    return linux::default_device_with_info().map(|f| Candidate {
        device: f.device,
        key: f.key,
        name: f.name,
    });
    #[cfg(not(target_os = "linux"))]
    cpal::default_host().default_output_device().map(|device| {
        let (key, name) = device_identity(&device);
        Candidate { device, key, name }
    })
}

/// An open output device: a mixer (`mix`) feeding a cpal stream the engine starts and stops.
/// rodio's `MixerDeviceSink` keeps its stream private and always running, and a running
/// WASAPI stream wakes its thread every few milliseconds even when it only plays silence.
/// A new `Output` is stopped.
pub(crate) struct Output {
    mixer: Mixer,
    stream: Stream,
    playing: bool,
    /// Its device stream failed to start or stop (`set_playing`).
    dead: bool,
    /// When it last started or stopped (opened, for a new one).
    since: Instant,
    /// It has never started, so its device may be asleep.
    unused: bool,
    glitches: Arc<Glitches>,
    /// The device's name, for a device output that has one (not a speaker on the network).
    device: Option<String>,
    /// The resolved output identity and format for headphone correction and Sound path.
    active: ActiveOutput,
}

enum Stream {
    Device(cpal::Stream),
    /// A speaker on the network (`remote`): a thread that pulls the mix in real time.
    Remote(crate::remote::Pump),
    /// Tests: a thread that consumes the mix in real time, with no device.
    #[cfg(any(test, feature = "test-support"))]
    Null(null::Null),
}

impl Output {
    /// The device's name (`None` for a speaker on the network, a test's null sink or a device
    /// without one).
    pub fn device(&self) -> Option<&str> {
        self.device.as_deref()
    }

    /// Resolved identity of this open output.
    pub fn active_output(&self) -> &ActiveOutput {
        &self.active
    }

    /// Updates the resolved local `(key, name)` when the OS silently switches the underlying
    /// default sink (CoreAudio or a Linux sound server under ALSA's `default` PCM).
    pub fn update_local_identity(&mut self, new_key: String, new_name: String) -> bool {
        if let ActiveOutput::Local { key, name, .. } = &mut self.active
            && (*key != new_key || *name != new_name)
        {
            *key = new_key;
            *name = new_name.clone();
            self.device = Some(new_name);
            return true;
        }
        false
    }

    /// A null output that goes by `name`.
    #[cfg(test)]
    pub fn name_for_test(&mut self, name: Option<&str>) {
        self.device = name.map(str::to_owned);
    }

    pub fn mixer(&self) -> &Mixer {
        &self.mixer
    }

    /// How long it's been stopped, or `None` while it plays.
    pub fn stopped_for(&self) -> Option<Duration> {
        (!self.playing).then(|| self.since.elapsed())
    }

    pub fn unused(&self) -> bool {
        self.unused
    }

    /// Starts or stops the device callback. While stopped, the mixer and its sources don't
    /// advance, and the device keeps its buffer. Starting again is near-instant within a
    /// few seconds; once Windows has let the device go idle (8-15 s with nothing playing on
    /// it, 2026-11-10), the first callback comes ~80-90 ms after the start.
    /// A device stream that failed to start or stop is dead (cpal's stream thread is gone),
    /// and every later call fails too, so the caller opens a new one.
    pub fn set_playing(&mut self, on: bool) -> Result<(), String> {
        if self.dead {
            return Err("audio device: the stream stopped".into());
        }
        if on != self.playing {
            if on {
                self.glitches.restarted();
            }
            match &self.stream {
                Stream::Device(s) => {
                    if let Err(e) = if on { s.play() } else { s.pause() } {
                        self.dead = true;
                        return Err(format!("audio device: {e}"));
                    }
                }
                Stream::Remote(p) => p.set_playing(on),
                #[cfg(any(test, feature = "test-support"))]
                Stream::Null(n) => n.set_playing(on),
            }
            self.playing = on;
            self.unused = false;
            self.since = Instant::now();
        }
        Ok(())
    }
}

/// Why an output didn't open.
#[derive(Debug)]
pub(crate) enum OpenError {
    /// There is no output device at all: nothing is plugged in, or it's switched off.
    NoDevice,
    /// A device is there but didn't open.
    Failed(String),
}

impl From<String> for OpenError {
    fn from(e: String) -> Self {
        OpenError::Failed(e)
    }
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenError::NoDevice => f.write_str("no audio output device"),
            OpenError::Failed(e) => f.write_str(e),
        }
    }
}

/// Opens the device `id` names (`OutputDevice::id`), or the default device when `id` is
/// `None`, unknown, or fails to open.
/// `on_error` runs on the audio thread for cpal stream errors. The mix goes through
/// the master bus `controls` set (`dsp`); late callbacks are counted in its glitches.
pub(crate) fn open_output<E>(
    id: Option<&str>,
    on_error: E,
    controls: &Arc<Controls>,
) -> Result<Output, OpenError>
where
    E: FnMut(StreamError) + Send + Clone + 'static,
{
    for candidate in id.map(find_candidates).unwrap_or_default() {
        if let Ok(out) = open_device(&candidate, false, on_error.clone(), controls) {
            return Ok(out);
        }
    }
    let fallback = id.is_some();
    let candidate = default_candidate().ok_or(OpenError::NoDevice)?;
    Ok(open_device(&candidate, fallback, on_error, controls)?)
}

/// The device's default format with a ~50 ms buffer, else its other formats; as rodio's
/// `DeviceSinkBuilder::from_device(..).open_sink_or_fallback()` does.
fn open_device<E>(
    candidate: &Candidate,
    fallback: bool,
    on_error: E,
    controls: &Arc<Controls>,
) -> Result<Output, String>
where
    E: FnMut(StreamError) + Send + Clone + 'static,
{
    let default = candidate
        .device
        .default_output_config()
        .map_err(|e| format!("audio device: {e}"))?;
    let mut config = default.config();
    config.buffer_size = BufferSize::Fixed(power_of_two_near(config.sample_rate / 20));
    let first = match build(
        candidate,
        fallback,
        config,
        default.sample_format(),
        on_error.clone(),
        controls,
    ) {
        Ok(out) => return Ok(out),
        Err(e) => e,
    };
    let others = supported_output_configs(&candidate.device).map_err(|_| first.clone())?;
    for c in others {
        if let Ok(out) = build(
            candidate,
            fallback,
            c.config(),
            c.sample_format(),
            on_error.clone(),
            controls,
        ) {
            return Ok(out);
        }
    }
    Err(first)
}

fn build<E>(
    candidate: &Candidate,
    fallback: bool,
    config: StreamConfig,
    format: SampleFormat,
    on_error: E,
    controls: &Arc<Controls>,
) -> Result<Output, String>
where
    E: FnMut(StreamError) + Send + 'static,
{
    let (Some(channels), Some(rate)) = (
        NonZero::new(config.channels),
        NonZero::new(config.sample_rate),
    ) else {
        return Err("audio device: empty format".into());
    };
    let (mixer, source) = mixer(channels, rate);
    #[cfg(not(target_os = "linux"))]
    let clock = CallbackClock::new(buffer_duration(&config));
    // ALSA's buffer is two periods or more, and measured as it plays (`glitches::Alsa`).
    #[cfg(target_os = "linux")]
    let clock = CallbackClock::alsa(channels.get(), rate.get());
    let bus = Bus::new_for_output(
        controls.clone(),
        channels.get(),
        rate.get(),
        Some(&candidate.key),
    );
    let g = controls.glitches.clone();
    let buffer = config.buffer_size;
    if !matches!(
        format,
        SampleFormat::F32 | SampleFormat::I16 | SampleFormat::I32 | SampleFormat::U16
    ) {
        return Err(format!("audio device: unsupported sample format {format}"));
    }
    let stream = stream(
        &candidate.device,
        config,
        format,
        source,
        bus,
        on_error,
        clock,
        g,
    )
    .map_err(|e| format!("audio device: {e}"))?;
    // A stream in another format than a track's resamples it, so the log says which. Not the
    // device's name, which can be a person's.
    log::info!(
        "audio: output opened: {format}, {} Hz, {channels} channels, buffer {buffer:?}",
        rate.get()
    );
    let active = ActiveOutput::Local {
        key: candidate.key.clone(),
        name: candidate.name.clone(),
        sample_rate: rate.get(),
        fallback,
    };
    Ok(Output {
        mixer,
        stream: Stream::Device(stream),
        playing: false,
        dead: false,
        since: Instant::now(),
        unused: true,
        glitches: controls.glitches.clone(),
        device: device_name(&candidate.device),
        active,
    })
}

/// How long the device plays from one full buffer. A format without a fixed size (a
/// fallback) gets WASAPI's shared-mode default, about the same ~50 ms.
#[cfg(not(target_os = "linux"))]
fn buffer_duration(config: &StreamConfig) -> Duration {
    let frames = match config.buffer_size {
        BufferSize::Fixed(n) => n,
        BufferSize::Default => power_of_two_near(config.sample_rate / 20),
    };
    Duration::from_secs_f64(f64::from(frames) / f64::from(config.sample_rate.max(1)))
}

/// The device's stream in `format` (one of the four `build` accepts). Built through cpal's
/// untyped entry point with the format matched in the callback, so cpal's stream and its
/// thread are compiled once rather than once for each sample type; a callback matches it
/// again, once per buffer.
#[allow(clippy::too_many_arguments)]
fn stream<E>(
    device: &Device,
    config: StreamConfig,
    format: SampleFormat,
    mut source: MixerSource,
    mut bus: Bus,
    on_error: E,
    mut clock: CallbackClock,
    glitches: Arc<Glitches>,
) -> Result<cpal::Stream, cpal::Error>
where
    E: FnMut(StreamError) + Send + 'static,
{
    #[cfg(target_os = "linux")]
    let (started, on_error) = linux::stream_errors(
        matches!(device.as_inner(), cpal::platform::DeviceInner::Alsa(_)),
        on_error,
    );
    let mut task: Option<Option<featherplay_platform::thread::ProAudio>> = None;
    device.build_output_stream_raw(
        config,
        format,
        move |data: &mut cpal::Data, _| {
            // On the first callback: this is cpal's thread for the stream's whole life.
            if task.is_none() {
                #[cfg(target_os = "linux")]
                started.store(true, std::sync::atomic::Ordering::Relaxed);
                task = Some(featherplay_platform::thread::pro_audio());
            }
            clock.tick(&glitches, data.len());
            let mix = |block: &mut [f32]| source.fill(block);
            match format {
                SampleFormat::F32 => bus.fill(mix, samples::<f32>(data)),
                SampleFormat::I16 => bus.fill(mix, samples::<i16>(data)),
                SampleFormat::I32 => bus.fill(mix, samples::<i32>(data)),
                _ => bus.fill(mix, samples::<u16>(data)),
            }
        },
        on_error,
        None,
    )
}

/// A callback's buffer as samples of `T`, its format (as cpal's typed callback has it).
fn samples<T: SizedSample>(data: &mut cpal::Data) -> &mut [T] {
    data.as_slice_mut()
        .expect("host supplied incorrect sample type")
}

/// The power of two nearest `n`, as rodio rounds its default buffer size.
fn power_of_two_near(n: u32) -> u32 {
    let n = n.max(1);
    let next = n.next_power_of_two();
    let prev = (next >> 1).max(1);
    if n - prev <= next - n { prev } else { next }
}

/// Errors after which the stream is dead and must be reopened: all but an xrun, a denied
/// real-time promotion and an automatic reroute, which leave it playing. cpal 0.18's WASAPI
/// stream thread exits on any other error it reports (a failed `Start`/`Stop` or buffer
/// call: the Windows Audio service restarting, another app taking the device in exclusive
/// mode, a backend error), so a stream told of one of those plays nothing more.
pub(crate) fn is_device_lost(e: &cpal::Error) -> bool {
    !matches!(
        e.kind(),
        cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied | cpal::ErrorKind::DeviceChanged
    )
}

/// Whether `e`, a lost output's, may only say that the system's default is another one now
/// (WASAPI). An unplugged device's own error is `DeviceNotAvailable`.
pub(crate) fn may_be_switched(e: &cpal::Error) -> bool {
    e.kind() == cpal::ErrorKind::StreamInvalidated
}

/// The output for a speaker on the network: the mix through the master bus, stereo at
/// `remote::REMOTE_RATE`, for `out`'s listener (`remote`).
pub(crate) fn open_remote(out: &crate::remote::RemoteOut, controls: &Arc<Controls>) -> Output {
    use crate::remote::{REMOTE_CHANNELS, REMOTE_RATE};
    let (mixer, source) = mixer(
        NonZero::new(REMOTE_CHANNELS).unwrap(),
        NonZero::new(REMOTE_RATE).unwrap(),
    );
    let bus = Bus::new_remote(controls.clone(), REMOTE_CHANNELS, REMOTE_RATE);
    log::info!(
        "audio: output to a speaker on the network, {REMOTE_RATE} Hz, {REMOTE_CHANNELS} channels"
    );
    Output {
        mixer,
        stream: Stream::Remote(crate::remote::Pump::start(out.clone(), source, bus)),
        device: None,
        active: ActiveOutput::NetworkSpeaker,
        playing: false,
        dead: false,
        since: Instant::now(),
        unused: true,
        glitches: controls.glitches.clone(),
    }
}

/// A null output for tests: 44.1 kHz stereo through the master bus, consumed in real time
/// in ~10 ms steps while playing. Uses `controls.test_outputs` when configured to simulate
/// multiple local outputs and fallback on missing devices.
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn open_null(requested: Option<&str>, controls: &Arc<Controls>) -> Output {
    use featherplay_core::sync::LockExt;

    let (key, name, fallback) = match controls.test_outputs.lock_or_recover().as_ref() {
        Some(table) => match requested {
            Some(req) => match table.available.iter().find(|(k, n)| k == req || n == req) {
                Some((k, n)) => (k.clone(), n.clone(), false),
                None => (table.default.0.clone(), table.default.1.clone(), true),
            },
            None => (table.default.0.clone(), table.default.1.clone(), false),
        },
        None => ("test:default".to_owned(), "Test output".to_owned(), false),
    };
    let (mixer, source) = mixer(NonZero::new(2).unwrap(), NonZero::new(44_100).unwrap());
    // The buffer `open_device` asks for at 44.1 kHz (2048 frames, 46 ms).
    let buffer = Duration::from_secs_f64(f64::from(power_of_two_near(44_100 / 20)) / 44_100.0);
    let clock = CallbackClock::new(buffer);
    let bus = Bus::new_for_output(controls.clone(), 2, 44_100, Some(&key));
    Output {
        mixer,
        stream: Stream::Null(null::Null::start(
            source,
            bus,
            44_100,
            clock,
            controls.glitches.clone(),
            controls.capture.clone(),
        )),
        device: None,
        active: ActiveOutput::Local {
            key,
            name,
            sample_rate: 44_100,
            fallback,
        },
        playing: false,
        dead: false,
        since: Instant::now(),
        unused: true,
        glitches: controls.glitches.clone(),
    }
}

#[cfg(any(test, feature = "test-support"))]
mod null {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use crate::dsp::Bus;
    use crate::glitches::{CallbackClock, Glitches};
    use crate::mix::MixerSource;

    /// Stereo frames consumed per step at most; a longer gap takes several.
    const STEP_FRAMES: usize = 2048;

    pub struct Null {
        playing: Arc<AtomicBool>,
        stop: Arc<AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Null {
        /// Consumes stereo `source` through `bus` at `frames_per_s`. Paced by the clock,
        /// not by counting sleeps: on a loaded machine a 10 ms sleep can last ~100 ms, and
        /// fixed steps then played at a tenth of real time.
        /// Each step counts as a callback on `clock`, as a device's would.
        pub fn start(
            mut source: MixerSource,
            mut bus: Bus,
            frames_per_s: u32,
            mut clock: CallbackClock,
            glitches: Arc<Glitches>,
            capture: Arc<Mutex<Option<Vec<f32>>>>,
        ) -> Null {
            let playing = Arc::new(AtomicBool::new(false));
            let stop = Arc::new(AtomicBool::new(false));
            let (p, s) = (playing.clone(), stop.clone());
            let thread = std::thread::spawn(move || {
                // As a device's thread: see `stream`.
                let _task = featherplay_platform::thread::pro_audio();
                let mut out = vec![0f32; 2 * STEP_FRAMES];
                let mut last = Instant::now();
                // Frames due but not consumed yet (a fraction of one, between steps).
                let mut owed = 0.0;
                while !s.load(Ordering::Relaxed) {
                    let now = Instant::now();
                    if p.load(Ordering::Relaxed) {
                        // A fixed buffer's rule, which doesn't look at the period.
                        clock.tick(&glitches, 0);
                        owed += (now - last).as_secs_f64() * f64::from(frames_per_s);
                        while owed >= 1.0 {
                            let n = (owed as usize).min(STEP_FRAMES);
                            bus.fill(|block| source.fill(block), &mut out[..2 * n]);
                            if let Some(kept) = capture.lock().unwrap().as_mut() {
                                kept.extend_from_slice(&out[..2 * n]);
                            }
                            owed -= n as f64;
                        }
                    } else {
                        owed = 0.0;
                    }
                    last = now;
                    std::thread::sleep(Duration::from_millis(10));
                }
            });
            Null {
                playing,
                stop,
                thread: Some(thread),
            }
        }

        pub fn set_playing(&self, on: bool) {
            self.playing.store(on, Ordering::Relaxed);
        }
    }

    impl Drop for Null {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            // As cpal's stream does: once dropped, nothing reads the mix any more, so a
            // voice's source never has two readers.
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }
}
