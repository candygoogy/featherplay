//! Signing in with a cookie header, signing out, a session that expired, and the
//! identities a session acts as (see `account.rs`).

use std::io;
use std::sync::{Arc, Mutex};

use featherplay_core::player::Input;
use featherplay_core::sync::LockExt;
use featherplay_core::tr;

use featherplay_store::{LibraryCache, Paths, SecretKey, Settings};
use featherplay_ytm::{ApiError, Identity, YtMusic};

use super::{AccountEvent, AccountMsg, AccountState, Cookies, Outside};
use crate::catalog::{Catalog, Source};
use crate::controller::{Controller, FileProblem, Msg, UiEvent, cookie_header};

/// No store call holds this lock: signing out must be able to leave the marker even
/// while a save is blocked.
#[derive(Default)]
pub(super) struct Login {
    /// Changes on sign-out and with each login saved or read.
    id: u64,
    /// Reconnects that read the login before a renewal must try again.
    renewals: u64,
    /// Sign-out couldn't remove a list. Its marker may have failed too.
    clear_library: bool,
}

fn marker(paths: &Paths) -> std::path::PathBuf {
    paths.config.join("signed-out")
}

// Written by an explicit sign-out: the next sign-in that is kept clears the library
// again, in case a file was in use. An empty marker only protects an unconfirmed save.
const CLEAR: &[u8] = b"clear";

fn clear_requested(path: &std::path::Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Ok(meta) if !meta.is_file() || meta.len() != CLEAR.len() as u64 => Ok(false),
        Err(e) => Err(e),
        Ok(_) => Ok(featherplay_store::read_cache(path, CLEAR.len())? == CLEAR),
    }
}

/// What reading the saved YouTube Music login found.
pub(in crate::controller) enum SavedLogin {
    /// A cookie header; the bool is true when it came from the OS credential store
    /// (false for `FEATHERPLAY_COOKIES_FILE` in dev builds).
    Found(String, bool),
    /// Signed out (marker present, fixtures mode, or nothing stored in the keyring).
    None,
    /// The credential store couldn't be read (missing, locked, or errored).
    Unreadable,
}

impl SavedLogin {
    #[cfg(test)]
    pub(in crate::controller) fn found(self) -> Option<(String, bool)> {
        match self {
            Self::Found(header, stored) => Some((header, stored)),
            Self::None | Self::Unreadable => None,
        }
    }
}

pub(in crate::controller) fn read_login(
    paths: &Paths,
    outside: &dyn Outside,
    fixtures: bool,
) -> SavedLogin {
    if fixtures {
        return SavedLogin::None;
    }
    let login = match marker(paths).symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            cookie_header(|| with_store(|| outside.read(SecretKey::YtCookies)))
        }
        _ => SavedLogin::None,
    };
    if matches!(login, SavedLogin::None) {
        remove_browser_profile(paths);
    }
    login
}

impl Controller {
    /// "Session expired, sign in again": the music keeps playing; the window asks to sign
    /// in. The cookie secret stays until a new sign-in replaces it.
    pub(crate) fn session_expired(&mut self) {
        self.after_sign_in(Self::expire);
    }

    fn expire(&mut self) {
        log!("session expired, sign in again");
        self.plays_asked += 1;
        self.api = None;
        self.unreachable = None;
        self.resumed = false;
        self.ui.catalog.sign_out();
        self.stream_account_changed();
        self.session_file.set_owner(None);
        self.clear_ratings();
        // Before the window hears of it, so it can't show the feed again.
        forget_home(&self.paths);
        (self.ui.events)(UiEvent::AccountNotice(AccountEvent::SessionExpired));
        (self.ui.events)(UiEvent::Account { signed_in: false });
    }

