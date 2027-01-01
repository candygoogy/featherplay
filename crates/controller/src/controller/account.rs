//! Sign-in, sign-out, the Last.fm connection and settings changes from the window.
//!
//! - Sign-in: a cookie header from the sign-in window or the paste field is checked with
//!   one read, stored with `set_secret(YtCookies)` once it works, and the app signs in
//!   without a restart (`self.api`, `Source::Live`, `UiEvent::Account`). When Windows won't
//!   store it, the app signs in all the same and says it isn't saved for the next start
//!   (`UiEvent::SignInNotSaved`).
//! - Sign-out marks this profile as signed out, starts deleting the cookie secret, then
//!   clears the library cache and the sign-in window's browser profile. The next sign-in
//!   retries the clear. Without a sign-out it drops only lists the service can supply.
//!   When the store won't delete the secret, the window offers "Try again" (`AccountEvent::LoginLeft`,
//!   `ForgetLogin`). A file in this profile blocks all automatic sign-ins until a new
//!   sign-in is saved here.
//! - Identities (the account menu): the session acts as one of the identities its cookie
//!   jar holds (`SwitchIdentity`, no request). The pick is saved as `Settings::identity`, a
//!   non-secret key with no names, used at the next start, and checked once then with one
//!   read of the account switcher: one it no longer lists falls back to the session's own.
//!   A new sign-in starts on the session's own identity. Last.fm and ListenBrainz stay.
//! - Last.fm: `get_token`, the approval page in the default browser, then `get_session`
//!   when the user says they approved it; the key goes to `set_secret(LastfmSession)`. A key
//!   Last.fm refused (`scrobbler::Refused`) gets no scrobbles, and one it refuses now goes
//!   on that list; Connect asks once with it anyway, and a key that works again comes off. When a connected built-in key is refused, the window says so until it reports it
//!   showed it (`UiEvent::LastfmKeyRefused`, `LastfmRefusalShown`).
//! - Last.fm API settings: the user's own key and secret go to `set_secret(LastfmApiKey,
//!   LastfmApiSecret)` and replace the build's (`scrobbler::pick_keys`). Saving or removing
//!   them signs out of Last.fm, since a session belongs to the key it was made with.
//! - ListenBrainz: the user token is checked with `validate-token`, then stored with
//!   `set_secret(ListenbrainzToken)`.
//! - `Change`s from the Settings page apply at once where they can and are saved.
//!
//! - An answer that comes after the person moved on (Cancel, Disconnect, other keys, another
//!   token) changes nothing: see `attempts.rs`.
//!
//! Cookie headers, API keys, tokens and session keys are never logged.
//!
//! `sign_in.rs` has the sign-in, the sign-out and the identities; `settings.rs` the
//! settings changes.

mod settings;
mod sign_in;

use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex, OnceLock};

use featherplay_core::player::Input;
use featherplay_core::tr;
use featherplay_lastfm::LastFmError;
use featherplay_listenbrainz::ListenBrainzError;
use featherplay_store::{SecretKey, Settings};
use featherplay_ytm::{ApiError, Identity, YtMusic};

pub use settings::Change;
pub(super) use settings::{ProxySaves, login_for};
pub(super) use sign_in::{SavedLogin, read_login, saved_identity};

use super::attempts::{Attempt, Attempts};
use super::keyring::KeyringWork;
use super::outside::Outside;
use super::{Controller, Msg, UiEvent};
use crate::catalog::Source;
use crate::presence::{self, Presence};
use crate::scrobbler::{
    Connection, KeyRefusal, KeySource, LastfmKeys, Owner, Service, build_keys, connection_owner,
    fingerprint, key_refused_text, pick_keys,
};

/// A cookie header. Its `Debug` never shows the value.
pub struct Cookies(pub String);

impl fmt::Debug for Cookies {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Cookies({} bytes)", self.0.len())
    }
}

/// A Last.fm API key and secret as entered. Its `Debug` never shows them.
pub struct ApiKeys {
    pub key: String,
    pub secret: String,
}

impl fmt::Debug for ApiKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKeys(..)")
    }
}

/// A ListenBrainz user token. Its `Debug` never shows the value.
pub struct Token(pub String);

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Token({} bytes)", self.0.len())
    }
}

#[derive(Debug)]
pub enum AccountAction {
    /// From the sign-in window or the paste field.
    SignIn(Cookies),
    /// `clear`: the queue, the pins, the listening stats and the logs of earlier runs go
    /// too, for whoever signs in next. The window clears the unfinished imports itself.
    SignOut {
        clear: bool,
    },
    /// The credential store kept the login at the sign-out: ask it again to delete it.
    ForgetLogin(u64),
    /// The account menu: act as this identity of the session from now on.
    SwitchIdentity(Identity),
    /// The account switcher's answer for this session and identity.
    Premium(u64, Identity, bool),
    /// A change on the Settings page.
    Set(Change),
    /// One validated file, or its inverse. Acknowledged after the save.
    ApplySettings(Box<featherplay_store::portable::Edit>),
    /// The Settings page opened: report the Last.fm state.
    LastfmStatus,
    /// The window showed `UiEvent::LastfmKeyRefused`: it isn't sent again.
    LastfmRefusalShown,
    LastfmConnect,
    /// The user approved featherplay on the Last.fm page.
    LastfmApproved,
    LastfmCancel,
    LastfmSignOut,
    /// Save the user's own API key and secret, or remove them (`None`). Signs out of Last.fm.
    LastfmKeys(Option<ApiKeys>),
    /// Check the token and store it.
    ListenbrainzSave(Token),
    ListenbrainzRemove,
    /// "Clear activity" on the Settings page.
    DiscordClear,
    /// "Connect" on the Settings page.
    DiscordConnect,
    /// The Settings page opened: check the Discord connection.
    DiscordCheck,
    /// The Settings page opened: report the local API's state and token.
    LocalApiCheck,
    /// A new local API token; apps using the old one are disconnected.
    LocalApiRegenerate,
}

