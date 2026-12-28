//! The tray icon's right-click menu: Windows' own, built with muda (tray-icon shows it on a
//! right click). A grey first line names the song, then Pause or Play, Previous, Next, Shuffle
//! (checked while it is on) and Repeat's submenu; Like
//! (checked when liked) and Not for me; while its setting is on, the sleep timer's submenu;
//! while lyrics are on, Desktop lyrics (checked while the strip shows) and, while it shows,
//! Lock or Unlock desktop lyrics; in a Listen together room, End the room or Leave the room;
//! Show featherplay and Quit. The labels follow the player
//! (`TrayMenu::show`), and the menu opens in the taskbar's light or dark mode
//! (`in_taskbar_mode`).

use std::cell::RefCell;

use featherplay_core::tr;
use tray_icon::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::{PCSTR, w};

use crate::common::tray::{
    DesktopLyricsMenu, Labels, MenuState, RoomMenu, SleepLabels, TrayChoice, labels,
};
use crate::windows::taskbar::light_taskbar;

/// The menu and the entries whose labels follow the player.
pub struct TrayMenu {
    menu: Menu,
    header: MenuItem,
    play: MenuItem,
    previous: MenuItem,
    next: MenuItem,
    shuffle: CheckMenuItem,
    repeat: Submenu,
    /// Repeat's three entries, of which one is checked.
    repeats: [CheckMenuItem; 3],
    like: CheckMenuItem,
    not_for_me: MenuItem,
    /// The sleep timer's submenu and the separator before it: in the menu only while its
    /// setting is on.
    sleep: Submenu,
    sleep_separator: PredefinedMenuItem,
    /// The labels last set, so an unchanged state costs nothing.
    shown: RefCell<Labels>,
    /// The desktop lyrics' group, put in before Show featherplay while it's offered.
    desktop: CheckMenuItem,
    lock: MenuItem,
    desktop_end: PredefinedMenuItem,
    /// The group as it's in the menu now.
    desktop_shown: RefCell<DesktopLyricsMenu>,
    /// Listen together's entry and its separator, put in before Show featherplay while in a
    /// room, and the room as it's in the menu now.
    room: MenuItem,
    room_end: PredefinedMenuItem,
    room_shown: RefCell<Option<RoomMenu>>,
    show: MenuItem,
    quit: MenuItem,
    /// The language the fixed entries (Previous, Show featherplay, Quit…) are in.
    language: RefCell<&'static str>,
}

/// Where the desktop lyrics' group starts: after the header, the transport and the rating,
/// each group with its separator.
const DESKTOP_AT: usize = 11;

impl TrayMenu {
    /// Builds the menu for nothing loaded.
    pub fn new() -> Result<TrayMenu, String> {
        let l = labels(&MenuState::default());
        let item =
            |c: TrayChoice, text: &str, enabled| MenuItem::with_id(c.id(), text, enabled, None);
        let menu = TrayMenu {
            menu: Menu::new(),
            header: MenuItem::with_id("header", &l.header, false, None),
            play: item(TrayChoice::PlayPause, l.play, l.controls),
            previous: item(TrayChoice::Previous, tr!("Previous"), l.controls),
            next: item(TrayChoice::Next, tr!("Next"), l.controls),
            shuffle: CheckMenuItem::with_id(
                TrayChoice::Shuffle.id(),
                tr!("Shuffle"),
                l.order.enabled,
                l.order.shuffle,
                None,
            ),
            repeat: Submenu::with_id("repeat", &l.order.item, l.order.enabled),
            repeats: (l.order.entries())
                .map(|(c, text, on)| CheckMenuItem::with_id(c.id(), text, true, on, None)),
            like: CheckMenuItem::with_id(TrayChoice::Like.id(), l.like, l.controls, l.liked, None),
            not_for_me: item(TrayChoice::NotForMe, tr!("Not for me"), l.controls),
            sleep: Submenu::with_id("sleep", tr!("Sleep timer"), true),
            sleep_separator: PredefinedMenuItem::separator(),
            shown: RefCell::new(l),
            desktop: CheckMenuItem::with_id(
                TrayChoice::DesktopLyrics.id(),
                tr!("Desktop lyrics"),
                true,
                false,
                None,
            ),
            lock: item(
                TrayChoice::LockDesktopLyrics,
                tr!("Lock desktop lyrics"),
                true,
            ),
            desktop_end: PredefinedMenuItem::separator(),
            desktop_shown: RefCell::new(DesktopLyricsMenu::default()),
            room: item(TrayChoice::LeaveRoom, tr!("Leave the room"), true),
            room_end: PredefinedMenuItem::separator(),
            room_shown: RefCell::new(None),
            show: item(TrayChoice::Show, tr!("Show featherplay"), true),
            quit: item(TrayChoice::Quit, tr!("Quit"), true),
            language: RefCell::new(featherplay_core::i18n::selected()),
        };
        let [off, all, one] = &menu.repeats;
        (menu.repeat.append_items(&[off, all, one])).map_err(|e| format!("tray menu: {e}"))?;
        let separator = PredefinedMenuItem::separator;
        menu.menu
            .append_items(&[
                &menu.header,
                &separator(),
                &menu.play,
                &menu.previous,
                &menu.next,
                &menu.shuffle,
                &menu.repeat,
                &separator(),
                &menu.like,
                &menu.not_for_me,
                &separator(),
                &menu.show,
                &menu.quit,
            ])
            .map_err(|e| format!("tray menu: {e}"))?;
        Ok(menu)
    }

