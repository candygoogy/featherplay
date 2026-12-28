//! What the account page shows of a sign-in, and what its controls do.
use super::{Step as Now, current, launch, load, methods, paste_session, pick, send, use_default};
use crate::account::AccountChange;
use crate::account::page::{self, Act, Browser, People, Person, Step, Ways};
use crate::{Page, State};
use featherplay_controller::{
    catalog::Source,
    controller::{AccountAction, Action},
};
use rune::{El, Tx};

pub(in crate::account) fn page(s: &State, width: f32, gutter: f32) -> Option<El> {
    let a = &s.account;
    let source = a.source.as_deref()?;
    if matches!(source, Source::Fixtures(_)) {
        return None;
    }
    let step = match &a.step {
        Now::Methods if a.show_paste => Step::Paste,
        Now::Methods => Step::Ways(ways(s, source)),
        Now::Browser(name) => Step::Browser(name),
        #[cfg(windows)]
        Now::Window if a.frame.as_ref().is_some_and(|frame| frame.closing) => {
            Step::Wait(page::CHECKING, false)
        }
        #[cfg(windows)]
        Now::Window => Step::Window,
        Now::Paste => Step::Wait("Checking…", true),
        Now::Checking | Now::Accepted => Step::Wait(page::CHECKING, false),
        Now::Switching(_) => Step::Wait(super::SWITCHING, false),
        Now::Reconnecting => Step::Wait("Reconnecting…", false),
        Now::SigningOut => Step::Wait(super::SIGNING_OUT, false),
        Now::Manage | Now::ConfirmOut => match source {
            Source::Unreachable => Step::Offline,
            Source::Live(_) if a.ask => Step::Choose(people(s)),
            Source::Live(_) => Step::Account(people(s)),
            _ => Step::Ways(ways(s, source)),
        },
    };
    let of = page::Page {
        step,
        message: a.message.as_deref(),
        unsaved: a.unsaved,
        storage: a.offers.as_ref().map(|offers| storage(offers.storage)),
        revision: a.revision,
    };
    Some(page::view(s, &of, width, gutter))
}

fn storage(secret: bool) -> &'static str {
    if !secret {
        /* tr */
        "featherplay can't save your sign-in on this PC. It lasts until featherplay closes."
    } else if cfg!(windows) {
        "featherplay never sees your password. It keeps only the session, in Windows Credential Manager, and you can sign out any time."
    } else if cfg!(target_os = "macos") {
        "featherplay never sees your password. It keeps only the session, in your login keychain, and you can sign out any time."
    } else {
        "featherplay never sees your password. It keeps only the session, in your keyring, and you can sign out any time."
    }
}

fn ways<'a>(s: &'a State, source: &Source) -> Ways<'a> {
    let a = &s.account;
    let switching = matches!(source, Source::Live(_));
    let offers = a.offers.as_ref();
    Ways {
        intro: if a.expired {
            /* tr */
            "Your session expired. Sign in again to restore your library."
        } else if switching {
            /* tr */
            "Signing in replaces the account shared by your featherplay profiles on this PC."
        } else {
            page::INTRO
        },
        google: cfg!(windows),
        browsers: offers.map(|offers| {
            let one = |o: &super::browser::Offer| Browser {
                name: o.browser.name,
                blocked: o.blocked.is_some(),
            };
            offers.found.iter().map(one).collect()
        }),
        preferred: offers.and_then(|o| o.preferred).unwrap_or(0),
        default_unusable: offers.is_some_and(|o| o.default_unusable),
        which: a.which,
        switching,
    }
}

/// Everyone the Google account can be here.
pub(in crate::account) fn people(s: &State) -> People {
    let one = |item: &featherplay_ytm::AccountIdentity| -> Person {
        let detail = match (&item.handle, item.has_channel) {
            (Some(handle), _) => handle.trim().to_owned(),
            (None, false) => s.tr("No channel"),
            (None, true) => item.byline.as_deref().unwrap_or_default().trim().to_owned(),
        };
        Person {
            id: item.identity.key(),
            name: item.name.clone(),
            detail,
            photo: item.photo.clone(),
            active: item.active,
        }
    };
    People {
        list: s.account.identities.iter().map(one).collect(),
        loading: s.account.loading.is_some(),
        expired: s.account.expired,
    }
}

/// `revision` is that of the view the press was made on.
pub(in crate::account) fn act(s: &mut State, tx: &mut Tx, revision: u64, act: Act) {
    let shown = s.page == Page::Account || s.account.menu || super::asks_out(s);
    if !shown || !current(s, revision) {
        return;
    }
    s.account.menu = false;
    if act != Act::Which(true) {
        s.account.which = false;
    }
    match act {
        #[cfg(windows)]
        Act::Google => super::frame::open(s, tx),
        #[cfg(windows)]
        Act::Front => super::frame::to_front(s),
        #[cfg(not(windows))]
        Act::Google | Act::Front => {}
        Act::Browser(i) => launch(s, i),
        Act::Which(open) => s.account.which = open,
        Act::Paste => {
            s.account.show_paste = true;
            s.account.message = None;
        }
        Act::PasteNow => paste_session(s, tx),
        Act::Ways => {
            s.account.show_paste &= s.account.step == Now::Paste;
            s.account.cancel();
            methods(s);
        }
        Act::Guest => s.navigate(Page::Home),
        Act::Keep => {
            // Cancelling a replacement takes an unfinished choice back to the picker.
            s.account.ask = !s.signed_in;
            s.account.transition(Now::Manage);
            super::enter(s);
        }
        Act::Pick(id) => {
            let mut all = s.account.identities.iter().map(|item| &item.identity);
            if let Some(identity) = all.find(|identity| identity.key() == id).cloned() {
                pick(s, &identity);
            }
        }
        Act::Default => use_default(s),
        Act::Refresh => load(s),
        Act::Switch => {
            if crate::queue::comments::compose::warn(s, AccountChange::Switch) {
                return;
            }
            s.account.show_paste = false;
            methods(s);
            if s.page != Page::Account {
                s.navigate(Page::Account);
            }
        }
        Act::Reconnect => {
            s.account.transition(Now::Reconnecting);
            send(s, Action::Reconnect);
        }
        Act::AskOut => {
            if !crate::queue::comments::compose::warn(s, AccountChange::SignOut) {
                s.account.ask_out()
            }
        }
        Act::Clear(on) => s.account.clear = on,
        Act::Stay => super::stay(s),
        Act::Out => {
            if let Some(action) = s.account.confirm_out() {
                if matches!(
                    action,
                    Action::Account(AccountAction::SignOut { clear: true })
                ) {
                    // The next pin saves this whole list.
                    s.settings.pins.clear();
                    crate::imports::clear(s);
                }
                send(s, action);
            }
        }
    }
}
