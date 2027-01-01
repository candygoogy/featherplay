use super::{browser, paste};
use crate::messages::{Message, Topic};
use crate::ui::parts::Glyph;
use crate::{Page, State};
use featherplay_controller::task;
use featherplay_controller::{
    catalog::Source,
    controller::{AccountAction, AccountEvent, Action, Change, Cookies, UiEvent},
};
use featherplay_platform::{Feature, supports};
use featherplay_store::Paths;
use featherplay_ytm::{AccountIdentity, AccountInfo, ApiError, Identity};
use std::sync::Arc;
use tokio::task::AbortHandle;

#[cfg(windows)]
mod frame;
#[cfg(test)]
mod tests;
mod view;
pub(super) use view::{act, page, people};

#[derive(Default, PartialEq)]
enum Step {
    #[default]
    Manage,
    Methods,
    Browser(&'static str),
    #[cfg(windows)]
    Window,
    Paste,
    Checking,
    Switching(Identity),
    Accepted,
    Reconnecting,
    ConfirmOut,
    SigningOut,
}

#[derive(Debug, PartialEq)]
enum Gate {
    Pass,
    Start,
    Read,
    Wait,
    Release,
}

struct Offers {
    found: Vec<browser::Offer>,
    preferred: Option<usize>,
    default_unusable: bool,
    storage: bool,
}

#[derive(Default)]
pub(crate) struct Account {
    source: Option<Arc<Source>>,
    step: Step,
    revision: u64,
    message: Option<String>,
    ask: bool,
    unsaved: bool,
    expired: bool,
    identities: Vec<AccountIdentity>,
    pub(crate) premium: Option<bool>,
    loading: Option<AbortHandle>,
    offers: Option<Offers>,
    show_paste: bool,
    /// The list of the other browsers, and that of the accounts.
    pub(super) which: bool,
    pub(super) menu: bool,
    /// Signing out clears the queue, pins and stats too. Asked anew each time.
    pub(super) clear: bool,
    running: Option<browser::Cancel>,
    #[cfg(windows)]
    frame: Option<frame::Frame>,
}

impl Account {
    // AskIdentity and Account can land in separate polls. From the first
    // event through the switch acknowledgement nothing else may sign us in.
    fn gate(&mut self, event: &UiEvent) -> Gate {
        match event {
            UiEvent::AskIdentity => {
                self.cancel();
                self.transition(Step::Checking);
                self.forget();
                self.ask = true;
                self.unsaved = false;
                self.expired = false;
                self.offers = None;
                self.show_paste = false;
                Gate::Start
            }
            UiEvent::SignInNotSaved => {
                self.unsaved = true;
                Gate::Pass
            }
            UiEvent::Account { signed_in: true } if self.ask => {
                if self.step == Step::Checking {
                    self.transition(Step::Manage);
                    Gate::Read
                } else {
                    Gate::Wait
                }
            }
            UiEvent::Identity(identity) if self.ask => {
                if matches!(self.step, Step::Switching(_)) && self.switched(identity) {
                    self.accept();
                    Gate::Release
                } else {
                    Gate::Wait
                }
            }
            UiEvent::Account { signed_in: false } | UiEvent::Unreachable if self.ask => {
                self.ask = false;
                self.transition(Step::Manage);
                self.forget();
                Gate::Pass
            }
            _ => Gate::Pass,
        }
    }

    fn forget(&mut self) {
        self.identities.clear();
        self.premium = None;
    }

    fn accept(&mut self) {
        self.ask = false;
        self.transition(Step::Accepted);
    }

    // The account page keeps the warning for this login. Only toast it
    // when the picker releases the sign-in, never on a later reconnect.
    fn show_unsaved_notice(&self) -> bool {
        self.unsaved && self.step == Step::Accepted
    }

    fn default_choice(&self) -> Option<Identity> {
        // Escape and the button must wait for the suggested channel. Only
        // a completed, empty lookup should fall back to the base identity.
        if !self.ask || self.expired || self.step != Step::Manage || self.loading.is_some() {
            return None;
        }
        Some(
            self.identities
                .iter()
                .find(|a| a.active)
                .map(|a| a.identity.clone())
                .unwrap_or_default(),
        )
    }

