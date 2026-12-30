//! The desktop owns both entries. Serialize reads and edits and show the
//! observed result, including when another application manages an AppImage.
//! What is asked for meanwhile is shown at once and done next.
use featherplay_controller::task;
use featherplay_platform::autostart::{Autostart, launch_path};

use super::State;
use super::form::{Form, Row};
use super::table::Entry;

pub(super) struct Entries {
    busy: bool,
    /// What was asked for last, for each of the two, until it is done.
    wanted: Wanted,
    login: Option<bool>,
    #[cfg(target_os = "linux")]
    menu: Option<featherplay_platform::app_menu::State>,
}

impl Default for Entries {
    fn default() -> Self {
        Self {
            busy: false,
            wanted: Wanted::default(),
            // The probe has no desktop to ask, and shows it turned on.
            login: cfg!(feature = "probe").then_some(true),
            #[cfg(target_os = "linux")]
            menu: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Wanted {
    login: Option<bool>,
    #[cfg(target_os = "linux")]
    menu: Option<bool>,
}

impl Entries {
    /// What is to be done now. Nothing while something is.
    fn starts(&mut self) -> Option<Wanted> {
        (!std::mem::replace(&mut self.busy, true)).then_some(self.wanted)
    }

    /// Whether something else was asked for since this began.
    fn ends(&mut self, done: Wanted) -> bool {
        self.busy = false;
        if self.wanted.login == done.login {
            self.wanted.login = None;
        }
        #[cfg(target_os = "linux")]
        if self.wanted.menu == done.menu {
            self.wanted.menu = None;
        }
        self.wanted != Wanted::default()
    }
}

pub(super) fn refresh(s: &mut State) {
    if cfg!(feature = "probe") || s.transport.catalog.fixtures().is_some() {
        return;
    }
    let Some(wanted) = s.preferences.startup_apps.starts() else {
        return;
    };
    let post = s.post();
    task::blocking_detached(&s.transport.runtime, move || {
        let mut login_failed = false;
        let login = Autostart::for_user().ok().map(|app| {
            if let Some(on) = wanted.login {
                login_failed = if on {
                    launch_path().and_then(|path| app.enable(&path))
                } else {
                    app.disable()
                }
                .is_err();
            }
            app.state().on()
        });
        if wanted.login.is_some() && login.is_none() {
            login_failed = true;
        }
        #[cfg(target_os = "linux")]
        let mut menu_failed = false;
        #[cfg(not(target_os = "linux"))]
        let menu_failed = false;
        #[cfg(target_os = "linux")]
        let menu = featherplay_platform::installer::running_appimage().and_then(|(image, dir)| {
            use featherplay_platform::app_menu::{AppMenu, State};
            let menu = AppMenu::for_user().ok()?;
            if let Some(on) = wanted.menu
                && !matches!(menu.state(&image), State::ByOtherApp(_))
            {
                menu_failed = if on {
                    menu.add(&image, &dir)
                } else {
                    menu.remove()
                }
                .is_err();
            }
            Some(menu.state(&image))
        });
        #[cfg(target_os = "linux")]
        if wanted.menu.is_some() && menu.is_none() {
            menu_failed = true;
        }
        post.send(move |s: &mut State| {
            let entries = &mut s.preferences.startup_apps;
            entries.login = login;
            #[cfg(target_os = "linux")]
            {
                entries.menu = menu;
            }
            if entries.ends(wanted) {
                refresh(s);
            }
            if let Some(message) = failure_notice(login_failed, menu_failed) {
                s.notice(s.tr(message));
            }
        });
    });
}

fn failure_notice(login_failed: bool, menu_failed: bool) -> Option<&'static str> {
    if login_failed {
        Some(
            /* tr */ "Couldn't change whether featherplay starts when you sign in.",
        )
    } else if menu_failed {
        Some(/* tr */ "Couldn't change the app menu entry.")
    } else {
        None
    }
}

/// Whether it starts with the desktop, once the desktop has said so.
pub(super) fn at_login(s: &State) -> Option<bool> {
    let entries = &s.preferences.startup_apps;
    entries.wanted.login.or(entries.login)
}

#[cfg(not(target_os = "linux"))]
pub(super) fn menu_shown(_: &State) -> bool {
    false
}

/// Only an AppImage puts itself there.
#[cfg(target_os = "linux")]
pub(super) fn menu_shown(s: &State) -> bool {
    s.preferences.startup_apps.menu.is_some()
}

pub(super) fn login(f: &Form<'_>, e: &Entry) -> Row {
    match at_login(f.s) {
        Some(on) => f.switch(e, on, move |s: &mut State| {
            s.preferences.startup_apps.wanted.login = Some(!on);
            refresh(s);
        }),
        None if f.s.preferences.startup_apps.busy => f.quiet(&f.tr("Checking…")),
        None => f.press("pref-refresh-login", "Check startup settings", refresh),
    }
}

#[cfg(not(target_os = "linux"))]
pub(super) fn menu(_: &Form<'_>, _: &Entry) -> Row {
    Row::default()
}

#[cfg(target_os = "linux")]
pub(super) fn menu(f: &Form<'_>, e: &Entry) -> Row {
    use featherplay_platform::app_menu::State as Menu;

    match f.s.preferences.startup_apps.menu {
        Some(Menu::ByOtherApp(_)) => f
            .quiet(&f.tr("Unavailable"))
            .text(f.tr("Another app manages this app menu entry.")),
        ref menu => {
            let wanted = f.s.preferences.startup_apps.wanted.menu;
            let on = wanted.unwrap_or(matches!(menu, Some(Menu::On)));
            f.switch(e, on, move |s: &mut State| {
                s.preferences.startup_apps.wanted.menu = Some(!on);
                refresh(s);
            })
        }
    }
}

#[cfg(test)]
#[test]
fn what_is_asked_for_during_a_change_is_done_after_it() {
    let mut entries = Entries::default();
    entries.wanted.login = Some(false);
    let first = entries.starts().unwrap();
    entries.wanted.login = Some(true);
    assert_eq!(entries.starts(), None);
    assert!(entries.ends(first));
    let second = entries.starts().unwrap();
    assert_eq!(second.login, Some(true));
    #[cfg(target_os = "linux")]
    {
        entries.wanted.menu = Some(true);
        assert!(entries.ends(second));
        let third = entries.starts().unwrap();
        assert_eq!((third.login, third.menu), (None, Some(true)));
        assert!(!entries.ends(third));
    }
    #[cfg(not(target_os = "linux"))]
    assert!(!entries.ends(second));
}

#[cfg(test)]
#[test]
fn failure_notice_names_the_entry_that_failed() {
    assert_eq!(failure_notice(false, false), None);
    assert_eq!(
        failure_notice(false, true),
        Some("Couldn't change the app menu entry.")
    );
    assert_eq!(
        failure_notice(true, false),
        Some("Couldn't change whether featherplay starts when you sign in.")
    );
    assert_eq!(
        failure_notice(true, true),
        Some("Couldn't change whether featherplay starts when you sign in.")
    );
}