    pub(super) fn sign_in(&mut self, cookies: Cookies) {
        // The user's own sign-in wins over a late-arriving keyring.
        self.account.late_login = false;
        self.account.late_login_after_proxy = false;
        if self.account.signing_in.is_some() {
            return;
        }
        self.account.signing_in = Some(Vec::new());
        log!("signing in ({} byte cookie header)", cookies.0.len());
        let tx = self.tx.clone();
        let catalog = self.ui.catalog.clone();
        let paths = self.paths.clone();
        let outside = self.account.outside;
        let login = self.account.login.clone();
        // While old replies are held, only sign-out can change the login number.
        let id = self.account.login_id();
        let marker = marker(&self.paths);
        let work = crate::task::spawn_on(&tokio::runtime::Handle::current(), async move {
            let check = outside.check_session(&cookies.0);
            let api = tokio::time::timeout(std::time::Duration::from_secs(60), check)
                .await
                .map_err(|_| ApiError::Network("session check timed out".into()))??;
            let header = api.cookie_header().unwrap_or(cookies.0);
            let cache = crate::catalog::login_cache(&paths, &header);
            let pending = cache.clone();
            let saved = crate::task::blocking(move || {
                with_store(|| {
                    let mut current = login.lock_or_recover();
                    if current.id != id {
                        return Err("signed out".into());
                    }
                    prepare_login(&catalog, &pending, &marker, current.clear_library)
                        .map_err(|e| e.kind().to_string())?;
                    current.clear_library = false;
                    drop(current);
                    let key = SecretKey::YtCookies;
                    let result = outside.set(key, &header);
                    let read = outside.read(key);
                    let mut current = login.lock_or_recover();
                    if current.id != id {
                        return Err("signed out".into());
                    }
                    // Even an unconfirmed write can have replaced the old login.
                    let confirmed = read.map(|value| value.as_ref() == Some(&header));
                    if result.is_ok() || confirmed != Ok(false) {
                        current.id += 1;
                    }
                    result?;
                    if !confirmed? {
                        return Err("stored session did not match".into());
                    }
                    featherplay_store::remove_file(&marker).map_err(|e| e.kind().to_string())
                })
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
            let kept = saved.is_ok();
            crate::diagnostics::sign_in_kept(saved.err());
            Ok((api, kept, cache))
        });
        // Joining turns a panic or cancellation into the same reply as a failed check.
        crate::task::spawn_detached(async move {
            let result = work
                .await
                .unwrap_or_else(|_| Err(ApiError::Network("session check interrupted".into())));
            let _ = tx.send(Msg::Account(AccountMsg::SignedIn(id, result)));
        });
    }

    /// Acts as `identity` from now on: the catalog, likes and playlist edits. The music
    /// keeps playing. Saved for the next start.
    pub(super) fn switch_identity(&mut self, identity: Identity) {
        self.player.refresh_episode_progress();
        let Some(api) = &self.api else {
            log!("switching identities: signed out");
            return;
        };
        let next = match api.as_identity(&identity) {
            Ok(next) => next,
            Err(e) => {
                log!("switching identities failed: {e}");
                // Still the same identity; the first sign-in's picker waits for an answer.
                let current = api.identity().clone();
                self.end_rating_session();
                (self.ui.events)(UiEvent::Identity(current));
                return;
            }
        };
        log!("acting as {identity:?}");
        let changed = api.identity() != &identity;
        if changed {
            // A pick made before refresh belongs to the identity that selected it.
            self.player.set_episode_owner(None);
        }
        self.plays_asked += 1;
        self.session_file.set_owner(Some(&next));
        self.api = Some(next.clone());
        self.ui.catalog.set(Source::Live(next));
        if changed {
            self.stream_account_changed();
        }
        self.song_versions.clear_missing();
        self.together_fill_again();
        let key = (!identity.is_default()).then(|| identity.key());
        if self.settings.identity != key {
            self.settings.identity = key;
            self.save_settings_now();
        }
        if changed {
            self.clear_ratings();
        } else {
            self.end_rating_session();
        }
        self.push_state();
        (self.ui.events)(UiEvent::Identity(identity));
    }

    /// At startup with a saved identity: one read of the account switcher checks that the
    /// cookie jar still has it (`AccountMsg::IdentityChecked`).
    pub(crate) fn check_identity(&self) {
        let Some(api) = self.api.clone() else { return };
        if api.identity().is_default() {
            return;
        }
        let tx = self.tx.clone();
        crate::task::spawn_detached(async move {
            let identity = api.identity().clone();
            let listed = api
                .accounts()
                .await
                .map(|list| list.iter().any(|a| a.identity == identity));
            let _ = tx.send(Msg::Account(AccountMsg::IdentityChecked(
                api.session_number(),
                identity,
                listed,
            )));
        });
    }

    pub(super) fn sign_out(&mut self) {
        log!("signing out");
        self.account.late_login = false;
        self.account.late_login_after_proxy = false;
        self.account.signing_in = None;
        self.delete_login(None);
        self.ui
            .episode_cleanup(self.episode_file.signed_out(&mut self.player));
        self.plays_asked += 1;
        self.api = None;
        self.unreachable = None;
        self.resumed = false;
        if self.settings.identity.take().is_some() {
            self.save_settings_now();
        }
        self.ui.catalog.sign_out();
        self.stream_account_changed();
        self.session_file.set_owner(None);
        self.clear_ratings();
        if let Err(e) = LibraryCache::new(&self.paths).clear() {
            self.account.login.lock_or_recover().clear_library = true;
            log!("removing the library cache failed: {}", e.kind());
        }
        self.forget_saved_streams();
        remove_browser_profile(&self.paths);
        (self.ui.events)(UiEvent::Account { signed_in: false });
    }

    pub(super) fn delete_login(&self, retry: Option<u64>) {
        let login = self.account.login.clone();
        let (id, marked) = {
            let mut current = login.lock_or_recover();
            match retry {
                None => current.id += 1,
                Some(id) if id != current.id => return,
                Some(_) => {}
            }
            let marked = featherplay_store::write_atomic(&marker(&self.paths), CLEAR).is_ok();
            (current.id, marked)
        };
        if !marked {
            self.login_left(None, false);
        }
        let (outside, tx) = (self.account.outside, self.tx.clone());
        crate::task::blocking_detached(&tokio::runtime::Handle::current(), move || {
            let removed = with_store(|| {
                // A retry can queue behind a new sign-in.
                if login.lock_or_recover().id == id {
                    outside.delete(SecretKey::YtCookies)
                } else {
                    Ok(())
                }
            });
            let left = removed.is_err() && outside.has_store();
            let _ = tx.send(Msg::Account(AccountMsg::LoginChecked(id, marked, left)));
        });
    }

    /// Reads the saved login once a late-starting Secret Service appears on the bus.
    pub(super) fn start_late_login(&mut self) {
        if !self.account.late_login
            || self.api.is_some()
            || self.unreachable.is_some()
            || self.account.signing_in.is_some()
        {
            self.account.late_login = false;
            return;
        }
        let id = self.account.login_id();
        let paths = self.paths.clone();
        let outside = self.account.outside;
        let fixtures = self.fixture_stream.is_some();
        let identity = saved_identity(&self.settings);
        let tx = self.tx.clone();
        crate::task::spawn_detached(async move {
            let read_paths = paths.clone();
            let login = crate::task::blocking(move || read_login(&read_paths, outside, fixtures))
                .await
                .unwrap_or(SavedLogin::Unreadable);
            let reply = match login {
                SavedLogin::Found(cookies, stored) => {
                    let (result, resumed) =
                        outside.resume_session(&cookies, &identity, &paths).await;
                    Some((result, resumed, stored.then_some(Cookies(cookies))))
                }
                SavedLogin::None | SavedLogin::Unreadable => None,
            };
            let _ = tx.send(Msg::Account(AccountMsg::LateLogin(id, reply)));
        });
    }

    pub(super) fn apply_late_login(
        &mut self,
        id: u64,
        reply: Option<(Result<YtMusic, ApiError>, bool, Option<Cookies>)>,
    ) {
        if !self.account.late_login
            || self.account.login_id() != id
            || self.api.is_some()
            || self.unreachable.is_some()
            || self.account.signing_in.is_some()
        {
            return;
        }
        self.account.late_login = false;
        let Some((result, at_once, header)) = reply else {
            return;
        };
        let stored = header.is_some();
        if let Some(header) = &header {
            self.ui
                .catalog
                .restore_library(Some(crate::catalog::login_cache(&self.paths, &header.0)));
        }
        match super::super::reconnect::outcome(result) {
            super::super::reconnect::Outcome::Live(api) => {
                let api = *api;
                self.resumed = at_once;
                if self.resumed {
                    log!("late keyring: signed in with the kept client version");
                } else {
                    log!("late keyring: signed in");
                }
                if let Some(header) = &header {
                    self.account.save_renewals(&header.0, &api);
                }
                if stored != self.session_file.persistent() {
                    self.ui
                        .episode_cleanup(self.episode_file.set_login(stored, &mut self.player));
                }
                self.session_file.set_login(Some(&api), stored);
                self.api = Some(api.clone());
                self.sync_episode_owner();
                self.ui.catalog.set(Source::Live(api));
                self.stream_account_changed();
                self.plays_asked += 1;
                self.song_versions.clear_missing();
                self.together_fill_again();
                (self.ui.events)(UiEvent::Account { signed_in: true });
                self.input(Input::SignedIn);
                self.check_identity();
                self.refresh_session();
            }
            super::super::reconnect::Outcome::Expired => {
                self.input(Input::AuthExpired);
            }
            super::super::reconnect::Outcome::Unreachable => {
                self.unreachable = Some(super::super::reconnect::Reconnect::after_failure(
                    std::time::Instant::now(),
                ));
                self.ui.catalog.set(Source::Unreachable);
                (self.ui.events)(UiEvent::Account { signed_in: true });
                (self.ui.events)(UiEvent::Unreachable);
            }
        }
    }

    pub(super) fn login_left(&self, retry: Option<u64>, marked: bool) {
        (self.ui.events)(UiEvent::AccountNotice(AccountEvent::LoginLeft {
            retry,
            marked,
        }));
    }

    /// Empties the queue, the pins of every identity and the listening stats, on disk too,
    /// and removes the logs of earlier runs.
    pub(super) fn clear_traces(&mut self) {
        log!("clearing the queue, pins, listening stats and older logs");
        // The song playing now is written to the stats first, and goes with them below.
        self.input(Input::Empty);
        self.playing_from = Default::default();
        // An empty queue is never saved by itself, and the old one would be back at the
        // next start.
        self.session_file.cleared(&self.player);
        // An empty player shows nothing new, so Discord would keep the last song.
        self.shown = None;
        if let Some(presence) = &self.presence {
            presence.clear();
        }
        self.settings.pins.clear();
        self.save_settings_now();
        if let Err(e) = featherplay_store::folders::clear(&self.paths) {
            log!("clearing playlist folders failed: {}", e.kind());
            let left = featherplay_store::folders::dir_path(&self.paths);
            (self.ui.events)(UiEvent::FilesHeld(FileProblem::FoldersLeft(left)));
        }
        self.clear_stats(false);
        crate::diagnostics::remove_older(&crate::diagnostics::log_dir(&self.paths));
    }
}

fn remove_browser_profile(paths: &Paths) {
    let profile = paths.cache.join("webview2");
    crate::task::blocking_detached(&tokio::runtime::Handle::current(), move || {
        remove_profile(&profile)
    });
}

/// Deletes the sign-in window's WebView2 profile, which holds Google's own sign-in
/// cookies. Its msedgewebview2.exe processes can keep files open for a moment after the
/// window closes, so a failed delete is tried again for up to ~5 s. Blocks.
fn remove_profile(profile: &std::path::Path) {
    const TRIES: u32 = 10;
    for attempt in 1..=TRIES {
        match std::fs::remove_dir_all(profile) {
            Ok(()) => {
                log!("sign-in profile removed");
                return;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) if attempt == TRIES => {
                log!("removing the sign-in profile failed: {}", e.kind());
            }
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(500)),
        }
    }
}

/// Deletes Home's cached feed (every identity's), keeping the Library's lists: a session
/// that ended.
fn forget_home(paths: &featherplay_store::Paths) {
    let cache = featherplay_store::LibraryCache::new(paths);
    match cache.forget(featherplay_store::LibraryList::Home) {
        Ok(()) => log!("home feed cache removed"),
        Err(e) => log!("removing the home feed cache failed: {}", e.kind()),
    }
}

/// The identity saved by the account menu, or the session's own when there is none (or
/// the file was edited into something that isn't one).
pub(crate) fn saved_identity(settings: &Settings) -> Identity {
    settings
        .identity
        .as_deref()
        .and_then(Identity::from_key)
        .unwrap_or_default()
}

fn prepare_login(
    catalog: &Catalog,
    cache: &LibraryCache,
    marker: &std::path::Path,
    clear_library: bool,
) -> io::Result<()> {
    catalog.replace_session(Some(cache.clone()));
    if clear_library || clear_requested(marker)? {
        cache.clear()?;
    }
    featherplay_store::write_atomic(marker, b"")?;
    cache.forget_fetched()
}

/// Serialize the compare and save with sign-out and replacement sign-ins. No
/// credential store operation runs on the HTTP thread.
fn with_store<T>(f: impl FnOnce() -> T) -> T {
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock_or_recover();
    f()
}

impl AccountState {
    pub(super) fn login_id(&self) -> u64 {
        self.login.lock_or_recover().id
    }

