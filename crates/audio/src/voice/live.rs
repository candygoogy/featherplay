//! A single cancellable reader per live voice. No file, range requests,
//! background downloads, scans or seekable media. Two fragments before
//! attaching the mixer, then one per broadcast period into a 12 s ring.
mod aac;
#[cfg(test)]
mod tests;

use featherplay_core::live::LiveState;
use featherplay_core::model::TrackId;
use featherplay_core::sync::LockExt;
use reqwest::{Client, Url};
use std::pin::Pin;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use tokio::time::{Instant, sleep, sleep_until, timeout};

use super::VoiceShared;
use crate::engine::{AudioRuntime, Msg};

const RATE: u32 = 44_100;
const PERIOD: Duration = Duration::from_secs(5);
const MAX_FRAGMENT: usize = 512 << 10;
const SAMPLES: u64 = 2 * RATE as u64;

type Address = (Url, SystemTime);
type Resolve = Pin<Box<dyn Future<Output = Result<Address, LiveState>> + Send>>;
/// Resolves the same station on every call, including after expiry. Its
/// address never enters the engine's queue of reusable song URLs.
pub type LiveSource = Box<dyn Fn() -> Resolve + Send>;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Position {
    seq: u64,
    time: u64,
}

// A fresh edge can be up to two fragments behind the head. Remember their
// actual decode times since the number of frames per fragment varies.
#[derive(Clone, Copy, Default)]
struct History {
    recent: [Option<Position>; 3],
}

impl History {
    fn record(&mut self, seq: u64, time: u64) {
        if self.recent[0].is_some_and(|p| seq <= p.seq || time <= p.time) {
            // A new broadcast or a reset clock starts its own history.
            self.recent.fill(None);
        }
        self.recent.rotate_right(1);
        self.recent[0] = Some(Position { seq, time });
    }

    fn overlaps(&self, f: &Fragment) -> bool {
        aac::timestamp(&f.bytes)
            .is_some_and(|time| self.recent.contains(&Some(Position { seq: f.seq, time })))
    }
}

// Only positions survive a pause, never the address, decoder or audio.
// A new voice gets its own copy so a late write by the cancelled reader
// can't overwrite its progress.
#[derive(Clone, Default)]
pub(crate) struct LiveCursor(Arc<Mutex<History>>);

