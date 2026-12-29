//! A video tile and a square sleeve can use the same source bytes.

use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock, Weak};

type Transfer = Pin<Box<dyn Future<Output = Option<Vec<u8>>> + Send>>;

// At most one handle per cover being loaded. Weak slots keep neither URLs nor bytes alive.
#[derive(Default)]
pub(super) struct Downloads(Mutex<Vec<Weak<Flight>>>);

#[derive(Default)]
pub(super) struct Flight {
    url: String,
    transfer: tokio::sync::Mutex<Option<Transfer>>,
    result: OnceLock<Option<Arc<Vec<u8>>>>,
    pub(super) saved: OnceLock<()>,
}

impl Downloads {
    pub(super) fn join(&self, url: String) -> Arc<Flight> {
        let mut active = self.0.lock().unwrap_or_else(|e| e.into_inner());
        active.retain(|slot| slot.strong_count() > 0);
        for flight in active.iter().filter_map(Weak::upgrade) {
            if flight.url == url && !matches!(flight.result.get(), Some(None)) {
                return flight;
            }
        }
        let flight = Arc::new(Flight {
            url,
            ..Default::default()
        });
        active.push(Arc::downgrade(&flight));
        flight
    }
}

impl Flight {
    pub(super) async fn receive<F>(&self, start: impl FnOnce(String) -> F) -> Option<Arc<Vec<u8>>>
    where
        F: Future<Output = Option<Vec<u8>>> + Send + 'static,
    {
        // The flight owns the future. Cancelling its current waiter releases
        // the lock so the next crop resumes the same GET. The last drop cancels it.
        let mut task = self.transfer.lock().await;
        if let Some(result) = self.result.get() {
            return result.clone();
        }
        let bytes = task
            .get_or_insert_with(|| Box::pin(start(self.url.clone())))
            .await;
        *task = None;
        self.result.get_or_init(|| bytes.map(Arc::new)).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::task::{Context, Waker};

    async fn unexpected(_: String) -> Option<Vec<u8>> {
        panic!("started another download")
    }

    #[tokio::test]
    async fn two_crops_share_one_transfer_even_if_the_first_leaves() {
        let downloads = Downloads::default();
        let first = downloads.join("photo=w320-h180".into());
        let other = downloads.join("photo=w320-h320".into());
        assert!(!Arc::ptr_eq(&first, &other));
        let second = downloads.join("photo=w320-h180".into());
        let (send, reply) = tokio::sync::oneshot::channel();
        let mut waiting = std::pin::pin!(second.receive(unexpected));
        {
            let pending = first.receive(|url| async move {
                assert_eq!(url, "photo=w320-h180");
                reply.await.ok()
            });
            let mut cx = Context::from_waker(Waker::noop());
            assert!(std::pin::pin!(pending).poll(&mut cx).is_pending());
            assert!(waiting.as_mut().poll(&mut cx).is_pending());
        }
        drop(first);
        send.send(vec![7]).unwrap();
        let bytes = waiting.await.unwrap();
        assert_eq!(bytes.as_slice(), &[7]);
        let third = downloads.join("photo=w320-h180".into());
        assert!(Arc::ptr_eq(
            &bytes,
            &third.receive(unexpected).await.unwrap()
        ));
        second.saved.get_or_init(|| ());
        third.saved.get_or_init(|| panic!("saved twice"));
    }

    #[tokio::test]
    async fn last_cancellation_drops_the_transfer_and_failure_allows_a_fresh_attempt() {
        let downloads = Downloads::default();
        let (send, reply) = tokio::sync::oneshot::channel();
        {
            let flight = downloads.join("cover".into());
            let pending = flight.receive(|_| async move { reply.await.ok() });
            let mut cx = Context::from_waker(Waker::noop());
            assert!(std::pin::pin!(pending).poll(&mut cx).is_pending());
        }
        assert!(send.is_closed());
        let failed = downloads.join("cover".into());
        assert!(failed.receive(|_| async { None }).await.is_none());
        let retry = downloads.join("cover".into());
        assert!(retry.receive(|_| async { Some(vec![1]) }).await.is_some());
    }
}