    pub(in crate::controller) fn renewals(&self) -> u64 {
        self.login.lock_or_recover().renewals
    }

    /// Check the reconnect and retire the preceding writer in one step.
    pub(in crate::controller) fn accept_reconnect(&self, renewals: u64, replace: bool) -> bool {
        let mut login = self.login.lock_or_recover();
        if login.renewals != renewals {
            return false;
        }
        if replace {
            login.id += 1;
        }
        true
    }

    pub(in crate::controller) fn save_renewals(&self, stored: &str, api: &YtMusic) {
        let renew = Arc::new(self.renewal_writer(stored));
        api.on_cookie_change(stored, move |previous, next| {
            let renew = renew.clone();
            crate::task::write_in_order(move || renew(&previous, &next));
        });
    }

    /// A renewal may replace its predecessor or the last header this session saved
    /// (a write can fail). A different login in the store always wins.
    pub(in crate::controller) fn renewal_writer(
        &self,
        initial: &str,
    ) -> impl Fn(&str, &str) + use<> {
        let last = Mutex::new(initial.to_owned());
        let (login, outside) = (self.login.clone(), self.outside);
        let id = self.login_id();
        move |previous, next| {
            with_store(|| {
                let key = SecretKey::YtCookies;
                let Some(stored) = outside.get(key) else {
                    return;
                };
                let mut last = last.lock_or_recover();
                if stored == next {
                    next.clone_into(&mut last);
                    return;
                }
                let mut current = login.lock_or_recover();
                if current.id != id || (stored != previous && stored != *last) {
                    return;
                }
                // A write can reach the store even if it reports an error.
                current.renewals += 1;
                drop(current);
                match outside.set(key, next) {
                    Ok(()) => next.clone_into(&mut last),
                    Err(e) => log!("saving the renewed session failed: {e}"),
                }
            })
        }
    }
}

/// What the sign-in page says when a session doesn't work. The details go to the log.
pub fn sign_in_error(e: &ApiError) -> String {
    log!("sign-in: {e}");
    match e {
        ApiError::AuthExpired | ApiError::SignInRequired => {
            tr!("That session isn't signed in. Sign in again.").into()
        }
        ApiError::ConsentRequired => tr!("Review Google's consent options in your browser.").into(),
        ApiError::Network(_) if e.refused() => {
            tr!("The music service refused this request.").into()
        }
        ApiError::Network(_) => {
            tr!("Couldn't reach YouTube Music. Check the connection, then try again.").into()
        }
        ApiError::Parse(_) | ApiError::NotFound => {
            tr!("YouTube Music answered in a way featherplay doesn't understand. Try again later.")
                .into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::Asked;

    #[test]
    fn a_network_failure_reads_plainly_on_the_sign_in_page() {
        let raw = "error sending request for url (https://music.youtube.com/)";
        let text = sign_in_error(&ApiError::Network(raw.into()));
        assert!(!text.contains("error sending request"), "{text}");
        assert!(!text.contains("https://"), "{text}");
        assert!(text.contains("try again"), "{text}");
    }

    #[test]
    fn the_saved_identity_is_read_back_or_ignored() {
        let mut s = Settings::default();
        assert!(saved_identity(&s).is_default());
        s.identity = Some("0/100000000000000000002".into());
        let id = saved_identity(&s);
        assert_eq!(id.auth_user(), Some(0));
        assert_eq!(id.page_id(), Some("100000000000000000002"));
        s.identity = Some("not an identity".into());
        assert!(saved_identity(&s).is_default());
    }

    #[test]
    fn sign_out_removes_the_whole_profile() {
        let dir = crate::test_home("profile");
        let profile = dir.join("webview2");
        let cookies = profile.join("EBWebView/Default/Network");
        std::fs::create_dir_all(&cookies).unwrap();
        std::fs::write(cookies.join("Cookies"), b"x").unwrap();
        remove_profile(&profile);
        assert!(!profile.exists());
        // Already gone: nothing to do, no error.
        remove_profile(&profile);
        std::fs::remove_dir(&dir).unwrap();
    }

    /// What was cleared at a sign-out is gone at the next start too, whoever signs in.
    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn what_a_sign_out_clears_does_not_come_back() {
        use crate::controller::queue::PlayingFrom;
        use crate::controller::room_songs::Waiting;
        use crate::controller::tests::offline;
        use crate::fixtures::{FixtureSet, Fixtures};
        use featherplay_core::player::{LeftBy, Listen};
        use featherplay_store::{Paths, load_session, stats};
        use std::time::{Duration, SystemTime};

        let home = crate::test_home("sign-out-clears");
        let paths = Paths::from_home(&home);
        let logs = crate::diagnostics::log_dir(&paths);
        std::fs::create_dir_all(&logs).unwrap();
        let old_log = logs.join("featherplay-2026-11-01_10-00-00.log");
        std::fs::write(&old_log, "an earlier run").unwrap();
        let mut c = offline(paths.clone()).await;
        let tracks = Fixtures::load_set(FixtureSet::Demo)
            .unwrap()
            .liked_songs()
            .unwrap();
        let played = crate::stats::demo(&tracks, crate::stats::Now(1_790_000_000));
        stats::append_all(&stats::dir(&paths), &played).unwrap();
        // The song playing, and one of a room that waits for the catalogue's words.
        stats::keep_playing(&stats::dir(&paths), &played[0]).unwrap();
        let listen = Listen {
            track: tracks[0].clone(),
            started: SystemTime::UNIX_EPOCH,
            heard: Duration::from_secs(60),
            song: Duration::from_secs(60),
            left_by: LeftBy::Next,
        };
        c.room_songs.wait(Waiting::Listened(listen, None));
        c.feed(Input::Enqueue(tracks));
        c.feed(Input::ClearUpcoming);
        assert!(c.player.queue().undoable().is_some());
        c.playing_from = PlayingFrom::named("Late drive");
        c.persist_now();
        c.settings.pins = [("", "album:a"), ("0/1", "album:b")]
            .map(|(who, pin)| (who.to_string(), vec![pin.to_string()]))
            .into();
        c.save_settings_now();
        let mut folders = featherplay_store::folders::AccountFolders::default();
        let fid = folders.create("Keep", None).unwrap();
        folders.put_playlist(&fid, "PLkeep", None).unwrap();
        let (file, _) =
            featherplay_store::folders::FolderFile::open(paths.clone(), "owner_a".into()).unwrap();
        file.save(&folders).unwrap();
        let aside = featherplay_store::folders::dir_path(&paths)
            .join("owner_b.json.broken-20261229-000000");
        std::fs::write(&aside, b"{broken").unwrap();
        let saved = load_session(&paths).unwrap();
        assert!(!saved.session.queue.is_empty() && saved.playing_from.is_some());
        assert!(!stats::load(&stats::dir(&paths), 0, i64::MAX).is_empty());

        c.clear_traces();
        assert_eq!(c.player.queue().undoable(), None);
        assert!(crate::task::writes_done(Duration::from_secs(10)).await);
        c.persist_now();
        assert!(!c.room_songs.waits());
        drop(c);

        assert!(Settings::load(&paths).pins.is_empty());
        assert!(
            featherplay_store::folders::load(&paths, "owner_a")
                .unwrap()
                .is_empty()
        );
        assert!(!aside.exists());
        assert!(stats::load(&stats::dir(&paths), 0, i64::MAX).is_empty());
        assert!(stats::playing(&stats::dir(&paths)).is_none());
        assert!(!old_log.exists());
        // What the next start restores.
        let left = load_session(&paths);
        assert!(left.is_none_or(|s| s.session.queue.is_empty() && s.playing_from.is_none()));
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn ordinary_sign_out_keeps_folders_but_forgets_the_cached_owner() {
        use super::super::super::outside::Answer;
        use crate::controller::tests::offline;
        use featherplay_store::{LibraryList, Paths};

        struct NoStore;
        impl Outside for NoStore {
            fn has_store(&self) -> bool {
                false
            }
            fn check_session<'a>(&'a self, _: &'a str) -> Answer<'a, Result<YtMusic, ApiError>> {
                Box::pin(async { Err(ApiError::SignInRequired) })
            }
            fn read(&self, _: SecretKey) -> Result<Option<String>, String> {
                Ok(None)
            }
            fn set(&self, _: SecretKey, _: &str) -> Result<(), String> {
                Ok(())
            }
            fn delete(&self, _: SecretKey) -> Result<(), String> {
                Ok(())
            }
            fn open(&self, _: &str) -> Result<(), String> {
                Ok(())
            }
            fn lastfm_token<'a>(
                &'a self,
                _: &'a crate::scrobbler::LastfmKeys,
            ) -> Answer<'a, Result<(String, String), featherplay_lastfm::LastFmError>> {
                Box::pin(async { unreachable!() })
            }
            fn lastfm_session<'a>(
                &'a self,
                _: &'a crate::scrobbler::LastfmKeys,
                _: &'a str,
            ) -> Answer<'a, Result<(String, Option<String>), featherplay_lastfm::LastFmError>>
            {
                Box::pin(async { unreachable!() })
            }
            fn listenbrainz_user<'a>(
                &'a self,
                _: &'a str,
            ) -> Answer<'a, Result<String, featherplay_listenbrainz::ListenBrainzError>>
            {
                Box::pin(async { unreachable!() })
            }
        }
        static NO_STORE: NoStore = NoStore;

        let home = crate::test_home("sign-out-keeps-folders");
        let paths = Paths::from_home(&home);
        let mut c = offline(paths.clone()).await;
        c.account.outside = &NO_STORE;

        let cache = LibraryCache::new(&paths);
        cache
            .save("", LibraryList::FolderOwner, &"owner_a".to_owned())
            .unwrap();
        let mut folders = featherplay_store::folders::AccountFolders::default();
        let fid = folders.create("Jazz", None).unwrap();
        folders.put_playlist(&fid, "PLjazz", None).unwrap();
        let (file, _) =
            featherplay_store::folders::FolderFile::open(paths.clone(), "owner_a".into()).unwrap();
        file.save(&folders).unwrap();

        c.sign_out();

        // Cached owner goes with the library cache so the next account cannot inherit it.
        assert_eq!(
            LibraryCache::new(&paths).load::<String>("", LibraryList::FolderOwner),
            None
        );
        // Saved folders stay on disk for when owner_a signs back in.
        assert_eq!(
            featherplay_store::folders::load(&paths, "owner_a").unwrap(),
            folders
        );
    }

