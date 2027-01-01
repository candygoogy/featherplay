use super::{
    Account, AccountAction, AccountEvent, AccountIdentity, Action, Gate, Identity, Step, UiEvent,
};
use crate::account::page::Act;
use featherplay_controller::catalog::Source;

fn item(identity: Identity, active: bool) -> AccountIdentity {
    AccountIdentity {
        identity,
        active,
        name: "Listener".into(),
        handle: None,
        has_channel: true,
        premium: None,
        byline: None,
        account: None,
        photo: None,
    }
}

fn session() -> featherplay_ytm::YtMusic {
    let base = Identity::default();
    featherplay_ytm::YtMusic::resume("SAPISID=test;", &base, "1.20261101.01.00").unwrap()
}

fn live() -> Source {
    Source::Live(session())
}

fn with_comment(
    source: Source,
    sending: bool,
) -> (
    crate::State,
    impl Fn(&crate::State) -> bool,
    tokio::runtime::Runtime,
) {
    use crate::{Page, State, queue::comments::compose, transport::Transport};

    // Re-entering a page can start sidebar reads. Never poll them in this fixture.
    let idle = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut s = State::new(Transport::stalled(), crate::state::bridge().1).started();
    s.transport.runtime = idle.handle().clone();
    s.transport.catalog.set(source);
    s.show(Page::Account);
    s.event(UiEvent::Account { signed_in: true });
    s.account.source = Some(s.source());
    let kept = compose::fixture_comment(&mut s, sending);
    (s, kept, idle)
}

fn press(s: &mut crate::State, act: Act) {
    let revision = s.account.revision;
    super::act(s, &mut rune::Tx::default(), revision, act);
}

fn show_warning(s: &mut crate::State) {
    use crate::messages;
    let _ = messages::view(s, messages::Room::new((1100., 760.), None, 0.));
    messages::poll(s, &mut rune::Tx::default());
}

#[test]
fn switching_google_accounts_warns_before_replacing_a_draft_or_pending_comment() {
    for sending in [false, true] {
        let (mut s, kept, _idle) = with_comment(live(), sending);
        s.show(crate::Page::Home);
        let before = s.messages.last();
        s.account.menu = true;
        press(&mut s, Act::Switch);
        assert!(s.account.step == Step::Manage && s.messages.last() > before);
        assert!(kept(&s));
        show_warning(&mut s);

        s.account.menu = true;
        press(&mut s, Act::Switch);
        assert!(s.account.step == Step::Methods && kept(&s));
        let mut sent = s.transport.capture_actions();
        super::check(&mut s, String::new());
        assert!(matches!(
            sent.try_recv(),
            Ok(Action::Account(AccountAction::SignIn(_)))
        ));
        s.event(UiEvent::AccountNotice(super::AccountEvent::SignInFailed(
            "offline".into(),
        )));
        assert!(kept(&s));
        press(&mut s, Act::Keep);
        assert!(s.account.step == Step::Manage && kept(&s));
        s.event(UiEvent::AskIdentity);
        assert!(!kept(&s));
    }
}

#[test]
fn reconnecting_with_a_different_login_releases_the_old_draft_slot() {
    let original = live();
    let (mut s, kept, _idle) = with_comment(original.clone(), false);
    let other = featherplay_ytm::YtMusic::resume(
        "SAPISID=other;",
        &Identity::default(),
        "1.20261101.01.00",
    )
    .unwrap();
    for (source, same_login) in [(original, true), (Source::Live(other), false)] {
        *s.messages = Default::default();
        s.transport.catalog.set(Source::Unreachable);
        s.event(UiEvent::Unreachable);
        super::follow(&mut s, &UiEvent::Unreachable);
        s.transport.catalog.set(source);
        s.event(UiEvent::Account { signed_in: true });
        super::follow(&mut s, &UiEvent::Account { signed_in: true });
        assert_eq!(kept(&s), same_login);
        let said = s.said().unwrap_or_default();
        assert_eq!(said.contains("unsent comment was cleared"), !same_login);
    }
}

