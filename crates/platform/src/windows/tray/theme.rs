//! Match the taskbar while the tray menu is open.

use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::{PCSTR, w};

use crate::windows::taskbar::light_taskbar;

/// Runs `open`, which shows a menu and returns once it closes, with the process's menus in
/// the taskbar's light or dark mode, as Windows' own menus on the taskbar are; then puts the
/// process's mode back. Only for the menu's life: a forced mode also changes what
/// `ShouldAppsUseDarkMode` reports for the rest of the app.
pub(super) fn in_taskbar_mode<T>(open: impl FnOnce() -> T) -> T {
    let mode = app_mode(light_taskbar(), high_contrast());
    let forced = mode != AppMode::Default && set_app_mode(mode);
    let out = open();
    if forced {
        set_app_mode(AppMode::Default);
    }
    out
}

/// Whether Windows' high contrast is on.
fn high_contrast() -> bool {
    let mut hc = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: a HIGHCONTRASTW of the stated size that lives across the call.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some((&raw mut hc).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok() && hc.dwFlags.contains(HCF_HIGHCONTRASTON)
}

/// Sets the process's preferred app mode and has the menus redraw in it: uxtheme's
/// `SetPreferredAppMode` (ordinal 135) and `FlushMenuThemes` (136), from Windows 10 1903 on,
/// the calls the common Win32 dark-mode code makes. False when uxtheme lacks them.
fn set_app_mode(mode: AppMode) -> bool {
    type SetPreferredAppMode = unsafe extern "system" fn(i32) -> i32;
    type FlushMenuThemes = unsafe extern "system" fn();
    // SAFETY: uxtheme from System32; the ordinals are looked up and called with the
    // signatures they have had since 1903. The module stays loaded for the process.
    unsafe {
        let Ok(uxtheme) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
        else {
            return false;
        };
        let (Some(set), Some(flush)) = (
            GetProcAddress(uxtheme, PCSTR(135 as *const u8)),
            GetProcAddress(uxtheme, PCSTR(136 as *const u8)),
        ) else {
            return false;
        };
        let set: SetPreferredAppMode = std::mem::transmute(set);
        let flush: FlushMenuThemes = std::mem::transmute(flush);
        set(mode as i32);
        flush();
    }
    true
}

/// `SetPreferredAppMode`'s modes (uxtheme ordinal 135).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AppMode {
    /// The system decides (high contrast keeps its own colours).
    Default = 0,
    ForceDark = 2,
    ForceLight = 3,
}

/// The menus' mode for a light or dark taskbar.
fn app_mode(light_taskbar: bool, high_contrast: bool) -> AppMode {
    match (high_contrast, light_taskbar) {
        (true, _) => AppMode::Default,
        (false, true) => AppMode::ForceLight,
        (false, false) => AppMode::ForceDark,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_follows_the_taskbar_unless_high_contrast_keeps_the_system_colours() {
        // (case, light taskbar, high contrast, mode)
        let cases = [
            ("a light taskbar", true, false, AppMode::ForceLight),
            ("a dark taskbar", false, false, AppMode::ForceDark),
            ("high contrast", false, true, AppMode::Default),
        ];
        for (case, light, high_contrast, mode) in cases {
            assert_eq!(app_mode(light, high_contrast), mode, "{case}");
        }
    }
}
