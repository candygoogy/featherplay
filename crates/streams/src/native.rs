//! Resolves a stream with one InnerTube `player` request made from Rust instead of a
//! yt-dlp run. A yt-dlp run takes ~2.6 s: 0.6 s to start, the embed page, the player JS,
//! the player API, 0.6 s to parse the whole player in deno, 0.35 s to exit.
//!
//! - The embed page gives the visitor data, the embedded client's version and host flags,
//!   and the player's version. They're kept in `{home}/resolver/state.json` and fetched
//!   again after `REFRESH_AFTER`, in the background, after a resolve that used the old ones.
//! - Each player variant is downloaded and preprocessed once, with yt-dlp's EJS solver
//!   scripts (`ejs/`) in QuickJS (`js`), into `{home}/resolver/players/{id}-{variant}.js`: the cached
//!   transform, with its bytecode beside it. The last `KEEP_PLAYERS` are kept.
//!   Preprocessing takes seconds, so it never sits in front of a client that needs no
//!   player (visionOS): a page that names a new player is answered with an older one while
//!   the new one is made in the background, a first run starts making its player at startup
//!   (`prepare`), and with no player of the page's variant at all, only a client that needs
//!   one waits for it (`Inner::player_for`).
//! - A resolve asks the clients of `clients::ORDER` one after the other, with the kept
//!   page's visitor. It asks visionOS first. Only the bare "This video is not available"
//!   refusal adds IOS_PRODUCER before the TV and embedded clients. Both app clients
//!   supply direct URLs without an ad gate. It skips a client that's off
//!   (`crate::health`: refused URLs, failing answers, answers without URLs) and checks the
//!   URL of one on probation before it hands it over (`Inner::checked`). An age check ends
//!   the resolve at once (no anonymous client plays the song), and a bot check from any
//!   client is what the resolve answers when none gives a stream.
//! - A client that needs the player loads it in QuickJS on a thread of its own (~20 ms
//!   from the bytecode) while the player API request runs, and hands it the `n` and `sig`
//!   challenges once the answer is in (~1 ms).
//!
//! `YtDlpResolver` falls back to yt-dlp on any error here.

mod clients;
mod embed;
mod players;
mod request;
/// A one-thread HTTP/1.1 server for tests: answers each request with
/// `route(method, path, body)` and logs `"METHOD path"` of each.
#[cfg(test)]
pub(crate) mod test_server;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use featherplay_core::model::MAX_ANSWER;
use featherplay_core::sync::LockExt;
use serde_json::Value;

use crate::chain::{Check, Probed, Reach};
use crate::health::Clients;
use crate::js::{self, Solver};
use crate::{Preprocessor, Quality, ResolvedStream, SignedPlayer, Via};
use clients::{Ads, Client, Sts};
use embed::parse_embed_page;
pub(crate) use players::write_atomic;
use players::{PlayerKey, PreprocessError, install, installed, newest, player_sts, warm};
pub(crate) use request::Answers;
use request::finish;
#[cfg(test)]
pub(crate) use request::parse_player_response;

const ORIGIN: &str = "https://www.youtube.com";
/// yt-dlp's (2026.10.26), for an embed page that has none.
const CLIENT_VERSION: &str = "2.20260708.00.00";
/// yt-dlp's for the embedded client, and the embed page's.
const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/15.5 Safari/605.1.15,gzip(gfe)";
/// The page the player is "embedded" in: any page outside YouTube (yt-dlp's choice).
const EMBED_URL: &str = "https://www.reddit.com/";
/// The visionOS client's name, as its URLs' `c=` (`clients::VISIONOS`).
pub(crate) const VISIONOS: &str = clients::VISIONOS.name;
/// The embedded client's name, as its URLs' `c=` (`clients::EMBEDDED`).
pub(crate) const EMBEDDED: &str = clients::EMBEDDED.name;
const REFRESH_AFTER: Duration = Duration::from_secs(12 * 3600);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30);
/// When the process preprocessing a player is killed. Its own limit (`js`, 60 s) ends it
/// first and says why; this is for one that hangs.
const PREPROCESS_TIMEOUT: Duration = Duration::from_secs(75);
const KEEP_PLAYERS: usize = 3;
/// A temporary file in the players' folder this old belongs to no save still running.
const STRAY_AFTER: Duration = Duration::from_secs(600);
/// After this many failures in a row to get an embed page (the step's own, not a client's:
/// `crate::health` keeps those), resolves go straight to yt-dlp for `OFF_FOR`, and then one
/// failure turns it off again. The same count and wait apply per player key when
/// downloading or preprocessing that player keeps failing transiently (visionOS, which
/// needs no player, and yt-dlp stay unaffected).
const MAX_FAILURES: u32 = 3;
const OFF_FOR: Duration = Duration::from_secs(5 * 60);
/// Player keys kept in `Health::install_failures` at most.
const INSTALL_BACKOFF_KEPT: usize = 16;
/// How often the solver may not answer for one player before it counts as one that can't
/// be solved: each time holds a resolve up to its watchdog (`Solver::solve`, ~30 s).
const SOLVER_TIMEOUTS: u32 = 2;

/// Why a native resolve didn't give a stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NativeError {
    /// The client won't give this video (not embeddable, sign-in, none of the formats
    /// wanted): yt-dlp's embedded run would fail the same way, so its default clients go
    /// next.
    Skip(String),
    /// Something on our side failed, or YouTube answered with an error: yt-dlp gets the
    /// whole resolve.
    Failed(String),
    /// A request got no answer (DNS, connect, a timeout, a cut connection): as `Failed`, and
    /// the chain asks again beside yt-dlp (`Chain::native_again`), as such blips pass in
    /// seconds.
    Network(String),
    /// The format wanted came without a URL (a SABR-only answer). yt-dlp gets the whole
    /// resolve, as for `Failed`; the same song tends to get such answers again.
    NoUrl(String),
    /// visionOS and another client both refused the song. Keep visionOS's words.
    NotAvailable(String),
}

impl NativeError {
    pub(crate) fn rate_limit(&self) -> Option<&str> {
        match self {
            Self::Failed(m) | Self::Network(m) if crate::rate_limited(&m.to_ascii_lowercase()) => {
                Some(m)
            }
            _ => None,
        }
    }
}

