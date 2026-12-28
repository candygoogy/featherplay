//! Account sign-in and identity selection. Probe builds have no sign-in workers.
use crate::State;
#[cfg(feature = "probe")]
use featherplay_controller::controller::UiEvent;
use featherplay_controller::controller::{AccountAction, Action};
use rune::{Cx, El};

#[cfg(not(feature = "probe"))]
use featherplay_core::session;
#[cfg(all(windows, not(feature = "probe")))]
mod address;
#[cfg(not(feature = "probe"))]
mod browser;
#[cfg(not(feature = "probe"))]
mod paste;
#[cfg(all(windows, not(feature = "probe")))]
mod webview;

mod menu;
mod page;
#[cfg(feature = "probe")]
mod preview;
pub(crate) use menu::question;
#[cfg(not(feature = "probe"))]
use menu::who;
pub(crate) use page::{Kind, face, sleeve};
#[cfg(feature = "probe")]
pub(crate) use preview::{Account, asks_out, named, preview, stay};
#[cfg(feature = "probe")]
use preview::{act, page as shown, people};

#[cfg(not(feature = "probe"))]
mod live;
#[cfg(not(feature = "probe"))]
pub(crate) use live::{
    Account, asks_out, comment_hold, enter, event, hold, idle, named, pending, stay, use_default,
};
#[cfg(not(feature = "probe"))]
use live::{act, page as shown, people, revision};

#[cfg(feature = "probe")]
fn revision(_: &State) -> u64 {
    0
}

#[cfg(feature = "probe")]
fn idle(_: &mut State) -> bool {
    true
}

/// The choice a listener must repeat before leaving their comment drafts behind.
#[derive(PartialEq, Eq)]
pub(crate) enum AccountChange {
    SignIn,
    #[cfg(not(feature = "probe"))]
    Switch,
    #[cfg(not(feature = "probe"))]
    FinishSignIn,
    #[cfg(not(feature = "probe"))]
    Channel(featherplay_ytm::Identity),
    #[cfg(not(feature = "probe"))]
    SignOut,
}

/// The row in the sidebar: the accounts of who is signed in, or the page.
pub(crate) fn open(s: &mut State) {
    if !s.signed_in || !idle(s) {
        s.navigate(crate::Page::Account);
        return;
    }
    s.presses.opened();
    s.account.menu = true;
    enter(s);
}

/// A page can discover expiry before the controller does. In that case the
/// account page would still show the list of identities.
pub(crate) fn sign_in(s: &mut State) {
    if crate::queue::comments::compose::warn(s, AccountChange::SignIn) {
        return;
    }
    #[cfg(not(feature = "probe"))]
    live::offer_sign_in(s);
    #[cfg(feature = "probe")]
    {
        s.account.shown = Some("ways".into());
    }
    s.navigate_with(crate::Page::Account, |_| {});
}

pub(crate) fn consent(s: &mut State) {
    // Never open a redirect URL supplied by the service.
    crate::preferences::open_link(s, "https://music.youtube.com/");
}

pub(crate) fn popover(s: &State) -> Option<El> {
    s.account.menu.then(|| menu::menu(s))
}

/// The list of accounts and that of browsers.
pub(crate) fn close_menu(s: &mut State) {
    s.account.menu = false;
    s.account.which = false;
}

#[cfg(feature = "probe")]
pub(crate) fn hold(_: &mut State, _: &UiEvent) -> bool {
    false
}

#[cfg(feature = "probe")]
pub(crate) fn comment_hold(s: &State) -> Option<&'static str> {
    (s.account.shown.as_deref() == Some("wait")).then_some(page::CHECKING)
}

#[cfg(feature = "probe")]
pub(crate) fn pending(_: &State) -> bool {
    false
}

#[cfg(feature = "probe")]
pub(crate) fn use_default(_: &mut State) {}

pub(crate) fn permit(s: &State, action: &Action) -> bool {
    !pending(s) || during_choice(action)
}

// Other windows and the tray can still send actions while the picker is up.
fn during_choice(action: &Action) -> bool {
    matches!(
        action,
        Action::Account(
            AccountAction::SwitchIdentity(_)
                | AccountAction::SignOut { .. }
                | AccountAction::Set(_)
        ) | Action::Toggle
            | Action::SeekTo(_)
            | Action::SetVolume { .. }
            | Action::TrimMemory
            | Action::Quit
    )
}

#[cfg(feature = "probe")]
pub(crate) fn enter(_: &mut State) {}

#[cfg(feature = "probe")]
pub(crate) fn event(_: &mut State, _: &UiEvent) {}

