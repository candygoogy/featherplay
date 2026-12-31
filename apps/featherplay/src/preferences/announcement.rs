//! The release notice waits for a pause in input. Later keeps its place by
//! Settings, where a deliberate press asks for the card again.
use std::hash::{DefaultHasher, Hash, Hasher};

use featherplay_controller::updates::{self, Banner, Release};
use featherplay_core::tr;
use rune::{Tx, WakeKey};

use super::table::Tab;
use crate::messages::Message;
use crate::{Page, State, controls, menus, search};

#[derive(Default)]
pub(crate) struct Announcement {
    release: Option<Release>,
    later: bool,
    visible: bool,
    last_input: f64,
}

const WAKE: WakeKey = WakeKey::new(u64::from_be_bytes(*b"announce"));

#[cfg_attr(feature = "probe", allow(dead_code))]
pub(crate) fn offer(s: &mut State, release: Release, later: bool) {
    let news = &mut s.preferences.announcement;
    if news
        .release
        .as_ref()
        .is_none_or(|old| old.version != release.version)
    {
        news.visible = false;
        news.last_input = s.clock;
        news.later = later;
    }
    news.release = Some(release);
}

pub(crate) fn input(s: &mut State, tx: &Tx) {
    let news = &mut s.preferences.announcement;
    if !news.visible {
        news.last_input = tx.clock();
    }
}

pub(crate) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let news = &s.preferences.announcement;
    if news.release.is_none() || news.visible || news.later {
        tx.cancel_wake(WAKE);
        return false;
    }
    let at = news.last_input + 3.;
    if tx.clock() < at {
        tx.wake_at_key(WAKE, at);
        return false;
    }
    tx.cancel_wake(WAKE);
    if blocked(s) || tx.text_focused() || s.rise.button.get() || s.wheel.held() {
        return false;
    }
    s.preferences.announcement.visible = true;
    true
}

fn blocked(s: &State) -> bool {
    s.hidden
        || s.desktop.hidden
        || s.confirm_close
        || menus::visible(s)
        || controls::busy(s)
        || s.sidebar.open
        || search::visible(s)
        || crate::account::pending(s)
        || s.preferences.editing()
        || s.preferences.open.is_some()
        || s.preferences.dropdown.is_some()
        || told(s)
}

/// The page that is open says it too.
pub(super) fn told(s: &State) -> bool {
    s.page == Page::Settings
        && s.preferences.tab == Tab::About
        && s.preferences.search.text.trim().is_empty()
}

pub(crate) fn later(s: &State) -> bool {
    s.preferences.announcement.later
}

pub(crate) fn again(s: &mut State, tx: &mut Tx) {
    let news = &mut s.preferences.announcement;
    if news.later {
        news.later = false;
        news.visible = true;
        s.requested_card();
        crate::shell::close_sidebar(s);
        if tx.press_point().is_none() {
            tx.focus_when_shown("notice-later", true);
        }
    }
}

fn defer(s: &mut State) {
    let news = &mut s.preferences.announcement;
    news.later = true;
    news.visible = false;
}

fn action(s: &State, release: &Release) -> Banner {
    let status = updates::status();
    if status.stamp.newer(updates::CURRENT) == Some(release) {
        status.banner(s.settings.install_updates)
    } else {
        Banner::None
    }
}

/// The update that waits for the card, as a number for what it offers.
pub(crate) fn waits(s: &State) -> Option<u64> {
    let news = &s.preferences.announcement;
    let release = news.release.as_ref()?;
    if !news.visible || told(s) || crate::account::pending(s) {
        return None;
    }
    let mut hash = DefaultHasher::new();
    (&release.version, action(s, release) as u8).hash(&mut hash);
    Some(hash.finish())
}

fn press(s: &mut State, release: &Release, banner: Banner, notes: bool) {
    let news = &s.preferences.announcement;
    if !news.visible || news.release.as_ref() != Some(release) || action(s, release) != banner {
        return;
    }
    #[cfg(not(feature = "probe"))]
    {
        if notes {
            super::update::open_release(s, true);
            return;
        }
        let about = match banner {
            Banner::Ready | Banner::Install | Banner::InstallFailed | Banner::Handed => {
                !super::update::restart(s)
            }
            Banner::Get | Banner::CannotInstall | Banner::Unverified => {
                super::update::open_release(s, false);
                false
            }
            _ => true,
        };
        if about {
            super::search(s, s.tr("Check for updates"));
            s.navigate(Page::Settings);
        }
    }
    #[cfg(feature = "probe")]
    if notes {
        return;
    }
    defer(s);
}