impl std::fmt::Display for NativeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Skip(m) => write!(f, "not with this client: {m}"),
            Self::Failed(m) | Self::Network(m) | Self::NoUrl(m) => {
                write!(f, "native resolve failed: {m}")
            }
            Self::NotAvailable(m) => write!(f, "not available to visionOS nor the others: {m}"),
        }
    }
}

fn failed(m: impl std::fmt::Display) -> NativeError {
    NativeError::Failed(m.to_string())
}

/// An answer's text, read no further than any real one goes (`MAX_ANSWER`).
async fn read_body(mut answer: reqwest::Response, what: &str) -> Result<String, NativeError> {
    let mut body = Vec::new();
    while let Some(piece) = answer
        .chunk()
        .await
        .map_err(|e| network(format!("{what} body: {e}")))?
    {
        if body.len() + piece.len() > MAX_ANSWER {
            return Err(failed(format!("{what}: the answer is too large")));
        }
        body.extend_from_slice(&piece);
    }
    Ok(String::from_utf8(body)
        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

fn network(m: impl std::fmt::Display) -> NativeError {
    NativeError::Network(m.to_string())
}

/// What the embed page tells about the embedded client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EmbedConfig {
    pub client_version: String,
    pub visitor_data: Option<String>,
    /// `encryptedHostFlags`, which the embedded player sends in its playback context.
    pub host_flags: Option<String>,
    /// The player version on the page and the variant to request for it.
    player: PlayerKey,
}

/// A player preprocessed by EJS, on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Player {
    key: PlayerKey,
    /// `signatureTimestamp`: the `sig` challenges the server sends are made for this player.
    pub sts: u64,
    pub path: PathBuf,
}

#[derive(Clone, Debug)]
struct Ready {
    config: EmbedConfig,
    /// Usually `config.player`; an older one while the new one is being preprocessed, or
    /// when it couldn't be; none while the first one of the page's variant is.
    player: Option<Player>,
    fetched: SystemTime,
    /// Which page this is in this run (`Inner::pages`): a newer one has a higher number.
    page: u64,
}

/// The `n`/`sig` resolve's fields before the challenges are answered.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pending {
    pub hls: Option<String>,
    /// The format picked: the first one wanted that the answer has.
    pub itag: u32,
    /// The format's URL, with the `n` challenge in it and no signature yet.
    pub url: String,
    pub n: Option<String>,
    /// The query parameter the signature goes in, and the `s` challenge.
    pub sig: Option<(String, String)>,
    pub mime: String,
    pub bitrate_kbps: u32,
    pub content_length: Option<u64>,
    pub duration: Option<Duration>,
    pub video_title: Option<String>,
    pub first_tag: Option<String>,
    pub loudness_db: Option<f32>,
    /// How long the URL is refused for (HTTP 403) after the answer: the ads before the
    /// song, until each could be skipped.
    pub gate: Option<Duration>,
}

pub(crate) struct NativeResolver {
    inner: Arc<Inner>,
}

struct Inner {
    /// Made again when "Look up YouTube directly" changes: it keeps its connections open
    /// with no idle timeout, and one to the old route would go on being used.
    http: featherplay_proxy::Fresh,
    /// `{home}/resolver`
    dir: PathBuf,
    base: String,
    preprocessor: Preprocessor,
    /// The players being installed in the background, so each is installed once at a time.
    installing: Mutex<HashSet<PlayerKey>>,
    /// Held across an install, so a resolve that needs the player being installed in the
    /// background waits for that install instead of making it again.
    install: tokio::sync::Mutex<()>,
    state: tokio::sync::Mutex<Option<Ready>>,
    /// The page to drop from `state` before the next resolve (a URL was refused, or the
    /// request failed).
    forget: Mutex<Option<Forget>>,
    /// The last page number given (`Ready::page`).
    pages: AtomicU64,
    refreshing: AtomicBool,
    health: Mutex<Health>,
    /// Each client's health, shared with the yt-dlp steps (`YtDlpResolver`).
    clients: Arc<Clients>,
    /// The clients a resolve asks, in order (`clients::ORDER`).
    order: &'static [&'static Client],
    /// What the checks answer in tests: a URL is https, which the test server isn't.
    #[cfg(test)]
    check_as: Mutex<Option<Check>>,
}

/// Which kept page the next resolve drops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Forget {
    /// Whichever is kept: a URL it gave was refused.
    Any,
    /// This page (`Ready::page`) or an older one: an answer from it failed. Resolves at
    /// once from one page fail one after the other, and the first may have kept a fresh
    /// page meanwhile.
    Page(u64),
}

/// Transient install-failure backoff for one player key (`Health::install_failures`).
#[derive(Clone, Copy, Default)]
struct InstallBackoff {
    failures: u32,
    off_until: Option<Instant>,
}

/// The native step's own health; each client's is `crate::health`'s.
#[derive(Default)]
struct Health {
    /// Failures in a row to get an embed page.
    failures: u32,
    off_until: Option<Instant>,
    /// Transient install failures per player key (download, missing sts, interrupted
    /// preprocess): bounded to `OFF_FOR`, cleared on success or route change.
    install_failures: HashMap<PlayerKey, InstallBackoff>,
    /// Players whose challenges couldn't be solved, and why.
    bad: HashMap<PlayerKey, String>,
    /// How often the solver didn't answer for each player (`solve_failed`).
    solver_timeouts: HashMap<PlayerKey, u32>,
}

/// A direct file has no ad gate to wait out after a first-byte refusal.
pub(crate) fn direct_client(name: &str) -> bool {
    clients::ORDER
        .iter()
        .any(|c| c.name == name && c.sts == Sts::None)
}

/// Whether a client's answer without a stream is the song's doing rather than the client's:
/// made for kids, no such format, DRM, an age check, or "This video is unavailable" (for
/// one song: `Clients::answered`). A sign-in it asks for otherwise ("confirm you're
/// not a bot") is the client's.
pub(crate) fn song_not_client(e: &NativeError) -> bool {
    match e {
        NativeError::Skip(m) => {
            !m.starts_with("LOGIN_REQUIRED")
                || m.contains("your age")
                || m.contains("inappropriate")
        }
        NativeError::Failed(m) => m.starts_with("ERROR:"),
        NativeError::Network(_) | NativeError::NoUrl(_) => false,
        NativeError::NotAvailable(_) => true,
    }
}

