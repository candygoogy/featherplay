//! Window operations on a Win32 HWND. The caption subclass lives in `title_bar`.
//! Window placement uses monitor work areas, display scale and frame measurements.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;

use raw_window_handle::RawWindowHandle;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWINDOWATTRIBUTE,
    DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromPoint,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::Shell::{
    ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_GETTASKBARPOS, APPBARDATA, DefSubclassProc,
    RemoveWindowSubclass, SHAppBarMessage, SUBCLASSPROC, SetWindowSubclass,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateIconFromResourceEx, DestroyIcon, GA_ROOT, GW_HWNDPREV, GW_OWNER,
    GWL_EXSTYLE, GetAncestor, GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindow,
    GetWindowLongPtrW, GetWindowPlacement, GetWindowRect, HC_ACTION, HHOOK, HICON, ICON_BIG,
    ICON_SMALL, IsIconic, IsWindow, IsWindowVisible, LR_DEFAULTCOLOR, MONITORINFOF_PRIMARY, MSG,
    MSLLHOOKSTRUCT, PM_NOREMOVE, PM_REMOVE, PeekMessageW, PostMessageW, SC_CLOSE, SC_MINIMIZE,
    SC_RESTORE, SET_WINDOW_POS_FLAGS, SIZE_MINIMIZED, SPI_GETCLIENTAREAANIMATION, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SendMessageW, SetForegroundWindow, SetWindowPos,
    SetWindowsHookExW, SystemParametersInfoW, UnhookWindowsHookEx, WH_MOUSE_LL, WINDOW_EX_STYLE,
    WINDOWPLACEMENT, WINDOWPOS, WM_CLOSE, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_LBUTTONDOWN,
    WM_MBUTTONDOWN, WM_MOUSEACTIVATE, WM_NCDESTROY, WM_POINTERACTIVATE, WM_POINTERDOWN,
    WM_RBUTTONDOWN, WM_SETICON, WM_SETTINGCHANGE, WM_SIZE, WM_SYSCOMMAND, WM_WINDOWPOSCHANGING,
    WM_XBUTTONDOWN, WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW, WindowFromPoint,
};

pub use crate::common::window::*;

mod cover;
mod fullscreen;
mod jump;
mod opening;
mod title_bar;
pub use cover::{CoverWatch, watch_cover};
pub use fullscreen::leave_full_screen;
pub use jump::{prepare_jumps, proposed_size};
pub use opening::{Show, animate_opening, animate_return, first_show};
pub use title_bar::{CaptionState, caption_button, contrast, own_title_bar, set_own_title_bar};

/// A window, as the window functions take it: here its HWND. Made from the windowing
/// library's raw handle (`from_raw`); its `Debug` prints the HWND in hex.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Handle(isize);

impl Handle {
    /// The window `raw` names, if it's a Win32 window.
    pub fn from_raw(raw: RawWindowHandle) -> Option<Handle> {
        match raw {
            RawWindowHandle::Win32(h) => Some(Handle(h.hwnd.get())),
            _ => None,
        }
    }

    pub(crate) fn from_hwnd(h: HWND) -> Handle {
        Handle(h.0 as isize)
    }

    pub(crate) fn hwnd(self) -> HWND {
        HWND(self.0 as *mut c_void)
    }
}

impl std::fmt::Debug for Handle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:#x}", self.0)
    }
}

/// The first shown window over `h`, or `None` if only those that stay on top are. Windows of
/// `h` itself, which close with it, don't count.
pub fn above(h: Handle) -> Option<Handle> {
    let mut w = h.hwnd();
    loop {
        // SAFETY: handle-only calls; a stale handle ends the walk or reads as not shown.
        unsafe {
            w = GetWindow(w, GW_HWNDPREV).ok()?;
            if IsWindowVisible(w).as_bool() && GetWindow(w, GW_OWNER).ok() != Some(h.hwnd()) {
                let style = WINDOW_EX_STYLE(GetWindowLongPtrW(w, GWL_EXSTYLE) as u32);
                return (!style.contains(WS_EX_TOPMOST)).then(|| Handle::from_hwnd(w));
            }
        }
    }
}

/// Whether a request to close `h`, which is about to go, waits in this thread's queue. The other
/// system commands there would go with `h`, and are taken out to see what is behind them.
pub fn close_waits(h: Handle) -> bool {
    let mut m = MSG::default();
    let mut next = |kind, how| {
        // SAFETY: a live buffer; the window belongs to the calling thread.
        let found = unsafe { PeekMessageW(&mut m, Some(h.hwnd()), kind, kind, how) }.as_bool();
        found.then_some(m.wParam.0 as u32 & 0xfff0)
    };
    next(WM_CLOSE, PM_NOREMOVE).is_some()
        || std::iter::from_fn(|| next(WM_SYSCOMMAND, PM_REMOVE)).any(|c| c == SC_CLOSE)
}

/// Ask `h` to close, as its close button does.
pub fn close(h: Handle) {
    // SAFETY: posting to a stale handle only fails.
    let _ = unsafe { PostMessageW(Some(h.hwnd()), WM_CLOSE, WPARAM(0), LPARAM(0)) };
}

/// Whether a mouse button is held down, over any window.
pub fn button_down() -> bool {
    // SAFETY: a plain query. The sign bit says that the button is down now.
    [VK_LBUTTON, VK_RBUTTON]
        .iter()
        .any(|key| unsafe { GetAsyncKeyState(key.0.into()) } < 0)
}

/// The subclass that shows a new window under another (`show_under`).
const UNDER_SUBCLASS: usize = 0xfea7_0016;

/// A new window shows in front of all others. Have `h` show right under `above` instead. One that
/// is shown already, but not yet drawn, goes there now.
pub fn show_under(h: Handle, above: Handle) -> Result<(), String> {
    // SAFETY: a live HWND on this thread. The subclass reads `above` as a plain handle, and the
    // call fails if that window has closed.
    unsafe {
        if IsWindowVisible(h.hwnd()).as_bool() {
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            return SetWindowPos(h.hwnd(), Some(above.hwnd()), 0, 0, 0, 0, flags)
                .map_err(|e| e.message());
        }
        let above = above.0 as usize;
        SetWindowSubclass(h.hwnd(), Some(under_proc), UNDER_SUBCLASS, above)
            .ok()
            .map_err(|e| e.message())
    }
}

