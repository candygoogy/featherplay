//! Exercise the real keyring client on a private session bus, including the unlock prompt.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use zbus::{OwnedObjectPath, OwnedVariant, Variant, block_on, object_server::SignalEmitter};

use super::{available, store, wait_for_service};

// Each case gets its own process (the cached store) and bus (no desktop services).
// Bound the child too, in case the connection timeout or prompt handling regresses.
fn on_private_bus(case: &str) {
    let out = std::process::Command::new("dbus-run-session")
        .args([
            "--config-file=../../scripts/test-session-bus.conf",
            "--",
            "timeout",
            "12s",
        ])
        .arg(std::env::current_exe().unwrap())
        .args([
            "linux::credentials::service_tests::private_service",
            "--exact",
            "--ignored",
            "--nocapture",
        ])
        .env("FEATHERPLAY_TEST_SERVICE", case)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.contains("1 passed"),
        "{case}: {}\n{stdout}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn a_silent_secret_service_on_the_bus_fails_within_the_connect_bound() {
    on_private_bus("silent");
}

#[test]
fn a_slow_secret_service_wakes_the_watcher_without_changing_owner() {
    on_private_bus("slow");
}

#[test]
fn a_locked_secret_service_that_waits_for_an_unlock_prompt_is_still_available() {
    on_private_bus("locked");
}

#[test]
fn a_secret_service_that_appears_late_wakes_the_watcher_and_is_used() {
    on_private_bus("late");
}

#[test]
fn watcher_stays_idle_when_no_secret_service_appears() {
    on_private_bus("never");
}

#[test]
#[ignore = "run on a private bus by the tests above"]
fn private_service() {
    match std::env::var("FEATHERPLAY_TEST_SERVICE").as_deref() {
        Ok(case @ ("silent" | "slow" | "locked")) => run_service(case),
        Ok("late") => run_late(),
        Ok("never") => run_never(),
        _ => panic!("run via on_private_bus"),
    }
}

fn run_service(case: &str) {
    let (release, wait) = mpsc::channel();
    let blocked = case != "locked";
    let opens = Arc::new(AtomicUsize::new(0));
    let unlocked = Arc::new(AtomicBool::new(false));
    let deleted = Arc::new(AtomicBool::new(false));
    let _server = block_on(
        zbus::connection::Builder::session()
            .serve_at(
                "/org/freedesktop/secrets",
                Service {
                    silent: case == "silent",
                    wait: (case == "slow").then(|| Mutex::new(wait)),
                    opens: opens.clone(),
                    unlocked: unlocked.clone(),
                },
            )
            .serve_at(PROMPT, Prompt(unlocked.clone()))
            .serve_at(
                ITEM,
                Item {
                    unlocked,
                    deleted: deleted.clone(),
                },
            )
            .name("org.freedesktop.secrets")
            .build(),
    )
    .unwrap();

    let start = Instant::now();
    assert_eq!(available(), !blocked);
    assert_eq!(crate::supports(crate::Feature::SecretStorage), !blocked);
    if blocked {
        assert!(start.elapsed() >= Duration::from_secs(4));
        let error = store().err().unwrap();
        assert!(matches!(error, keyring_core::Error::NoStorageAccess(_)));
        assert!(error.to_string().contains("didn't answer"), "{error}");
    } else {
        assert!(start.elapsed() < Duration::from_secs(3));
        let entry = store()
            .unwrap()
            .build("featherplay-test", "locked", None)
            .unwrap();
        let start = Instant::now();
        entry.delete_credential().unwrap();
        assert!(start.elapsed() >= Duration::from_secs(5));
        assert!(deleted.load(SeqCst));
    }
    assert_eq!(opens.load(SeqCst), 1, "only one initial negotiation");
    if case == "slow" {
        // The service already owns its name. Let the watch see that while
        // the first negotiation is still stuck, then release only that call.
        let (done, watched) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = done.send(block_on(wait_for_service()));
        });
        assert_eq!(
            watched.recv_timeout(Duration::from_millis(250)),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        assert_eq!(opens.load(SeqCst), 1);
        release.send(()).unwrap();
        watched
            .recv_timeout(Duration::from_secs(3))
            .expect("the watch missed the slow owner")
            .unwrap();
        assert!(available());
        assert!(available());
        assert_eq!(opens.load(SeqCst), 2, "one retry, then the cached store");
    }
}