    // Drop old presses and asynchronous replies, even if the user reopens the same page.
    fn transition(&mut self, step: Step) {
        self.revision = self.revision.wrapping_add(1);
        self.step = step;
        self.message = None;
        if let Some(task) = self.loading.take() {
            task.abort();
        }
    }

    pub(crate) fn cancel(&mut self) {
        if let Some(running) = &self.running {
            running.cancel();
        }
        #[cfg(windows)]
        if let Some(frame) = &mut self.frame {
            frame.cancel();
        }
    }

    fn listed(&mut self, mut list: Vec<AccountIdentity>, current: &Identity) -> bool {
        self.loading = None;
        // A retry only clears a known expiry when the lookup succeeds.
        if self.ask {
            self.expired = false;
        }
        // The switcher's suggestion can be a brand channel even though the
        // current requests have no brand header. Keep it selectable.
        if self.ask && list.len() > 1 {
            let default = list.iter().position(|a| a.active).unwrap_or(0);
            for (i, item) in list.iter_mut().enumerate() {
                item.active = i == default;
            }
        } else if !list.iter().any(|a| a.active) {
            // The answer marks the one that was asked as, or for a session without a choice
            // the one it acts as. Without a mark that is the Google account itself.
            let own = |a: &AccountIdentity| match current.is_default() {
                true => a.identity.page_id().is_none(),
                false => a.identity == *current,
            };
            if let Some(i) = list.iter().position(own) {
                list[i].active = true;
            }
        }
        for item in list.iter_mut().filter(|a| a.premium.is_none()) {
            let old = self.identities.iter().find(|a| a.identity == item.identity);
            item.premium = old.and_then(|a| a.premium);
        }
        if let Some(active) = list.iter_mut().find(|a| a.active)
            && (current.is_default() || active.identity == *current)
        {
            active.premium = active.premium.or(self.premium);
            self.premium = active.premium;
        }
        self.identities = list;
        if self.identities.is_empty() {
            self.message = Some(featherplay_core::tr!("Couldn't list accounts. Try again.").into());
        }
        if self.identities.len() == 1 && self.ask {
            self.accept();
            return true;
        }
        false
    }

    fn switched(&mut self, identity: &Identity) -> bool {
        let failed = matches!(&self.step, Step::Switching(target) if target != identity);
        self.transition(Step::Manage);
        if failed {
            self.message = Some(
                featherplay_core::tr!("Couldn't switch accounts. Choose another account.").into(),
            );
            return false;
        }
        for item in &mut self.identities {
            item.active = &item.identity == identity;
        }
        if let Some(active) = self.identities.iter().find(|a| a.active) {
            self.premium = active.premium;
        } else {
            self.forget();
        }
        true
    }

    fn confirm_out(&mut self) -> Option<Action> {
        if self.step != Step::ConfirmOut {
            return None;
        }
        self.transition(Step::SigningOut);
        Some(Action::Account(AccountAction::SignOut {
            clear: std::mem::take(&mut self.clear),
        }))
    }

    fn ask_out(&mut self) {
        self.clear = false;
        self.transition(Step::ConfirmOut);
    }

    fn busy(&self) -> bool {
        #[cfg(windows)]
        if self.frame.is_some() {
            return true;
        }
        self.running.is_some()
    }
}

/// The name and the picture of who is signed in, once they are known.
pub(crate) fn named(s: &State) -> Option<(&str, Option<&str>)> {
    if !s.signed_in || !current(s, s.account.revision) {
        return None;
    }
    let of = s.account.identities.iter().find(|a| a.active)?;
    Some((&of.name, of.photo.as_deref()))
}

pub(super) fn revision(s: &State) -> u64 {
    s.account.revision
}

/// Nothing about the account is under way. The ways to another account, left
/// without taking one, are nothing.
pub(crate) fn idle(s: &mut State) -> bool {
    if s.signed_in && s.account.step == Step::Methods {
        s.account.transition(Step::Manage);
    }
    s.account.step == Step::Manage && !s.account.ask
}

/// Nobody is signed out.
pub(crate) fn stay(s: &mut State) {
    if asks_out(s) {
        s.account.transition(Step::Manage);
        enter(s);
    }
}

/// Whether to sign out is asked over the page.
pub(crate) fn asks_out(s: &State) -> bool {
    s.account.step == Step::ConfirmOut
}

pub(crate) fn pending(s: &State) -> bool {
    s.account.ask
}

const SWITCHING: &str = /* tr */ "Switching accounts…";
const SIGNING_OUT: &str = /* tr */ "Signing out…";

/// After the last draft check, keep discussion reads available until the result.
pub(crate) fn comment_hold(s: &State) -> Option<&'static str> {
    match s.account.step {
        Step::Switching(_) => Some(SWITCHING),
        Step::SigningOut => Some(SIGNING_OUT),
        Step::Checking => Some(super::page::CHECKING),
        _ if pending(s) => Some(super::page::CHECKING),
        _ => None,
    }
}