unsafe extern "system" fn under_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    above: usize,
) -> LRESULT {
    let above = Handle(above as isize).hwnd();
    let mut done = msg == WM_NCDESTROY;
    if msg == WM_WINDOWPOSCHANGING {
        // SAFETY: Windows passes a WINDOWPOS that the window may change.
        let pos = unsafe { &mut *(lparam.0 as *mut WINDOWPOS) };
        done = pos.flags.contains(SWP_SHOWWINDOW);
        // SAFETY: handle-only call; a stale handle reads as no window.
        if done && unsafe { IsWindow(Some(above)) }.as_bool() {
            pos.hwndInsertAfter = above;
            pos.flags &= !SWP_NOZORDER;
        }
    }
    // SAFETY: this window's own subclass, and the arguments that it was called with.
    unsafe {
        if done {
            let _ = RemoveWindowSubclass(hwnd, Some(under_proc), UNDER_SUBCLASS);
        }
        DefSubclassProc(hwnd, msg, wparam, lparam)
    }
}

/// The title bar in the app's own colours: dark or light caption buttons, and `colours`' caption
/// colour and title colour, so it matches the app even when Windows' app mode differs. `None`
/// puts Windows' own colours back: under the app's own title bar (`own_title_bar`), where a
/// system backdrop (`backdrop`) can then run through the caption, and under Windows' caption
/// while a backdrop is on. Caption and text colours need Windows 11; older versions
/// keep the plain dark or light title bar.
pub fn title_bar(h: Handle, dark: bool, colours: Option<(Rgb, Rgb)>) -> Result<(), String> {
    use windows::Win32::Graphics::Dwm::DWMWA_COLOR_DEFAULT;
    set(
        h,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        &windows::core::BOOL::from(dark),
    )?;
    let (caption, text) = colours.map_or((DWMWA_COLOR_DEFAULT, DWMWA_COLOR_DEFAULT), |(c, t)| {
        (colorref(c).0, colorref(t).0)
    });
    set(h, DWMWA_CAPTION_COLOR, &caption)?;
    set(h, DWMWA_TEXT_COLOR, &text)
}

// Declared here rather than turning on the `windows` crate's `Win32_UI_Controls` for MARGINS.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Margins {
    left: i32,
    right: i32,
    top: i32,
    bottom: i32,
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmExtendFrameIntoClientArea(hwnd: HWND, margins: *const Margins) -> windows::core::HRESULT;
}

/// Puts `backdrop` under the window, or takes it away (`None`: the window's own ground, as
/// before). With one, DWM draws the material behind the whole window, the frame extended over
/// the client area (`glass`), so the client area's alpha lets it through (the app's own title
/// bar has taken the caption out of the frame; with Windows' caption, it shows there too). The
/// caption's colour must be Windows' own meanwhile
/// (`title_bar(.., None)`), or it covers the material. Windows 11 22H2 and later
/// (`Feature::Backdrop`); earlier builds refuse the attribute.
pub fn backdrop(h: Handle, backdrop: Option<Backdrop>) -> Result<(), String> {
    use windows::Win32::Graphics::Dwm::{
        DWMSBT_AUTO, DWMSBT_MAINWINDOW, DWMSBT_TABBEDWINDOW, DWMSBT_TRANSIENTWINDOW,
        DWMWA_SYSTEMBACKDROP_TYPE,
    };
    let kind = match backdrop {
        None => DWMSBT_AUTO,
        Some(Backdrop::Mica) => DWMSBT_MAINWINDOW,
        Some(Backdrop::MicaAlt) => DWMSBT_TABBEDWINDOW,
        Some(Backdrop::Acrylic) => DWMSBT_TRANSIENTWINDOW,
    };
    let hwnd = h.hwnd();
    frame_inside(h, backdrop.is_some())?;
    set(h, DWMWA_SYSTEMBACKDROP_TYPE, &kind)?;
    // Notify DWM to re-evaluate the frame and backdrop material immediately (for example when
    // switching directly between Mica and Mica Alt on an already-shown window).
    // SAFETY: handle-only call with no move, resize, z-order or activation change.
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SET_WINDOW_POS_FLAGS(
                SWP_FRAMECHANGED.0
                    | SWP_NOMOVE.0
                    | SWP_NOSIZE.0
                    | SWP_NOZORDER.0
                    | SWP_NOACTIVATE.0,
            ),
        )
    };
    Ok(())
}

/// Rune sets the backdrop itself. Ask Windows to round this overlay only while
/// there is a material under it. A solid overlay draws its own rounded edge.
pub fn overlay_corners(name: &str) {
    use windows::Win32::Graphics::Dwm::{
        DWMSBT_AUTO, DWMSBT_MAINWINDOW, DWMSBT_TABBEDWINDOW, DWMSBT_TRANSIENTWINDOW,
        DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DEFAULT, DWMWCP_ROUND,
        DwmGetWindowAttribute,
    };
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, GetWindowThreadProcessId, WS_EX_TOOLWINDOW,
    };
    use windows::core::HSTRING;

    // Rune gives an overlay its name as title, but no HWND in its callbacks.
    // Only touch tool windows of the calling thread, even during a handover.
    let title = HSTRING::from(name);
    let mut after = None;
    // SAFETY: a live title and window handles returned by FindWindowExW. DWM
    // writes one DWM_SYSTEMBACKDROP_TYPE. Older builds refuse the attribute.
    unsafe {
        while let Ok(hwnd) = FindWindowExW(None, after, None, &title) {
            after = Some(hwnd);
            if GetWindowThreadProcessId(hwnd, None) != GetCurrentThreadId()
                || !WINDOW_EX_STYLE(GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32)
                    .contains(WS_EX_TOOLWINDOW)
            {
                continue;
            }
            let mut material = DWMSBT_AUTO;
            if DwmGetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                (&raw mut material).cast(),
                size_of_val(&material) as u32,
            )
            .is_err()
            {
                continue;
            }
            let preference = match material {
                DWMSBT_MAINWINDOW | DWMSBT_TABBEDWINDOW | DWMSBT_TRANSIENTWINDOW => DWMWCP_ROUND,
                _ => DWMWCP_DEFAULT,
            };
            let _ = set(
                Handle::from_hwnd(hwnd),
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &preference,
            );
        }
    }
}

