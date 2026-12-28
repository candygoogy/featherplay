//! The menu bar icon's menu: AppKit's own, built with muda (tray-icon shows it on a click).
//! The same entries as Windows' tray menu: a grey first line names the song, then Pause or
//! Play, Previous, Next, Shuffle (checked while it is on) and Repeat's submenu; Like (checked
//! when liked) and Not for me; while its setting is on,
//! the sleep timer's submenu; while lyrics are on, Desktop lyrics (checked while the strip
//! shows) and, while it shows, Lock or Unlock desktop lyrics; in a Listen together room, End
//! the room or Leave the room; Show featherplay and Quit. The labels follow the player
//! (`TrayMenu::show`); the system draws the menu in its own appearance.

use std::cell::RefCell;

use featherplay_core::tr;
use tray_icon::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};

use crate::common::tray::{
    DesktopLyricsMenu, Labels, MenuState, RoomMenu, SleepLabels, TrayChoice, labels,
};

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

    /// Sets the labels for the player's state `s`; only what changed is sent to AppKit.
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
