//! Answers that come after the person took away what they were for: a check, an approval or
//! a write of a secret, released here in the order that hurts. The store, the services and
//! the browser are stand-ins, and scrobbling is off, so nothing else reads a credential.

use std::sync::{Arc, Mutex, mpsc as std_mpsc};
use std::time::Duration;

use featherplay_integrations::UiCommand;
use featherplay_lastfm::LastFmError;
use featherplay_listenbrainz::ListenBrainzError;
use featherplay_store::{LibraryCache, LibraryList, Paths, SecretKey, Settings};
use featherplay_ytm::{ApiError, Identity};
use tokio::sync::{mpsc, oneshot};

use super::outside::{Answer, Outside};
use super::*;
use crate::catalog::Source;
use crate::scrobbler::{LastfmKeys, Owner, Service};

const YT: SecretKey = SecretKey::YtCookies;

/// What the code under test asked for; it waits until the test answers.
enum Asked {
    User(oneshot::Sender<Result<String, ListenBrainzError>>),
    Token(oneshot::Sender<Result<(String, String), LastFmError>>),
    Session(oneshot::Sender<Result<(String, Option<String>), LastFmError>>),
    /// A held store call has begun (`Fake::hold`); it goes on once this is dropped.
    Began(#[allow(dead_code)] std_mpsc::Sender<()>),
}

#[derive(Clone, Copy, PartialEq)]
enum Call {
    Open,
    Get,
    Set,
    AfterSet,
    Delete,
}

struct Fake {
    asks: mpsc::UnboundedSender<Asked>,
    secrets: Mutex<Vec<(SecretKey, String)>>,
    hold: Mutex<Option<(Call, SecretKey)>>,
    /// What the store answers with an error.
    refused: Mutex<Vec<(Call, SecretKey)>>,
    store_ready: Mutex<Option<oneshot::Receiver<bool>>>,
    opened: Mutex<usize>,
    reads: Mutex<usize>,
    /// Simulate a store becoming unavailable after the first read of this slot.
    read_once: Mutex<Option<(SecretKey, bool)>>,
}

impl Fake {
    fn has(&self, key: SecretKey) -> Option<String> {
        let secrets = self.secrets.lock().unwrap();
        secrets
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.clone())
    }

    fn put(&self, key: SecretKey, value: Option<&str>) {
        let mut secrets = self.secrets.lock().unwrap();
        secrets.retain(|(k, _)| *k != key);
        secrets.extend(value.map(|v| (key, v.to_owned())));
    }

    /// The next such call waits for the test (`Asked::Began`).
    fn hold(&self, call: Call, key: SecretKey) {
        *self.hold.lock().unwrap() = Some((call, key));
    }

    fn refuse(&self, calls: &[(Call, SecretKey)]) {
        *self.refused.lock().unwrap() = calls.to_vec();
    }

    fn watch_store(&self) -> oneshot::Sender<bool> {
        let (tx, rx) = oneshot::channel();
        *self.store_ready.lock().unwrap() = Some(rx);
        tx
    }

    fn allowed(&self, call: Call, key: SecretKey) -> Result<(), String> {
        let refused = self.refused.lock().unwrap();
        match refused.contains(&(Call::Open, key)) || refused.contains(&(call, key)) {
            true => Err("refused".into()),
            false => Ok(()),
        }
    }

    fn wait(&self, call: Call, key: SecretKey) {
        let held = self.hold.lock().unwrap().take_if(|h| *h == (call, key));
        if held.is_some() {
            let (go, wait) = std_mpsc::channel();
            let _ = self.asks.send(Asked::Began(go));
            let _ = wait.recv();
        }
    }

    fn ask<T: Send + 'static>(
        &self,
        ask: impl FnOnce(oneshot::Sender<T>) -> Asked,
    ) -> Answer<'_, T> {
        let (answer, wait) = oneshot::channel();
        let _ = self.asks.send(ask(answer));
        Box::pin(async { wait.await.expect("the test answers") })
    }
}

impl Outside for Fake {
    fn has_store(&self) -> bool {
        self.allowed(Call::Open, YT).is_ok()
    }

    fn wait_for_store(&self) -> Answer<'_, bool> {
        let rx = self.store_ready.lock().unwrap().take();
        Box::pin(async move {
            match rx {
                Some(rx) => rx.await.unwrap_or(false),
                None => std::future::pending().await,
            }
        })
    }

    fn check_session<'a>(&'a self, header: &'a str) -> Answer<'a, Result<YtMusic, ApiError>> {
        Box::pin(async move {
            match header {
                "panic" => panic!("lost session check"),
                "pending" => std::future::pending().await,
                "consent" => Err(ApiError::ConsentRequired),
                _ => YtMusic::resume(header, &Identity::default(), "1.20261101.01.00"),
            }
        })
    }

    fn read(&self, key: SecretKey) -> Result<Option<String>, String> {
        // What was there when the read began, however long it takes to come back.
        *self.reads.lock().unwrap() += 1;
        if let Some((once, seen)) = self.read_once.lock().unwrap().as_mut()
            && *once == key
            && std::mem::replace(seen, true)
        {
            return Err("unavailable".into());
        }
        let value = self.has(key);
        self.wait(Call::Get, key);
        self.allowed(Call::Get, key)?;
        Ok(value)
    }

    fn set(&self, key: SecretKey, value: &str) -> Result<(), String> {
        self.wait(Call::Set, key);
        self.allowed(Call::Set, key)?;
        self.put(key, Some(value));
        self.wait(Call::AfterSet, key);
        self.allowed(Call::AfterSet, key)
    }

    fn delete(&self, key: SecretKey) -> Result<(), String> {
        self.allowed(Call::Delete, key)?;
        self.put(key, None);
        Ok(())
    }

    fn open(&self, _: &str) -> Result<(), String> {
        *self.opened.lock().unwrap() += 1;
        Ok(())
    }

    fn lastfm_token<'a>(
        &'a self,
        _: &'a LastfmKeys,
    ) -> Answer<'a, Result<(String, String), LastFmError>> {
        self.ask(Asked::Token)
    }

    fn lastfm_session<'a>(
        &'a self,
        _: &'a LastfmKeys,
        _: &'a str,
    ) -> Answer<'a, Result<(String, Option<String>), LastFmError>> {
        self.ask(Asked::Session)
    }

    fn listenbrainz_user<'a>(
        &'a self,
        _: &'a str,
    ) -> Answer<'a, Result<String, ListenBrainzError>> {
        self.ask(Asked::User)
    }
}

struct Rig {
    c: Controller,
    fake: &'static Fake,
    asks: mpsc::UnboundedReceiver<Asked>,
    events: Arc<Mutex<Vec<UiEvent>>>,
    _controls: mpsc::UnboundedSender<UiCommand>,
    _home: crate::TestHome,
}

impl Rig {
    async fn new(name: &str) -> Rig {
        struct NoStreams;
        impl TestResolver for NoStreams {
            fn resolve(&self, _: &TrackId) -> ResolveFuture<'_> {
                Box::pin(std::future::pending())
            }
            fn refused(&self, _: &TrackId, _: &str, _: u64) {}
            fn usable(&self, _: &str) -> bool {
                true
            }
            fn health_epoch(&self) -> u64 {
                0
            }
        }