#[test]
fn missing_saved_channel_keeps_its_draft_when_the_default_takes_over() {
    let saved = Identity::new(0, Some("321")).unwrap();
    let api = session();
    let original = Source::Live(api.as_identity(&saved).unwrap());
    let (mut s, kept, _idle) = with_comment(original.clone(), false);
    s.transport.catalog.set(Source::Live(api));
    s.event(UiEvent::Identity(Identity::default()));
    assert!(kept(&s), "the saved channel lost its draft");
    assert!(super::comment_hold(&s).is_none());

    // Switching back takes a single press, even with an unfinished draft.
    let mut sent = s.transport.capture_actions();
    s.account.identities = vec![item(saved.clone(), false)];
    press(&mut s, Act::Pick(saved.key()));
    assert!(
        matches!(sent.try_recv(), Ok(Action::Account(AccountAction::SwitchIdentity(id))) if id == saved)
    );
    assert!(super::comment_hold(&s).is_some());
    s.transport.catalog.set(original);
    s.event(UiEvent::Identity(saved));
    assert!(kept(&s) && super::comment_hold(&s).is_none());
}

#[test]
fn refused_saved_channel_keeps_the_editor_locked_if_fallback_also_fails_during_sign_in() {
    let saved = Identity::new(0, Some("321")).unwrap();
    let original = Source::Live(session().as_identity(&saved).unwrap());
    let (mut s, kept, _idle) = with_comment(original, false);
    s.account.transition(Step::Checking);
    s.event(UiEvent::Identity(saved));
    assert_eq!((kept(&s), super::comment_hold(&s).is_some()), (true, true));
    s.event(UiEvent::Account { signed_in: false });
    assert!(!kept(&s));
}

#[test]
fn refused_manual_switch_settles_song_and_album_ratings_and_keeps_the_editor() {
    use featherplay_core::model::{LikeStatus, TrackId};

    let (mut s, kept, _idle) = with_comment(live(), false);
    let source = s.account.source.clone().unwrap();
    let mut sent = s.transport.capture_actions();
    let song = TrackId("a song".into());
    assert!(crate::menus::rate(&mut s, &song, LikeStatus::Like, source));
    assert!(matches!(sent.try_recv(), Ok(Action::RateFrom(..))));
    s.menus.rating_album = Some(crate::album_actions::pending_likes());
    assert!(crate::menus::unanswered(&s, |id| id == &song));

    let target = Identity::new(0, Some("321")).unwrap();
    s.account.transition(Step::Switching(target));
    s.event(UiEvent::Identity(Identity::default()));
    assert!(kept(&s) && super::comment_hold(&s).is_none() && s.account.message.is_some());
    assert!(!crate::menus::unanswered(&s, |_| true));
    assert!(s.menus.rating_album.is_none());
}

#[test]
fn signing_out_only_accepts_a_current_warning_for_the_same_choice() {
    for pending in [false, true] {
        let (mut s, kept, _idle) = with_comment(live(), pending);
        let mut sent = s.transport.capture_actions();
        for act in [Act::Switch, Act::AskOut] {
            let before = s.messages.last();
            press(&mut s, act);
            assert!(
                s.account.step == Step::Manage && s.messages.last() > before,
                "spent another action's warning"
            );
            show_warning(&mut s);
        }
        let dismissed = s.messages.last();
        s.withdraw(dismissed);
        press(&mut s, Act::AskOut);
        assert!(s.account.step == Step::Manage, "spent a dismissed warning");
        press(&mut s, Act::AskOut);
        assert!(s.account.step == Step::Manage, "spent an unseen warning");
        show_warning(&mut s);
        s.notice("Another message");
        press(&mut s, Act::AskOut);
        assert!(s.account.step == Step::Manage, "spent a replaced warning");
        assert!(sent.try_recv().is_err() && kept(&s));
        show_warning(&mut s);
        press(&mut s, Act::AskOut);
        assert!(s.account.step == Step::ConfirmOut && kept(&s));
        press(&mut s, Act::Out);
        assert!(matches!(
            sent.try_recv(),
            Ok(Action::Account(AccountAction::SignOut { .. }))
        ));
        s.event(UiEvent::Identity(Identity::default()));
        assert!(kept(&s) && super::comment_hold(&s).is_some());
        s.event(UiEvent::Account { signed_in: false });
        assert!(!kept(&s));
    }
}

