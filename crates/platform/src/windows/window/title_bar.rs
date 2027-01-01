//! The window's own title bar: the app draws it at the client area's top, and Windows still
//! owns the window. The caption goes from the frame (`WM_NCCALCSIZE`; the borders, the corners,
//! the shadow and the resize edges stay Windows'), and the hit test (`WM_NCHITTEST`) says what
//! each point of the app's bar is: the free space drags the window (double-click, the window
//! menu and Aero Snap come with it), the top band resizes it, and the window buttons are
//! Windows' own buttons to it, the maximise one showing Snap layouts. Their pointer messages
//! then come as non-client ones, which the subclass turns into the hover and press the app
//! draws, and the click into the system command.
//!
//! Mica later is the system backdrop and a see-through ground on top of this; nothing more
//! of the frame.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::OnceLock;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_NCRENDERING_ENABLED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, FillRect, GetDC, GetMonitorInfoW, GetStockObject, HBRUSH,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, ReleaseDC, ScreenToClient,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::Shell::{
    ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_GETAUTOHIDEBAREX, APPBARDATA, DefSubclassProc,
    RemoveWindowSubclass, SHAppBarMessage,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnableMenuItem, GWL_STYLE, GetClientRect, GetForegroundWindow, GetSystemMenu,
    GetWindowLongPtrW, HTCAPTION, HTCLIENT, HTCLOSE, HTMAXBUTTON, HTMINBUTTON, HTTOP, IsIconic,
    IsWindowVisible, IsZoomed, MF_BYCOMMAND, MF_ENABLED, MF_GRAYED, MINMAXINFO, NCCALCSIZE_PARAMS,
    PostMessageW, RegisterWindowMessageW, SC_CLOSE, SC_MAXIMIZE, SC_MINIMIZE, SC_MOVE, SC_RESTORE,
    SC_SIZE, SET_WINDOW_POS_FLAGS, SIZE_MAXIMIZED, SIZE_MINIMIZED, SW_HIDE, SW_SHOWMINNOACTIVE,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SendMessageW,
    SetWindowPlacement, SetWindowPos, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WA_INACTIVE,
    WINDOWPLACEMENT, WINDOWPOS, WM_ACTIVATE, WM_DPICHANGED, WM_DWMNCRENDERINGCHANGED,
    WM_GETDPISCALEDSIZE, WM_GETMINMAXINFO, WM_MOUSEMOVE, WM_NCCALCSIZE, WM_NCDESTROY, WM_NCHITTEST,
    WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMOUSELEAVE, WM_NCMOUSEMOVE,
    WM_NCPAINT, WM_NCRBUTTONUP, WM_SETTINGCHANGE, WM_SIZE, WM_SYSCOLORCHANGE, WM_SYSCOMMAND,
    WM_WINDOWPOSCHANGING, WS_CAPTION,
};
use windows::core::BOOL;

use super::Handle;
use crate::common::window::{CaptionButton, Contrast, Rgb, TitleBar, TitleHit, title_hit};

/// The subclass that draws no caption (`own_title_bar`).
const TITLE_SUBCLASS: usize = 0xfea7_0011;

/// How tall the band along the top that still resizes the window is, at 100 %.
const EDGE: u32 = 4;
/// How far a maximised window's client area keeps off an edge with an auto-hidden taskbar,
/// so the pointer there still brings the taskbar up.
const AUTOHIDE_GAP: i32 = 2;

/// What the app draws of the window buttons and the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptionState {
    /// The button under the pointer.
    pub hover: Option<CaptionButton>,
    /// The button pressed, until the button goes up.
    pub pressed: Option<CaptionButton>,
    /// The window is the active one; inactive, the name and the buttons fade.
    pub active: bool,
    /// Maximised: the maximise button shows Restore.
    pub maximised: bool,
}

/// What the subclass keeps.
struct Own {
    /// The app draws the title bar; off, it's Windows' own again.
    on: Cell<bool>,
    /// The bar's logical height, used with the window's DPI to skip `bar` for points below it.
    bar_height: f32,
    /// Conservative upper bound of the bar's height in physical pixels for the current DPI.
    bar_height_px: Cell<i32>,
    /// DWM has stopped composing the frame and has not yet announced its return.
    uncomposed: Cell<bool>,
    /// Scale of the restore rectangle before Windows reports the next DPI.
    dpi: Cell<u32>,
    /// Windows' proposed bounds during a synchronous change of scale.
    dpi_rect: Rc<Cell<Option<RECT>>>,
    bar: Box<dyn Fn() -> TitleBar>,
    changed: Box<dyn Fn(CaptionState)>,
    state: Cell<CaptionState>,
    /// A `WM_NCMOUSELEAVE` was asked for and hasn't come.
    tracking: Cell<bool>,
}

