//! Controller state for "Tuned for your headphones" and the read-only Sound path view.
//!
//! Each local sound output keeps its own model, curve, strength and persistent on/off state
//! in `{config}/headphones.json`, keyed by the OS-stable endpoint identity (`ActiveOutput`).
//! `Original`/`Tuned` comparison (`SetCompare`) is session-only and never saved as off.
//!
//! The embedded catalogue is never inflated at startup when `{config}/headphones.json` has
//! no saved outputs; when it does, it is opened once to resolve the saved curves into
//! `AudioEngine`'s per-output map before the first output starts, then dropped immediately.

use std::collections::HashMap;
use std::sync::Arc;

use featherplay_audio::{
    ActiveOutput, AudioEngine, HeadphoneCorrection, HeadphoneMode, LimiterReading,
};
use featherplay_store::{
    Equalizer, HeadphoneProfiles, Loudness, Paths, SavedHeadphoneProfile, StreamingQuality,
};

use super::speakers::SpeakerOutput;
use super::{Controller, UiEvent};
use crate::headphones::{HeadphoneCatalogue, ResolvedCurve};

/// Changes that belong to one local output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeadphoneEdit {
    /// Chooses a headphone model (default curve when `curve_id` is `None`) or a specific
    /// curve on that model for the currently active local output.
    Choose {
        vendor: String,
        model: String,
        curve_id: Option<String>,
    },
    /// Forgets the saved model for the currently active local output and turns correction off.
    Forget,
    /// Sets correction strength (`0..=100` percent) for the currently active local output.
    SetStrength(u8),
    /// Persistent on/off toggle for the currently active local output.
    SetEnabled(bool),
    /// Session-only Original (`true`, loudness-matched flat) vs Tuned (`false`) comparison.
    /// Never saved to disk.
    SetCompare(bool),
}

/// Actions the Settings interface sends to manage headphone tuning and the Sound path view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeadphoneAction {
    /// The local output displayed when the edit was made.
    Edit { output: String, edit: HeadphoneEdit },
    /// Re-checks the system default local output (catches Linux sound-server default switches)
    /// and emits the current `UiEvent::Headphones`.
    RefreshOutput,
    /// Opens (`true`) or closes (`false`) live limiter reduction metering for the Sound path
    /// view. While `false`, reading the limiter costs nothing on the audio thread.
    WatchSoundPath(bool),
    /// Requests a fresh read-only `UiEvent::SoundPath` snapshot (including live limiter dB
    /// while watched).
    RequestSoundPath,
}

/// Why headphone correction is active, comparing or off on the current output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeadphoneStatus {
    /// Applying the saved curve at `strength > 0`.
    Active,
    /// Playing loudness-matched flat audio (`Original`) while keeping filters warm.
    Comparing,
    /// A model is chosen, but strength is `0%` so the original plays and compare rests.
    ZeroStrength,
    /// The saved model is persistently switched off for this output.
    Disabled,
    /// The saved curve (or model) is no longer present in the headphone list; correction is off.
    MissingCurve,
    /// The embedded headphone list could not be read; correction is off.
    CatalogueUnavailable,
}

/// Remembered selection and live state for the current sound output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadphoneSelection {
    pub vendor: String,
    pub model: String,
    pub author: String,
    pub details: String,
    pub curve_id: String,
    pub strength: u8,
    pub enabled: bool,
    pub comparing: bool,
    pub curve_count: usize,
    pub status: HeadphoneStatus,
}

impl HeadphoneSelection {
    /// Combined `"Vendor Model"` display label.
    pub fn display_name(&self) -> String {
        format!("{} {}", self.vendor, self.model)
    }
}

/// Current output and its headphone correction state, emitted via [`UiEvent::Headphones`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadphoneState {
    pub output: ActiveOutput,
    pub selection: Option<HeadphoneSelection>,
    /// This output needs a new slot and all the saved slots are in use.
    pub at_limit: bool,
    /// A later version saved the choices. This version cannot edit them.
    pub newer_file: bool,
}

