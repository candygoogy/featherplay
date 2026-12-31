//! Scrobbling for the controller: now playing and scrobbles to Last.fm and ListenBrainz.
//! Each service has its own offline queue (`{config}/scrobble-queue.json` for Last.fm,
//! `{config}/listenbrainz-queue.json`), so a track is scrobbled once to each, and a
//! service that is down doesn't hold up the other. Requests run on tokio; their outcome
//! comes back to the controller's loop as `Sent`, so the queues are only touched from there.
//!
//! The Last.fm API key and secret are the user's own when they entered them (Settings,
//! "Last.fm API settings"), else the build's (`LASTFM_API_KEY`, `LASTFM_API_SECRET`). Keys, the
//! session key and the ListenBrainz token are never logged.
//!
//! A key Last.fm refuses (`LastFmError::is_key_refused`) gets no more calls: its fingerprint
//! goes to `{config}/lastfm-refused.json` (`Refused`), so a restart doesn't ask again, and
//! Last.fm's scrobbles queue offline meanwhile. Saving a key of the user's own
//! takes that key off the list.
//!
//! A session Last.fm ended (error 9) or a token ListenBrainz refuses stops that service's
//! calls the same way for this run (`Fate::SignedOut`): its scrobbles keep queueing, and the
//! Settings card says to connect again. Last.fm's queue keeps 14 days (all Last.fm takes),
//! ListenBrainz's any age; both at most `MAX_QUEUED`.
//!
//! What waits belongs to the account that heard it, whose name is on it: it's sent for that
//! one only, also after connecting again, and goes when another connects. The name is kept
//! beside the session or token in the credential store (`whose`), and asked of the service
//! once for those stored before it was (`Scrobblers::ask_user`); until it answers, what has a
//! name waits. Without a name, as in a
//! queue of 0.11.1 and before, it belongs to the account that is connected at a start, and
//! not to one that connects later.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::time::SystemTime;
use std::{fmt, io};

use featherplay_core::model::{Track, TrackId, VideoType};
use featherplay_core::scrobble::{Alternates, MetaOptions, eligible};
use featherplay_core::tr;
use featherplay_lastfm::{LastFm, LastFmError, OfflineQueue, PendingScrobble};
use featherplay_listenbrainz::{Listen, ListenBrainz};
use featherplay_store::{
    Paths, SecretKey, Settings, get_secret, is_held, read_or_set_aside, read_secret, write_atomic,
    write_json,
};
use serde::{Deserialize, Serialize};

/// Where the Last.fm API key in use comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeySource {
    /// Entered by the user in Settings; stored in Credential Manager.
    User,
    /// Compiled into this build.
    Build,
}

/// A Last.fm API key and secret. `Debug` never shows them.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct LastfmKeys {
    pub key: String,
    pub secret: String,
    pub source: KeySource,
}

impl fmt::Debug for LastfmKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LastfmKeys({:?})", self.source)
    }
}

/// The compiled-in Last.fm API key and secret, if this build has them.
pub fn build_keys() -> Option<(&'static str, &'static str)> {
    // A match, not `zip`: in a build missing either key, that side is `None` at compile time,
    // and clippy's `option_zip_none` takes the zip for a mistake.
    match (
        option_env!("LASTFM_API_KEY"),
        option_env!("LASTFM_API_SECRET"),
    ) {
        (Some(key), Some(secret)) if !key.is_empty() && !secret.is_empty() => Some((key, secret)),
        _ => None,
    }
}

/// Which keys to use: the user's when both their key and secret are set (blank counts as
/// unset), else the build's, else none.
pub(crate) fn pick_keys(
    user_key: Option<String>,
    user_secret: Option<String>,
    build: Option<(&str, &str)>,
) -> Option<LastfmKeys> {
    let filled = |s: Option<String>| s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    if let (Some(key), Some(secret)) = (filled(user_key), filled(user_secret)) {
        return Some(LastfmKeys {
            key,
            secret,
            source: KeySource::User,
        });
    }
    build.map(|(key, secret)| LastfmKeys {
        key: key.to_string(),
        secret: secret.to_string(),
        source: KeySource::Build,
    })
}

/// Why Last.fm can't be connected with a refused key of `source`.
pub(crate) fn key_refused_text(source: KeySource) -> &'static str {
    match source {
        KeySource::Build => tr!(
            "Last.fm refused featherplay's key. Add your own key in Last.fm API settings or use ListenBrainz."
        ),
        KeySource::User => tr!(
            "Last.fm refused this API key. Check it in Last.fm API settings or use ListenBrainz."
        ),
    }
}

/// A key's fingerprint: a keyed MD5 of it, cut to 64 bits. Enough to tell keys apart, and
/// not the key.
pub(crate) fn fingerprint(key: &str) -> String {
    let mut fp = featherplay_lastfm::api_sig(&[("featherplay-key", key.trim())], "refused");
    fp.truncate(16);
    fp
}

/// Whose a session or token is, kept beside it in the credential store.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Owner {
    /// The service's name for the account, once it's known.
    pub user: Option<String>,
    /// Waiting scrobbles without a name from before this (UTC Unix seconds) are nobody's: the
    /// login took no other's place, or that of someone else. `None` when they may be its own.
    pub since: Option<i64>,
}

impl Owner {
    /// As it's stored: with the fingerprint of the `secret` it's for, since an older version
    /// replaces the secret alone. Without a secret, of the login that was here last, until
    /// the next one takes its place.
    pub fn kept(&self, secret: Option<&str>) -> String {
        let of = secret.map_or_else(|| "-".to_string(), fingerprint);
        let since = self.since.map_or_else(String::new, |t| format!("@{t}"));
        format!("{of}{since} {}", self.user.as_deref().unwrap_or_default())
    }

    /// Whose the stored `secret` is, or the login that was here last, from what was `kept`.
    /// A legacy login has no record. A damaged or mismatched record (for
    /// example after a failed rollback) never supplies a usable owner.
    pub fn of(secret: Option<&str>, kept: Option<&str>) -> Option<Owner> {
        let secret = secret.filter(|s| !s.trim().is_empty());
        let Some(kept) = kept else {
            return secret.map(|_| Owner::default());
        };
        let (login, user) = kept.split_once(' ')?;
        let (of, since) = match login.split_once('@') {
            Some((of, since)) => (of, Some(since.parse().ok()?)),
            None => (login, None),
        };
        let user = (!user.is_empty()).then(|| user.to_owned());
        (of == secret.map_or_else(|| "-".to_string(), fingerprint)).then_some(Owner { user, since })
    }

    /// Whose the login is that `user` makes now, in the place of `before`'s: what waits
    /// without a name stays when that login may have been the same person's.
    pub fn next(before: Option<Owner>, user: Option<String>) -> Owner {
        let since = match before {
            Some(b) if b.user.is_none() || b.user == user => b.since,
            _ => Some(unix(SystemTime::now())),
        };
        Owner { user, since }
    }
}

/// The accounts connected as a song was heard, each by its name if that is known; `None` for
/// a service that was off.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Heard {
    lastfm: Option<Option<String>>,
    listenbrainz: Option<Option<String>>,
}

/// The Last.fm keys Last.fm refused, by fingerprint (`{config}/lastfm-refused.json`), and
/// whether the window has said the built-in key was (`told`, set when the window says it
/// showed the message: until then each start asks it again).
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Refused {
    keys: Vec<String>,
    told: bool,
    #[serde(skip)]
    path: PathBuf,
}

impl Refused {
    /// A missing or unreadable file is an empty list.
    pub fn load(paths: &Paths) -> Refused {
        let path = paths.config.join("lastfm-refused.json");
        let mut r: Refused = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        r.path = path;
        r
    }

    fn save(&self) {
        let written = serde_json::to_vec(self)
            .map_err(std::io::Error::other)
            .and_then(|json| write_atomic(&self.path, &json));
        if let Err(e) = written {
            log!("saving the refused Last.fm keys failed: {e}");
        }
    }

    pub fn has(&self, fingerprint: &str) -> bool {
        self.keys.iter().any(|k| k == fingerprint)
    }

    /// The fingerprints, for the sign-in's check off the loop.
    pub fn keys(&self) -> Vec<String> {
        self.keys.clone()
    }
}

/// Last.fm refused a key just now: whether it's the built-in one, and whether the window
/// is to say so (a connected built-in key whose refusal the window hasn't shown yet).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct KeyRefusal {
    pub builtin: bool,
    pub tell: bool,
}

/// The keys in use now. Reads Credential Manager, so it blocks briefly.
pub(crate) fn lastfm_keys() -> Option<LastfmKeys> {
    pick_keys(
        get_secret(SecretKey::LastfmApiKey),
        get_secret(SecretKey::LastfmApiSecret),
        build_keys(),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Service {
    Lastfm,
    ListenBrainz,
}

impl Service {
    pub fn name(self) -> &'static str {
        match self {
            Service::Lastfm => "Last.fm",
            Service::ListenBrainz => "ListenBrainz",
        }
    }

    fn file(self) -> &'static str {
        match self {
            Service::Lastfm => "scrobble-queue.json",
            Service::ListenBrainz => "listenbrainz-queue.json",
        }
    }

    /// Where its session or token is stored, and whose that is.
    pub fn secrets(self) -> (SecretKey, SecretKey) {
        match self {
            Service::Lastfm => (SecretKey::LastfmSession, SecretKey::LastfmUser),
            Service::ListenBrainz => (SecretKey::ListenbrainzToken, SecretKey::ListenbrainzUser),
        }
    }
}

#[derive(Clone)]
enum Client {
    Lastfm(Arc<LastFm>),
    ListenBrainz(Arc<ListenBrainz>),
}

