//! Rune lets a minimised window's graphics go after a while. A window hidden
//! to the tray keeps them for good, as hiding ends that wait. So wait again
//! here, just as long, and leave Rune's own mark: its next show then takes a
//! new device before the window is seen. Either way Rune would end on the
//! system's software adapter if the card has gone since, so look for it first.

#[cfg(windows)]
mod processor;

use std::time::{Duration, Instant};

use rune::AppHandle;
use rune_host::{
    app::requests::WindowRequest,
    gpu::{
        fallback::{GpuMode, Policy},
        pick,
    },
    render::{Gpu, Renderer, warmup},
    window::{
        WakeEvent, Windows, blend_target,
        host::{Host, minimized_gpu::MinimizedGpu},
    },
};
use rune_window::event_loop::ActiveEventLoop;

use super::{
    Drawn, State,
    loss::{find_card, hardware, wake_by},
    switch::{Surface, primary, surface},
};

#[derive(Default)]
pub(super) struct Tray {
    due: Option<Instant>,
    #[cfg(windows)]
    bitmaps: processor::Bitmaps,
    /// The main window's device went, here or by Rune.
    gone: bool,
    /// The window is back and still without one.
    back: bool,
    /// It is minimised.
    down: bool,
    /// Only small windows hold a device.
    small: bool,
    /// When the device they left behind goes.
    spare: Option<Instant>,
}

/// How long the small windows wait for the main window's first device.
const FIRST: Duration = Duration::from_secs(2);
/// How long a device waits for the next window, as the main window's does.
const SPARE: Duration = Duration::from_secs(30);

impl Tray {
    /// Cancel a pending release as soon as Rune is asked to show the main
    /// window. Windows may still report it as minimised for another turn.
    pub(super) fn opening(&mut self, event: &WakeEvent) -> bool {
        let show = matches!(
            event,
            WakeEvent::Window(0, WindowRequest::Open(_) | WindowRequest::Show) | WakeEvent::Reopen
        );
        #[cfg(windows)]
        if show {
            self.bitmaps.cancel();
        }
        show
    }

    #[cfg(windows)]
    pub(super) fn restore_cpu(&mut self, events: &ActiveEventLoop, windows: &mut Windows) {
        self.bitmaps.restore(events, windows);
    }

    /// After Rune's turn, which sets when the loop goes on.
    pub(super) fn wait(
        &mut self,
        events: &ActiveEventLoop,
        windows: &mut Windows,
        handle: &AppHandle<State>,
    ) {
        let host = primary(windows).filter(|host| holds_unseen(host));
        let after = host.as_ref().and_then(|host| host.release_gpu_minimized);
        if self.is_due(after, Instant::now())
            && let Some(host) = host
        {
            release(host);
        }
        if let Some(due) = self.due {
            wake_by(events, due);
        }
        let shared = windows.gpu.borrow().strong_count() > 0;
        let Some(host) = primary(windows) else { return };
        // Rune wakes the app for this only when something else is due.
        let down = host.is_minimized_now();
        #[cfg(windows)]
        self.bitmaps.wait(events, host, down);
        if !std::mem::replace(&mut self.down, down) && down {
            handle.update(|_, _| {});
        }
        let gone = host.minimized_gpu.released_mode().is_some();
        if !std::mem::replace(&mut self.gone, gone) && gone {
            handle.update(State::graphics_went);
        }
        let own = host.gpu.is_some();
        let card = shared || own;
        // The card can't be had, or none is there.
        let none = surface(host) == Surface::Cpu;
        let by = painter(host).unwrap_or(super::DRAWN.get().by);
        if self.is_spare(card, own, Instant::now()) {
            drop(warmup::take_prewarmed_gpu());
        }
        let card_is = match (own, shared, self.spare) {
            (true, ..) => "held by the main window",
            (_, true, _) => "held by a small window",
            (.., Some(_)) => "kept for the next small window",
            _ => "given back",
        };
        super::DRAWN.set(Drawn { by, card: card_is });
        if let Some(due) = self.spare {
            wake_by(events, due);
        }
        if let Some((since, then)) = super::FIRST.take() {
            if card || none || since.elapsed() >= FIRST {
                handle.update(move |s, _| then(s));
            } else {
                wake_by(events, since + FIRST);
                super::FIRST.set(Some((since, then)));
            }
        }
    }

    /// Whether a window that was minimised has come back without a device. Once
    /// each time, as the device can take more than one turn.
    pub(super) fn restored(&mut self, windows: &mut Windows) -> bool {
        let back = primary(windows).is_some_and(|host| {
            host.minimized_gpu.released_mode().is_some()
                && host.life.shown()
                && !host.is_minimized_now()
        });
        !std::mem::replace(&mut self.back, back) && back
    }

    /// Rune keeps the device of the last small window five minutes for the next
    /// one. With the main window out of sight that is most of the app's memory.
    fn is_spare(&mut self, card: bool, own: bool, now: Instant) -> bool {
        if card {
            (self.small, self.spare) = (!own, None);
        } else if std::mem::take(&mut self.small) {
            self.spare = Some(now + SPARE);
        }
        self.spare.take_if(|due| now >= *due).is_some()
    }

    /// `after` is how long a hidden window that holds a device keeps it.
    fn is_due(&mut self, after: Option<Duration>, now: Instant) -> bool {
        let Some(after) = after else {
            self.due = None;
            return false;
        };
        let due = *self.due.get_or_insert(now + after);
        self.due.take_if(|_| now >= due).is_some()
    }
}