/// The bare visionOS refusal for kids' songs. A longer reason can name a region.
const VISIONOS_REFUSAL: &str = "this video is not available";
/// YouTube's own reasons, the same for every client and yt-dlp: blocked in this country, or
/// an upload it hasn't finished.
pub(crate) const SONG_REFUSALS: [&str; 2] = ["available in your country", "processing this video"];
/// A song for Premium members. No client plays it without an account, nor does yt-dlp.
const MEMBERS: &str = "music premium members";
/// How the embedded client refuses the same songs: "Video unavailable". It says so of a
/// video that can't be embedded too, so it counts only after visionOS's refusal.
const EMBED_REFUSAL: &[&str] = &["not available", "unavailable"];

/// The answer (`m`: its words) that ends the search, as no other client here plays the song.
fn needs_account(e: &NativeError, m: &str) -> Option<NativeError> {
    if crate::chain::age_check(e).is_some() {
        return Some(e.clone());
    }
    let members = m.to_ascii_lowercase().contains(MEMBERS);
    members.then(|| NativeError::NotAvailable(m.to_owned()))
}

/// Whether `e` is an `UNPLAYABLE` answer whose reason has one of `words` (lower case) or
/// `SONG_REFUSALS`.
fn unplayable(e: &NativeError, words: &[&str]) -> bool {
    let NativeError::Skip(m) = e else {
        return false;
    };
    let low = m.to_ascii_lowercase();
    let mut words = words.iter().chain(&SONG_REFUSALS);
    low.starts_with("unplayable") && words.any(|w| low.contains(w))
}

impl Health {
    /// `player`'s solve failed with `e`: it can't be solved (`bad`) when its challenges
    /// threw or ran past the solver's own limit, or when the solver didn't answer for it
    /// `SOLVER_TIMEOUTS` times (once may be a busy machine). A solver that stopped (its
    /// thread couldn't start) says nothing of the player.
    fn solve_failed(&mut self, player: &PlayerKey, e: &str) {
        let bad = match e {
            js::STOPPED => false,
            js::TIMED_OUT => {
                let n = self.solver_timeouts.entry(player.clone()).or_default();
                *n += 1;
                *n >= SOLVER_TIMEOUTS
            }
            _ => true,
        };
        if bad {
            self.bad.insert(player.clone(), e.to_string());
        }
    }

    /// Whether `player`'s install is backed off at `now`.
    fn install_off(&self, player: &PlayerKey, now: Instant) -> bool {
        self.install_failures
            .get(player)
            .and_then(|b| b.off_until)
            .is_some_and(|until| now < until)
    }

    /// `player`'s install failed transiently at `now`: after `MAX_FAILURES` in a row, back
    /// off for `OFF_FOR`, then one failure after that backs off again. Bounded to
    /// `INSTALL_BACKOFF_KEPT` keys.
    fn install_failed(&mut self, player: &PlayerKey, now: Instant) {
        if !self.install_failures.contains_key(player)
            && self.install_failures.len() >= INSTALL_BACKOFF_KEPT
        {
            self.install_failures
                .retain(|_, b| b.off_until.is_some_and(|t| now < t));
            if self.install_failures.len() >= INSTALL_BACKOFF_KEPT
                && let Some(evict) = self
                    .install_failures
                    .iter()
                    .min_by_key(|(_, b)| (b.off_until, b.failures))
                    .map(|(k, _)| k.clone())
            {
                self.install_failures.remove(&evict);
            }
        }
        let b = self.install_failures.entry(player.clone()).or_default();
        b.failures += 1;
        if b.failures >= MAX_FAILURES {
            b.failures = MAX_FAILURES - 1;
            b.off_until = Some(now + OFF_FOR);
        }
    }

    /// `player` installed (or was marked permanently unsolvable): clear its transient
    /// install backoff.
    fn install_cleared(&mut self, player: &PlayerKey) {
        self.install_failures.remove(player);
    }
}

