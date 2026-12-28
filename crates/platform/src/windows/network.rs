//! Wait for Windows to report Internet access after a network change.
//! Only a player stopped by the network subscribes, and only for a short time.

use std::future::poll_fn;
use std::sync::{Arc, Mutex};
use std::task::{Poll, Waker};

use featherplay_core::sync::LockExt;
use windows::Networking::Connectivity::{
    NetworkConnectivityLevel, NetworkInformation, NetworkStatusChangedEventHandler,
};

use crate::{Feature, Unsupported};

struct Watch(i64);

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = NetworkInformation::RemoveNetworkStatusChanged(self.0);
    }
}

#[derive(Default)]
struct Signal {
    online: bool,
    waiting: Option<Waker>,
}

/// The next change with Internet access. Checking now could just find the
/// connection on which the song failed. Dropping this future unsubscribes.
pub async fn reconnected() -> Result<(), Unsupported> {
    let signal = Arc::new(Mutex::new(Signal::default()));
    let _watch = Watch(subscribe(signal.clone()).map_err(|e| {
        log::warn!("listening for network changes: {e}");
        Unsupported(Feature::NetworkRecovery)
    })?);
    poll_fn(|cx| {
        let mut signal = signal.lock_or_recover();
        if signal.online {
            Poll::Ready(Ok(()))
        } else {
            signal.waiting = Some(cx.waker().clone());
            Poll::Pending
        }
    })
    .await
}

fn subscribe(changed: Arc<Mutex<Signal>>) -> windows::core::Result<i64> {
    let handler = NetworkStatusChangedEventHandler::new(move |_| {
        if NetworkInformation::GetInternetConnectionProfile()
            .and_then(|profile| profile.GetNetworkConnectivityLevel())
            .is_ok_and(|level| level == NetworkConnectivityLevel::InternetAccess)
        {
            let waiting = {
                let mut signal = changed.lock_or_recover();
                signal.online = true;
                signal.waiting.take()
            };
            if let Some(waiting) = waiting {
                waiting.wake();
            }
        }
        Ok(())
    });
    NetworkInformation::NetworkStatusChanged(&handler)
}