/// Read-only view of all seven stages of the active sound path (Song, Headphones, Equalizer,
/// Loudness, Volume, Limiter, Device).
#[derive(Clone, Debug, PartialEq)]
pub struct SoundPath {
    pub song: Option<SoundPathSong>,
    pub headphones: SoundPathHeadphones,
    pub equalizer: Equalizer,
    pub equalizer_bands: Option<[i8; 5]>,
    pub loudness: SoundPathLoudness,
    pub volume_percent: u8,
    pub limiter: LimiterReading,
    pub device: SoundPathDevice,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundPathSong {
    pub title: String,
    pub sample_rate_hz: Option<u32>,
    pub format: Option<SoundPathFormat>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoundPathFormat {
    pub quality: StreamingQuality,
    pub itag: u32,
    pub kbps: u32,
}

impl SoundPathFormat {
    pub(super) fn new(requested: StreamingQuality, itag: u32, kbps: u32) -> Self {
        let quality = match itag {
            774 | 141 => StreamingQuality::Premium,
            140 if requested == StreamingQuality::Standard => StreamingQuality::Standard,
            _ => StreamingQuality::High,
        };
        Self {
            quality,
            itag,
            kbps,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SoundPathHeadphones {
    Active {
        display_name: String,
        strength: u8,
        effective_preamp_db: Option<f32>,
    },
    Comparing {
        display_name: String,
        strength: u8,
    },
    ZeroStrength {
        display_name: String,
    },
    Disabled,
    MissingCurve {
        display_name: String,
    },
    UnavailableOnNetworkSpeaker,
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SoundPathLoudness {
    pub match_volumes: bool,
    /// Attenuation in dB. Zero when no reduction is needed, absent when off or unknown.
    pub song_gain_db: Option<f32>,
    pub compressor: Loudness,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundPathDevice {
    Local {
        name: String,
        sample_rate_hz: u32,
        fallback: bool,
    },
    NetworkSpeaker {
        name: String,
    },
    None,
}

/// Cached resolution outcome for one saved output entry (only for outputs in `headphones.json`).
#[derive(Clone)]
enum ResolvedEntry {
    Found { curve: ResolvedCurve },
    MissingCurve,
    CatalogueUnavailable,
}

/// Controller-owned headphone state. Holds no inflated `HeadphoneCatalogue` at rest.
pub(super) struct Headphones {
    profiles: HeadphoneProfiles,
    /// Resolved curves for saved outputs only (typically 0..5 entries; ~1 KB total).
    resolved: HashMap<String, ResolvedEntry>,
    active_output: ActiveOutput,
    /// Session-only Original/Tuned comparison flag for the current local output.
    comparing: bool,
    /// Whether the UI currently has the Sound path popup open.
    watching_path: bool,
    #[cfg(target_os = "linux")]
    checked_default: std::time::Instant,
    /// Test-only catalogue override (e.g. a catalogue with a curve removed).
    #[cfg(feature = "test-support")]
    catalogue_override: Option<Arc<HeadphoneCatalogue>>,
}

impl Headphones {
    pub(super) fn load(paths: &Paths) -> Self {
        Self {
            profiles: HeadphoneProfiles::load(paths),
            resolved: HashMap::new(),
            active_output: ActiveOutput::None,
            comparing: false,
            watching_path: false,
            #[cfg(target_os = "linux")]
            checked_default: std::time::Instant::now(),
            #[cfg(feature = "test-support")]
            catalogue_override: None,
        }
    }

    #[cfg(feature = "test-support")]
    pub(super) fn with_catalogue_override(
        paths: &Paths,
        catalogue: Option<Arc<HeadphoneCatalogue>>,
    ) -> Self {
        let mut me = Self::load(paths);
        me.catalogue_override = catalogue;
        me
    }

    fn open_catalogue(&self) -> Option<Arc<HeadphoneCatalogue>> {
        #[cfg(feature = "test-support")]
        if let Some(cat) = &self.catalogue_override {
            return Some(cat.clone());
        }
        HeadphoneCatalogue::open_blocking()
    }

    /// Called before even an eager device open for direct playback.
    pub(super) fn prepare(&mut self, audio: &AudioEngine) {
        if self.profiles.is_empty() {
            return;
        }
        let cat = self.open_catalogue();
        for (key, saved) in &self.profiles.outputs {
            let entry = match &cat {
                None => ResolvedEntry::CatalogueUnavailable,
                Some(cat) => {
                    match cat.resolve_curve(&saved.vendor, &saved.model, &saved.curve_id) {
                        Some(curve) => ResolvedEntry::Found { curve },
                        None => ResolvedEntry::MissingCurve,
                    }
                }
            };
            self.resolved.insert(key.clone(), entry);
        }
        self.install_profiles(audio);
    }

    pub(super) fn install_profiles(&self, audio: &AudioEngine) {
        let profiles = self
            .profiles
            .outputs
            .keys()
            .filter_map(|key| Some((key.clone(), self.correction(key)?)))
            .collect();
        audio.set_headphone_profiles(profiles);
    }

    fn correction(&self, key: &str) -> Option<HeadphoneCorrection> {
        let saved = self.profiles.get(key)?;
        let ResolvedEntry::Found { curve } = self.resolved.get(key)? else {
            return None;
        };
        if !saved.enabled || saved.strength == 0 {
            return None;
        }
        let mode = if self.comparing && self.active_output.local_key() == Some(key) {
            HeadphoneMode::Compare
        } else {
            HeadphoneMode::On
        };
        curve.to_correction(saved.strength, mode).ok()
    }

    // ALSA may silently follow a different server sink. Reuse playback ticks, never idle wakeups.
    #[cfg(target_os = "linux")]
    pub(super) fn follow_default(&mut self, audio: &AudioEngine) {
        if !self.profiles.is_empty() && self.checked_default.elapsed().as_secs() >= 1 {
            self.checked_default = std::time::Instant::now();
            audio.refresh_output();
        }
    }

    fn state(&self, on_network_speaker: bool) -> HeadphoneState {
        if on_network_speaker || matches!(self.active_output, ActiveOutput::NetworkSpeaker) {
            return HeadphoneState {
                output: ActiveOutput::NetworkSpeaker,
                selection: None,
                at_limit: false,
                newer_file: self.profiles.newer_file(),
            };
        }
        let selection = self.active_output.local_key().and_then(|key| {
            let saved = self.profiles.get(key)?;
            let (curve_count, status) = match self.resolved.get(key) {
                Some(ResolvedEntry::Found { curve }) => {
                    let st = if !saved.enabled {
                        HeadphoneStatus::Disabled
                    } else if saved.strength == 0 {
                        HeadphoneStatus::ZeroStrength
                    } else if self.comparing {
                        HeadphoneStatus::Comparing
                    } else {
                        HeadphoneStatus::Active
                    };
                    (curve.curve_count, st)
                }
                Some(ResolvedEntry::CatalogueUnavailable) => {
                    (0, HeadphoneStatus::CatalogueUnavailable)
                }
                Some(ResolvedEntry::MissingCurve) | None => (0, HeadphoneStatus::MissingCurve),
            };
            Some(HeadphoneSelection {
                vendor: saved.vendor.clone(),
                model: saved.model.clone(),
                author: saved.author.clone(),
                details: saved.details.clone(),
                curve_id: saved.curve_id.clone(),
                strength: saved.strength,
                enabled: saved.enabled,
                comparing: status == HeadphoneStatus::Comparing,
                curve_count,
                status,
            })
        });
        HeadphoneState {
            output: self.active_output.clone(),
            at_limit: selection.is_none()
                && self.active_output.local_key().is_some()
                && self.profiles.outputs.len() >= featherplay_store::headphones::MAX_OUTPUTS,
            selection,
            newer_file: self.profiles.newer_file(),
        }
    }
}

impl Controller {
    /// Handles `AudioEvent::OutputChanged` from `AudioEngine`.
    pub(super) fn audio_output_changed(&mut self, output: ActiveOutput) {
        if self.headphones.active_output.local_key() != output.local_key() {
            self.headphones.comparing = false;
        }
        self.headphones.active_output = output;
        self.push_headphones();
    }

    /// Handles a speaker connect or disconnect so the interface state reflects network
    /// speaker availability immediately.
    pub(super) fn headphones_speaker_changed(&mut self) {
        if self.speakers.active() {
            self.headphones.comparing = false;
        }
        self.push_headphones();
    }

    /// Handles a [`HeadphoneAction`] from the interface.
    pub(super) fn headphone_action(&mut self, action: HeadphoneAction) {
        match action {
            HeadphoneAction::Edit { output, edit } => {
                if self.headphones.profiles.newer_file()
                    || self.speakers.active()
                    || self.headphones.active_output.local_key() != Some(&output)
                    || self.audio.active_output().local_key() != Some(&output)
                {
                    self.push_headphones();
                    return;
                }
                match edit {
                    HeadphoneEdit::Choose {
                        vendor,
                        model,
                        curve_id,
                    } => self.headphone_choose(output, vendor, model, curve_id),
                    HeadphoneEdit::Forget => self.headphone_forget(output),
                    HeadphoneEdit::SetStrength(strength) => {
                        self.headphone_strength(output, strength)
                    }
                    HeadphoneEdit::SetEnabled(enabled) => self.headphone_enabled(output, enabled),
                    HeadphoneEdit::SetCompare(compare) => self.headphone_compare(output, compare),
                }
            }
            HeadphoneAction::RefreshOutput => {
                self.audio.refresh_output();
                self.push_headphones();
            }
            HeadphoneAction::WatchSoundPath(on) => {
                self.headphones.watching_path = on;
                self.audio.watch_limiter(on);
                if on {
                    self.push_sound_path();
                }
            }
            HeadphoneAction::RequestSoundPath => {
                self.push_sound_path();
            }
        }
    }

    fn headphone_choose(
        &mut self,
        key: String,
        vendor: String,
        model: String,
        curve_id: Option<String>,
    ) {
        let Some(cat) = self.headphones.open_catalogue() else {
            self.push_headphones();
            return;
        };
        let resolved = match curve_id.as_deref() {
            Some(id) => cat.resolve_curve(&vendor, &model, id),
            None => cat.resolve_default(&vendor, &model),
        };
        drop(cat);
        let Some(curve) = resolved else {
            return;
        };

        // Keep strength when switching curves on the same model; reset to 100% on a new model.
        let strength = match self.headphones.profiles.get(&key) {
            Some(existing) if existing.vendor == curve.vendor && existing.model == curve.model => {
                existing.strength
            }
            _ => 100,
        };
        let saved = SavedHeadphoneProfile {
            vendor: curve.vendor.clone(),
            model: curve.model.clone(),
            author: curve.info.author.clone(),
            details: curve.info.details.clone(),
            curve_id: curve.info.curve_id.clone(),
            strength,
            enabled: true,
        };
        if !self.headphones.profiles.set(key.clone(), saved) {
            return;
        }
        self.headphones.comparing = false;
        self.headphones
            .resolved
            .insert(key.clone(), ResolvedEntry::Found { curve });
        self.apply_current_output(&key);
        self.save_headphones();
        self.push_headphones();
    }

    fn headphone_forget(&mut self, key: String) {
        self.headphones.comparing = false;
        self.headphones.resolved.remove(&key);
        let removed = self.headphones.profiles.remove(&key);
        self.apply_current_output(&key);
        if removed {
            self.save_headphones();
        }
        self.push_headphones();
    }

    fn headphone_strength(&mut self, key: String, strength: u8) {
        let strength = strength.min(100);
        let Some(saved) = self.headphones.profiles.outputs.get_mut(&key) else {
            return;
        };
        if saved.strength == strength {
            return;
        }
        saved.strength = strength;
        if strength == 0 {
            self.headphones.comparing = false;
        }
        self.apply_current_output(&key);
        self.save_headphones();
        self.push_headphones();
    }

    fn headphone_enabled(&mut self, key: String, enabled: bool) {
        let Some(saved) = self.headphones.profiles.outputs.get_mut(&key) else {
            return;
        };
        if saved.enabled == enabled {
            return;
        }
        saved.enabled = enabled;
        if !enabled {
            self.headphones.comparing = false;
        }
        self.apply_current_output(&key);
        self.save_headphones();
        self.push_headphones();
    }

    fn headphone_compare(&mut self, key: String, compare: bool) {
        let Some(saved) = self.headphones.profiles.get(&key) else {
            return;
        };
        let can_compare = saved.enabled
            && saved.strength > 0
            && matches!(
                self.headphones.resolved.get(&key),
                Some(ResolvedEntry::Found { .. })
            );
        let next = compare && can_compare;
        if self.headphones.comparing == next {
            return;
        }
        self.headphones.comparing = next;
        self.apply_current_output(&key);
        self.push_headphones();
    }

    fn apply_current_output(&self, key: &str) {
        let correction = self.headphones.correction(key);
        self.audio.set_headphone_profile(key.to_owned(), correction);
        if let Some(preview) = self.aside_audio() {
            preview.set_headphone_profile(key.to_owned(), correction);
        }
    }

    fn save_headphones(&self) {
        self.headphone_file
            .save_later(self.headphones.profiles.clone());
    }

    pub(super) fn push_headphones(&self) {
        let state = self.headphones.state(self.speakers.active());
        (self.ui.events)(UiEvent::Headphones(Box::new(state)));
        if self.headphones.watching_path {
            self.push_sound_path();
        }
    }

    /// Builds a read-only snapshot of the current seven-stage sound path.
    pub fn sound_path(&self) -> SoundPath {
        let on_speaker = self.speakers.active();
        let current = self.player.queue().current();
        let loaded = current
            .filter(|t| !t.is_live())
            .and_then(|t| self.streams.loaded_for(&self.player.play_id(t)));
        let song = current.map(|t| SoundPathSong {
            title: t.title.clone(),
            format: loaded.and(self.streams.loaded_format),
            sample_rate_hz: if t.is_live() {
                self.audio.track_sample_rate(None)
            } else {
                loaded.and_then(|src| self.audio.track_sample_rate(Some(&src.url)))
            },
        });
        let hp_state = self.headphones.state(on_speaker);
        let headphones = if on_speaker || matches!(hp_state.output, ActiveOutput::NetworkSpeaker) {
            SoundPathHeadphones::UnavailableOnNetworkSpeaker
        } else {
            match hp_state.selection {
                None => SoundPathHeadphones::None,
                Some(sel) => match sel.status {
                    HeadphoneStatus::Active => SoundPathHeadphones::Active {
                        display_name: sel.display_name(),
                        strength: sel.strength,
                        effective_preamp_db: self.audio.headphone_effective_preamp_db(),
                    },
                    HeadphoneStatus::Comparing => SoundPathHeadphones::Comparing {
                        display_name: sel.display_name(),
                        strength: sel.strength,
                    },
                    HeadphoneStatus::ZeroStrength => SoundPathHeadphones::ZeroStrength {
                        display_name: sel.display_name(),
                    },
                    HeadphoneStatus::Disabled => SoundPathHeadphones::Disabled,
                    HeadphoneStatus::MissingCurve | HeadphoneStatus::CatalogueUnavailable => {
                        SoundPathHeadphones::MissingCurve {
                            display_name: sel.display_name(),
                        }
                    }
                },
            }
        };
        let equalizer = self.settings.equalizer;
        let equalizer_bands = equalizer.bands(self.settings.equalizer_bands);
        let match_volumes = self.settings.match_volumes && current.is_some_and(|t| !t.is_live());
        let song_gain_db = loaded
            .and_then(|src| src.loudness_db)
            .filter(|db| match_volumes && db.is_finite())
            .map(|db| (-db).min(0.0));
        let loudness = SoundPathLoudness {
            match_volumes,
            song_gain_db,
            compressor: self.settings.loudness,
        };
        let slider = self
            .speakers
            .slider()
            .unwrap_or_else(|| self.engine_volume());
        let volume_percent = (slider.clamp(0.0, 1.0) * 100.0).round() as u8;
        let limiter = self.audio.limiter_reading();
        let device = match self.speakers.output() {
            SpeakerOutput::Connecting { name, .. } | SpeakerOutput::Playing { name, .. } => {
                SoundPathDevice::NetworkSpeaker { name: name.clone() }
            }
            SpeakerOutput::ThisPc | SpeakerOutput::Lost { .. } => {
                match &self.headphones.active_output {
                    ActiveOutput::Local {
                        name,
                        sample_rate,
                        fallback,
                        ..
                    } => SoundPathDevice::Local {
                        name: name.clone(),
                        sample_rate_hz: *sample_rate,
                        fallback: *fallback,
                    },
                    ActiveOutput::NetworkSpeaker => SoundPathDevice::NetworkSpeaker {
                        name: String::new(),
                    },
                    ActiveOutput::None => SoundPathDevice::None,
                }
            }
        };
        SoundPath {
            song,
            headphones,
            equalizer,
            equalizer_bands,
            loudness,
            volume_percent,
            limiter,
            device,
        }
    }

    pub(super) fn push_sound_path(&self) {
        (self.ui.events)(UiEvent::SoundPath(Box::new(self.sound_path())));
    }
}