// Only the picker may use the new source until the choice is settled.
pub(crate) fn hold(s: &mut State, event: &UiEvent) -> bool {
    // The catalog can already belong to a newer sign-in whose events are
    // queued behind this reply. Never release that login with the old pick.
    if let UiEvent::Identity(identity) = event
        && pending(s)
        && !matches!(
            (s.account.source.as_deref(), s.transport.catalog.source()),
            (Some(Source::Live(held)), Source::Live(live))
                if held.session_number() == live.session_number() && live.identity() == identity
        )
    {
        return true;
    }
    match s.account.gate(event) {
        Gate::Pass => false,
        Gate::Start => {
            s.signed_in = false;
            s.account.source = Some(Arc::new(s.transport.catalog.source()));
            false
        }
        Gate::Read => {
            load(s);
            true
        }
        Gate::Wait => true,
        Gate::Release => {
            s.event(UiEvent::Account { signed_in: true });
            true
        }
    }
}

pub(crate) fn use_default(s: &mut State) {
    if pending(s) && s.account.step == Step::ConfirmOut {
        enter(s);
        return;
    }
    if let Some(identity) = s.account.default_choice()
        && current(s, s.account.revision)
    {
        switch(s, identity);
    }
}

impl Drop for Account {
    fn drop(&mut self) {
        if let Some(task) = self.loading.take() {
            task.abort();
        }
        self.cancel();
        if let Some(running) = self.running.take() {
            running.wait_ended(std::time::Duration::from_secs(3));
        }
    }
}

fn current(s: &State, revision: u64) -> bool {
    let a = &s.account;
    a.revision == revision
        && a.source.as_deref().is_some_and(|source| {
            !matches!(source, Source::Fixtures(_)) && s.transport.catalog.accepts_write(source)
        })
}

pub(crate) fn enter(s: &mut State) {
    if cfg!(test) {
        return;
    }
    s.withdraw_of(Topic::Session);
    if s.account.source.is_none() {
        s.account.source = Some(s.source());
    }
    match s.account.step {
        Step::ConfirmOut => s.account.transition(Step::Manage),
        Step::Methods => return methods(s),
        Step::Manage => {}
        _ => return,
    }
    match s.account.source.as_deref() {
        Some(Source::SignedOut(_)) => methods(s),
        Some(Source::Live(_)) if s.account.loading.is_none() && s.account.identities.is_empty() => {
            load(s)
        }
        _ => {}
    }
}

pub(crate) fn event(s: &mut State, event: &UiEvent) {
    if cfg!(test) && !matches!(event, UiEvent::Identity(_)) {
        return;
    }
    follow(s, event);
    if matches!(
        event,
        UiEvent::Account { .. } | UiEvent::Identity(_) | UiEvent::Unreachable
    ) {
        cache_premium(s);
    }
}

fn player_premium(s: &mut State, source: &Source, available: bool) {
    if let Source::Live(api) = source {
        s.send(Action::Account(AccountAction::Premium(
            api.session_number(),
            api.identity().clone(),
            available,
        )));
    }
}

fn cache_premium(s: &mut State) {
    let source = s.source();
    if let Some(known) = s.account.premium {
        player_premium(s, &source, known);
    }
    let Some((cache, key)) = crate::home::reading(s, &source) else {
        return;
    };
    let known = s.account.premium;
    let post = s.post();
    task::write_in_order(move || {
        if let Some(known) = known {
            let _ = cache.remember_premium(&key, known);
        } else if let Some(saved) = cache.premium(&key) {
            post.send(move |s| {
                if Arc::ptr_eq(&source, &s.source())
                    && cache.active()
                    && s.account.premium.is_none()
                {
                    s.account.premium = Some(saved);
                    player_premium(s, &source, saved);
                }
            });
        }
    });
}