/// Where the Last.fm connection stands, for the Settings page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LastfmStatus {
    SignedOut,
    /// Asking for a token and opening the browser.
    Opening,
    /// The approval page is open.
    Waiting,
    /// Exchanging the token for a session.
    Finishing,
    SignedIn,
}

/// Where ListenBrainz stands, for the Settings page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListenBrainzStatus {
    /// No token stored.
    SignedOut,
    /// Checking a new token.
    Checking,
    SignedIn,
}

/// The controller's answers, on the UI thread.
#[derive(Clone, Debug)]
pub enum AccountEvent {
    /// The cookie header didn't work; the text says why (never the header).
    SignInFailed(String),
    /// The account check reached Google's consent form. Keep the current login.
    ConsentRequired,
    /// "Session expired, sign in again". `UiEvent::Account { signed_in: false }` follows.
    SessionExpired,
    /// An outstanding removal and whether this copy can stay signed out on restart.
    LoginLeft { retry: Option<u64>, marked: bool },
    /// The Last.fm state, with a line to show (an error or a hint) if any.
    Lastfm(LastfmStatus, Option<String>),
    /// Whether the user's own Last.fm API key is stored (else the build's is used).
    LastfmKeys { custom: bool },
    /// For the Settings card: whether Last.fm refused featherplay's built-in key, and while
    /// the connected key is refused, how many scrobbles wait in its queue.
    LastfmRefused {
        builtin: bool,
        waiting: Option<usize>,
    },
    /// The ListenBrainz state, with a line to show if any.
    ListenBrainz(ListenBrainzStatus, Option<String>),
}

/// Results of the account's background work.
pub(super) enum AccountMsg {
    ScrobblerReady(Service, u64, Option<Connection>),
    /// The previous login number, the session and whether it was stored for the next start.
    SignedIn(
        u64,
        Result<(YtMusic, bool, featherplay_store::LibraryCache), ApiError>,
    ),
    /// A saved sign-in restored after a late-starting credential store appeared.
    LateLogin(
        u64,
        Option<(Result<YtMusic, ApiError>, bool, Option<Cookies>)>,
    ),
    /// Which sign-out, whether it was marked, and whether deletion failed.
    LoginChecked(u64, bool, bool),
    /// Whether the account switcher still lists the saved identity the session started as.
    IdentityChecked(u64, Identity, Result<bool, ApiError>),
    /// What the credential store holds, for the Settings page.
    LastfmChecked {
        look: Attempt,
        session: bool,
        custom_keys: bool,
    },
    ListenbrainzChecked(Attempt, bool),
    /// The token and the keys it was asked with.
    LastfmToken(Attempt, Result<(String, LastfmKeys), String>),
    /// `Ok(custom)`: the user's keys are now stored (`true`) or removed (`false`).
    LastfmKeysSaved(Attempt, Result<bool, String>),
    ListenbrainzSaved(Attempt, Result<Owner, String>),
    /// The store wouldn't delete the session or token: that account is still connected.
    LoginKept(Service, Attempt),
    /// `Err((message, keep_token))`.
    LastfmSession(Attempt, Result<Owner, (String, bool)>),
    /// Whose session or token the scrobbler with this id uses (`Scrobblers::ask_user`).
    ScrobblerUser(Service, u64, Option<String>),
    /// A retry of the stored owner on the flush timer.
    ScrobblerOwner(Service, u64, Option<Owner>),
    /// Last.fm refused the key with this fingerprint, from this source, while signing in.
    LastfmKeyRefused(Attempt, String, KeySource),
    /// Last.fm took the key with this fingerprint while signing in: off the refused list.
    LastfmKeyAccepted(Attempt, String),
}

/// How far connecting to Last.fm is, with the token to approve and the keys it belongs to.
enum Connecting {
    Opening,
    Waiting(String, LastfmKeys),
    Finishing(String, LastfmKeys, Before),
}

/// Whose login the one being stored takes the place of, once the snapshot is available.
type Before = Arc<OnceLock<Option<Owner>>>;

impl Connecting {
    fn status(&self) -> LastfmStatus {
        match self {
            Self::Opening => LastfmStatus::Opening,
            Self::Waiting(..) => LastfmStatus::Waiting,
            Self::Finishing(..) => LastfmStatus::Finishing,
        }
    }
}

type SessionAnswer = Box<dyn FnOnce(&mut Controller) + Send>;

/// The account's own state in the controller.
#[derive(Default)]
pub(super) struct AccountState {
    pub(super) outside: &'static dyn Outside,
    login: Arc<Mutex<sign_in::Login>>,
    /// While checking or storing a replacement, keep the old session's
    /// answers only in case the new login is refused.
    signing_in: Option<Vec<SessionAnswer>>,
    /// Startup couldn't read the credential store, so a late-arriving one may restore the
    /// saved sign-in unless the user acts first.
    pub(super) late_login: bool,
    /// Wait for the late proxy auth lookup before restoring the saved sign-in.
    pub(super) late_login_after_proxy: bool,
    lastfm: Attempts,
    connecting: Option<Connecting>,
    brainz: Attempts,
    /// A new ListenBrainz token is checked or stored.
    checking: bool,
    /// A ListenBrainz token is stored.
    listenbrainz: bool,
    /// The scrobblers' own reads: a restart replaces the one that waits.
    lastfm_read: KeyringWork,
    listenbrainz_read: KeyringWork,
}

impl AccountState {
    fn secrets(&self, service: Service) -> &Attempts {
        match service {
            Service::Lastfm => &self.lastfm,
            Service::ListenBrainz => &self.brainz,
        }
    }