    /// The muda menu, for tray-icon to show.
    pub fn menu(&self) -> Menu {
        self.menu.clone()
    }

    /// Sets the labels for the player's state `s`; only what changed is sent to Windows.
    pub fn show(&self, s: &MenuState) {
        if *self.language.borrow() != s.language {
            self.show_language(s);
        }
        self.show_desktop_lyrics(s.desktop_lyrics);
        self.show_room(s.room);
        let new = labels(s);
        // A click on Like flips the check by itself, whether or not the like then goes
        // through: the player has the last word.
        if self.like.is_checked() != new.liked {
            self.like.set_checked(new.liked);
        }
        // The same goes for these.
        let ticks = [(&self.shuffle, new.order.shuffle)].into_iter();
        let entries = new.order.entries();
        let repeats = self.repeats.iter().zip(entries.iter().map(|(.., on)| *on));
        for (item, on) in ticks.chain(repeats) {
            if item.is_checked() != on {
                item.set_checked(on);
            }
        }
        let mut old = self.shown.borrow_mut();
        if *old == new {
            return;
        }
        if old.order.item != new.order.item {
            self.repeat.set_text(&new.order.item);
        }
        if old.order.enabled != new.order.enabled {
            self.shuffle.set_enabled(new.order.enabled);
            self.repeat.set_enabled(new.order.enabled);
        }
        if old.header != new.header {
            self.header.set_text(&new.header);
        }
        if old.play != new.play {
            self.play.set_text(new.play);
        }
        if old.like != new.like {
            self.like.set_text(new.like);
        }
        if old.controls != new.controls {
            for item in [&self.play, &self.previous, &self.next, &self.not_for_me] {
                item.set_enabled(new.controls);
            }
            self.like.set_enabled(new.controls);
        }
        if old.sleep != new.sleep {
            self.show_sleep(old.sleep.as_ref(), new.sleep.as_ref());
        }
        *old = new;
    }

    /// Sets the entries whose words don't follow the player in the new language; the rest
    /// differ from the labels last set, so `show` sets them too.
    fn show_language(&self, s: &MenuState) {
        *self.language.borrow_mut() = s.language;
        self.previous.set_text(tr!("Previous"));
        self.next.set_text(tr!("Next"));
        self.shuffle.set_text(tr!("Shuffle"));
        for (item, (_, text, _)) in self.repeats.iter().zip(labels(s).order.entries()) {
            item.set_text(text);
        }
        self.not_for_me.set_text(tr!("Not for me"));
        self.desktop.set_text(tr!("Desktop lyrics"));
        self.show.set_text(tr!("Show featherplay"));
        self.quit.set_text(tr!("Quit"));
        if let Some(label) = s.desktop_lyrics.lock_label() {
            self.lock.set_text(label);
        }
        if let Some(room) = s.room {
            self.room.set_text(room.label());
        }
    }

