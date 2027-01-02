//! Persist the main window's normal bounds, even when it closes maximised.
//! Rune coalesces native placement events. A single replaceable wake saves the
//! last one after dragging stops, without querying the desktop on idle frames.

use std::time::{Duration, Instant};

use featherplay_controller::controller::{AccountAction, Action, Change};
use featherplay_controller::window_place::{self as rules, Frame};
use featherplay_platform::window::{self, Monitor};
use featherplay_store::{Settings, WindowPlace};
use rune::{App, Tx, WakeKey, WindowPlacement};

use crate::State;

const SAVE: WakeKey = WakeKey::new(u64::from_be_bytes(*b"place-ui"));
const SETTLE: Duration = Duration::from_millis(600);

#[derive(Default)]
pub(crate) struct Placement {
    pending: Option<(WindowPlace, Instant)>,
}

impl Placement {
    fn latest(&self) -> Option<WindowPlace> {
        self.pending.map(|(place, _)| place)
    }

    fn record(&mut self, next: WindowPlace, saved: Option<WindowPlace>, now: Instant) -> bool {
        if self.latest().or(saved) == Some(next) {
            return false;
        }
        self.pending = (saved != Some(next)).then_some((next, now + SETTLE));
        true
    }
}

/// Have Windows animate the first window. Whether that maximises it in Rune's place.
#[cfg(windows)]
fn first_show(settings: &Settings) -> bool {
    use window::Show;
    let show = match settings.main_window {
        _ if settings.reduce_motion == featherplay_store::ReduceMotion::On => Show::Still,
        Some(saved) if saved.maximised => Show::Maximised,
        _ => Show::Animated,
    };
    window::first_show(show);
    show == Show::Maximised
}