    /// Ready once what was asked of the store for Last.fm and ListenBrainz is done.
    pub(super) fn secrets_done(&self) -> impl Future<Output = ()> + use<> {
        let (lastfm, brainz) = (self.lastfm.done(), self.brainz.done());
        async move {
            lastfm.await;
            brainz.await;
        }
    }
}

impl Controller {
    pub(super) fn after_sign_in(&mut self, apply: impl FnOnce(&mut Controller) + Send + 'static) {
        if let Some(waiting) = &mut self.account.signing_in {
            waiting.push(Box::new(apply));
        } else {
            apply(self);
        }
    }

    pub(super) fn account_action(&mut self, action: AccountAction) {
        match action {
            AccountAction::SignIn(cookies) => self.sign_in(cookies),
            AccountAction::SignOut { clear } => {
                self.flush_playlist_removal(None);
                self.sign_out();
                if clear {
                    self.clear_traces();
                }
            }
            AccountAction::ForgetLogin(id) => self.delete_login(Some(id)),
            AccountAction::SwitchIdentity(identity) => {
                self.flush_playlist_removal(None);
                self.switch_identity(identity);
            }
            AccountAction::Premium(session, identity, available) => {
                if self.api.as_ref().is_some_and(|api| {
                    api.session_number() == session && api.identity() == &identity
                }) {
                    self.premium_available(available);
                }
            }
            AccountAction::Set(change) => self.change(change),
            AccountAction::ApplySettings(edit) => {
                let saved = self.apply_settings(&edit);
                (self.ui.events)(UiEvent::SettingsApplied(saved));
            }
            AccountAction::LastfmStatus => self.look_at_accounts(),
            AccountAction::LastfmConnect => self.lastfm_connect(),
            AccountAction::LastfmRefusalShown => self.scrobblers.told(),
            AccountAction::DiscordClear => {
                if let Some(p) = &self.presence {
                    p.clear();
                }
            }
            AccountAction::DiscordConnect => {
                if let Some(p) = &self.presence {
                    p.connect();
                }
            }
            AccountAction::DiscordCheck => match &self.presence {
                Some(p) => p.check(),
                None => (self.ui.events)(UiEvent::Discord(presence::off_status())),
            },
            AccountAction::LocalApiCheck => self.report_local_api(),
            AccountAction::LocalApiRegenerate => self.regenerate_api_token(),
            AccountAction::LastfmApproved => self.lastfm_approved(),
            AccountAction::LastfmCancel => self.lastfm_cancel(),
            AccountAction::LastfmSignOut => {
                log!("Last.fm: signing out");
                self.account.lastfm.end();
                self.account.connecting = None;
                self.settings.lastfm_enabled = false;
                self.save_settings();
                self.restart_scrobbler(Service::Lastfm);
                self.disconnect(Service::Lastfm);
                self.lastfm_event(LastfmStatus::SignedOut, None);
            }
            AccountAction::LastfmKeys(keys) => self.lastfm_keys_changed(keys),
            AccountAction::ListenbrainzSave(token) => self.listenbrainz_save(token),
            AccountAction::ListenbrainzRemove => {
                log!("ListenBrainz: removing the token");
                self.account.brainz.end();
                self.account.checking = false;
                self.account.listenbrainz = false;
                self.settings.listenbrainz_enabled = false;
                self.save_settings();
                self.restart_scrobbler(Service::ListenBrainz);
                self.disconnect(Service::ListenBrainz);
                self.listenbrainz_event(ListenBrainzStatus::SignedOut, None);
            }
        }
    }

