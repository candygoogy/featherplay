//! The stream resolver behind `Controller`: always `YtDlpResolver` in the app, and
//! replaceable in integration tests (`test-support`) so playback can run end to end against
//! a local HTTP server without touching YouTube.

use std::sync::Arc;
#[cfg(feature = "test-support")]
use std::{future::Future, pin::Pin};

use featherplay_core::model::TrackId;
use featherplay_streams::{
    Ahead, Quality, ResolveError, ResolvedStream, StreamResolver, YtDlpResolver,
};
use tokio::sync::Notify;

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub type ResolveFuture<'a> =
    Pin<Box<dyn Future<Output = Result<ResolvedStream, ResolveError>> + Send + 'a>>;

/// Test-only stand-in for `YtDlpResolver`, wired into `Controller` via
/// `Controller::start_with_test_resolver`.
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub trait TestResolver: Send + Sync {
    fn resolve<'a>(&'a self, id: &'a TrackId) -> ResolveFuture<'a>;
    fn resolve_ahead<'a>(
        &'a self,
        id: &'a TrackId,
        _urgent: &'a Notify,
        _ahead: Ahead,
    ) -> ResolveFuture<'a> {
        self.resolve(id)
    }
    fn refused(&self, id: &TrackId, url: &str, at_byte: u64);
    fn usable(&self, url: &str) -> bool;
    fn health_epoch(&self) -> u64;
}

#[cfg(all(test, feature = "test-support"))]
#[derive(Default)]
pub(super) struct Offline {
    pub(super) refusals: std::sync::Mutex<Vec<(TrackId, String, u64)>>,
}

#[cfg(all(test, feature = "test-support"))]
impl TestResolver for Offline {
    fn resolve(&self, _: &TrackId) -> ResolveFuture<'_> {
        Box::pin(std::future::pending())
    }

    fn refused(&self, id: &TrackId, url: &str, at_byte: u64) {
        self.refusals
            .lock()
            .unwrap()
            .push((id.clone(), url.to_owned(), at_byte));
    }

    fn usable(&self, _: &str) -> bool {
        true
    }

    fn health_epoch(&self) -> u64 {
        0
    }
}

#[derive(Clone)]
pub(super) enum Resolver {
    Live(Arc<YtDlpResolver>),
    #[cfg(feature = "test-support")]
    Fake(Arc<dyn TestResolver>),
}

impl Resolver {
    pub(super) fn station(&self, id: TrackId) -> featherplay_audio::LiveSource {
        let resolver = self.clone();
        Box::new(move || {
            let (resolver, id) = (resolver.clone(), id.clone());
            Box::pin(async move {
                match resolver {
                    Self::Live(r) => r.resolve_live(&id).await,
                    #[cfg(feature = "test-support")]
                    Self::Fake(_) => std::future::pending().await,
                }
            })
        })
    }

    pub(super) async fn resolve(&self, id: &TrackId) -> Result<ResolvedStream, ResolveError> {
        match self {
            Self::Live(r) => StreamResolver::resolve(r.as_ref(), id).await,
            #[cfg(feature = "test-support")]
            Self::Fake(f) => f.resolve(id).await,
        }
    }

    pub(super) async fn resolve_for_play(
        &self,
        id: &TrackId,
        session: Option<u64>,
        ahead: Option<(&Notify, Ahead)>,
    ) -> Result<ResolvedStream, ResolveError> {
        match self {
            Self::Live(r) => r.resolve_for_play(id, session, ahead).await,
            #[cfg(feature = "test-support")]
            Self::Fake(f) => match ahead {
                Some((urgent, ahead)) => f.resolve_ahead(id, urgent, ahead).await,
                None => f.resolve(id).await,
            },
        }
    }

    pub(super) fn refused(&self, id: &TrackId, url: &str, at_byte: u64) {
        match self {
            Self::Live(r) => r.refused(id, url, at_byte),
            #[cfg(feature = "test-support")]
            Self::Fake(f) => f.refused(id, url, at_byte),
        }
    }

    pub(super) fn usable(&self, url: &str) -> bool {
        match self {
            Self::Live(r) => r.usable(url),
            #[cfg(feature = "test-support")]
            Self::Fake(f) => f.usable(url),
        }
    }

    pub(super) fn health_epoch(&self) -> u64 {
        match self {
            Self::Live(r) => r.health_epoch(),
            #[cfg(feature = "test-support")]
            Self::Fake(f) => f.health_epoch(),
        }
    }

    pub(super) fn take_fallback_reason(&self, id: &TrackId) -> Option<String> {
        match self {
            Self::Live(r) => r.take_fallback_reason(id),
            #[cfg(feature = "test-support")]
            Self::Fake(_) => None,
        }
    }

    pub(super) fn waits_for_helpers(&self, id: &TrackId) -> bool {
        match self {
            Self::Live(r) => r.waits_for_helpers(id),
            #[cfg(feature = "test-support")]
            Self::Fake(_) => false,
        }
    }

    pub(super) fn helpers_tried(&self) -> bool {
        match self {
            Self::Live(r) => r.helpers_tried(),
            #[cfg(feature = "test-support")]
            Self::Fake(_) => true,
        }
    }

    pub(super) fn helpers_installed(&self) -> bool {
        match self {
            Self::Live(r) => r.helpers_installed(),
            #[cfg(feature = "test-support")]
            Self::Fake(_) => true,
        }
    }

    pub(super) async fn update_helpers(&self) -> bool {
        match self {
            Self::Live(r) => r.update_helpers().await,
            #[cfg(feature = "test-support")]
            Self::Fake(_) => false,
        }
    }

    pub(super) async fn update_daily(&self) -> bool {
        match self {
            Self::Live(r) => r.update_daily().await,
            #[cfg(feature = "test-support")]
            Self::Fake(_) => false,
        }
    }

    pub(super) async fn install_helpers(&self) -> Result<(), ResolveError> {
        match self {
            Self::Live(r) => r.install_helpers().await,
            #[cfg(feature = "test-support")]
            Self::Fake(_) => Ok(()),
        }
    }

    pub(super) fn route_changed(&self) {
        match self {
            Self::Live(r) => r.route_changed(),
            #[cfg(feature = "test-support")]
            Self::Fake(_) => {}
        }
    }

    pub(super) fn set_quality(&self, q: Quality) {
        match self {
            Self::Live(r) => r.set_quality(q),
            #[cfg(feature = "test-support")]
            Self::Fake(_) => {}
        }
    }
}