/// What becomes of a batch that failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fate {
    /// Queued for a retry.
    Retry,
    /// Dropped: no retry can succeed.
    Drop,
    /// Queued, and the key gets no more calls.
    KeyRefused,
    /// Queued, and no more calls: the session or token is no longer valid, and connecting
    /// again fixes it.
    SignedOut,
}

/// What a reply changed that the Settings card shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum News {
    /// Last.fm refused the key just now.
    KeyRefused(KeyRefusal),
    /// The service ended the session (Last.fm) or refused the token (ListenBrainz).
    SignedOut(Service),
}

/// On failure: what becomes of the batch, and the error text.
type Outcome = Result<(), (Fate, String)>;

impl Client {
    async fn now_playing(&self, s: &PendingScrobble) -> Outcome {
        match self {
            Client::Lastfm(c) => c.now_playing(s).await.map_err(lastfm_failure),
            Client::ListenBrainz(c) => c.playing_now(&listen(s)).await.map_err(lb_failure),
        }
    }

    /// The name of the account it sends for.
    async fn user(&self) -> Result<String, String> {
        match self {
            Client::Lastfm(c) => c.user().await.map_err(|e| e.to_string()),
            Client::ListenBrainz(c) => c.validate_token().await.map_err(|e| e.to_string()),
        }
    }

    async fn submit(&self, batch: &[PendingScrobble]) -> Outcome {
        match self {
            Client::Lastfm(c) => c.scrobble(batch).await.map_err(lastfm_failure),
            Client::ListenBrainz(c) => {
                let listens: Vec<Listen> = batch.iter().map(listen).collect();
                c.submit(&listens).await.map_err(lb_failure)
            }
        }
    }
}

fn lastfm_failure(e: LastFmError) -> (Fate, String) {
    let fate = if e.is_key_refused() {
        Fate::KeyRefused
    } else if matches!(e, LastFmError::Api { code: 9, .. }) {
        Fate::SignedOut
    } else if retryable(&e) {
        Fate::Retry
    } else {
        Fate::Drop
    };
    (fate, e.to_string())
}

fn lb_failure(e: featherplay_listenbrainz::ListenBrainzError) -> (Fate, String) {
    use featherplay_listenbrainz::ListenBrainzError;
    let fate = if matches!(e, ListenBrainzError::InvalidToken) {
        Fate::SignedOut
    } else if e.retryable() {
        Fate::Retry
    } else {
        Fate::Drop
    };
    (fate, e.to_string())
}

fn listen(s: &PendingScrobble) -> Listen {
    Listen {
        artist: s.artist.clone(),
        track: s.track.clone(),
        album: s.album.clone(),
        duration_s: s.duration_s,
        video_id: s.video_id.clone(),
        listened_at: s.timestamp,
    }
}

/// The outcome of one scrobble request.
pub(crate) struct Sent {
    service: Service,
    /// The `Sender::id` that sent it: replies to a sender that was since replaced (new
    /// keys, a new token) reach its successor, which only settles the queue with them.
    sender: u64,
    batch: Vec<PendingScrobble>,
    result: Outcome,
    /// From the offline queue (as opposed to a live scrobble).
    flush: bool,
}

impl Sent {
    /// The service that took it.
    pub fn taken(&self) -> Option<Service> {
        self.result.is_ok().then_some(self.service)
    }
}

/// Hands a `Sent` back to the controller's loop.
pub(crate) type Reply = Arc<dyn Fn(Sent) + Send + Sync>;

/// One service: its client and its offline queue.
struct Sender {
    service: Service,
    /// Unique in the process.
    id: u64,
    client: Option<Client>,
    /// None while the owner record is unreadable. A readable legacy login
    /// with no name yet is Some(Owner::default()).
    owner: Option<Owner>,
    login: String,
    /// A credential lookup or a request for the service's name is outstanding.
    asking: bool,
    /// Until the keyring answers, these belong only to this request. A failed
    /// unlock or a different login must not inherit them from the offline file.
    waiting: Vec<PendingScrobble>,
    waiting_now: Option<Box<PendingScrobble>>,
    /// The scrobbles waiting, a batch on its way included: it leaves the queue only when
    /// its reply says it was taken, so the file has it until then.
    queue: OfflineQueue,
    path: PathBuf,
    /// A batch from the queue is on its way, sent by the sender with this id (this one, or
    /// one it replaced); don't take another.
    flushing: Option<u64>,
    /// The service refused the key: scrobbles only queue, and nothing is sent.
    refused: bool,
    /// The service ended the session or refused the token: as `refused`, for this run.
    signed_out: bool,
    reply: Reply,
}

/// Where a queue is kept in a run that couldn't read its file (another program had it open):
/// beside it, so neither the scrobbles in the file nor this run's are lost.
fn beside(path: &Path) -> PathBuf {
    path.with_extension("more.json")
}

/// The queue saved at `path`, and after it what an earlier run kept `beside` it.
fn load_queue(path: &Path) -> OfflineQueue {
    let read = |path: &Path| {
        read_or_set_aside(path, |bytes| {
            let (queue, skipped) =
                OfflineQueue::from_json(bytes).map_err(|e| featherplay_store::json_where(&e))?;
            if skipped > 0 {
                log!(
                    "{}: {skipped} waiting scrobbles couldn't be read and were left out",
                    path.display()
                );
            }
            Ok(queue)
        })
        .unwrap_or_default()
    };
    let mut queue = read(path);
    queue.append(read(&beside(path)));
    queue
}

fn save_queue(queue: &OfflineQueue, path: &Path) -> io::Result<()> {
    let more = beside(path);
    match (is_held(path), is_held(&more)) {
        (true, true) => Err(io::ErrorKind::ResourceBusy.into()),
        (true, false) => write_json(&more, queue),
        (false, more_held) => {
            write_json(path, queue)?;
            if more_held {
                return Ok(());
            }
            // In `queue` since it was loaded.
            match std::fs::remove_file(&more) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            }
        }
    }
}

impl Sender {
    fn new(
        service: Service,
        path: PathBuf,
        reply: Reply,
        previous: Option<Self>,
        initial_owner: Option<Owner>,
    ) -> Sender {
        let (queue, flushing, owner, login) = match previous {
            Some(s) => (s.queue, s.flushing, s.owner, s.login),
            None => (load_queue(&path), None, initial_owner, String::new()),
        };
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Sender {
            service,
            id: NEXT.fetch_add(1, AtomicOrdering::Relaxed),
            client: None,
            owner,
            login,
            asking: false,
            waiting: Vec::new(),
            waiting_now: None,
            queue,
            path,
            flushing,
            refused: false,
            signed_out: false,
            reply,
        }
    }

    /// Wait for credentials, a replacement key or a valid session before sending.
    fn stopped(&self) -> bool {
        self.owner.is_none() || !self.connected()
    }

    fn connected(&self) -> bool {
        self.client.is_some() && !self.refused && !self.signed_out
    }

    fn user(&self) -> Option<&str> {
        self.owner.as_ref()?.user.as_deref()
    }

    /// A failure is only logged, except a refused API key or an ended session, which stop
    /// further calls too: now playing isn't queued.
    fn now_playing(&self, s: PendingScrobble) {
        if self.stopped() {
            return;
        }
        let (client, reply, service, name, sender) = (
            self.client.clone().expect("only a connected sender sends"),
            self.reply.clone(),
            self.service,
            self.service.name(),
            self.id,
        );
        crate::task::spawn_detached(async move {
            if let Err((fate, e)) = client.now_playing(&s).await {
                if matches!(fate, Fate::KeyRefused | Fate::SignedOut) {
                    reply(Sent {
                        service,
                        sender,
                        batch: Vec::new(),
                        result: Err((fate, e)),
                        flush: false,
                    });
                } else {
                    log!("{name} now playing failed: {e}");
                }
            }
        });
    }

    /// Wait for the stored boundary before claiming anything, then for a
    /// username if there are already labelled listens.
    fn unsure(&self) -> bool {
        self.owner.is_none() || (self.user().is_none() && self.queue.named())
    }

    /// What waits is the connected account's from here on, without another's.
    fn claim(&mut self) {
        if let Some(owner) = &self.owner
            && claim(&mut self.queue, owner, self.service)
        {
            self.save();
        }
    }

    fn is_own(&self, s: &PendingScrobble) -> bool {
        self.owner
            .as_ref()
            .is_none_or(|o| s.is_for(o.user.as_deref(), o.since))
    }

    /// `s` as the connected account's, which it is (`is_own`); with the name it has while
    /// that account's isn't known.
    fn own(&self, mut s: PendingScrobble) -> PendingScrobble {
        s.account = self.user().map(str::to_owned).or(s.account);
        s
    }

    /// Sends `s`, or queues it while nothing is sent.
    fn scrobble(&mut self, s: PendingScrobble) {
        let s = self.own(s);
        if self.client.is_none() {
            if self.waiting.len() == featherplay_lastfm::MAX_QUEUED {
                self.waiting.remove(0);
            }
            self.waiting.push(s);
        } else if self.stopped() || self.user() != s.account.as_deref() {
            self.queue.push(s);
            self.save();
        } else {
            self.send(vec![s], false);
        }
    }

    fn flush(&mut self) {
        if self.flushing.is_some() || self.stopped() || self.unsure() {
            return;
        }
        let batch = match self.service {
            Service::Lastfm => self.queue.peek_batch(unix(SystemTime::now())),
            // ListenBrainz takes listens of any age.
            Service::ListenBrainz => self.queue.peek_batch_any_age(),
        };
        if batch.is_empty() {
            return;
        }
        log!(
            "{}: sending {} queued scrobbles",
            self.service.name(),
            batch.len()
        );
        self.flushing = Some(self.id);
        self.send(batch, true);
    }