/// Before each event, once lost devices are gone. A window that comes back
/// gets its device here if it can, as X11 shows it at once, drawn or not.
/// False if there is no card for it.
pub(super) fn before(windows: &mut Windows, asked: bool) -> bool {
    let shared = windows.gpu.borrow().upgrade();
    let there = shared.is_some_and(|gpu| hardware(&gpu));
    let Some(host) = primary(windows) else {
        return true;
    };
    let Some(mode) = host.minimized_gpu.released_mode() else {
        return true;
    };
    let minimized = host.is_minimized_now();
    if !(asked || requested(host) || host.life.shown() && !minimized) {
        return true;
    }
    let look = mode == GpuMode::Hardware && pick::env_policy() == Policy::Automatic;
    if look && !there {
        let Some(card) = find_card(host) else {
            host.reset_minimized_gpu();
            return false;
        };
        hand_over(host, card);
    }
    // Rune can't give a minimised window one before it has restored it.
    if !minimized {
        host.in_turn(Host::note_window_restored);
    }
    true
}

/// Rune takes this device for the window and doesn't make a second one.
fn hand_over(host: &Host, card: Gpu) {
    let format = host.win.as_ref().map(|w| {
        let srgb = host.app.rt().srgb_blend();
        blend_target(w.config.format, srgb)
    });
    if let Some(format) = format
        && let Ok(renderer) = Renderer::try_new_classified(&card.device, format)
    {
        warmup::park_gpu(card, renderer);
    }
}

/// What draws the window, or drew it before its graphics went. A hidden one on
/// Wayland has nothing left that tells.
fn painter(host: &Host) -> Option<&'static str> {
    let own = host.gpu.as_ref().map(|(gpu, _)| hardware(gpu));
    let gone = || Some(host.minimized_gpu.released_mode()? == GpuMode::Hardware);
    match own.or_else(gone) {
        Some(true) => Some("graphics card"),
        Some(false) => Some("software adapter"),
        None => host.life.shown().then_some("processor"),
    }
}

/// Whether the window is off the screen, not just minimised, with a device
/// that still works. A lost one is `Loss`'s to deal with.
fn holds_unseen(host: &Host) -> bool {
    !host.life.shown()
        && !host.life.finished()
        && !host.gpu_loss_failed()
        && host.gpu.as_ref().is_some_and(|(gpu, _)| !gpu.is_lost())
}

fn release(host: &mut Host) {
    host.in_turn(|host| {
        // Wayland has no window here. The next one asks for a device itself.
        if host.win.is_some() {
            let card = host.gpu.as_ref().is_some_and(|(gpu, _)| hardware(gpu));
            let mode = if card {
                GpuMode::Hardware
            } else {
                GpuMode::Software
            };
            host.minimized_gpu = MinimizedGpu::Released { mode };
        }
        host.release_live_gpu();
    });
}

/// The same through the app's own handle, which leaves a note for the window.
fn requested(host: &Host) -> bool {
    host.shared.requests.lock().is_ok_and(|requests| {
        matches!(
            requests.window,
            Some(WindowRequest::Open(_) | WindowRequest::Show)
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tray_and_a_second_start_show_the_main_window_and_no_other_does() {
        let mut tray = Tray::default();
        let open = || WindowRequest::Open(None);
        for event in [
            WakeEvent::Window(0, open()),
            WakeEvent::Window(0, WindowRequest::Show),
            WakeEvent::Reopen,
        ] {
            assert!(tray.opening(&event));
        }
        for event in [
            WakeEvent::Window(1, open()),
            WakeEvent::Window(0, WindowRequest::Hide),
            WakeEvent::Window(0, WindowRequest::Close),
            WakeEvent::App(0),
        ] {
            assert!(!tray.opening(&event));
        }
    }

    #[test]
    fn a_hidden_window_lets_go_once_after_the_whole_wait() {
        let after = Duration::from_secs(30);
        let start = Instant::now();
        let mut tray = Tray::default();
        assert!(!tray.is_due(Some(after), start));
        assert!(!tray.is_due(Some(after), start + after / 2));

        // Shown in between: the next hide waits from the start.
        assert!(!tray.is_due(None, start + after / 2));
        assert_eq!(tray.due, None);
        let again = start + after;
        assert!(!tray.is_due(Some(after), again));
        assert!(!tray.is_due(Some(after), again + after / 2));
        assert!(tray.is_due(Some(after), again + after));

        // Nothing left to hold, so nothing wakes the loop any more.
        assert!(!tray.is_due(None, again + after));
        assert_eq!(tray.due, None);
    }

    #[test]
    fn a_small_window_leaves_its_device_to_the_next_one_for_the_same_wait() {
        let start = Instant::now();
        let mut tray = Tray::default();
        // The main window's own goes with it.
        assert!(!tray.is_spare(true, true, start));
        assert!(!tray.is_spare(false, false, start));
        assert_eq!(tray.spare, None);

        assert!(!tray.is_spare(true, false, start));
        assert!(!tray.is_spare(false, false, start));
        assert!(!tray.is_spare(false, false, start + SPARE / 2));
        // Opened again in between.
        assert!(!tray.is_spare(true, false, start + SPARE / 2));
        assert_eq!(tray.spare, None);
        assert!(!tray.is_spare(false, false, start + SPARE));
        assert!(tray.is_spare(false, false, start + SPARE * 2));
        assert!(!tray.is_spare(false, false, start + SPARE * 3));
        assert_eq!(tray.spare, None);
    }
}