fn follow(s: &mut State, event: &UiEvent) {
    match event {
        UiEvent::AccountNotice(AccountEvent::SessionExpired) => s.account.expired = true,
        UiEvent::AccountNotice(AccountEvent::ConsentRequired) if !pending(s) => {
            methods(s);
            let message = Message::new(s.tr(crate::home::CONSENT)).failed();
            s.tell(crate::menus::consent(s, message));
        }
        UiEvent::AccountNotice(AccountEvent::SignInFailed(reason)) if !pending(s) => {
            methods(s);
            s.account.message = Some(reason.clone());
            if s.page != Page::Account {
                s.notice(s.tr("That sign-in didn't work"));
            }
        }
        UiEvent::Identity(identity) => {
            s.account.source = Some(s.source());
            // A saved channel can fall back while another sign-in is being checked.
            if matches!(s.account.step, Step::Checking | Step::SigningOut) {
                s.account.forget();
                return;
            }
            s.account.cancel();
            if !s.account.switched(identity)
                && s.page != Page::Account
                && let Some(message) = s.account.message.clone()
            {
                s.notice(message);
            }
            if !cfg!(test) && s.account.identities.is_empty() {
                if s.page != Page::Account {
                    learn(s);
                } else if s.account.message.is_none() {
                    load(s);
                }
            }
        }
        UiEvent::Account { .. } | UiEvent::Unreachable => {
            let lost = crate::queue::comments::compose::lost_draft(s);
            let source = s.source();
            if matches!(source.as_ref(), Source::Fixtures(_)) {
                return;
            }
            if s.account.source.is_none() {
                // Crash recovery is independent of whether the account page ever opens.
                task::blocking_detached(&s.transport.runtime, || {
                    browser::sweep(&Paths::resolve().cache);
                });
            }
            let a = &mut s.account;
            // A connection that comes back brings nobody else.
            let same = same(a.source.as_deref(), &source);
            let accepted = a.step == Step::Accepted;
            // A connection can come back with a login that replaced this one elsewhere.
            let replaced = lost && !accepted && matches!(source.as_ref(), Source::Live(_));
            let show_unsaved = a.show_unsaved_notice();
            a.cancel();
            a.source = Some(source.clone());
            a.transition(Step::Manage);
            if !accepted && !same {
                a.forget();
            }
            a.show_paste = false;
            a.offers = None;
            if matches!(source.as_ref(), Source::Live(_)) {
                a.expired = false;
                if show_unsaved {
                    s.notice(
                        s.tr("featherplay couldn't save your sign-in. It lasts until featherplay closes."),
                    );
                }
            } else {
                a.ask = false;
                a.unsaved = false;
            }
            if accepted {
                // State::event enters this page after dispatch. Don't start
                // it twice or add the completed picker to Back history.
                s.show(Page::Library);
                if !show_unsaved && let Some(name) = crate::account::who(&people(s)) {
                    let message = Message::of(name, s.tr("Signed in")).done();
                    s.tell(message.glyph(Glyph::Artist));
                }
            } else if s.page == Page::Account {
                enter(s);
                // The page itself says to sign in again.
                if replaced || s.account.expired && lost {
                    s.notice(s.tr("Your unsent comment was cleared."));
                }
            } else if s.account.expired {
                // The music goes on, and so does whatever is open.
                let message = Message::of(s.tr("Your session expired"), after_expiry(s, lost));
                let message = message.glyph(Glyph::Artist).failed().topic(Topic::Session);
                let sign_in = |s: &mut State| s.navigate(Page::Account);
                s.tell(message.act(s.tr("Sign in"), sign_in));
            } else {
                if replaced {
                    s.notice(s.tr("Your unsent comment was cleared."));
                }
                if s.account.identities.is_empty() {
                    learn(s);
                }
            }
        }
        _ => {}
    }
}

/// What to do now, and that a comment not sent yet is gone if there was one.
fn after_expiry(s: &State, lost: bool) -> String {
    if lost {
        s.tr("Your unsent comment was cleared. Sign in again to restore your library.")
    } else {
        s.tr("Sign in again to restore your library.")
    }
}