impl LiveCursor {
    pub(crate) fn resume(previous: &mut Option<(TrackId, Self)>, id: TrackId) -> Self {
        let last = previous
            .take()
            .filter(|(old, _)| old == &id)
            .map(|(_, cursor)| *cursor.0.lock_or_recover())
            .unwrap_or_default();
        let cursor = Self(Arc::new(Mutex::new(last)));
        *previous = Some((id, cursor.clone()));
        cursor
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Fault {
    Cut,
    Refresh,
    Gap,
    Unsupported,
    Stop(LiveState),
}

struct Fragment {
    seq: u64,
    head: u64,
    bytes: Vec<u8>,
}

async fn read(http: &Client, url: Url) -> Result<Fragment, Fault> {
    let mut response = http.get(url).send().await.map_err(|_| Fault::Cut)?;
    match response.status().as_u16() {
        200 => {}
        403 | 404 | 410 | 204 => return Err(Fault::Refresh),
        429 => return Err(Fault::Stop(LiveState::Offline)),
        500..=599 => return Err(Fault::Cut),
        _ => return Err(Fault::Unsupported),
    }
    let number = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
            // Some expired or finished broadcasts answer 200 with no
            // sequence. Verify the broadcast again before giving up.
            .ok_or(Fault::Refresh)
    };
    let seq = number("X-Sequence-Num")?;
    let head = number("X-Head-Seqnum")?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| Fault::Cut)? {
        if chunk.len() > MAX_FRAGMENT - bytes.len() {
            return Err(Fault::Unsupported);
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.is_empty() {
        return Err(Fault::Refresh);
    }
    Ok(Fragment { seq, head, bytes })
}

fn numbered(mut url: Url, seq: u64) -> Url {
    url.query_pairs_mut().append_pair("sq", &seq.to_string());
    url
}

// On a fresh connection the two complete fragments just before the edge
// are usually available already. Bound the speculative wait. A missing
// fragment is normal for new stations or servers without a rewind window.
async fn earlier(http: &Client, url: Url, edge: u64) -> Option<[Fragment; 2]> {
    let a = read(http, numbered(url.clone(), edge.checked_sub(2)?));
    let b = read(http, numbered(url, edge - 1));
    let pair = async { tokio::try_join!(a, b) };
    let (a, b) = timeout(Duration::from_millis(850), pair).await.ok()?.ok()?;
    Some([a, b])
}

fn client() -> reqwest::Result<Client> {
    featherplay_proxy::client()
        .http1_only()
        .retry(reqwest::retry::never())
        .redirect(reqwest::redirect::Policy::custom(|a| {
            let url = a.url();
            if a.previous().len() < 3
                && url.scheme() == "https"
                && url.port().is_none()
                && url.username().is_empty()
                && url.password().is_none()
                && url
                    .host_str()
                    .is_some_and(|h| h.ends_with(".googlevideo.com"))
            {
                a.follow()
            } else {
                a.stop()
            }
        }))
        .timeout(Duration::from_secs(8))
        .build()
}

pub(super) fn play(
    v: &VoiceShared,
    resolve: LiveSource,
    cursor: LiveCursor,
    rt: AudioRuntime,
    tx: &Sender<Msg>,
) {
    let tell = |state| {
        let _ = tx.send(Msg::Live { voice: v.id, state });
    };
    let Ok(http) = client() else {
        return tell(LiveState::Unavailable);
    };
    rt.handle().block_on(async {
        tokio::select! {
            biased;
            () = v.opening_stop.notified() => {}
            end = listen(v, tx, resolve, cursor, async |url| read(&http, url).await,
                async |url, edge| earlier(&http, url, edge).await) => {
                if end == LiveState::NoLongerLive && v.stages.filled.get().is_some() {
                    // Drain the last complete fragment. The source's Ended belongs
                    // to this generation, as for a finite song.
                    v.mark_end(false);
                } else {
                    tell(end);
                }
            }
        }
    });
}

async fn listen(
    v: &VoiceShared,
    tx: &Sender<Msg>,
    resolve: LiveSource,
    cursor: LiveCursor,
    mut fetch: impl AsyncFnMut(Url) -> Result<Fragment, Fault>,
    mut prior: impl AsyncFnMut(Url, u64) -> Option<[Fragment; 2]>,
) -> LiveState {
    use LiveState::{Connecting, Live, Offline, Reconnecting, Unavailable, WeakNetwork};
    let tell = |state| {
        let _ = tx.send(Msg::Live { voice: v.id, state });
    };
    let mut address: Option<Address> = None;
    let mut decoder = aac::Aac::default();
    let mut history = *cursor.0.lock_or_recover();
    let mut next: Option<u64> = None;
    let mut due = Instant::now();
    let mut failures = 0;
    let mut consecutive = 0u8;
    let mut first: Option<Vec<f32>> = None;
    let mut edge = None;
    let mut ready = false;
    v.set_format(
        rodio::ChannelCount::new(2).unwrap(),
        rodio::SampleRate::new(RATE).unwrap(),
    );
    let Some(slots) = v.slots.get() else {
        return Unavailable;
    };

    loop {
        sleep_until(due).await;
        // A stopped output or a slow device must never let a writer lap
        // the reader. Wait for room for a whole fragment before asking.
        while v.room(slots) < 6 * SAMPLES {
            sleep(Duration::from_millis(250)).await;
        }
        let started = Instant::now();
        let mut slow = false;
        let last = history.recent[0];
        let result = {
            let request = async {
                if let Some(fragment) = edge.take() {
                    return Ok((fragment, None));
                }
                if address
                    .as_ref()
                    .is_none_or(|(_, expiry)| *expiry <= SystemTime::now() + PERIOD * 6)
                {
                    address = Some(match timeout(Duration::from_secs(14), resolve()).await {
                        Err(_) | Ok(Err(Offline)) => return Err(Fault::Cut),
                        Ok(Err(state)) => return Err(Fault::Stop(state)),
                        Ok(Ok(addr)) => addr,
                    });
                }
                let url = &address.as_ref().ok_or(Fault::Unsupported)?.0;
                let fragment = fetch(match next {
                    Some(seq) => numbered(url.clone(), seq),
                    None => url.clone(),
                })
                .await?;
                if next.is_some_and(|seq| seq != fragment.seq)
                    || fragment.head < fragment.seq
                    || fragment.head - fragment.seq > 2
                {
                    return Err(Fault::Gap);
                }
                let pair = if !ready
                    && next.is_none()
                    && last.is_none_or(|p| fragment.seq.saturating_sub(p.seq) > 2)
                {
                    prior(url.clone(), fragment.seq).await
                } else {
                    None
                };
                Ok((fragment, pair))
            };
            tokio::pin!(request);
            tokio::select! {
                result = &mut request => result,
                () = sleep(Duration::from_secs(2)) => {
                    slow = true;
                    tell(WeakNetwork);
                    request.await
                }
            }
        };
        // Resume after the last commit even if the new edge is older.
        // Skipping overlap earns no retries and preserves the AAC decoder.
        if next.is_none()
            && let Ok((f, _)) = &result
            && let Some(p) = last
            && history.overlaps(f)
        {
            next = p.seq.checked_add(1);
            continue;
        }
        let decoded = result.and_then(|(f, pair)| {
            // Validate both earlier fragments in a separate decoder. Keep
            // the edge compressed until the ring has room, with no reread.
            let mut warm = aac::Aac::default();
            if let Some([a, b]) = pair
                && a.seq.checked_add(2) == Some(f.seq)
                && b.seq.checked_add(1) == Some(f.seq)
                && a.head >= a.seq
                && b.head >= b.seq
                && let Ok(left) = warm.decode(a.bytes)
                && let Ok(right) = warm.decode(b.bytes)
                && warm.followed_by(&f.bytes)
            {
                first = Some(left);
                decoder = warm;
                let seq = f.seq;
                edge = Some(f);
                return Ok((seq, right));
            }
            let seq = f.seq.checked_add(1).ok_or(Fault::Unsupported)?;
            if next.is_none() && !decoder.followed_by(&f.bytes) {
                decoder = aac::Aac::default();
            }
            decoder.decode(f.bytes).map(|pcm| (seq, pcm))
        });
        match decoded {
            Ok((seq, pcm)) => {
                let duration = Duration::from_secs_f64(pcm.len() as f64 / SAMPLES as f64);
                next = Some(seq);
                let _ = v.stages.opened.set((std::time::Instant::now(), false));
                consecutive = consecutive.saturating_add(1);
                if ready || first.is_some() {
                    if let Some(previous) = &first {
                        // The decoder verified that the two startup fragments
                        // are adjacent. Each frame has two samples.
                        history.record(seq - 2, decoder.start - previous.len() as u64 / 2);
                    }
                    history.record(seq - 1, decoder.start);
                    *cursor.0.lock_or_recover() = history;
                }
                if ready {
                    v.push(slots, &pcm);
                } else if let Some(previous) = first.take() {
                    v.push(slots, &previous);
                    v.push(slots, &pcm);
                    let now = std::time::Instant::now();
                    let _ = v.stages.ready.set(now);
                    let _ = v.stages.filled.set(now);
                    let _ = tx.send(Msg::Ready { voice: v.id });
                    ready = true;
                } else {
                    first = Some(pcm);
                }
                if slow || failures != 0 {
                    tell(if ready { Live } else { Connecting });
                }
                if consecutive >= 2 {
                    failures = 0;
                }
                due = if !ready {
                    Instant::now() + PERIOD + Duration::from_secs(1)
                } else {
                    (due + duration).max(started + Duration::from_secs(4))
                };
            }
            Err(Fault::Stop(state)) => return state,
            Err(Fault::Unsupported) => return Unavailable,
            Err(fault) => {
                failures += 1;
                if failures > 3 {
                    return if fault == Fault::Cut {
                        Offline
                    } else {
                        Unavailable
                    };
                }
                consecutive = 0;
                tell(Reconnecting);
                // Retry a single cut at the same sequence. Keep the AAC
                // overlap until the new edge confirms a discontinuity.
                if fault != Fault::Cut || failures > 1 {
                    address = None;
                }
                if fault == Fault::Gap || failures > 1 {
                    next = None;
                    // A lone startup fragment never reached the ring. Its
                    // overlap must go with it if we fetch it again.
                    if first.take().is_some() {
                        decoder = aac::Aac::default();
                    }
                }
                due = Instant::now() + Duration::from_secs(1 << (failures - 1));
            }
        }
    }
}