pub(crate) fn configure(mut app: App<State>, settings: &Settings) -> App<State> {
    if cfg!(feature = "probe") {
        return app;
    }
    app = app.on_placement(|s, sample, tx| {
        changed(s, sample, true, tx);
        false
    });
    app = app.on_window_event(|s, event, tx| {
        #[cfg(target_os = "linux")]
        if wayland_event(s, event, tx) {
            return true;
        }
        crate::wheel::anchor::event(s, event, tx)
    });
    #[cfg(windows)]
    let here = first_show(settings);
    let Some(saved) = settings.main_window else {
        return app;
    };
    #[cfg(target_os = "macos")]
    let saved = WindowPlace {
        scale: 1.,
        monitor: None,
        ..saved
    };
    let (min, _) = app.window_options.size_limits(app.spec.min_size);
    let screens = monitors();
    let fit = |height| opening(saved, &screens, (f64::from(min.0), height), native_frame);
    let Some(open) = fit(f64::from(min.1)) else {
        return app;
    };
    // normal_frame stores the height before the client extends over the caption.
    // Allow that shorter size during creation. The first appearance poll sets the
    // normal client minimum once the title bar is installed.
    #[cfg(windows)]
    let open = if !settings.system_title_bar && saved.height < f64::from(min.1) {
        let height = (f64::from(min.1) - native_frame(open.scale as f32).1).max(1.);
        app.window_options.min_size = Some((min.0, height as f32));
        fit(height).unwrap_or(open)
    } else {
        open
    };
    app.spec.size = open.logical;
    let maximized = saved.maximised;
    #[cfg(windows)]
    let maximized = maximized && !here;
    if let Some(position) = open.position {
        app.window_placement(WindowPlacement {
            position,
            content_size: open.pixels,
            scale: open.scale,
            maximized,
            ..Default::default()
        })
    } else {
        // Wayland negotiates logical size with the compositor. Don't invent
        // a top-left corner for it, or for desktops with no known displays.
        app.maximized(maximized)
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn monitors() -> Vec<Monitor> {
    window::monitors()
}

// AppKit has a single logical desktop. Physical rectangles from screens with
// different backing scales can overlap, so run the opening rules in points.
#[cfg(target_os = "macos")]
fn monitors() -> Vec<Monitor> {
    let mut monitors = window::monitors();
    for m in &mut monitors {
        let point = |n: i32| (f64::from(n) / f64::from(m.scale)).round() as i32;
        let rect = |(l, t, r, b)| (point(l), point(t), point(r), point(b));
        m.rect = rect(m.rect);
        m.work = rect(m.work);
        m.scale = 1.;
    }
    monitors
}

// Rune sets process DPI awareness later, when creating the event loop. Read
// physical monitor rectangles now under the same per-monitor thread context.
#[cfg(windows)]
fn monitors() -> Vec<Monitor> {
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
    };
    // SAFETY: this is a predefined context. Only this thread is affected.
    let previous =
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let monitors = window::monitors();
    if !previous.0.is_null() {
        // SAFETY: restore the context returned above on the same thread.
        unsafe { SetThreadDpiAwarenessContext(previous) };
    }
    monitors
}

struct Opening {
    position: Option<(i32, i32)>,
    logical: (f32, f32),
    pixels: (u32, u32),
    scale: f64,
}

// A 200% sizing border can be 13 pixels even when the 100% border is 8.
fn native_frame(scale: f32) -> Frame {
    let (l, t, r, b) = window::frame_insets(scale);
    let logical = |n: i32| f64::from(n) / f64::from(scale);
    (logical(l), logical(t), logical(r), logical(b))
}

fn opening(
    mut saved: WindowPlace,
    monitors: &[Monitor],
    min: (f64, f64),
    frame_at: impl Fn(f32) -> Frame,
) -> Option<Opening> {
    // A corrupt but finite settings value must not overflow desktop rectangle
    // arithmetic or become an enormous Wayland surface without a work area.
    if !saved.usable() || saved.width > 65535. || saved.height > 65535. {
        return None;
    }
    saved.position = saved.position.filter(|xy| {
        xy.iter()
            .all(|v| (v * saved.scale).abs() <= f64::from(i32::MAX / 2))
    });
    let (open, scale) = rules::opening_with_scale(&saved, monitors, min, frame_at)?;
    let scale = f64::from(scale.unwrap_or(1.));
    // XWayland may have no platform monitor list. Rune validates this
    // position on X11 and ignores it on Wayland, retaining the logical size.
    let position = open.position.or_else(|| {
        saved.position.map(|[x, y]| {
            (
                (x * saved.scale).round() as i32,
                (y * saved.scale).round() as i32,
            )
        })
    });
    let pixels = |n: f64| (n * scale).round() as u32;
    Some(Opening {
        position,
        logical: (open.size.0 as f32, open.size.1 as f32),
        pixels: if monitors.is_empty() {
            (0, 0)
        } else {
            (pixels(open.size.0), pixels(open.size.1))
        },
        scale,
    })
}

fn place(
    sample: WindowPlacement,
    positioned: bool,
    previous: Option<WindowPlace>,
) -> Option<WindowPlace> {
    if sample.minimized || sample.full_screen || !sample.scale.is_finite() || sample.scale <= 0. {
        return None;
    }
    let (position, size) = if sample.maximized {
        // Windows supplies the normal frame, including after a monitor move.
        // Other desktops keep the last normal sample, even during debounce.
        let Some(restore) = sample.restore else {
            let mut normal = previous.filter(WindowPlace::usable).unwrap_or(WindowPlace {
                width: 1280.,
                height: 800.,
                scale: sample.scale,
                position: None,
                monitor: None,
                maximised: false,
            });
            normal.maximised = true;
            return Some(normal);
        };
        restore
    } else {
        #[cfg(windows)]
        let sample = normal_frame(sample);
        (sample.position, sample.content_size)
    };
    if size.0 == 0 || size.1 == 0 {
        return None;
    }
    // Windows can clear the minimised flag before the client rectangle
    // comes back. Keep the last normal bounds through both idle and quit.
    #[cfg(windows)]
    {
        let (w, h) = crate::ui::size::LEAST;
        let pixels = |n: f32| (f64::from(n) * sample.scale).floor() as u32;
        if size.0 < pixels(w) && size.1 < pixels(h) {
            return None;
        }
    }
    let mut place = rules::place_of(
        positioned.then_some(position),
        size,
        sample.scale as f32,
        sample.maximized,
        &[],
    );
    if positioned {
        place.monitor = sample.display.map(|((x, y), (w, h))| {
            [
                x,
                y,
                x.saturating_add_unsigned(w),
                y.saturating_add_unsigned(h),
            ]
        });
    }
    place.usable().then_some(place)
}

/// Rune creates a decorated window, then the Windows subclass extends its
/// client area over the caption, keeping the outer bounds. Store the size
/// before that extension so reopening doesn't grow the window every time.
/// Use the actual top edge in the sample, even if Settings has since changed.
/// Maximised restore bounds already use the native frame metrics.
#[cfg(windows)]
fn normal_frame(mut sample: WindowPlacement) -> WindowPlacement {
    if sample.content_position.1 == sample.position.1 {
        let top = window::frame_insets(sample.scale as f32).1;
        sample.content_size.1 = sample.content_size.1.saturating_sub(top.max(0) as u32);
    }
    sample
}

fn changed(s: &mut State, sample: WindowPlacement, positioned: bool, tx: &mut Tx) {
    let previous = s.placement.latest().or(s.settings.main_window);
    let Some(next) = place(sample, positioned, previous) else {
        return;
    };
    if !s
        .placement
        .record(next, s.settings.main_window, Instant::now())
    {
        return;
    }
    if s.placement.pending.is_some() {
        tx.wake_after_key(SAVE, SETTLE);
    } else {
        tx.cancel_wake(SAVE);
    }
}

// Wayland hides window coordinates, so Rune never delivers on_placement.
// Check the actual backend (automatic startup can fall back to X11). The
// Wayland window reads the compositor's cached configure state locally.
#[cfg(target_os = "linux")]
fn wayland_sample(s: &State) -> Option<WindowPlacement> {
    use rune::raw_window_handle::RawWindowHandle;
    let handle = s.desktop.window.as_ref()?;
    if !handle
        .with_raw_handle(|h| matches!(h.as_raw(), RawWindowHandle::Wayland(_)))
        .ok()?
    {
        return None;
    }
    let native = handle.native_window()?;
    let size = native.inner_size();
    Some(WindowPlacement {
        content_size: (size.width, size.height),
        scale: native.scale_factor(),
        maximized: native.is_maximized(),
        full_screen: native.fullscreen().is_some(),
        ..Default::default()
    })
}

#[cfg(target_os = "linux")]
fn wayland_event(s: &mut State, event: &rune::WindowEvent, tx: &mut Tx) -> bool {
    use rune::WindowEvent;
    if matches!(
        event,
        WindowEvent::Resized { .. }
            | WindowEvent::ScaleFactorChanged { .. }
            | WindowEvent::ScreenChanged
            | WindowEvent::Focused(true)
    ) && let Some(sample) = wayland_sample(s)
    {
        changed(s, sample, false, tx);
    }
    false
}

pub(crate) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    if let Some((next, due)) = s.placement.pending {
        let remaining = due.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            save(s, next);
        } else {
            // Rune can wake slightly early. Replace the same key so there is
            // still only one timer, even if playback also wakes the window.
            tx.wake_after_key(SAVE, remaining);
        }
    }
    #[cfg(windows)]
    return crate::chrome::sync(s);
    #[cfg(not(windows))]
    false
}