    /// A batch from the queue leaves it when taken or dropped; a live scrobble that failed
    /// joins it. `Some` when this reply is the first to say the key is refused or the
    /// session ended (only for this sender's own requests).
    fn sent(&mut self, sent: Sent) -> Option<Fate> {
        let name = self.service.name();
        let own = sent.sender == self.id;
        let flushed = sent.flush && self.flushing == Some(sent.sender);
        if flushed {
            self.flushing = None;
        }
        match sent.result {
            Ok(()) => {
                log!("{name}: {} scrobble(s) sent", sent.batch.len());
                if sent.flush {
                    self.queue.remove(&sent.batch);
                    self.save();
                }
                if flushed {
                    self.flush();
                }
            }
            Err((fate @ (Fate::KeyRefused | Fate::SignedOut), e)) => {
                let what = if fate == Fate::KeyRefused {
                    "refused the API key"
                } else {
                    "ended the session"
                };
                log!(
                    "{name} {what} ({e}); {} queued, no more calls this run",
                    sent.batch.len()
                );
                self.keep(sent.batch, sent.flush, own);
                if !own {
                    return None;
                }
                let flag = if fate == Fate::KeyRefused {
                    &mut self.refused
                } else {
                    &mut self.signed_out
                };
                return (!std::mem::replace(flag, true)).then_some(fate);
            }
            Err((Fate::Drop, e)) => {
                // A permanent rejection would otherwise block the queue for 14 days. The
                // next batch waits for the retry tick: a service answering oddly can't
                // empty the queue in one burst.
                log!(
                    "{name} rejected {} scrobble(s) ({e}); dropped",
                    sent.batch.len()
                );
                if sent.flush {
                    self.queue.remove(&sent.batch);
                    self.save();
                }
            }
            Err((Fate::Retry, e)) => {
                log!(
                    "{name} scrobble failed ({e}); {} queued for later",
                    sent.batch.len()
                );
                self.keep(sent.batch, sent.flush, own);
            }
        }
        None
    }

    /// Queues a live scrobble that wasn't taken, and saves the queue. A batch from the
    /// queue is still in it, in its place. One that a sender before this one (not `own`) sent
    /// for another account isn't this one's to keep.
    fn keep(&mut self, mut batch: Vec<PendingScrobble>, from_queue: bool, own: bool) {
        batch.retain(|s| own || self.is_own(s));
        if batch.is_empty() || from_queue {
            return;
        }
        for s in batch {
            // The name is known by now, maybe.
            let s = self.own(s);
            self.queue.push(s);
        }
        self.save();
    }

    fn send(&self, batch: Vec<PendingScrobble>, flush: bool) {
        let (client, reply, service, sender) = (
            self.client.clone().expect("only a connected sender sends"),
            self.reply.clone(),
            self.service,
            self.id,
        );
        crate::task::spawn_detached(async move {
            let result = client.submit(&batch).await;
            reply(Sent {
                service,
                sender,
                batch,
                result,
                flush,
            });
        });
    }

    fn save(&self) {
        if let Err(e) = save_queue(&self.queue, &self.path) {
            log!("saving the {} queue failed: {e}", self.service.name());
        }
    }
}

/// `queue` as `owner`'s, connected now, without another's. Whether that changed it.
fn claim(queue: &mut OfflineQueue, owner: &Owner, service: Service) -> bool {
    let before = queue.len();
    let changed = queue.claim(owner.user.as_deref(), owner.since);
    let dropped = before - queue.len();
    if dropped > 0 {
        log!(
            "{}: {dropped} waiting scrobble(s) of another account dropped",
            service.name()
        );
    }
    changed
}

/// Every scrobbling service that is on, and the rules they share.
#[derive(Default)]
pub(crate) struct Scrobblers {
    lastfm: Option<Sender>,
    listenbrainz: Option<Sender>,
    /// At most one outstanding offline batch per disconnected service.
    draining: Vec<Sender>,
    /// Owner just connected while the service had no live sender, passed to the next `begin`.
    pending_lastfm: Option<Owner>,
    pending_listenbrainz: Option<Owner>,
    meta: Option<MetaOptions>,
    other_media: bool,
    /// The current track's alternates, kept from when it started for its scrobble.
    current: Option<(TrackId, Alternates)>,
    /// The Last.fm keys Last.fm refused.
    refused: Refused,
    /// The fingerprint and source of `lastfm`'s key.
    lastfm_key: Option<(String, KeySource)>,
}

impl Scrobblers {
    /// The services the settings and the stored secrets turn on; the reasons for any that
    /// stay off are logged. Reads Credential Manager.
    pub fn new(settings: &Settings, paths: &Paths, reply: Reply) -> Scrobblers {
        let mut s = Scrobblers {
            refused: Refused::load(paths),
            ..Scrobblers::default()
        };
        s.set_options(settings);
        for service in [Service::Lastfm, Service::ListenBrainz] {
            if let Some(id) = s.begin(service, settings, paths, reply.clone()) {
                s.finish(service, id, service.connect());
            }
        }
        s
    }

    /// Picks up the settings that need no new connection.
    pub fn set_options(&mut self, settings: &Settings) {
        self.meta = Some(MetaOptions {
            alternative_titles: settings.alternative_titles,
            alternative_artists: settings.alternative_artists,
        });
        self.other_media = settings.scrobble_other_media;
    }

    /// Load credentials only for the service that changed. The sender and its
    /// queue stay on this loop while the operating system unlocks the keyring.
    pub fn begin(
        &mut self,
        service: Service,
        settings: &Settings,
        paths: &Paths,
        reply: Reply,
    ) -> Option<u64> {
        let (slot, pending, enabled) = match service {
            Service::Lastfm => {
                self.lastfm_key = None;
                (
                    &mut self.lastfm,
                    &mut self.pending_lastfm,
                    settings.lastfm_enabled,
                )
            }
            Service::ListenBrainz => (
                &mut self.listenbrainz,
                &mut self.pending_listenbrainz,
                settings.listenbrainz_enabled,
            ),
        };
        if !settings.scrobbling || !enabled {
            *pending = None;
            Self::disconnect(slot, &mut self.draining);
            return None;
        }
        let previous = slot.take().or_else(|| {
            let i = self.draining.iter().position(|s| s.service == service)?;
            Some(self.draining.swap_remove(i))
        });
        let initial_owner = pending.take();
        let sender = Sender::new(
            service,
            paths.config.join(service.file()),
            reply,
            previous,
            initial_owner,
        );
        let id = sender.id;
        *slot = Some(sender);
        Some(id)
    }

    /// `owner` was just connected, before the scrobbler starts again with it: what waits for
    /// anyone else goes, also while the service is off.
    pub fn signed_in(&mut self, service: Service, paths: &Paths, owner: &Owner) {
        let (on, pending) = match service {
            Service::Lastfm => (&mut self.lastfm, &mut self.pending_lastfm),
            Service::ListenBrainz => (&mut self.listenbrainz, &mut self.pending_listenbrainz),
        };
        let draining = self.draining.iter_mut().filter(|s| s.service == service);
        let mut live = false;
        for sender in on.iter_mut().chain(draining) {
            live = true;
            sender.owner = Some(owner.clone());
            sender.claim();
        }
        if live {
            *pending = None;
            return;
        }
        *pending = Some(owner.clone());
        let path = paths.config.join(service.file());
        // One that can't be read now is gone through at the next start (`Owner::since`).
        let mut queue = load_queue(&path);
        if claim(&mut queue, owner, service)
            && let Err(e) = save_queue(&queue, &path)
        {
            log!("saving the {} queue failed: {e}", service.name());
        }
    }

    /// One retry at a time, for this sender and this login only.
    pub fn retry_owner(&mut self, service: Service) -> Option<(u64, String)> {
        let sender = self.sender(service)?;
        if sender.owner.is_some() || !sender.connected() || sender.asking || sender.queue.is_empty()
        {
            return None;
        }
        sender.asking = true;
        Some((sender.id, sender.login.clone()))
    }

    pub fn owner_read(&mut self, service: Service, id: u64, owner: Option<Owner>) -> bool {
        let Some(sender) = self
            .sender(service)
            .filter(|s| s.id == id && s.owner.is_none())
        else {
            return false;
        };
        sender.asking = false;
        sender.owner = owner;
        sender.claim();
        sender.owner.is_some()
    }

    /// Asks `service` whose session it is, when that isn't known: the sender's id and the
    /// answer, for `user_known`.
    pub fn ask_user(
        &mut self,
        service: Service,
    ) -> Option<(u64, impl Future<Output = Option<String>> + Send + use<>)> {
        let sender = self.sender(service)?;
        if sender.user().is_some() || sender.asking || sender.stopped() {
            return None;
        }
        sender.asking = true;
        let client = sender.client.clone()?;
        let answer = async move {
            let asked = client.user().await;
            asked
                .inspect_err(|e| log!("{}: whose session it is: {e}", service.name()))
                .ok()
        };
        Some((sender.id, answer))
    }

    /// The answer to `ask_user`. The fingerprint of the session or token it's for, when
    /// that is still the one in use.
    pub fn user_known(
        &mut self,
        service: Service,
        id: u64,
        user: Option<String>,
    ) -> Option<(String, Owner)> {
        let sender = self.sender(service).filter(|s| s.id == id)?;
        let owner = sender.owner.as_mut()?;
        sender.asking = false;
        owner.user = Some(user?);
        let owner = owner.clone();
        sender.claim();
        Some((sender.login.clone(), owner))
    }

    fn sender(&mut self, service: Service) -> Option<&mut Sender> {
        match service {
            Service::Lastfm => self.lastfm.as_mut(),
            Service::ListenBrainz => self.listenbrainz.as_mut(),
        }
    }

    fn disconnect(slot: &mut Option<Sender>, draining: &mut Vec<Sender>) {
        if let Some(mut sender) = slot.take().filter(|s| s.flushing.is_some()) {
            // Keep the queue and its acknowledgement, never the credentials
            // or the listens waiting on a different login.
            sender.client = None;
            sender.waiting_now = None;
            sender.waiting = Vec::new();
            draining.push(sender);
        }
    }

