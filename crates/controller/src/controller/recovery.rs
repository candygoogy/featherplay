//! After a connection failure, allow one more attempt on a system notice.
//! The subscription lasts only while that same song waits for the network.

use std::pin::Pin;
use std::time::{Duration, SystemTime};

use featherplay_core::failure::StopCause;
use featherplay_core::player::{Input, Status, Stop};
use featherplay_core::queue::EntryId;
use tokio::time::{Instant, sleep_until, timeout_at};

use super::{Controller, resolver::Resolver};

/// Include the load in the deadline. The wall clock counts time asleep on
/// systems where the monotonic clock stops during suspend.
const WINDOW: Duration = Duration::from_secs(120);

type Change = Pin<Box<dyn Future<Output = bool> + Send>>;

pub(super) struct Recovery {
    entry: EntryId,
    wall: SystemTime,
    until: Instant,
    /// Dropped as soon as the one attempt starts.
    change: Option<Change>,
}

impl Recovery {
    fn recent(&self) -> bool {
        Instant::now() < self.until && self.wall.elapsed().is_ok_and(|age| age < WINDOW)
    }

    pub(super) fn trying(&self) -> bool {
        self.change.is_none()
    }
}

/// Keep the same subscription across turns of the controller's select loop.
/// Dropping it (a manual action, timeout or quit) unsubscribes.
pub(super) async fn changed(recovery: &mut Option<Recovery>) -> bool {
    let Some(r) = recovery else {
        return std::future::pending().await;
    };
    if let Some(change) = &mut r.change {
        timeout_at(r.until, change).await.unwrap_or(false)
    } else {
        sleep_until(r.until).await;
        false
    }
}

impl Controller {
    pub(super) fn watch_connection(&mut self, stop: &Stop) {
        let tried = self.recovery.take().is_some_and(|r| r.trying());
        if tried
            || stop.cause != StopCause::Network
            || !stop.was_playing
            || self.together.is_guest()
            || self.aside.is_some()
            || self.fixture_stream.is_some()
        {
            return;
        }
        let Some(entry) = self.player.queue().current_id() else {
            return;
        };
        let change: Change = match &self.resolver {
            Resolver::Live(_) => {
                Box::pin(async { featherplay_platform::network::reconnected().await.is_ok() })
            }
            #[cfg(feature = "test-support")]
            Resolver::Fake(_) => Box::pin(std::future::pending()),
        };
        self.recovery = Some(Recovery {
            entry,
            wall: SystemTime::now(),
            until: Instant::now() + WINDOW,
            change: Some(change),
        });
    }

    pub(super) fn connection_changed(&mut self, online: bool) {
        self.sleep_check();
        let Some(pending) = self.recovery.as_mut() else {
            return;
        };
        if self.player.queue().current_id() != Some(pending.entry)
            || self.together.is_guest()
            || self.aside.is_some()
        {
            self.recovery = None;
            return;
        }
        if !online || !pending.recent() {
            self.cancel_recovery();
        } else if !pending.trying() && matches!(self.player.status(), Status::Stopped(_)) {
            log!("network: connection back, trying the stopped song once");
            pending.change = None;
            self.streams.forget_loaded();
            self.route_changed();
            self.input(Input::Toggle);
        }
    }

    /// A pause would still accept a late reply. Once the deadline passes
    /// or the account goes away, Play must start afresh.
    pub(super) fn cancel_recovery(&mut self) {
        if self
            .recovery
            .take()
            .is_some_and(|r| r.trying() && self.player.queue().current_id() == Some(r.entry))
            && self.player.status() == &Status::Loading
        {
            self.streams.forget_loaded();
            self.feed(Input::CancelLoad);
        }
    }

    /// The machine may have been asleep during the lookup. Check wall time
    /// before a late answer can start the engine.
    pub(super) fn expire_recovery(&mut self) {
        if self
            .recovery
            .as_ref()
            .is_some_and(|r| r.trying() && !r.recent())
        {
            self.connection_changed(false);
        }
    }

    pub(super) fn recovery_state_changed(&mut self) {
        if self.recovery.as_ref().is_some_and(|r| {
            self.player.queue().current_id() != Some(r.entry)
                || !matches!(self.player.status(), Status::Loading | Status::Stopped(_))
        }) {
            self.recovery = None;
        }
    }
}