        let home = crate::test_home(name);
        let (controls, commands) = mpsc::unbounded_channel();
        let events = Arc::new(Mutex::new(Vec::new()));
        let heard = events.clone();
        let ui = UiLink {
            commands,
            controls: controls.downgrade(),
            actions: mpsc::unbounded_channel().1,
            events: Box::new(move |e| heard.lock().unwrap().push(e)),
            catalog: crate::catalog::Catalog::new(tokio::runtime::Handle::current()).unwrap(),
        };
        let settings = Settings {
            scrobbling: false,
            lastfm_enabled: false,
            listenbrainz_enabled: false,
            ..Settings::default()
        };
        let mut c = Controller::start_with_test_resolver(
            Paths::from_home(&home),
            ui,
            settings,
            Arc::new(NoStreams),
        )
        .await
        .unwrap();
        let (tx, asks) = mpsc::unbounded_channel();
        let fake: &'static Fake = Box::leak(Box::new(Fake {
            asks: tx,
            secrets: Mutex::default(),
            hold: Mutex::default(),
            refused: Mutex::default(),
            store_ready: Mutex::default(),
            opened: Mutex::default(),
            reads: Mutex::default(),
            read_once: Mutex::default(),
        }));
        c.account.outside = fake;
        Rig {
            c,
            fake,
            asks,
            events,
            _controls: controls,
            _home: home,
        }
    }

    fn act(&mut self, action: AccountAction) {
        self.c.account_action(action);
    }

    async fn asked(&mut self) -> Asked {
        tokio::time::timeout(Duration::from_secs(10), self.asks.recv())
            .await
            .expect("asked within 10 s")
            .unwrap()
    }

    /// A ListenBrainz token's check.
    async fn checked(&mut self) -> oneshot::Sender<Result<String, ListenBrainzError>> {
        match self.asked().await {
            Asked::User(answer) => answer,
            _ => panic!("the token is checked"),
        }
    }

    /// Connects to Last.fm up to its approval; the session is asked for.
    async fn approve_lastfm(
        &mut self,
    ) -> oneshot::Sender<Result<(String, Option<String>), LastFmError>> {
        self.act(AccountAction::LastfmConnect);
        let Asked::Token(answer) = self.asked().await else {
            panic!("a request token")
        };
        answer.send(Ok(("page".into(), "token".into()))).unwrap();
        self.settle().await;
        self.act(AccountAction::LastfmApproved);
        match self.asked().await {
            Asked::Session(answer) => answer,
            _ => panic!("the session"),
        }
    }

    /// Closes the app; the held store call goes on a moment later.
    async fn close(&mut self, began: Asked) {
        tokio::join!(self.c.quit(), async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            drop(began);
        });
    }

    /// Hands every answer to the controller until none has come for a while.
    async fn settle(&mut self) {
        let quiet = Duration::from_millis(150);
        while let Ok(Some(msg)) = tokio::time::timeout(quiet, self.c.rx.recv()).await {
            self.c.message(msg);
        }
    }

    fn begin_login(&mut self, header: &str) {
        self.act(AccountAction::SignIn(account::Cookies(header.into())));
    }

    async fn sign_in(&mut self, header: &str) {
        self.begin_login(header);
        self.login_checked().await;
        assert!(self.c.api.is_some());
    }

    fn next_login(&self) -> Option<String> {
        account::read_login(&self.c.paths, self.fake, false)
            .found()
            .map(|(header, _)| header)
    }

    fn removal(&self) -> Option<(Option<u64>, bool)> {
        self.last(|e| match e {
            UiEvent::AccountNotice(AccountEvent::LoginLeft { retry, marked }) => {
                Some((*retry, *marked))
            }
            _ => None,
        })
    }

    fn retry(&self) -> Option<u64> {
        self.removal()?.0
    }

    /// Wait for the worker's reply even when it has not started yet.
    async fn login_checked(&mut self) {
        let until = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let msg = tokio::time::timeout_at(until, self.c.rx.recv())
                .await
                .unwrap()
                .unwrap();
            use account::AccountMsg::{LoginChecked, SignedIn};
            let checked = matches!(msg, Msg::Account(LoginChecked(..) | SignedIn(..)));
            self.c.message(msg);
            if checked {
                return;
            }
        }
    }

    async fn retry_login(&mut self) {
        let id = self.retry().expect("offered Try again");
        self.events.lock().unwrap().clear();
        self.act(AccountAction::ForgetLogin(id));
        self.login_checked().await;
    }

    async fn sign_out(&mut self) {
        self.act(AccountAction::SignOut { clear: false });
        self.login_checked().await;
    }

    fn brainz(&self) -> Option<ListenBrainzStatus> {
        self.last(|e| match e {
            UiEvent::AccountNotice(AccountEvent::ListenBrainz(s, _)) => Some(*s),
            _ => None,
        })
    }

    fn lastfm(&self) -> Option<LastfmStatus> {
        self.last(|e| match e {
            UiEvent::AccountNotice(AccountEvent::Lastfm(s, _)) => Some(*s),
            _ => None,
        })
    }

    /// The token Settings copies.
    fn api_token(&self) -> String {
        self.last(|e| match e {
            UiEvent::LocalApi(n) => Some(n.token.as_ref()?.as_str().to_owned()),
            _ => None,
        })
        .expect("a token")
    }

    fn last<T>(&self, pick: impl Fn(&UiEvent) -> Option<T>) -> Option<T> {
        self.events.lock().unwrap().iter().rev().find_map(pick)
    }
}

fn token(text: &str) -> AccountAction {
    AccountAction::ListenbrainzSave(Token(text.into()))
}

const LOCAL: [LibraryList; 8] = [
    LibraryList::Recent,
    LibraryList::Played,
    LibraryList::Filled,
    LibraryList::Hidden,
    LibraryList::Dismissed,
    LibraryList::Pinned,
    LibraryList::ArtistPages,
    LibraryList::Picked,
];

impl Rig {
    fn seed_library(&self) {
        let cache = LibraryCache::new(&self.c.paths);
        for list in LOCAL {
            cache.save("", list, &["mine"]).unwrap();
        }
        let marks = serde_json::from_str(
            r#"[
            {"owner":"","id":"show","position_ms":75000},
            {"owner":"","id":"finished","position_ms":0,"played":true},
            {"owner":"signed-out","id":"show","position_ms":12000}
        ]"#,
        )
        .unwrap();
        featherplay_store::episodes::save(&marks, &self.c.paths).unwrap();
    }

    fn check_library(&self) {
        let catalog = &self.c.ui.catalog;
        let cache = catalog.library_cache(&catalog.source()).unwrap();
        for list in LOCAL {
            assert_eq!(
                cache.load::<Vec<String>>("", list),
                Some(vec!["mine".to_owned()]),
                "{list:?}"
            );
        }
        self.check_positions(75);
    }

    fn check_positions(&self, seconds: u64) {
        let mut player = Player::new(prefs(&self.c.settings));
        self.c.episode_file.restore(&mut player).unwrap();
        for (owner, start) in [("", seconds), ("signed-out", 12)] {
            player.set_episode_owner(Some(owner));
            assert_eq!(
                player
                    .changed_episode_progress()
                    .unwrap()
                    .played(&featherplay_core::model::TrackId("finished".into())),
                owner.is_empty() && seconds > 0
            );
            player.handle(Input::PlayTracks {
                tracks: vec![Track {
                    video_type: featherplay_core::model::VideoType::Episode,
                    ..tests::track("show")
                }],
                start: 0,
                radio: false,
            });
            assert_eq!(player.position().as_secs(), start);
        }
    }

    async fn restore_library(&self, online: bool) {
        let catalog = &self.c.ui.catalog;
        let (header, stored) = self
            .c
            .account
            .start_login(catalog, &self.c.paths, false)
            .found()
            .unwrap();
        assert!(stored);
        catalog.set(if online {
            Source::Live(self.fake.check_session(&header).await.unwrap())
        } else {
            Source::Unreachable
        });
        self.check_library();
    }
}

#[tokio::test]
async fn login_upgrade_keeps_local_lists_online_and_offline() {
    for online in [false, true] {
        let r = Rig::new("upgrade").await;
        r.fake.put(YT, Some("SAPISID=A"));
        r.seed_library();
        r.restore_library(online).await;
    }
}

#[cfg(windows)]
#[tokio::test]
async fn login_ignores_an_unreadable_file_left_by_a_test_build() {
    use std::os::windows::fs::OpenOptionsExt;
    let r = Rig::new("held").await;
    r.fake.put(YT, Some("SAPISID=A"));
    r.seed_library();
    let path = r.c.paths.cache.join("library/owner");
    std::fs::write(&path, b"old").unwrap();
    let _held = std::fs::File::options()
        .read(true)
        .share_mode(0)
        .open(path)
        .unwrap();
    r.restore_library(false).await;
}

#[cfg(windows)]
#[tokio::test]
async fn sign_out_finishes_removing_a_held_list_before_the_next_login() {
    use std::os::windows::fs::OpenOptionsExt;
    let mut r = Rig::new("held-list").await;
    r.sign_in("SAPISID=A").await;
    r.seed_library();
    let path = r.c.paths.cache.join("library/own/hidden.json");
    let hold = |path: &std::path::Path| {
        std::fs::File::options()
            .read(true)
            .share_mode(0)
            .open(path)
            .unwrap()
    };
    let held = hold(&path);
    r.fake.refuse(&[(Call::Delete, YT)]);
    r.sign_out().await;
    assert!(path.exists());
    r.fake.refuse(&[]);
    r.retry_login().await;
    r.c.account = Default::default();
    r.c.account.outside = r.fake;
    assert_eq!(r.next_login(), None);
    // While the list can't go, the new session stays off the disk.
    r.sign_in("SAPISID=B").await;
    assert!(
        r.events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, UiEvent::SignInNotSaved))
    );
    assert!(!r.c.session_file.persistent());
    assert_eq!(r.fake.has(YT), None);
    drop(held);
    // A sign-in that is refused removes nothing: the lists can be an older
    // version's by now, which doesn't know that this one was signed out.
    r.begin_login("panic");
    r.login_checked().await;
    assert!(path.exists());
    r.sign_in("SAPISID=B").await;
    assert_eq!(r.next_login().as_deref(), Some("SAPISID=B"));
    assert!(!path.exists());

    // An unconfirmed save left an empty marker. Neither it nor the list
    // can be changed at sign-out, but both are free at the next sign-in.
    r.seed_library();
    r.fake.refuse(&[(Call::Get, YT)]);
    r.sign_in("SAPISID=B").await;
    r.fake.refuse(&[]);
    let held = (hold(&path), hold(&r.c.paths.config.join("signed-out")));
    r.sign_out().await;
    assert_eq!(r.removal(), Some((None, false)));
    drop(held);
    r.sign_in("SAPISID=C").await;
    assert!(r.c.session_file.persistent());
    assert!(!path.exists());
    r.seed_library();
    r.sign_in("SAPISID=C").await;
    assert!(path.exists());
}

#[tokio::test]
async fn session_check_keeps_the_old_login_on_consent_and_local_data_through_expiry() {
    let mut r = Rig::new("consent").await;
    r.sign_in("SAPISID=A").await;
    r.seed_library();
    r.begin_login("consent");
    r.login_checked().await;
    assert!(
        r.events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, UiEvent::AccountNotice(AccountEvent::ConsentRequired)))
    );
    assert!(r.c.api.is_some());
    assert_eq!(r.next_login().as_deref(), Some("SAPISID=A"));
    r.check_library();
    r.c.session_expired();
    assert!(r.c.api.is_none());
    r.restore_library(true).await;
}

#[tokio::test]
async fn login_replacement_keeps_local_files_until_sign_out() {
    let mut r = Rig::new("replace").await;
    let song = TrackId("refused".into());
    r.c.refused(&song, "This video is not available");
    r.c.streams
        .unavailable(&song, "This video is not available");
    r.sign_in("SAPISID=A").await;
    assert!(
        r.c.streams
            .known_unavailable(&song, Instant::now())
            .is_none()
    );
    r.seed_library();
    r.c.episode_file.restore(&mut r.c.player).unwrap();
    let catalog = r.c.ui.catalog.clone();
    let old = catalog.library_cache(&catalog.source()).unwrap();
    old.save("", LibraryList::Songs, &["a"]).unwrap();
    r.sign_in("SAPISID=B").await;
    old.save("", LibraryList::Songs, &["late"]).unwrap();
    let cache = catalog.library_cache(&catalog.source()).unwrap();
    assert_eq!(cache.load::<Vec<String>>("", LibraryList::Songs), None);
    r.check_library();
    r.c.session_expired();
    r.fake.refuse(&[(Call::Get, YT)]);
    assert_eq!(r.next_login(), None);
    r.sign_in("SAPISID=C").await;
    assert!(!r.c.session_file.persistent());
    r.fake.refuse(&[]);
    r.sign_in("SAPISID=C").await;
    r.restore_library(false).await;
    r.sign_out().await;
    assert!(!r.c.paths.cache.join("library").exists());
    r.check_positions(0);
}