    /// Ignore an unlock that belongs to a replaced or disconnected sender.
    pub fn finish(&mut self, service: Service, id: u64, connection: Option<Connection>) -> bool {
        let slot = match service {
            Service::Lastfm => &mut self.lastfm,
            Service::ListenBrainz => &mut self.listenbrainz,
        };
        let Some(sender) = slot.as_mut().filter(|s| s.id == id) else {
            return false;
        };
        let Some(connection) = connection else {
            Self::disconnect(slot, &mut self.draining);
            return false;
        };
        log!(
            "{} on, {} scrobbles queued offline",
            service.name(),
            sender.queue.len()
        );
        sender.client = Some(connection.client);
        // A successful legacy read may lack a name already learned for this
        // login. An unavailable record must still suspend delivery.
        if connection.owner.as_ref().is_none_or(|o| o.user.is_some())
            || sender.login != connection.login
            || sender.owner.is_none()
        {
            sender.owner = connection.owner;
        }
        sender.login = connection.login;
        sender.claim();
        if let Some((fp, source)) = connection.key {
            sender.refused = self.refused.has(&fp);
            self.lastfm_key = Some((fp, source));
        }
        if let Some(now) = sender.waiting_now.take() {
            sender.now_playing(*now);
        }
        if !sender.waiting.is_empty() {
            for listen in std::mem::take(&mut sender.waiting) {
                if sender.is_own(&listen) {
                    let listen = sender.own(listen);
                    sender.queue.push(listen);
                }
            }
            sender.save();
        }
        true
    }

    pub fn is_on(&self) -> bool {
        self.lastfm.is_some() || self.listenbrainz.is_some()
    }

    pub fn connected(&self, service: Service) -> bool {
        let slot = match service {
            Service::Lastfm => &self.lastfm,
            Service::ListenBrainz => &self.listenbrainz,
        };
        slot.as_ref().is_some_and(|s| s.client.is_some())
    }

    /// Whether either enabled service has scrobbles waiting in its offline queue to retry.
    pub fn has_pending(&self) -> bool {
        self.senders()
            .any(|s| !s.stopped() && !s.queue.is_empty() && !s.unsure())
    }

    /// A queue needs the flush timer to retry its owner read or account name.
    pub fn needs_user(&self) -> bool {
        self.senders()
            .any(|s| s.connected() && !s.queue.is_empty() && s.unsure())
    }

    /// `track` started; `alt` is its stream's alternates (default if unknown).
    pub fn now_playing(&mut self, track: &Track, alt: Alternates) {
        let s = self.pending(track, &alt, 0);
        self.current = Some((track.id.clone(), alt));
        let s = s.filter(|_| eligible(track.video_type, self.other_media));
        for sender in [&mut self.lastfm, &mut self.listenbrainz]
            .into_iter()
            .flatten()
        {
            if sender.client.is_none() {
                sender.waiting_now = s.clone().map(Box::new);
            } else if let Some(s) = &s {
                sender.now_playing(s.clone());
            }
        }
    }

    /// The catalogue's words for the room's song that started last: its now playing.
    pub fn named(&mut self, track: &Track) {
        if let Some((id, alt)) = &self.current
            && *id == track.id
        {
            let alt = alt.clone();
            self.now_playing(track, alt);
        }
    }

    /// Last.fm on, at `url` (a test's stand-in), with nothing asked of the system's store.
    #[cfg(feature = "test-support")]
    pub fn connect_to(&mut self, paths: &Paths, url: &str, reply: Reply) {
        let client = LastFm::with_api_url("key", "secret", Some("session".into()), url);
        let file = paths.config.join(Service::Lastfm.file());
        let mut sender = Sender::new(Service::Lastfm, file, reply, None, None);
        sender.owner = Some(Owner {
            user: Some("someone".into()),
            since: None,
        });
        sender.client = Some(Client::Lastfm(Arc::new(client.expect("a client"))));
        self.lastfm = Some(sender);
    }

    #[cfg(test)]
    pub(crate) fn connect_with_owner(
        &mut self,
        paths: &Paths,
        url: &str,
        owner: Option<Owner>,
        reply: Reply,
    ) -> u64 {
        let client = LastFm::with_api_url("key", "secret", Some("session".into()), url);
        let file = paths.config.join(Service::Lastfm.file());
        let mut sender = Sender::new(Service::Lastfm, file, reply, None, None);
        sender.client = Some(Client::Lastfm(Arc::new(client.expect("a client"))));
        sender.login = fingerprint("session");
        sender.owner = owner;
        let id = sender.id;
        self.lastfm = Some(sender);
        id
    }

    /// Whose a song is that is heard now.
    pub fn heard(&self) -> Heard {
        let user = |s: &Option<Sender>| s.as_ref().map(|s| s.user().map(str::to_owned));
        Heard {
            lastfm: user(&self.lastfm),
            listenbrainz: user(&self.listenbrainz),
        }
    }

    /// Scrobbles `track`, which started at `started`, to every service that has the account
    /// that `heard` it; queued offline per service if it fails.
    pub fn scrobble(&mut self, track: &Track, started: SystemTime, heard: Heard) {
        if !self.is_on() {
            return;
        }
        let alt = match &self.current {
            Some((id, alt)) if *id == track.id => alt.clone(),
            _ => Alternates::default(),
        };
        let Some(s) = self.pending(track, &alt, unix(started)) else {
            log!("not scrobbled: {} has no artist", track.id.0);
            return;
        };
        for (sender, account) in [
            (&mut self.lastfm, heard.lastfm),
            (&mut self.listenbrainz, heard.listenbrainz),
        ] {
            let (Some(sender), Some(account)) = (sender, account) else {
                continue;
            };
            let s = PendingScrobble {
                account,
                ..s.clone()
            };
            if sender.is_own(&s) {
                sender.scrobble(s);
            } else {
                log!(
                    "{}: not scrobbled: {}, another account heard it",
                    sender.service.name(),
                    track.id.0
                );
            }
        }
    }

    /// Sends the oldest queued scrobbles of each service (up to 50 each).
    pub fn flush(&mut self) {
        for sender in [&mut self.lastfm, &mut self.listenbrainz]
            .into_iter()
            .flatten()
        {
            sender.flush();
        }
    }

    pub fn flush_service(&mut self, service: Service) {
        let sender = match service {
            Service::Lastfm => &mut self.lastfm,
            Service::ListenBrainz => &mut self.listenbrainz,
        };
        if let Some(sender) = sender {
            sender.flush();
        }
    }

    /// A request's outcome; `Some` when it's the first to say Last.fm refused the key, or
    /// that a service ended the session.
    pub fn sent(&mut self, sent: Sent) -> Option<News> {
        let service = sent.service;
        let sender = match service {
            Service::Lastfm => self.lastfm.as_mut(),
            Service::ListenBrainz => self.listenbrainz.as_mut(),
        };
        let Some(sender) = sender else {
            if sent.flush
                && let Some(i) = self
                    .draining
                    .iter()
                    .position(|s| s.service == service && s.flushing == Some(sent.sender))
            {
                let _ = self.draining.swap_remove(i).sent(sent);
            }
            return None;
        };
        match sender.sent(sent)? {
            Fate::SignedOut => Some(News::SignedOut(service)),
            _ => {
                let (fp, source) = self.lastfm_key.clone()?;
                Some(News::KeyRefused(self.refuse(fp, source, true)))
            }
        }
    }

    /// Whether `service` ended the session or refused the token this run.
    pub fn signed_out(&self, service: Service) -> bool {
        let sender = match service {
            Service::Lastfm => self.lastfm.as_ref(),
            Service::ListenBrainz => self.listenbrainz.as_ref(),
        };
        sender.is_some_and(|s| s.signed_out)
    }

    /// Last.fm refused the key with `fingerprint` (the sign-in's calls, or a scrobble's):
    /// it goes on the list, and Last.fm's sender stops if it uses it. `connected`: it was a
    /// connected key's (a scrobble's), not a sign-in's, which says it on the Settings card.
    pub fn refuse(
        &mut self,
        fingerprint: String,
        source: KeySource,
        connected: bool,
    ) -> KeyRefusal {
        if !self.refused.has(&fingerprint) {
            self.refused.keys.push(fingerprint.clone());
        }
        self.mark_sender(&fingerprint);
        let builtin = source == KeySource::Build;
        self.refused.save();
        KeyRefusal {
            builtin,
            tell: builtin && connected && !self.refused.told,
        }
    }

    /// Whether the window still has the built-in key's refusal to show: Last.fm's sender
    /// uses the built-in key, it's refused, and the window hasn't shown it.
    pub fn untold(&self) -> bool {
        !self.refused.told
            && self.lastfm.as_ref().is_some_and(|s| s.refused)
            && self
                .lastfm_key
                .as_ref()
                .is_some_and(|(_, source)| *source == KeySource::Build)
    }

    /// The window showed the built-in key's refusal: not again.
    pub fn told(&mut self) {
        if !std::mem::replace(&mut self.refused.told, true) {
            self.refused.save();
        }
    }

    /// The user saved `key` as their own: it's tried again, even if Last.fm refused it
    /// before (it may work again).
    pub fn forgive(&mut self, key: &str) {
        self.forgive_fingerprint(&fingerprint(key));
    }

    /// Last.fm took the key with `fp` again (a sign-in's call): off the list, and if it's
    /// the connected key's, its sender sends again. `true` when it was on the list.
    pub fn forgive_fingerprint(&mut self, fp: &str) -> bool {
        if !self.refused.has(fp) {
            return false;
        }
        self.refused.keys.retain(|k| k != fp);
        self.refused.save();
        let same = self.lastfm_key.as_ref().is_some_and(|(k, _)| k == fp);
        if let Some(sender) = self.lastfm.as_mut().filter(|_| same) {
            sender.refused = false;
        }
        true
    }

