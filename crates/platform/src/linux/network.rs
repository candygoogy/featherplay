//! NetworkManager's connectivity changes on the system bus, with no polling.

use std::future::poll_fn;
use std::pin::pin;
use std::time::Duration;

use zbus::export::futures_core::Stream;

use crate::{Feature, Unsupported};

const MANAGER: &str = "org.freedesktop.NetworkManager";
/// NetworkManager's NM_STATE_CONNECTED_GLOBAL, with Internet access.
const CONNECTED_GLOBAL: u32 = 70;

/// One notification of a working route. The player's deadline or a manual
/// action drops the signal stream and its private system-bus connection.
pub async fn reconnected() -> Result<(), Unsupported> {
    match listen().await {
        Ok(true) => Ok(()),
        Ok(false) => Err(Unsupported(Feature::NetworkRecovery)),
        Err(e) => {
            log::warn!("listening for network changes: {e}");
            Err(Unsupported(Feature::NetworkRecovery))
        }
    }
}

async fn listen() -> zbus::Result<bool> {
    let bus = zbus::connection::Builder::system()
        .method_timeout(Duration::from_secs(5))
        .build()
        .await?;
    let manager =
        zbus::Proxy::new(&bus, MANAGER, "/org/freedesktop/NetworkManager", MANAGER).await?;
    let mut changes = pin!(manager.receive_signal("StateChanged").await?);
    while let Some(signal) = poll_fn(|cx| changes.as_mut().poll_next(cx)).await {
        if matches!(signal.body().deserialize::<u32>(), Ok(CONNECTED_GLOBAL)) {
            return Ok(true);
        }
    }
    Ok(false)
}