/// Runs the window's frame through its whole client area, or keeps it out of it. Whatever is
/// see-through there then shows the material that DWM draws in the frame.
pub fn frame_inside(h: Handle, on: bool) -> Result<(), String> {
    let hwnd = h.hwnd();
    // Extend from the bottom by the client height and track `WM_SIZE` (`glass_proc`), keeping
    // the top margin at 0 so DWM never draws ghost caption buttons into the client area
    // on windows with `WS_SYSMENU`.
    // SAFETY: a live HWND of this thread; `glass_proc` keeps no data.
    let followed = unsafe {
        if on {
            SetWindowSubclass(hwnd, Some(glass_proc), GLASS_SUBCLASS, 0).as_bool()
        } else {
            let _ = RemoveWindowSubclass(hwnd, Some(glass_proc), GLASS_SUBCLASS);
            true
        }
    };
    if !followed {
        return Err("SetWindowSubclass failed".into());
    }
    extend(hwnd, glass(on, client_size(hwnd).1))
}

/// The frame's margins into a client area `height` pixels tall: none without a backdrop; with
/// one, the whole client area, measured from the bottom. The top margin stays 0: DWM draws its
/// own window buttons (`WS_SYSMENU`'s) in the frame's top band, and with the frame extended
/// all over (-1) that band is the whole client area, so under the app's own title bar they
/// showed through its see-through row, a few pixels off the app's buttons. A bottom band as
/// tall as the client area lets the material through the same pixels, and DWM draws no
/// buttons in it. Windows' own caption, when the app's bar is off, is frame and keeps them.
fn glass(on: bool, height: u32) -> Margins {
    Margins {
        left: 0,
        right: 0,
        top: 0,
        bottom: if on {
            i32::try_from(height).unwrap_or(i32::MAX)
        } else {
            0
        },
    }
}

/// Extends the window's frame by `margins` into its client area.
fn extend(hwnd: HWND, margins: Margins) -> Result<(), String> {
    // SAFETY: a live HWND and a MARGINS on the stack.
    unsafe { DwmExtendFrameIntoClientArea(hwnd, &margins) }
        .ok()
        .map_err(|e| e.message())
}

/// The subclass that keeps a backdrop's frame over the whole client area (`frame_inside`).
const GLASS_SUBCLASS: usize = 0xfea7_0012;

/// Extends the frame again to the client area's new height at each WM_SIZE (but a minimise's),
/// before the window handles it, so a window that grows shows the material in its new rows.
/// What GDI holds of the client area is cleared then: Windows keeps the old frame's pixels
/// where they were, and they show through as grey bars once the window is maximised or snapped.
unsafe extern "system" fn glass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_SIZE && wparam.0 as u32 != SIZE_MINIMIZED {
        let height = ((lparam.0 >> 16) & 0xffff) as u32;
        if let Err(e) = extend(hwnd, glass(true, height)) {
            log::warn!("backdrop: {e}");
        }
        // No client area, nothing to clear.
        let _ = fill(Handle::from_hwnd(hwnd), None);
    } else if msg == WM_NCDESTROY {
        // SAFETY: the window is going; the subclass holds nothing to free.
        let _ = unsafe { RemoveWindowSubclass(hwnd, Some(glass_proc), GLASS_SUBCLASS) };
    }
    // SAFETY: the arguments this subclass was called with.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// Puts `proc` on the window as its subclass `id`, with `data` boxed as the procedure's
/// `dwRefData`. The box's pointer; an error, with `data` dropped, if the subclass didn't go in.
///
/// # Safety
/// `hwnd` is a live window of this thread, and `proc` reads `dwRefData` as a `*const T` and
/// frees the box once it's done with it (at WM_NCDESTROY, or its owner's drop after removing
/// the subclass).
pub(crate) unsafe fn subclass<T>(
    hwnd: HWND,
    proc: SUBCLASSPROC,
    id: usize,
    data: T,
) -> Result<*mut T, String> {
    let data = Box::into_raw(Box::new(data));
    // SAFETY: the caller's contract; `data` stays valid until `proc` frees it.
    if unsafe { SetWindowSubclass(hwnd, proc, id, data as usize) }.as_bool() {
        Ok(data)
    } else {
        // SAFETY: never shared, the subclass wasn't installed.
        drop(unsafe { Box::from_raw(data) });
        Err("SetWindowSubclass failed".into())
    }
}

/// One DWM window attribute.
fn set<T>(h: Handle, attr: DWMWINDOWATTRIBUTE, value: &T) -> Result<(), String> {
    // SAFETY: a live HWND and a pointer to a value of the size given.
    unsafe {
        DwmSetWindowAttribute(
            h.hwnd(),
            attr,
            value as *const T as *const c_void,
            size_of::<T>() as u32,
        )
    }
    .map_err(|e| e.message())
}

/// A Win32 COLORREF (0x00BBGGRR).
fn colorref(c: Rgb) -> COLORREF {
    COLORREF(u32::from(c.red) | u32::from(c.green) << 8 | u32::from(c.blue) << 16)
}

const ICON_SUBCLASS: usize = 0xfea7_0015;

thread_local! {
    // Only the non-shared handles created by set_icon on this thread.
    static WINDOW_ICONS: RefCell<Vec<(HWND, HICON)>> = const { RefCell::new(Vec::new()) };
}

fn release_icons(hwnd: HWND, replaced: Option<HICON>, mut destroy: impl FnMut(HICON)) {
    WINDOW_ICONS.with_borrow_mut(|icons| {
        icons.retain(|&(owner, icon)| {
            if owner == hwnd && replaced.is_none_or(|old| old == icon) {
                destroy(icon);
                false
            } else {
                true
            }
        });
    });
}

fn destroy_icon(icon: HICON) {
    // SAFETY: release_icons selected an owned, non-shared icon after
    // replacement or final window destruction.
    let _ = unsafe { DestroyIcon(icon) };
}

unsafe extern "system" fn icon_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        // SAFETY: the window is going. Remove this callback before forwarding.
        let _ = unsafe { RemoveWindowSubclass(hwnd, Some(icon_proc), id) };
    }
    // SAFETY: the arguments this subclass was called with.
    let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    if msg == WM_NCDESTROY {
        release_icons(hwnd, None, destroy_icon);
    }
    result
}