#[tokio::test]
async fn sign_out_reports_podcast_data_it_could_not_clear() {
    let mut r = Rig::new("episodes-left").await;
    r.seed_library();
    r.c.episode_file.restore(&mut r.c.player).unwrap();
    // A directory in the way makes the signed-out write fail on any platform.
    let file = r.c.paths.config.join("episodes.json");
    std::fs::rename(&file, file.with_extension("held")).unwrap();
    std::fs::create_dir(&file).unwrap();
    r.sign_out().await;
    assert!(
        r.last(|e| matches!(e, UiEvent::FilesHeld(FileProblem::PodcastsLeft)).then_some(()))
            .is_some()
    );
}

#[tokio::test]
async fn sign_out_reports_playlist_folders_it_could_not_clear() {
    let mut r = Rig::new("folders-left").await;
    // A file in the way can't be removed as a directory on any platform.
    let dir = featherplay_store::folders::dir_path(&r.c.paths);
    std::fs::create_dir_all(&r.c.paths.config).unwrap();
    std::fs::write(&dir, "held").unwrap();
    r.act(AccountAction::SignOut { clear: true });
    r.login_checked().await;
    let left = r.last(|e| match e {
        UiEvent::FilesHeld(FileProblem::FoldersLeft(left)) => Some(left.clone()),
        _ => None,
    });
    assert_eq!(left, Some(dir));
}

#[tokio::test]
async fn login_without_readback_is_removed_at_sign_out() {
    let mut r = Rig::new("no-read").await;
    r.fake.refuse(&[(Call::Get, YT)]);
    r.sign_in("SAPISID=A").await;
    r.fake.refuse(&[]);
    assert!(r.fake.has(YT).is_some());
    r.sign_out().await;
    assert_eq!(r.fake.has(YT), None);
}

#[tokio::test]
async fn login_renewed_during_reconnect_stays_current() {
    let mut r = Rig::new("renew-late").await;
    r.sign_in("SAPISID=A").await;
    let renew = r.c.account.renewal_writer("SAPISID=A");
    r.seed_library();
    r.c.resumed = true;
    r.c.refreshed(Err(ApiError::Network("offline".into())));
    assert!(
        r.c.unreachable
            .as_mut()
            .unwrap()
            .begin(r.c.account.renewals())
    );
    let header = r.next_login().unwrap();
    let api = r.fake.check_session(&header).await;
    renew("SAPISID=A", "SAPISID=B");
    r.c.reconnected(Some((api, Some(account::Cookies(header)))));
    r.check_library();
    assert_eq!(r.next_login().as_deref(), Some("SAPISID=B"));
    assert!(r.c.api.is_none());
    let state = r.c.unreachable.as_mut().unwrap();
    assert!(state.due().unwrap() <= std::time::Instant::now());
    assert!(state.begin(r.c.account.renewals()));
    let header = r.next_login().unwrap();
    // The reconnect itself renewed B to C. The store writes it, then reports failure.
    let api = r.fake.check_session("SAPISID=C").await;
    r.fake.refuse(&[(Call::AfterSet, YT)]);
    r.c.reconnected(Some((api, Some(account::Cookies(header)))));
    assert!(crate::task::writes_done(Duration::from_secs(10)).await);
    r.fake.refuse(&[]);
    assert_eq!(
        r.c.api.as_ref().unwrap().cookie_header().as_deref(),
        Some("SAPISID=C")
    );
    renew("SAPISID=C", "SAPISID=stale");
    assert_eq!(r.next_login().as_deref(), Some("SAPISID=C"));
    r.restore_library(true).await;
    r.sign_out().await;
    assert_eq!(r.fake.has(YT), None);
}

#[tokio::test]
async fn login_check_loss_releases_the_old_answer_and_allows_another_try() {
    for lost in ["panic", "pending"] {
        let mut r = Rig::new("lost-check").await;
        r.sign_in("SAPISID=A").await;
        r.c.resumed = true;
        tokio::time::pause();
        r.begin_login(lost);
        r.c.message(Msg::Refreshed(Err(ApiError::AuthExpired)));
        assert!(r.c.api.is_some());
        tokio::task::yield_now().await;
        tokio::time::advance(Duration::from_secs(120)).await;
        r.settle().await;
        tokio::time::resume();
        assert!(r.c.api.is_none(), "{lost}");
        assert!(
            r.events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, UiEvent::AccountNotice(AccountEvent::SignInFailed(_))))
        );
        r.sign_in("SAPISID=B").await;
        assert_eq!(r.next_login().as_deref(), Some("SAPISID=B"));
    }
}

#[tokio::test]
async fn sign_out_survives_a_settings_failure() {
    let mut r = Rig::new("sign-out-settings").await;
    r.sign_in("SAPISID=mine").await;
    r.c.settings.identity = Some("0/123".into());
    let file = r.c.paths.config.join("settings.toml");
    std::fs::create_dir_all(&file).unwrap();
    r.fake.refuse(&[(Call::Delete, YT)]);
    r.sign_out().await;
    let reads = *r.fake.reads.lock().unwrap();
    assert_eq!(r.next_login(), None);
    std::fs::remove_dir(file).unwrap();
    assert_eq!(r.next_login(), None);
    assert_eq!(*r.fake.reads.lock().unwrap(), reads);
}

#[tokio::test]
async fn a_late_session_answer_waits_for_the_sign_in() {
    let old = "SAPISID=old";
    for answer in [
        Msg::Refreshed(Ok(None)),
        Msg::Refreshed(Err(ApiError::AuthExpired)),
        Msg::Refreshed(Err(ApiError::Network("offline".into()))),
        Msg::Reconnected(None),
        Msg::Reconnected(Some((
            YtMusic::resume(old, &Identity::default(), "1.20261101.01.00"),
            Some(Cookies(old.into())),
        ))),
        Msg::Reconnected(Some((Err(ApiError::AuthExpired), None))),
        Msg::Reconnected(Some((Err(ApiError::Network("offline".into())), None))),
    ] {
        let mut r = Rig::new("sign-in-reconnect").await;
        r.sign_in(old).await;
        r.c.resumed = true;
        if matches!(answer, Msg::Reconnected(_)) {
            r.c.refreshed(Err(ApiError::Network("offline".into())));
            assert!(
                r.c.unreachable
                    .as_mut()
                    .unwrap()
                    .begin(r.c.account.renewals())
            );
        }
        r.events.lock().unwrap().clear();
        r.fake.hold(Call::Set, YT);
        r.begin_login("SAPISID=new");
        let began = r.asked().await;
        r.c.message(answer);
        assert!(r.c.resumed || r.c.unreachable.is_some());
        drop(began);
        r.login_checked().await;
        assert!(r.c.api.is_some());
        assert_eq!(r.next_login().as_deref(), Some("SAPISID=new"));
        let events = r.events.lock().unwrap();
        assert!(events.iter().any(|e| matches!(e, UiEvent::AskIdentity)));
        assert!(!events.iter().any(|e| matches!(
            e,
            UiEvent::Account { signed_in: false } | UiEvent::Unreachable
        )));
    }
    let mut r = Rig::new("sign-in-failed").await;
    r.sign_in("SAPISID=old").await;
    r.c.resumed = true;
    r.begin_login("missing");
    r.c.message(Msg::Refreshed(Err(ApiError::AuthExpired)));
    assert!(r.c.api.is_some());
    r.login_checked().await;
    assert!(r.c.api.is_none());
}

#[tokio::test]
async fn an_old_retry_waiting_for_a_new_save_cannot_delete_it() {
    let mut r = Rig::new("sign-out-retry").await;
    r.fake.refuse(&[(Call::Delete, YT), (Call::Set, YT)]);
    assert_eq!(r.next_login(), None);
    r.sign_in("SAPISID=temp").await;
    r.sign_out().await;
    let id = r.retry().unwrap();
    r.sign_in("SAPISID=new").await;
    assert!(!r.c.session_file.persistent());
    assert_eq!(r.retry(), Some(id));
    r.fake.refuse(&[]);
    r.fake.hold(Call::Set, YT);
    r.begin_login("SAPISID=new");
    let began = r.asked().await;
    assert_eq!(r.next_login(), None);
    assert!(r.c.ui.catalog.signing_in());
    r.act(AccountAction::ForgetLogin(id));
    drop(began);
    r.login_checked().await;
    r.login_checked().await;
    assert!(r.c.session_file.persistent());
    assert_eq!(r.retry(), None);
    r.act(AccountAction::ForgetLogin(id));
    r.settle().await;
    assert_eq!(r.next_login().as_deref(), Some("SAPISID=new"));

    // A write can succeed even when neither call confirms it.
    r.fake.refuse(&[(Call::Delete, YT)]);
    r.sign_out().await;
    let id = r.retry().unwrap();
    r.fake.refuse(&[(Call::AfterSet, YT), (Call::Get, YT)]);
    r.sign_in("SAPISID=unconfirmed").await;
    assert_eq!(r.retry(), None);
    r.fake.refuse(&[]);
    r.act(AccountAction::ForgetLogin(id));
    r.settle().await;
    assert_eq!(r.fake.has(YT).as_deref(), Some("SAPISID=unconfirmed"));
    assert_eq!(r.next_login(), None);
}