    pub(super) fn account_msg(&mut self, msg: AccountMsg) {
        match msg {
            AccountMsg::ScrobblerReady(service, id, connection) => {
                if self.scrobblers.finish(service, id, connection) {
                    self.scrobblers.flush_service(service);
                    self.refusal_notice();
                    self.ask_scrobbler_user(service);
                }
            }
            AccountMsg::ScrobblerOwner(service, id, owner) => {
                if self.scrobblers.owner_read(service, id, owner) {
                    self.scrobblers.flush_service(service);
                    self.ask_scrobbler_user(service);
                }
            }
            AccountMsg::ScrobblerUser(service, id, user) => {
                if let Some((login, owner)) = self.scrobblers.user_known(service, id, user) {
                    self.scrobblers.flush_service(service);
                    let outside = self.account.outside;
                    self.account.secrets(service).run(move || {
                        let secret = outside.get(service.secrets().0);
                        // Another may have been stored since.
                        if let Some(secret) = secret.filter(|s| fingerprint(s) == login) {
                            keep_owner(outside, service, Some(&secret), &owner);
                        }
                    });
                }
            }
            AccountMsg::SignedIn(id, Ok((api, kept, cache))) => {
                if !self
                    .ui
                    .catalog
                    .publish_login(Source::Live(api.clone()), &cache, kept)
                {
                    return;
                }
                log!("signed in");
                self.account.signing_in = None;
                self.plays_asked += 1;
                super::reconnect::keep_version(&self.paths, api.client_version());
                self.unreachable = None;
                self.resumed = false;
                // A new session starts as its own identity, and may be another account.
                self.ui
                    .episode_cleanup(self.episode_file.set_login(kept, &mut self.player));
                if self.settings.identity.take().is_some() {
                    self.save_settings_now();
                }
                self.session_file.set_login(Some(&api), kept);
                if kept && let Some(header) = api.cookie_header() {
                    self.account.save_renewals(&header, &api);
                }
                // Even an unconfirmed save can retire the previous deletion offer.
                if self.account.login_id() != id {
                    self.login_left(None, true);
                }
                self.api = Some(api);
                self.clear_ratings();
                self.stream_account_changed();
                self.song_versions.clear_missing();
                // No identity is saved now: the window asks which one when there are several,
                // holding the sign-in until it's chosen (`account_picker`).
                (self.ui.events)(UiEvent::AskIdentity);
                if !kept {
                    (self.ui.events)(UiEvent::SignInNotSaved);
                }
                (self.ui.events)(UiEvent::Account { signed_in: true });
                self.input(Input::SignedIn);
            }
            AccountMsg::LateLogin(id, reply) => self.apply_late_login(id, reply),
            AccountMsg::LoginChecked(id, marked, left) => {
                if self.account.login_id() == id && (left || marked) {
                    self.login_left(left.then_some(id), marked);
                }
            }
            AccountMsg::IdentityChecked(session, identity, listed) => {
                let current = self
                    .api
                    .as_ref()
                    .is_some_and(|a| a.session_number() == session && a.identity() == &identity);
                match listed {
                    _ if !current => {}
                    Ok(true) => log!("saved identity {identity:?} is listed"),
                    // Gone from the cookie jar, or refused: the session's own works.
                    Ok(false) | Err(ApiError::AuthExpired) => {
                        log!("saved identity {identity:?} isn't usable; using the session's own");
                        self.switch_identity(Identity::default());
                    }
                    Err(e) => log!("checking the saved identity: {e}"),
                }
            }
            AccountMsg::SignedIn(id, Err(why)) => {
                if self.account.login_id() != id {
                    return;
                }
                for apply in self.account.signing_in.take().unwrap_or_default() {
                    apply(self);
                }
                let event = match why {
                    ApiError::ConsentRequired => AccountEvent::ConsentRequired,
                    e => AccountEvent::SignInFailed(sign_in::sign_in_error(&e)),
                };
                (self.ui.events)(UiEvent::AccountNotice(event));
            }
            AccountMsg::LastfmChecked {
                look,
                session,
                custom_keys,
            } => {
                (self.ui.events)(UiEvent::AccountNotice(AccountEvent::LastfmKeys {
                    custom: custom_keys,
                }));
                if self.account.connecting.is_some() || !look.stands() {
                    return;
                }
                if self.scrobblers.signed_out(Service::Lastfm) {
                    self.scrobbler_signed_out(Service::Lastfm);
                } else {
                    let status = if session {
                        LastfmStatus::SignedIn
                    } else {
                        LastfmStatus::SignedOut
                    };
                    self.lastfm_event(status, None);
                }
            }
            AccountMsg::ListenbrainzChecked(look, stored) => {
                if !look.stands() {
                    return;
                }
                self.account.listenbrainz = stored;
                if self.account.checking {
                    return;
                }
                if self.scrobblers.signed_out(Service::ListenBrainz) {
                    self.scrobbler_signed_out(Service::ListenBrainz);
                } else {
                    let status = if stored {
                        ListenBrainzStatus::SignedIn
                    } else {
                        ListenBrainzStatus::SignedOut
                    };
                    self.listenbrainz_event(status, None);
                }
            }
            AccountMsg::LastfmKeysSaved(look, Ok(custom)) => {
                log!(
                    "Last.fm: API key {}; signed out",
                    if custom { "saved" } else { "removed" }
                );
                (self.ui.events)(UiEvent::AccountNotice(AccountEvent::LastfmKeys { custom }));
                if self.account.connecting.is_some() || !look.stands() {
                    return;
                }
                let hint = match (custom, build_keys().is_some()) {
                    (true, _) => {
                        tr!("Your API key is saved. Connect to sign in to Last.fm with it.")
                    }
                    (false, true) => tr!("Using featherplay's API key again. Connect to sign in."),
                    (false, false) => tr!("Your API key is removed. Last.fm needs one to connect."),
                };
                self.lastfm_event(LastfmStatus::SignedOut, Some(hint.into()));
            }
            AccountMsg::LastfmKeysSaved(_, Err(why)) => {
                log!("Last.fm: saving the API key failed: {why}");
                let connecting = self.account.connecting.as_ref();
                self.lastfm_event(
                    connecting.map_or(LastfmStatus::SignedOut, Connecting::status),
                    Some(tr!("Saving the API key failed: {}", why)),
                );
            }
            AccountMsg::ListenbrainzSaved(attempt, Ok(owner)) => {
                if !attempt.stands() {
                    return;
                }
                log!("ListenBrainz: token saved");
                // A new token for a profile that is connected leaves its switch alone.
                if !self.account.listenbrainz {
                    self.settings.listenbrainz_enabled = true;
                }
                self.account.listenbrainz = true;
                self.save_settings();
                self.scrobblers
                    .signed_in(Service::ListenBrainz, &self.paths, &owner);
                self.restart_scrobbler(Service::ListenBrainz);
                // It was stored before another token took its place; that one has the word.
                if !attempt.is_current() {
                    return;
                }
                self.account.checking = false;
                let sends = self.settings.scrobbling && self.settings.listenbrainz_enabled;
                let user = owner.user.unwrap_or_default();
                let connected = if sends {
                    tr!(
                        "Connected as {}. Listens go to your ListenBrainz profile.",
                        user
                    )
                } else {
                    tr!("Connected as {}.", user)
                };
                self.listenbrainz_event(ListenBrainzStatus::SignedIn, Some(connected));
            }
            AccountMsg::ListenbrainzSaved(attempt, Err(why)) => {
                log!("ListenBrainz: token not saved: {why}");
                if !attempt.is_current() {
                    return;
                }
                self.account.checking = false;
                let status = if self.account.listenbrainz {
                    ListenBrainzStatus::SignedIn
                } else {
                    ListenBrainzStatus::SignedOut
                };
                self.listenbrainz_event(status, Some(why));
            }
            AccountMsg::LoginKept(service, look) => {
                if !look.is_current() {
                    return;
                }
                let why = Some(tr!("Couldn't disconnect {}. Try again.", service.name()));
                match service {
                    Service::Lastfm => self.lastfm_event(LastfmStatus::SignedIn, why),
                    Service::ListenBrainz => {
                        self.account.listenbrainz = true;
                        self.listenbrainz_event(ListenBrainzStatus::SignedIn, why);
                    }
                }
            }
            AccountMsg::LastfmToken(attempt, _)
            | AccountMsg::LastfmSession(attempt, _)
            | AccountMsg::LastfmKeyRefused(attempt, ..)
            | AccountMsg::LastfmKeyAccepted(attempt, _)
                if !attempt.is_current() =>
            {
                log!("Last.fm: an answer for a connection given up; ignored");
            }
            AccountMsg::LastfmToken(_, Ok((token, keys))) => {
                log!("Last.fm: approval page opened");
                self.account.connecting = Some(Connecting::Waiting(token, keys));
                self.lastfm_event(LastfmStatus::Waiting, None);
            }
            AccountMsg::LastfmToken(_, Err(why)) => {
                log!("Last.fm: no token: {why}");
                self.account.connecting = None;
                self.lastfm_event(LastfmStatus::SignedOut, Some(why));
            }
            AccountMsg::LastfmSession(_, Ok(owner)) => {
                log!("Last.fm: signed in");
                self.account.connecting = None;
                self.settings.lastfm_enabled = true;
                self.save_settings();
                self.scrobblers
                    .signed_in(Service::Lastfm, &self.paths, &owner);
                self.restart_scrobbler(Service::Lastfm);
                self.lastfm_event(LastfmStatus::SignedIn, None);
            }
            AccountMsg::LastfmKeyRefused(_, fp, source) => {
                let refusal = self.scrobblers.refuse(fp, source, false);
                self.key_refused(refusal);
            }
            AccountMsg::LastfmKeyAccepted(_, fp) => {
                if self.scrobblers.forgive_fingerprint(&fp) {
                    log!("Last.fm: the API key refused before works again");
                    self.refusal_notice();
                }
            }
            AccountMsg::LastfmSession(_, Err((why, keep))) => {
                log!("Last.fm: no session: {why}");
                self.account.connecting = match self.account.connecting.take() {
                    Some(Connecting::Finishing(token, keys, _)) if keep => {
                        Some(Connecting::Waiting(token, keys))
                    }
                    _ => None,
                };
                let status = if keep {
                    LastfmStatus::Waiting
                } else {
                    LastfmStatus::SignedOut
                };
                self.lastfm_event(status, Some(why));
            }
        }
    }

