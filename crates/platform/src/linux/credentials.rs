//! The Secret Service store behind `keyring-core`: GNOME Keyring, KWallet, or whichever
//! program owns `org.freedesktop.secrets` on the session bus (`zbus-secret-service-keyring-store`).
//!
//! Items go in the default collection (the login keyring), which the desktop unlocks at
//! login; a locked one makes the service ask for its password itself. Any program running as
//! this user can read them, as on Windows.
//!
//! A working store is kept for the run, while a failure is never kept: if the desktop's
//! keyring starts after featherplay, later calls reach it and [`wait_for_service`] reports
//! when `org.freedesktop.secrets` gains an owner on the session bus. With no session bus, or
//! no answer from the Secret Service on it, [`store`] is an error that says so, every secret
//! is refused, and the app keeps a sign-in for this run only (in memory: nothing is ever
//! written to a plain file). [`available`] is that answer, and
//! `supports(Feature::SecretStorage)` reads it.
//!
//! The store is wrapped so that a keyring which lists an item it no longer has doesn't fail
//! every write: see `stale.rs`.

mod stale;

use std::future::poll_fn;
use std::pin::pin;
use std::sync::{Arc, Mutex, OnceLock, Weak, mpsc};
use std::task::{Poll, Waker};
use std::time::Duration;

use featherplay_core::sync::LockExt;
use keyring_core::{CredentialStore, Error};
use zbus::export::futures_core::Stream;
use zbus_secret_service_keyring_store::Store;

use crate::{Feature, Unsupported};

const DBUS: &str = "org.freedesktop.DBus";
const DBUS_PATH: &str = "/org/freedesktop/DBus";
const SECRETS_NAME: &str = "org.freedesktop.secrets";

/// The modifiers every entry is made with: none (items get the store's label,
/// `keyring:{user}@{service}`, and go in the default collection).
pub const MODIFIERS: &[(&str, &str)] = &[];

/// The most bytes one entry's secret holds. Windows' limit, so a value splits the same way
/// on every OS.
pub const MAX_SECRET_BYTES: usize = 2560;

/// Some while a worker is opening the store. A silent service must neither
/// start a second worker nor keep the controller alive after its watch ends.
static CONNECTING: Mutex<Option<Vec<Weak<Waker>>>> = Mutex::new(None);

struct Connecting;

impl Connecting {
    fn start() -> Result<Self, String> {
        let mut active = CONNECTING.lock_or_recover();
        if active.is_some() {
            return Err("Secret Service didn't answer in time".to_owned());
        }
        *active = Some(Vec::new());
        Ok(Self)
    }
}

impl Drop for Connecting {
    fn drop(&mut self) {
        let waiting = CONNECTING.lock_or_recover().take().unwrap_or_default();
        for wake in waiting.into_iter().filter_map(|w| w.upgrade()) {
            wake.wake_by_ref();
        }
    }
}

/// Register under the same lock as completion. If we had to wait, the
/// owner we saw on the bus may have changed, so check it again.
async fn waited_for_worker() -> bool {
    let mut wake = None;
    poll_fn(|cx| {
        let mut active = CONNECTING.lock_or_recover();
        let Some(waiting) = active.as_mut() else {
            return Poll::Ready(wake.is_some());
        };
        let current = wake.insert(Arc::new(cx.waker().clone()));
        waiting.retain(|w| w.strong_count() > 0);
        waiting.push(Arc::downgrade(current));
        Poll::Pending
    })
    .await
}

/// The store opens its own D-Bus connection without our session bus's method timeout.
/// Only bound the initial session negotiation. Looking up an item or writing one can
/// legitimately wait for the user to unlock the collection.
fn connect<T: Send + 'static>(
    timeout: Duration,
    open: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("featherplay-keyring-open".into())
        .spawn(move || {
            let result = open().map_err(|e| no_service(&e));
            let _ = tx.send(result);
        })
        .map_err(|e| format!("couldn't start Secret Service connection: {e}"))?;
    // A late answer is dropped. Only the caller can install the store.
    rx.recv_timeout(timeout).map_err(|e| match e {
        mpsc::RecvTimeoutError::Timeout => "Secret Service didn't answer in time".to_owned(),
        mpsc::RecvTimeoutError::Disconnected => "Secret Service connection interrupted".to_owned(),
    })?
}