#[tokio::test]
async fn signing_out_takes_the_stored_login_with_it() {
    let mut r = Rig::new("sign-out").await;
    r.sign_in("SAPISID=mine; SID=a").await;
    r.fake.put(SecretKey::ListenbrainzToken, Some("other"));
    r.c.settings.identity = Some("0/123".into());
    let cache = LibraryCache::new(&r.c.paths);
    cache.save("", LibraryList::Albums, &["Mine"]).unwrap();

    r.sign_out().await;
    assert_eq!(r.fake.has(YT), None);
    assert!(r.c.api.is_none());
    assert_eq!(Settings::load(&r.c.paths).identity, None);
    assert_eq!(cache.load::<Vec<String>>("", LibraryList::Albums), None);
    let account = r.last(|e| match e {
        UiEvent::Account { signed_in } => Some(*signed_in),
        _ => None,
    });
    assert_eq!(account, Some(false));
    assert!(matches!(r.c.ui.catalog.source(), Source::SignedOut(_)));
    // It is of another service.
    assert!(r.fake.has(SecretKey::ListenbrainzToken).is_some());
}

#[tokio::test]
async fn a_login_the_store_keeps_is_told_and_not_used_again() {
    let mut r = Rig::new("sign-out-refused").await;
    // A temporary sign-in doesn't replace the previous stored login.
    r.fake.put(YT, Some("SAPISID=mine; SID=a"));
    assert!(r.next_login().is_some());
    r.fake.refuse(&[(Call::Set, YT)]);
    r.sign_in("SAPISID=temp").await;
    r.fake.refuse(&[(Call::Delete, YT), (Call::Get, YT)]);
    r.sign_out().await;
    assert!(r.retry().is_some());
    r.fake.refuse(&[(Call::Delete, YT)]);
    assert!(r.fake.has(YT).is_some());
    assert_eq!(r.next_login(), None);
    r.retry_login().await;
    assert!(r.retry().is_some());
    r.fake.refuse(&[]);
    r.retry_login().await;
    assert_eq!((r.retry(), r.fake.has(YT)), (None, None));

    // Even successful deletion leaves this profile signed out.
    r.fake.put(YT, Some("SAPISID=new"));
    assert_eq!(r.next_login(), None);
}

#[tokio::test]
async fn renewals_are_saved_only_over_this_sessions_own_header() {
    let mut r = Rig::new("sign-out-renewals").await;
    r.sign_in("SAPISID=A").await;
    let renew = r.c.account.renewal_writer("SAPISID=A");
    renew("SAPISID=A", "SAPISID=B");
    assert_eq!(r.fake.has(YT).as_deref(), Some("SAPISID=B"));
    r.fake.refuse(&[(Call::Set, YT)]);
    renew("SAPISID=B", "SAPISID=C");
    r.fake.refuse(&[]);
    renew("SAPISID=C", "SAPISID=D");
    assert_eq!(r.fake.has(YT).as_deref(), Some("SAPISID=D"));
    r.fake.put(YT, None);
    renew("SAPISID=D", "SAPISID=E");
    assert_eq!(r.fake.has(YT), None);
    r.fake.put(YT, Some("SAPISID=N"));
    renew("SAPISID=E", "SAPISID=F");
    assert_eq!(r.fake.has(YT).as_deref(), Some("SAPISID=N"));

    // Even an error may have stored the new signing cookie. No late renewal can revive it.
    r.fake.put(YT, Some("SAPISID=D"));
    r.fake.refuse(&[(Call::AfterSet, YT), (Call::Delete, YT)]);
    renew("SAPISID=F", "SAPISID=G");
    assert_eq!(r.fake.has(YT).as_deref(), Some("SAPISID=G"));
    r.sign_out().await;
    r.fake.refuse(&[]);
    renew("SAPISID=G", "SAPISID=H");
    assert_eq!(r.fake.has(YT).as_deref(), Some("SAPISID=G"));
    assert_eq!(r.next_login(), None);
}

#[tokio::test]
async fn a_failed_marker_warns_even_when_the_store_deletes_the_login() {
    let mut r = Rig::new("sign-out-warning").await;
    r.sign_in("SAPISID=mine").await;
    std::fs::create_dir_all(r.c.paths.config.join("signed-out")).unwrap();
    r.sign_out().await;
    assert_eq!(r.fake.has(YT), None);
    assert_eq!(r.removal(), Some((None, false)));
}

#[tokio::test]
async fn sign_out_and_retry_remove_the_shared_login() {
    let mut r = Rig::new("sign-out-replaced").await;
    for retry in [false, true] {
        r.sign_in("SAPISID=old").await;
        if retry {
            r.fake.refuse(&[(Call::Delete, YT)]);
            r.sign_out().await;
            r.fake.refuse(&[]);
        }
        r.fake.put(YT, Some("SAPISID=other"));
        if retry {
            r.retry_login().await;
        } else {
            r.sign_out().await;
        }
        assert_eq!(r.fake.has(YT), None);
    }
}