pub(crate) fn message(s: &State) -> Option<Message> {
    let news = &s.preferences.announcement;
    let release = news.release.as_ref()?;
    let banner = action(s, release);
    let version = &release.version;
    let (heading, label) = match banner {
        Banner::Ready | Banner::Install | Banner::Handed => (
            tr!("featherplay {} is ready to install", version),
            if banner == Banner::Ready {
                "Restart to update"
            } else {
                "Install update"
            },
        ),
        Banner::Get | Banner::CannotInstall => (tr!("featherplay {} is out", version), "Get it"),
        Banner::InstallFailed => (tr!("The update to {} didn't install", version), "Try again"),
        Banner::Unverified => (
            tr!("The update to {} couldn't be verified", version),
            "Get it",
        ),
        _ => (tr!("featherplay {} is out", version), /* tr */ "View"),
    };
    let message = match &release.highlight {
        Some(line) => Message::of(heading, tr!("New: {}", line)),
        None => Message::line(heading),
    };
    let mut message = message.update().whole().close("notice-later", defer);
    if !matches!(banner, Banner::Unverified | Banner::CannotInstall) {
        let notes = release.clone();
        let act = move |s: &mut State| press(s, &notes, banner, true);
        let name = s.tr("What's new");
        message = message.button("notice-notes", name, false, act).aside();
    }
    let release = release.clone();
    let act = move |s: &mut State| press(s, &release, banner, false);
    Some(message.button("notice-update", s.tr(label), true, act))
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn an_update_waits_for_a_pause_and_can_be_called_back() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-home", true).unwrap();
    let mut rt = crate::browse::tests::still(s, (1100., 760.));
    let release = Release {
        version: "99.0.0".into(),
        url: updates::SITE.to_owned(),
        highlight: None,
        assets: vec![],
    };
    rt.update(|s, _| offer(s, release.clone(), false));
    rt.frame(2.);
    rt.key(rune::Key::Tab.into());
    rt.key_up(rune::Key::Tab.into());
    // Deliver the queued key two seconds after the offer, before the original wake.
    rt.frame(0.);
    assert_eq!(rt.state.preferences.announcement.last_input, rt.clock());
    rt.frame(1.5);
    assert!(rt.find("notice-later").is_none());
    rt.update(|s, _| s.confirm_close = true);
    rt.frame(2.);
    assert!(rt.find("notice-later").is_none());
    rt.update(|s, _| s.confirm_close = false);
    rt.frame(0.);
    assert!(rt.find("notice-later").is_some());
    assert!(rt.find("dismiss-notice").is_none());
    rt.click("notice-later");
    rt.update(|s, _| offer(s, release, false));
    rt.frame(60.);
    assert!(rt.find("notice-later").is_none());
    rt.click("sidebar-update");
    assert!(rt.find("notice-later").is_some());
    assert!(rt.find("sidebar-update").is_none());
    rt.click("notice-later");
    rt.frame(0.);
    assert!(rt.find("notice-later").is_none());
    assert!(rt.find("sidebar-update").is_some());
    rt.update(|_, tx| tx.focus("sidebar-update", true));
    rt.frame(0.);
    crate::probe::press(&mut rt, rune::Key::Enter);
    rt.step_headless(0.3);
    assert_eq!(rt.presented_focus_key(), Some("notice-later"));
    for key in ["notice-notes", "notice-update"] {
        crate::probe::press(&mut rt, rune::Key::Tab);
        assert_eq!(rt.presented_focus_key(), Some(key));
    }
    let page = rt.state.page;
    crate::probe::press(&mut rt, rune::Key::Escape);
    rt.step_headless(0.3);
    assert!(later(&rt.state) && rt.state.page == page);
    assert!(rt.find("notice-later").is_none());
    assert_eq!(rt.presented_focus_key(), Some("sidebar-update"));
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_deferred_update_keeps_the_foot_in_place() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for size in [(1100., 760.), (900., 470.), (320., 313.33334)] {
        let s = crate::probe::start("still-home-returning", true).unwrap();
        let mut rt = crate::probe::reduced(s, size);
        let drawer = size.0 < 800.;
        if drawer {
            rt.click("sidebar");
            rt.step_headless(0.25);
        }
        let settings @ [_, gear, ..] = rt.presented("settings").unwrap().0;
        let account @ [x, row, w, h] = rt.presented("account").unwrap().0;
        // A rail has the gear above the picture.
        let y = gear.min(row);
        let top = drawer.then(|| rt.presented("sidebar-pages").unwrap().0[1]);
        let release = Release {
            version: "99.0.0".into(),
            url: updates::SITE.to_owned(),
            highlight: Some("A".repeat(80)),
            assets: vec![],
        };
        rt.update(|s, _| offer(s, release, true));
        rt.step_headless(0.25);
        for (key, rect) in [
            ("settings", settings),
            ("account", account),
            ("sidebar-update", [x, y - h, w, h]),
        ] {
            let actual = rt.presented(key).unwrap().0;
            assert!(
                actual
                    .into_iter()
                    .zip(rect)
                    .all(|(a, b)| (a - b).abs() < 0.01),
                "{key} at {actual:?}, expected {rect:?}"
            );
        }
        if let Some(top) = top {
            let [_, start, _, room] = rt.presented("sidebar-pages").unwrap().0;
            assert_eq!(start, top);
            assert!(room >= h);
        }
        // The drawer can leave the pointer directly over the card it requested.
        rt.click("sidebar-update");
        rt.step_headless(0.35);
        assert!(rt.find("notice-later").is_some());
        rt.click("notice-later");
        rt.step_headless(0.25);
        if drawer {
            rt.click("sidebar");
            rt.step_headless(0.25);
        }
        rt.update(|_, tx| tx.focus("sidebar-update", true));
        rt.frame(0.);
        crate::probe::press(&mut rt, rune::Key::Enter);
        rt.step_headless(0.25);
        assert_eq!(rt.presented_focus_key(), Some("notice-later"));
        crate::probe::press(&mut rt, rune::Key::Enter);
        rt.step_headless(0.25);
        let back = if drawer { "sidebar" } else { "sidebar-update" };
        assert_eq!(rt.presented_focus_key(), Some(back));
    }
}