/// The Secret Service, cached once reached; failures are retried on later calls unless a
/// previous silent-service worker is still stuck.
fn opened() -> Result<Arc<CredentialStore>, String> {
    static STORE: OnceLock<Arc<CredentialStore>> = OnceLock::new();
    if let Some(store) = STORE.get() {
        return Ok(store.clone());
    }
    static OPEN: Mutex<Option<String>> = Mutex::new(None);
    let mut last_error = OPEN.lock_or_recover();
    if let Some(store) = STORE.get() {
        return Ok(store.clone());
    }
    let worker = Connecting::start()?;
    match connect(Duration::from_secs(5), move || {
        let _worker = worker;
        Store::new()
    }) {
        Ok(store) => {
            if last_error.take().is_some() {
                log::info!("Secret Service connected");
            }
            let wrapped: Arc<CredentialStore> = Arc::new(stale::Store::new(
                store,
                Arc::new(stale::ServiceCreate::default()),
            ));
            let _ = STORE.set(wrapped.clone());
            Ok(wrapped)
        }
        Err(why) => {
            if last_error.as_deref() != Some(why.as_str()) {
                log::warn!("{why}");
                *last_error = Some(why.clone());
            }
            Err(why)
        }
    }
}

/// What the log and Copy diagnostics say when there's no store: the service's own error,
/// which holds no secret (no secret has been sent yet).
fn no_service(e: &Error) -> String {
    format!("no Secret Service (GNOME Keyring, KWallet) on the session bus: {e}")
}

/// The OS's credential store, the Secret Service, to make `keyring-core`'s default; an
/// error with the reason when there's none.
pub fn store() -> Result<Arc<CredentialStore>, Error> {
    opened().map_err(|why| Error::NoStorageAccess(why.into()))
}

/// A Secret Service answered on the session bus: secrets are kept across runs.
pub fn available() -> bool {
    opened().is_ok()
}

/// Waits for an owner of `org.freedesktop.secrets` and a free connection attempt.
/// Dropping the future drops the signal stream and its private bus connection.
pub async fn wait_for_service() -> Result<(), Unsupported> {
    match watch_service().await {
        Ok(true) => Ok(()),
        Ok(false) => Err(Unsupported(Feature::SecretStorage)),
        Err(e) => {
            log::warn!("watching for a Secret Service: {e}");
            Err(Unsupported(Feature::SecretStorage))
        }
    }
}