/// Sets the title bar (small) and taskbar (big) icons, sized for `scale`, from the PNG
/// entries of `ico` (an `.ico` file's bytes). Call it again with the other drawing when the
/// taskbar's theme changes (`when_displays_change`).
pub fn set_icon(h: Handle, scale: f32, ico: &[u8]) -> Result<(), String> {
    let hwnd = h.hwnd();
    // SAFETY: install cleanup before publishing either icon, even if an
    // update later fails halfway. The same callback and ID update one slot.
    if !unsafe { SetWindowSubclass(hwnd, Some(icon_proc), ICON_SUBCLASS, 0) }.as_bool() {
        return Err("SetWindowSubclass for window icons failed".into());
    }
    for (which, base) in [(ICON_SMALL, 16.0), (ICON_BIG, 32.0)] {
        let px = (base * scale).round() as i32;
        let png = ico_entry(ico, px as u32).ok_or("no icon entry")?;
        // SAFETY: PNG icon bits (accepted since Vista); the icon lives as long as the window.
        let icon =
            unsafe { CreateIconFromResourceEx(png, true, 0x0003_0000, px, px, LR_DEFAULTCOLOR) }
                .map_err(|e| e.message())?;
        // SendMessage can re-enter the window procedure. Record ownership
        // first and hold no borrow across the call.
        WINDOW_ICONS.with_borrow_mut(|icons| icons.push((hwnd, icon)));
        // SAFETY: a live HWND; WM_SETICON takes the icon handle as LPARAM and returns the
        // one it replaces.
        let old = unsafe {
            SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(which as usize)),
                Some(LPARAM(icon.0 as isize)),
            )
        };
        if old.0 != 0 {
            release_icons(hwnd, Some(HICON(old.0 as *mut c_void)), destroy_icon);
        }
    }
    Ok(())
}

/// The subclass that watches theme changes (`when_colours_change`).
const COLOURS_SUBCLASS: usize = 0xfea7_0003;

/// What the colours subclass calls (`when_colours_change`).
struct Colours {
    changed: Box<dyn Fn()>,
    handled: Box<dyn Fn()>,
}

/// Calls `changed` when Windows' light/dark settings change (a WM_SETTINGCHANGE for
/// "ImmersiveColorSet"), before the window handles it, so the window icon can follow the
/// taskbar's theme. Calls `handled` after any WM_SETTINGCHANGE so the app can reapply
/// its own theme to caption buttons and system backdrops.
pub fn when_colours_change(
    h: Handle,
    changed: impl Fn() + 'static,
    handled: impl Fn() + 'static,
) -> Result<(), String> {
    let data = Colours {
        changed: Box::new(changed),
        handled: Box::new(handled),
    };
    // SAFETY: a live HWND on this thread; `colours_proc` reads its data as `Colours` and
    // frees it at WM_NCDESTROY.
    unsafe { subclass(h.hwnd(), Some(colours_proc), COLOURS_SUBCLASS, data) }?;
    Ok(())
}

unsafe extern "system" fn colours_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    if msg == WM_SETTINGCHANGE {
        // SAFETY: `data` is the box from `when_colours_change`, alive until WM_NCDESTROY.
        let colours = unsafe { &*(data as *const Colours) };
        // SAFETY: for WM_SETTINGCHANGE, LPARAM is null or a NUL-terminated UTF-16 string.
        if unsafe { is_colour_set(lparam) } {
            (colours.changed)();
        }
        // SAFETY: the arguments this subclass was called with.
        let handled = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
        (colours.handled)();
        return handled;
    } else if msg == WM_NCDESTROY {
        // SAFETY: the window is going; nothing calls this subclass with `data` again.
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(colours_proc), COLOURS_SUBCLASS);
            drop(Box::from_raw(data as *mut Colours));
        }
    }
    // SAFETY: the arguments this subclass was called with.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// The subclass that watches the displays (`when_displays_change`).
const DISPLAYS_SUBCLASS: usize = 0xfea7_0004;

type Changed = Box<dyn Fn()>;

/// Calls `changed` after something that may change the displays' scale: the window's own
/// scale (WM_DPICHANGED), a display added, removed or resized (WM_DISPLAYCHANGE), or a
/// setting (WM_SETTINGCHANGE, which a new scale on the primary display sends), so the tray
/// icon can be drawn for its new size. `changed` should be cheap when nothing changed.
pub fn when_displays_change(h: Handle, changed: impl Fn() + 'static) -> Result<(), String> {
    let data = Box::new(changed) as Changed;
    // SAFETY: a live HWND on this thread; `displays_proc` reads its data as this and frees
    // it at WM_NCDESTROY.
    unsafe { subclass(h.hwnd(), Some(displays_proc), DISPLAYS_SUBCLASS, data) }?;
    Ok(())
}

unsafe extern "system" fn displays_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        // SAFETY: the window is going; nothing calls this subclass with `data` again.
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(displays_proc), DISPLAYS_SUBCLASS);
            drop(Box::from_raw(data as *mut Changed));
        }
        // SAFETY: the arguments this subclass was called with.
        return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    }
    // The window handles the message first, then the icon follows.
    // SAFETY: the arguments this subclass was called with.
    let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    if matches!(msg, WM_DPICHANGED | WM_DISPLAYCHANGE | WM_SETTINGCHANGE) {
        // SAFETY: `data` is the box from `when_displays_change`, alive until WM_NCDESTROY.
        let changed = unsafe { &*(data as *const Changed) };
        changed();
    }
    result
}

/// Whether a WM_SETTINGCHANGE's LPARAM names "ImmersiveColorSet".
///
/// # Safety
/// `lparam` is null or points to a NUL-terminated UTF-16 string.
unsafe fn is_colour_set(lparam: LPARAM) -> bool {
    if lparam.0 == 0 {
        return false;
    }
    let name = windows::core::PCWSTR(lparam.0 as *const u16);
    let want = windows::core::w!("ImmersiveColorSet");
    // SAFETY: the caller's contract; `w!` is a NUL-terminated static.
    unsafe { name.as_wide() == want.as_wide() }
}

/// Restores a minimised window and brings it to the front. WM_SYSCOMMAND preserves the
/// normal restore animation and returns a previously maximised window to that state.
pub fn bring_forward(h: Handle) {
    // SAFETY: handle-only calls; a stale handle makes them fail, nothing is dereferenced.
    unsafe {
        if IsIconic(h.hwnd()).as_bool() {
            SendMessageW(
                h.hwnd(),
                WM_SYSCOMMAND,
                Some(WPARAM(SC_RESTORE as usize)),
                None,
            );
        }
        let _ = SetForegroundWindow(h.hwnd());
    }
}

/// Minimises the window through WM_SYSCOMMAND, preserving the normal minimise animation.
pub fn minimise(h: Handle) {
    // SAFETY: a handle-only message; a stale handle makes it fail.
    unsafe {
        SendMessageW(
            h.hwnd(),
            WM_SYSCOMMAND,
            Some(WPARAM(SC_MINIMIZE as usize)),
            None,
        );
    }
}