#[test]
fn signing_in_after_expiry_warns_before_replacing_a_draft_or_pending_comment() {
    use crate::{Page, State, queue::comments::compose, transport::Transport};

    for signed_in in [true, false] {
        for sending in [false, true] {
            let mut s = State::new(Transport::stalled(), crate::state::bridge().1).started();
            s.signed_in = signed_in;
            let sign_in = |s: &mut State| {
                if signed_in {
                    crate::account::sign_in(s);
                } else {
                    // The Music account row in Settings goes straight to the page.
                    s.navigate(Page::Account);
                }
            };
            let kept = compose::fixture_comment(&mut s, sending);
            let before = s.messages.last();
            sign_in(&mut s);
            assert!(
                s.page != Page::Account && s.account.step == Step::Manage,
                "opened sign-in without warning"
            );
            assert!(s.messages.last() > before && kept(&s));
            show_warning(&mut s);
            sign_in(&mut s);
            assert_eq!(s.page, Page::Account);
            assert!((!signed_in || s.account.step == Step::Methods) && kept(&s));
            s.event(UiEvent::AskIdentity);
            assert!(!kept(&s));
        }
    }
}

#[test]
fn an_expired_session_says_once_that_an_unsent_comment_is_gone() {
    use crate::{Page, State, queue::comments::compose, transport::Transport};

    let mut s = State::new(Transport::stalled(), crate::state::bridge().1).started();
    s.account.source = Some(s.source());
    // The account page already says to sign in again.
    for page in [Page::Library, Page::Account] {
        for draft in [true, false] {
            s.page = page;
            *s.messages = Default::default();
            if draft {
                let _ = compose::fixture_comment(&mut s, false);
            }
            for event in [
                UiEvent::AccountNotice(AccountEvent::SessionExpired),
                UiEvent::Account { signed_in: false },
            ] {
                // The queue clears the draft; `event` leaves the account out in tests.
                crate::queue::event(&mut s, &event);
                super::follow(&mut s, &event);
            }
            let said = s.said().unwrap_or_default();
            assert_eq!(said.contains("unsent comment was cleared"), draft, "{said}");
        }
    }
}

#[test]
fn a_new_draft_during_sign_in_stops_the_returning_result() {
    use crate::{State, queue::comments::compose, transport::Transport};

    let mut s = State::new(Transport::stalled(), crate::state::bridge().1).started();
    s.signed_in = true;
    crate::account::sign_in(&mut s);
    assert!(s.account.step == Step::Methods);
    let kept = compose::fixture_comment(&mut s, false);
    let mut sent = s.transport.capture_actions();
    let before = s.messages.last();
    super::check(&mut s, String::new());
    assert!(
        sent.try_recv().is_err(),
        "accepted a result over a new draft"
    );
    assert!(s.account.step == Step::Methods && s.messages.last() > before && kept(&s));
    show_warning(&mut s);
    crate::account::sign_in(&mut s);
    super::check(&mut s, String::new());
    assert!(matches!(
        sent.try_recv(),
        Ok(Action::Account(AccountAction::SignIn(_)))
    ));

    assert!(s.account.step == Step::Checking);
    // The discussion can still be open beside the account page.
    let size = (360., 240.);
    let spec = rune::AppSpec::without_init("comments", size, compose::fixture_editor);
    let mut rt = rune::App::new(spec)
        .with_state(s)
        .headless_runtime(size, rune::Env::new(true, 1.));
    rt.frame(0.);
    rt.update(|_, tx| tx.focus("comment-editor", true));
    rt.frame(0.);
    rt.key(rune::Key::Text(" during validation".into()).into());
    rt.frame(0.);
    let changed = !kept(&rt.state);
    rt.state.event(UiEvent::AskIdentity);
    assert!(!kept(&rt.state), "draft crossed the account boundary");
    assert!(!changed, "replacement cleared text typed during validation");
}