impl NativeResolver {
    // A fresh embed page, isolated from the song cache, player installation
    // and client failure counters. Radio never falls through to a sidecar.
    pub(crate) async fn station(
        &self,
        video: &str,
    ) -> Result<reqwest::Url, featherplay_core::live::LiveState> {
        use featherplay_core::live::LiveState::{Offline, Unavailable};
        let inner = &self.inner;
        let client = &clients::VISIONOS;
        if !inner.clients.on(client.name)
            || video.len() != 11
            || !video
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(Unavailable);
        }
        let classify = |e| match e {
            NativeError::Network(_) => Offline,
            _ => Unavailable,
        };
        let page = inner
            .get_text(
                &format!("{}/embed/{video}?html5=1", inner.base),
                Some(EMBED_URL),
                REQUEST_TIMEOUT,
            )
            .await
            .map_err(classify)?;
        let config = parse_embed_page(&page)
            .filter(|p| p.visitor_data.is_some())
            .ok_or(Unavailable)?;
        let body = inner
            .post_player(
                &client.body(video, &config, None),
                &client.headers(&config),
                client.timeout,
            )
            .await
            .map_err(classify)?;
        let url = request::station(&body, video)?;
        inner
            .clients
            .usable(url.as_str())
            .then_some(url)
            .ok_or(Unavailable)
    }

    /// `dir`: where the state and the players go (`{home}/resolver`). `None` when no HTTP
    /// client can be built (then yt-dlp does every resolve).
    /// `clients`: the clients' health, shared with the yt-dlp steps.
    pub(crate) fn new(dir: PathBuf, clients: Arc<Clients>) -> Option<Self> {
        Self::with_clients(dir, ORIGIN, clients)
    }

    /// `base`: `https://www.youtube.com`, or a test server. The clients' health is kept in
    /// `{dir}/health.json`.
    #[cfg(test)]
    pub(crate) fn with_dirs(dir: PathBuf, base: &str) -> Option<Self> {
        let clients = Arc::new(Clients::load(Some(dir.join("health.json"))));
        Self::with_clients(dir, base, clients)
    }

    fn with_clients(dir: PathBuf, base: &str, clients: Arc<Clients>) -> Option<Self> {
        let http = featherplay_proxy::Fresh::new(|| {
            featherplay_proxy::client()
                .user_agent(USER_AGENT)
                .connect_timeout(Duration::from_secs(5))
                // No idle timeout, so no reaper timer runs while paused: an idle connection
                // stays until the server closes it, and a click minutes later may reuse it.
                .pool_idle_timeout(None::<Duration>)
                .pool_max_idle_per_host(2)
                .build()
        })
        .ok()?;
        Some(Self {
            inner: Arc::new(Inner {
                http,
                dir,
                base: base.trim_end_matches('/').to_string(),
                preprocessor: Preprocessor::InProcess,
                installing: Mutex::default(),
                install: tokio::sync::Mutex::new(()),
                state: tokio::sync::Mutex::new(None),
                forget: Mutex::new(None),
                pages: AtomicU64::new(0),
                refreshing: AtomicBool::new(false),
                health: Mutex::new(Health::default()),
                clients,
                order: clients::ORDER,
                #[cfg(test)]
                check_as: Mutex::new(None),
            }),
        })
    }

    /// How new players are preprocessed, set before the first resolve.
    pub(crate) fn set_preprocessor(&mut self, preprocessor: Preprocessor) {
        if let Some(inner) = Arc::get_mut(&mut self.inner) {
            inner.preprocessor = preprocessor;
        }
    }

    /// The clients' health this resolver asks by.
    pub(crate) fn clients(&self) -> &Arc<Clients> {
        &self.inner.clients
    }

    /// The clients a resolve asks, in order, instead of `clients::ORDER`; before the first.
    #[cfg(test)]
    fn set_order(&mut self, order: &'static [&'static Client]) {
        if let Some(inner) = Arc::get_mut(&mut self.inner) {
            inner.order = order;
        }
    }

    /// A URL this resolver gave was refused at its first byte: the next resolve starts from
    /// a fresh embed page.
    pub(crate) fn refused(&self) {
        self.inner.drop_page(None);
    }

    /// `url` was refused past its first byte, most likely for the visitor that got it (one
    /// install's visionOS URLs were, 2026-12-14, while a fresh visitor's played to the end):
    /// the next resolve starts from a fresh embed page, and the other URLs that visitor got
    /// aren't handed out any more (`Clients::usable`). False when that visitor was dropped
    /// already: then nothing changes, and the fresh page kept since stays.
    pub(crate) fn drop_visitor(&self, url: &str) -> bool {
        let clients = &self.inner.clients;
        if let Some(page) = clients.page_of(url)
            && !clients.drop_page(page)
        {
            return false;
        }
        self.inner.drop_page(None);
        true
    }

    /// The route to YouTube changed (DoH, proxy, VPN): drop the kept embed page (its
    /// visitor belongs to the old route) and reset route-bound backoff (embed page and
    /// transient player install failures), keeping player JS verdicts (`bad`,
    /// `solver_timeouts`). The clients' health is reset by its owner.
    pub(crate) fn route_changed(&self) {
        self.inner.drop_page(None);
        let mut h = self.inner.health.lock_or_recover();
        h.failures = 0;
        h.off_until = None;
        h.install_failures.clear();
    }

    /// For the app's start. With no player to answer with (a first run, or players made by
    /// other EJS scripts), fetches an embed page and starts installing its player in the
    /// background, so the first song doesn't wait the seconds that takes: visionOS answers
    /// meanwhile, and a client that needs the player waits for this install instead of
    /// starting its own. With a player, nothing is asked: the first resolve does what it did.
    pub(crate) async fn prepare(&self) {
        let inner = &self.inner;
        // What deno ran until 0.2.1.
        let _ = std::fs::remove_file(inner.dir.join("solve.js"));
        let mut st = inner.state.lock().await;
        if st.is_some() {
            return;
        }
        if let Some(player) = newest(&inner.dir.join("players"), |_| true) {
            drop(st);
            // An update left its bytecode to another build: made again now, not in front
            // of the first song (~0.2 s).
            let path = player.path.clone();
            let stale = crate::task::blocking(move || !js::has_bytecode(&path));
            if stale.await.unwrap_or(true) {
                warm(&player).await;
            }
            return;
        }
        let started = Instant::now();
        match inner.fetch_ready("", None).await {
            Ok(ready) => {
                log::info!(
                    "embed page ready {:.1}s after the start, player {} installing",
                    started.elapsed().as_secs_f64(),
                    ready.config.player
                );
                inner.save(&ready);
                *st = Some(ready);
            }
            Err(e) => log::warn!("no player yet, the first song's resolve tries again: {e}"),
        }
    }

    pub(crate) async fn resolve(
        &self,
        video: &str,
        quality: Quality,
    ) -> Result<ResolvedStream, NativeError> {
        self.resolve_counting(video, quality, true).await
    }

    /// `resolve` for a song prepared in case it's clicked (`Ahead::Maybe`): its failure
    /// doesn't count towards turning the step off, so a page of rows prepared ahead can't
    /// turn it off for the clicks.
    pub(crate) async fn resolve_aside(
        &self,
        video: &str,
        quality: Quality,
    ) -> Result<ResolvedStream, NativeError> {
        self.resolve_counting(video, quality, false).await
    }

    async fn resolve_counting(
        &self,
        video: &str,
        quality: Quality,
        counts: bool,
    ) -> Result<ResolvedStream, NativeError> {
        let inner = &self.inner;
        if inner
            .health
            .lock_or_recover()
            .off_until
            .is_some_and(|t| Instant::now() < t)
        {
            return Err(failed("off for a while after repeated failures"));
        }
        // Not a failure of the step's: nothing to count.
        if !inner.any_on() {
            return Err(failed("every native client is off for now"));
        }
        let (result, page) = inner.resolve(video, quality, counts).await;
        let mut h = inner.health.lock_or_recover();
        match (&result, page) {
            // A page, so whatever the clients answered is their health's.
            (Ok(_), _) | (Err(_), Some(_)) => h.failures = 0,
            (Err(_), None) if !counts => {}
            (Err(_), None) => {
                h.failures += 1;
                if h.failures >= MAX_FAILURES {
                    // The first resolve after the time off tries once.
                    h.failures = MAX_FAILURES - 1;
                    h.off_until = Some(Instant::now() + OFF_FOR);
                }
            }
        }
        drop(h);
        if result.is_ok() {
            self.refresh_if_stale(video);
        }
        result
    }

    /// `resolve` from a fresh embed page (a new visitor), for this answer only: the kept
    /// page, the failure counts and the next resolves stay as they were. For a gated answer
    /// the player waits for (`Chain`), whose fresh visitor's may come without ads: the
    /// page's player is the kept one unless YouTube moved on, then the kept one answers and
    /// the new one is installed in the background. Its URL refused later drops the kept
    /// page as any refused URL does (`refused`): rare, and a fresh page is cheap.
    pub(crate) async fn resolve_fresh(
        &self,
        video: &str,
        quality: Quality,
    ) -> Result<ResolvedStream, NativeError> {
        let inner = &self.inner;
        if inner
            .health
            .lock_or_recover()
            .off_until
            .is_some_and(|t| Instant::now() < t)
        {
            return Err(failed("off for a while after repeated failures"));
        }
        if !inner.any_on() {
            return Err(failed("every native client is off for now"));
        }
        // Not waiting for a resolve that holds the state while it fetches a page.
        let kept = inner
            .state
            .try_lock()
            .ok()
            .and_then(|st| st.as_ref().and_then(|r| r.player.clone()));
        let ready = inner.fetch_ready(video, kept).await?;
        inner.ask_each(video, quality, ready, false, false).await.0
    }

    /// `video` as the signed-in account's music web player (`Inner::signed`).
    pub(crate) async fn resolve_signed(
        &self,
        video: &str,
        wanted: &[u32],
        ask: &SignedPlayer,
        session: Option<u64>,
    ) -> Option<Result<ResolvedStream, NativeError>> {
        self.inner.signed(video, wanted, ask, session).await
    }

    /// Fetches the embed page again in the background once the one in use is old.
    fn refresh_if_stale(&self, video: &str) {
        let inner = self.inner.clone();
        let stale = match inner.state.try_lock() {
            Ok(st) => st
                .as_ref()
                .is_some_and(|r| r.fetched.elapsed().unwrap_or_default() > REFRESH_AFTER),
            Err(_) => false,
        };
        if !stale || inner.refreshing.swap(true, Ordering::AcqRel) {
            return;
        }
        let video = video.to_string();
        crate::task::spawn_boxed(async move {
            let old = inner
                .state
                .lock()
                .await
                .as_ref()
                .and_then(|r| r.player.clone());
            if let Ok(mut ready) = inner.fetch_ready(&video, old).await {
                let mut st = inner.state.lock().await;
                // Its page's player may have been installed meanwhile (`install_behind`).
                if let Some(own) = installed(&inner.dir.join("players"), &ready.config.player) {
                    ready.player = Some(own);
                }
                inner.save(&ready);
                *st = Some(ready);
            }
            inner.refreshing.store(false, Ordering::Release);
        });
    }
}