    fn live(label: &str) -> Source {
        Source::Live(
            YtMusic::resume(
                &format!("SAPISID={label};"),
                &Identity::default(),
                "1.20261101.01.00",
            )
            .unwrap(),
        )
    }

    #[cfg(feature = "test-support")]
    #[tokio::test]
    async fn account_ratings_survive_reconnect_but_not_an_identity_or_login_change() {
        use crate::controller::{Action, QueueAction};
        use crate::fixtures::{FixtureSet, Fixtures};
        use featherplay_core::model::LikeStatus;
        use featherplay_core::player::Input;
        use featherplay_store::{Paths, load_session};

        let home = crate::test_home("account-ratings");
        let paths = Paths::from_home(&home);
        let mut c = crate::controller::tests::offline(paths.clone()).await;
        let Source::Live(api) = live("first") else {
            unreachable!()
        };
        c.api = Some(api.clone());
        c.ui.catalog.set(Source::Live(api.clone()));
        let mut tracks = Fixtures::load_set(FixtureSet::Demo)
            .unwrap()
            .liked_songs()
            .unwrap();
        let id = tracks[0].id.clone();
        tracks[0].like = LikeStatus::Like;
        c.player.handle(Input::Enqueue(tracks));
        c.record_like(id.clone(), LikeStatus::Like);
        let sent = c
            .ratings
            .song(
                std::sync::Arc::new(c.ui.catalog.source()),
                id.clone(),
                LikeStatus::Dislike,
            )
            .unwrap();
        c.switch_identity(Identity::default());
        c.message(Msg::Rated(Box::new(sent), Ok(())));
        assert_eq!(c.likes.get(&id), Some(&LikeStatus::Like));
        // The window drops album progress when the startup refresh goes
        // offline. No old reply or unstarted write may join the next job.
        let current = std::sync::Arc::new(c.ui.catalog.source());
        let mut writes = c
            .ratings
            .album(current, vec![id.clone()], LikeStatus::Dislike);
        let pending = writes.pop().unwrap();
        c.resumed = true;
        c.refreshed(Err(ApiError::Network("offline".into())));
        let header = api.cookie_header().map(Cookies);
        assert!(c.unreachable.as_mut().unwrap().begin(c.account.renewals()));
        c.reconnected(Some((Ok(api), header)));
        assert!(
            c.ratings.album_finished(),
            "offline batch still owns the new session"
        );
        c.message(Msg::Rated(Box::new(pending), Ok(())));
        assert_eq!(c.likes.get(&id), Some(&LikeStatus::Like));
        assert_eq!(c.player.queue().current().unwrap().like, LikeStatus::Like);
        c.persist_now();
        let mut restarted = crate::controller::session_file::SessionSaves::new(paths.clone());
        restarted.set_login(c.api.as_ref(), true);
        assert_eq!(restarted.load().unwrap().queue[0].like, LikeStatus::Like);

        let origin = std::sync::Arc::new(c.ui.catalog.source());
        let old_track = c.player.queue().current().unwrap().clone();
        c.switch_identity(Identity::new(0, Some("123")).unwrap());
        assert!(c.likes.is_empty());
        let shown = c.shown_state.as_ref().unwrap();
        assert_eq!(
            shown.current.as_ref().unwrap().like,
            LikeStatus::Indifferent
        );
        assert!(
            shown
                .upcoming
                .iter()
                .all(|t| t.like == LikeStatus::Indifferent)
        );
        // A click can already be in the channel when the identity changes.
        // Disconnect the API so even an accidental dispatch stays offline.
        let active = c.api.take();
        c.ui.events = Box::new(|event| {
            assert!(
                !matches!(event, UiEvent::RatingResult(..)),
                "stale Like dispatched"
            );
        });
        c.action(Action::RateFrom(
            id.clone(),
            LikeStatus::Like,
            origin.clone(),
        ));
        c.ui.events = Box::new(|_| {});
        c.api = active;
        let before = c.shown_upcoming.clone();
        c.action(Action::QueueFrom(
            QueueAction::Enqueue(vec![old_track]),
            origin,
            Default::default(),
        ));
        assert_eq!(c.player.queue().upcoming(), &*before);

        // Only the first of two removals drawn from the same list can apply, and both have
        // their answer. That one can be undone, and no other in its place.
        let origin = std::sync::Arc::new(c.ui.catalog.source());
        assert!(before.len() >= 2);
        for number in 1..=2 {
            let asked = Asked {
                shown: before.clone(),
                number,
                ..Default::default()
            };
            let edit = QueueAction::Remove(vec![before.ids()[0]]);
            c.action(Action::QueueFrom(edit, origin.clone(), asked));
            let queue = &c.shown_state.as_ref().unwrap().queue;
            assert_eq!((queue.answered, queue.undo), (number, Some(1)));
        }
        assert_eq!(c.player.queue().upcoming(), &before[1..]);
        c.action(Action::Queue(QueueAction::Undo(2)));
        assert_eq!(c.player.queue().upcoming(), &before[1..]);
        c.action(Action::Queue(QueueAction::Undo(1)));
        assert_eq!(c.player.queue().upcoming(), &*before);
        assert_eq!(c.shown_state.as_ref().unwrap().queue.undo, None);
        c.action(Action::Queue(QueueAction::Remove(vec![before.ids()[0]])));
        assert_eq!(c.player.queue().upcoming(), &before[1..]);
        c.switch_identity(Identity::default());
        c.feed(Input::SetLike(id.clone(), LikeStatus::Like));
        c.record_like(id.clone(), LikeStatus::Like);
        c.resumed = true;
        c.refreshed(Err(ApiError::Network("offline".into())));
        let Source::Live(replacement) = live("replacement") else {
            unreachable!()
        };
        // An override that becomes available during the outage replaces
        // the stored login. Its ratings must stay in memory.
        let old_cache = LibraryCache::new(&paths);
        c.ui.catalog.restore_library(Some(old_cache.clone()));
        assert!(c.unreachable.as_mut().unwrap().begin(c.account.renewals()));
        c.reconnected(Some((Ok(replacement), None)));
        assert!(c.likes.is_empty());
        assert_eq!(
            c.player.queue().current().unwrap().like,
            LikeStatus::Indifferent
        );

        c.feed(Input::SetLike(id.clone(), LikeStatus::Dislike));
        c.persist_now();
        let saved = load_session(&paths).unwrap();
        assert!(
            saved.rating_owner.is_none(),
            "temporary reconnect persisted a rating owner"
        );
        assert_eq!(saved.session.queue[0].like, LikeStatus::Indifferent);
        assert!(!old_cache.active());
        let Source::Live(second) = live("second") else {
            unreachable!()
        };
        let cache = LibraryCache::new(&paths);
        c.ui.catalog.replace_session(Some(cache.clone()));
        c.account_msg(AccountMsg::SignedIn(
            c.account.login_id(),
            Ok((second, false, cache)),
        ));
        assert_eq!(
            c.player.queue().current().unwrap().like,
            LikeStatus::Indifferent
        );
        c.feed(Input::SetLike(id, LikeStatus::Like));
        c.persist_now();
        assert!(load_session(&paths).unwrap().rating_owner.is_none());
        assert_eq!(
            load_session(&paths).unwrap().session.queue[0].like,
            LikeStatus::Indifferent
        );
        assert_eq!(c.player.queue().current().unwrap().like, LikeStatus::Like);
        c.feed(Input::AuthExpired);
        assert_eq!(
            c.player.queue().current().unwrap().like,
            LikeStatus::Indifferent
        );
    }