#[test]
fn session_check_sign_in_opens_the_methods_without_signing_out() {
    use crate::{Page, State, transport::Transport};
    let mut s = State::new(Transport::stalled(), crate::state::bridge().1).started();
    let source = live();
    s.transport.catalog.set(source.clone());
    s.account.source = Some(std::sync::Arc::new(source));
    s.signed_in = true;
    s.account.identities = vec![item(Identity::default(), true)];
    crate::account::sign_in(&mut s);
    assert_eq!(s.page, Page::Account);
    assert!(s.account.step == Step::Methods);
    assert_eq!(s.account.identities.len(), 1);
    assert!(matches!(s.transport.catalog.source(), Source::Live(_)));
}

#[test]
fn expired_identity_lookup_offers_retry_and_sign_in_in_the_picker() {
    use crate::{Page, State, transport::Transport};
    let mut s = State::new(Transport::stalled(), crate::state::bridge().1).started();
    s.transport.catalog.set(live());
    s.event(UiEvent::AskIdentity);
    assert_eq!(
        s.account.gate(&UiEvent::Account { signed_in: true }),
        Gate::Read
    );
    super::lookup_failed(&mut s, featherplay_ytm::ApiError::AuthExpired);
    assert_eq!(s.page, Page::Account);
    assert!(s.account.ask && !s.signed_in);
    assert_eq!(s.account.message.as_deref(), Some("Your session has ended"));
    let mut sent = s.transport.capture_actions();
    let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), rune::Env::new(true, 1.));
    rt.set_system_reduced_motion(true);
    rt.frame(0.);
    assert!(rt.find("account-refresh").is_some());
    rt.key(rune::Key::Escape.into());
    rt.key_up(rune::Key::Escape.into());
    rt.frame(0.1);
    assert!(
        !std::iter::from_fn(|| sent.try_recv().ok())
            .any(|a| matches!(a, Action::Account(AccountAction::SwitchIdentity(_))))
    );
    assert!(rt.find("account-default").is_none());
    super::lookup_failed(
        &mut rt.state,
        featherplay_ytm::ApiError::Network("offline".into()),
    );
    assert!(rt.state.account.default_choice().is_none());
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("Try again"))
    );
    let (x, y) = rt.find("account-switch").expect("Sign in");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.1);
    assert!(rt.find("account-methods").is_some());
    assert!(matches!(
        rt.state.transport.catalog.source(),
        Source::Live(_)
    ));
    assert!(!std::iter::from_fn(|| sent.try_recv().ok()).any(|a| matches!(a, Action::Account(_))));
}

#[test]
fn confirmation_is_required_and_only_works_once() {
    let mut account = Account::default();
    assert!(account.confirm_out().is_none());
    account.ask_out();
    account.clear = true;
    account.transition(Step::Manage);
    assert!(account.confirm_out().is_none());
    // Asked again, clearing is off again.
    account.ask_out();
    assert!(matches!(
        account.confirm_out(),
        Some(Action::Account(AccountAction::SignOut { clear: false }))
    ));
    assert!(account.confirm_out().is_none());
}

#[test]
fn cancelling_and_reopening_the_same_method_invalidates_its_reply() {
    let mut account = Account::default();
    for method in [|| Step::Browser("Test"), || Step::Paste] {
        account.transition(method());
        let revision = account.revision;
        account.transition(Step::Methods);
        account.transition(method());
        assert_ne!(revision, account.revision);
    }
}