impl Inner {
    /// The next resolve starts from a fresh embed page, unless `page` (`None`: whichever is
    /// kept) is one another resolve already replaced. The saved page goes at once: some
    /// new visitors get answers without URLs every time (2026-11-09), and a session that
    /// ends before its next resolve would load it again at the next start.
    fn drop_page(&self, page: Option<&Ready>) {
        if page.is_none_or(|r| self.saved().is_some_and(|(c, _)| c == r.config)) {
            let _ = std::fs::remove_file(self.dir.join("state.json"));
        }
        let mut forget = self.forget.lock_or_recover();
        *forget = Some(match (*forget, page) {
            (Some(Forget::Any), _) | (_, None) => Forget::Any,
            (Some(Forget::Page(old)), Some(r)) => Forget::Page(old.max(r.page)),
            (None, Some(r)) => Forget::Page(r.page),
        });
    }

    fn can_ask(&self, client: &Client, refused: Option<&str>) -> bool {
        if client.name == clients::IOS_PRODUCER.name {
            let reason = refused.and_then(|m| m.strip_prefix("UNPLAYABLE: "));
            if !reason.is_some_and(|r| {
                r.trim_end_matches('.')
                    .eq_ignore_ascii_case(VISIONOS_REFUSAL)
            }) {
                return false;
            }
        }
        self.clients.on(client.name)
    }

    /// The producer client alone cannot start a resolve.
    fn any_on(&self) -> bool {
        self.order.iter().any(|c| self.can_ask(c, None))
    }

    /// A resolve from the kept page, and the page its answer came from (`Ready::page`).
    /// `counts`: a client's failure counts towards turning it off (`Clients::answered`).
    async fn resolve(
        self: &Arc<Self>,
        video: &str,
        quality: Quality,
        counts: bool,
    ) -> (Result<ResolvedStream, NativeError>, Option<u64>) {
        match self.ready(video, None).await {
            Ok(ready) => self.ask_each(video, quality, ready, true, counts).await,
            Err(e) => (Err(e), None),
        }
    }

    /// The clients of `order` that are on, one after the other, with `ready`'s visitor: the
    /// first stream one gives (checked first if its client is on probation), else the
    /// failure of the last client asked. An age check ends it at once (no anonymous client
    /// plays the song), and a bot check from any client is the answer when no client gives
    /// a stream. visionOS refusing the song (`VISIONOS_REFUSAL`) and the last client asked,
    /// another one, too (`EMBED_REFUSAL`) is `NotAvailable`. `kept`: `ready` is the page
    /// resolves share, which a page-bound client's failure drops, and whose answer without
    /// a URL asks once more from a fresh page (~0.45 s): some visitors got none every time
    /// while new ones did (2026-11-09). Resolves at once that get none share the first
    /// one's fresh page.
    async fn ask_each(
        self: &Arc<Self>,
        video: &str,
        quality: Quality,
        mut ready: Ready,
        kept: bool,
        counts: bool,
    ) -> (Result<ResolvedStream, NativeError>, Option<u64>) {
        // What visionOS said, when it refused the song.
        let mut refused: Option<String> = None;
        let mut bot: Option<NativeError> = None;
        let mut last: Option<(&str, NativeError)> = None;
        // The page's player failed to install: the next client that needs one doesn't wait
        // for the same install again in this resolve.
        let mut no_player = false;
        for &client in self.order {
            if !self.can_ask(client, refused.as_deref()) || (no_player && client.sts != Sts::None) {
                continue;
            }
            let (player, sts) = match self.player_for(client, &mut ready).await {
                Ok(Some(with)) => with,
                Ok(None) => continue,
                Err(e) if e.rate_limit().is_some() => return (Err(e), Some(ready.page)),
                Err(e) => {
                    // The player's doing, not the client's: not counted against it.
                    log::info!("resolve {video}: no player for {}: {e}", client.name);
                    last = Some((client.name, e));
                    no_player = true;
                    continue;
                }
            };
            let mut answer = self
                .ask(client, video, quality, &ready, player.as_ref(), sts, kept)
                .await;
            if kept && client.page_bound && matches!(answer, Err(NativeError::NoUrl(_))) {
                // `ask` dropped the page.
                match self.ready(video, Some(ready.page)).await {
                    Ok(fresh) => {
                        ready = fresh;
                        if let Ok(Some((player, sts))) = self.player_for(client, &mut ready).await {
                            answer = self
                                .ask(client, video, quality, &ready, player.as_ref(), sts, kept)
                                .await;
                        }
                    }
                    Err(e) => answer = Err(e),
                }
            }
            // A rate limit applies to this address, across clients.
            if answer.as_ref().is_err_and(|e| e.rate_limit().is_some()) {
                return (answer, Some(ready.page));
            }
            self.clients.answered(client.name, video, &answer, counts);
            match answer {
                Ok(mut stream) => {
                    if self.checked(client, &mut stream, &ready).await {
                        if stream.itag != 234 {
                            self.clients.issued(&stream.url, ready.page);
                        }
                        return (Ok(stream), Some(ready.page));
                    }
                    log::info!(
                        "resolve {video}: its {} URL was refused at its check",
                        client.name
                    );
                }
                Err(e) => {
                    let (NativeError::Skip(m)
                    | NativeError::Failed(m)
                    | NativeError::Network(m)
                    | NativeError::NoUrl(m)
                    | NativeError::NotAvailable(m)) = &e;
                    log::info!("resolve {video}: no {} stream ({m})", client.name);
                    if let Some(e) = needs_account(&e, m) {
                        return (Err(e), Some(ready.page));
                    }
                    if crate::chain::bot_check(&e).is_some() {
                        bot.get_or_insert_with(|| e.clone());
                    }
                    if client.name == VISIONOS && unplayable(&e, &[VISIONOS_REFUSAL]) {
                        refused = Some(m.clone());
                    }
                    last = Some((client.name, e));
                }
            }
        }
        let result = match (bot, last) {
            (Some(e), _) => Err(e),
            (None, Some((name, e))) => match refused {
                Some(m) if name != VISIONOS && unplayable(&e, EMBED_REFUSAL) => {
                    Err(NativeError::NotAvailable(m))
                }
                _ => Err(e),
            },
            (None, None) => Err(failed("no native client gave a stream")),
        };
        (result, Some(ready.page))
    }