    #[tokio::test]
    async fn late_playlist_writes_belong_to_one_login_and_identity() {
        let catalog = Catalog::new(tokio::runtime::Handle::current()).unwrap();
        let original = live("first");
        catalog.set(original.clone());
        assert!(catalog.accepts_write(&original));
        let Source::Live(api) = &original else {
            unreachable!()
        };
        let other = Identity::new(0, Some("123")).unwrap();
        catalog.set(Source::Live(api.as_identity(&other).unwrap()));
        assert!(!catalog.accepts_write(&original));
        catalog.set(live("second"));
        assert!(!catalog.accepts_write(&original));
        catalog.sign_out();
        assert!(!catalog.accepts_write(&original));
    }

    #[tokio::test]
    async fn library_cache_rejects_unsaved_logins_and_late_work_before_an_offline_restart() {
        use featherplay_store::{LibraryList, Paths};
        let home = crate::test_home("library-unsaved");
        let paths = Paths::from_home(&home);
        let catalog = || Catalog::new(tokio::runtime::Handle::current()).unwrap();
        let first = catalog();
        first.restore_library(Some(LibraryCache::new(&paths)));
        first.set(live("a"));
        let queued = first.library_cache(&first.source()).unwrap();
        let lists = [
            ("", LibraryList::Podcasts),
            ("2", LibraryList::Recent),
            ("", LibraryList::Home),
        ];
        for (identity, list) in lists {
            queued.save(identity, list, &["a"]).unwrap();
        }
        let next = LibraryCache::new(&paths);
        prepare_login(&first, &next, &marker(&paths), false).unwrap();
        assert!(first.library_cache(&first.source()).is_none());
        assert!(first.publish_login(live("b"), &next, false));
        assert!(
            first.live_or_fixtures(),
            "B is still signed in for this run"
        );
        assert!(first.library_cache(&first.source()).is_none());
        for (identity, list) in lists {
            queued.save(identity, list, &["late a"]).unwrap();
        }
        let restarted = catalog();
        restarted.restore_library(Some(LibraryCache::new(&paths)));
        restarted.set(Source::Unreachable);
        let offline = restarted.library_cache(&restarted.source()).unwrap();
        for (identity, list) in lists {
            let expected = (list == LibraryList::Recent).then(|| vec!["a".to_owned()]);
            assert_eq!(offline.load::<Vec<String>>(identity, list), expected);
        }
    }