#[tokio::test]
async fn a_suggested_brand_channel_remains_selectable_until_the_switch_succeeds() {
    let current = Identity::default();
    let brand = Identity::new(0, Some("123")).unwrap();
    let mut account = Account::default();
    assert_eq!(account.gate(&UiEvent::AskIdentity), Gate::Start);
    assert_eq!(account.gate(&UiEvent::SignInNotSaved), Gate::Pass);
    let signed_in = UiEvent::Account { signed_in: true };
    assert_eq!(account.gate(&signed_in), Gate::Read);
    assert!(account.ask && account.unsaved);
    assert!(!account.show_unsaved_notice());
    assert_eq!(account.gate(&signed_in), Gate::Wait);
    assert_eq!(
        account.gate(&UiEvent::Identity(current.clone())),
        Gate::Wait
    );
    let list = vec![item(current.clone(), false), item(brand.clone(), true)];
    let lookup = tokio::spawn(async move { list });
    account.loading = Some(lookup.abort_handle());
    assert!(account.default_choice().is_none());
    assert!(!account.listed(lookup.await.unwrap(), &current));
    assert_eq!(account.default_choice(), Some(brand.clone()));
    assert_eq!(account.gate(&signed_in), Gate::Wait);
    account.transition(Step::Switching(brand.clone()));
    assert!(account.default_choice().is_none());
    assert_eq!(account.gate(&UiEvent::Identity(current)), Gate::Wait);
    assert!(account.message.is_some() && account.ask);
    assert_eq!(account.default_choice(), Some(brand.clone()));
    account.transition(Step::Switching(brand.clone()));
    assert_eq!(account.gate(&signed_in), Gate::Wait);
    assert_eq!(account.gate(&UiEvent::Identity(brand)), Gate::Release);
    assert!(!account.ask && account.identities[1].active && account.message.is_none());
    assert_eq!(account.gate(&signed_in), Gate::Pass);
    assert!(account.show_unsaved_notice());
    account.transition(Step::Manage);
    assert_eq!(account.gate(&signed_in), Gate::Pass);
    assert!(
        !account.show_unsaved_notice(),
        "reconnect repeated the toast"
    );
    assert!(account.unsaved);
}

/// The photo of an account is wherever its name is.
#[test]
fn the_photo_of_the_account_is_asked_for_everywhere() {
    use crate::{Page, State, transport::Transport};
    use rune::Env;
    use std::sync::Arc;

    let (base, live) = (Identity::default(), live());
    let mut s = State::new(Transport::stalled(), crate::state::bridge().1).started();
    s.transport.catalog.set(live.clone());
    s.signed_in = true;
    s.account.source = Some(Arc::new(live));
    let mut own = item(base, true);
    own.photo = Some("https://yt3.ggpht.com/someone=s48-c".into());
    own.handle = Some(" @listener ".into());
    s.account.identities = vec![own];
    s.navigate(Page::Account);
    s.account.menu = true;
    let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), Env::new(true, 1.));
    rt.set_system_reduced_motion(true);
    (0..3).for_each(|_| _ = rt.frame(0.02));
    let all = rt.elements();
    let photos = all.iter().filter(|e| e.path.ends_with("/account-photo"));
    for (place, side) in [
        ("sidebar-panel", 24.),
        ("account-menu", 32.),
        ("page-content", 40.),
    ] {
        let photo = photos.clone().find(|e| e.path.contains(place));
        let photo = photo.unwrap_or_else(|| panic!("no photo in {place}"));
        assert_eq!((photo.rect[2], photo.radius), (side, side * 0.5), "{place}");
    }
    // The menu says which account of that name it is, the row does not.
    let handles = all
        .iter()
        .filter(|e| e.text.as_deref() == Some("@listener"));
    let mut handles = handles.map(|e| e.path.as_str());
    assert!(handles.clone().any(|path| path.contains("account-menu")));
    assert!(!handles.any(|path| path.contains("sidebar-panel") && !path.contains("account-menu")));
}