    /// The startup watch for a late-starting Secret Service ended: either the service
    /// appeared on the session bus or the watch window expired.
    pub(super) fn keyring_appeared(&mut self, appeared: bool) {
        self.late_keyring = None;
        if !appeared {
            self.account.late_login = false;
            self.account.late_login_after_proxy = false;
            return;
        }
        log!("credential store appeared; checking saved logins");
        if self.settings.scrobbling {
            if self.settings.lastfm_enabled
                && !self.scrobblers.connected(Service::Lastfm)
                && self.account.connecting.is_none()
            {
                self.restart_scrobbler(Service::Lastfm);
            }
            if self.settings.listenbrainz_enabled
                && !self.scrobblers.connected(Service::ListenBrainz)
                && !self.account.checking
            {
                self.restart_scrobbler(Service::ListenBrainz);
            }
        }
        self.reload_local_api_token();
        if self.restore_late_proxy() {
            self.account.late_login_after_proxy = self.account.late_login;
        } else {
            self.start_late_login();
        }
    }

    /// A slow unlock for one service must not stall playback or reconnect the other.
    fn restart_scrobbler(&mut self, service: Service) {
        let tx = self.tx.clone();
        let reply = std::sync::Arc::new(move |sent| {
            let _ = tx.send(Msg::Scrobbled(sent));
        });
        let worker = match service {
            Service::Lastfm => &self.account.lastfm_read,
            Service::ListenBrainz => &self.account.listenbrainz_read,
        };
        if let Some(id) = self
            .scrobblers
            .begin(service, &self.settings, &self.paths, reply)
        {
            let tx = self.tx.clone();
            worker.submit(move || {
                let ready = AccountMsg::ScrobblerReady(service, id, service.connect());
                let _ = tx.send(Msg::Account(ready));
            });
        } else {
            worker.cancel_waiting();
        }
        self.refusal_notice();
    }

    /// Called only on the usual flush tick. A slow keyring cannot queue up reads.
    pub(super) fn retry_scrobbler(&mut self, service: Service) {
        let Some((id, login)) = self.scrobblers.retry_owner(service) else {
            return self.ask_scrobbler_user(service);
        };
        let (outside, tx) = (self.account.outside, self.tx.clone());
        self.account.secrets(service).run(move || {
            let (secret, owner) = service.secrets();
            let recovered = outside
                .get(secret)
                .filter(|s| fingerprint(s) == login)
                .and_then(|s| connection_owner(&s, outside.read(owner)));
            let _ = tx.send(Msg::Account(AccountMsg::ScrobblerOwner(
                service, id, recovered,
            )));
        });
    }

    /// Asks `service` for its account's name, when it was connected before the name was kept.
    pub(super) fn ask_scrobbler_user(&mut self, service: Service) {
        if let Some((id, answer)) = self.scrobblers.ask_user(service) {
            let tx = self.tx.clone();
            crate::task::spawn_detached(async move {
                let user = AccountMsg::ScrobblerUser(service, id, answer.await);
                let _ = tx.send(Msg::Account(user));
            });
        }
    }

    /// Last.fm refused a key just now: the Settings card's state, and the first time it's
    /// the built-in key, the window says so.
    pub(super) fn key_refused(&self, refusal: KeyRefusal) {
        self.refusal_notice();
        if refusal.tell {
            (self.ui.events)(UiEvent::LastfmKeyRefused);
        }
    }