    /// The player `client` answers with from `ready`, and the timestamp it sends: none for
    /// a client that needs none. With no player of the page's variant yet (a first start,
    /// or YouTube switched variants), the page's is installed now, or the install running
    /// in the background is waited for: only by a client that needs it. A client that
    /// needs the 8-digit timestamp of a `tcl` player (`Sts::Suffix001`) takes that variant
    /// of the page's player once it's installed, and is skipped (`None`) until then.
    async fn player_for(
        self: &Arc<Self>,
        client: &Client,
        ready: &mut Ready,
    ) -> Result<Option<(Option<Player>, Option<u64>)>, NativeError> {
        if client.sts == Sts::None {
            return Ok(Some((None, None)));
        }
        let player = match &ready.player {
            Some(player) => player.clone(),
            None => {
                let player = self.install_player(&ready.config.player).await?;
                self.adopt(&player).await;
                ready.player = Some(player.clone());
                player
            }
        };
        if let Some(sts) = client.sts(&player) {
            return Ok(Some((Some(player), sts)));
        }
        let key = ready.config.player.with_sts_001();
        match installed(&self.dir.join("players"), &key) {
            Some(other) => Ok(client.sts(&other).map(|sts| (Some(other), sts))),
            None => {
                self.install_behind(&key);
                Ok(None)
            }
        }
    }

    /// Whether `stream`, `client`'s, may be handed over: while the client is on probation
    /// (`Clients::on_probation`), only once a read past its first MiB isn't refused
    /// (`ytdlp::far_check`). A URL with ads before the song can't be read before they
    /// could be skipped: it's handed over, and the chain checks it once open.
    async fn checked(&self, client: &Client, stream: &mut ResolvedStream, ready: &Ready) -> bool {
        if stream.itag == 234
            || stream.available_at.is_some()
            || !self.clients.on_probation(client.name)
        {
            return true;
        }
        #[cfg(test)]
        let scripted = self.check_as.lock_or_recover().take();
        #[cfg(not(test))]
        let scripted = None;
        let probed = match scripted {
            Some(check) => Probed {
                check,
                reach: Reach::Far,
            },
            None => match crate::ytdlp::check_client() {
                Some(http) => crate::ytdlp::far_check(&http, &stream.url).await,
                None => Probed {
                    check: Check::Unknown,
                    reach: Reach::First,
                },
            },
        };
        self.clients.checked(client.name, &stream.url, probed, true);
        if probed.check != Check::Refused {
            return true;
        }
        if !stream.use_hls() {
            return false;
        }
        self.clients.drop_page(ready.page);
        self.drop_page(Some(ready));
        true
    }