    /// Puts Listen together's entry in, just before Show featherplay, or takes it out, and
    /// sets its label.
    fn show_room(&self, new: Option<RoomMenu>) {
        let mut old = self.room_shown.borrow_mut();
        if *old == new {
            return;
        }
        match (old.is_some(), new) {
            (true, None) => {
                let _ = self.menu.remove(&self.room);
                let _ = self.menu.remove(&self.room_end);
            }
            (false, Some(_)) => {
                let at = self
                    .menu
                    .items()
                    .iter()
                    .position(|i| i.id() == self.show.id())
                    .unwrap_or(0);
                let _ = self.menu.insert_items(&[&self.room, &self.room_end], at);
            }
            _ => {}
        }
        if let Some(room) = new {
            self.room.set_text(room.label());
        }
        *old = new;
    }

    /// Puts the desktop lyrics' group in or takes it out, and sets its check and lock label.
    fn show_desktop_lyrics(&self, new: DesktopLyricsMenu) {
        // A click on the entry flips its check by itself: the strip has the last word.
        if self.desktop.is_checked() != new.on {
            self.desktop.set_checked(new.on);
        }
        let mut old = self.desktop_shown.borrow_mut();
        if *old == new {
            return;
        }
        let had_lock = old.lock_label().is_some();
        // After the sleep timer's submenu and its separator, while they're in.
        let at = DESKTOP_AT
            + if self.shown.borrow().sleep.is_some() {
                2
            } else {
                0
            };
        if old.offered && !new.offered {
            let _ = self.menu.remove(&self.desktop);
            let _ = self.menu.remove(&self.desktop_end);
        } else if !old.offered && new.offered {
            let _ = self
                .menu
                .insert_items(&[&self.desktop, &self.desktop_end], at);
        }
        let label = new.lock_label();
        match (had_lock, label) {
            (true, None) => {
                let _ = self.menu.remove(&self.lock);
            }
            (false, Some(_)) => {
                let _ = self.menu.insert(&self.lock, at + 1);
            }
            _ => {}
        }
        if let Some(label) = label {
            self.lock.set_text(label);
        }
        *old = new;
    }

    /// Puts the sleep timer's submenu in after Not for me, takes it out, or brings its labels
    /// up to date.
    fn show_sleep(&self, old: Option<&SleepLabels>, new: Option<&SleepLabels>) {
        // After the header, its separator, the five controls, a separator, Like and Not
        // for me.
        const AT: usize = 10;
        let Some(new) = new else {
            let _ = self.menu.remove(&self.sleep_separator);
            let _ = self.menu.remove(&self.sleep);
            return;
        };
        if old.is_none() {
            let _ = self.menu.insert(&self.sleep_separator, AT);
            let _ = self.menu.insert(&self.sleep, AT + 1);
        }
        if old.map(|o| &o.item) != Some(&new.item) {
            self.sleep.set_text(&new.item);
        }
        if old.map(|o| o.enabled) != Some(new.enabled) {
            self.sleep.set_enabled(new.enabled);
        }
        if old.map(|o| &o.entries) != Some(&new.entries) {
            while self.sleep.remove_at(0).is_some() {}
            for entry in &new.entries {
                let _ = match entry {
                    Some((c, text, enabled)) => {
                        self.sleep
                            .append(&MenuItem::with_id(c.id(), text, *enabled, None))
                    }
                    None => self.sleep.append(&PredefinedMenuItem::separator()),
                };
            }
        }
    }
}