/// The subclass that watches presses (`when_pressed`).
const PRESSED_SUBCLASS: usize = 0xfea7_0007;

/// Whether an activation by a press came since the last press, and the callback, for
/// `pressed_proc`.
type Pressed = (Cell<bool>, Box<dyn Fn(bool)>);

/// Calls `pressed(from_behind)` each time a mouse button, a finger or a pen goes down in the
/// window: `from_behind` when that press is what activates it (Windows sends an inactive
/// window WM_MOUSEACTIVATE, or WM_POINTERACTIVATE for touch and pen, just before the press
/// reaches it). By the time the press arrives, the window is already in front either way.
pub fn when_pressed(h: Handle, pressed: impl Fn(bool) + 'static) -> Result<(), String> {
    let data = (Cell::new(false), Box::new(pressed) as Box<dyn Fn(bool)>);
    // SAFETY: a live HWND on this thread; `pressed_proc` reads its data as this and frees
    // it at WM_NCDESTROY.
    unsafe { subclass(h.hwnd(), Some(pressed_proc), PRESSED_SUBCLASS, data) }?;
    Ok(())
}

unsafe extern "system" fn pressed_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        // SAFETY: the window is going; nothing calls this subclass with `data` again.
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(pressed_proc), PRESSED_SUBCLASS);
            drop(Box::from_raw(data as *mut Pressed));
        }
    } else if matches!(msg, WM_MOUSEACTIVATE | WM_POINTERACTIVATE) {
        // SAFETY: `data` is the box from `when_pressed`, alive until WM_NCDESTROY.
        let (activating, _) = unsafe { &*(data as *const Pressed) };
        activating.set(true);
    } else if matches!(
        msg,
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN | WM_POINTERDOWN
    ) {
        // SAFETY: `data` is the box from `when_pressed`, alive until WM_NCDESTROY.
        let (activating, pressed) = unsafe { &*(data as *const Pressed) };
        pressed(activating.take());
    }
    // SAFETY: the arguments this subclass was called with.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// The window in front (`GetForegroundWindow`) and its class, or `None` while no window is
/// in front, as for a moment while Windows switches.
pub fn foreground() -> Option<Foreground> {
    // SAFETY: no preconditions; it returns null when no window is in front.
    let h = unsafe { GetForegroundWindow() };
    if h.is_invalid() {
        return None;
    }
    Some(Foreground {
        window: Handle::from_hwnd(h),
        class: class_of(h),
    })
}

/// A point on the screen the user is working on (physical pixels), for a window to open
/// there: the centre of the window in front, else the pointer.
pub fn active_point() -> Option<(i32, i32)> {
    // SAFETY: no preconditions; null when no window is in front.
    let front = unsafe { GetForegroundWindow() };
    let mut r = RECT::default();
    // SAFETY: a window handle (a null or stale one fails) and an out-parameter.
    if !front.is_invalid() && unsafe { GetWindowRect(front, &mut r) }.is_ok() {
        return Some(((r.left + r.right) / 2, (r.top + r.bottom) / 2));
    }
    pointer()
}

/// Where the pointer is on screen (physical pixels).
pub fn pointer() -> Option<(i32, i32)> {
    let mut p = POINT::default();
    // SAFETY: an out-parameter.
    unsafe { GetCursorPos(&mut p) }.ok()?;
    Some((p.x, p.y))
}

/// A window's class, as `GetClassNameW` gives it; empty for no window or a stale handle.
fn class_of(h: HWND) -> String {
    let mut name = [0u16; 256];
    // SAFETY: a window handle and a buffer of the length the slice gives; a null or stale
    // handle makes it return 0.
    let len = unsafe { GetClassNameW(h, &mut name) };
    let len = usize::try_from(len).unwrap_or(0).min(name.len());
    String::from_utf16_lossy(&name[..len])
}

thread_local! {
    /// What `press_hook` tells of each press, while a `PressWatch` lives on this thread.
    static ON_PRESS: Cell<Option<fn(&str)>> = const { Cell::new(None) };
}

/// The low-level mouse hook `watch_presses` installed; dropping it removes the hook.
pub struct PressWatch(HHOOK);

impl Drop for PressWatch {
    fn drop(&mut self) {
        ON_PRESS.set(None);
        // SAFETY: the hook `watch_presses` installed on this thread, removed once, here.
        let _ = unsafe { UnhookWindowsHookEx(self.0) };
    }
}

/// Calls `on_press(class)` each time a mouse button goes down anywhere on screen, with the
/// class of the top-level window under it (a touch or pen tap may never reach the hook), until the returned watch is dropped. One watch at a time per thread, on
/// a thread that pumps messages (the UI thread): Windows calls the hook from its message
/// loop, before the press reaches the window, and waits for it, so `on_press` must be quick.
pub fn watch_presses(on_press: fn(&str)) -> Result<PressWatch, String> {
    // SAFETY: no preconditions; null asks for the exe's own module.
    let module = unsafe { GetModuleHandleW(None) }.map_err(|e| format!("module: {e}"))?;
    // SAFETY: `press_hook` has the hook procedure's signature and lives as long as the exe.
    let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(press_hook), Some(module.into()), 0) }
        .map_err(|e| format!("SetWindowsHookExW: {e}"))?;
    ON_PRESS.set(Some(on_press));
    Ok(PressWatch(hook))
}

unsafe extern "system" fn press_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let down = matches!(
        u32::try_from(wparam.0),
        Ok(WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN)
    );
    if let (true, Ok(HC_ACTION), Some(on_press)) = (down, u32::try_from(code), ON_PRESS.get()) {
        // SAFETY: for HC_ACTION, `lparam` points at this event's MSLLHOOKSTRUCT.
        let at = unsafe { (*(lparam.0 as *const MSLLHOOKSTRUCT)).pt };
        // SAFETY: plain lookups; no window under the point gives null, whose class is empty.
        let root = unsafe { GetAncestor(WindowFromPoint(at), GA_ROOT) };
        on_press(&class_of(root));
    }
    // SAFETY: the arguments this hook was called with.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Whether the window is minimised (hidden or not).
pub fn is_minimised(h: Handle) -> bool {
    // SAFETY: a handle-only call; a stale handle reads as not minimised.
    unsafe { IsIconic(h.hwnd()) }.as_bool()
}

fn placement(hwnd: HWND) -> windows::core::Result<WINDOWPLACEMENT> {
    let mut p = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: a live window and an initialised placement buffer.
    unsafe { GetWindowPlacement(hwnd, &mut p) }?;
    Ok(p)
}