    /// `service` ended the session (Last.fm) or refused the token (ListenBrainz): its row
    /// shows it signed out, with what to do; its scrobbles wait in its queue.
    pub(super) fn scrobbler_signed_out(&self, service: Service) {
        match service {
            Service::Lastfm => self.lastfm_event(
                LastfmStatus::SignedOut,
                Some(tr!("Last.fm ended featherplay's session, so your scrobbles are kept here for now. Connect again to send them.").into()),
            ),
            Service::ListenBrainz => self.listenbrainz_event(
                ListenBrainzStatus::SignedOut,
                Some(tr!("ListenBrainz refused your token, so your listens are kept here for now. Add a new token to send them.").into()),
            ),
        }
    }

    /// The Settings card's refused-key state, and the count of scrobbles kept waiting.
    pub(super) fn refusal_notice(&self) {
        (self.ui.events)(UiEvent::AccountNotice(AccountEvent::LastfmRefused {
            builtin: self.scrobblers.builtin_refused(),
            waiting: self.scrobblers.lastfm_waiting(),
        }));
    }

    /// The Settings page opened: what the store holds, unless something newer is under way.
    fn look_at_accounts(&mut self) {
        if let Some(connecting) = &self.account.connecting {
            self.lastfm_event(connecting.status(), None);
        }
        self.refusal_notice();
        let outside = self.account.outside;
        let (tx, look) = (self.tx.clone(), self.account.lastfm.look());
        self.account.lastfm.run(move || {
            let _ = tx.send(Msg::Account(AccountMsg::LastfmChecked {
                look,
                session: outside.get(SecretKey::LastfmSession).is_some(),
                custom_keys: outside.get(SecretKey::LastfmApiKey).is_some(),
            }));
        });
        let (tx, look) = (self.tx.clone(), self.account.brainz.look());
        self.account.brainz.run(move || {
            let stored = outside.get(SecretKey::ListenbrainzToken).is_some();
            let _ = tx.send(Msg::Account(AccountMsg::ListenbrainzChecked(look, stored)));
        });
    }

    fn lastfm_connect(&mut self) {
        // It's too late for another token: this one's session may be stored already.
        if let Some(Connecting::Finishing(..)) = self.account.connecting {
            return self.lastfm_event(LastfmStatus::Finishing, None);
        }
        log!("Last.fm: asking for a token");
        let attempt = self.account.lastfm.begin();
        self.account.connecting = Some(Connecting::Opening);
        self.lastfm_event(LastfmStatus::Opening, None);
        let tx = self.tx.clone();
        let refused = self.scrobblers.refused().keys();
        let outside = self.account.outside;
        // After a change of the keys that is still being written.
        let (found, keys) = tokio::sync::oneshot::channel();
        self.account.lastfm.run(move || {
            let _ = found.send(lastfm_keys(outside));
        });
        crate::task::spawn_detached(async move {
            let keys = keys.await.ok().flatten();
            let Some(keys) = keys else {
                log!("Last.fm: no API key");
                let why = tr!(
                    "Last.fm needs an API key, and this build has none. Create one at last.fm/api/account/create, then enter it in Last.fm API settings."
                );
                let _ = tx.send(Msg::Account(AccountMsg::LastfmToken(
                    attempt,
                    Err(why.into()),
                )));
                return;
            };
            let fp = fingerprint(&keys.key);
            // A key refused before is asked once more on this click: what refused it may
            // have passed (a proxy's block page, a key Last.fm restored).
            let was_refused = refused.contains(&fp);
            if was_refused {
                log!("Last.fm: the API key was refused before; asking again");
            }
            let result = match outside.lastfm_token(&keys).await {
                Ok((url, token)) => {
                    if was_refused {
                        let accepted = AccountMsg::LastfmKeyAccepted(attempt.clone(), fp);
                        let _ = tx.send(Msg::Account(accepted));
                    }
                    let wanted = attempt.clone();
                    let opened = crate::task::blocking(move || {
                        wanted.is_current().then(|| outside.open(&url))
                    })
                    .await
                    .unwrap_or_else(|e| Some(Err(e.to_string())));
                    match opened {
                        None => return,
                        Some(Ok(())) => Ok((token, keys)),
                        Some(Err(e)) => Err(tr!("The browser didn't open: {}", e)),
                    }
                }
                Err(e) if e.is_key_refused() => {
                    log!("Last.fm: the API key is refused ({e})");
                    let refused = AccountMsg::LastfmKeyRefused(attempt.clone(), fp, keys.source);
                    let _ = tx.send(Msg::Account(refused));
                    Err(key_refused_text(keys.source).into())
                }
                Err(e) => Err(lastfm_error(&e)),
            };
            let _ = tx.send(Msg::Account(AccountMsg::LastfmToken(attempt, result)));
        });
    }

    fn lastfm_approved(&mut self) {
        let (token, keys) = match self.account.connecting.take() {
            Some(Connecting::Waiting(token, keys)) => (token, keys),
            None => return self.look_at_accounts(),
            under_way => {
                self.account.connecting = under_way;
                return;
            }
        };
        log!("Last.fm: asking for the session");
        let attempt = self.account.lastfm.begin();
        let before = Before::default();
        self.account.connecting = Some(Connecting::Finishing(
            token.clone(),
            keys.clone(),
            before.clone(),
        ));
        self.lastfm_event(LastfmStatus::Finishing, None);
        let tx = self.tx.clone();
        let outside = self.account.outside;
        crate::task::spawn_detached(async move {
            let failed = match outside.lastfm_session(&keys, &token).await {
                Ok((session, user)) => {
                    let stored = attempt.clone();
                    attempt.store(move || {
                        let result = store_login(outside, Service::Lastfm, Some(&before), &session, user)
                            .map_err(|e| (tr!("Saving the session failed: {}", e), false));
                        let _ = tx.send(Msg::Account(AccountMsg::LastfmSession(stored, result)));
                    });
                    return;
                }
                // Not approved yet: the token stays valid for an hour, so try again.
                Err(LastFmError::Api { code: 14, .. }) => (
                    tr!("Last.fm hasn't been approved yet. Approve featherplay in the browser, then try again.")
                        .into(),
                    true,
                ),
                Err(LastFmError::Api { code: 15, .. }) => (
                    tr!("That approval expired. Connect again.").into(),
                    false,
                ),
                Err(e) if e.is_key_refused() => {
                    log!("Last.fm: the API key is refused ({e})");
                    let fp = fingerprint(&keys.key);
                    let refused = AccountMsg::LastfmKeyRefused(attempt.clone(), fp, keys.source);
                    let _ = tx.send(Msg::Account(refused));
                    (key_refused_text(keys.source).into(), false)
                }
                Err(e @ LastFmError::Http(_)) => (lastfm_error(&e), true),
                Err(e) => (lastfm_error(&e), false),
            };
            let _ = tx.send(Msg::Account(AccountMsg::LastfmSession(
                attempt,
                Err(failed),
            )));
        });
    }

