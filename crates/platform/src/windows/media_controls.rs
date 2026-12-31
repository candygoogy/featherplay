//! System Media Transport Controls (the Win+A media card, its seek bar, and media keys) through
//! souvlaki, bound to the app window's HWND. The playback rate, which souvlaki leaves out,
//! is set on the same controls directly.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use souvlaki::{
    MediaControlEvent, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig, SeekDirection,
};
use windows::Media::SystemMediaTransportControls;
use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;

use super::identity::Com;
pub use crate::common::media_controls::*;
use crate::window::Handle;

/// While playing, SMTC extrapolates the position at the playback rate; only re-sync once the
/// real position drifts from that estimate by this much (seeks, skips, stalls, clock drift).
const POSITION_DRIFT: Duration = Duration::from_millis(500);

pub struct MediaControls {
    controls: souvlaki::MediaControls,
    /// What the card shows, so Play and Pause only toggle when they'd change something.
    playing: Arc<AtomicBool>,
    /// The metadata last sent; the thumbnail is only re-set when the track changes.
    shown: Option<MediaState>,
    /// Wall clock and track position when `set_playback` was last sent to SMTC.
    timeline_at: Option<(Instant, Duration)>,
    /// The window's controls that souvlaki drives, for settings it doesn't expose.
    smtc: Option<SystemMediaTransportControls>,
    can_previous: bool,
    can_next: bool,
    speed: f32,
    /// The shown song's length in milliseconds (0: not known), for `seek_to`.
    length_ms: Arc<AtomicU64>,
    // Tray-only startup has no taskbar buttons to initialize COM. Keep our
    // own guard until the WinRT references above have dropped.
    _com: Com,
}

/// The longest a position can be when the song's length isn't known: as the relay's
/// `MAX_LENGTH_MS`, a day.
const UNKNOWN_LENGTH_CAP: Duration = Duration::from_secs(24 * 3600);

/// A "set position" from the media card or another app, as a seek; `None` past the song's end
/// (`length_ms`, 0 when not known: past a day). Windows hands the position over as a signed
/// count, which souvlaki turns into a `Duration` unchecked, so a negative one comes as
/// ~584 years: clamped to the song's length it would start the next song.
fn seek_to(at: Duration, length_ms: u64) -> Option<MediaEvent> {
    let end = if length_ms == 0 {
        UNKNOWN_LENGTH_CAP
    } else {
        Duration::from_millis(length_ms)
    };
    (at <= end).then_some(MediaEvent::SeekTo(at))
}

impl MediaControls {
    /// Binds the media controls to `window`. Call on the window's thread. `on_event` is called
    /// on a WinRT thread-pool thread.
    pub fn attach(
        window: Handle,
        on_event: impl Fn(MediaEvent) + Send + 'static,
    ) -> Result<MediaControls, String> {
        let com = Com::init()?;
        let mut controls = souvlaki::MediaControls::new(PlatformConfig {
            display_name: "featherplay",
            dbus_name: "featherplay",
            hwnd: Some(window.hwnd().0),
        })
        .map_err(|e| format!("media controls: {e:?}"))?;
        let playing = Arc::new(AtomicBool::new(false));
        // souvlaki 0.9.3 leaves the seek handler registered on detach. Ignore
        // stale callbacks if the tray window outlives its media session.
        let state = Arc::downgrade(&playing);
        let length_ms = Arc::new(AtomicU64::new(0));
        let length = length_ms.clone();
        // Runs on a WinRT thread-pool thread.
        controls
            .attach(move |ev: MediaControlEvent| {
                let Some(state) = state.upgrade() else { return };
                let is_playing = state.load(Ordering::Relaxed);
                let event = match ev {
                    MediaControlEvent::Toggle => Some(MediaEvent::PlayPause),
                    MediaControlEvent::Play => (!is_playing).then_some(MediaEvent::PlayPause),
                    MediaControlEvent::Pause | MediaControlEvent::Stop => {
                        is_playing.then_some(MediaEvent::PlayPause)
                    }
                    MediaControlEvent::Next => Some(MediaEvent::Next),
                    MediaControlEvent::Previous => Some(MediaEvent::Previous),
                    MediaControlEvent::Raise => Some(MediaEvent::Show),
                    // The media card's seek bar (Win+A, the taskbar's media flyout).
                    MediaControlEvent::SetPosition(MediaPosition(at)) => {
                        seek_to(at, length.load(Ordering::Relaxed))
                    }
                    MediaControlEvent::SeekBy(SeekDirection::Forward, by) => {
                        Some(MediaEvent::SeekForward(by))
                    }
                    MediaControlEvent::SeekBy(SeekDirection::Backward, by) => {
                        Some(MediaEvent::SeekBack(by))
                    }
                    _ => None,
                };
                if let Some(event) = event {
                    on_event(event);
                }
            })
            .map_err(|e| format!("media controls attach: {e:?}"))?;
        Ok(MediaControls {
            controls,
            playing,
            length_ms,
            shown: None,
            timeline_at: None,
            smtc: window_controls(window),
            can_previous: true,
            can_next: true,
            speed: 1.0,
            _com: com,
        })
    }

