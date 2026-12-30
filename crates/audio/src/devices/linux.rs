//! Linux's output list. With a sound server (PulseAudio, or PipeWire through pipewire-pulse:
//! nearly every desktop) it is the server's outputs, its sinks, by the names the desktop's
//! sound settings use, read over the server's socket by cpal's PulseAudio host (Rust, no
//! libpulse). Without one it is ALSA's hardware outputs, one per card and device, without
//! the plugins and virtual PCMs ALSA also lists.
//!
//! A chosen sink plays through ALSA as System default does (ALSA's `default` PCM, which the
//! server routes to its default sink): through the PulseAudio plugin's PCM with the sink as
//! its argument (`pulse:DEVICE=<sink>`, libasound2-plugins), else PipeWire's
//! (`pipewire:NODE=<node>`, pipewire-alsa), so it plays alongside other programs and the
//! glitch count stays ALSA's. cpal lists neither with arguments; the vendored copy opens
//! them (vendor/cpal/VENDORED.md). With neither plugin it plays through cpal's PulseAudio
//! host, whose playback latency worker sleeps while paused.

use std::sync::{Arc, Condvar, Mutex, Weak};
use std::task::Poll;
use std::time::Duration;

use super::OutputDevice;
use featherplay_core::sync::LockExt;

/// The server's sinks as `(name, description)`: shown by the description (the name when it
/// has none), kept by the name, which stays the same across restarts.
pub(super) fn server_outputs<I, S>(sinks: I) -> Vec<OutputDevice>
where
    I: IntoIterator<Item = (S, Option<S>)>,
    S: Into<String>,
{
    sinks
        .into_iter()
        .map(|(id, description)| {
            let id = id.into();
            let name = description
                .map(Into::into)
                .filter(|d: &String| !d.trim().is_empty())
                .unwrap_or_else(|| id.clone());
            OutputDevice { id, name }
        })
        .filter(|d| !d.id.is_empty())
        .collect()
}

/// ALSA's output PCMs as `(pcm id, name)`, the name being the first line of the PCM's
/// description: the hardware outputs, a PCM of one card (`CARD=` in its arguments), one per
/// name. Of the PCMs that share a name the one that suits a player best stays, in
/// `HARDWARE`'s order; the list keeps the order of each name's first PCM.
pub(super) fn alsa_outputs<I, S>(pcms: I) -> Vec<OutputDevice>
where
    I: IntoIterator<Item = (S, S)>,
    S: AsRef<str>,
{
    let mut out: Vec<(usize, OutputDevice)> = Vec::new();
    for (id, name) in pcms {
        let (id, name) = (id.as_ref(), name.as_ref().trim());
        let Some(rank) = hardware_rank(id) else {
            continue;
        };
        let name = if name.is_empty() { id } else { name };
        match out.iter_mut().find(|(_, d)| d.name == name) {
            Some((kept, d)) if rank < *kept => {
                *kept = rank;
                d.id = id.to_owned();
            }
            Some(_) => {}
            None => out.push((
                rank,
                OutputDevice {
                    id: id.to_owned(),
                    name: name.to_owned(),
                },
            )),
        }
    }
    out.into_iter().map(|(_, d)| d).collect()
}

/// The PCM kinds that are one card's output, best first: the card's default (`sysdefault`,
/// which mixes with other programs where the card's config sets that up), its front or
/// HDMI or S/PDIF output, then the device itself with ALSA's conversions, and without.
const HARDWARE: [&str; 6] = ["sysdefault", "front", "hdmi", "iec958", "plughw", "hw"];

/// Where `pcm` ("hdmi:CARD=NVidia,DEV=0") stands in `HARDWARE`, or `None` for a PCM that
/// isn't one card's output: a plugin ("pulse", "upmix"), a mixer's half ("dmix", "dsnoop"),
/// a surround layout, a PCM without a card.
fn hardware_rank(pcm: &str) -> Option<usize> {
    let (kind, args) = pcm.split_once(':')?;
    let card = args.split(',').any(|a| {
        a.trim()
            .strip_prefix("CARD=")
            .is_some_and(|c| !c.is_empty())
    });
    if !card {
        return None;
    }
    HARDWARE.iter().position(|k| *k == kind)
}