/// Several identities, asked for by a session without a choice of its own.
#[test]
fn the_account_that_the_session_acts_as_is_marked() {
    let raw = include_str!("../../../../../crates/ytm/tests/fixtures/account_switcher.json");
    let current = Identity::default();
    let answer = featherplay_ytm::convert::accounts(raw, &current).unwrap();
    let mut account = Account::default();
    account.listed(answer.clone(), &current);
    assert_eq!(account.premium, Some(false));
    account.switched(&answer[1].identity);
    assert_eq!(account.premium, Some(true));
    let mut unknown = answer.clone();
    unknown[1].premium = None;
    unknown[1].active = true;
    unknown[0].active = false;
    account.listed(unknown, &answer[1].identity);
    assert_eq!(account.premium, Some(true));
    account.switched(&answer[3].identity);
    assert_eq!(account.premium, Some(false));
    account.gate(&UiEvent::AskIdentity);
    assert_eq!(account.premium, None);
    let marked = |list: Vec<AccountIdentity>, current: &Identity| {
        let mut account = Account::default();
        assert!(!account.listed(list, current));
        let on = account.identities.iter().filter(|a| a.active);
        on.map(|a| a.identity.key()).collect::<Vec<_>>()
    };
    assert_eq!(marked(answer.clone(), &current), ["2"]);
    // The account's own menu knows better than what the switcher suggests.
    let mut told = answer.clone();
    let info = featherplay_ytm::AccountInfo {
        name: told[2].name.clone(),
        handle: None,
        photo: None,
    };
    super::acts_as(&mut told, &info);
    assert_eq!(marked(told, &current), ["0/100000000000000000002"]);
    // Two have this name, so it says nothing.
    let mut told = answer.clone();
    let name = told[0].name.clone();
    super::acts_as(&mut told, &featherplay_ytm::AccountInfo { name, ..info });
    assert_eq!(marked(told, &current), ["2"]);
    // An answer that marks nobody.
    let mut none = answer;
    none.iter_mut().for_each(|a| a.active = false);
    none.rotate_left(2);
    assert_eq!(marked(none.clone(), &current), ["1"]);
    let chosen = none[0].identity.clone();
    assert_eq!(marked(none, &chosen), [chosen.key()]);
}

#[test]
fn a_stored_session_or_a_single_identity_skips_the_picker() {
    let mut account = Account::default();
    let signed_in = UiEvent::Account { signed_in: true };
    assert_eq!(account.gate(&signed_in), Gate::Pass);
    assert_eq!(account.gate(&UiEvent::AskIdentity), Gate::Start);
    assert_eq!(account.gate(&signed_in), Gate::Read);
    assert!(account.listed(vec![item(Identity::default(), true)], &Identity::default()));
    assert_eq!(account.gate(&signed_in), Gate::Pass);
    assert!(!account.ask);
}

#[test]
fn failed_read_waits_for_retry_or_explicit_default() {
    let mut account = Account::default();
    account.gate(&UiEvent::AskIdentity);
    account.gate(&UiEvent::Account { signed_in: true });
    assert!(!account.listed(Vec::new(), &Identity::default()));
    assert!(account.message.is_some() && account.ask);
    assert_eq!(account.default_choice(), Some(Identity::default()));
    account.expired = true;
    assert!(account.default_choice().is_none());
    assert!(!account.listed(Vec::new(), &Identity::default()));
    assert_eq!(account.default_choice(), Some(Identity::default()));
    account.transition(Step::Switching(Identity::default()));
    assert_eq!(
        account.gate(&UiEvent::Identity(Identity::default())),
        Gate::Release
    );
    assert!(!account.ask);
}

#[test]
fn replacement_and_sign_out_discard_old_choices() {
    let mut account = Account::default();
    let signed_in = UiEvent::Account { signed_in: true };
    account.gate(&UiEvent::AskIdentity);
    account.gate(&UiEvent::SignInNotSaved);
    account.gate(&signed_in);
    account.transition(Step::Switching(Identity::default()));
    let revision = account.revision;
    assert_eq!(account.gate(&UiEvent::AskIdentity), Gate::Start);
    assert_ne!(account.revision, revision);
    assert!(!account.unsaved && account.default_choice().is_none());
    assert_eq!(
        account.gate(&UiEvent::Identity(Identity::default())),
        Gate::Wait
    );
    assert_eq!(account.gate(&signed_in), Gate::Read);
    let reading = account.revision;
    assert_eq!(
        account.gate(&UiEvent::Account { signed_in: false }),
        Gate::Pass
    );
    assert_ne!(account.revision, reading);
    assert!(!account.ask && account.default_choice().is_none());
    assert_eq!(account.gate(&signed_in), Gate::Pass);
}