    /// Queue edits can change the controls without changing the displayed track.
    pub fn set_skip_enabled(&mut self, previous: bool, next: bool) {
        let Some(smtc) = &self.smtc else { return };
        if previous != self.can_previous {
            match smtc.SetIsPreviousEnabled(previous) {
                Ok(()) => self.can_previous = previous,
                Err(e) => log::warn!("smtc: set Previous: {e:?}"),
            }
        }
        if next != self.can_next {
            match smtc.SetIsNextEnabled(next) {
                Ok(()) => self.can_next = next,
                Err(e) => log::warn!("smtc: set Next: {e:?}"),
            }
        }
    }

    /// Shows `np` on the media card.
    pub fn update(&mut self, np: MediaState) {
        let same_track = self.shown.as_ref().is_some_and(|s| {
            s.title == np.title
                && s.artist == np.artist
                && s.album == np.album
                && s.art_url == np.art_url
                && s.duration == np.duration
        });
        let length = np
            .duration
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        self.length_ms.store(length, Ordering::Relaxed);
        if !same_track {
            let res = self.controls.set_metadata(MediaMetadata {
                title: Some(&np.title),
                artist: Some(&np.artist),
                album: np.album.as_deref(),
                cover_url: np.art_url.as_deref(),
                duration: np.duration,
            });
            if let Err(e) = res {
                log::warn!("smtc: set_metadata: {e:?}");
            }
        }
        let now = Instant::now();
        if needs_playback_update(same_track, self.shown.as_ref(), self.timeline_at, &np, now) {
            let progress = Some(MediaPosition(np.position));
            let playback = if np.playing {
                MediaPlayback::Playing { progress }
            } else {
                MediaPlayback::Paused { progress }
            };
            if let Err(e) = self.controls.set_playback(playback) {
                log::warn!("smtc: set_playback: {e:?}");
            } else {
                self.timeline_at = Some((now, np.position));
            }
        }
        if np.speed != self.speed
            && let Some(smtc) = &self.smtc
        {
            match smtc.SetPlaybackRate(f64::from(np.speed)) {
                Ok(()) => self.speed = np.speed,
                Err(e) => log::warn!("smtc: set playback rate: {e:?}"),
            }
        }
        self.playing.store(np.playing, Ordering::Relaxed);
        self.shown = Some(np);
    }
}

/// Whether SMTC needs a WinRT `set_playback` call for `np`.
fn needs_playback_update(
    same_track: bool,
    prev: Option<&MediaState>,
    timeline_at: Option<(Instant, Duration)>,
    np: &MediaState,
    now: Instant,
) -> bool {
    if !same_track {
        return true;
    }
    let Some(prev) = prev else {
        return true;
    };
    if prev.playing != np.playing || prev.speed != np.speed {
        return true;
    }
    if !np.playing {
        return prev.position != np.position;
    }
    let Some((at, pos)) = timeline_at else {
        return true;
    };
    let elapsed = now.saturating_duration_since(at);
    let speed = if np.speed.is_finite() && np.speed >= 0.0 {
        f64::from(np.speed)
    } else {
        1.0
    };
    let expected = pos.saturating_add(Duration::from_secs_f64(elapsed.as_secs_f64() * speed));
    np.position.abs_diff(expected) >= POSITION_DRIFT
}