/// The frame Windows draws round a titled, resizable window's client area at `scale` (the
/// borders, invisible ones included, and the title bar): left, top, right, bottom, in
/// physical pixels. Returns None if the size is unavailable. A fixed-size window has
/// a thinner frame.
pub fn frame_insets(scale: f32) -> ScreenRect {
    let mut r = RECT::default();
    let dpi = (scale * 96.0).round() as u32;
    // SAFETY: an in-out rectangle; the styles are plain flags.
    match unsafe {
        AdjustWindowRectExForDpi(&mut r, WS_OVERLAPPEDWINDOW, false, WINDOW_EX_STYLE(0), dpi)
    } {
        Ok(()) => (-r.left, -r.top, r.right, r.bottom),
        Err(_) => (0, 0, 0, 0),
    }
}

/// The work area (the screen less the taskbar) of the monitor nearest to a point, and that
/// monitor's scale factor, both in physical pixels.
pub fn work_area_at(x: i32, y: i32) -> Option<(ScreenRect, f32)> {
    // SAFETY: MonitorFromPoint has no preconditions; NEAREST always returns a monitor.
    let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    monitor_of(monitor).map(|m| (m.work, m.scale))
}

/// Every monitor there is now, with its work area and scale.
pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn each(
        monitor: HMONITOR,
        _dc: HDC,
        _clip: *mut RECT,
        found: LPARAM,
    ) -> windows::core::BOOL {
        // SAFETY: `found` is the list `monitors` passed, alive for the whole enumeration.
        let found = unsafe { &mut *(found.0 as *mut Vec<Monitor>) };
        found.extend(monitor_of(monitor));
        true.into()
    }
    let mut found: Vec<Monitor> = Vec::new();
    // SAFETY: the whole virtual screen (no DC, no clip); the callback gets `found`, which
    // outlives the call.
    let _ = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(each),
            LPARAM(&mut found as *mut Vec<Monitor> as isize),
        )
    };
    found
}

/// A monitor's rectangle, work area and scale.
fn monitor_of(monitor: HMONITOR) -> Option<Monitor> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: a monitor handle and a MONITORINFO with its size filled in.
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return None;
    }
    let (mut dpi_x, mut dpi_y) = (96, 96);
    // SAFETY: a monitor handle and two out-parameters.
    let scale =
        match unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) } {
            Ok(()) => dpi_x as f32 / 96.0,
            Err(_) => 1.0,
        };
    let rect = |r: RECT| (r.left, r.top, r.right, r.bottom);
    Some(Monitor {
        rect: rect(info.rcMonitor),
        work: rect(info.rcWork),
        scale,
        primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
    })
}

/// The size of the window's client area, physical pixels; zero for a stale handle.
fn client_size(hwnd: HWND) -> (u32, u32) {
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
    let mut r = RECT::default();
    // SAFETY: a handle and an out-parameter; a stale handle fails and leaves it empty.
    let _ = unsafe { GetClientRect(hwnd, &mut r) };
    let side = |a: i32, b: i32| u32::try_from(b - a).unwrap_or(0);
    (side(r.left, r.right), side(r.top, r.bottom))
}

/// Paints the window's client area `colour` with GDI, into the bitmap Windows shows of it
/// while no GPU surface covers it: a window back on screen whose surface went while it was
/// hidden shows this, not black, until its first frame. A GPU surface still there covers it,
/// but only where its frame is opaque: on a system backdrop the frame is see-through and DWM
/// composes it over this bitmap, so there it's cleared instead (`None`), to transparent black.
/// GDI writes every pixel's alpha as 0, which DWM reads as premultiplied over the backdrop:
/// black is the one colour that adds nothing.
pub fn fill(h: Handle, colour: Option<Rgb>) -> Result<(), String> {
    use windows::Win32::Graphics::Gdi::{
        BLACK_BRUSH, CreateSolidBrush, DeleteObject, FillRect, GetDC, GetStockObject, HBRUSH,
        ReleaseDC,
    };
    let hwnd = h.hwnd();
    let (width, height) = client_size(hwnd);
    if width == 0 || height == 0 {
        return Err("no client area".into());
    }
    let rect = RECT {
        right: width as i32,
        bottom: height as i32,
        ..Default::default()
    };
    // SAFETY: a live HWND's own DC, released below; a brush made here is deleted here, a
    // stock one isn't.
    unsafe {
        let dc = GetDC(Some(hwnd));
        if dc.is_invalid() {
            return Err("GetDC failed".into());
        }
        let filled = match colour {
            Some(colour) => {
                let brush = CreateSolidBrush(colorref(colour));
                let filled = FillRect(dc, &rect, brush) != 0;
                let _ = DeleteObject(brush.into());
                filled
            }
            None => FillRect(dc, &rect, HBRUSH(GetStockObject(BLACK_BRUSH).0)) != 0,
        };
        ReleaseDC(Some(hwnd), dc);
        if filled {
            Ok(())
        } else {
            Err("FillRect failed".into())
        }
    }
}

/// Hides the window from the screen while Windows still counts it shown (DWM's cloak), or
/// shows it again: what it draws meanwhile is kept, and appears with it.
pub fn cloak(h: Handle, cloaked: bool) -> Result<(), String> {
    use windows::Win32::Graphics::Dwm::DWMWA_CLOAK;
    set(h, DWMWA_CLOAK, &windows::core::BOOL::from(cloaked))
}

/// The primary taskbar, where the notification area and its hidden icons' flyout are: its
/// edge and its rectangle (where it shows, also while it's hidden away).
pub fn taskbar() -> Option<Taskbar> {
    let mut data = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    // SAFETY: an APPBARDATA with its size filled in, which the shell fills.
    if unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut data) } == 0 {
        return None;
    }
    let edge = match data.uEdge {
        ABE_LEFT => Edge::Left,
        ABE_TOP => Edge::Top,
        ABE_RIGHT => Edge::Right,
        _ => Edge::Bottom,
    };
    let r = data.rc;
    Some(Taskbar {
        edge,
        rect: (r.left, r.top, r.right, r.bottom),
    })
}