pub(crate) fn flush(s: &mut State) {
    // A close can precede the next idle turn. If Rune already released the
    // native window, keep the last event instead.
    let previous = s.placement.latest().or(s.settings.main_window);
    let latest = s
        .desktop
        .window
        .as_ref()
        .and_then(rune::WindowHandle::placement)
        .and_then(|sample| place(sample, true, previous));
    #[cfg(target_os = "linux")]
    let latest =
        latest.or_else(|| wayland_sample(s).and_then(|sample| place(sample, false, previous)));
    if let Some(next) = latest.or(s.placement.latest()) {
        save(s, next);
    }
}

fn save(s: &mut State, next: WindowPlace) {
    s.placement.pending = None;
    let change = Change::MainWindow(next);
    if Some(next) != s.settings.main_window && s.send(Action::Account(AccountAction::Set(change))) {
        s.settings.main_window = Some(next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEAST: (f64, f64) = (480., 600.);

    fn normal() -> WindowPlacement {
        WindowPlacement {
            position: (-1800, 60),
            content_size: (1500, 960),
            scale: 1.5,
            display: Some(((-1920, 0), (1920, 1080))),
            ..Default::default()
        }
    }

    #[cfg(windows)]
    #[test]
    fn both_captions_save_the_same_outer_frame_at_fractional_dpi() {
        let mut sample = normal();
        let (left, top, _, _) = window::frame_insets(sample.scale as f32);
        assert!(top > 0);
        sample.content_position = (sample.position.0 + left, sample.position.1 + top);
        let system = place(sample, true, None).unwrap();
        assert_eq!(system.height, 640.);
        sample.content_position.1 = sample.position.1;
        sample.content_size.1 += top as u32;
        assert_eq!(place(sample, true, None), Some(system));
        sample.maximized = true;
        sample.restore = Some((sample.position, normal().content_size));
        assert_eq!(place(sample, true, None).unwrap().height, system.height);
    }

    #[cfg(windows)]
    #[test]
    fn a_tiny_sample_after_restore_cannot_replace_the_last_normal_size() {
        let saved = place(normal(), true, None).unwrap();
        let tiny = WindowPlacement {
            scale: 1.,
            content_size: (107, 23),
            ..normal()
        };
        let mut settings = Settings {
            main_window: Some(saved),
            ..Default::default()
        };
        if let Some(next) = place(tiny, true, settings.main_window) {
            Change::MainWindow(next).apply(&mut settings);
        }
        let root = std::env::temp_dir().join(format!("window-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let paths = featherplay_store::Paths::from_home(&root);
        settings.save(&paths).unwrap();
        let loaded = Settings::load(&paths).main_window.unwrap();
        std::fs::remove_dir_all(root).unwrap();
        let open = opening(loaded, &[], LEAST, |_| Frame::default()).unwrap();
        assert_eq!(open.logical, (1000., 640.), "{loaded:?}");
    }

    #[test]
    fn dragging_replaces_the_deadline_and_returning_to_origin_cancels_it() {
        let mut state = Placement::default();
        let start = Instant::now();
        let saved = place(normal(), true, None).unwrap();
        let mut next = WindowPlace {
            width: 1200.,
            ..saved
        };
        assert!(state.record(next, Some(saved), start));
        let later = start + Duration::from_millis(100);
        assert!(!state.record(next, Some(saved), later));
        assert_eq!(state.pending, Some((next, start + SETTLE)));
        next.width = 1250.;
        assert!(state.record(next, Some(saved), later));
        assert_eq!(state.pending, Some((next, later + SETTLE)));
        assert!(state.record(saved, Some(saved), later));
        assert!(state.pending.is_none());
    }

    /// A narrow window comes back as narrow as it was. One saved at a smaller
    /// zoom comes back with room for the zoom it opens at.
    #[test]
    fn the_smallest_window_opens_as_it_was_saved() {
        let monitor = Monitor {
            rect: (0, 0, 1920, 1080),
            work: (0, 0, 1920, 1040),
            scale: 1.,
            primary: true,
        };
        let saved = WindowPlace {
            width: 480.,
            height: 600.,
            scale: 1.,
            position: Some([200., 100.]),
            monitor: None,
            maximised: false,
        };
        for (zoom, width) in [(80, 480.), (100, 480.), (150, 720.)] {
            let (w, h) = crate::ui::size::least(zoom);
            let min = (f64::from(w), f64::from(h));
            let open = opening(saved, &[monitor], min, |_| Frame::default()).unwrap();
            assert_eq!(open.logical, (width, 600.), "at {zoom} %");
        }
    }

    #[test]
    #[cfg(windows)]
    fn a_large_window_uses_every_pixel_inside_the_native_frame_at_200_percent() {
        let screen = Monitor {
            rect: (0, 0, 3840, 2160),
            work: (0, 0, 3840, 2064),
            scale: 2.,
            primary: true,
        };
        let mut saved = place(normal(), true, None).unwrap();
        saved.position = Some([335.33, 288.67]);
        saved.width = 1709.33;
        saved.height = 1076.67;
        let open = opening(saved, &[screen], LEAST, native_frame).unwrap();
        let (l, t, r, b) = window::frame_insets(screen.scale);
        let (x, y) = open.position.unwrap();
        assert_eq!(x + l + open.pixels.0 as i32 + r, screen.work.2);
        assert_eq!(y, screen.work.1);
        assert_eq!(y + t + open.pixels.1 as i32 + b, screen.work.3);
    }

    #[test]
    fn the_neighbour_at_double_scale_cannot_enlarge_a_fitted_window() {
        let main = Monitor {
            rect: (0, 0, 1920, 1080),
            work: (0, 0, 1920, 1032),
            scale: 1.,
            primary: true,
        };
        let right = Monitor {
            rect: (1920, 0, 5760, 2160),
            work: (1920, 0, 5760, 2112),
            scale: 2.,
            primary: false,
        };
        let saved = WindowPlace {
            width: 1280.,
            height: 800.,
            scale: 1.,
            position: Some([620., 100.]),
            monitor: Some([0, 0, 1920, 1080]),
            maximised: false,
        };
        let open = opening(saved, &[main, right], LEAST, |_| (8., 31., 8., 8.)).unwrap();
        assert_eq!((open.scale, open.pixels), (1., (1280, 800)));
    }

    #[test]
    fn negative_origin_keeps_logical_size_after_a_dpi_change() {
        let saved = place(normal(), true, None).unwrap();
        assert_eq!(saved.monitor, Some([-1920, 0, 0, 1080]));
        let monitor = Monitor {
            rect: (-1920, 0, 0, 1080),
            work: (-1920, 0, 0, 1040),
            scale: 1.25,
            primary: true,
        };
        let open = opening(saved, &[monitor], LEAST, |_| Frame::default()).unwrap();
        assert_eq!(open.position, Some((-1800, 60)));
        assert_eq!(open.pixels, (1250, 800));
        let primary = Monitor {
            rect: (0, 0, 1920, 1080),
            work: (0, 0, 1920, 1040),
            scale: 1.,
            primary: true,
        };
        let unplugged = opening(saved, &[primary], LEAST, |_| Frame::default()).unwrap();
        assert_eq!(unplugged.position, Some((460, 200)));
    }

    #[test]
    fn maximising_uses_restore_bounds_or_keeps_the_pending_normal_size() {
        let saved = place(normal(), true, None).unwrap();
        let mut max = WindowPlacement {
            maximized: true,
            content_size: (1920, 1040),
            ..normal()
        };
        let expected = WindowPlace {
            maximised: true,
            ..saved
        };
        assert_eq!(place(max, true, Some(saved)), Some(expected));
        max.restore = Some((normal().position, normal().content_size));
        assert_eq!(place(max, true, None), Some(expected));
        max.minimized = true;
        assert!(place(max, true, None).is_none());
    }

    #[test]
    fn wayland_keeps_only_logical_size_and_maximisation() {
        let saved = place(normal(), false, None).unwrap();
        assert_eq!((saved.position, saved.monitor), (None, None));
        let open = opening(saved, &[], LEAST, |_| Frame::default()).unwrap();
        assert_eq!(open.position, None);
        assert_eq!(open.logical, (1000., 640.));
        assert!(
            place(
                WindowPlacement {
                    full_screen: true,
                    ..normal()
                },
                false,
                Some(saved)
            )
            .is_none()
        );
    }
}