/// Mark the one that the account's own menu names, where only one can be meant.
fn acts_as(list: &mut [AccountIdentity], info: &AccountInfo) {
    let only = |is: &dyn Fn(&AccountIdentity) -> bool| {
        let mut found = (0..list.len()).filter(|&i| is(&list[i]));
        found.next().filter(|_| found.next().is_none())
    };
    let handle = |a: &AccountIdentity| a.handle.is_some() && a.handle == info.handle;
    if let Some(on) = only(&handle).or_else(|| only(&|a| a.name == info.name)) {
        for (i, item) in list.iter_mut().enumerate() {
            item.active = i == on;
        }
    }
}

fn same(old: Option<&Source>, new: &Source) -> bool {
    matches!((old, new), (Some(Source::Live(old)), Source::Live(new))
        if old.session_number() == new.session_number() && old.identity() == new.identity())
}

/// The sidebar's name for who is signed in, asked for once and after what the page needs.
/// Nothing is said if it does not come: the account page asks again.
fn learn(s: &mut State) {
    const LATER: std::time::Duration = std::time::Duration::from_secs(1);
    read(s, LATER);
}

fn load(s: &mut State) {
    read(s, std::time::Duration::ZERO);
}

fn read(s: &mut State, after: std::time::Duration) {
    let Some(source) = s.account.source.clone() else {
        return;
    };
    let Source::Live(api) = source.as_ref() else {
        return;
    };
    let identity = api.identity().clone();
    let ask = s.account.ask;
    s.account.transition(Step::Manage);
    let revision = s.account.revision;
    let post = s.post();
    let job = task::boxed_on(&s.transport.runtime, async move {
        if !after.is_zero() {
            tokio::time::sleep(after).await;
        }
        let mut result = source.accounts().await;
        // The switcher can suggest a channel while the session acts as the account itself.
        if let Ok(list) = &mut result
            && !ask
            && list.len() > 1
            && identity.is_default()
            && let Ok(info) = source.account_info().await
        {
            acts_as(list, &info);
        }
        post.send(move |s: &mut State| {
            if !current(s, revision) {
                return;
            }
            let shown = s.page == Page::Account || s.account.menu;
            let list = match result {
                Ok(list) => list,
                Err(error) => {
                    // A failed refresh says nothing about the previous identities.
                    s.account.loading = None;
                    if shown {
                        lookup_failed(s, error);
                    }
                    return;
                }
            };
            if list.is_empty() && !after.is_zero() && !shown {
                s.account.loading = None;
                return;
            }
            if s.account.listed(list, &identity) {
                s.event(UiEvent::Account { signed_in: true });
            } else if !s.account.ask && s.account.premium.is_some() {
                cache_premium(s);
            }
        });
    });
    s.account.loading = Some(job.abort_handle());
}

fn lookup_failed(s: &mut State, error: ApiError) {
    let title = s.tr(crate::home::Trouble::of(&error).title);
    match error {
        ApiError::ConsentRequired => s.tell(crate::menus::consent(s, Message::new(title).failed())),
        ApiError::AuthExpired if !pending(s) => {
            s.tell(crate::menus::sign_in(s, Message::new(title).failed()))
        }
        _ => {
            if pending(s) && error == ApiError::AuthExpired {
                s.account.expired = true;
                s.account.forget();
            }
            s.account.message = Some(title);
        }
    }
}

fn send(s: &mut State, action: Action) {
    if !s.send(action) {
        s.account.transition(Step::Manage);
        let message = s.tr("The player stopped working. Restart featherplay.");
        if s.page != Page::Account {
            s.notice(message.clone());
        }
        s.account.message = Some(message);
    }
}

fn pick(s: &mut State, identity: &Identity) {
    let a = &s.account;
    let listed = a.identities.iter().find(|item| item.identity == *identity);
    if listed.is_some_and(|item| a.ask || !item.active) {
        switch(s, identity.clone());
    }
}

fn switch(s: &mut State, identity: Identity) {
    s.account.transition(Step::Switching(identity.clone()));
    send(s, Action::Account(AccountAction::SwitchIdentity(identity)));
}

pub(super) fn offer_sign_in(s: &mut State) {
    if s.signed_in && idle(s) {
        s.account.show_paste = false;
        s.account.transition(Step::Methods);
    }
}