#[test]
fn account_writes_are_blocked_while_choosing() {
    use crate::account::during_choice;
    use featherplay_core::model::{LikeStatus, TrackId};
    assert!(!during_choice(&Action::Rate(
        TrackId("song".into()),
        LikeStatus::Like
    )));
    assert!(during_choice(&Action::Account(
        AccountAction::SwitchIdentity(Identity::default())
    )));
    assert!(during_choice(&Action::Account(AccountAction::SignOut {
        clear: false
    })));
}

/// The list is read again under a press, at once or by way of its loading.
#[test]
fn a_press_never_picks_an_account_that_came_under_it() {
    use crate::{Page, State, browse::tests::nth, transport::Transport};
    use rune::{Env, Runtime};
    use std::sync::Arc;

    let [a, b] = [Some("1"), Some("2")].map(|id| Identity::new(0, id).unwrap());
    let live = live();
    let mut wrong = Vec::new();
    // A release where the press was, without a move, is still that of the row it
    // began on, wherever that is by now. After a move it is nobody's.
    for (loads, moves) in [(false, 0.), (false, 1.), (true, 0.), (true, 1.)] {
        let mut s = State::new(Transport::stalled(), crate::state::bridge().1).started();
        let mut sent = s.transport.capture_actions();
        s.transport.catalog.set(live.clone());
        s.page = Page::Account;
        s.account.source = Some(Arc::new(live.clone()));
        s.account.ask = true;
        s.account.identities = vec![item(a.clone(), true), item(b.clone(), false)];
        fn view(s: &State, _: &mut rune::Cx<State>) -> rune::El {
            super::page(s, 800., 0.).unwrap()
        }
        let mut rt = Runtime::new(s, view, (800., 700.), Env::new(true, 1.));
        rt.frame(0.);
        let first = |rt: &Runtime<State>| nth(rt, "account-pick-", 0);
        let (x, y) = rt.find(&first(&rt).unwrap()).unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(0.02);
        if loads {
            let never = std::future::pending::<()>();
            let task = rt.state.transport.runtime.spawn(never);
            rt.update(|s, _| s.account.loading = Some(task.abort_handle()));
            rt.frame(0.02);
            assert!(first(&rt).is_none());
        }
        rt.update(|s, _| {
            s.account.loading = None;
            s.account.identities.reverse();
        });
        rt.frame(0.02);
        assert_eq!(
            rt.find(&first(&rt).unwrap()),
            Some((x, y)),
            "it has b there"
        );
        rt.pointer_up(x, y + moves);
        rt.frame(0.005);
        rt.frame(0.1);
        let own = match sent.try_recv() {
            Err(_) => true,
            Ok(Action::Account(AccountAction::SwitchIdentity(to))) => moves == 0. && to == a,
            Ok(_) => false,
        };
        if !own {
            wrong.push(("press", loads));
        }
        rt.update(|s, _| s.account.transition(Step::Manage));
        rt.frame(1.);
        // A press of its own does pick it.
        let (x, y) = rt.find(&first(&rt).unwrap()).unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.005);
        rt.frame(0.1);
        let own = sent.try_recv();
        assert!(
            matches!(&own, Ok(Action::Account(AccountAction::SwitchIdentity(to))) if *to == b),
            "{own:?} after {wrong:?}"
        );
        // Nor does a key that is held until the switch has failed.
        rt.update(|s, _| s.account.transition(Step::Manage));
        rt.frame(0.02);
        let row = first(&rt).unwrap();
        rt.update(|_, tx| tx.focus(row, true));
        rt.frame(0.02);
        rt.key(rune::Key::Enter.into());
        rt.frame(0.02);
        assert!(sent.try_recv().is_ok());
        rt.update(|s, _| {
            s.account.transition(Step::Manage);
            s.account.identities.reverse();
        });
        rt.frame(0.02);
        rt.repeat_key(rune::Key::Enter.into());
        rt.frame(0.02);
        if sent.try_recv().is_ok() {
            wrong.push(("held key", loads));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// Escape in the picker goes on with the account that is marked, and only once.
#[test]
fn escape_in_the_picker_takes_the_marked_account_once() {
    use crate::{State, transport::Transport};
    use rune::{Env, Key};
    use std::sync::Arc;

    let [a, b] = [Some("1"), Some("2")].map(|id| Identity::new(0, id).unwrap());
    let live = live();
    let mut s = State::new(Transport::stalled(), crate::state::bridge().1).started();
    let mut sent = s.transport.capture_actions();
    s.transport.catalog.set(live.clone());
    s.signed_in = true;
    s.account.source = Some(Arc::new(live));
    s.account.ask = true;
    s.account.identities = vec![item(a, false), item(b.clone(), true)];
    let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), Env::new(true, 1.));
    rt.frame(0.);
    for _ in 0..2 {
        rt.key(Key::Escape.into());
        rt.key_up(Key::Escape.into());
        rt.frame(0.02);
    }
    let mut chosen = Vec::new();
    while let Ok(action) = sent.try_recv() {
        if let Action::Account(AccountAction::SwitchIdentity(to)) = action {
            chosen.push(to);
        }
    }
    assert_eq!(chosen, [b]);
    assert!(rt.state.account.ask, "it stays until the switch is there");
}