impl Own {
    fn update(&self, f: impl FnOnce(&mut CaptionState)) {
        let mut s = self.state.get();
        f(&mut s);
        if s != self.state.get() {
            self.state.set(s);
            (self.changed)(s);
        }
    }
}

/// Conservative physical pixel height of a logical `bar_height` at `dpi` (0 falls back to 96).
fn height_for_dpi(logical: f32, dpi: u32) -> i32 {
    if !logical.is_finite() || logical <= 0.0 {
        return 0;
    }
    let scale = if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 };
    (logical * scale).ceil() as i32
}

/// Lets the app draw the window's title bar while `on`: the caption leaves the frame, and
/// `bar` (asked on hit tests inside `bar_height`, physical pixels) says where the controls and
/// the window buttons are in the app's bar. `bar_height` is the bar's height in logical pixels,
/// scaled with the window's DPI so `WM_NCHITTEST` below the bar returns `HTCLIENT` without
/// calling `bar`. `changed` hears the buttons' hover and press, and whether the
/// window is active and maximised, as they change (from the window procedure: keep it short).
/// Off, the window keeps Windows' title bar until `set_own_title_bar` turns it on.
pub fn own_title_bar(
    h: Handle,
    on: bool,
    bar_height: f32,
    bar: impl Fn() -> TitleBar + 'static,
    changed: impl Fn(CaptionState) + 'static,
) -> Result<(), String> {
    let hwnd = h.hwnd();
    // SAFETY: handle-only reads.
    let (active, maximised, dpi) = unsafe {
        (
            GetForegroundWindow() == hwnd,
            IsZoomed(hwnd).as_bool(),
            GetDpiForWindow(hwnd),
        )
    };
    let state = CaptionState {
        hover: None,
        pressed: None,
        active,
        maximised,
    };
    let own = Own {
        on: Cell::new(on),
        bar_height,
        bar_height_px: Cell::new(height_for_dpi(bar_height, dpi)),
        uncomposed: Cell::new(false),
        dpi: Cell::new(dpi),
        dpi_rect: Rc::default(),
        bar: Box::new(bar),
        changed: Box::new(changed),
        state: Cell::new(state),
        tracking: Cell::new(false),
    };
    // SAFETY: a live HWND on this thread; `title_proc` reads its data as `Own` and frees it at
    // WM_NCDESTROY.
    let data = unsafe { super::subclass(hwnd, Some(title_proc), TITLE_SUBCLASS, own) }?;
    // SAFETY: just installed, alive until WM_NCDESTROY.
    (unsafe { &*data }.changed)(state);
    if on {
        frame_changed(h)?;
    }
    Ok(())
}

/// Turns the app's own title bar on or off in a window `own_title_bar` set up: the window
/// keeps its place and outer size, and its client area grows over the caption or gives it
/// back.
pub fn set_own_title_bar(h: Handle, on: bool) -> Result<(), String> {
    let msg = switch_message().ok_or("RegisterWindowMessage failed")?;
    // SAFETY: a window of this thread; the message carries a flag.
    let done = unsafe { SendMessageW(h.hwnd(), msg, Some(WPARAM(usize::from(on))), None) };
    if done.0 == 0 {
        return Err("no title bar subclass".into());
    }
    Ok(())
}

/// Register the subclass message for `set_own_title_bar` to avoid collisions with `WM_APP` IDs.
fn switch_message() -> Option<u32> {
    static MSG: OnceLock<u32> = OnceLock::new();
    // SAFETY: a NUL-terminated static name.
    let msg = *MSG.get_or_init(|| unsafe {
        RegisterWindowMessageW(windows::core::w!("featherplay-own-title-bar"))
    });
    (msg != 0).then_some(msg)
}