#[tokio::test]
async fn a_signed_out_start_removes_the_browser_profile_without_a_store_or_a_warning() {
    let mut r = Rig::new("sign-out-browser").await;
    r.fake.put(YT, Some("SAPISID=old"));
    r.fake.refuse(&[(Call::Open, YT)]);
    assert_eq!(r.next_login(), None);
    r.sign_in("SAPISID=temp").await;
    let profile = r.c.paths.cache.join("webview2");
    for startup in [false, true] {
        std::fs::create_dir_all(&profile).unwrap();
        if startup {
            // A store that starts later may have an old login.
            r.fake.refuse(&[]);
            assert_eq!(r.next_login(), None);
            assert!(r.fake.has(YT).is_some());
        } else {
            r.sign_out().await;
        }
        for _ in 0..500 {
            if !profile.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(!profile.exists(), "the sign-in window's profile is left");
        assert!(r.retry().is_none());
    }
}

#[tokio::test]
async fn a_write_that_reports_failure_can_still_leave_a_login() {
    let mut r = Rig::new("sign-out-partial").await;
    let why = || crate::diagnostics::report(true, &Settings::default()).sign_in_save;
    r.fake.refuse(&[(Call::AfterSet, YT)]);
    r.sign_in("SAPISID=new").await;
    assert!(!r.c.session_file.persistent());
    assert_eq!(why().as_deref(), Some("refused"));
    assert_eq!(r.fake.has(YT).as_deref(), Some("SAPISID=new"));
    assert_eq!(r.next_login(), None);
    r.sign_out().await;
    assert_eq!(r.next_login(), None);
    assert_eq!(r.fake.has(YT), None);

    // Copy diagnostics clears the refusal once a sign-in succeeds.
    r.fake.refuse(&[]);
    r.sign_in("SAPISID=kept").await;
    assert!(r.c.session_file.persistent());
    assert_eq!(r.fake.has(YT).as_deref(), Some("SAPISID=kept"));
    assert_eq!(why(), None);
}

#[tokio::test]
async fn a_sign_in_needs_a_marker_and_a_confirmed_save() {
    let mut r = Rig::new("login-confirm").await;
    let size = featherplay_platform::credentials::MAX_SECRET_BYTES;
    let head = format!("SAPISID=first; padding={}", "x".repeat(size));
    let head = &head[..size];
    r.fake.hold(Call::AfterSet, YT);
    r.begin_login(&format!("{head}; SID=new"));
    let began = r.asked().await;
    r.fake.put(YT, Some(&format!("{head}; SID=old")));
    assert_eq!(r.next_login(), None);
    drop(began);
    r.login_checked().await;
    assert!(r.c.api.is_some() && !r.c.session_file.persistent());
    assert_eq!(r.next_login(), None);

    r.fake.refuse(&[(Call::Get, YT)]);
    r.sign_in("SAPISID=unconfirmed").await;
    r.fake.refuse(&[]);
    assert_eq!(r.next_login(), None);
    assert!(!r.c.session_file.persistent());
    let marker = r.c.paths.config.join("signed-out");
    std::fs::remove_file(&marker).unwrap();
    std::fs::create_dir(&marker).unwrap();
    r.sign_in("SAPISID=temporary").await;
    assert_eq!(r.fake.has(YT).as_deref(), Some("SAPISID=unconfirmed"));
    assert!(!r.c.session_file.persistent());
}

#[tokio::test]
async fn signing_out_while_the_replacement_is_being_written_removes_it() {
    let mut r = Rig::new("sign-out-writing").await;
    r.sign_in("SAPISID=old").await;
    r.fake.hold(Call::Set, YT);
    r.begin_login("SAPISID=new");
    let began = r.asked().await;
    assert_eq!(r.next_login(), None);
    r.act(AccountAction::SignOut { clear: false });
    drop(began);
    r.login_checked().await;
    r.login_checked().await;
    assert!(r.c.api.is_none());
    assert_eq!(r.next_login(), None);
    assert_eq!(r.fake.has(YT), None);
}

/// Disconnect while a new token is checked, or while it's being stored.
#[tokio::test]
async fn a_listenbrainz_token_checked_late_stays_disconnected() {
    for storing in [false, true] {
        let mut r = Rig::new("late-brainz").await;
        r.fake.put(SecretKey::ListenbrainzToken, Some("old"));
        r.act(AccountAction::LastfmStatus);
        r.settle().await;
        assert_eq!(r.brainz(), Some(ListenBrainzStatus::SignedIn));

        r.act(token("new"));
        let answer = r.checked().await;
        // The page is opened again meanwhile.
        r.act(AccountAction::LastfmStatus);
        r.settle().await;
        assert_eq!(r.brainz(), Some(ListenBrainzStatus::Checking));

        if storing {
            r.fake.hold(Call::Set, SecretKey::ListenbrainzToken);
            answer.send(Ok("ada".into())).unwrap();
            let began = r.asked().await;
            r.act(AccountAction::ListenbrainzRemove);
            r.settle().await;
            drop(began);
        } else {
            r.act(AccountAction::ListenbrainzRemove);
            r.settle().await;
            let _ = answer.send(Ok("ada".into()));
        }
        r.settle().await;
        assert_eq!(
            r.fake.has(SecretKey::ListenbrainzToken),
            None,
            "storing: {storing}"
        );
        assert!(!r.c.settings.listenbrainz_enabled, "storing: {storing}");
        assert_eq!(r.brainz(), Some(ListenBrainzStatus::SignedOut));
    }
}

/// Disconnect while the page's look at the store is on its way, then a wrong token.
#[tokio::test]
async fn an_old_look_at_the_store_brings_nothing_back() {
    let mut r = Rig::new("late-look").await;
    r.fake.put(SecretKey::ListenbrainzToken, Some("old"));
    r.fake.hold(Call::Get, SecretKey::ListenbrainzToken);
    r.act(AccountAction::LastfmStatus);
    let began = r.asked().await;
    r.act(AccountAction::ListenbrainzRemove);
    r.settle().await;
    r.act(token("wrong"));
    let answer = r.checked().await;
    answer.send(Err(ListenBrainzError::InvalidToken)).unwrap();
    drop(began);
    r.settle().await;
    assert_eq!(r.brainz(), Some(ListenBrainzStatus::SignedOut));
    assert_eq!(r.fake.has(SecretKey::ListenbrainzToken), None);
}

/// A token was being stored when a wrong one took its place: it's the one connected.
#[tokio::test]
async fn a_wrong_token_leaves_the_one_stored_before_it() {
    let mut r = Rig::new("late-wrong").await;
    r.act(token("right"));
    let answer = r.checked().await;
    r.fake.hold(Call::Set, SecretKey::ListenbrainzToken);
    answer.send(Ok("ada".into())).unwrap();
    let began = r.asked().await;
    r.act(token("wrong"));
    drop(began);
    let answer = r.checked().await;
    r.settle().await;
    assert_eq!(r.brainz(), Some(ListenBrainzStatus::Checking));
    answer.send(Err(ListenBrainzError::InvalidToken)).unwrap();
    r.settle().await;
    assert_eq!(r.brainz(), Some(ListenBrainzStatus::SignedIn));
    assert!(r.c.settings.listenbrainz_enabled);
    let stored = r.fake.has(SecretKey::ListenbrainzToken);
    assert_eq!(stored.as_deref(), Some("right"));
}

/// The store is slow, and the app closes right after Disconnect.
#[tokio::test]
async fn closing_waits_for_what_was_taken_away() {
    let mut r = Rig::new("late-quit").await;
    r.fake.put(SecretKey::ListenbrainzToken, Some("old"));
    r.fake.hold(Call::Get, SecretKey::ListenbrainzToken);
    r.act(AccountAction::LastfmStatus);
    let began = r.asked().await;
    r.act(AccountAction::ListenbrainzRemove);
    r.close(began).await;
    assert_eq!(r.fake.has(SecretKey::ListenbrainzToken), None);
}

/// Neither the page nor a refusal of the key counts after Cancel.
#[tokio::test]
async fn a_cancelled_lastfm_connection_opens_no_browser() {
    let suspended = LastFmError::Api {
        code: 26,
        message: "Suspended API key".into(),
    };
    for late in [Ok(("page".into(), "token".into())), Err(suspended)] {
        let mut r = Rig::new("late-lastfm-token").await;
        r.fake.put(SecretKey::LastfmApiKey, Some("key"));
        r.fake.put(SecretKey::LastfmApiSecret, Some("secret"));
        r.act(AccountAction::LastfmConnect);
        let Asked::Token(answer) = r.asked().await else {
            panic!("a request token")
        };
        r.act(AccountAction::LastfmCancel);
        let _ = answer.send(late);
        r.settle().await;
        assert_eq!(*r.fake.opened.lock().unwrap(), 0);
        assert_eq!(r.lastfm(), Some(LastfmStatus::SignedOut));
        assert!(r.c.scrobblers.refused().keys().is_empty());
    }
}

/// A key without its secret is of no use, and an old session that stays is no failure of
/// the keys.
#[tokio::test]
async fn an_api_key_is_saved_whole_or_not_at_all() {
    use SecretKey::{LastfmApiKey, LastfmApiSecret, LastfmSession};
    let keys = |n: &str| {
        AccountAction::LastfmKeys(Some(ApiKeys {
            key: format!("key {n}"),
            secret: format!("secret {n}"),
        }))
    };
    let mut r = Rig::new("late-keys").await;
    for old in [None, Some("1")] {
        let old = old.map(|n| (format!("key {n}"), format!("secret {n}")));
        r.fake.put(LastfmApiKey, old.as_ref().map(|o| &*o.0));
        r.fake.put(LastfmApiSecret, old.as_ref().map(|o| &*o.1));
        r.fake.refuse(&[(Call::Set, LastfmApiSecret)]);
        r.act(keys("2"));
        r.settle().await;
        let left = r.fake.has(LastfmApiKey).zip(r.fake.has(LastfmApiSecret));
        assert_eq!(left, old);
        assert_eq!(r.fake.has(LastfmApiKey).is_some(), old.is_some());
    }

    r.fake.put(LastfmSession, Some("old"));
    r.fake.refuse(&[(Call::Delete, LastfmSession)]);
    r.events.lock().unwrap().clear();
    r.act(keys("3"));
    r.settle().await;
    assert_eq!(r.fake.has(LastfmApiSecret).as_deref(), Some("secret 3"));
    let custom = r.last(|e| match e {
        UiEvent::AccountNotice(AccountEvent::LastfmKeys { custom }) => Some(*custom),
        _ => None,
    });
    assert_eq!(custom, Some(true), "the page hears that they are in use");
}

/// Connecting an account keeps its name beside its session or token, and drops what waits for
/// anyone else, also while scrobbling is off. What an older version left without a name goes
/// too, unless it's a login's that ended by itself or whose key was changed.
#[tokio::test]
async fn whoever_connects_sends_no_one_elses_scrobbles() {
    use SecretKey::{LastfmApiKey, LastfmApiSecret, LastfmSession};
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Before {
        Nobody,
        Ended,
        /// Whose it was is known: someone else.
        EndedOf(&'static str),
        Disconnected,
        /// Last.fm only.
        KeyChanged,
        /// The store doesn't take whose it was.
        KeyChangedUnnoted,
        Cancelled,
        /// While someone else's session was being stored.
        CancelledLate,
    }
    use Before::*;
    let brainz = [Nobody, Ended, EndedOf("bob"), Disconnected];
    let lastfm = [KeyChanged, KeyChangedUnnoted, Cancelled, CancelledLate];
    let lastfm = brainz.into_iter().chain(lastfm);
    let cases = lastfm.map(|b| (Service::Lastfm, b));
    for (service, before) in cases.chain(brainz.map(|b| (Service::ListenBrainz, b))) {
        let what = format!("{service:?}, {before:?}");
        let mut r = Rig::new("late-scrobbles").await;
        let of_lastfm = service == Service::Lastfm;
        let file = if of_lastfm {
            "scrobble-queue.json"
        } else {
            "listenbrainz-queue.json"
        };
        let path = r.c.paths.config.join(file);
        std::fs::create_dir_all(&r.c.paths.config).unwrap();
        let old = r#"[{"artist":"A","track":"T","album":null,"timestamp":1,"duration_s":null}]"#;
        std::fs::write(&path, old).unwrap();
        r.fake.put(LastfmApiKey, Some("key"));
        r.fake.put(LastfmApiSecret, Some("secret"));
        let (secret, owner) = service.secrets();
        if before != Nobody {
            r.fake.put(secret, Some("old"));
        }
        match before {
            Nobody | Ended => {}
            EndedOf(user) => {
                let user = Some(user.to_string());
                let kept = Owner { user, since: None }.kept(Some("old"));
                r.fake.put(owner, Some(&kept));
            }
            Disconnected if of_lastfm => r.act(AccountAction::LastfmSignOut),
            Disconnected => r.act(AccountAction::ListenbrainzRemove),
            KeyChanged | KeyChangedUnnoted => {
                if before == KeyChangedUnnoted {
                    r.fake.refuse(&[(Call::Set, owner)]);
                }
                r.act(AccountAction::LastfmKeys(Some(ApiKeys {
                    key: "new key".into(),
                    secret: "new secret".into(),
                })));
                r.settle().await;
                r.fake.refuse(&[]);
            }
            Cancelled => {
                let _never = r.approve_lastfm().await;
                r.act(AccountAction::LastfmCancel);
            }
            CancelledLate => {
                let answer = r.approve_lastfm().await;
                r.fake.hold(Call::Set, LastfmSession);
                let session = ("another".into(), Some("bob".into()));
                answer.send(Ok(session)).unwrap();
                let began = r.asked().await;
                r.act(AccountAction::LastfmCancel);
                drop(began);
            }
        }
        r.settle().await;
        if matches!(before, KeyChanged | Cancelled | CancelledLate) {
            assert_eq!(r.fake.has(LastfmSession), None, "{what}");
        }

        if of_lastfm {
            let answer = r.approve_lastfm().await;
            let session = ("session".into(), Some("ada".into()));
            answer.send(Ok(session)).unwrap();
        } else {
            r.act(token("session"));
            r.checked().await.send(Ok("ada".into())).unwrap();
        }
        r.settle().await;
        let kept = Owner::of(Some("session"), r.fake.has(owner).as_deref()).unwrap();
        assert_eq!(kept.user.as_deref(), Some("ada"), "{what}");
        let left = std::fs::read_to_string(&path).unwrap();
        let stays = !matches!(before, Nobody | EndedOf(_) | Disconnected);
        assert_eq!(left.contains(r#""account":"ada""#), stays, "{what}: {left}");
        assert_eq!(left == "[]", !stays, "{what}: {left}");
        assert_eq!(kept.since.is_none(), stays, "{what}");
    }
}

fn disconnect(service: Service) -> AccountAction {
    match service {
        Service::Lastfm => AccountAction::LastfmSignOut,
        Service::ListenBrainz => AccountAction::ListenbrainzRemove,
    }
}

/// One play waits in the service's queue, without a name.
fn waiting_play(r: &Rig, service: Service) -> std::path::PathBuf {
    let file = match service {
        Service::Lastfm => "scrobble-queue.json",
        Service::ListenBrainz => "listenbrainz-queue.json",
    };
    let path = r.c.paths.config.join(file);
    std::fs::create_dir_all(&r.c.paths.config).unwrap();
    let play = r#"[{"artist":"A","track":"T","album":null,"timestamp":100,"duration_s":null}]"#;
    std::fs::write(&path, play).unwrap();
    path
}

async fn replace_login(r: &mut Rig, service: Service) {
    if service == Service::Lastfm {
        r.fake.put(SecretKey::LastfmApiKey, Some("key"));
        r.fake.put(SecretKey::LastfmApiSecret, Some("secret"));
        r.approve_lastfm()
            .await
            .send(Ok(("new".into(), Some("bob".into()))))
            .unwrap();
    } else {
        r.act(token("new"));
        r.checked().await.send(Ok("bob".into())).unwrap();
    }
    r.settle().await;
}

#[tokio::test]
async fn reconnect_after_a_partial_disconnect_starts_with_a_fresh_owner() {
    for service in [Service::ListenBrainz, Service::Lastfm] {
        let mut r = Rig::new("partial-disconnect").await;
        let (secret, owner) = service.secrets();
        let old = Owner {
            user: Some("bob".into()),
            since: Some(50),
        };
        r.fake.put(secret, Some("old"));
        r.fake.put(owner, Some(&old.kept(Some("old"))));
        let path = waiting_play(&r, service);
        r.fake.refuse(&[(Call::Delete, owner)]);
        r.act(disconnect(service));
        r.settle().await;
        assert_eq!(r.fake.has(secret), None);
        assert!(r.fake.has(owner).is_some());
        r.fake.refuse(&[]);
        r.act(AccountAction::LastfmStatus);
        r.settle().await;
        assert_eq!(r.brainz(), Some(ListenBrainzStatus::SignedOut));
        assert_eq!(r.lastfm(), Some(LastfmStatus::SignedOut));

        // Settings offers Add token or Connect, even for the same person.
        replace_login(&mut r, service).await;
        assert_eq!(r.fake.has(secret).as_deref(), Some("new"), "{service:?}");
        let next = Owner::of(Some("new"), r.fake.has(owner).as_deref()).unwrap();
        assert_eq!(next.user, old.user);
        assert!(next.since.unwrap() > 50);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[]");
    }
}

/// The store keeps the session or token: the page has to offer Disconnect again.
#[tokio::test]
async fn a_disconnect_the_store_refuses_can_be_tried_again() {
    for service in [Service::ListenBrainz, Service::Lastfm] {
        let connected = |r: &Rig| match service {
            Service::ListenBrainz => r.brainz() == Some(ListenBrainzStatus::SignedIn),
            Service::Lastfm => r.lastfm() == Some(LastfmStatus::SignedIn),
        };
        let mut r = Rig::new("refused-disconnect").await;
        let (secret, owner) = service.secrets();
        r.fake.put(secret, Some("old"));
        r.fake.refuse(&[(Call::Delete, secret)]);
        r.act(disconnect(service));
        assert!(!connected(&r));
        r.settle().await;
        assert!(connected(&r), "{service:?}");
        r.fake.refuse(&[]);
        r.act(disconnect(service));
        r.settle().await;
        assert!(!connected(&r), "{service:?}");
        assert_eq!((r.fake.has(secret), r.fake.has(owner)), (None, None));

        // What was asked for since has the word.
        r.fake.put(secret, Some("old"));
        r.fake.refuse(&[(Call::Delete, secret)]);
        r.act(disconnect(service));
        r.fake.put(SecretKey::LastfmApiKey, Some("key"));
        r.fake.put(SecretKey::LastfmApiSecret, Some("secret"));
        r.act(match service {
            Service::ListenBrainz => token("new"),
            Service::Lastfm => AccountAction::LastfmConnect,
        });
        r.settle().await;
        assert!(!connected(&r), "{service:?}");
    }
}

/// A cancelled session that can't be deleted must not become a login without an owner,
/// which the plays that wait would go to.
#[tokio::test]
async fn a_cancelled_session_that_stays_keeps_its_owner() {
    let (secret, owner) = Service::Lastfm.secrets();
    let mut r = Rig::new("cancelled-stays").await;
    r.fake.put(SecretKey::LastfmApiKey, Some("key"));
    r.fake.put(SecretKey::LastfmApiSecret, Some("secret"));
    let path = waiting_play(&r, Service::Lastfm);
    let answer = r.approve_lastfm().await;
    r.fake.hold(Call::Set, secret);
    answer
        .send(Ok(("another".into(), Some("ada".into()))))
        .unwrap();
    let began = r.asked().await;
    r.fake.refuse(&[(Call::Delete, secret)]);
    r.act(AccountAction::LastfmCancel);
    drop(began);
    r.settle().await;
    assert_eq!(r.fake.has(secret).as_deref(), Some("another"));
    let kept = Owner::of(Some("another"), r.fake.has(owner).as_deref()).unwrap();
    assert_eq!(kept.user.as_deref(), Some("ada"));
    r.fake.refuse(&[]);
    replace_login(&mut r, Service::Lastfm).await;
    assert_eq!(r.fake.has(secret).as_deref(), Some("new"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[]");
}

/// Its key changed, but the old session couldn't be deleted. The page offers Connect, and
/// only what has a name can still go to that account.
#[tokio::test]
async fn a_session_left_by_a_key_change_can_be_replaced() {
    let (secret, owner) = Service::Lastfm.secrets();
    let mut r = Rig::new("key-change-stays").await;
    r.fake.put(secret, Some("old"));
    let old = Owner {
        user: Some("bob".into()),
        since: None,
    };
    r.fake.put(owner, Some(&old.kept(Some("old"))));
    let path = waiting_play(&r, Service::Lastfm);
    let nameless = std::fs::read_to_string(&path).unwrap();
    let play = nameless.trim_matches(['[', ']']);
    let of = |name: &str| play.replace('}', &format!(r#","account":"{name}"}}"#));
    let all = format!("[{play},{},{}]", of("bob"), of("ada"));
    std::fs::write(&path, all).unwrap();
    r.fake.refuse(&[(Call::Delete, secret)]);
    r.act(AccountAction::LastfmKeys(Some(ApiKeys {
        key: "key".into(),
        secret: "secret".into(),
    })));
    r.settle().await;
    assert_eq!(r.lastfm(), Some(LastfmStatus::SignedOut));
    r.fake.refuse(&[]);
    replace_login(&mut r, Service::Lastfm).await;
    assert_eq!(r.fake.has(secret).as_deref(), Some("new"));
    let left = std::fs::read_to_string(&path).unwrap();
    assert_eq!(left.matches("timestamp").count(), 1, "{left}");
    assert!(left.contains(r#""account":"bob""#), "{left}");
}

#[tokio::test]
async fn unreadable_login_stops_replacement_until_retry() {
    for service in [Service::Lastfm, Service::ListenBrainz] {
        let (secret, owner) = service.secrets();
        for unavailable in [owner, secret] {
            let mut r = Rig::new("unreadable-login").await;
            let kept = Owner {
                user: Some("ada".into()),
                since: Some(50),
            }
            .kept(Some("old"));
            r.fake.put(secret, Some("old"));
            r.fake.put(owner, Some(&kept));
            let file = if service == Service::Lastfm {
                "scrobble-queue.json"
            } else {
                "listenbrainz-queue.json"
            };
            let path = r.c.paths.config.join(file);
            std::fs::create_dir_all(&r.c.paths.config).unwrap();
            let old =
                r#"[{"artist":"A","track":"T","album":null,"timestamp":100,"duration_s":null}]"#;
            std::fs::write(&path, old).unwrap();
            r.fake.refuse(&[(Call::Get, unavailable)]);
            replace_login(&mut r, service).await;
            assert_eq!(r.fake.has(secret).as_deref(), Some("old"));
            assert_eq!(r.fake.has(owner).as_ref(), Some(&kept));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), old);
            assert!(r.events.lock().unwrap().iter().any(|e| matches!(e,
                UiEvent::AccountNotice(AccountEvent::Lastfm(_, Some(why)) | AccountEvent::ListenBrainz(_, Some(why))) if why.contains("refused")
            )));
            r.fake.refuse(&[]);
            replace_login(&mut r, service).await;
            assert_eq!(r.fake.has(secret).as_deref(), Some("new"));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "[]");
        }
    }
}

#[tokio::test]
async fn failed_replacement_restores_the_exact_login_snapshot() {
    for service in [Service::Lastfm, Service::ListenBrainz] {
        let (secret, owner) = service.secrets();
        // A non-canonical timestamp makes re-serializing the owner observable.
        let record = format!("{}@0050 ada", crate::scrobbler::fingerprint("old"));
        for (old, failure) in [
            (Some(record.as_str()), Call::Set),
            (None, Call::Set),
            (Some(record.as_str()), Call::AfterSet),
        ] {
            let mut r = Rig::new("rollback-login").await;
            r.fake.put(secret, Some("old"));
            r.fake.put(owner, old);
            *r.fake.read_once.lock().unwrap() = Some((owner, false));
            r.fake.refuse(&[(failure, secret)]);
            replace_login(&mut r, service).await;
            assert_eq!(r.fake.has(secret).as_deref(), Some("old"));
            assert_eq!(r.fake.has(owner).as_deref(), old);
        }
    }
}

#[tokio::test]
async fn an_interrupted_replacement_is_never_an_unlabelled_login() {
    let service = Service::ListenBrainz;
    let (secret, owner) = service.secrets();
    let mut r = Rig::new("incomplete-rollback").await;
    r.fake.put(secret, Some("old"));
    r.fake.hold(Call::Set, secret);
    r.act(token("new"));
    r.checked().await.send(Ok("bob".into())).unwrap();
    let blocked = r.asked().await;
    r.fake.refuse(&[(Call::Set, secret), (Call::Delete, owner)]);
    drop(blocked);
    r.settle().await;
    let kept = r.fake.has(owner);
    assert!(kept.is_some());
    assert_eq!(r.fake.has(secret).as_deref(), Some("old"));
    assert!(crate::scrobbler::connection_owner("old", r.fake.read(owner)).is_none());

    // Failing to remove the token must not strip its owner either.
    r.fake.refuse(&[(Call::Delete, secret)]);
    r.act(AccountAction::ListenbrainzRemove);
    r.settle().await;
    assert_eq!(r.fake.has(owner), kept);
    r.fake.refuse(&[]);
    r.act(AccountAction::ListenbrainzRemove);
    r.settle().await;
    replace_login(&mut r, service).await;
    assert_eq!(r.fake.has(secret).as_deref(), Some("new"));

    // Conversely, if a new token sticks in an empty slot, never make
    // it look like a legacy login by simply deleting the new owner.
    let mut r = Rig::new("incomplete-rollback-empty").await;
    r.fake
        .refuse(&[(Call::AfterSet, secret), (Call::Delete, secret)]);
    replace_login(&mut r, service).await;
    assert_eq!(r.fake.has(secret).as_deref(), Some("new"));
    assert!(crate::scrobbler::connection_owner("new", r.fake.read(owner)).is_none());

    // The page says signed out, so all it offers is another token. That one works, and
    // gets nothing that waited for a login nobody can name.
    let path = waiting_play(&r, service);
    r.fake.refuse(&[]);
    replace_login(&mut r, service).await;
    let next = crate::scrobbler::connection_owner("new", r.fake.read(owner)).unwrap();
    assert_eq!(next.user.as_deref(), Some("bob"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[]");
}

/// A room's song waits for the catalogue's word on it, and another account connects.
#[tokio::test]
async fn a_rooms_late_scrobble_goes_to_no_one_else() {
    use featherplay_core::model::VideoType;
    let mut r = Rig::new("late-room-scrobble").await;
    // Nobody listens there: what is sent comes back to the queue.
    let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", gone.local_addr().unwrap());
    drop(gone);
    r.c.scrobblers.set_options(&Settings::default());
    r.c.set_test_lastfm(&url);
    let heard = |r: &mut Rig, id: &str| {
        let room = Track {
            video_type: VideoType::Room,
            ..tests::track(id)
        };
        let now = std::time::SystemTime::now();
        r.c.effect(Effect::Scrobble(room, now));
    };
    // Each is answered before anything else waits: the controller would look that up itself.
    let answered = |r: &mut Rig, id: &str| {
        let song = Track {
            artists: vec![featherplay_core::model::ArtistRef {
                id: None,
                name: "Artist".into(),
            }],
            ..tests::track(id)
        };
        r.c.together_filled(song.id.clone(), Ok(Some(song)));
    };
    heard(&mut r, "theirs");
    let bob = Owner::next(None, Some("bob".into()));
    r.c.scrobblers.signed_in(Service::Lastfm, &r.c.paths, &bob);
    answered(&mut r, "theirs");
    heard(&mut r, "own");
    answered(&mut r, "own");
    let path = r.c.paths.config.join("scrobble-queue.json");
    let queue = || std::fs::read_to_string(&path).unwrap_or_default();
    for _ in 0..50 {
        r.settle().await;
        if queue().contains(r#""account":"bob""#) {
            break;
        }
    }
    let queue: serde_json::Value = serde_json::from_str(&queue()).unwrap();
    let ids: Vec<_> = queue.as_array().unwrap().iter().collect();
    assert_eq!(ids.len(), 1, "{queue}");
    assert_eq!(ids[0]["video_id"], tests::track("own").id.0);
}

/// The key the approval was for is removed, or Last.fm is disconnected or cancelled, while
/// the session is asked for or being stored.
#[tokio::test]
async fn a_late_lastfm_session_stays_out() {
    let removed = || AccountAction::LastfmKeys(None);
    let cases: [(bool, fn() -> AccountAction); 4] = [
        (false, removed),
        (true, removed),
        (true, || AccountAction::LastfmSignOut),
        (true, || AccountAction::LastfmCancel),
    ];
    for (storing, take_away) in cases {
        let mut r = Rig::new("late-lastfm-session").await;
        r.fake.put(SecretKey::LastfmApiKey, Some("key"));
        r.fake.put(SecretKey::LastfmApiSecret, Some("secret"));
        r.act(AccountAction::LastfmConnect);
        let Asked::Token(answer) = r.asked().await else {
            panic!("a request token")
        };
        answer.send(Ok(("page".into(), "token".into()))).unwrap();
        r.settle().await;
        assert_eq!(r.lastfm(), Some(LastfmStatus::Waiting));
        r.act(AccountAction::LastfmApproved);
        let Asked::Session(answer) = r.asked().await else {
            panic!("the session")
        };
        // The page is opened again meanwhile: the approval isn't offered twice, and there's
        // no connecting anew.
        r.act(AccountAction::LastfmStatus);
        r.act(AccountAction::LastfmConnect);
        r.settle().await;
        assert_eq!(r.lastfm(), Some(LastfmStatus::Finishing));

        if storing {
            r.fake.hold(Call::Set, SecretKey::LastfmSession);
            answer.send(Ok(("session".into(), None))).unwrap();
            let began = r.asked().await;
            r.act(take_away());
            r.settle().await;
            drop(began);
        } else {
            r.act(take_away());
            r.settle().await;
            let _ = answer.send(Ok(("session".into(), None)));
        }
        r.settle().await;
        let when = format!("storing: {storing}, {:?}", take_away());
        assert_eq!(r.fake.has(SecretKey::LastfmSession), None, "{when}");
        assert!(!r.c.settings.lastfm_enabled, "{when}");
        assert_eq!(r.lastfm(), Some(LastfmStatus::SignedOut), "{when}");
    }
}

const OLD: &str = "the-old-token-of-the-local-api";

/// Regenerate while the first read of the token waits for the store.
#[tokio::test]
async fn a_late_read_brings_back_no_old_api_token() {
    let mut r = Rig::new("late-api-read").await;
    r.fake.put(SecretKey::LocalApiToken, Some(OLD));
    r.fake.hold(Call::Get, SecretKey::LocalApiToken);
    // Its switch is off, so the token is read and no port is opened.
    r.c.start_local_api();
    let began = r.asked().await;
    r.act(AccountAction::LocalApiRegenerate);
    let new = r.api_token();
    r.settle().await;
    drop(began);
    r.settle().await;
    assert_ne!(new, OLD);
    assert_eq!(r.api_token(), new);
    assert_eq!(r.fake.has(SecretKey::LocalApiToken), Some(new));
}

/// Two rotations, the first one's write the slower; then some the store refuses.
#[tokio::test]
async fn a_replaced_api_token_is_gone_from_the_store() {
    let mut r = Rig::new("late-api-write").await;
    r.fake.put(SecretKey::LocalApiToken, Some(OLD));
    r.fake.hold(Call::Set, SecretKey::LocalApiToken);
    r.act(AccountAction::LocalApiRegenerate);
    let began = r.asked().await;
    r.act(AccountAction::LocalApiRegenerate);
    r.settle().await;
    drop(began);
    r.settle().await;
    let newest = r.api_token();
    assert_eq!(r.fake.has(SecretKey::LocalApiToken), Some(newest.clone()));

    // Then the store refuses one, and takes the old token out or not; then there's none.
    use SecretKey::LocalApiToken;
    let (set, delete) = ((Call::Set, LocalApiToken), (Call::Delete, LocalApiToken));
    for (old, refused, left) in [
        (Some(OLD), &[set][..], None),
        (Some(OLD), &[set, delete], Some(OLD)),
        (None, &[set, delete], None),
    ] {
        r.fake.put(LocalApiToken, old);
        r.fake.refuse(refused);
        r.act(AccountAction::LocalApiRegenerate);
        r.settle().await;
        assert_ne!(r.api_token(), newest);
        assert_eq!(r.fake.has(LocalApiToken).as_deref(), left);
        let told = r.last(|e| match e {
            UiEvent::ToastError(text) => Some(*text),
            _ => None,
        });
        let returns = told.expect("a warning").contains("the old one works again");
        assert_eq!(returns, left.is_some(), "{told:?}");
    }
}

#[tokio::test]
async fn closing_waits_for_the_new_api_token() {
    let mut r = Rig::new("late-api-quit").await;
    r.fake.put(SecretKey::LocalApiToken, Some(OLD));
    r.fake.hold(Call::Get, SecretKey::LocalApiToken);
    r.c.start_local_api();
    let began = r.asked().await;
    r.act(AccountAction::LocalApiRegenerate);
    r.close(began).await;
    assert_eq!(r.fake.has(SecretKey::LocalApiToken), Some(r.api_token()));
}

/// If storing whose login it is fails, the session or token is never written alone, so
/// nameless scrobbles cannot later be claimed by an unowned login.
#[tokio::test]
async fn refusing_to_keep_the_owner_never_stores_the_secret() {
    use SecretKey::{LastfmApiKey, LastfmApiSecret};
    for service in [Service::Lastfm, Service::ListenBrainz] {
        let mut r = Rig::new("refuse-owner-store").await;
        let (secret, owner_key) = service.secrets();
        let file = if service == Service::Lastfm {
            "scrobble-queue.json"
        } else {
            "listenbrainz-queue.json"
        };
        let path = r.c.paths.config.join(file);
        std::fs::create_dir_all(&r.c.paths.config).unwrap();
        let old = r#"[{"artist":"A","track":"T","album":null,"timestamp":1,"duration_s":null}]"#;
        std::fs::write(&path, old).unwrap();
        r.fake.put(LastfmApiKey, Some("key"));
        r.fake.put(LastfmApiSecret, Some("secret"));
        r.fake.refuse(&[(Call::Set, owner_key)]);

        if service == Service::Lastfm {
            let answer = r.approve_lastfm().await;
            answer
                .send(Ok(("session".into(), Some("ada".into()))))
                .unwrap();
        } else {
            r.act(token("session"));
            r.checked().await.send(Ok("ada".into())).unwrap();
        }
        r.settle().await;
        assert_eq!(
            r.fake.has(secret),
            None,
            "{service:?}: secret must not be stored when owner write fails"
        );
        let left = std::fs::read_to_string(&path).unwrap();
        assert!(
            !left.contains(r#""account":"ada""#),
            "{service:?}: nameless scrobble must not be claimed"
        );
    }
}

/// Once an account's name is learned after startup, named scrobbles waiting for it are
/// flushed right away without waiting for another live scrobble.
#[tokio::test]
async fn learning_a_scrobbler_user_flushes_waiting_named_scrobbles() {
    flush_after_lookup(false).await;
}

#[tokio::test]
async fn the_flush_timer_retries_only_the_same_login_and_waits_for_an_ack() {
    flush_after_lookup(true).await;
}

async fn flush_after_lookup(unreadable: bool) {
    let mut r = Rig::new("scrobbler-user-flush").await;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let hits_srv = hits.clone();
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            hits_srv.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let body = r#"{"scrobbles":{"@attr":{"accepted":1,"ignored":0}}}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    let path = r.c.paths.config.join("scrobble-queue.json");
    std::fs::create_dir_all(&r.c.paths.config).unwrap();
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let account = if unreadable {
        ""
    } else {
        r#","account":"ada""#
    };
    let saved = format!(
        r#"[{{"artist":"A","track":"T","album":null,"timestamp":{ts},"duration_s":200{account}}}]"#
    );
    std::fs::write(&path, &saved).unwrap();
    r.c.settings.lastfm_enabled = true;
    let url = format!("http://{addr}/2.0/");
    let tx = r.c.tx.clone();
    let id = r.c.scrobblers.connect_with_owner(
        &r.c.paths,
        &url,
        (!unreadable).then(Owner::default),
        Arc::new(move |sent| {
            let _ = tx.send(Msg::Scrobbled(sent));
        }),
    );
    assert!(!r.c.scrobblers.has_pending(), "still unsure of user name");
    if unreadable {
        let (secret, owner) = Service::Lastfm.secrets();
        let kept = Owner {
            user: Some("ada".into()),
            since: Some(50),
        }
        .kept(Some("session"));
        r.fake.put(secret, Some("session"));
        r.fake.put(owner, Some(&kept));
        r.fake.refuse(&[(Call::Get, owner)]);
        r.c.retry_scrobbler(Service::Lastfm);
        r.settle().await;
        r.fake.refuse(&[]);
        r.fake.put(secret, Some("replacement"));
        r.c.retry_scrobbler(Service::Lastfm);
        r.settle().await;
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert_eq!(r.fake.has(owner).as_ref(), Some(&kept));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
        r.fake.put(secret, Some("session"));
        r.c.retry_scrobbler(Service::Lastfm);
        r.settle().await;
    } else {
        r.c.account_msg(account::AccountMsg::ScrobblerUser(
            Service::Lastfm,
            id,
            Some("ada".into()),
        ));
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while hits.load(std::sync::atomic::Ordering::SeqCst) == 0
        && tokio::time::Instant::now() < deadline
    {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        hits.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "learning the user must flush waiting named scrobbles immediately"
    );
    r.settle().await;
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[]");
}

#[tokio::test]
async fn the_keyring_arrives_before_the_first_api_token_reply() {
    for regenerate in [false, true] {
        let mut r = Rig::new("late-keyring-token").await;
        let key = SecretKey::LocalApiToken;
        r.fake.put(key, Some(OLD));
        r.fake.refuse(&[(Call::Open, key)]);
        r.c.start_local_api();
        // The worker has answered, but the controller has yet to handle it.
        r.c.local_api.secret_done().await;
        let reply = r.c.rx.try_recv().unwrap();
        assert!(matches!(reply, Msg::LocalApiToken(_, Some((_, false)))));
        r.fake.refuse(&[]);
        r.c.keyring_appeared(true);
        let expected = if regenerate {
            r.act(AccountAction::LocalApiRegenerate);
            let fresh = r.api_token();
            assert_ne!(fresh, OLD);
            fresh
        } else {
            OLD.to_owned()
        };
        r.c.message(reply);
        r.c.local_api.secret_done().await;
        r.settle().await;
        assert_eq!(r.api_token(), expected);
        assert_eq!(r.fake.has(key), Some(expected));
    }
}

#[tokio::test]
async fn a_late_keyring_restores_the_saved_sign_in_and_local_api_token() {
    let mut r = Rig::new("late-keyring-restore").await;
    r.fake.put(YT, Some("SAPISID=SAVED"));
    r.fake.put(SecretKey::LocalApiToken, Some(OLD));
    r.fake
        .refuse(&[(Call::Open, YT), (Call::Open, SecretKey::LocalApiToken)]);

    assert!(matches!(
        r.c.account.start_login(&r.c.ui.catalog, &r.c.paths, false),
        account::SavedLogin::Unreadable
    ));
    r.c.account.late_login = true;
    r.c.start_local_api();
    r.settle().await;
    assert_ne!(r.api_token(), OLD);
    assert_eq!(r.fake.has(SecretKey::LocalApiToken).as_deref(), Some(OLD));

    let appear = r.fake.watch_store();
    r.c.late_keyring = Some(keyring::LateKeyring::with_window(
        r.fake,
        Duration::from_secs(5),
    ));
    r.fake.refuse(&[]);
    appear.send(true).unwrap();

    let arrived = keyring::arrived(&mut r.c.late_keyring).await;
    assert!(arrived);
    r.c.keyring_appeared(arrived);
    // Reading it takes another thread, which can be slow to start.
    for _ in 0..100 {
        r.settle().await;
        if r.c.api.is_some() && r.api_token() == OLD {
            break;
        }
    }

    assert!(r.c.late_keyring.is_none());
    assert_eq!(
        r.c.api.as_ref().and_then(YtMusic::cookie_header).as_deref(),
        Some("SAPISID=SAVED")
    );
    assert!(
        r.events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, UiEvent::Account { signed_in: true }))
    );
    assert_eq!(r.api_token(), OLD);
}

#[tokio::test]
async fn when_no_keyring_ever_appears_the_watch_stops_and_later_sign_in_saves() {
    let mut r = Rig::new("late-keyring-timeout").await;
    r.fake.put(YT, Some("SAPISID=SAVED"));
    r.fake.refuse(&[(Call::Open, YT)]);
    r.c.account.late_login = true;
    r.c.late_keyring = Some(keyring::LateKeyring::with_window(
        r.fake,
        Duration::from_millis(40),
    ));

    let arrived = keyring::arrived(&mut r.c.late_keyring).await;
    assert!(!arrived);
    r.c.keyring_appeared(arrived);
    r.settle().await;

    assert!(r.c.late_keyring.is_none());
    assert!(r.c.api.is_none());
    assert_eq!(r.fake.has(YT).as_deref(), Some("SAPISID=SAVED"));

    // The keyring arrives much later; signing in by hand now saves it.
    r.fake.refuse(&[]);
    r.events.lock().unwrap().clear();
    r.sign_in("SAPISID=MANUAL").await;
    assert_eq!(r.fake.has(YT).as_deref(), Some("SAPISID=MANUAL"));
    assert!(
        !r.events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, UiEvent::SignInNotSaved))
    );
}

#[tokio::test]
async fn a_manual_sign_in_or_sign_out_wins_over_a_late_keyring() {
    let mut r = Rig::new("late-keyring-manual-in").await;
    r.fake.put(YT, Some("SAPISID=OLD"));
    r.c.account.late_login = true;
    r.fake.hold(Call::Get, YT);
    r.c.keyring_appeared(true);
    let began = r.asked().await;

    r.begin_login("SAPISID=MANUAL");
    drop(began);
    r.login_checked().await;
    r.settle().await;
    assert_eq!(
        r.c.api.as_ref().and_then(YtMusic::cookie_header).as_deref(),
        Some("SAPISID=MANUAL")
    );
    assert_eq!(r.fake.has(YT).as_deref(), Some("SAPISID=MANUAL"));

    let mut r = Rig::new("late-keyring-manual-out").await;
    r.fake.put(YT, Some("SAPISID=OLD"));
    r.c.account.late_login = true;
    r.sign_out().await;
    r.c.keyring_appeared(true);
    r.settle().await;
    assert!(r.c.api.is_none());
}

#[tokio::test]
async fn an_unreadable_store_leaves_the_saved_login_and_session_alone() {
    let mut r = Rig::new("unreadable-store").await;
    r.fake.put(YT, Some("SAPISID=SAVED"));
    let profile = r.c.paths.cache.join("webview2");
    std::fs::create_dir_all(&profile).unwrap();
    std::fs::write(profile.join("Cookies"), b"x").unwrap();
    r.fake.refuse(&[(Call::Get, YT)]);

    assert!(matches!(
        account::read_login(&r.c.paths, r.fake, false),
        account::SavedLogin::Unreadable
    ));
    assert!(profile.exists(), "unreadable store must not clear profile");

    // During an offline reconnect, an unreadable store stays unreachable instead of signing out.
    r.fake.refuse(&[]);
    r.sign_in("SAPISID=SAVED").await;
    r.c.resumed = true;
    r.c.refreshed(Err(ApiError::Network("offline".into())));
    assert!(r.c.unreachable.is_some());
    r.events.lock().unwrap().clear();
    r.fake.refuse(&[(Call::Get, YT)]);

    r.c.reconnect();
    r.settle().await;
    assert!(r.c.unreachable.is_some());
    assert!(
        !r.events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, UiEvent::Account { signed_in: false }))
    );
    assert_eq!(r.fake.has(YT).as_deref(), Some("SAPISID=SAVED"));
}
