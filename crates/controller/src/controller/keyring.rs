//! Work on the credential store, off the loop. A Linux keyring that asks to be unlocked holds
//! a call up for as long as its dialog is open, so what waits behind it takes no thread.

use std::collections::VecDeque;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use featherplay_core::sync::LockExt;

use super::outside::Outside;

/// How long after startup to watch for a late-starting Secret Service on the session bus.
const WATCH_WINDOW: Duration = Duration::from_secs(60);

/// Waits once for the OS credential store to appear after startup, within [`WATCH_WINDOW`].
/// Dropping it (timeout, arrival, or quit) drops the D-Bus subscription and connection.
pub(super) struct LateKeyring {
    until: tokio::time::Instant,
    watch: Pin<Box<dyn Future<Output = bool> + Send>>,
}

impl LateKeyring {
    pub(super) fn start(outside: &'static dyn Outside) -> Self {
        Self::with_window(outside, WATCH_WINDOW)
    }

    pub(super) fn with_window(outside: &'static dyn Outside, window: Duration) -> Self {
        Self {
            until: tokio::time::Instant::now() + window,
            watch: outside.wait_for_store(),
        }
    }
}

/// Keep the same watch across turns of the controller's select loop.
pub(super) async fn arrived(watch: &mut Option<LateKeyring>) -> bool {
    let Some(w) = watch else {
        return std::future::pending().await;
    };
    tokio::time::timeout_at(w.until, &mut w.watch)
        .await
        .unwrap_or(false)
}

type Job = Box<dyn FnOnce() + Send>;

/// Jobs that run one after the other, on one thread while there are any. They outlive the
/// controller: the last one runs even when quit stops waiting for it.
#[derive(Clone, Default)]
pub(super) struct KeyringWork(Arc<Mutex<Queue>>);

#[derive(Default)]
struct Queue {
    running: bool,
    waiting: VecDeque<Job>,
}

impl KeyringWork {
    /// Runs `job` after every job given before it.
    pub fn run(&self, job: impl FnOnce() + Send + 'static) {
        self.give(Box::new(job), false);
    }

    /// Runs `job` in place of those that wait, after the one that runs.
    pub fn submit(&self, job: impl FnOnce() + Send + 'static) {
        self.give(Box::new(job), true);
    }

    /// Drops the jobs that wait, not the one that runs.
    pub fn cancel_waiting(&self) {
        self.0.lock_or_recover().waiting.clear();
    }

    /// Ready once every job given before this call has run or was dropped.
    pub fn done(&self) -> impl Future<Output = ()> + use<> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.run(move || {
            let _ = tx.send(());
        });
        async move {
            let _ = rx.await;
        }
    }

    fn give(&self, job: Job, alone: bool) {
        let mut queue = self.0.lock_or_recover();
        if alone {
            queue.waiting.clear();
        }
        queue.waiting.push_back(job);
        if std::mem::replace(&mut queue.running, true) {
            return;
        }
        drop(queue);
        let work = self.0.clone();
        crate::task::blocking_detached(&tokio::runtime::Handle::current(), move || {
            loop {
                let mut queue = work.lock_or_recover();
                let Some(job) = queue.waiting.pop_front() else {
                    queue.running = false;
                    break;
                };
                drop(queue);
                // One that panics mustn't leave the others waiting for good.
                let _ = catch_unwind(AssertUnwindSafe(job));
            }
        });
    }
}