    /// The scrobbles waiting in Last.fm's queue while its key is refused; `None` when
    /// Last.fm's sender is off or its key isn't refused.
    pub fn lastfm_waiting(&self) -> Option<usize> {
        self.lastfm
            .as_ref()
            .filter(|s| s.refused)
            .map(|s| s.queue.len())
    }

    /// Last.fm refused featherplay's built-in key (the Settings card says so).
    pub fn builtin_refused(&self) -> bool {
        build_keys().is_some_and(|(key, _)| self.refused.has(&fingerprint(key)))
    }

    pub fn refused(&self) -> &Refused {
        &self.refused
    }

    /// Stops Last.fm's sender if its key is `fingerprint` and refused.
    fn mark_sender(&mut self, fingerprint: &str) {
        let same = self
            .lastfm_key
            .as_ref()
            .is_some_and(|(fp, _)| fp == fingerprint);
        if let Some(sender) = self.lastfm.as_mut()
            && same
            && self.refused.has(fingerprint)
            && !std::mem::replace(&mut sender.refused, true)
        {
            log!(
                "Last.fm: the API key is refused; {} scrobbles kept queued, no calls",
                sender.queue.len()
            );
        }
    }

    fn pending(&self, track: &Track, alt: &Alternates, timestamp: i64) -> Option<PendingScrobble> {
        // What a room's host wrote is never sent (`RoomSongs`).
        let meta = self.meta.filter(|_| track.video_type != VideoType::Room)?;
        PendingScrobble::from_track(track, alt, meta, timestamp)
    }

    fn senders(&self) -> impl Iterator<Item = &Sender> {
        self.lastfm.iter().chain(self.listenbrainz.iter())
    }
}

pub(crate) struct Connection {
    client: Client,
    /// Whose the session or token is, and its fingerprint.
    owner: Option<Owner>,
    login: String,
    key: Option<(String, KeySource)>,
}

impl Service {
    pub fn connect(self) -> Option<Connection> {
        match self {
            Self::Lastfm => lastfm_connection(),
            Self::ListenBrainz => listenbrainz_connection(),
        }
    }
}

pub(crate) fn connection_owner<E: std::fmt::Display>(
    secret: &str,
    kept: Result<Option<String>, E>,
) -> Option<Owner> {
    let kept = kept
        .inspect_err(|e| log!("reading whose scrobbling login it is failed: {e}"))
        .ok()?;
    Owner::of(Some(secret), kept.as_deref())
}

fn lastfm_connection() -> Option<Connection> {
    let Some(keys) = lastfm_keys() else {
        log!("Last.fm off: no API key (this build has none, and none was entered)");
        return None;
    };
    let Some(session) = get_secret(SecretKey::LastfmSession) else {
        log!("Last.fm off: not signed in");
        return None;
    };
    let (login, owner) = (
        fingerprint(&session),
        connection_owner(&session, read_secret(SecretKey::LastfmUser)),
    );
    let client = match LastFm::new(&keys.key, &keys.secret, Some(session)) {
        Ok(c) => c,
        Err(e) => {
            log!("Last.fm off: {e}");
            return None;
        }
    };
    Some(Connection {
        client: Client::Lastfm(Arc::new(client)),
        owner,
        login,
        key: Some((fingerprint(&keys.key), keys.source)),
    })
}

fn listenbrainz_connection() -> Option<Connection> {
    let Some(token) = get_secret(SecretKey::ListenbrainzToken).filter(|t| !t.trim().is_empty())
    else {
        log!("ListenBrainz off: no user token");
        return None;
    };
    let client = match ListenBrainz::new(&token) {
        Ok(c) => c,
        Err(e) => {
            log!("ListenBrainz off: {e}");
            return None;
        }
    };
    Some(Connection {
        client: Client::ListenBrainz(Arc::new(client)),
        owner: connection_owner(&token, read_secret(SecretKey::ListenbrainzUser)),
        login: fingerprint(&token),
        key: None,
    })
}

