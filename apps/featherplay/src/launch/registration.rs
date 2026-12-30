//! Shell registrations belong to installed copies. A portable development
//! home must never redirect or unregister the user's installed copy.

use featherplay_controller::log;
use featherplay_platform::{
    autostart::{Autostart, launch_path},
    identity::{self, Registration},
};
use featherplay_store::Paths;

pub(super) fn startup() {
    if let Err(e) = identity::set_process_app_id() {
        log!("app identity: {e}");
    }
    if !identity::registration_allowed_here() {
        return;
    }

    #[cfg(windows)]
    if let Err(e) = std::thread::Builder::new()
        .name("featherplay-identity".into())
        .spawn(register)
    {
        log!("app identity: {e}");
    }

    #[cfg(not(windows))]
    refresh_autostart();
    #[cfg(target_os = "linux")]
    if let Some((image, appdir)) = featherplay_platform::installer::running_appimage() {
        use featherplay_platform::app_menu::AppMenu;
        match AppMenu::for_user().and_then(|m| m.refresh(&image, &appdir)) {
            Ok(true) => log!("app menu: the entry now points at this AppImage"),
            Ok(false) => {}
            Err(e) => log!("app menu: {e}"),
        }
    }
}

fn refresh_autostart() {
    // Follow a moved executable only if an entry already exists.
    match Autostart::for_user().and_then(|a| a.refresh(&launch_path()?)) {
        Ok(true) => log!("start with the system: the entry now points at this copy"),
        Ok(false) => {}
        Err(e) => log!("start with the system: {e}"),
    }
}

fn registration() -> Result<Registration, String> {
    let exe = std::env::current_exe().map_err(|e| format!("the exe's path: {e}"))?;
    Registration::for_current_user(exe, &Paths::resolve().cache)
}

#[cfg(target_os = "linux")]
const LINUX_ICON: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/hicolor/256.png"));

#[cfg(target_os = "linux")]
pub(super) fn app_icon() {
    if let Err(e) = rune::set_app_icon(LINUX_ICON) {
        log!("window icon: {e}");
    }
}

#[cfg(windows)]
const ICON: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/featherplay.ico"));

#[cfg(windows)]
pub(crate) fn window_icon(window: &rune::WindowHandle) {
    use featherplay_platform::{taskbar, window};

    // Keep Rune's weak reference and borrow the live HWND anew on each change.
    let target = window.clone();
    let drawn = std::cell::Cell::new(None);
    let refresh = move || {
        const LIGHT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/featherplay-light.ico"));
        let Some(native) = target.native_window() else {
            return;
        };
        let scale = native.scale_factor() as f32;
        let light = taskbar::light_taskbar();
        if drawn.get() == Some((scale, light)) {
            return;
        }
        let icon = if light { LIGHT } else { ICON };
        let result = target.with_raw_handle(|raw| {
            let h = window::Handle::from_raw(raw.as_raw()).ok_or("missing Win32 handle")?;
            window::set_icon(h, scale, icon)
        });
        match result.flatten() {
            Ok(()) => drawn.set(Some((scale, light))),
            Err(e) => log!("window icon: {e}"),
        }
    };
    refresh();
    let result = window.with_raw_handle(|raw| {
        let Some(h) = window::Handle::from_raw(raw.as_raw()) else {
            return Ok(());
        };
        window::when_displays_change(h, refresh)
    });
    if let Err(e) = result.flatten() {
        log!("icon on display change: {e}");
    }
}

#[cfg(windows)]
fn register() {
    match registration().and_then(|r| {
        match featherplay_platform::installer::repair(&r.exe) {
            Ok(false) => {
                if identity::has_app_id(&r.shortcut) {
                    identity::mark_registered();
                }
                return Ok(None);
            }
            Ok(true) => {}
            Err(e) => log!("installed copy: {e}"),
        }
        refresh_autostart();
        identity::register(&r, ICON).map(Some)
    }) {
        Ok(None) => {}
        Ok(Some(changes)) => {
            identity::mark_registered();
            if changes != identity::Changes::default() {
                log!("app identity: registered {changes:?}");
            }
        }
        Err(e) => log!("app identity: {e}"),
    }
}

pub(super) fn unregister() -> Result<(), String> {
    if !identity::registration_allowed_here() {
        return Err(
            "featherplay: --unregister runs only in a release build without FEATHERPLAY_HOME"
                .into(),
        );
    }
    let reg = registration()?;
    #[cfg(windows)]
    if featherplay_platform::installer::registered_elsewhere(&reg.exe) {
        log!("featherplay: kept the installed copy's registration");
        return Ok(());
    }
    identity::unregister(&reg).map_err(|e| format!("featherplay: --unregister: {e}"))?;
    log!("featherplay: removed the Start menu shortcut and the app registration");
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// `rune::set_app_icon` accepts the build-time 256 px PNG (proving Rune's
    /// `png` feature is active) and attaches it to new Linux window attributes.
    #[test]
    fn linux_app_icon_attaches_to_window_attributes() {
        rune::set_app_icon(LINUX_ICON).expect("Linux app icon should decode");
        let attrs = rune_host::platform::app_icon::with_icon(
            rune_window::window::WindowAttributes::default(),
        );
        let icon = attrs.window_icon.expect("window attributes carry the icon");
        assert_eq!((icon.width(), icon.height()), (256, 256));
        let (pixels, _) = icon.rgba().as_chunks::<4>();
        assert!(pixels.iter().any(|px| px[3] > 200));
        rune::set_app_icon_choice(rune::AppIcon::Bundle).expect("reset app icon");
    }
}
