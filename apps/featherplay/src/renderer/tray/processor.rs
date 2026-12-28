//! A Windows processor window owns two large bitmaps. Keep both through
//! short absences. For a long one keep the window and replace only its painter.
use std::time::{Duration, Instant};

use rune_host::window::win32::handover::{GpuJob, SurfaceMode};
use rune_window::window::WindowId;

use super::{ActiveEventLoop, Host, Windows, primary, requested, wake_by};

#[derive(Default)]
pub(super) enum Bitmaps {
    #[default]
    Drawing,
    Waiting(WindowId, Instant),
    Confirming(WindowId),
    Released(WindowId),
}

impl Bitmaps {
    /// An Open can arrive before the restored size. If the bitmaps already
    /// went, keep the reminder to replace them until the window can draw.
    pub(super) fn cancel(&mut self) {
        if matches!(self, Self::Waiting(..) | Self::Confirming(_)) {
            *self = Self::Drawing;
        }
    }

    /// At the deadline let the event loop deliver any pending Shows and
    /// check the same native window again before taking its painter away.
    fn hold(&mut self, window: WindowId, after: Duration, now: Instant) -> Option<Instant> {
        match *self {
            Self::Waiting(id, due) if id == window => {
                if now < due {
                    return Some(due);
                }
                *self = Self::Confirming(id);
                Some(now)
            }
            Self::Confirming(id) if id == window => {
                *self = Self::Released(id);
                None
            }
            _ => {
                let due = now + after;
                *self = Self::Waiting(window, due);
                Some(due)
            }
        }
    }

    pub(super) fn wait(&mut self, events: &ActiveEventLoop, host: &mut Host, down: bool) {
        let Some(after) = host.release_gpu_minimized.filter(|_| unseen(host, down)) else {
            self.cancel();
            return;
        };
        let Some(w) = &mut host.win else { return };
        if let Some(at) = self.hold(w.window.id(), after, Instant::now()) {
            wake_by(events, at);
            return;
        }
        // Finish the last copy before dropping both bitmaps. Without a
        // device, Rune's default mode leaves the hidden window unpainted.
        w.native.mode.shutdown_cpu_presenter();
        w.native.mode = SurfaceMode::Gpu;
        w.presented = None;
        w.surface_ok = false;
    }

    pub(super) fn restore(&mut self, events: &ActiveEventLoop, windows: &mut Windows) {
        let Self::Released(id) = *self else { return };
        let Some(host) = primary(windows) else { return };
        if host.life.finished()
            || host.gpu.is_some()
            || host
                .win
                .as_ref()
                .is_none_or(|w| w.window.id() != id || !matches!(w.native.mode, SurfaceMode::Gpu))
        {
            *self = Self::Drawing;
        } else if host.life.shown()
            && !host.is_minimized_now()
            && !host.native_handle.is_concealed()
        {
            *self = Self::Drawing;
            host.in_turn(|host| restore_painter(events, host));
        }
    }
}

/// Leave a lost device to Loss, and a painter waiting for a device to Rune.
/// A temporarily zero-sized client need not be a minimised window.
fn unseen(host: &Host, down: bool) -> bool {
    if host.gpu.is_some() || (host.life.shown() && !down) || host.life.finished() {
        return false;
    }
    let Some(w) = &host.win else { return false };
    host.effective_cpu_first() == rune::CpuFirst::Only
        && w.first_frame.ready()
        && matches!(
            w.native.mode,
            SurfaceMode::Cpu {
                job: GpuJob::Waiting {
                    tries: 0,
                    retry_at: None
                },
                ..
            }
        )
        && !host.gpu_loss_failed()
        && !w.native.cloak.held()
        && (w.is_minimized_native() || w.window.is_visible() == Some(false))
        && !requested(host)
}

/// Rune builds a processor painter along with its first frame. Use the same
/// native window, keeping its frame, accessibility adapter and taskbar buttons.
/// The application already knows this window, so skip the creation callbacks.
fn restore_painter(events: &ActiveEventLoop, host: &mut Host) {
    use rune_host::window::geometry::WindowHooks;

    let Some(mut w) = host.win.take() else { return };
    let hooks = std::mem::replace(&mut host.hooks, WindowHooks::new(None, None, None, None));
    let opened = host.open_on_cpu(
        events,
        w.window.clone(),
        None,
        Default::default(),
        None,
        std::mem::take(&mut w.native.cloak),
        w.window.has_focus(),
        Default::default(),
        true,
    );
    host.hooks = hooks;
    if opened.is_err() {
        // The usual recovery tries a fresh window and, if that fails, the card.
        host.win = Some(w);
        let _ = super::super::switch::reopen_on_cpu(events, host);
        return;
    }
    let Some(mut painted) = host.win.take() else {
        return;
    };
    w.native.mode = std::mem::take(&mut painted.native.mode);
    w.native.cloak = std::mem::take(&mut painted.native.cloak);
    w.surface_ok = painted.surface_ok;
    std::mem::swap(&mut w.config, &mut painted.config);
    host.win = Some(w);
    host.request_active_redraw();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer::tray::Tray;
    use rune_host::app::requests::WindowRequest;
    use rune_host::window::WakeEvent;

    #[test]
    fn two_shows_at_the_deadline_cancel_release_before_the_native_restore() {
        let start = Instant::now();
        let wait = Duration::from_secs(30);
        let at = start + wait;
        let window = WindowId::from(1);
        let mut tray = Tray::default();
        assert_eq!(tray.bitmaps.hold(window, wait, start), Some(at));
        assert_eq!(tray.bitmaps.hold(window, wait, at), Some(at));
        // Windows can still report the old, minimised state after either Show.
        for (request, now) in [
            (WindowRequest::Open(None), at),
            (WindowRequest::Show, at + Duration::from_millis(5)),
        ] {
            assert!(tray.opening(&WakeEvent::Window(0, request)));
            assert_eq!(tray.bitmaps.hold(window, wait, now), Some(now + wait));
        }
        let due = at + Duration::from_millis(5) + wait;
        assert_eq!(tray.bitmaps.hold(window, wait, due), Some(due));
        assert_eq!(tray.bitmaps.hold(window, wait, due), None);
        // Once released, two Opens must still leave a painter owed to this window.
        for _ in 0..2 {
            assert!(tray.opening(&WakeEvent::Window(0, WindowRequest::Open(None))));
        }
        assert!(matches!(tray.bitmaps, Bitmaps::Released(id) if id == window));
    }

    #[test]
    fn a_replacement_does_not_inherit_the_previous_windows_deadline() {
        let start = Instant::now();
        let wait = Duration::from_secs(30);
        let at = start + wait;
        let mut bitmaps = Bitmaps::default();
        let window = WindowId::from(1);
        assert_eq!(bitmaps.hold(window, wait, start), Some(at));
        assert_eq!(bitmaps.hold(window, wait, at), Some(at));
        assert_eq!(bitmaps.hold(WindowId::from(2), wait, at), Some(at + wait));
    }
}