/// The ALSA PCMs that play on the sink `sink`, best first: through the PulseAudio plugin,
/// then PipeWire's, each when ALSA lists the plugin (`plugins`, ALSA's PCM ids). None for a
/// name ALSA's argument syntax can't quote.
pub(super) fn sink_pcms<'a>(sink: &str, plugins: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    if sink.is_empty() || sink.contains(['"', '\\', '\n']) {
        return Vec::new();
    }
    let plugins: Vec<&str> = plugins.into_iter().collect();
    [("pulse", "DEVICE"), ("pipewire", "NODE")]
        .into_iter()
        .filter(|(pcm, _)| plugins.contains(pcm))
        .map(|(pcm, arg)| format!("{pcm}:{arg}=\"{sink}\""))
        .collect()
}

#[cfg(target_os = "linux")]
pub(crate) use os::StreamError;
#[cfg(target_os = "linux")]
pub(super) use os::{
    default_device_with_info, default_sink_identity, find_devices_with_info, output_devices,
    stream_errors,
};

/// A menu refresh and the audio thread can ask for sinks at the same time. A stalled
/// server mustn't leave another thread queued on the server lock after each timeout.
/// The weak slot keeps neither a finished list nor a disconnected device alive.
struct Scan<T> {
    result: Mutex<Poll<Option<Arc<[T]>>>>,
    done: Condvar,
}

impl<T: Send + Sync + 'static> Scan<T> {
    fn start(
        slot: &Mutex<Weak<Self>>,
        list: impl FnOnce() -> Option<Vec<T>> + Send + 'static,
    ) -> Option<Arc<Self>> {
        let mut slot = slot.lock_or_recover();
        if let Some(scan) = slot.upgrade()
            && scan.result.lock_or_recover().is_pending()
        {
            return Some(scan);
        }
        let scan = Arc::new(Self {
            result: Mutex::new(Poll::Pending),
            done: Condvar::new(),
        });
        let worker = scan.clone();
        std::thread::Builder::new()
            .name("featherplay-sinks".into())
            .spawn(move || {
                let result = list().map(Arc::from);
                *worker.result.lock_or_recover() = Poll::Ready(result);
                worker.done.notify_all();
            })
            .ok()?;
        *slot = Arc::downgrade(&scan);
        Some(scan)
    }

    fn wait(&self, timeout: Duration) -> Option<Arc<[T]>> {
        let (result, _) = self
            .done
            .wait_timeout_while(self.result.lock_or_recover(), timeout, |r| r.is_pending())
            .unwrap_or_else(|e| e.into_inner());
        match &*result {
            Poll::Ready(list) => list.clone(),
            Poll::Pending => None,
        }
    }
}