    #[tokio::test]
    async fn library_cache_only_the_latest_reservation_can_publish_or_change_files() {
        use featherplay_store::{LibraryList, Paths};
        let home = crate::test_home("library-generation");
        let paths = Paths::from_home(&home);
        let catalog = Catalog::new(tokio::runtime::Handle::current()).unwrap();
        let old = LibraryCache::new(&paths);
        let new = LibraryCache::new(&paths);
        prepare_login(&catalog, &old, &marker(&paths), false).unwrap();
        prepare_login(&catalog, &new, &marker(&paths), false).unwrap();
        assert!(!catalog.publish_login(live("a"), &old, true));
        assert!(catalog.publish_login(live("b"), &new, true));
        assert!(catalog.library_cache(&live("a")).is_none());
        let queued = catalog.library_cache(&catalog.source()).unwrap();
        catalog.sign_out();
        let later = LibraryCache::new(&paths);
        prepare_login(&catalog, &later, &marker(&paths), false).unwrap();
        assert!(catalog.publish_login(live("b"), &later, true));
        let current = catalog.library_cache(&catalog.source()).unwrap();
        current.save("", LibraryList::Home, &["fresh"]).unwrap();
        queued.forget(LibraryList::Home).unwrap();
        queued.clear().unwrap();
        assert_eq!(queued.load::<Vec<String>>("", LibraryList::Home), None);
        assert_eq!(
            current.load::<Vec<String>>("", LibraryList::Home).unwrap(),
            ["fresh"]
        );
    }