/// Windows' contrast theme's colours while one is on (Settings > Accessibility > Contrast
/// themes): the window, its text, the highlight and the text on it.
pub fn contrast() -> Option<Contrast> {
    use windows::Win32::Graphics::Gdi::{
        COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT, GetSysColor,
        SYS_COLOR_INDEX,
    };
    use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    let mut hc = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: SPI_GETHIGHCONTRAST fills a HIGHCONTRASTW of the size given.
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some(&mut hc as *mut _ as *mut std::ffi::c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .ok()?;
    if hc.dwFlags & HCF_HIGHCONTRASTON != HCF_HIGHCONTRASTON {
        return None;
    }
    let colour = |i: SYS_COLOR_INDEX| {
        // SAFETY: a plain lookup of a system colour (0x00BBGGRR).
        let c = unsafe { GetSysColor(i) };
        Rgb {
            red: (c & 0xff) as u8,
            green: (c >> 8 & 0xff) as u8,
            blue: (c >> 16 & 0xff) as u8,
        }
    };
    Some(Contrast {
        ground: colour(COLOR_WINDOW),
        text: colour(COLOR_WINDOWTEXT),
        highlight: colour(COLOR_HIGHLIGHT),
        on_highlight: colour(COLOR_HIGHLIGHTTEXT),
    })
}

/// What a window button does, as Windows' own buttons do it: posted, so it runs once the
/// message at hand (a click, a screen reader's action) is done.
pub fn caption_button(h: Handle, button: CaptionButton) {
    let hwnd = h.hwnd();
    let command = match button {
        CaptionButton::Minimise => SC_MINIMIZE,
        // SAFETY: a handle-only read.
        CaptionButton::Maximise if unsafe { IsZoomed(hwnd) }.as_bool() => SC_RESTORE,
        CaptionButton::Maximise => SC_MAXIMIZE,
        CaptionButton::Close => SC_CLOSE,
    };
    // SAFETY: a handle-only message; a stale handle fails.
    let _ = unsafe {
        PostMessageW(
            Some(hwnd),
            WM_SYSCOMMAND,
            WPARAM(command as usize),
            LPARAM(0),
        )
    };
}

/// Has Windows work out the window's frame again (`WM_NCCALCSIZE`), keeping its place, size
/// and order.
fn frame_changed(h: Handle) -> Result<(), String> {
    let flags: SET_WINDOW_POS_FLAGS =
        SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
    // SAFETY: a window of this thread and plain flags.
    unsafe { SetWindowPos(h.hwnd(), None, 0, 0, 0, 0, flags) }.map_err(|e| e.message())
}

/// The window button a non-client hit code names.
fn button_of(hit: usize) -> Option<CaptionButton> {
    match hit as u32 {
        HTMINBUTTON => Some(CaptionButton::Minimise),
        HTMAXBUTTON => Some(CaptionButton::Maximise),
        HTCLOSE => Some(CaptionButton::Close),
        _ => None,
    }
}

/// The hit code Windows takes for `hit`.
fn hit_code(hit: TitleHit) -> u32 {
    match hit {
        TitleHit::Client => HTCLIENT,
        TitleHit::Drag => HTCAPTION,
        TitleHit::Top => HTTOP,
        TitleHit::Button(CaptionButton::Minimise) => HTMINBUTTON,
        TitleHit::Button(CaptionButton::Maximise) => HTMAXBUTTON,
        TitleHit::Button(CaptionButton::Close) => HTCLOSE,
    }
}

/// Lets Windows paint its frame, and takes away a caption it left in the client area. On the way
/// back from full screen it doesn't compose the frame yet and paints an old one there, which Mica
/// lets through. The message has to reach it as it came: a window that keeps it, or changes it,
/// loses the composed frame with its shadow and round corners, and shows a blue border instead.
fn paint_frame(hwnd: HWND, high: i32, uncomposed: bool, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let mut composed = BOOL::default();
    // SAFETY: the message as it came, a handle, and values on the stack of the size given. The
    // device context is given back here.
    unsafe {
        let result = DefSubclassProc(hwnd, WM_NCPAINT, wparam, lparam);
        let asked = DwmGetWindowAttribute(
            hwnd,
            DWMWA_NCRENDERING_ENABLED,
            std::ptr::from_mut(&mut composed).cast(),
            size_of::<BOOL>() as u32,
        );
        // The attribute can turn true several paints before Windows stops
        // drawing the old caption. Respect the last notification as well.
        if uncomposed || (asked.is_ok() && !composed.as_bool()) {
            let mut top = RECT::default();
            let _ = GetClientRect(hwnd, &mut top);
            top.bottom = top.bottom.min(high);
            let dc = GetDC(Some(hwnd));
            // Black without alpha: nothing, to the compositor.
            FillRect(dc, &top, HBRUSH(GetStockObject(BLACK_BRUSH).0));
            ReleaseDC(Some(hwnd), dc);
        }
        result
    }
}

/// The app's WM_NCCALCSIZE keeps only the sides and bottom.
fn frame_size(dpi: u32, own_bar: bool) -> (i32, i32) {
    let (left, top, right, bottom) = super::frame_insets(dpi as f32 / 96.);
    (left + right, if own_bar { bottom } else { top + bottom })
}

fn scaled_size(client: RECT, from: u32, to: u32, own_bar: bool) -> SIZE {
    let scale = |px: i32| (f64::from(px) * f64::from(to) / f64::from(from)).round() as i32;
    let (width, height) = frame_size(to, own_bar);
    SIZE {
        cx: scale(client.right).saturating_add(width),
        cy: scale(client.bottom).saturating_add(height),
    }
}

/// A minimised window has an empty client. Only the normal placement describes
/// the window to restore, even when the first restore will maximise it.
fn scaled_placement(
    hwnd: HWND,
    from: u32,
    to: u32,
    own_bar: bool,
) -> Option<(WINDOWPLACEMENT, SIZE)> {
    if from == 0 || to == 0 {
        return None;
    }
    let p = super::placement(hwnd).ok()?;
    let r = p.rcNormalPosition;
    let (width, height) = frame_size(from, own_bar);
    let client = RECT {
        right: r.right.saturating_sub(r.left).saturating_sub(width),
        bottom: r.bottom.saturating_sub(r.top).saturating_sub(height),
        ..Default::default()
    };
    if client.right <= 0 || client.bottom <= 0 {
        return None;
    }
    Some((p, scaled_size(client, from, to, own_bar)))
}

/// Rune's SetWindowPos only moves the icon. Keep the workspace origin and the
/// restore-to-maximised flag, letting Windows correct any off-screen bounds.
fn set_restore_size(hwnd: HWND, mut p: WINDOWPLACEMENT, size: SIZE) {
    let r = &mut p.rcNormalPosition;
    r.right = r.left.saturating_add(size.cx);
    r.bottom = r.top.saturating_add(size.cy);
    // SAFETY: update the queried placement without showing or activating the window.
    unsafe {
        let show = if IsWindowVisible(hwnd).as_bool() {
            SW_SHOWMINNOACTIVE
        } else {
            SW_HIDE
        };
        p.showCmd = show.0 as u32;
        if let Err(e) = SetWindowPlacement(hwnd, &p) {
            log::warn!("minimised window placement: {e}");
        }
    }
}

unsafe extern "system" fn title_proc(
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
            let _ = RemoveWindowSubclass(hwnd, Some(title_proc), TITLE_SUBCLASS);
            drop(Box::from_raw(data as *mut Own));
        }
        // SAFETY: the arguments this subclass was called with.
        return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    }
    // SAFETY: `data` is the box from `own_title_bar`, alive until WM_NCDESTROY.
    let own = unsafe { &*(data as *const Own) };
    // SAFETY: the arguments this subclass was called with.
    let default = || unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    match msg {
        // The frame goes away while the window is still in full screen.
        WM_DWMNCRENDERINGCHANGED => own.uncomposed.set(wparam.0 == 0),
        WM_ACTIVATE => own.update(|s| s.active = (wparam.0 & 0xffff) as u32 != WA_INACTIVE),
        // A contrast theme on, off or changed: the app reads its colours again.
        WM_SYSCOLORCHANGE | WM_SETTINGCHANGE => (own.changed)(own.state.get()),
        WM_SIZE if wparam.0 as u32 != SIZE_MINIMIZED => {
            own.update(|s| s.maximised = wparam.0 as u32 == SIZE_MAXIMIZED);
            // SAFETY: a handle-only read.
            own.bar_height_px
                .set(height_for_dpi(own.bar_height, unsafe {
                    GetDpiForWindow(hwnd)
                }));
        }
        WM_GETDPISCALEDSIZE | WM_DPICHANGED if lparam.0 != 0 => {
            let from = own.dpi.get();
            let to = (wparam.0 & 0xffff) as u32;
            if msg == WM_DPICHANGED && to != 0 {
                own.dpi.set(to);
                own.bar_height_px.set(height_for_dpi(own.bar_height, to));
            }
            // SAFETY: a handle-only query.
            if unsafe { IsIconic(hwnd) }.as_bool() && !full_screen(hwnd) {
                let Some((p, size)) = scaled_placement(hwnd, from, to, own.on.get()) else {
                    return default();
                };
                if msg == WM_GETDPISCALEDSIZE {
                    // SAFETY: Windows supplies a writable SIZE.
                    unsafe { *(lparam.0 as *mut SIZE) = size };
                    return LRESULT(1);
                }
                set_restore_size(hwnd, p, size);
                return default();
            }
        }
        _ => {}
    }
    if Some(msg) == switch_message() {
        let on = wparam.0 != 0;
        if own.on.replace(on) != on {
            own.update(|s| {
                s.hover = None;
                s.pressed = None;
            });
            if let Err(e) = frame_changed(Handle::from_hwnd(hwnd)) {
                log::warn!("title bar: {e}");
            }
        }
        return LRESULT(1);
    }
    if !own.on.get() || full_screen(hwnd) {
        return default();
    }
    match msg {
        WM_GETMINMAXINFO if lparam.0 != 0 => {
            let info = lparam.0 as *mut MINMAXINFO;
            // SAFETY: the message supplies a writable MINMAXINFO. Keep only a copy across
            // dispatch, when Rune sets the track sizes for a standard caption.
            let (before, dpi) = unsafe { ((*info).ptMinTrackSize.y, GetDpiForWindow(hwnd)) };
            let result = default();
            // SAFETY: the same message buffer, after the next procedure has finished.
            let min = unsafe { &mut (*info).ptMinTrackSize.y };
            if *min != before {
                let top = super::frame_insets(dpi as f32 / 96.).1;
                *min = min.saturating_sub(top).max(1);
            }
            result
        }
        WM_GETDPISCALEDSIZE if lparam.0 != 0 => {
            let mut client = RECT::default();
            // SAFETY: handle-only queries. Windows supplies a writable SIZE for this message.
            unsafe {
                let from = GetDpiForWindow(hwnd);
                if from == 0
                    || IsZoomed(hwnd).as_bool()
                    || GetClientRect(hwnd, &mut client).is_err()
                {
                    return default();
                }
                *(lparam.0 as *mut SIZE) = scaled_size(client, from, wparam.0 as u32, true);
            }
            LRESULT(1)
        }
        // Rune needs the change of scale, but its resize adds a caption. Use the same
        // rectangle Windows gives its drag handler for both moves. Let Rune fit a
        // maximised window to the new work area itself.
        WM_DPICHANGED if lparam.0 != 0 => {
            // SAFETY: a handle-only query.
            if unsafe { IsZoomed(hwnd) }.as_bool() {
                return default();
            }
            // The window can be destroyed during dispatch. Keep the cell alive independently.
            let bounds = own.dpi_rect.clone();
            // SAFETY: Windows supplies a suggested RECT for the duration of this message.
            let previous = bounds.replace(Some(unsafe { *(lparam.0 as *const RECT) }));
            let result = default();
            bounds.set(previous);
            result
        }
        WM_WINDOWPOSCHANGING if lparam.0 != 0 => {
            let Some(r) = own.dpi_rect.get() else {
                return default();
            };
            // SAFETY: Windows supplies a writable WINDOWPOS until this message returns.
            let pos = unsafe { &mut *(lparam.0 as *mut WINDOWPOS) };
            if !pos.flags.contains(SWP_NOMOVE) {
                (pos.x, pos.y) = (r.left, r.top);
            }
            if !pos.flags.contains(SWP_NOSIZE) {
                pos.cx = r.right.saturating_sub(r.left);
                pos.cy = r.bottom.saturating_sub(r.top);
            }
            default()
        }
        WM_NCPAINT => paint_frame(
            hwnd,
            own.bar_height_px.get(),
            own.uncomposed.get(),
            wparam,
            lparam,
        ),
        WM_NCCALCSIZE if wparam.0 != 0 => {
            let params = lparam.0 as *mut NCCALCSIZE_PARAMS;
            // SAFETY: with WPARAM true, LPARAM points at the NCCALCSIZE_PARAMS, whose first
            // rectangle is the window's proposed bounds; the default procedure makes it the
            // client area's.
            let outer = unsafe { (*params).rgrc[0] };
            let result = default();
            // SAFETY: as above, no other reference to it is alive.
            let params = unsafe { &mut *params };
            // Windows' frame on every side but the top, which the app's bar takes up to the
            // window's edge. Maximised, the frame hangs past the screen's edge by its border
            // on every side: the top keeps off it by as much as the left does.
            // SAFETY: a handle-only read.
            let maximised = unsafe { IsZoomed(hwnd) }.as_bool();
            let client = &mut params.rgrc[0];
            client.top = outer.top;
            if maximised {
                client.top += client.left - outer.left;
                keep_off_autohide(hwnd, client);
            }
            result
        }
        WM_NCHITTEST => {
            let hit = default();
            if hit.0 != HTCLIENT as isize {
                return hit;
            }
            let mut p = POINT {
                x: i32::from((lparam.0 & 0xffff) as u16 as i16),
                y: i32::from(((lparam.0 >> 16) & 0xffff) as u16 as i16),
            };
            // SAFETY: a handle and a point on the stack; a stale handle leaves it as it was.
            if !unsafe { ScreenToClient(hwnd, &mut p) }.as_bool() {
                return hit;
            }
            if p.y < 0 || p.y >= own.bar_height_px.get() {
                return LRESULT(HTCLIENT as isize);
            }
            // SAFETY: a handle-only read.
            let edge = if unsafe { IsZoomed(hwnd) }.as_bool() {
                0
            } else {
                // SAFETY: a handle-only read.
                (EDGE * unsafe { GetDpiForWindow(hwnd) }).div_ceil(96) as i32
            };
            LRESULT(hit_code(title_hit(&(own.bar)(), p.x, p.y, edge)) as isize)
        }
        WM_NCMOUSEMOVE => {
            let over = button_of(wparam.0);
            own.update(|s| s.hover = over);
            if !own.tracking.replace(true) {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE | TME_NONCLIENT,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                // SAFETY: a filled-in TRACKMOUSEEVENT for a window of this thread.
                if unsafe { TrackMouseEvent(&mut track) }.is_err() {
                    own.tracking.set(false);
                }
            }
            // Windows would hot-track a caption button of its own there.
            if over.is_some() {
                LRESULT(0)
            } else {
                default()
            }
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => match button_of(wparam.0) {
            Some(b) => {
                own.update(|s| s.pressed = Some(b));
                LRESULT(0)
            }
            None => default(),
        },
        WM_NCLBUTTONUP => {
            let pressed = own.state.get().pressed;
            own.update(|s| s.pressed = None);
            match button_of(wparam.0) {
                Some(b) => {
                    if pressed == Some(b) {
                        caption_button(Handle::from_hwnd(hwnd), b);
                    }
                    LRESULT(0)
                }
                None => default(),
            }
        }
        // Right-click on the bar's free space: the window menu at the pointer, as on Windows'
        // caption (which opens it only over a caption of its own).
        WM_NCRBUTTONUP if wparam.0 as u32 == HTCAPTION => {
            let (x, y) = (
                i32::from((lparam.0 & 0xffff) as u16 as i16),
                i32::from(((lparam.0 >> 16) & 0xffff) as u16 as i16),
            );
            window_menu(hwnd, x, y);
            LRESULT(0)
        }
        WM_NCMOUSELEAVE => {
            own.tracking.set(false);
            own.update(|s| {
                s.hover = None;
                s.pressed = None;
            });
            default()
        }
        WM_MOUSEMOVE => {
            own.update(|s| s.hover = None);
            default()
        }
        _ => default(),
    }
}