async fn watch_service() -> zbus::Result<bool> {
    let bus = zbus::connection::Builder::session()
        .method_timeout(Duration::from_secs(5))
        .build()
        .await?;
    let dbus = zbus::Proxy::new(&bus, DBUS, DBUS_PATH, DBUS).await?;
    // Subscribe before checking NameHasOwner so a service starting right after startup's
    // probe cannot slip between the probe and the match rule.
    let mut changes = pin!(
        dbus.receive_signal_with_args("NameOwnerChanged", &[(0, SECRETS_NAME)])
            .await?
    );
    loop {
        let owned: bool = dbus.call("NameHasOwner", &(SECRETS_NAME,)).await?;
        if owned {
            // A slow owner need never change its name. The controller's
            // startup deadline bounds this wait even if it never answers.
            if !waited_for_worker().await {
                return Ok(true);
            }
        } else if poll_fn(|cx| changes.as_mut().poll_next(cx)).await.is_none() {
            return Ok(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    use keyring_core::Entry;

    #[test]
    fn a_silent_service_cannot_block_startup_or_install_a_late_answer() {
        let (resume, wait) = mpsc::channel();
        let (store, dropped) = mpsc::channel::<()>();
        let result = connect(Duration::ZERO, move || {
            wait.recv().unwrap();
            Ok(store)
        });
        assert!(result.unwrap_err().contains("didn't answer"));
        resume.send(()).unwrap();
        assert_eq!(
            dropped.recv_timeout(Duration::from_secs(5)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn opening_the_service_does_not_wait_for_an_unlock() {
        // The connection succeeds. Its first operation still needs a user response.
        let (unlock, locked) = mpsc::channel();
        let store = connect(Duration::from_secs(5), move || Ok(locked)).unwrap();
        unlock.send("ready").unwrap();
        assert_eq!(store.recv().unwrap(), "ready");
    }

    /// A dummy entry through the real Secret Service: stored, read back, deleted. The
    /// service and user are this test's own, so nothing of the app's is touched.
    /// `cargo nextest run -p featherplay-platform --lib --run-ignored only -E 'test(live_secret_service)'`
    #[test]
    #[ignore = "writes a dummy item to the session's Secret Service"]
    fn live_secret_service_stores_reads_and_deletes_a_dummy_entry() {
        assert!(available(), "no Secret Service: {:?}", store().err());
        // As the store crate makes its entries: keyring-core's default store, the modifiers.
        keyring_core::set_default_store(store().unwrap());
        let modifiers: HashMap<&str, &str> = MODIFIERS.iter().copied().collect();
        let entry = || Entry::new_with_modifiers("featherplay-test", "dummy", &modifiers).unwrap();
        let secret = "k=v; ".repeat(400) + "é";
        entry().set_secret(secret.as_bytes()).unwrap();
        assert_eq!(entry().get_secret().unwrap(), secret.as_bytes());
        // A second write replaces the first, as on Windows.
        entry().set_secret(b"short").unwrap();
        assert_eq!(entry().get_secret().unwrap(), b"short");
        entry().delete_credential().unwrap();
        assert!(matches!(entry().get_secret(), Err(Error::NoEntry)));
        assert!(matches!(entry().delete_credential(), Err(Error::NoEntry)));
    }

    /// A gone item through the real Secret Service: a dummy item is made, found, then deleted,
    /// so the path the search gave is gone, as in a keyring that lists an item it no longer
    /// has. A write there makes the item anew; a read or delete there finds no entry.
    /// `cargo nextest run -p featherplay-platform --lib --run-ignored only -E 'test(live_secret_service)'`
    #[test]
    #[ignore = "writes a dummy item to the session's Secret Service"]
    fn live_secret_service_remakes_an_item_the_keyring_no_longer_has() {
        use keyring_core::api::CredentialStoreApi;

        assert!(available(), "no Secret Service: {:?}", store().err());
        let (service, user) = ("featherplay-test", "gone");
        let plain = Store::new().unwrap();
        plain
            .build(service, user, None)
            .unwrap()
            .set_secret(b"old")
            .unwrap();
        let spec = HashMap::from([("service", service), ("username", user)]);
        let [held]: [Entry; 1] = plain.search(&spec).unwrap().try_into().unwrap();
        plain
            .build(service, user, None)
            .unwrap()
            .delete_credential()
            .unwrap();
        // The service's own answer for the gone item.
        let e = held.get_secret().unwrap_err();
        assert!(stale::is_missing_item(&e), "{e}");

        let healing = Entry::new_with_credential(Arc::new(stale::Healing {
            entry: held,
            label: format!("keyring:{user}@{service}"),
            service: service.to_owned(),
            user: user.to_owned(),
            create: Arc::new(stale::ServiceCreate::default()),
        }));
        assert!(matches!(healing.get_secret(), Err(Error::NoEntry)));
        assert!(matches!(healing.delete_credential(), Err(Error::NoEntry)));
        healing.set_secret(b"new").unwrap();
        // Found by the plain store's search: one item, the new secret, the store's label.
        let found = plain.build(service, user, None).unwrap();
        assert_eq!(found.get_secret().unwrap(), b"new");
        let label = found
            .as_any()
            .downcast_ref::<zbus_secret_service_keyring_store::cred::Specifier>();
        assert_eq!(
            label.unwrap().get_label().unwrap(),
            format!("keyring:{user}@{service}")
        );
        found.delete_credential().unwrap();
        assert!(matches!(found.get_secret(), Err(Error::NoEntry)));
    }

    /// The test below runs in a child process of this test program, so the session bus it
    /// can't reach is that process's alone.
    #[test]
    fn with_no_session_bus_nothing_is_kept_and_the_error_says_why() {
        let exe = std::env::current_exe().unwrap();
        let out = std::process::Command::new(exe)
            .args([
                "linux::credentials::tests::without_a_bus",
                "--exact",
                "--ignored",
                "--nocapture",
            ])
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                "unix:path=/nonexistent/featherplay-test-bus",
            )
            .env_remove("XDG_RUNTIME_DIR")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{said}");
        // The child really ran the test (a filter that matches nothing passes too).
        assert!(said.contains("1 passed"), "{said}");
    }

    #[test]
    #[ignore = "run by the test above, with a session bus that isn't there"]
    fn without_a_bus() {
        assert!(!available());
        assert!(!crate::supports(crate::Feature::SecretStorage));
        let Err(e) = store() else {
            panic!("a store without a session bus")
        };
        assert!(matches!(e, Error::NoStorageAccess(_)), "{e:?}");
        assert!(e.to_string().contains("no Secret Service"), "{e}");
    }
}

#[cfg(test)]
mod service_tests;
