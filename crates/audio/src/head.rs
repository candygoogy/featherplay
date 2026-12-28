//! The first bytes of streams that may play soon, kept in memory. A stream whose head is
//! here opens without waiting for the network: the head holds the header and the first
//! ~15 s of audio, and the rest is fetched while that plays.
//!
//! A stream loaded while its head is on its way takes that request over (`HeadCache::take`)
//! rather than sending one of its own: the head's request started earlier, so its answer
//! comes sooner, and it needs no second connection. The load plays from the bytes it has
//! so far and reads on from the same response.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use bytes::{Bytes, BytesMut};
use featherplay_core::failure::{FailKind, Failure, RECENT_RATE_LIMIT};
use featherplay_core::sync::LockExt;
use reqwest::StatusCode;
use tokio::runtime::Handle;
use tokio::sync::oneshot;

use crate::http::{get_range, partial_range};

/// How much of each stream is fetched ahead: the header and the first fragment (~10 s at
/// 128 kbps) with room to spare.
pub(crate) const HEAD_BYTES: u64 = 256 << 10;
/// Heads kept, newest last (~2 MB at most).
const KEEP: usize = 8;

pub(crate) struct Head {
    pub bytes: Bytes,
    /// The whole stream's length, from `Content-Range`.
    pub len: u64,
}

/// The start of a stream, as a head hands it over.
pub(crate) enum Taken {
    /// A response the waiting load must not immediately ask for again.
    Stopped(Failure),
    /// The whole head, in memory.
    Whole(Arc<Head>),
    /// The head's request: the bytes of it read so far, and the response the rest of it is
    /// still coming on. `len` is the whole stream's.
    Partial {
        read: Bytes,
        rest: reqwest::Response,
        len: u64,
    },
}

/// What `HeadCache::take` found.
pub(crate) enum Start {
    Now(Taken),
    /// The head on its way, whose request comes over once it has its answer.
    Coming(Coming),
}

/// A head on its way that a load has claimed.
pub(crate) struct Coming {
    answer: oneshot::Receiver<Taken>,
}

impl Coming {
    /// The head's request once it has its answer, or the whole head if that came in just
    /// as it was claimed; `None` if it failed. Not to be awaited again once it's returned.
    pub async fn wait(&mut self) -> Option<Taken> {
        (&mut self.answer).await.ok()
    }
}

/// Where a head's fetch hands its request over to a load.
type Claim = oneshot::Sender<Taken>;

/// A head on its way.
struct Pending {
    url: String,
    claim: Option<oneshot::Sender<Claim>>,
    keep: bool,
}

#[derive(Default)]
struct Heads {
    done: VecDeque<(String, Arc<Head>)>,
    pending: Vec<Pending>,
    limits: VecDeque<(String, Instant, Failure)>,
}

impl Heads {
    fn limit_for(&self, url: &str) -> Option<usize> {
        self.limits
            .iter()
            .position(|(u, at, _)| u == url && at.elapsed() < RECENT_RATE_LIMIT)
    }

    fn remember_limit(&mut self, url: String, failure: Failure) {
        self.limits
            .retain(|(u, at, _)| *u != url && at.elapsed() < RECENT_RATE_LIMIT);
        self.limits.push_back((url, Instant::now(), failure));
        if self.limits.len() > KEEP {
            self.limits.pop_front();
        }
    }

    fn get(&self, url: &str) -> Option<Arc<Head>> {
        self.done
            .iter()
            .find(|(u, _)| u == url)
            .map(|(_, h)| h.clone())
    }

    fn reserve(&mut self, url: &str) -> Option<oneshot::Receiver<Claim>> {
        if self.pending.len() >= KEEP
            || self.pending.iter().any(|p| p.url == url)
            || self.done.iter().any(|(u, _)| u == url)
            || self.limit_for(url).is_some()
        {
            return None;
        }
        let (tx, rx) = oneshot::channel();
        self.pending.push(Pending {
            url: url.to_owned(),
            claim: Some(tx),
            keep: true,
        });
        Some(rx)
    }