    fn lastfm_cancel(&mut self) {
        let Some(connecting) = self.account.connecting.take() else {
            // It had just ended by itself.
            return self.look_at_accounts();
        };
        log!("Last.fm: connecting cancelled");
        self.account.lastfm.end();
        if let Connecting::Finishing(_, _, before) = connecting {
            let outside = self.account.outside;
            self.account
                .lastfm
                .run(move || end_session(outside, &before));
        }
        self.lastfm_event(LastfmStatus::SignedOut, None);
    }

    /// Deletes `service`'s login, once the attempts at it have ended. The page hears when
    /// the store keeps it, and offers Disconnect again.
    fn disconnect(&self, service: Service) {
        let (outside, tx) = (self.account.outside, self.tx.clone());
        let secrets = self.account.secrets(service);
        let look = secrets.look();
        secrets.run(move || {
            if !delete_login(outside, service) {
                let _ = tx.send(Msg::Account(AccountMsg::LoginKept(service, look)));
            }
        });
    }

    fn lastfm_event(&self, status: LastfmStatus, message: Option<String>) {
        (self.ui.events)(UiEvent::AccountNotice(AccountEvent::Lastfm(
            status, message,
        )));
    }

    /// Stores or removes the user's API key, then signs out of Last.fm: the session was
    /// made with the old key.
    fn lastfm_keys_changed(&mut self, keys: Option<ApiKeys>) {
        log!(
            "Last.fm: {} the user's API key",
            if keys.is_some() { "saving" } else { "removing" }
        );
        if let Some(k) = &keys {
            self.scrobblers.forgive(&k.key);
        }
        self.account.lastfm.end();
        let before = match self.account.connecting.take() {
            Some(Connecting::Finishing(_, _, before)) => before,
            _ => Before::default(),
        };
        self.settings.lastfm_enabled = false;
        self.save_settings();
        self.restart_scrobbler(Service::Lastfm);
        let (tx, look) = (self.tx.clone(), self.account.lastfm.look());
        let outside = self.account.outside;
        self.account.lastfm.run(move || {
            let result = store_keys(outside, keys.as_ref()).map(|()| keys.is_some());
            // The session goes even when the keys stay: the page says signed out.
            end_session(outside, &before);
            let _ = tx.send(Msg::Account(AccountMsg::LastfmKeysSaved(look, result)));
        });
    }

    fn listenbrainz_save(&mut self, token: Token) {
        log!("ListenBrainz: checking a token");
        let attempt = self.account.brainz.begin();
        self.account.checking = true;
        self.listenbrainz_event(ListenBrainzStatus::Checking, None);
        let tx = self.tx.clone();
        let outside = self.account.outside;
        crate::task::spawn_detached(async move {
            let token = token.0.trim().to_string();
            let user = match outside.listenbrainz_user(&token).await {
                Ok(user) => user,
                Err(e) => {
                    let failed = Err(listenbrainz_error(&e));
                    let _ = tx.send(Msg::Account(AccountMsg::ListenbrainzSaved(attempt, failed)));
                    return;
                }
            };
            let stored = attempt.clone();
            attempt.store(move || {
                let result = store_login(outside, Service::ListenBrainz, None, &token, Some(user))
                    .map_err(|e| tr!("Saving the token failed: {}", e));
                let _ = tx.send(Msg::Account(AccountMsg::ListenbrainzSaved(stored, result)));
            });
        });
    }

    fn listenbrainz_event(&self, status: ListenBrainzStatus, message: Option<String>) {
        (self.ui.events)(UiEvent::AccountNotice(AccountEvent::ListenBrainz(
            status, message,
        )));
    }
}

/// The keys in use now. Blocks.
fn lastfm_keys(outside: &dyn Outside) -> Option<LastfmKeys> {
    pick_keys(
        outside.get(SecretKey::LastfmApiKey),
        outside.get(SecretKey::LastfmApiSecret),
        build_keys(),
    )
}

/// Stores both halves of the user's API key, or deletes both. When the second can't be, the
/// first is put back: the key and the secret in the store belong together. Blocks.
fn store_keys(outside: &dyn Outside, keys: Option<&ApiKeys>) -> Result<(), String> {
    let put = |half, value: Option<&str>| match value {
        Some(value) => outside.set(half, value),
        None => outside.delete(half),
    };
    let old = outside.read(SecretKey::LastfmApiKey)?;
    put(SecretKey::LastfmApiKey, keys.map(|k| k.key.trim()))?;
    put(SecretKey::LastfmApiSecret, keys.map(|k| k.secret.trim())).inspect_err(|_| {
        if let Err(e) = put(SecretKey::LastfmApiKey, old.as_deref()) {
            log!("Last.fm: putting the API key back failed: {e}");
        }
    })
}