pub(crate) fn view(s: &State, _cx: &mut Cx<State>, width: f32, gutter: f32) -> El {
    if let Some(page) = shown(s, width, gutter) {
        return page;
    }
    crate::ui::scroll("account-page")
        .gap(crate::ui::tokens::space::PAGE_GAP)
        .child(crate::ui::page_title(&s.theme, &s.tr("Account")))
        .child(
            crate::ui::muted(
                &s.theme,
                &s.tr("You can't change accounts in this session."),
            )
            .max_lines(0),
        )
}

/// The menu goes as the question comes, and the question takes Escape and the
/// focus until it is answered.
#[cfg(all(test, feature = "probe"))]
#[test]
fn signing_out_is_asked_over_the_page_and_escape_stays() {
    use rune::{Env, Key, Runtime, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-home", true).unwrap();
    let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), Env::new(true, 1.));
    rt.set_system_reduced_motion(true);
    rt.frame(0.02);
    let click = |rt: &mut Runtime<State>, key: &str| {
        let [x, y, w, h] = rt.presented(key).unwrap_or_else(|| panic!("no {key}")).0;
        let (x, y) = (x + w * 0.5, y + h * 0.5);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.02);
        rt.frame(0.02);
    };
    let there = |rt: &Runtime<State>, key: &str| rt.presented(key).is_some();
    let focus = |rt: &Runtime<State>| {
        let mut all = rt.elements().into_iter();
        all.find(|e| e.focused).and_then(|e| e.key)
    };
    for answer in ["escape", "account-cancel-out", "account-confirm-out"] {
        click(&mut rt, "account");
        assert!(there(&rt, "account-menu-out"), "{answer}: no menu");
        assert_eq!(rt.state.page, crate::Page::Home, "{answer}: another page");
        click(&mut rt, "account-menu-out");
        assert!(there(&rt, "account-confirm-out"), "{answer}: not asked");
        assert!(!there(&rt, "account-menu-out"), "{answer}: the menu stays");
        assert_eq!(
            focus(&rt).as_deref(),
            Some("account-cancel-out"),
            "{answer}"
        );
        if answer == "escape" {
            rt.key(Key::Escape.into());
            rt.frame(0.02);
            rt.frame(0.02);
        } else {
            click(&mut rt, answer);
        }
        assert!(!there(&rt, "account-confirm-out"), "{answer}: still asked");
        assert_eq!(focus(&rt).as_deref(), Some("account"), "{answer}");
    }
}

/// The accounts may come while the menu is still on its way.
#[cfg(all(test, feature = "probe"))]
#[test]
fn the_menu_makes_room_for_accounts_that_come_while_it_opens() {
    use rune::{Runtime, tooling::HeadlessScopeGuard};

    const DT: f64 = 1. / 60.;
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-home", true).unwrap();
    s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    let mut rt = crate::browse::tests::window(s, (1100., 760.));
    crate::probe::ceilings::settle(&mut rt);
    let (x, y) = rt.find("account").unwrap();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    (0..4).for_each(|_| _ = rt.frame(DT));
    rt.update(|s, _| s.account.shown = Some("menu".into()));
    let bottom = |rt: &Runtime<State>, key: &str| {
        let [_, y, _, h] = rt.presented(key).unwrap().0;
        y + h
    };
    // One frame to build it, and one to learn how high it is.
    (0..3).for_each(|_| _ = rt.frame(DT));
    let early = bottom(&rt, "account-menu-out");
    let edge = bottom(&rt, "account");
    assert!(early < edge, "{early} {edge}");
    (0..40).for_each(|_| _ = rt.frame(DT));
    assert_eq!(bottom(&rt, "account-menu-out"), early);
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn identity_changes_forget_private_navigation_and_signed_out_ratings_send_nothing() {
    use crate::{Page, browse};
    use featherplay_core::model::LikeStatus;
    use featherplay_ytm::Identity;

    let mut s = crate::probe::start("still-home", true).unwrap();
    let track = s.current().unwrap().clone();
    browse::search(&mut s, "private query".into());
    s.navigate(Page::Settings);
    s.back();
    assert_eq!(browse::query(&s), Some("private query"));
    assert!(s.can_forward());

    let brand = Identity::new(0, Some("123")).unwrap();
    s.event(UiEvent::Identity(brand.clone()));
    assert_eq!(s.settings.identity, Some(brand.key()));
    assert_eq!(s.page, Page::Home);
    assert!(browse::query(&s).is_none());
    assert!(!s.can_back() && !s.can_forward());

    s.event(UiEvent::Account { signed_in: false });
    assert_eq!(s.page, Page::Home);
    assert!(s.settings.identity.is_none());
    let mut actions = s.transport.capture_actions();
    assert!(!s.rate(&track, LikeStatus::Like, s.source()));
    s.transport.restore_actions();
    assert_eq!(s.page, Page::Account);
    assert!(s.said().is_some());
    while let Ok(action) = actions.try_recv() {
        assert!(!matches!(action, Action::Rate(..) | Action::RateFrom(..)));
    }
}