    fn next_page(&self) -> u64 {
        self.pages.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// One answer from `client` with `ready`'s visitor, sending `sts`, its challenges
    /// answered by `player` (`Inner::player_for`). `kept`: `ready` is the page resolves
    /// share, which a page-bound client's failed request or bad answer drops.
    #[expect(clippy::too_many_arguments, reason = "one request's parts")]
    async fn ask(
        &self,
        client: &Client,
        video: &str,
        quality: Quality,
        ready: &Ready,
        player: Option<&Player>,
        sts: Option<u64>,
        kept: bool,
    ) -> Result<ResolvedStream, NativeError> {
        let forget = || {
            if kept && client.page_bound {
                self.drop_page(Some(ready));
            }
        };
        if client.needs_visitor && ready.config.visitor_data.is_none() {
            return Err(failed("no visitor"));
        }
        // Loads the player while the request runs.
        let solver = match (client.sts, player) {
            (Sts::None, _) => None,
            (Sts::Player | Sts::Suffix001, Some(player)) => Some((
                player,
                Solver::start(&player.path)
                    .map_err(|e| failed(format!("starting the solver: {e}")))?,
            )),
            (Sts::Player | Sts::Suffix001, None) => return Err(failed("no player")),
        };
        let body = self
            .post_player(
                &client.body(video, &ready.config, sts),
                &client.headers(&ready.config),
                client.timeout,
            )
            .await;
        let body = match body {
            Ok(b) => b,
            // No answer says nothing of the page: the next try, once the network is back,
            // needs no new one.
            Err(e @ NativeError::Network(_)) => return Err(e),
            Err(e) => {
                forget();
                return Err(e);
            }
        };
        // A gate counts from the answer, not from the solved challenges.
        let answered = SystemTime::now();
        let pending =
            request::player_response(&body, video, quality.itags(), client.sts == Sts::None)
                .inspect_err(|e| {
                    if matches!(e, NativeError::Failed(_) | NativeError::NoUrl(_)) {
                        forget();
                    }
                })?;
        if let (Some(gate), Ads::Next) = (pending.gate, client.ads) {
            return Err(failed(format!(
                "ads before the song, {:.1}s",
                gate.as_secs_f64()
            )));
        }
        let answers = match solver {
            Some((player, solver)) => self
                .solve(player, solver, &pending)
                .await
                .inspect_err(|_| forget())?,
            None if pending.n.is_some() || pending.sig.is_some() => {
                return Err(failed("its URL has a challenge"));
            }
            None => Answers::default(),
        };
        let stream = finish(pending, &answers, answered)?;
        Ok(ResolvedStream {
            via: client.via,
            ..stream
        })
    }

    /// `pending`'s challenges answered by `player`.
    async fn solve(
        &self,
        player: &Player,
        solver: Solver,
        pending: &Pending,
    ) -> Result<Answers, NativeError> {
        let n: Vec<String> = pending.n.iter().cloned().collect();
        let sig: Vec<String> = pending.sig.iter().map(|(_, s)| s.clone()).collect();
        if n.is_empty() && sig.is_empty() {
            return Ok(Answers::default());
        }
        solver.solve(&n, &sig).await.map_err(|e| {
            self.health.lock_or_recover().solve_failed(&player.key, &e);
            failed(format!("player {}: {e}", player.key))
        })
    }

    /// One resolve as the signed-in account's music web player (`ask`), with the kept
    /// page's player for its challenges. `None` while nobody is signed in. Its failures
    /// don't count towards turning the step off, and the kept page stays.
    async fn signed(
        self: &Arc<Self>,
        video: &str,
        wanted: &[u32],
        ask: &SignedPlayer,
        session: Option<u64>,
    ) -> Option<Result<ResolvedStream, NativeError>> {
        let ready = match self.ready(video, None).await {
            Ok(r) => r,
            Err(e) => return Some(Err(e)),
        };
        let player = match ready.player {
            Some(player) => player,
            None => match self.install_player(&ready.config.player).await {
                Ok(player) => {
                    self.adopt(&player).await;
                    player
                }
                Err(e) => return Some(Err(e)),
            },
        };
        let solver = match Solver::start(&player.path) {
            Ok(s) => s,
            Err(e) => return Some(Err(failed(format!("starting the solver: {e}")))),
        };
        let body = match ask(video, player.sts, session).await? {
            Ok(b) => b,
            Err(crate::SignedError::RateLimited) => {
                return Some(Err(failed("player API answered 429")));
            }
            Err(crate::SignedError::Refused) => {
                return Some(Err(NativeError::Skip("account request refused".into())));
            }
            Err(crate::SignedError::SignInRequired) => {
                return Some(Err(NativeError::Skip("LOGIN_REQUIRED".into())));
            }
            Err(crate::SignedError::Network(e)) => {
                return Some(Err(network(format!("signed-in player API: {e}"))));
            }
            Err(e) => return Some(Err(failed(format!("signed-in player API: {e}")))),
        };
        let answered = SystemTime::now();
        Some(
            async {
                let selected = match request::player_response(&body, video, wanted, false) {
                    Err(NativeError::NoUrl(_)) if wanted == [774, 141] => {
                        request::player_response(&body, video, &[141], false)
                    }
                    result => result,
                };
                let pending = match selected {
                    Err(NativeError::Skip(_) | NativeError::NoUrl(_)) if wanted.contains(&141) => {
                        request::player_response(&body, video, Quality::High.itags(), false)?
                    }
                    result => result?,
                };
                let answers = self.solve(&player, solver, &pending).await?;
                let stream = finish(pending, &answers, answered)?;
                Ok(ResolvedStream {
                    via: Via::NativeSigned,
                    ..stream
                })
            }
            .await,
        )
    }

    /// The config and player to use: in memory, else on disk, else fetched. `after`: the
    /// page an answer without a URL came from; a newer one kept meanwhile answers, even
    /// one whose own answer failed since, so resolves at once share one fresh page (and its
    /// failures count once) however late each one's first answer came. What to drop stays
    /// for the next resolve.
    async fn ready(
        self: &Arc<Self>,
        video: &str,
        after: Option<u64>,
    ) -> Result<Ready, NativeError> {
        let mut st = self.state.lock().await;
        let newer = after.is_some_and(|p| st.as_ref().is_some_and(|r| r.page > p));
        // `drop_page` took it off the disk already.
        let stale = !newer
            && match self.forget.lock_or_recover().take() {
                Some(Forget::Any) => true,
                Some(Forget::Page(page)) => st.as_ref().is_some_and(|r| r.page <= page),
                None => false,
            };
        if stale {
            *st = None;
        }
        if st.is_none() {
            *st = self.load();
            // Saved while its page's player was still being installed: once more, once.
            if let Some(r) = st
                .as_ref()
                .filter(|r| r.player.as_ref().is_none_or(|p| p.key != r.config.player))
            {
                self.install_behind(&r.config.player);
            }
        }
        // A player whose challenges couldn't be solved gives way: the state that names it
        // goes, from the disk too, and a fresh page's player answers (an older good one
        // while it's installed), so a new player YouTube moved on to is found.
        let bad = |r: &Ready| {
            r.player
                .as_ref()
                .filter(|p| self.health.lock_or_recover().bad.contains_key(&p.key))
                .map(|p| p.key.clone())
        };
        if let Some(key) = st.as_ref().and_then(bad) {
            log::info!("player {key} couldn't be solved: a fresh page");
            let _ = std::fs::remove_file(self.dir.join("state.json"));
            *st = None;
        }
        let ready = match &*st {
            Some(ready) => ready.clone(),
            None => {
                let ready = self.fetch_ready(video, None).await?;
                self.save(&ready);
                *st = Some(ready.clone());
                ready
            }
        };
        Ok(ready)
    }

    /// A fresh embed page (`video`'s, or with `""` the one of no video, which names the
    /// same things) and a player to answer with. When the page's player isn't installed,
    /// an older one answers now (`fallback`, else the newest installed: YouTube accepts an
    /// older player's `sts` for a while) and the page's is installed in the background,
    /// which takes seconds. With no player of the page's variant at all, none answers
    /// until then: a client that needs one waits for it (`player_for`), visionOS doesn't.
    async fn fetch_ready(
        self: &Arc<Self>,
        video: &str,
        fallback: Option<Player>,
    ) -> Result<Ready, NativeError> {
        let page = self
            .get_text(
                &format!("{}/embed/{video}?html5=1", self.base),
                Some(EMBED_URL),
                REQUEST_TIMEOUT,
            )
            .await?;
        let config =
            parse_embed_page(&page).ok_or_else(|| failed("no player in the embed page"))?;
        let players = self.dir.join("players");
        let good = |key: &PlayerKey| {
            key.variant == config.player.variant
                && !self.health.lock_or_recover().bad.contains_key(key)
        };
        let player = match installed(&players, &config.player).filter(|p| good(&p.key)) {
            Some(player) => Some(player),
            None => {
                self.install_behind(&config.player);
                fallback
                    .filter(|old| old.path.is_file() && good(&old.key))
                    .or_else(|| newest(&players, good))
            }
        };
        Ok(Ready {
            config,
            player,
            fetched: SystemTime::now(),
            page: self.next_page(),
        })
    }

    /// Installs player `key` in the background, once at a time, and hands it to the kept
    /// page that names it. A failure waits for the next page that names the player, or until
    /// repeated failures' backoff ends.
    fn install_behind(self: &Arc<Self>, key: &PlayerKey) {
        {
            let h = self.health.lock_or_recover();
            if h.bad.contains_key(key) || h.install_off(key, Instant::now()) {
                return;
            }
        }
        if !self.installing.lock_or_recover().insert(key.clone()) {
            return;
        }
        let (inner, key) = (self.clone(), key.clone());
        crate::task::spawn_boxed(async move {
            let started = Instant::now();
            match inner.install_player(&key).await {
                Ok(player) => {
                    log::info!(
                        "player {key} installed in the background in {:.1}s",
                        started.elapsed().as_secs_f64()
                    );
                    inner.adopt(&player).await;
                }
                Err(e) => log::warn!("installing player {key} in the background failed: {e}"),
            }
            inner.installing.lock_or_recover().remove(&key);
        });
    }

    /// `player`, just installed, answers for the kept page that names it, kept on disk too
    /// (`state.json`), so later resolves don't install it again.
    async fn adopt(&self, player: &Player) {
        let mut st = self.state.lock().await;
        if let Some(r) = st
            .as_mut()
            .filter(|r| r.config.player == player.key && r.player.as_ref() != Some(player))
        {
            r.player = Some(player.clone());
            self.save(r);
        }
    }

    async fn install_player(&self, key: &PlayerKey) -> Result<Player, NativeError> {
        let players = self.dir.join("players");
        // Installed or not, a player that couldn't be solved doesn't answer.
        self.not_bad(key)?;
        // On disk already: no need to wait behind another player's install.
        if let Some(p) = installed(&players, key) {
            return Ok(p);
        }
        self.install_ready(key)?;
        // One install at a time: a second caller finds the first one's player.
        let _installing = self.install.lock().await;
        self.not_bad(key)?;
        if let Some(p) = installed(&players, key) {
            return Ok(p);
        }
        self.install_ready(key)?;
        let res = self.download_and_install(&players, key).await;
        let mut h = self.health.lock_or_recover();
        match &res {
            Ok(_) => h.install_cleared(key),
            Err(_) if h.bad.contains_key(key) => h.install_cleared(key),
            Err(_) => h.install_failed(key, Instant::now()),
        }
        res
    }

    async fn download_and_install(
        &self,
        players: &std::path::Path,
        key: &PlayerKey,
    ) -> Result<Player, NativeError> {
        let js = self
            .get_text(&key.url(&self.base), None, DOWNLOAD_TIMEOUT)
            .await?;
        let sts = player_sts(&js)
            .filter(|&sts| key.variant.accepts(sts))
            .ok_or_else(|| failed(format!("player {key} has no matching sts")))?;
        let pre = self.preprocess(js).await.map_err(|e| match e {
            // Says nothing about the player: it's tried again next time.
            PreprocessError::NotStarted(e) | PreprocessError::Interrupted(e) => e,
            PreprocessError::Unsolved(e) => {
                let why = e.to_string();
                self.health.lock_or_recover().bad.insert(key.clone(), why);
                e
            }
        })?;
        let player = install(players, key, sts, &pre)
            .map_err(|e| failed(format!("saving player {key}: {e}")))?;
        warm(&player).await;
        Ok(player)
    }

    /// An error when `key`'s install is backed off after repeated transient failures.
    fn install_ready(&self, key: &PlayerKey) -> Result<(), NativeError> {
        if self
            .health
            .lock_or_recover()
            .install_off(key, Instant::now())
        {
            return Err(failed(format!(
                "player {key} install off for a while after repeated failures"
            )));
        }
        Ok(())
    }

    /// An error, saying why, when player `key` couldn't be solved.
    fn not_bad(&self, key: &PlayerKey) -> Result<(), NativeError> {
        match self.health.lock_or_recover().bad.get(key) {
            Some(why) => Err(failed(format!("player {key} couldn't be solved: {why}"))),
            None => Ok(()),
        }
    }

    async fn get_text(
        &self,
        url: &str,
        referer: Option<&str>,
        timeout: Duration,
    ) -> Result<String, NativeError> {
        let mut req = self.http.client().get(url).timeout(timeout);
        if let Some(r) = referer {
            req = req.header("Referer", r);
        }
        let resp = req.send().await.map_err(|e| network(format!("GET: {e}")))?;
        if !resp.status().is_success() {
            return Err(failed(format!("GET answered {}", resp.status())));
        }
        read_body(resp, "GET").await
    }

    /// The player API's answer to `body`, sent with the client's `headers`.
    async fn post_player(
        &self,
        body: &Value,
        headers: &[(&'static str, String)],
        timeout: Duration,
    ) -> Result<String, NativeError> {
        let mut req = self
            .http
            .client()
            .post(format!(
                "{}/youtubei/v1/player?prettyPrint=false",
                self.base
            ))
            .timeout(timeout)
            .header("Content-Type", "application/json")
            .header("Origin", ORIGIN);
        for (k, v) in headers {
            req = req.header(*k, v);
        }
        let resp = req
            .body(body.to_string())
            .send()
            .await
            .map_err(|e| network(format!("player API: {e}")))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(failed(format!("player API answered {status}")));
        }
        read_body(resp, "player API").await
    }
}