    fn finish(&mut self, url: &str) -> bool {
        let Some(i) = self.pending.iter().position(|p| p.url == url) else {
            return false;
        };
        self.pending.swap_remove(i).keep
    }
}

/// The heads in memory and on their way, shared by the engine and its voices.
#[derive(Clone, Default)]
pub(crate) struct HeadCache(Arc<Mutex<Heads>>);

impl HeadCache {
    /// Leave the refusal for the load that can tell the listener about it.
    pub fn limited(&self, url: &str) -> bool {
        self.0.lock_or_recover().limit_for(url).is_some()
    }

    pub fn remember_limit(&self, url: String, failure: Failure) {
        self.0.lock_or_recover().remember_limit(url, failure);
    }

    /// Drops all cached stream heads (~2 MiB at most). In-flight prefetches stay in
    /// `pending` so any load claiming them still completes cleanly.
    pub fn clear(&self) {
        let mut heads = self.0.lock_or_recover();
        heads.done.clear();
        heads.limits.clear();
        // A slow response mustn't fill the cache again after a memory trim.
        for p in &mut heads.pending {
            p.keep = false;
        }
    }

    fn publish(&self, url: String, head: Head, mut claim: oneshot::Receiver<Claim>) {
        let head = Arc::new(head);
        let mut heads = self.0.lock_or_recover();
        if heads.finish(&url) {
            heads.done.push_back((url, head.clone()));
            if heads.done.len() > KEEP {
                heads.done.pop_front();
            }
        }
        drop(heads);
        // A load that asked for it just as it came in.
        if let Ok(tx) = claim.try_recv() {
            let _ = tx.send(Taken::Whole(head));
        }
    }

    /// The head of `url`, if it's in memory.
    #[cfg(test)]
    pub fn get(&self, url: &str) -> Option<Arc<Head>> {
        self.0.lock_or_recover().get(url)
    }

    /// The start of `url` without a request of its own: its head if it's in memory, or the
    /// head on its way, claimed (no other load gets it). `None` if there's neither.
    pub fn take(&self, url: &str) -> Option<Start> {
        let mut heads = self.0.lock_or_recover();
        // Consume once. A later Play can make its own request.
        if let Some(i) = heads.limit_for(url) {
            let (_, _, failure) = heads.limits.remove(i)?;
            return Some(Start::Now(Taken::Stopped(failure)));
        }
        if let Some(h) = heads.get(url) {
            return Some(Start::Now(Taken::Whole(h)));
        }
        // Keep the reservation through handover. This rules out a duplicate fetch,
        // and a completed head can't pass its last check for a claim before we send.
        let pending = heads.pending.iter_mut().find(|p| p.url == url)?;
        let claim = pending.claim.take()?;
        let (tx, answer) = oneshot::channel();
        claim.send(tx).ok()?;
        Some(Start::Coming(Coming { answer }))
    }
}

/// Fetches the head of `url` in the background, once: a URL already cached or on its way
/// is left alone. A failure (no network, a server that ignores `Range`) just leaves nothing
/// cached; a refusal (HTTP 403 on the first byte) also calls `refused`, so the app can
/// resolve the stream again before it's played.
pub(crate) fn prefetch(
    cache: &HeadCache,
    rt: &Handle,
    client: &reqwest::Client,
    url: String,
    refused: impl FnOnce(String) + Send + 'static,
) {
    let Some(claim) = cache.0.lock_or_recover().reserve(&url) else {
        return;
    };
    let (cache, client) = (cache.clone(), client.clone());
    crate::task::spawn_boxed(rt, async move {
        match fetch(&client, &url, claim).await {
            Fetched::Whole(head, claim) => cache.publish(url, head, claim),
            Fetched::Stopped(failure, mut claim) => {
                // Close the reservation before checking for a last-moment claim,
                // just as when publishing a whole head.
                let mut heads = cache.0.lock_or_recover();
                let keep = heads.finish(&url);
                if let Ok(tx) = claim.try_recv() {
                    drop(heads);
                    let _ = tx.send(Taken::Stopped(failure));
                } else if keep && failure.kind == FailKind::RateLimited {
                    heads.remember_limit(url, failure);
                }
            }
            Fetched::Taken => {
                cache.0.lock_or_recover().finish(&url);
            }
            Fetched::Missed(miss) => {
                cache.0.lock_or_recover().finish(&url);
                if miss == Miss::Refused {
                    refused(url);
                }
            }
        }
    });
}