/// Windows' "Animation effects" setting (Settings > Accessibility > Visual effects).
pub fn animations_enabled() -> bool {
    let mut on = windows::core::BOOL(1);
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut on as *mut _ as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_err() || on.as_bool()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_close_that_waits_is_seen_before_its_window_goes() {
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP};
        use windows::core::w;
        // SAFETY: a window of this thread that is never shown.
        unsafe {
            let (style, name) = (WINDOW_EX_STYLE(0), w!("STATIC"));
            let w = CreateWindowExW(
                style, name, None, WS_POPUP, 0, 0, 1, 1, None, None, None, None,
            )
            .unwrap();
            let h = Handle::from_hwnd(w);
            assert!(!close_waits(h));
            let post = |command: u32| {
                PostMessageW(Some(w), WM_SYSCOMMAND, WPARAM(command as usize), LPARAM(0)).unwrap();
            };
            post(SC_RESTORE);
            assert!(!close_waits(h));
            close(h);
            // Asking leaves it there.
            assert!(close_waits(h) && close_waits(h));
            let _ = PeekMessageW(&mut MSG::default(), Some(w), WM_CLOSE, WM_CLOSE, PM_REMOVE);
            // The title bar's own, behind another command.
            post(SC_RESTORE);
            post(SC_CLOSE);
            assert!(close_waits(h));
            DestroyWindow(w).unwrap();
        }
    }

    #[test]
    fn a_window_shows_once_under_the_one_that_was_over_it() {
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, SWP_HIDEWINDOW, WS_POPUP,
        };
        use windows::core::w;
        // SAFETY: windows of this thread that are never shown; the message's WINDOWPOS outlives
        // the call.
        unsafe {
            let make = || {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("STATIC"),
                    None,
                    WS_POPUP,
                    0,
                    0,
                    1,
                    1,
                    None,
                    None,
                    None,
                    None,
                )
                .unwrap()
            };
            let (window, above) = (make(), make());
            let asks = |flags| {
                let mut pos = WINDOWPOS {
                    hwnd: window,
                    flags,
                    ..Default::default()
                };
                let at = LPARAM(&raw mut pos as isize);
                SendMessageW(window, WM_WINDOWPOSCHANGING, None, Some(at));
                pos.hwndInsertAfter
            };
            show_under(Handle::from_hwnd(window), Handle::from_hwnd(above)).unwrap();
            assert_eq!(asks(SWP_HIDEWINDOW), HWND::default());
            assert_eq!(asks(SWP_SHOWWINDOW), above);
            // Later it shows as any other window.
            assert_eq!(asks(SWP_SHOWWINDOW), HWND::default());

            show_under(Handle::from_hwnd(window), Handle::from_hwnd(above)).unwrap();
            DestroyWindow(above).unwrap();
            assert_eq!(asks(SWP_SHOWWINDOW), HWND::default());
            DestroyWindow(window).unwrap();
        }
    }

    #[test]
    fn window_icons_release_only_owned_handles_across_recreation() {
        // Synthetic handles stay inside the ownership table and never reach Win32.
        let window = HWND(std::ptr::without_provenance_mut(1));
        let other = HWND(std::ptr::without_provenance_mut(2));
        let icon = |id| HICON(std::ptr::without_provenance_mut(id));
        let mut released = Vec::new();
        WINDOW_ICONS.with_borrow_mut(|icons| icons.push((other, icon(3))));
        for id in [10, 20, 30] {
            WINDOW_ICONS.with_borrow_mut(|icons| {
                icons.extend([(window, icon(id)), (window, icon(id + 1))]);
            });
            // Leave stock icons and handles owned by a different HWND alone.
            for old in [icon(4), icon(3)] {
                release_icons(window, Some(old), |i| released.push(i));
            }
            assert!(released.is_empty());
            // A scale change replaces the small icon before the window closes.
            WINDOW_ICONS.with_borrow_mut(|icons| icons.push((window, icon(id + 2))));
            release_icons(window, Some(icon(id)), |i| released.push(i));
            assert_eq!(released, [icon(id)]);
            release_icons(window, None, |i| released.push(i));
            release_icons(window, None, |i| released.push(i));
            assert_eq!(released, [icon(id), icon(id + 1), icon(id + 2)]);
            released.clear();
        }
        release_icons(other, None, |i| released.push(i));
        assert_eq!(released, [icon(3)]);
        WINDOW_ICONS.with_borrow(|icons| assert!(icons.is_empty()));
    }

    #[test]
    fn a_backdrop_extends_the_frame_from_the_bottom_never_the_caption_band() {
        let none = Margins {
            left: 0,
            right: 0,
            top: 0,
            bottom: 0,
        };
        // Solid: the frame stays out of the client area, as before backdrops.
        assert_eq!(glass(false, 900), none);
        // A backdrop: the whole client area, restored or maximised, and no top band, where DWM
        // would draw its window buttons under the app's.
        for height in [1, 640, 1392, 2160] {
            let m = glass(true, height);
            assert_eq!(
                m,
                Margins {
                    bottom: height as i32,
                    ..none
                },
                "{height}"
            );
        }
        assert_eq!(glass(true, u32::MAX).bottom, i32::MAX);
    }

    #[test]
    fn only_the_popup_asks_for_round_corners_while_it_has_a_backdrop() {
        use windows::Win32::Graphics::Dwm::{
            DWM_WINDOW_CORNER_PREFERENCE, DWMSBT_AUTO, DWMSBT_MAINWINDOW, DWMSBT_NONE,
            DWMSBT_TABBEDWINDOW, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE,
            DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DEFAULT, DWMWCP_ROUND, DwmGetWindowAttribute,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_EX_TOOLWINDOW, WS_POPUP,
        };
        use windows::core::w;

        if !crate::supports(crate::Feature::Backdrop) {
            return;
        }
        // SAFETY: two windows of this thread, never shown. The attribute writes
        // one corner preference into a buffer of that type.
        unsafe {
            let make = |style| {
                CreateWindowExW(
                    style,
                    w!("STATIC"),
                    w!("featherplay corners test"),
                    WS_POPUP,
                    0,
                    0,
                    160,
                    80,
                    None,
                    None,
                    None,
                    None,
                )
                .unwrap()
            };
            let popup = make(WS_EX_TOOLWINDOW);
            let other = make(WINDOW_EX_STYLE(0));
            let corners = |hwnd| {
                let mut value = DWM_WINDOW_CORNER_PREFERENCE::default();
                DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    (&raw mut value).cast(),
                    size_of_val(&value) as u32,
                )
                .unwrap();
                value
            };
            let material = |hwnd, kind| {
                set(Handle::from_hwnd(hwnd), DWMWA_SYSTEMBACKDROP_TYPE, &kind).unwrap();
            };
            material(other, DWMSBT_MAINWINDOW);
            for (kind, want) in [
                (DWMSBT_TRANSIENTWINDOW, DWMWCP_ROUND),
                (DWMSBT_NONE, DWMWCP_DEFAULT),
                (DWMSBT_MAINWINDOW, DWMWCP_ROUND),
                (DWMSBT_TABBEDWINDOW, DWMWCP_ROUND),
                (DWMSBT_AUTO, DWMWCP_DEFAULT),
            ] {
                material(popup, kind);
                overlay_corners("featherplay corners test");
                assert_eq!(corners(popup), want, "{kind:?}");
                assert_eq!(corners(other), DWMWCP_DEFAULT);
            }
            DestroyWindow(popup).unwrap();
            DestroyWindow(other).unwrap();
        }
    }

    #[test]
    fn a_new_size_leaves_nothing_of_the_old_frame_under_a_backdrop() {
        use windows::Win32::Foundation::COLORREF;
        use windows::Win32::Graphics::Gdi::{CLR_INVALID, GetDC, GetPixel, ReleaseDC};
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, LWA_ALPHA, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
            SWP_NOZORDER, SetLayeredWindowAttributes, ShowWindow, WS_EX_LAYERED, WS_EX_NOACTIVATE,
            WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
        };
        use windows::core::w;
        let grey = Rgb {
            red: 148,
            green: 148,
            blue: 148,
        };
        // Nothing can be read of a window that is hidden or off the screen.
        // SAFETY: a window of this thread that nobody sees or can press, with its own DC.
        unsafe {
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
                w!("STATIC"),
                None,
                WS_POPUP,
                0,
                0,
                200,
                200,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            SetLayeredWindowAttributes(window, COLORREF(0), 0, LWA_ALPHA).unwrap();
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            let h = Handle::from_hwnd(window);
            let at = |x, y| {
                let dc = GetDC(Some(window));
                let colour = GetPixel(dc, x, y).0;
                ReleaseDC(Some(window), dc);
                assert_ne!(colour, CLR_INVALID);
                colour
            };
            let size = |side| {
                let flags = SWP_NOACTIVATE | SWP_NOZORDER;
                SetWindowPos(window, None, 0, 0, side, side, flags).unwrap();
            };
            for (backdrop, left) in [(false, 0x0094_9494), (true, 0)] {
                size(200);
                frame_inside(h, backdrop).unwrap();
                fill(h, Some(grey)).unwrap();
                assert_eq!(at(20, 20), 0x0094_9494);
                size(300);
                assert_eq!(at(20, 20), left, "{backdrop}");
            }
            DestroyWindow(window).unwrap();
        }
    }

    #[test]
    fn colorref_is_bgr() {
        assert_eq!(
            colorref(Rgb {
                red: 0x12,
                green: 0x34,
                blue: 0x56
            })
            .0,
            0x0056_3412
        );
    }

    #[test]
    fn a_press_right_after_a_mouse_or_pointer_activation_is_from_behind() {
        use std::rc::Rc;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_OVERLAPPED,
        };
        use windows::core::w;

        // A window of the system's static class, never shown.
        // SAFETY: a system class and static strings.
        let h = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!(""),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
        }
        .expect("window");
        let seen = Rc::new(RefCell::new(Vec::new()));
        let s = seen.clone();
        when_pressed(Handle::from_hwnd(h), move |from_behind| {
            s.borrow_mut().push(from_behind);
        })
        .expect("subclass");
        let send = |msg| {
            // SAFETY: a live window of this thread; these messages carry no pointers.
            unsafe { SendMessageW(h, msg, None, None) };
        };

        send(WM_MOUSEACTIVATE);
        send(WM_LBUTTONDOWN);
        send(WM_LBUTTONDOWN);
        send(WM_POINTERACTIVATE);
        send(WM_POINTERDOWN);
        send(WM_RBUTTONDOWN);
        send(WM_MOUSEACTIVATE);
        send(WM_XBUTTONDOWN);
        send(WM_MBUTTONDOWN);
        assert_eq!(*seen.borrow(), [true, false, true, false, true, false]);

        // SAFETY: the window made above, on this thread.
        unsafe { DestroyWindow(h) }.expect("destroy");
        assert_eq!(
            Rc::strong_count(&seen),
            1,
            "the subclass outlived its window"
        );
    }

    #[test]
    fn the_app_mode_is_set_again_after_the_window_handles_any_setting_change() {
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, WINDOW_EX_STYLE,
            WNDCLASSW, WS_OVERLAPPED,
        };
        use windows::core::w;

        thread_local! {
            static SEEN: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
        }
        unsafe extern "system" fn window_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            if msg == WM_SETTINGCHANGE {
                SEEN.with_borrow_mut(|s| s.push("window"));
            }
            // SAFETY: the arguments the window procedure was called with.
            unsafe { DefWindowProcW(h, msg, w, l) }
        }
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            lpszClassName: w!("featherplay-colours-test"),
            ..Default::default()
        };
        // SAFETY: a filled-in class with a static name; registering it twice fails harmlessly.
        unsafe { RegisterClassW(&class) };
        // SAFETY: the class above and static strings; never shown.
        let h = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("featherplay-colours-test"),
                w!(""),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
        }
        .expect("window");
        when_colours_change(
            Handle::from_hwnd(h),
            || SEEN.with_borrow_mut(|s| s.push("changed")),
            || SEEN.with_borrow_mut(|s| s.push("handled")),
        )
        .expect("subclass");
        let colour_set = "ImmersiveColorSet"
            .encode_utf16()
            .chain([0])
            .collect::<Vec<u16>>();
        for name in [LPARAM(colour_set.as_ptr() as isize), LPARAM(0)] {
            // SAFETY: a live window of this thread; LPARAM is a NUL-terminated string or null.
            unsafe { SendMessageW(h, WM_SETTINGCHANGE, None, Some(name)) };
        }
        assert_eq!(
            SEEN.take(),
            ["changed", "window", "handled", "window", "handled"]
        );
        // SAFETY: the window made above, on this thread.
        unsafe { DestroyWindow(h) }.expect("destroy");
    }

    #[test]
    fn only_immersive_colour_set_is_a_colour_change() {
        let name = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let set = name("ImmersiveColorSet");
        let other = name("Environment");
        // SAFETY: NUL-terminated UTF-16 strings, and null.
        unsafe {
            assert!(is_colour_set(LPARAM(set.as_ptr() as isize)));
            assert!(!is_colour_set(LPARAM(other.as_ptr() as isize)));
            assert!(!is_colour_set(LPARAM(0)));
        }
    }
}