/// UTC Unix seconds.
fn unix(t: SystemTime) -> i64 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Whether a failed scrobble is worth queueing: everything but Last.fm's explicit refusals
/// of the request itself (invalid service, method, format, parameters or resource: 2 to 7,
/// and a bad signature: 13) and a scrobble no request can carry. Network trouble, an HTML
/// error page, a 429 or 5xx, Last.fm's "try again" codes (8, 11, 16, 29) and any code it
/// adds later keep the scrobble queued.
fn retryable(e: &LastFmError) -> bool {
    match e {
        LastFmError::Api { code, .. } => !matches!(code, 2..=7 | 13),
        LastFmError::MissingArtist | LastFmError::BatchTooLarge(_) => false,
        LastFmError::Http(_)
        | LastFmError::Status(_)
        | LastFmError::BadResponse(_)
        | LastFmError::NotSignedIn => true,
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// A stand-in Last.fm that refuses every key as Last.fm does today (HTTP 403, error
    /// 10); the count is the requests it got.
    fn refusing_server() -> (String, Arc<AtomicUsize>) {
        stub_server(
            "403 Forbidden",
            "application/json",
            r#"{"message":"Invalid API key - You must be granted a valid key by last.fm","error":10}"#,
        )
    }

    /// A stand-in Last.fm that answers every request with `status`, `kind` and `body`; the
    /// count is the requests it got.
    fn stub_server(
        status: &'static str,
        kind: &'static str,
        body: &'static str,
    ) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/2.0/", listener.local_addr().unwrap());
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = calls.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut length = 0;
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
                        break;
                    }
                    if let Some((name, value)) = h.split_once(':')
                        && name.eq_ignore_ascii_case("content-length")
                    {
                        length = value.trim().parse().unwrap_or(0);
                    }
                }
                let _ = reader.read_exact(&mut vec![0; length]);
                counted.fetch_add(1, Ordering::SeqCst);
                let mut stream = stream;
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (url, calls)
    }

    /// Scrobblers as `Scrobblers::new` makes them, with only Last.fm on, connected with
    /// `key` from `source` to `url`; the replies come on `rx`.
    fn connected(
        paths: &Paths,
        key: &str,
        source: KeySource,
        url: &str,
    ) -> (Scrobblers, std::sync::mpsc::Receiver<Sent>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let reply: Reply = Arc::new(move |sent| {
            let _ = tx.send(sent);
        });
        let client = LastFm::with_api_url(key, "secret", Some("session".into()), url).unwrap();
        let mut s = Scrobblers {
            refused: Refused::load(paths),
            ..Scrobblers::default()
        };
        s.set_options(&Settings::default());
        let mut sender = Sender::new(
            Service::Lastfm,
            paths.config.join("scrobble-queue.json"),
            reply,
            None,
            None,
        );
        sender.client = Some(Client::Lastfm(Arc::new(client)));
        sender.owner = Some(owner("someone"));
        s.lastfm = Some(sender);
        let fp = fingerprint(key);
        s.lastfm_key = Some((fp.clone(), source));
        s.mark_sender(&fp);
        (s, rx)
    }

    fn track(n: u32) -> Track {
        use featherplay_core::model::{ArtistRef, LikeStatus};
        Track {
            id: TrackId(format!("video{n}")),
            title: format!("Song {n}"),
            artists: vec![ArtistRef {
                id: None,
                name: "Artist".into(),
            }],
            album: None,
            duration: None,
            video_type: VideoType::Song,
            thumbnail: None,
            like: LikeStatus::Indifferent,
            like_known: false,
            episode: None,
            counterpart: None,
            explicit: false,
            library: None,
        }
    }

    fn queued(paths: &Paths) -> usize {
        load_queue(&paths.config.join("scrobble-queue.json")).len()
    }

    #[tokio::test]
    async fn a_refused_built_in_key_stops_its_calls_keeps_the_scrobbles_and_is_told_once() {
        let home = crate::test_home("lastfm-refused");
        let paths = Paths::from_home(&home);
        let (url, calls) = refusing_server();
        let (mut s, rx) = connected(&paths, "built-in", KeySource::Build, &url);

        s.scrobble(&track(1), SystemTime::now(), s.heard());
        let sent = tokio::task::spawn_blocking(move || {
            let sent = rx.recv().unwrap();
            (sent, rx)
        });
        let (sent, _rx) = sent.await.unwrap();
        let refusal = s.sent(sent);
        assert_eq!(
            refusal,
            Some(News::KeyRefused(KeyRefusal {
                builtin: true,
                tell: true
            }))
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(queued(&paths), 1, "the refused scrobble stays queued");

        // No more calls: a new scrobble queues, a flush sends nothing.
        s.scrobble(&track(2), SystemTime::now(), s.heard());
        s.flush();
        assert_eq!(queued(&paths), 2);
        assert!(s.untold());
        s.told();
        assert!(!s.untold());

        // After a restart the same key is known refused, and not asked again; the window
        // has shown it.
        let (mut again, _rx) = connected(&paths, "built-in", KeySource::Build, &url);
        again.flush();
        again.scrobble(&track(3), SystemTime::now(), again.heard());
        assert!(!again.untold());
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(queued(&paths), 3);
        let _ = std::fs::remove_dir_all(home);
    }

    #[tokio::test]
    async fn a_refused_key_on_now_playing_stops_further_calls() {
        let home = crate::test_home("lastfm-refused-np");
        let paths = Paths::from_home(&home);
        let (url, calls) = refusing_server();
        let (mut s, rx) = connected(&paths, "built-in-np", KeySource::Build, &url);

        s.now_playing(&track(1), Alternates::default());
        let (sent, _rx) = tokio::task::spawn_blocking(move || {
            let sent = rx.recv().unwrap();
            (sent, rx)
        })
        .await
        .unwrap();
        let refusal = s.sent(sent);
        assert_eq!(
            refusal,
            Some(News::KeyRefused(KeyRefusal {
                builtin: true,
                tell: true
            }))
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(queued(&paths), 0, "now playing is not queued");
        assert!(s.untold());

        // Subsequent calls stop immediately: now_playing is skipped and scrobble queues offline.
        s.now_playing(&track(2), Alternates::default());
        s.scrobble(&track(2), SystemTime::now(), s.heard());
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(queued(&paths), 1);
        let _ = std::fs::remove_dir_all(home);
    }

    /// The session was revoked on last.fm: the scrobble stays queued, nothing more is sent
    /// this run, and the Settings card hears it once.
    #[tokio::test]
    async fn an_ended_session_keeps_the_scrobbles_and_stops_the_calls() {
        let home = crate::test_home("lastfm-session-ended");
        let paths = Paths::from_home(&home);
        let (url, calls) = stub_server(
            "403 Forbidden",
            "application/json",
            r#"{"message":"Invalid session key - Please re-authenticate","error":9}"#,
        );
        let (mut s, rx) = connected(&paths, "k", KeySource::User, &url);

        s.scrobble(&track(1), SystemTime::now(), s.heard());
        let (sent, _rx) = tokio::task::spawn_blocking(move || (rx.recv().unwrap(), rx))
            .await
            .unwrap();
        assert_eq!(s.sent(sent), Some(News::SignedOut(Service::Lastfm)));
        assert!(s.signed_out(Service::Lastfm) && !s.signed_out(Service::ListenBrainz));
        assert_eq!(queued(&paths), 1);

        s.now_playing(&track(2), Alternates::default());
        s.scrobble(&track(2), SystemTime::now(), s.heard());
        s.flush();
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(queued(&paths), 2);
        assert!(!s.has_pending(), "no retries while signed out");
        assert!(s.lastfm_waiting().is_none(), "not a refused key");
        let _ = std::fs::remove_dir_all(home);
    }

    /// The scrobblers restart (a new key or token) while a queued batch is on its way: the
    /// new sender, loaded with that batch still queued, doesn't send it again, and the old
    /// request's reply takes it off the queue.
    #[tokio::test]
    async fn a_restart_during_a_flush_sends_the_batch_once() {
        let home = crate::test_home("lastfm-restart-flush");
        let paths = Paths::from_home(&home);
        let path = paths.config.join("scrobble-queue.json");
        let mut queue = OfflineQueue::default();
        for n in 0..3 {
            queue.push(pending(n));
        }
        save_queue(&queue, &path).unwrap();
        let (url, calls) = stub_server("200 OK", "application/json", r#"{"scrobbles":{}}"#);
        let (mut old, rx) = connected(&paths, "k", KeySource::User, &url);
        old.flush();
        let (sent, _rx) = tokio::task::spawn_blocking(move || (rx.recv().unwrap(), rx))
            .await
            .unwrap();
        assert_eq!(queued(&paths), 3, "on disk until its reply");

        let (mut ready, new_rx) = connected(&paths, "k", KeySource::User, &url);
        let fresh = ready.lastfm.take().unwrap();
        let settings = Settings {
            lastfm_enabled: true,
            ..Settings::default()
        };
        let start = |s: &mut Scrobblers| {
            s.begin(Service::Lastfm, &settings, &paths, fresh.reply.clone())
                .unwrap()
        };
        let stale = start(&mut old);
        old.scrobble(&track(7), SystemTime::now(), old.heard());
        old.now_playing(&track(8), Alternates::default());
        assert_eq!(queued(&paths), 3, "new listens wait for credentials");
        let current = start(&mut old);
        assert!(!old.finish(Service::Lastfm, stale, None));
        old.flush();
        assert_eq!(old.sent(sent), None);
        assert_eq!(queued(&paths), 0);
        let connection = Connection {
            client: fresh.client.unwrap(),
            owner: Some(owner("someone")),
            login: String::new(),
            key: ready.lastfm_key,
        };
        assert!(old.finish(Service::Lastfm, current, Some(connection)));
        old.flush();
        assert!(old.lastfm.as_ref().unwrap().flushing.is_none());
        assert!(new_rx.try_recv().is_err(), "sent again");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(queued(&paths), 0);
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn disabling_or_failing_to_unlock_still_settles_an_in_flight_batch() {
        let home = crate::test_home("lastfm-toggle-flush");
        let paths = Paths::from_home(&home);
        for reenable in [false, true] {
            let (mut services, _) = connected(&paths, "k", KeySource::User, "http://localhost/");
            let sender = services.lastfm.as_mut().unwrap();
            let reply = sender.reply.clone();
            let item = pending(1);
            sender.queue.push(item.clone());
            sender.save();
            sender.flushing = Some(sender.id);
            let sent = Sent {
                service: Service::Lastfm,
                sender: sender.id,
                batch: vec![item],
                result: Ok(()),
                flush: true,
            };
            let change = |s: &mut Scrobblers, enabled| {
                let settings = Settings {
                    lastfm_enabled: enabled,
                    ..Settings::default()
                };
                s.begin(Service::Lastfm, &settings, &paths, reply.clone())
            };
            assert!(change(&mut services, false).is_none());
            assert!(!services.is_on());
            services.scrobble(&track(9), SystemTime::now(), services.heard());
            if reenable {
                let id = change(&mut services, true).unwrap();
                assert!(!services.finish(Service::Lastfm, id, None));
                change(&mut services, true).unwrap();
                assert_eq!(
                    services.lastfm.as_ref().unwrap().flushing,
                    Some(sent.sender)
                );
            }
            assert_eq!(services.sent(sent), None);
            assert!(services.draining.is_empty());
            assert_eq!(queued(&paths), 0);
        }
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn only_a_matching_unlock_can_release_listens() {
        let home = crate::test_home("lastfm-unlock");
        let paths = Paths::from_home(&home);
        let (mut services, _) = connected(&paths, "k", KeySource::User, "http://localhost/");
        let ready = services.lastfm.take().unwrap();
        let settings = Settings {
            lastfm_enabled: true,
            ..Settings::default()
        };
        let begin = |services: &mut Scrobblers| {
            let id = services
                .begin(Service::Lastfm, &settings, &paths, ready.reply.clone())
                .unwrap();
            services.now_playing(&track(1), Alternates::default());
            services.scrobble(&track(1), SystemTime::now(), services.heard());
            assert!(services.lastfm.as_ref().unwrap().waiting_now.is_some());
            assert_eq!(queued(&paths), 0);
            id
        };
        let failed = begin(&mut services);
        assert!(!services.finish(Service::Lastfm, failed, None));
        let current = begin(&mut services);
        // A refused key releases the listen to the queue without a live call.
        let fp = fingerprint("k");
        services.refused.keys.push(fp.clone());
        let connection = Connection {
            client: ready.client.unwrap(),
            owner: Some(owner("someone")),
            login: String::new(),
            key: Some((fp, KeySource::User)),
        };
        assert!(services.finish(Service::Lastfm, current, Some(connection)));
        assert!(services.lastfm.as_ref().unwrap().waiting_now.is_none());
        assert_eq!(queued(&paths), 1);
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn a_new_user_key_is_tried_again_and_a_sign_in_refusal_is_not_told() {
        let home = crate::test_home("lastfm-forgive");
        let paths = Paths::from_home(&home);
        let mut s = Scrobblers {
            refused: Refused::load(&paths),
            ..Scrobblers::default()
        };
        // The sign-in's refusal: the Settings card says it, not the one-time message.
        let r = s.refuse(fingerprint("user-key"), KeySource::User, false);
        assert_eq!(
            r,
            KeyRefusal {
                builtin: false,
                tell: false
            }
        );
        let r = s.refuse(fingerprint("built-in"), KeySource::Build, false);
        assert!(r.builtin && !r.tell);
        assert!(Refused::load(&paths).has(&fingerprint("user-key")));

        // Saved again as the user's own: off the list; the
        // built-in key stays on it. The file has fingerprints only.
        s.forgive(" user-key ");
        assert!(
            !s.forgive_fingerprint(&fingerprint("user-key")),
            "already off"
        );
        let stored = Refused::load(&paths);
        assert!(!stored.has(&fingerprint("user-key")));
        assert!(stored.has(&fingerprint("built-in")));
        let file = std::fs::read_to_string(paths.config.join("lastfm-refused.json")).unwrap();
        assert!(
            !file.contains("user-key") && !file.contains("built-in"),
            "{file}"
        );
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn only_explicit_refusals_are_dropped() {
        let api = |code| LastFmError::Api {
            code,
            message: String::new(),
        };
        for code in [8, 9, 11, 16, 29, 99] {
            assert!(retryable(&api(code)), "code {code}");
        }
        for status in [429, 500, 502, 503, 504] {
            assert!(retryable(&LastFmError::Status(status)), "HTTP {status}");
        }
        assert!(retryable(&LastFmError::BadResponse("not JSON".into())));
        for code in [2, 6, 7, 13] {
            assert!(!retryable(&api(code)), "code {code}");
        }
        assert!(!retryable(&LastFmError::MissingArtist));
    }

    fn owner(user: &str) -> Owner {
        Owner {
            user: Some(user.into()),
            since: None,
        }
    }

    fn pending(n: i64) -> PendingScrobble {
        PendingScrobble {
            artist: "Artist".into(),
            track: format!("Song {n}"),
            album: None,
            timestamp: unix(SystemTime::now()) - 3600 + n,
            duration_s: Some(200),
            video_id: None,
            account: None,
        }
    }

    /// What waits is sent for the account that heard it: also after a restart, or once the
    /// same person connects again, and never for another one, whichever way that came. What
    /// has no name waits for the login after one that ended, and for no other.
    #[test]
    fn waiting_scrobbles_go_to_the_account_that_heard_them() {
        let settings = Settings {
            lastfm_enabled: true,
            listenbrainz_enabled: true,
            ..Settings::default()
        };
        for service in [Service::Lastfm, Service::ListenBrainz] {
            let home = crate::test_home("scrobbles-belong");
            let paths = Paths::from_home(&home);
            let path = paths.config.join(service.file());
            // A run connected as `user`, or as someone whose name isn't known.
            let run = |s: &mut Scrobblers, user: Option<&str>| {
                let id = s
                    .begin(service, &settings, &paths, Arc::new(|_| ()))
                    .unwrap();
                let connection = Connection {
                    client: match service {
                        Service::Lastfm => {
                            Client::Lastfm(Arc::new(LastFm::new("k", "s", None).unwrap()))
                        }
                        Service::ListenBrainz => {
                            Client::ListenBrainz(Arc::new(ListenBrainz::new("token").unwrap()))
                        }
                    },
                    owner: Some(Owner {
                        user: user.map(str::to_string),
                        since: None,
                    }),
                    login: format!("of {user:?}"),
                    key: None,
                };
                assert!(s.finish(service, id, Some(connection)));
                id
            };
            let start = |user| {
                let mut s = Scrobblers::default();
                let id = run(&mut s, user);
                (s, id)
            };
            let on_disk = || load_queue(&path).len();
            let queue = |names: &[Option<&str>], path: &Path| {
                let mut queue = OfflineQueue::default();
                for (n, name) in (0..).zip(names) {
                    let account = name.map(str::to_string);
                    queue.push(PendingScrobble {
                        account,
                        ..pending(n)
                    });
                }
                write_json(path, &queue).unwrap();
            };

            // An older version's file is the connected account's from now on.
            queue(&[None, None], &path);
            let (mut s, _) = start(Some("ada"));
            assert!(s.has_pending());
            s.signed_in(service, &paths, &owner("ada"));
            run(&mut s, Some("ada"));
            assert_eq!(on_disk(), 2, "{service:?}: ada connected again");
            // Another one connects, with a scrobble of ada's still on its way.
            let old = s.sender(service).unwrap().id;
            let bob = Owner::next(Some(owner("ada")), Some("bob".into()));
            s.signed_in(service, &paths, &bob);
            run(&mut s, Some("bob"));
            assert_eq!(on_disk(), 0, "{service:?}: bob connected");
            let failed = |sender, account: Option<&str>| Sent {
                service,
                sender,
                batch: vec![PendingScrobble {
                    account: account.map(str::to_string),
                    ..pending(9)
                }],
                result: Err((Fate::Retry, "offline".into())),
                flush: false,
            };
            s.sent(failed(old, Some("ada")));
            assert!(!s.has_pending() && on_disk() == 0);
            // A file that couldn't be read as bob connected, at the next start.
            queue(&[None], &path);
            let mut later = load_queue(&path);
            assert!(claim(&mut later, &bob, service) && later.is_empty());

            // The login was changed elsewhere, and what an earlier run kept beside is bob's.
            queue(&[Some("ada")], &path);
            queue(&[Some("bob")], &beside(&path));
            let (mut s, id) = start(None);
            assert!(!s.has_pending(), "until it's known whose it is");
            assert_eq!(on_disk(), 2);
            s.user_known(service, id, Some("bob".into()));
            assert!(s.has_pending());
            assert_eq!(on_disk(), 1);

            // Off: an older version's file with nobody connected; after a login that ended,
            // which nobody could be asked about; and an account whose name didn't come.
            for (before, user, waiting, left) in [
                (None, Some("ada"), None, 0),
                (Some(Owner::default()), Some("ada"), None, 1),
                (Some(owner("ada")), None, Some("ada"), 1),
            ] {
                queue(&[waiting], &path);
                let next = Owner::next(before.clone(), user.map(str::to_string));
                Scrobblers::default().signed_in(service, &paths, &next);
                assert_eq!(on_disk(), left, "{service:?}: {before:?}, then {user:?}");
            }

            // A live one fails after the name came and the scrobbler started again.
            write_json(&path, &OfflineQueue::default()).unwrap();
            let (mut s, old) = start(None);
            s.user_known(service, old, Some("ada".into()));
            run(&mut s, Some("ada"));
            s.sent(failed(old, None));
            assert_eq!(on_disk(), 1, "{service:?}: the same login's");
            let _ = std::fs::remove_dir_all(home);
        }
    }

    /// Last.fm down behind a maintenance page (HTML, HTTP 503): the queue keeps every
    /// scrobble, in order, and one failed batch doesn't start the next at once.
    #[tokio::test]
    async fn a_maintenance_page_keeps_the_whole_queue_and_sends_one_batch() {
        let home = crate::test_home("lastfm-503");
        let paths = Paths::from_home(&home);
        let path = paths.config.join("scrobble-queue.json");
        let mut queue = OfflineQueue::default();
        for n in 0..120 {
            queue.push(pending(n));
        }
        save_queue(&queue, &path).unwrap();
        let (url, calls) = stub_server(
            "503 Service Unavailable",
            "text/html",
            "<html><body>Down for maintenance</body></html>",
        );
        let (mut s, rx) = connected(&paths, "k", KeySource::User, &url);

        s.flush();
        let (sent, rx) = tokio::task::spawn_blocking(move || (rx.recv().unwrap(), rx))
            .await
            .unwrap();
        assert!(matches!(sent.result, Err((Fate::Retry, _))));
        assert_eq!(s.sent(sent), None);
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert!(rx.try_recv().is_err(), "a second batch went out at once");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let mut kept = load_queue(&path);
        assert_eq!(kept.len(), 120);
        let first = kept.take_batch(unix(SystemTime::now()));
        assert_eq!(
            first[0].track, "Song 0",
            "the failed batch went to the back"
        );
        assert!(s.has_pending());
        let _ = std::fs::remove_dir_all(home);
    }

    /// A queue whose file another program holds goes beside it, and the next start has both,
    /// each scrobble once.
    #[cfg(windows)]
    #[test]
    fn a_queue_another_program_holds_is_kept_beside_and_joined_at_the_next_start() {
        let home = crate::test_home("queue-held");
        // Built once: they hold the time of now, which goes on.
        let songs = [0, 1, 2].map(pending);
        let path = home.join("scrobble-queue.json");
        let held = std::os::windows::fs::OpenOptionsExt::share_mode(
            std::fs::OpenOptions::new().write(true).create_new(true),
            0,
        )
        .open(&path)
        .unwrap();
        let mut queue = load_queue(&path);
        assert!(queue.is_empty() && is_held(&path));
        queue.push(songs[1].clone());
        queue.push(songs[2].clone());
        save_queue(&queue, &path).unwrap();
        drop(held);
        assert_eq!(std::fs::read(&path).unwrap(), b"", "left alone");

        let next = home.join("next").join("scrobble-queue.json");
        let mut before = OfflineQueue::default();
        before.push(songs[0].clone());
        before.push(songs[1].clone());
        write_json(&next, &before).unwrap();
        std::fs::copy(beside(&path), beside(&next)).unwrap();
        let mut both = load_queue(&next);
        save_queue(&both, &next).unwrap();
        assert!(!beside(&next).exists());
        assert_eq!(load_queue(&next).len(), 3);
        assert_eq!(both.take_batch_any_age(), songs);
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn user_keys_win_over_the_build_keys_only_as_a_pair() {
        let some = |s: &str| Some(s.to_string());
        let build = Some(("build-key", "build-secret"));

        let user = pick_keys(some("user-key"), some("user-secret"), build).unwrap();
        assert_eq!(user.source, KeySource::User);
        assert_eq!(
            (user.key.as_str(), user.secret.as_str()),
            ("user-key", "user-secret")
        );

        // Half a pair, or blanks, fall back to the build's keys.
        for (k, s) in [
            (some("user-key"), None),
            (None, some("user-secret")),
            (some("  "), some("user-secret")),
            (None, None),
        ] {
            let picked = pick_keys(k, s, build).unwrap();
            assert_eq!(picked.source, KeySource::Build);
            assert_eq!(picked.key, "build-key");
        }

        // A build without keys works with the user's, and has none otherwise.
        assert_eq!(
            pick_keys(some(" user-key "), some("user-secret"), None)
                .unwrap()
                .key,
            "user-key"
        );
        assert!(pick_keys(some("user-key"), None, None).is_none());
    }

    #[test]
    fn keys_debug_hides_the_values() {
        let k = pick_keys(Some("kkkk".into()), Some("ssss".into()), None).unwrap();
        let shown = format!("{k:?}");
        assert!(!shown.contains("kkkk") && !shown.contains("ssss"));
    }

    #[test]
    fn has_pending_tracks_retryable_queue_and_ignores_refused_key() {
        let home = crate::test_home("scrobbler-pending");
        let paths = Paths::from_home(&home);
        let (mut s, _rx) = connected(&paths, "k", KeySource::User, "http://127.0.0.1:9/2.0/");
        assert!(!s.has_pending(), "empty queue");

        let pending = PendingScrobble {
            artist: "Artist".into(),
            track: "Song".into(),
            album: None,
            timestamp: 1_800_000_000,
            duration_s: Some(200),
            video_id: Some("vid1".into()),
            account: None,
        };
        let sender = s.lastfm.as_ref().unwrap().id;
        s.sent(Sent {
            service: Service::Lastfm,
            sender,
            batch: vec![pending],
            result: Err((Fate::Retry, "network down".into())),
            flush: false,
        });
        assert!(s.has_pending(), "queued after retryable failure");

        // Refusing the active key stops retries, so the 5-min timer stays gated off.
        s.refuse(fingerprint("k"), KeySource::User, true);
        assert!(!s.has_pending(), "refused key does not schedule retries");

        // Connect found the key working again: the queue is sent again.
        assert!(s.forgive_fingerprint(&fingerprint("k")));
        assert!(s.has_pending() && s.lastfm_waiting().is_none());
        let _ = std::fs::remove_dir_all(home);
    }

    /// After a disconnect, a song that started before connecting and reaches its scrobble
    /// while the credential store is still unlocking is kept for the connecting account, and
    /// still dropped if a different account finishes unlocking.
    #[test]
    fn a_song_scrobbled_while_connecting_after_disconnect_is_kept_for_that_account() {
        let settings = Settings {
            lastfm_enabled: true,
            listenbrainz_enabled: true,
            ..Settings::default()
        };
        let connect = |service: Service, user: &str, since: Option<i64>| Connection {
            client: match service {
                Service::Lastfm => Client::Lastfm(Arc::new(LastFm::new("k", "s", None).unwrap())),
                Service::ListenBrainz => {
                    Client::ListenBrainz(Arc::new(ListenBrainz::new("token").unwrap()))
                }
            },
            owner: Some(Owner {
                user: Some(user.into()),
                since,
            }),
            login: format!("of {user}"),
            key: None,
        };
        for service in [Service::Lastfm, Service::ListenBrainz] {
            let home = crate::test_home("scrobbler-connecting");
            let paths = Paths::from_home(&home);
            let path = paths.config.join(service.file());
            let mut s = Scrobblers::default();
            s.set_options(&settings);
            let ada = Owner::next(None, Some("ada".into()));
            let started = SystemTime::now() - std::time::Duration::from_secs(60);
            let mut song = track(1);
            song.duration = Some(std::time::Duration::from_secs(200));

            // Same account finishes unlocking: the song is kept for ada.
            s.signed_in(service, &paths, &ada);
            let id = s
                .begin(service, &settings, &paths, Arc::new(|_| ()))
                .unwrap();
            let heard = s.heard();
            s.scrobble(&song, started, heard);
            assert!(s.finish(service, id, Some(connect(service, "ada", ada.since))));
            let kept = load_queue(&path);
            assert_eq!(kept.len(), 1, "{service:?}: ada's song kept");

            // Different account finishes unlocking instead: ada's song is dropped.
            let mut s2 = Scrobblers::default();
            s2.set_options(&settings);
            s2.signed_in(service, &paths, &ada);
            let id2 = s2
                .begin(service, &settings, &paths, Arc::new(|_| ()))
                .unwrap();
            let heard2 = s2.heard();
            s2.scrobble(&song, started, heard2);
            let bob = Owner::next(Some(ada.clone()), Some("bob".into()));
            assert!(s2.finish(service, id2, Some(connect(service, "bob", bob.since))));
            assert!(
                load_queue(&path).is_empty(),
                "{service:?}: never sent to bob"
            );
            let _ = std::fs::remove_dir_all(home);
        }
    }

    /// Reconnecting while another program holds the queue file must not mark the file held
    /// for the rest of the run when a live sender already holds the queue in memory.
    #[cfg(windows)]
    #[test]
    fn reconnecting_while_the_queue_file_is_held_does_not_resend_sent_scrobbles() {
        let settings = Settings {
            lastfm_enabled: true,
            ..Settings::default()
        };
        let home = crate::test_home("scrobbler-held-reconnect");
        let paths = Paths::from_home(&home);
        let path = paths.config.join(Service::Lastfm.file());
        let mut initial = OfflineQueue::default();
        let entry = PendingScrobble {
            account: Some("ada".into()),
            ..pending(1)
        };
        initial.push(entry.clone());
        write_json(&path, &initial).unwrap();

        let mut s = Scrobblers::default();
        let id = s
            .begin(Service::Lastfm, &settings, &paths, Arc::new(|_| ()))
            .unwrap();
        let conn = Connection {
            client: Client::Lastfm(Arc::new(LastFm::new("k", "s", None).unwrap())),
            owner: Some(owner("ada")),
            login: "ada-login".into(),
            key: None,
        };
        assert!(s.finish(Service::Lastfm, id, Some(conn)));
        assert!(!is_held(&path));

        // Another program holds the queue file while ada reconnects.
        let held = std::os::windows::fs::OpenOptionsExt::share_mode(
            std::fs::OpenOptions::new().read(true).write(true),
            0,
        )
        .open(&path)
        .unwrap();
        s.signed_in(Service::Lastfm, &paths, &owner("ada"));
        drop(held);
        assert!(
            !is_held(&path),
            "reconnecting with a live sender must not mark the queue file held"
        );

        // The batch is sent and saved; the main queue file itself must be empty for the next start.
        s.sent(Sent {
            service: Service::Lastfm,
            sender: id,
            batch: vec![entry],
            result: Ok(()),
            flush: true,
        });
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[]",
            "sent scrobble must not remain in the main queue file"
        );
        assert!(load_queue(&path).is_empty());
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn needs_user_is_true_only_when_named_scrobbles_wait_on_an_unknown_owner() {
        let home = crate::test_home("scrobbler-needs-user");
        let paths = Paths::from_home(&home);
        let path = paths.config.join(Service::Lastfm.file());
        let mut s = Scrobblers::default();
        s.connect_with_owner(
            &paths,
            "http://127.0.0.1:9/2.0/",
            Some(Owner::default()),
            Arc::new(|_| ()),
        );
        assert!(!s.needs_user(), "empty queue does not wake the flush timer");

        let mut named = OfflineQueue::default();
        named.push(PendingScrobble {
            account: Some("ada".into()),
            ..pending(1)
        });
        write_json(&path, &named).unwrap();
        let mut s = Scrobblers::default();
        let id = s.connect_with_owner(
            &paths,
            "http://127.0.0.1:9/2.0/",
            Some(Owner::default()),
            Arc::new(|_| ()),
        );
        assert!(!s.has_pending());
        assert!(s.needs_user());

        s.user_known(Service::Lastfm, id, Some("ada".into()));
        assert!(!s.needs_user());
        assert!(s.has_pending());
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn unreadable_owner_secret_does_not_claim_nameless_scrobbles() {
        let settings = Settings {
            lastfm_enabled: true,
            listenbrainz_enabled: true,
            ..Settings::default()
        };
        for service in [Service::Lastfm, Service::ListenBrainz] {
            let home = crate::test_home("unreadable-owner");
            let paths = Paths::from_home(&home);
            let path = paths.config.join(service.file());
            let mut queue = OfflineQueue::default();
            queue.push(pending(1));
            write_json(&path, &queue).unwrap();
            let saved = std::fs::read(&path).unwrap();
            let mut s = Scrobblers::default();
            let id = s
                .begin(service, &settings, &paths, Arc::new(|_| ()))
                .unwrap();
            let connection = Connection {
                client: match service {
                    Service::Lastfm => {
                        Client::Lastfm(Arc::new(LastFm::new("k", "s", None).unwrap()))
                    }
                    Service::ListenBrainz => {
                        Client::ListenBrainz(Arc::new(ListenBrainz::new("token").unwrap()))
                    }
                },
                owner: connection_owner("session", Err("store unavailable")),
                login: fingerprint("session"),
                key: None,
            };
            assert!(s.finish(service, id, Some(connection)));
            assert_eq!(
                load_queue(&path).len(),
                1,
                "an unreadable owner is not a new account"
            );
            assert!(!s.has_pending() && s.needs_user());
            s.flush();
            assert!(s.user_known(service, id, Some("ada".into())).is_none());
            assert_eq!(std::fs::read(&path).unwrap(), saved);
            assert!(s.ask_user(service).is_none());
            assert_eq!(s.retry_owner(service), Some((id, fingerprint("session"))));
            assert!(s.retry_owner(service).is_none());
            assert!(!s.owner_read(service, id, None));
            assert_eq!(std::fs::read(&path).unwrap(), saved);
            assert!(s.retry_owner(service).is_some());
            assert!(!s.owner_read(service, id + 1, Some(owner("bob"))));
            assert!(s.owner_read(service, id, Some(owner("ada"))));
            assert!(s.has_pending() && !s.needs_user());
            assert_eq!(
                load_queue(&path).peek_batch_any_age()[0].account.as_deref(),
                Some("ada")
            );
        }
    }

    #[test]
    fn only_a_missing_record_means_a_legacy_login() {
        let read = |kept| connection_owner("session", Ok::<_, &str>(kept));
        assert_eq!(read(None), Some(Owner::default()));
        let ada = owner("ada");
        assert_eq!(read(Some(ada.kept(Some("other")))), None);
        assert_eq!(
            read(Some(format!("{}@invalid ada", fingerprint("session")))),
            None
        );
        assert_eq!(read(Some(ada.kept(Some("session")))), Some(ada));
    }

    proptest::proptest! {
        #[test]
        fn owner_roundtrips_rejects_mismatched_secrets_and_never_panics(
            secret in proptest::option::of("[^\\s].{0,32}"),
            other_secret in proptest::option::of("[^\\s].{0,32}"),
            user in proptest::option::of(".{1,40}"),
            since in proptest::option::of(proptest::num::i64::ANY),
            raw_secret in proptest::option::of(proptest::arbitrary::any::<String>()),
            raw_kept in proptest::option::of(proptest::arbitrary::any::<String>()),
            raw_refused in proptest::collection::vec(proptest::num::u8::ANY, 0..256),
        ) {
            let owner = Owner { user, since };
            let kept = owner.kept(secret.as_deref());
            proptest::prop_assert_eq!(Owner::of(secret.as_deref(), Some(&kept)), Some(owner));

            let same_fp = other_secret.as_deref().map(fingerprint)
                == secret.as_deref().map(fingerprint);
            if !same_fp {
                proptest::prop_assert_eq!(Owner::of(other_secret.as_deref(), Some(&kept)), None);
            }

            let _ = Owner::of(raw_secret.as_deref(), raw_kept.as_deref());
            let _ = serde_json::from_slice::<Refused>(&raw_refused);
        }
    }
}