/// The switch in the question deletes something, so each question starts with it off, and
/// only a sign-out with it on clears the queue, pins and stats.
#[test]
fn only_the_switch_of_this_question_clears_at_a_sign_out() {
    use crate::{Page, State, transport::Transport};
    use rune::{Env, Key, Runtime};
    use std::sync::Arc;

    let (base, live) = (Identity::default(), live());
    let mut s = State::new(Transport::stalled(), crate::state::bridge().1).started();
    let mut sent = s.transport.capture_actions();
    s.transport.catalog.set(live.clone());
    s.signed_in = true;
    s.account.source = Some(Arc::new(live));
    s.account.identities = vec![item(base, true)];
    s.navigate(Page::Account);
    let pin = || (String::new(), vec!["album:1".to_owned()]);
    s.settings.pins.extend([pin()]);
    let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), Env::new(true, 1.));
    rt.set_system_reduced_motion(true);
    let frames = |rt: &mut Runtime<State>| (0..3).for_each(|_| _ = rt.frame(0.02));
    let click = |rt: &mut Runtime<State>, key: &str| {
        let [x, y, w, h] = rt.presented(key).unwrap_or_else(|| panic!("no {key}")).0;
        let (x, y) = (x + w * 0.5, y + h * 0.5);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        frames(rt);
    };
    let on = |rt: &Runtime<State>| rt.state.account.clear;
    let mut signs_out = |rt: &mut Runtime<State>| {
        click(rt, "account-confirm-out");
        let clears = std::iter::from_fn(|| sent.try_recv().ok()).find_map(|action| match action {
            Action::Account(AccountAction::SignOut { clear }) => Some(clear),
            _ => None,
        });
        // As when it has failed: the account is still there to be asked about.
        rt.update(|s, _| s.account.transition(Step::Manage));
        frames(rt);
        clears
    };
    frames(&mut rt);

    click(&mut rt, "account-out");
    assert_eq!(signs_out(&mut rt), Some(false), "left alone");
    assert_eq!(rt.state.settings.pins.len(), 1);

    for answer in ["account-cancel-out", "escape"] {
        click(&mut rt, "account-out");
        assert!(!on(&rt), "{answer}: on before it was touched");
        click(&mut rt, "account-clear");
        assert!(on(&rt), "{answer}: the switch does nothing");
        if answer == "escape" {
            rt.key(Key::Escape.into());
            frames(&mut rt);
        } else {
            click(&mut rt, answer);
        }
        assert!(rt.presented("account-clear").is_none(), "{answer}: asks on");
    }
    click(&mut rt, "account-out");
    assert_eq!(
        signs_out(&mut rt),
        Some(false),
        "switched on for another question"
    );
    assert_eq!(rt.state.settings.pins.len(), 1);
    assert_eq!(rt.state.imports.clears, 0);

    click(&mut rt, "account-out");
    click(&mut rt, "account-clear");
    assert_eq!(signs_out(&mut rt), Some(true), "switched on");
    assert!(
        rt.state.settings.pins.is_empty(),
        "the next pin would save them"
    );
    assert_eq!(rt.state.imports.clears, 1);
}
