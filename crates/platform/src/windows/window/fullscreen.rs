//! Windows moves to the restore rectangle before maximising a full-screen window.
use super::{Handle, monitor_of, placement, set};
use std::cell::Cell;
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::{
        Dwm::DWMWA_TRANSITIONS_FORCEDISABLED,
        Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromRect, OffsetRect},
    },
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            SW_SHOWMAXIMIZED, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
            SWP_NOZORDER, SetWindowPlacement, SetWindowPos, WINDOWPOS, WM_WINDOWPOSCHANGING,
        },
    },
};
use windows::core::BOOL;

const EXIT: usize = 0xfea7_001a;

thread_local! {
    static HELD: Cell<Option<WINDOWPOS>> = const { Cell::new(None) };
}

/// Run Rune's synchronous exit on the window thread without animating the maximise.
pub fn leave_full_screen(h: Handle, leave: impl FnOnce()) {
    // SAFETY: this subclass has no borrowed data and runs only on the owning thread.
    if !unsafe { SetWindowSubclass(h.hwnd(), Some(hold_restore), EXIT, 0) }.as_bool() {
        return leave();
    }
    let _exit = Exit(h);
    if let Err(e) = set(h, DWMWA_TRANSITIONS_FORCEDISABLED, &BOOL::from(true)) {
        log::warn!("disable full screen transition: {e}");
    }
    leave();
}

struct Exit(Handle);

impl Drop for Exit {
    fn drop(&mut self) {
        let h = self.0;
        // SAFETY: remove our subclass before making the deferred placement.
        let _ = unsafe { RemoveWindowSubclass(h.hwnd(), Some(hold_restore), EXIT) };
        if let Some(pos) = HELD.take()
            && let Err(e) = restore(h.hwnd(), pos)
        {
            log::warn!("full screen restore size: {e}");
        }
        if let Err(e) = set(h, DWMWA_TRANSITIONS_FORCEDISABLED, &BOOL::from(false)) {
            log::warn!("reset full screen transition: {e}");
        }
    }
}

unsafe extern "system" fn hold_restore(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_WINDOWPOSCHANGING && lp.0 != 0 && HELD.get().is_none() {
        // SAFETY: Windows supplies a writable WINDOWPOS for this message.
        let pos = unsafe { &mut *(lp.0 as *mut WINDOWPOS) };
        // Both the maximise and Rune's direct return to a normal window change the frame.
        if (pos.flags & (SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE)).0 == 0 {
            HELD.set(Some(*pos));
            pos.flags |= SWP_NOMOVE | SWP_NOSIZE;
        }
    }
    // SAFETY: pass the original arguments to the remaining subclasses.
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

fn restore(hwnd: HWND, pos: WINDOWPOS) -> windows::core::Result<()> {
    let mut p = placement(hwnd)?;
    if p.showCmd != SW_SHOWMAXIMIZED.0 as u32 {
        // SAFETY: no maximise followed. Replay the move in its original screen coordinates.
        return unsafe {
            SetWindowPos(
                hwnd,
                None,
                pos.x,
                pos.y,
                pos.cx,
                pos.cy,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
        };
    }
    let mut rect = RECT {
        left: pos.x,
        top: pos.y,
        right: pos.x.saturating_add(pos.cx),
        bottom: pos.y.saturating_add(pos.cy),
    };
    // WINDOWPLACEMENT uses workspace coordinates. A top or left taskbar shifts the origin.
    // SAFETY: a live rectangle in screen coordinates.
    if let Some(m) = monitor_of(unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST) }) {
        // SAFETY: the rectangle is local and writable.
        let _ = unsafe { OffsetRect(&mut rect, m.rect.0 - m.work.0, m.rect.1 - m.work.1) };
    }
    p.rcNormalPosition = rect;
    // SAFETY: keep the current maximised placement, changing only the restore bounds.
    unsafe { SetWindowPlacement(hwnd, &p) }
}