    #[tokio::test]
    async fn library_cache_failed_clear_keeps_the_replacement_in_memory() {
        let home = crate::test_home("library-held");
        let paths = featherplay_store::Paths::from_home(&home);
        std::fs::create_dir_all(&paths.cache).unwrap();
        std::fs::write(paths.cache.join("library"), b"held").unwrap();
        let catalog = Catalog::new(tokio::runtime::Handle::current()).unwrap();
        let pending = LibraryCache::new(&paths);
        assert!(prepare_login(&catalog, &pending, &marker(&paths), false).is_err());
        assert!(catalog.publish_login(live("b"), &pending, false));
        assert!(catalog.library_cache(&catalog.source()).is_none());
    }

    #[test]
    fn an_expired_session_forgets_the_home_feed() {
        use featherplay_store::{LibraryCache, LibraryList, Paths};
        let dir = crate::test_home("expired");
        let paths = Paths::from_home(&dir);
        let cache = LibraryCache::new(&paths);
        for identity in ["", "2"] {
            cache
                .save(identity, LibraryList::Home, &vec!["feed".to_string()])
                .unwrap();
        }
        cache
            .save("", LibraryList::Liked, &vec!["a".to_string()])
            .unwrap();
        forget_home(&paths);
        assert_eq!(cache.load::<Vec<String>>("", LibraryList::Home), None);
        assert_eq!(cache.load::<Vec<String>>("2", LibraryList::Home), None);
        // The Library's lists stay until a new sign-in, as before.
        assert!(cache.load::<Vec<String>>("", LibraryList::Liked).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