/// Keeps whose `secret`, a session or token, is; without one, whose the last was. Whether
/// the store took it. Blocks.
fn keep_owner(
    outside: &dyn Outside,
    service: Service,
    secret: Option<&str>,
    owner: &Owner,
) -> bool {
    outside
        .set(service.secrets().1, &owner.kept(secret))
        .inspect_err(|e| log!("{}: keeping whose login it is failed: {e}", service.name()))
        .is_ok()
}

/// Read both slots on the service's ordered worker before changing either one.
/// Only the decoded owner leaves that worker (for a late Last.fm cancellation).
struct Login {
    secret: Option<String>,
    kept: Option<String>,
    owner: Option<Owner>,
}

impl Login {
    fn read(outside: &dyn Outside, service: Service) -> Result<Self, String> {
        let (secret, owner) = service.secrets();
        let secret = outside.read(secret)?;
        let kept = outside.read(owner)?;
        // A record that isn't this secret's, as a disconnect or a replacement that failed
        // halfway leaves it, is nobody's: the next login gets no play without a name.
        let owner = Owner::of(secret.as_deref(), kept.as_deref());
        Ok(Self {
            secret,
            kept,
            owner,
        })
    }
}

/// Write the owner first. Even a store that reports failure after applying a
/// write must get the original bytes back, including a genuinely empty slot.
fn store_login(
    outside: &dyn Outside,
    service: Service,
    before: Option<&Before>,
    secret: &str,
    user: Option<String>,
) -> Result<Owner, String> {
    let old = Login::read(outside, service)?;
    let last = old.owner;
    if let Some(before) = before {
        let _ = before.set(last.clone());
    }
    let next = Owner::next(last, user);
    let (secret_key, owner_key) = service.secrets();
    let restore = |key, value: Option<&str>| {
        let result = match value {
            Some(value) => outside.set(key, value),
            None => outside.delete(key),
        };
        if result.is_err() {
            log!("{}: could not restore the previous login", service.name());
        }
        result.is_ok()
    };
    if let Err(e) = outside.set(owner_key, &next.kept(Some(secret))) {
        restore(owner_key, old.kept.as_deref());
        return Err(e);
    }
    if let Err(e) = outside.set(secret_key, secret) {
        let restored = restore(secret_key, old.secret.as_deref());
        if !restored
            && old.kept.is_none()
            && !outside.read(secret_key).is_ok_and(|s| s == old.secret)
        {
            // The new secret may have stuck. Bind the empty slot to the old
            // login so the new one cannot look like a legacy login.
            restore(
                owner_key,
                Some(&Owner::default().kept(old.secret.as_deref())),
            );
        } else {
            restore(owner_key, old.kept.as_deref());
        }
        return Err(e);
    }
    Ok(next)
}

/// Deletes a Last.fm session that another is to follow (its key changed, or connecting was
/// cancelled), and keeps whose the login before was, for what waits to be sent. Where that
/// can't be noted the session stays, and what waits with it. Blocks.
fn end_session(outside: &dyn Outside, before: &Before) {
    let last = match before.get() {
        Some(last) => last.clone(),
        None => match Login::read(outside, Service::Lastfm) {
            Ok(login) => login.owner,
            Err(_) => return,
        },
    };
    match last {
        Some(last) => {
            if keep_owner(outside, Service::Lastfm, None, &last) {
                forget(outside, SecretKey::LastfmSession);
            }
        }
        None => {
            delete_login(outside, Service::Lastfm);
        }
    }
}

/// Removes the session or token, then whose it is. Whether the first is gone: if it stays,
/// its owner must stay with it, and an owner alone does no harm (`Login::read`). Blocks.
fn delete_login(outside: &dyn Outside, service: Service) -> bool {
    let (secret, owner) = service.secrets();
    let gone = forget(outside, secret);
    if gone {
        forget(outside, owner);
    }
    gone
}

fn forget(outside: &dyn Outside, key: SecretKey) -> bool {
    outside
        .delete(key)
        .inspect_err(|e| log!("deleting a login failed: {e}"))
        .is_ok()
}

fn listenbrainz_error(e: &ListenBrainzError) -> String {
    match e {
        ListenBrainzError::InvalidToken => tr!(
            "ListenBrainz didn't accept that token. Copy it again from listenbrainz.org/settings."
        )
        .into(),
        ListenBrainzError::Http(_) => {
            tr!("Couldn't reach ListenBrainz. Check the connection and try again.").into()
        }
        other => other.to_string(),
    }
}

/// A Discord worker for `settings`, reporting its connection to the controller; `None`
/// when Discord is off or this build has no client ID.
pub(super) fn start_presence(
    settings: &Settings,
    tx: &tokio::sync::mpsc::UnboundedSender<Msg>,
) -> Option<Presence> {
    let tx = tx.clone();
    Presence::new(settings, move |status| {
        let _ = tx.send(Msg::Discord(status));
    })
}

fn lastfm_error(e: &LastFmError) -> String {
    match e {
        LastFmError::Http(_) => {
            tr!("Couldn't reach Last.fm. Check the connection and try again.").into()
        }
        LastFmError::Api { code, message } => tr!("Last.fm said: {0} ({1})", message, code),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookie_debug_hides_the_value() {
        let c = Cookies("SAPISID=secret-value".into());
        assert!(!format!("{c:?}").contains("secret"));
        assert!(!format!("{:?}", AccountAction::SignIn(c)).contains("secret"));
        let keys = ApiKeys {
            key: "key-value".into(),
            secret: "secret-value".into(),
        };
        let shown = format!("{:?}", AccountAction::LastfmKeys(Some(keys)));
        assert!(!shown.contains("value"));
        let token = Token("token-value".into());
        assert!(!format!("{:?}", AccountAction::ListenbrainzSave(token)).contains("value"));
    }
}