#[cfg(target_os = "linux")]
mod os {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, Weak};
    use std::time::Duration;

    use featherplay_core::sync::LockExt;
    use rodio::cpal::traits::{DeviceTrait, HostTrait};
    use rodio::cpal::{self, Device, DeviceId, Host, HostId};

    use super::super::OutputDevice;
    use super::{Scan, alsa_outputs, server_outputs, sink_pcms};

    pub(crate) enum StreamError {
        Starting(Arc<AtomicBool>, cpal::Error),
        Failed(cpal::Error),
    }

    /// ALSA's PulseAudio plugin can return EIO from snd_pcm_avail_delay before the
    /// server's first timing reply. cpal's ALSA worker polls again on a backend error.
    /// Tell the engine once, then back off between polls until the first buffer.
    pub fn stream_errors(
        alsa: bool,
        mut report: impl FnMut(StreamError),
    ) -> (Arc<AtomicBool>, impl FnMut(cpal::Error)) {
        let started = Arc::new(AtomicBool::new(false));
        let first = started.clone();
        let mut reported = false;
        let on_error = move |e: cpal::Error| {
            if alsa && e.kind() == cpal::ErrorKind::BackendError && !first.load(Ordering::Relaxed) {
                if !reported {
                    reported = true;
                    report(StreamError::Starting(first.clone(), e));
                }
                std::thread::sleep(Duration::from_millis(1));
            } else {
                report(StreamError::Failed(e));
            }
        };
        (started, on_error)
    }

    /// The connection to the sound server, kept once made: the pulseaudio crate's reader
    /// thread, and the socket it holds, last while the server runs, so a connection made for
    /// each list would leave both behind. Made again when the server went away.
    static SERVER: Mutex<Option<Host>> = Mutex::new(None);

    /// How long the server has to list its sinks (cpal gives it as long to connect).
    const SERVER_TIMEOUT: Duration = Duration::from_secs(2);

    /// The sound server's sinks, or `None` without a server or a timely reply.
    fn sinks() -> Option<Arc<[Device]>> {
        static PENDING: Mutex<Weak<Scan<Device>>> = Mutex::new(Weak::new());
        Scan::start(&PENDING, || {
            let mut server = SERVER.lock_or_recover();
            for _ in 0..2 {
                if server.is_none() {
                    *server = cpal::host_from_id(HostId::PulseAudio).ok();
                }
                let Some(host) = server.as_ref() else { break };
                match host.output_devices() {
                    Ok(list) => return Some(list.collect()),
                    // Gone or restarted: connect again, once.
                    Err(_) => *server = None,
                }
            }
            None
        })?
        .wait(SERVER_TIMEOUT)
    }

    fn alsa() -> Option<Host> {
        cpal::host_from_id(HostId::Alsa).ok()
    }

    fn id(d: &Device) -> Option<String> {
        d.id().ok().map(|id| id.id().to_owned())
    }

    pub fn output_devices() -> Vec<OutputDevice> {
        if let Some(sinks) = sinks() {
            return server_outputs(sinks.iter().filter_map(|d| {
                let name = d.description().ok()?.name().to_owned();
                Some((id(d)?, Some(name)))
            }));
        }
        let Some(Ok(pcms)) = alsa().map(|h| h.output_devices()) else {
            return Vec::new();
        };
        alsa_outputs(pcms.filter_map(|d| {
            let name = d.description().ok()?.name().to_owned();
            Some((id(&d)?, name))
        }))
    }

    /// A candidate device together with its real output identity `(key, name)`.
    pub struct FoundDevice {
        pub device: Device,
        pub key: String,
        pub name: String,
    }

    /// The sound server's current default sink as `(sink_name, display_name)`, or `None`
    /// without a sound server or a timely reply. Used when ALSA's `default` PCM is open so
    /// per-output headphone choices follow the real sink instead of a shared `"default"` slot.
    pub fn default_sink_identity() -> Option<(String, String)> {
        static PENDING: Mutex<Weak<Scan<(String, String)>>> = Mutex::new(Weak::new());
        let list = Scan::start(&PENDING, || {
            let mut server = SERVER.lock_or_recover();
            for _ in 0..2 {
                if server.is_none() {
                    *server = cpal::host_from_id(HostId::PulseAudio).ok();
                }
                let Some(host) = server.as_ref() else { break };
                if let Some(d) = host.default_output_device()
                    && let Some(key) = id(&d)
                    && !key.is_empty()
                {
                    let name = d
                        .description()
                        .ok()
                        .map(|desc| desc.name().to_owned())
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| key.clone());
                    return Some(vec![(key, name)]);
                }
                *server = None;
            }
            None
        })?
        .wait(SERVER_TIMEOUT)?;
        list.first().cloned()
    }

    /// The devices that play on the output kept as `wanted`, to try in turn: for one of the
    /// server's sinks, ALSA's PCMs for it (`sink_pcms`), then the PulseAudio host's sink;
    /// otherwise ALSA's PCM of that id (a hardware output listed without a server).
    /// Every candidate carries the stable `(key, name)` of the logical output.
    pub fn find_devices_with_info(wanted: &str) -> Vec<FoundDevice> {
        let alsa = alsa();
        let listed: Vec<Device> = alsa
            .as_ref()
            .and_then(|h| h.output_devices().ok())
            .map(Iterator::collect)
            .unwrap_or_default();
        let sink =
            sinks().and_then(|s| s.iter().find(|d| id(d).as_deref() == Some(wanted)).cloned());
        let Some(sink) = sink else {
            return listed
                .into_iter()
                .filter(|d| id(d).as_deref() == Some(wanted))
                .map(|device| {
                    let name = device
                        .description()
                        .ok()
                        .map(|desc| desc.name().to_owned())
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| wanted.to_owned());
                    FoundDevice {
                        device,
                        key: wanted.to_owned(),
                        name,
                    }
                })
                .collect();
        };
        let sink_name = sink
            .description()
            .ok()
            .map(|desc| desc.name().to_owned())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| wanted.to_owned());
        let ids: Vec<String> = listed.iter().filter_map(id).collect();
        let mut out: Vec<FoundDevice> = sink_pcms(wanted, ids.iter().map(String::as_str))
            .into_iter()
            .filter_map(|pcm| {
                let device = alsa
                    .as_ref()?
                    .device_by_id(&DeviceId::new(HostId::Alsa, pcm))?;
                Some(FoundDevice {
                    device,
                    key: wanted.to_owned(),
                    name: sink_name.clone(),
                })
            })
            .collect();
        out.push(FoundDevice {
            device: sink,
            key: wanted.to_owned(),
            name: sink_name,
        });
        out
    }

    /// ALSA's `default` PCM, as before the server's outputs were listed: with a server, the
    /// server's default sink, followed as it changes. Resolves the underlying default sink's
    /// `(key, name)` when a sound server is running.
    pub fn default_device_with_info() -> Option<FoundDevice> {
        let device = alsa()?.default_output_device()?;
        let (key, name) = default_sink_identity().unwrap_or_else(|| {
            let name = device
                .description()
                .ok()
                .map(|desc| desc.name().to_owned())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "Default Audio Device".to_owned());
            // The ALSA default is an alias, not a physical endpoint.
            (String::new(), name)
        });
        Some(FoundDevice { device, key, name })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn only_alsa_backend_errors_before_the_first_buffer_share_one_retry() {
        use rodio::cpal::ErrorKind::{BackendError, DeviceNotAvailable};
        use std::sync::atomic::Ordering;

        let mut errors = Vec::new();
        let (started, mut report) = stream_errors(true, |e| errors.push(e));
        report(BackendError.into());
        report(BackendError.into());
        report(DeviceNotAvailable.into());
        started.store(true, Ordering::Relaxed);
        report(BackendError.into());
        drop(report);
        let [
            StreamError::Starting(first, _),
            StreamError::Failed(gone),
            StreamError::Failed(late),
        ] = errors.as_slice()
        else {
            panic!("expected one retry and two immediate errors");
        };
        assert!(first.load(Ordering::Relaxed));
        assert_eq!(gone.kind(), DeviceNotAvailable);
        assert_eq!(late.kind(), BackendError);
    }

    #[test]
    fn a_stalled_sink_scan_is_shared_and_the_next_refresh_can_recover() {
        let slot = Mutex::new(Weak::new());
        let (resume, wait) = std::sync::mpsc::channel();
        let first = Scan::start(&slot, move || {
            wait.recv().unwrap();
            Some(vec!["speaker"])
        })
        .unwrap();
        assert_eq!(first.wait(Duration::ZERO), None);
        drop(first);
        let again = Scan::start(&slot, || panic!("duplicate scan")).unwrap();
        let other = Scan::start(&slot, || panic!("duplicate scan")).unwrap();
        assert!(Arc::ptr_eq(&again, &other));
        resume.send(()).unwrap();
        let list = again.wait(Duration::from_secs(5)).unwrap();
        assert_eq!(&*list, &["speaker"]);
        assert!(Arc::ptr_eq(&list, &other.wait(Duration::ZERO).unwrap()));
        // A new scan must see a changed device even while earlier readers hold their list.
        let refreshed = Scan::start(&slot, || Some(vec!["headphones"])).unwrap();
        assert_eq!(
            &*refreshed.wait(Duration::from_secs(5)).unwrap(),
            &["headphones"]
        );
    }

    fn ids(list: &[OutputDevice]) -> Vec<(&str, &str)> {
        list.iter()
            .map(|d| (d.id.as_str(), d.name.as_str()))
            .collect()
    }

    /// cpal 0.18.2's ALSA list on a PipeWire desktop with an NVidia card's four HDMI outputs
    /// (Zorin OS 18.2, 2026-12-18), as far as its menu showed: the hints, then cpal's own
    /// `hw:`/`plughw:` for each device.
    const ZORIN: &[(&str, &str)] = &[
        (
            "null",
            "Discard all samples (playback) or generate zero samples (capture)",
        ),
        (
            "lavrate",
            "Rate Converter Plugin Using Libav/FFmpeg Library",
        ),
        (
            "samplerate",
            "Rate Converter Plugin Using Samplerate Library",
        ),
        ("speexrate", "Rate Converter Plugin Using Speex Resampler"),
        ("jack", "JACK Audio Connection Kit"),
        ("oss", "Open Sound System"),
        ("pipewire", "PipeWire Sound Server"),
        ("pulse", "PulseAudio Sound Server"),
        (
            "speex",
            "Plugin using Speex DSP (resample, agc, denoise, echo, dereverb)",
        ),
        ("upmix", "Plugin for channel upmix (4,6,8)"),
        (
            "vdownmix",
            "Plugin for channel downmix (stereo) with a simple spacialization",
        ),
        (
            "default",
            "Default ALSA Output (currently PipeWire Media Server)",
        ),
        ("hdmi:CARD=NVidia,DEV=0", "HDA NVidia, HDMI 0"),
        ("hdmi:CARD=NVidia,DEV=1", "HDA NVidia, HDMI 1"),
        ("hdmi:CARD=NVidia,DEV=2", "HDA NVidia, HDMI 2"),
        ("hdmi:CARD=NVidia,DEV=3", "HDA NVidia, HDMI 3"),
        ("hw:CARD=0,DEV=3", "HDA NVidia, HDMI 0"),
        ("plughw:CARD=0,DEV=3", "HDA NVidia, HDMI 0"),
        ("hw:CARD=0,DEV=7", "HDA NVidia, HDMI 1"),
        ("plughw:CARD=0,DEV=7", "HDA NVidia, HDMI 1"),
        ("hw:CARD=0,DEV=8", "HDA NVidia, HDMI 2"),
        ("plughw:CARD=0,DEV=8", "HDA NVidia, HDMI 2"),
        ("hw:CARD=0,DEV=9", "HDA NVidia, HDMI 3"),
        ("plughw:CARD=0,DEV=9", "HDA NVidia, HDMI 3"),
    ];

    #[test]
    fn alsa_lists_each_hardware_output_once_without_the_plugins() {
        assert_eq!(
            ids(&alsa_outputs(ZORIN.iter().copied())),
            [
                ("hdmi:CARD=NVidia,DEV=0", "HDA NVidia, HDMI 0"),
                ("hdmi:CARD=NVidia,DEV=1", "HDA NVidia, HDMI 1"),
                ("hdmi:CARD=NVidia,DEV=2", "HDA NVidia, HDMI 2"),
                ("hdmi:CARD=NVidia,DEV=3", "HDA NVidia, HDMI 3"),
            ]
        );
    }

    #[test]
    fn a_cards_default_pcm_wins_over_its_other_pcms_of_the_same_name() {
        let pcms = [
            ("hw:CARD=PCH,DEV=0", "HDA Intel PCH, ALC892 Analog"),
            ("plughw:CARD=PCH,DEV=0", "HDA Intel PCH, ALC892 Analog"),
            ("sysdefault:CARD=PCH", "HDA Intel PCH, ALC892 Analog"),
            ("front:CARD=PCH,DEV=0", "HDA Intel PCH, ALC892 Analog"),
            ("surround51:CARD=PCH,DEV=0", "HDA Intel PCH, ALC892 Analog"),
            ("hw:CARD=PCH,DEV=1", "HDA Intel PCH, ALC892 Digital"),
            ("iec958:CARD=PCH,DEV=0", "HDA Intel PCH, ALC892 Digital"),
            ("hw:CARD=Headset,DEV=0", "USB Headset, USB Audio"),
            ("plughw:CARD=Headset,DEV=0", "USB Headset, USB Audio"),
        ];
        assert_eq!(
            ids(&alsa_outputs(pcms)),
            [
                ("sysdefault:CARD=PCH", "HDA Intel PCH, ALC892 Analog"),
                ("iec958:CARD=PCH,DEV=0", "HDA Intel PCH, ALC892 Digital"),
                ("plughw:CARD=Headset,DEV=0", "USB Headset, USB Audio"),
            ]
        );
    }

    #[test]
    fn a_pcm_needs_a_named_card_and_a_hardware_kind() {
        for pcm in [
            "default",
            "pulse",
            "hw",
            "hw:",
            "hw:DEV=0",
            "hw:CARD=,DEV=0",
            "dmix:CARD=PCH,DEV=0",
            "dsnoop:CARD=PCH,DEV=0",
            "surround40:CARD=PCH,DEV=0",
            "usbstream:CARD=PCH",
        ] {
            assert_eq!(hardware_rank(pcm), None, "{pcm}");
        }
        assert_eq!(hardware_rank("hw:CARD=0,DEV=3"), Some(5));
        assert_eq!(hardware_rank("sysdefault:CARD=PCH"), Some(0));
    }

    #[test]
    fn a_pcm_without_a_description_shows_by_its_id() {
        assert_eq!(
            ids(&alsa_outputs([("hw:CARD=X,DEV=0", " ")])),
            [("hw:CARD=X,DEV=0", "hw:CARD=X,DEV=0")]
        );
    }

    #[test]
    fn a_sink_shows_by_its_description_and_is_kept_by_its_name() {
        let sinks = [
            (
                "alsa_output.pci-0000_00_1f.3.analog-stereo",
                Some("Built-in Audio Analog Stereo"),
            ),
            (
                "alsa_output.pci-0000_01_00.1.hdmi-stereo-extra1",
                Some("HDMI / DisplayPort 2 Output"),
            ),
            ("bluez_output.00_11_22_33_44_55.1", None),
            ("RDPSink", Some("")),
            ("", Some("Nameless")),
        ];
        assert_eq!(
            ids(&server_outputs(sinks)),
            [
                (
                    "alsa_output.pci-0000_00_1f.3.analog-stereo",
                    "Built-in Audio Analog Stereo"
                ),
                (
                    "alsa_output.pci-0000_01_00.1.hdmi-stereo-extra1",
                    "HDMI / DisplayPort 2 Output"
                ),
                (
                    "bluez_output.00_11_22_33_44_55.1",
                    "bluez_output.00_11_22_33_44_55.1"
                ),
                ("RDPSink", "RDPSink"),
            ]
        );
    }

    #[test]
    fn a_sink_plays_through_the_server_plugins_alsa_has() {
        let sink = "alsa_output.pci-0000_01_00.1.hdmi-stereo-extra1";
        assert_eq!(
            sink_pcms(sink, ["null", "pipewire", "pulse", "default"]),
            [
                format!("pulse:DEVICE=\"{sink}\""),
                format!("pipewire:NODE=\"{sink}\"")
            ]
        );
        assert_eq!(
            sink_pcms(sink, ["pipewire"]),
            [format!("pipewire:NODE=\"{sink}\"")]
        );
        assert!(sink_pcms(sink, ["default", "hw:CARD=0,DEV=3"]).is_empty());
        for odd in ["", "a\"b", "a\\b", "a\nb"] {
            assert!(sink_pcms(odd, ["pulse"]).is_empty(), "{odd:?}");
        }
    }

    mod properties {
        use std::collections::HashSet;

        use proptest::prelude::*;

        use super::super::*;

        fn pcm() -> impl Strategy<Value = (String, String)> {
            let kind = prop::sample::select(vec![
                "sysdefault",
                "front",
                "hdmi",
                "iec958",
                "plughw",
                "hw",
                "dmix",
                "surround51",
                "pulse",
                "",
            ]);
            let args = prop::sample::select(vec![
                "",
                "CARD=PCH",
                "CARD=PCH,DEV=0",
                "CARD=0,DEV=3",
                "DEV=1",
                "CARD=",
            ]);
            let name = prop::sample::select(vec!["A", "B", " C ", "", "A, HDMI 0"]);
            (kind, prop::bool::ANY, args, name).prop_map(|(k, colon, a, n)| {
                let id = if colon {
                    format!("{k}:{a}")
                } else {
                    k.to_owned()
                };
                (id, n.to_owned())
            })
        }

        proptest! {
            /// Every name shows once, by one of its hardware PCMs, the best of them.
            #[test]
            fn each_name_once_by_its_best_hardware_pcm(
                pcms in prop::collection::vec(pcm(), 0..40)
            ) {
                let out = alsa_outputs(pcms.iter().map(|(i, n)| (i.as_str(), n.as_str())));
                let names: HashSet<&str> = out.iter().map(|d| d.name.as_str()).collect();
                prop_assert_eq!(names.len(), out.len());
                for d in &out {
                    let rank = hardware_rank(&d.id);
                    prop_assert!(rank.is_some());
                    prop_assert!(pcms.iter().any(|(i, _)| *i == d.id));
                    let best = pcms
                        .iter()
                        .filter(|(i, n)| {
                            let n = n.trim();
                            (if n.is_empty() { i.as_str() } else { n }) == d.name
                        })
                        .filter_map(|(i, _)| hardware_rank(i))
                        .min();
                    prop_assert_eq!(rank, best);
                }
            }
        }
    }
}
