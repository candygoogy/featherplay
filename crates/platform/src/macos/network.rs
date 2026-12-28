//! The experimental macOS port still relies on an explicit Play.

use crate::{Feature, Unsupported};

/// Network-change notifications are not yet available here.
pub async fn reconnected() -> Result<(), Unsupported> {
    Err(Unsupported(Feature::NetworkRecovery))
}