/// The window menu (Restore, Move, Size, Minimise, Maximise, Close) at `(x, y)` on screen, its
/// entries enabled as Windows enables them for the window's state; the one picked is posted as
/// the system command.
fn window_menu(hwnd: HWND, x: i32, y: i32) {
    // SAFETY: handle-only calls on the window's own menu; a stale handle gives none.
    unsafe {
        let menu = GetSystemMenu(hwnd, false);
        if menu.is_invalid() {
            return;
        }
        let maximised = IsZoomed(hwnd).as_bool();
        for (item, on) in [
            (SC_RESTORE, maximised),
            (SC_MOVE, !maximised),
            (SC_SIZE, !maximised),
            (SC_MINIMIZE, true),
            (SC_MAXIMIZE, !maximised),
            (SC_CLOSE, true),
        ] {
            let state = if on { MF_ENABLED } else { MF_GRAYED };
            let _ = EnableMenuItem(menu, item, MF_BYCOMMAND | state);
        }
        let picked = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            x,
            y,
            None,
            hwnd,
            None,
        );
        if picked.0 != 0 {
            let _ = PostMessageW(
                Some(hwnd),
                WM_SYSCOMMAND,
                WPARAM(picked.0 as usize),
                LPARAM(0),
            );
        }
    }
}