fn run_late() {
    // No Secret Service yet: failure is reported fast and not kept for the rest of the run.
    assert!(!available());
    assert!(!crate::supports(crate::Feature::SecretStorage));
    assert!(matches!(
        store(),
        Err(keyring_core::Error::NoStorageAccess(_))
    ));

    let opens = Arc::new(AtomicUsize::new(0));
    let unlocked = Arc::new(AtomicBool::new(true));
    let deleted = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = mpsc::channel();
    let watch = std::thread::spawn(move || {
        let _ = ready_tx.send(());
        block_on(wait_for_service())
    });
    ready_rx.recv().unwrap();
    // Let the watcher subscribe before registering the service.
    std::thread::sleep(Duration::from_millis(150));

    let _server = block_on(
        zbus::connection::Builder::session()
            .serve_at(
                "/org/freedesktop/secrets",
                Service {
                    silent: false,
                    wait: None,
                    opens: opens.clone(),
                    unlocked: unlocked.clone(),
                },
            )
            .serve_at(PROMPT, Prompt(unlocked.clone()))
            .serve_at(
                ITEM,
                Item {
                    unlocked,
                    deleted: deleted.clone(),
                },
            )
            .name("org.freedesktop.secrets")
            .build(),
    )
    .unwrap();

    assert!(watch.join().unwrap().is_ok());
    assert!(available());
    assert!(crate::supports(crate::Feature::SecretStorage));
    let entry = store()
        .unwrap()
        .build("featherplay-test", "late", None)
        .unwrap();
    entry.delete_credential().unwrap();
    assert!(deleted.load(SeqCst));
    // Once opened, later calls reuse the cached store.
    assert!(available());
    assert_eq!(opens.load(SeqCst), 1);
}

fn run_never() {
    assert!(!available());
    let (done_tx, done_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = done_tx.send(block_on(wait_for_service()));
    });
    assert_eq!(
        done_rx.recv_timeout(Duration::from_millis(250)),
        Err(mpsc::RecvTimeoutError::Timeout)
    );
    assert!(!available());
}

const ITEM: &str = "/org/freedesktop/secrets/collection/login/1";
const PROMPT: &str = "/org/freedesktop/secrets/prompt/p1";

fn path(s: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(s).unwrap()
}

struct Service {
    silent: bool,
    wait: Option<Mutex<mpsc::Receiver<()>>>,
    opens: Arc<AtomicUsize>,
    unlocked: Arc<AtomicBool>,
}

#[zbus::interface(name = "org.freedesktop.Secret.Service")]
impl Service {
    async fn open_session(
        &self,
        _algorithm: &str,
        _input: Variant<'_>,
    ) -> (OwnedVariant, OwnedObjectPath) {
        let first = self.opens.fetch_add(1, SeqCst) == 0;
        if self.silent {
            std::future::pending::<()>().await;
        }
        if first && let Some(wait) = &self.wait {
            let _ = wait.lock().unwrap().recv();
        }
        // A fixed server public value suffices. No secret is sent.
        let key = OwnedVariant::try_from(Variant::from(vec![2u8])).unwrap();
        (key, path("/org/freedesktop/secrets/session/s1"))
    }

    fn search_items(
        &self,
        _attributes: HashMap<String, String>,
    ) -> (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) {
        if self.unlocked.load(SeqCst) {
            (vec![path(ITEM)], vec![])
        } else {
            (vec![], vec![path(ITEM)])
        }
    }

    fn unlock(&self, _objects: Vec<OwnedObjectPath>) -> (Vec<OwnedObjectPath>, OwnedObjectPath) {
        (vec![], path(PROMPT))
    }
}

struct Prompt(Arc<AtomicBool>);

#[zbus::interface(name = "org.freedesktop.Secret.Prompt")]
impl Prompt {
    fn prompt(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>, _window_id: &str) {
        let emitter = emitter.into_owned();
        let unlocked = self.0.clone();
        std::thread::spawn(move || {
            // The user takes longer than the five seconds allowed for OpenSession.
            std::thread::sleep(Duration::from_secs(6));
            unlocked.store(true, SeqCst);
            block_on(Self::completed(
                &emitter,
                false,
                Variant::from(vec![path(ITEM)]),
            ))
            .unwrap();
        });
    }

    #[zbus(signal)]
    async fn completed(
        emitter: &SignalEmitter<'_>,
        dismissed: bool,
        result: Variant<'_>,
    ) -> zbus::Result<()>;
}

struct Item {
    unlocked: Arc<AtomicBool>,
    deleted: Arc<AtomicBool>,
}

#[zbus::interface(name = "org.freedesktop.Secret.Item")]
impl Item {
    #[zbus(property)]
    fn locked(&self) -> bool {
        !self.unlocked.load(SeqCst)
    }

    fn delete(&self) -> OwnedObjectPath {
        assert!(self.unlocked.load(SeqCst));
        self.deleted.store(true, SeqCst);
        path("/")
    }
}