/// Runs `open`, which shows a menu and returns once it closes, with the process's menus in
/// the taskbar's light or dark mode, as Windows' own menus on the taskbar are; then puts the
/// process's mode back. Only for the menu's life: a forced mode also changes what
/// `ShouldAppsUseDarkMode` reports for the rest of the app.
pub fn in_taskbar_mode<T>(open: impl FnOnce() -> T) -> T {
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
pub enum AppMode {
    /// The system decides (high contrast keeps its own colours).
    Default = 0,
    ForceDark = 2,
    ForceLight = 3,
}

/// The menus' mode for a light or dark taskbar.
pub fn app_mode(light_taskbar: bool, high_contrast: bool) -> AppMode {
    match (high_contrast, light_taskbar) {
        (true, _) => AppMode::Default,
        (false, true) => AppMode::ForceLight,
        (false, false) => AppMode::ForceDark,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use featherplay_core::model::RepeatMode;

    use crate::common::tray::SleepMenu;

    /// In a room, End the room (or Leave the room) comes just before Show featherplay, after
    /// the sleep timer and desktop lyrics' groups, and goes with the room.
    #[test]
    fn the_rooms_entry_comes_before_show_featherplay_while_in_a_room() {
        let menu = TrayMenu::new().expect("a menu");
        let ids = |m: &TrayMenu| -> Vec<String> {
            m.menu.items().iter().map(|i| i.id().0.clone()).collect()
        };
        let mut s = MenuState {
            has_track: true,
            desktop_lyrics: DesktopLyricsMenu {
                offered: true,
                on: true,
                locked: false,
            },
            sleep: Some(SleepMenu::default()),
            room: Some(RoomMenu { host: true }),
            ..MenuState::default()
        };
        menu.show(&s);
        let shown = ids(&menu);
        let at = shown
            .iter()
            .position(|id| id == TrayChoice::LeaveRoom.id())
            .expect("the room's entry");
        assert_eq!(&shown[at + 2..], ["show", "quit"]);
        assert!(
            at > shown
                .iter()
                .position(|id| id == "lock-desktop-lyrics")
                .unwrap()
        );
        assert_eq!(menu.room.text(), "End the room");

        s.room = Some(RoomMenu { host: false });
        menu.show(&s);
        assert_eq!(menu.room.text(), "Leave the room");
        assert_eq!(ids(&menu).len(), shown.len());

        s.room = None;
        menu.show(&s);
        let left = ids(&menu);
        assert_eq!(left.len(), shown.len() - 2);
        assert!(!left.iter().any(|id| id == TrayChoice::LeaveRoom.id()));
    }

    /// The ticks say what the player does, whatever the click on one did to it, and the groups
    /// that come and go stay under the rating.
    #[test]
    fn shuffle_and_repeat_are_ticked_as_the_player_has_them() {
        let menu = TrayMenu::new().expect("a menu");
        let mut s = MenuState {
            has_track: true,
            shuffle: true,
            repeat: RepeatMode::All,
            desktop_lyrics: DesktopLyricsMenu {
                offered: true,
                ..Default::default()
            },
            sleep: Some(SleepMenu::default()),
            ..MenuState::default()
        };
        menu.show(&s);
        let ids: Vec<_> = (menu.menu.items().iter())
            .map(|i| i.id().0.clone())
            .filter(|id| id.parse::<u32>().is_err())
            .collect();
        let after = ["shuffle", "repeat", "like", "not-for-me", "sleep"];
        let at = ids.iter().position(|id| id == "shuffle").unwrap();
        assert_eq!(ids[at..at + 5], after);
        assert_eq!(ids[at + 5], TrayChoice::DesktopLyrics.id());
        let ticks = |menu: &TrayMenu| {
            let [off, all, one] = &menu.repeats;
            [&menu.shuffle, off, all, one].map(CheckMenuItem::is_checked)
        };
        assert_eq!(ticks(&menu), [true, false, true, false]);
        // A click unticks what was ticked, and the player went on as it was.
        menu.shuffle.set_checked(false);
        menu.repeats[1].set_checked(false);
        menu.show(&s);
        assert_eq!(ticks(&menu), [true, false, true, false]);
        (s.shuffle, s.repeat, s.fixed) = (false, RepeatMode::One, true);
        menu.show(&s);
        assert_eq!(ticks(&menu), [false, false, false, true]);
        assert_eq!(menu.repeat.text(), "Repeat · This song");
        assert!(!menu.repeat.is_enabled() && !menu.shuffle.is_enabled());
        assert!(menu.next.is_enabled());
    }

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