/// Borderless full screen removes the caption and frame from the window style.
/// Windows' own procedure is right for it then: the client area is the
/// whole window, with no gap kept for an auto-hidden taskbar if it was maximised, and nothing
/// in it drags, resizes or is a window button.
fn full_screen(hwnd: HWND) -> bool {
    // SAFETY: a handle-only read.
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    style & WS_CAPTION.0 == 0
}

/// Keeps a maximised window's client area `AUTOHIDE_GAP` off each edge of its monitor that has
/// an auto-hidden taskbar: a client area over the whole screen reads as a full-screen app, and
/// the taskbar would stay hidden.
fn keep_off_autohide(hwnd: HWND, client: &mut RECT) {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: a handle-only call; NEAREST always returns a monitor.
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    // SAFETY: a monitor handle and a MONITORINFO with its size filled in.
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return;
    }
    for edge in [ABE_TOP, ABE_BOTTOM, ABE_LEFT, ABE_RIGHT] {
        let mut bar = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            uEdge: edge,
            rc: info.rcMonitor,
            ..Default::default()
        };
        // SAFETY: an APPBARDATA with its size, edge and monitor filled in.
        if unsafe { SHAppBarMessage(ABM_GETAUTOHIDEBAREX, &mut bar) } == 0 {
            continue;
        }
        match edge {
            ABE_TOP => client.top += AUTOHIDE_GAP,
            ABE_BOTTOM => client.bottom -= AUTOHIDE_GAP,
            ABE_LEFT => client.left += AUTOHIDE_GAP,
            _ => client.right -= AUTOHIDE_GAP,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowRect, RegisterClassW,
        SendMessageW, SetWindowLongPtrW, WINDOW_EX_STYLE, WNDCLASSW, WS_MAXIMIZE,
        WS_OVERLAPPEDWINDOW,
    };
    use windows::core::w;

    thread_local! {
        /// What Windows' own procedure was last to paint of the frame; 1 is all of it.
        static PAINTED: Cell<Option<usize>> = const { Cell::new(None) };
    }

    unsafe extern "system" fn plain(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if msg == WM_NCPAINT {
            PAINTED.set(Some(w.0));
        }
        // SAFETY: the arguments the window procedure was called with.
        unsafe { DefWindowProcW(h, msg, w, l) }
    }

    /// A plain titled window (Windows' default procedure), never shown, 800 x 600 outside.
    fn window() -> HWND {
        let class = WNDCLASSW {
            lpfnWndProc: Some(plain),
            lpszClassName: w!("featherplay-title-bar-test"),
            ..Default::default()
        };
        // SAFETY: a filled-in class with a static name; registering it twice fails harmlessly.
        unsafe { RegisterClassW(&class) };
        // SAFETY: the class above and static strings.
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("featherplay-title-bar-test"),
                w!(""),
                WS_OVERLAPPEDWINDOW,
                100,
                100,
                800,
                600,
                None,
                None,
                None,
                None,
            )
        }
        .expect("window")
    }

    fn rects(h: HWND) -> (RECT, RECT) {
        let (mut outer, mut client) = (RECT::default(), RECT::default());
        // SAFETY: a live window and out-parameters.
        unsafe {
            GetWindowRect(h, &mut outer).expect("window rect");
            GetClientRect(h, &mut client).expect("client rect");
        }
        (outer, client)
    }

    #[test]
    fn crossing_screens_keeps_the_client_size_in_points() {
        let client = RECT {
            right: 1920,
            bottom: 1245,
            ..Default::default()
        };
        let (l, _, r, b) = super::super::frame_insets(2.);
        let up = scaled_size(client, 144, 192, true);
        assert_eq!((up.cx, up.cy), (2560 + l + r, 1660 + b));
        let back = scaled_size(
            RECT {
                right: up.cx - l - r,
                bottom: up.cy - b,
                ..Default::default()
            },
            192,
            144,
            true,
        );
        let (l, _, r, b) = super::super::frame_insets(1.5);
        assert_eq!((back.cx, back.cy), (1920 + l + r, 1245 + b));
    }

    #[test]
    fn the_caption_goes_and_comes_back_and_the_hit_test_follows_the_bar() {
        let h = window();
        let (outer, before) = rects(h);
        let seen = Rc::new(Cell::new(None));
        let s = seen.clone();
        let calls = Rc::new(Cell::new(0usize));
        let c = calls.clone();
        own_title_bar(
            Handle::from_hwnd(h),
            true,
            48.0,
            move || {
                c.set(c.get() + 1);
                TitleBar {
                    height: 48,
                    buttons_x: 600,
                    button_w: 46,
                    controls: vec![(100, 200)],
                }
            },
            move |state| s.set(Some(state)),
        )
        .expect("subclass");
        assert!(
            seen.get()
                .is_some_and(|s| !s.maximised && s.hover.is_none())
        );
        let (_, own) = rects(h);
        // The client area now runs to the window's top; the sides and the bottom keep the frame.
        assert_eq!(own.right, before.right);
        assert!(own.bottom > before.bottom, "{own:?} {before:?}");

        let mut origin = POINT::default();
        // SAFETY: a live window and a point on the stack.
        let _ = unsafe { windows::Win32::Graphics::Gdi::ClientToScreen(h, &mut origin) };
        assert_eq!(
            origin.y, outer.top,
            "the client area starts at the window's top"
        );
        let hit = |x: i32, y: i32| {
            let at = ((origin.y + y) as u16 as isize) << 16 | (origin.x + x) as u16 as isize;
            // SAFETY: a live window of this thread; WM_NCHITTEST carries a point.
            unsafe { SendMessageW(h, WM_NCHITTEST, None, Some(LPARAM(at))) }.0 as u32
        };
        assert_eq!(hit(50, 20), HTCAPTION);
        assert_eq!(hit(150, 20), HTCLIENT);
        assert_eq!(hit(650, 20), HTMAXBUTTON);
        assert_eq!(hit(50, 1), HTTOP);
        assert_eq!(hit(50, 100), HTCLIENT);
        let before_below = calls.get();
        assert_eq!(hit(50, 300), HTCLIENT);
        assert_eq!(
            calls.get(),
            before_below,
            "points below the bar return HTCLIENT without calling bar()"
        );

        let paints = || {
            PAINTED.set(None);
            // SAFETY: a live window of this thread; 1 is the whole frame.
            unsafe { SendMessageW(h, WM_NCPAINT, Some(WPARAM(1)), None) };
            PAINTED.get()
        };
        assert_eq!(
            paints(),
            Some(1),
            "Windows gets the message as it came, or it stops composing the frame"
        );

        set_own_title_bar(Handle::from_hwnd(h), false).expect("off");
        assert_eq!(rects(h).1, before, "Windows' caption is back");
        assert_eq!(paints(), Some(1));
        assert_eq!(hit(50, 20), HTCAPTION);

        // SAFETY: the window made above, on this thread.
        unsafe { DestroyWindow(h) }.expect("destroy");
    }

    #[test]
    fn a_full_screen_window_is_all_client_area_and_nothing_drags_it() {
        let h = window();
        own_title_bar(
            Handle::from_hwnd(h),
            true,
            48.0,
            || TitleBar {
                height: 48,
                buttons_x: 600,
                button_w: 46,
                controls: vec![],
            },
            |_| {},
        )
        .expect("subclass");
        // A borderless window should be all client area even with WS_MAXIMIZE set.
        // SAFETY: a live window of this thread; the frame is worked out again after it.
        unsafe {
            let style = GetWindowLongPtrW(h, GWL_STYLE) as u32;
            let full = (style & !WS_OVERLAPPEDWINDOW.0) | WS_MAXIMIZE.0;
            SetWindowLongPtrW(h, GWL_STYLE, full as isize);
        }
        frame_changed(Handle::from_hwnd(h)).expect("frame");
        let (outer, client) = rects(h);
        assert_eq!(
            (client.right, client.bottom),
            (outer.right - outer.left, outer.bottom - outer.top),
            "the client area is the whole window"
        );
        let at = (outer.top + 20) << 16 | (outer.left + 50);
        // SAFETY: a live window of this thread; WM_NCHITTEST carries a point.
        let hit = unsafe { SendMessageW(h, WM_NCHITTEST, None, Some(LPARAM(at as isize))) };
        assert_eq!(
            hit.0 as u32, HTCLIENT,
            "the bar's place doesn't drag the window"
        );

        // A normal exit changes the frame in the same move. On the placement
        // path Windows first asks for the restore size without changing the frame.
        let handle = Handle::from_hwnd(h);
        let flags = SWP_NOACTIVATE | SWP_NOZORDER;
        // SAFETY: resize this never-shown test window without activating it.
        let resize = |x, extra| unsafe {
            SetWindowPos(h, None, x, 120, 640, 480, flags | extra).unwrap();
        };
        // SAFETY: restore the style of this never-shown test window.
        unsafe { SetWindowLongPtrW(h, GWL_STYLE, WS_OVERLAPPEDWINDOW.0 as isize) };
        super::super::leave_full_screen(handle, || {
            resize(130, SET_WINDOW_POS_FLAGS(0));
            assert_eq!(
                rects(h).0,
                outer,
                "visited the restore size before maximise"
            );
        });
        let restored = rects(h).0;
        assert_eq!((restored.left, restored.right), (130, 770));
        super::super::leave_full_screen(handle, || {
            resize(150, SWP_FRAMECHANGED);
            assert_eq!(rects(h).0.left, 150);
        });
        resize(170, SET_WINDOW_POS_FLAGS(0));
        assert_eq!(rects(h).0.left, 170, "still holding back ordinary resizes");

        // SAFETY: the window made above, on this thread.
        unsafe { DestroyWindow(h) }.expect("destroy");
    }
}