/// How a head's fetch ended.
enum Fetched {
    /// In memory now; with the claim, if no load has asked yet.
    Whole(Head, oneshot::Receiver<Claim>),
    /// The server asked us to wait or a proxy needs a login.
    Stopped(Failure, oneshot::Receiver<Claim>),
    /// A load took the request over.
    Taken,
    Missed(Miss),
}

/// Why a head isn't there.
#[derive(Debug, PartialEq, Eq)]
enum Miss {
    /// HTTP 403 on the first byte.
    Refused,
    Other,
}

/// Fetches the head, handing its request over to a load that claims it on the way.
async fn fetch(
    client: &reqwest::Client,
    url: &str,
    mut claim: oneshot::Receiver<Claim>,
) -> Fetched {
    let mut r = match get_range(client, url, 0, HEAD_BYTES).await {
        Ok(r) => r,
        Err(e) if matches!(e.kind, FailKind::RateLimited | FailKind::ProxyLogin) => {
            return Fetched::Stopped(e, claim);
        }
        Err(e) if crate::http::refused_at(&e.detail).is_some() => {
            return Fetched::Missed(Miss::Refused);
        }
        Err(_) => return Fetched::Missed(Miss::Other),
    };
    if r.status() != StatusCode::PARTIAL_CONTENT {
        // A server that ignores Range would send the whole file.
        return Fetched::Missed(Miss::Other);
    }
    let Some(len) = partial_range(&r, 0).and_then(|range| range.total) else {
        return Fetched::Missed(Miss::Other);
    };
    let want = HEAD_BYTES.min(len) as usize;
    if want == 0 {
        return Fetched::Missed(Miss::Other);
    }
    let mut read = BytesMut::with_capacity(want);
    loop {
        tokio::select! {
            biased;
            asked = &mut claim => {
                if let Ok(tx) = asked {
                    let _ = tx.send(Taken::Partial { read: read.freeze(), rest: r, len });
                }
                return Fetched::Taken;
            }
            piece = r.chunk() => match piece {
                // A faulty 206 can send more than the range it promised.
                Ok(Some(b)) if b.len() <= want - read.len() => read.extend_from_slice(&b),
                Ok(None) => break,
                Ok(Some(_)) | Err(_) => return Fetched::Missed(Miss::Other),
            },
        }
    }
    if read.len() == want {
        let head = Head {
            bytes: read.freeze(),
            len,
        };
        Fetched::Whole(head, claim)
    } else {
        Fetched::Missed(Miss::Other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_trim_keeps_the_claim_but_does_not_refill_or_duplicate_the_fetch() {
        let cache = HeadCache::default();
        let claim = cache.0.lock_or_recover().reserve("a").unwrap();
        cache.clear();
        let Some(Start::Coming(mut coming)) = cache.take("a") else {
            panic!("the pending fetch should still be claimable")
        };
        assert!(cache.take("a").is_none());
        assert!(cache.0.lock_or_recover().reserve("a").is_none());
        let head = Head {
            bytes: Bytes::from_static(b"abc"),
            len: 3,
        };
        cache.publish("a".into(), head, claim);
        assert!(cache.get("a").is_none());
        assert!(matches!(coming.wait().await, Some(Taken::Whole(h)) if h.len == 3));
    }

    #[test]
    fn prefetch_reservations_are_bounded_and_reusable() {
        let mut heads = Heads::default();
        for i in 0..KEEP {
            assert!(heads.reserve(&i.to_string()).is_some());
        }
        assert!(heads.reserve("overflow").is_none());
        assert!(heads.finish("0"));
        assert!(heads.reserve("overflow").is_some());
    }
}