/// The media controls of `window`: the same object souvlaki was given.
fn window_controls(window: Handle) -> Option<SystemMediaTransportControls> {
    let interop = windows::core::factory::<
        SystemMediaTransportControls,
        ISystemMediaTransportControlsInterop,
    >()
    .ok()?;
    // SAFETY: `window` is the live window souvlaki just attached to, on its thread.
    unsafe { interop.GetForWindow(window.hwnd()) }.ok()
}

impl Drop for MediaControls {
    fn drop(&mut self) {
        let _ = self.controls.detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(playing: bool, position_ms: u64, speed: f32) -> MediaState {
        MediaState {
            title: "Song".into(),
            artist: "Artist".into(),
            album: None,
            art_url: None,
            duration: Some(Duration::from_secs(180)),
            playing,
            position: Duration::from_millis(position_ms),
            speed,
        }
    }

    /// A position past the song's end (a negative one wrapped to ~584 years) is dropped, never
    /// sent on to be clamped into a skip; within the song it's a seek.
    #[test]
    fn a_position_past_the_end_is_dropped() {
        let wrapped = Duration::from_nanos((-1_000_000i64 * 100) as u64);
        assert!(seek_to(wrapped, 180_000).is_none());
        assert!(seek_to(wrapped, 0).is_none());
        assert!(seek_to(Duration::from_secs(181), 180_000).is_none());
        assert!(matches!(
            seek_to(Duration::from_secs(180), 180_000),
            Some(MediaEvent::SeekTo(d)) if d == Duration::from_secs(180)
        ));
        assert!(matches!(
            seek_to(Duration::from_secs(90), 0),
            Some(MediaEvent::SeekTo(_))
        ));
    }

    #[test]
    fn skips_redundant_smtc_updates_while_preserving_transitions_and_seeks() {
        let t0 = Instant::now();
        let playing = state(true, 10_000, 1.0);
        // Track change or missing previous state always updates.
        assert!(needs_playback_update(
            false,
            Some(&playing),
            Some((t0, playing.position)),
            &playing,
            t0
        ));
        assert!(needs_playback_update(true, None, None, &playing, t0));

        // Normal 250ms playback tick advancing smoothly: skipped.
        let tick = state(true, 10_260, 1.0);
        assert!(!needs_playback_update(
            true,
            Some(&playing),
            Some((t0, playing.position)),
            &tick,
            t0 + Duration::from_millis(250),
        ));

        // Seek while playing: updates.
        let seeked = state(true, 45_000, 1.0);
        assert!(needs_playback_update(
            true,
            Some(&playing),
            Some((t0, playing.position)),
            &seeked,
            t0 + Duration::from_millis(250),
        ));

        // Play/pause toggle and speed change: update.
        let paused = state(false, 10_250, 1.0);
        assert!(needs_playback_update(
            true,
            Some(&playing),
            Some((t0, playing.position)),
            &paused,
            t0 + Duration::from_millis(250),
        ));
        let faster = state(true, 10_250, 1.5);
        assert!(needs_playback_update(
            true,
            Some(&playing),
            Some((t0, playing.position)),
            &faster,
            t0 + Duration::from_millis(250),
        ));

        // Paused at same position: skipped; seek while paused: updates.
        assert!(!needs_playback_update(
            true,
            Some(&paused),
            Some((t0, paused.position)),
            &paused,
            t0 + Duration::from_secs(5),
        ));
        let paused_seek = state(false, 20_000, 1.0);
        assert!(needs_playback_update(
            true,
            Some(&paused),
            Some((t0, paused.position)),
            &paused_seek,
            t0 + Duration::from_secs(5),
        ));

        // Speed 1.5x extrapolation stays within tolerance and catches drift.
        let at_15x = state(true, 10_000, 1.5);
        let smooth_15x = state(true, 11_500, 1.5);
        assert!(!needs_playback_update(
            true,
            Some(&at_15x),
            Some((t0, at_15x.position)),
            &smooth_15x,
            t0 + Duration::from_secs(1),
        ));
        let drifted_15x = state(true, 12_200, 1.5);
        assert!(needs_playback_update(
            true,
            Some(&at_15x),
            Some((t0, at_15x.position)),
            &drifted_15x,
            t0 + Duration::from_secs(1),
        ));
    }
}
