//! Have Windows animate the main window as it opens and as it returns from the tray.

use super::{Handle, animations_enabled, cloak};
use std::cell::Cell;
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Dwm::DwmFlush,
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            IsIconic, IsWindowVisible, SW_SHOWMAXIMIZED, SW_SHOWMINNOACTIVE, SWP_NOACTIVATE,
            SWP_SHOWWINDOW, ShowWindow, WINDOWPOS, WM_NCDESTROY, WM_QUERYOPEN,
            WM_WINDOWPOSCHANGING,
        },
    },
};

const OPENING: usize = 0xfea7_001a;

/// How the main window shows next.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Show {
    #[default]
    Still,
    Animated,
    /// Rune would show such a window before anyone can prepare it. Open it at its normal
    /// size; it's maximised here, still hidden.
    Maximised,
}

thread_local! {
    static SHOW: Cell<Show> = const { Cell::new(Show::Still) };
}

/// How the next window to open shows. Any later one takes the place of a window that is
/// already there, so it stays still.
pub fn first_show(show: Show) {
    SHOW.set(show);
}

/// Rune shows a window cloaked and lifts the cloak once it has painted, and Windows never
/// animates a cloaked window. Lift it as the show begins instead: the first picture follows
/// before the next refresh.
pub fn animate_opening(h: Handle) -> Result<(), String> {
    // SAFETY: this window belongs to the calling thread, and opening_proc uses no data.
    unsafe {
        SetWindowSubclass(h.hwnd(), Some(opening_proc), OPENING, 0)
            .ok()
            .map_err(|e| e.message())?;
        if SHOW.get() == Show::Maximised {
            let _ = ShowWindow(h.hwnd(), SW_SHOWMAXIMIZED);
            SHOW.set(Show::Animated);
        }
    }
    Ok(())
}

/// Before a window comes back that was minimised and then hidden. Windows animates only the
/// first show of a window, but every restore, if it has seen the window minimised for one
/// refresh.
pub fn animate_return(h: Handle) {
    // SAFETY: handle-only calls on a window of this thread.
    unsafe {
        if !IsWindowVisible(h.hwnd()).as_bool() && IsIconic(h.hwnd()).as_bool() {
            let _ = ShowWindow(h.hwnd(), SW_SHOWMINNOACTIVE);
            let _ = DwmFlush();
            SHOW.set(Show::Animated);
        }
    }
}

unsafe extern "system" fn opening_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    let begins = match msg {
        // SAFETY: this subclass on its own window.
        WM_NCDESTROY => unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(opening_proc), OPENING);
            false
        },
        // SAFETY: Windows passes a WINDOWPOS that the window may change.
        WM_WINDOWPOSCHANGING => unsafe {
            let flags = &mut (*(lp.0 as *mut WINDOWPOS)).flags;
            if SHOW.get() == Show::Maximised {
                *flags = *flags & !SWP_SHOWWINDOW | SWP_NOACTIVATE;
            }
            flags.contains(SWP_SHOWWINDOW)
        },
        // Sent before a minimised window is restored. During the restore is too late.
        WM_QUERYOPEN => true,
        _ => false,
    };
    if begins && SHOW.take() != Show::Still && animations_enabled() {
        let _ = cloak(Handle::from_hwnd(hwnd), false);
    }
    // SAFETY: forward the original message and its arguments.
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::{
        Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
        UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, IsZoomed, SW_HIDE, SW_RESTORE, SW_SHOWMINNOACTIVE,
            WS_EX_NOACTIVATE, WS_OVERLAPPEDWINDOW,
        },
    };
    use windows::core::w;

    fn window() -> Handle {
        let (style, class) = (WS_EX_NOACTIVATE, w!("STATIC"));
        // SAFETY: a system class and static strings. Off the screens.
        unsafe {
            CreateWindowExW(
                style,
                class,
                None,
                WS_OVERLAPPEDWINDOW,
                -9000,
                -9000,
                200,
                100,
                None,
                None,
                None,
                None,
            )
        }
        .map(Handle::from_hwnd)
        .unwrap()
    }

    fn cloaked(h: Handle) -> bool {
        let mut on = 0u32;
        // SAFETY: DWMWA_CLOAKED writes one u32.
        unsafe { DwmGetWindowAttribute(h.hwnd(), DWMWA_CLOAKED, (&raw mut on).cast(), 4) }.unwrap();
        on != 0
    }

    #[test]
    fn a_maximised_start_stays_hidden_and_a_return_sheds_the_cloak_before_the_restore() {
        // SAFETY: windows of this thread.
        unsafe {
            let h = window();
            first_show(Show::Maximised);
            animate_opening(h).unwrap();
            assert!(IsZoomed(h.hwnd()).as_bool() && !IsWindowVisible(h.hwnd()).as_bool());
            DestroyWindow(h.hwnd()).unwrap();

            for returns in [true, false] {
                let h = window();
                first_show(Show::Still);
                animate_opening(h).unwrap();
                let _ = ShowWindow(h.hwnd(), SW_SHOWMINNOACTIVE);
                let _ = ShowWindow(h.hwnd(), SW_HIDE);
                if returns {
                    animate_return(h);
                    assert!(IsIconic(h.hwnd()).as_bool() && IsWindowVisible(h.hwnd()).as_bool());
                }
                cloak(h, true).unwrap();
                let _ = ShowWindow(h.hwnd(), SW_RESTORE);
                assert_eq!(cloaked(h), !(returns && animations_enabled()));
                DestroyWindow(h.hwnd()).unwrap();
            }
        }
    }
}