fn methods(s: &mut State) {
    let a = &mut s.account;
    a.transition(Step::Methods);
    a.ask = false;
    a.offers = None;
    // The stalled test controller uses no installed browsers or system storage.
    if cfg!(test) {
        return;
    }
    let revision = a.revision;
    let preferred = s.settings.sign_in_browser.clone();
    let post = s.post();
    task::blocking_detached(&s.transport.runtime, move || {
        let (found, preferred, default_unusable) = browser::offers(preferred.as_deref());
        let storage = supports(Feature::SecretStorage);
        post.send(move |s: &mut State| {
            if current(s, revision) {
                s.account.show_paste |= !cfg!(windows) && found.iter().all(|o| o.blocked.is_some());
                s.account.offers = Some(Offers {
                    found,
                    preferred,
                    default_unusable,
                    storage,
                });
            }
        });
    });
}

fn check(s: &mut State, header: String) {
    // All three methods return here. A draft can have changed in the meantime.
    if crate::queue::comments::compose::warn(s, super::AccountChange::FinishSignIn) {
        methods(s);
        return;
    }
    s.account.transition(Step::Checking);
    send(s, Action::Account(AccountAction::SignIn(Cookies(header))));
}

fn paste_session(s: &mut State, tx: &mut rune::Tx) {
    s.account.transition(Step::Paste);
    let revision = s.account.revision;
    tx.read_clipboard(move |s: &mut State, clipboard, _| {
        if !current(s, revision) || s.page != Page::Account {
            if s.account.revision == revision {
                s.account.transition(Step::Manage);
            }
            return;
        }
        // Never put this in a text edit, undo history, accessibility tree or message.
        let text = clipboard.text().to_owned();
        let post = s.post();
        task::blocking_detached(&s.transport.runtime, move || {
            let result = paste::check_cookie_header(&text);
            post.send(move |s: &mut State| {
                if !current(s, revision) {
                    return;
                }
                if s.page != Page::Account {
                    s.account.transition(Step::Manage);
                    return;
                }
                match result {
                    Ok(header) => check(s, header),
                    Err(message) => {
                        methods(s);
                        s.account.message = Some(message.into());
                    }
                }
            });
        });
    });
}

fn can_open(s: &mut State) -> bool {
    if featherplay_proxy::custom_username().is_some() {
        s.account.show_paste = true;
        s.account.message = Some(s.tr("The proxy in Settings needs a username and password. featherplay won't hand those to a browser, or sign in around the proxy. Paste from any browser below, or use a proxy without a password."));
        return false;
    }
    if s.account.busy() {
        s.account.message =
            Some(s.tr("The previous sign-in window is still closing. Try again shortly."));
        return false;
    }
    true
}

fn launch(s: &mut State, index: usize) {
    let Some(offer) = s
        .account
        .offers
        .as_ref()
        .and_then(|o| o.found.get(index))
        .copied()
    else {
        return;
    };
    if offer.blocked.is_some() || !can_open(s) {
        return;
    }
    let browser = offer.browser;
    if s.settings.sign_in_browser.as_deref() != Some(browser.id) {
        let change = Change::SignInBrowser(browser.id.into());
        change.apply(&mut s.settings);
        if !s.send(Action::Account(AccountAction::Set(change))) {
            return;
        }
    }
    s.account.transition(Step::Browser(browser.name));
    let revision = s.account.revision;
    let post = s.post();
    let started = browser::start(browser, Paths::resolve().cache, move |result| {
        post.send(move |s: &mut State| {
            use browser::Outcome;
            s.account.running = None;
            if !current(s, revision) {
                return;
            }
            let message = match result {
                Outcome::SignedIn(header) => return check(s, header),
                Outcome::Cancelled => None,
                Outcome::Closed => {
                    Some("It closed before you finished signing in. Try again when you're ready.")
                }
                Outcome::TimedOut => Some(/* tr */ "Sign-in timed out. Try again."),
                Outcome::Blocked => Some(
                    /* tr */ "This browser blocked sign-in. Try another browser.",
                ),
                _ => Some(
                    /* tr */ "Couldn't sign in. Try again or choose another browser.",
                ),
            };
            methods(s);
            s.account.message = message.map(|m| s.tr(m));
        });
    });
    match started {
        Ok(cancel) => s.account.running = Some(cancel),
        Err(_) => {
            methods(s);
            s.account.message = Some(s.tr("The sign-in window didn't open"));
        }
    }
}
