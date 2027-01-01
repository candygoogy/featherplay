use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use featherplay_core::model::{TrackId, known_length};
use featherplay_core::sync::LockExt;
use serde::Deserialize;
use tokio::sync::Notify;

use crate::chain::{Chain, Check, Probed, Reach, Steps};
use crate::expiry::query_param;
use crate::health::{Clients, SIGNED};
use crate::lenient;
use crate::native::{EMBEDDED, NativeError, NativeResolver, direct_client};
use crate::sidecars::{Installer, tail};
use crate::{
    Ahead, Downloads, Preprocessor, Quality, ResolveError, ResolvedStream, Sidecars, SignedPlayer,
    StreamResolver, Via, expires_at_from_url,
};
use featherplay_proxy::Proxy;

const RESOLVE_TIMEOUT: Duration = Duration::from_secs(45);
/// After a `yt-dlp -U` that failed (GitHub out of reach), how long before another may run:
/// else each failing song would run one (up to 2 min) and yt-dlp once more.
const UPDATE_AGAIN_AFTER: Duration = Duration::from_secs(3600);

#[derive(Default, Deserialize)]
#[serde(default)]
struct YtDlpInfo {
    #[serde(deserialize_with = "lenient::opt_bool")]
    is_live: Option<bool>,
    #[serde(deserialize_with = "lenient::opt_bool")]
    has_drm: Option<bool>,
    #[serde(deserialize_with = "lenient::opt_string")]
    url: Option<String>,
    #[serde(deserialize_with = "lenient::opt_string")]
    format_id: Option<String>,
    #[serde(deserialize_with = "lenient::opt_string")]
    ext: Option<String>,
    #[serde(deserialize_with = "lenient::opt_f64")]
    abr: Option<f64>,
    #[serde(deserialize_with = "lenient::opt_f64")]
    tbr: Option<f64>,
    #[serde(deserialize_with = "lenient::opt_u64")]
    filesize: Option<u64>,
    #[serde(deserialize_with = "lenient::opt_f64")]
    duration: Option<f64>,
    #[serde(deserialize_with = "lenient::opt_u64")]
    available_at: Option<u64>,
    #[serde(deserialize_with = "lenient::opt_trimmed")]
    title: Option<String>,
    #[serde(deserialize_with = "lenient::first_trimmed")]
    tags: Option<String>,
}

/// Reads the `-J` output of `yt-dlp -f` for formats 251 then 140 (or 140 only,
/// `Quality::ytdlp_formats`): yt-dlp copies the selected format's fields to the top level.
/// Format 251 is Opus in WebM, which the `opus-decoder` crate in crates/audio decodes; 140
/// is AAC in m4a. One of a video's several audio tracks is named `251-<n>`.
pub fn parse_ytdlp_json(json: &str, now: SystemTime) -> Result<ResolvedStream, ResolveError> {
    let Some(lenient::ObjectOnly(v)) =
        serde_json::from_str::<Option<lenient::ObjectOnly<YtDlpInfo>>>(json).map_err(|e| {
            ResolveError::ToolFailed {
                code: 0,
                stderr_tail: format!("yt-dlp printed invalid JSON: {e}"),
            }
        })?
    else {
        return Err(ResolveError::Unavailable(
            "yt-dlp returned no video info".into(),
        ));
    };
    if v.is_live == Some(true) {
        return Err(ResolveError::Unavailable("live broadcast".into()));
    }
    if v.has_drm == Some(true) {
        return Err(ResolveError::Unavailable(
            "the stream is DRM-protected".into(),
        ));
    }
    let url = v
        .url
        .filter(|u| u.starts_with("https://"))
        .ok_or_else(|| ResolveError::Unavailable("no stream URL for the selected format".into()))?;
    let itag = v
        .format_id
        .as_deref()
        .and_then(|s| s.split('-').next()?.parse().ok())
        .or_else(|| query_param(&url, "itag")?.parse().ok())
        .ok_or_else(|| ResolveError::Unavailable("the selected format has no itag".into()))?;
    let mime = query_param(&url, "mime")
        .filter(|m| m.contains('/'))
        .unwrap_or_else(|| {
            match v.ext.as_deref() {
                Some("m4a" | "mp4") => "audio/mp4",
                Some("webm") => "audio/webm",
                _ => "application/octet-stream",
            }
            .to_string()
        });
    let kbps = v.abr.or(v.tbr).filter(|k| k.is_finite() && *k > 0.0);
    let expires_at = expires_at_from_url(&url, now);
    let content_length = v
        .filesize
        .or_else(|| query_param(&url, "clen")?.parse().ok());
    Ok(ResolvedStream {
        hls: None,
        url,
        mime,
        itag,
        bitrate_kbps: kbps.map_or(0, |k| k.round() as u32),
        content_length,
        expires_at,
        duration: v
            .duration
            .and_then(|d| Duration::try_from_secs_f64(d).ok())
            .and_then(known_length)
            .filter(|d| !d.is_zero()),
        available_at: v.available_at.and_then(crate::expiry::unix_secs),
        video_title: v.title,
        first_tag: v.tags,
        // yt-dlp's formats don't carry YouTube's `loudnessDb`.
        loudness_db: None,
        // The chain names the embedded client's runs (`Chain::embedded_answer`).
        via: Via::YtDlpDefault,
    })
}

/// Maps a failed yt-dlp run to `Network` when its `ERROR:` line says YouTube rate-limited this
/// address ("This content isn't available, try again later. The current session has been
/// rate-limited", HTTP 429) or no answer came (a timeout, a refused or cut connection, a name
/// that didn't resolve); to `Unavailable` when it says the video can't be played; else to
/// `ToolFailed` (extraction broke, bot check), which an update may fix. The rate-limit
/// check comes first: its line says "available" too, and skipping on would ask again for
/// each next song, deepening the lockout.
pub fn classify_failure(code: i32, stderr: &str) -> ResolveError {
    const ROUTE_SIDE: &[&str] = &[
        "try again later",
        "timed out",
        "urlopen error",
        "connection reset",
        "connection refused",
        "connection aborted",
        "remote end closed connection",
        "network is unreachable",
        "temporary failure in name resolution",
        "getaddrinfo failed",
        "name or service not known",
    ];
    const UNPLAYABLE: &[&str] = &[
        "unavailable",
        "not available",
        "private video",
        "has been removed",
        "account associated with this video has been terminated",
        "copyright",
        "confirm your age",
        "members-only",
        "members only",
        "premium",
    ];
    if let Some(line) = stderr.lines().rev().find(|l| l.starts_with("ERROR:")) {
        let l = line.to_ascii_lowercase();
        if crate::rate_limited(&l) || ROUTE_SIDE.iter().any(|p| l.contains(p)) {
            return ResolveError::Network(line.trim_start_matches("ERROR:").trim().to_string());
        }
        // A missing format (251 or 140) usually means signature solving broke, not that the
        // track has none: yt-dlp says "Requested format is not available" for either.
        let tool_side = l.contains("http error") || l.contains("requested format");
        let mut refused = UNPLAYABLE.iter().chain(&crate::native::SONG_REFUSALS);
        if !tool_side && refused.any(|p| l.contains(p)) {
            return ResolveError::Unavailable(line.trim_start_matches("ERROR:").trim().to_string());
        }
    }
    ResolveError::ToolFailed {
        code,
        stderr_tail: tail(stderr, 600),
    }
}

/// A spawn error that says the file isn't a program the system can run: Windows'
/// `ERROR_BAD_EXE_FORMAT` (193) or `ERROR_EXE_MARKED_INVALID` (192), Unix's `ENOEXEC` (8).
fn not_a_program(e: &std::io::Error) -> bool {
    let codes: &[i32] = if cfg!(windows) { &[192, 193] } else { &[8] };
    e.raw_os_error().is_some_and(|c| codes.contains(&c))
}

/// What `YtDlpResolver::on_helpers_wait` is told.
type Told = Box<dyn Fn(&TrackId) + Send + Sync>;

/// The embedded player's client: no PO token, and its URL plays at once unless the answer
/// had ads before the song (often since 2026-11-05: then 5 s later, which the chain waits
/// out). Only for videos that allow embedding. The webpage and the `next` call are skipped
/// (the title and tags come from the player response), and so are the HLS manifests:
/// ~2.5 s in all instead of ~4 s plus the ~5 s gate of the TV clients.
const EMBEDDED_ARGS: &str =
    "youtube:player_client=web_embedded;player_skip=webpage,initial_data;skip=hls";
/// Premium first asks the signed-in web player and uses the High routes if that fails.
/// The account also answers age and bot checks and a final refusal at playback, always
/// natively: yt-dlp never gets its cookies. The ordinary steps, in the order and with the
/// rules of `Chain::resolve`:
///
/// 1. The native step, asked from Rust (`native`: one request per client, ~0.3 s once the
///    player is cached). A visionOS refusal can add IOS_PRODUCER before the TV and
///    embedded clients. The player's challenges run in the built-in QuickJS.
/// 2. The embedded client through yt-dlp (`EMBEDDED_ARGS`, ~2.6 s), while that client is
///    on: off for hours once its answers have no URLs (SABR only, since 2026-12-14).
/// 3. yt-dlp's default clients, with no `--extractor-args`, so they follow yt-dlp's own
///    updates (the TV clients, which gate their URLs behind a pre-roll ad until
///    `available_at`). A URL from a client that's off fails the step.
///
/// Steps 2 and 3 need the helpers (yt-dlp, and deno as its JavaScript runtime): a resolve
/// waits for their download only when it gets to one of them (`helpers`).
pub struct YtDlpResolver {
    sidecars: Sidecars,
    chain: Chain,
    native: Option<NativeResolver>,
    /// The signed-in account's `player` request.
    signed: Option<SignedPlayer>,
    /// The songs whose resolve waits for the helpers' download now.
    waiting: Mutex<Vec<TrackId>>,
    /// Each client's health, the native step's too (`crate::health`).
    clients: Arc<Clients>,
    /// Told when a song's resolve starts to wait for it (`on_helpers_wait`).
    on_wait: Option<Told>,
    /// Told when a resolve ahead starts to wait out an ad gate (`on_gate_wait`).
    on_gate: Option<Told>,
    /// yt-dlp was forced up to date after a failure this session (`update_helpers`).
    forced: AtomicBool,
    /// Held while an update runs, so resolves failing together run one `yt-dlp -U`.
    updating: tokio::sync::Mutex<()>,
    /// Updates run so far, so a caller that waited for another's update can tell.
    updates: AtomicU64,
    /// When the last `yt-dlp -U` failed, if it did (`UPDATE_AGAIN_AFTER`).
    update_failed: Mutex<Option<Instant>>,
    /// Downloads the helpers when they're missing (`with_downloads`).
    installer: Option<Installer>,
    /// The `Quality` resolves ask for (`set_quality`), as `quality_to_u8`.
    quality: AtomicU8,
    /// yt-dlp's `--proxy`: the proxy the HTTP clients take for YouTube Music, asked at each
    /// run, as a proxy script's or auto-detection's answer comes after the start.
    proxy: fn() -> Option<Proxy>,
}

impl YtDlpResolver {
    /// One short-lived, uncached address for the live decoder only.
    pub async fn resolve_live(
        &self,
        id: &TrackId,
    ) -> Result<(reqwest::Url, SystemTime), featherplay_core::live::LiveState> {
        let native = self
            .native
            .as_ref()
            .ok_or(featherplay_core::live::LiveState::Unavailable)?;
        let url = native.station(&id.0).await?;
        let expiry = expires_at_from_url(url.as_str(), SystemTime::now());
        Ok((url, expiry))
    }

    pub fn new(sidecars: Sidecars) -> Self {
        let dir = sidecars.home().join("resolver");
        let clients = Arc::new(Clients::load(Some(dir.join("health.json"))));
        let native = NativeResolver::new(dir, clients);
        Self {
            proxy: || featherplay_proxy::for_url(featherplay_proxy::YOUTUBE),
            ..Self::with_native(sidecars, native)
        }
    }

    pub(crate) fn with_native(sidecars: Sidecars, native: Option<NativeResolver>) -> Self {
        let clients = match &native {
            Some(n) => n.clients().clone(),
            None => Arc::new(Clients::load(None)),
        };
        Self {
            sidecars,
            chain: Chain::default(),
            native,
            signed: None,
            waiting: Mutex::default(),
            clients,
            on_wait: None,
            on_gate: None,
            forced: AtomicBool::new(false),
            updating: tokio::sync::Mutex::new(()),
            updates: AtomicU64::new(0),
            update_failed: Mutex::new(None),
            installer: None,
            quality: AtomicU8::new(quality_to_u8(Quality::default())),
            proxy: || None,
        }
    }

    /// The format later resolves ask for; one running keeps the one it started with.
    pub fn set_quality(&self, q: Quality) {
        if self.quality.swap(quality_to_u8(q), Ordering::Relaxed) != quality_to_u8(q) {
            self.chain.premium.clear();
        }
    }

    fn quality(&self) -> Quality {
        match self.quality.load(Ordering::Relaxed) {
            1 => Quality::Standard,
            2 => Quality::Premium,
            _ => Quality::High,
        }
    }

    /// Downloads yt-dlp and deno from `downloads` when they're missing: a resolve that
    /// gets to a yt-dlp step waits for them there (`helpers`).
    pub fn with_downloads(mut self, downloads: Downloads) -> Self {
        self.installer = Some(Installer::new(downloads));
        self
    }

    /// Where the native step preprocesses a new player (in this process unless set).
    pub fn with_preprocessor(mut self, preprocessor: Preprocessor) -> Self {
        if let Some(native) = &mut self.native {
            native.set_preprocessor(preprocessor);
        }
        self
    }

    /// `ask(video, sts, session)` gives the account's own `player` answer (`SignedPlayer`).
    pub fn with_signed_player(mut self, ask: SignedPlayer) -> Self {
        self.signed = Some(ask);
        self
    }

    /// `told(id)` runs when `id`'s resolve starts to wait for the helpers' download: its
    /// native step didn't give a stream, and yt-dlp isn't there yet.
    pub fn on_helpers_wait(mut self, told: impl Fn(&TrackId) + Send + Sync + 'static) -> Self {
        self.on_wait = Some(Box::new(told));
        self
    }

    /// `told(id)` runs when a resolve ahead of a click for `id` gets a native URL with ads
    /// before the song and starts to wait them out (~5-6 s, no request meanwhile).
    pub fn on_gate_wait(mut self, told: impl Fn(&TrackId) + Send + Sync + 'static) -> Self {
        self.on_gate = Some(Box::new(told));
        self
    }

    /// `id`'s resolve is waiting for the helpers' download now.
    pub fn waits_for_helpers(&self, id: &TrackId) -> bool {
        self.waiting.lock_or_recover().contains(id)
    }

    /// For the app's start: has the native step ready for the first song (a first run
    /// fetches and preprocesses its player now, `NativeResolver::prepare`).
    pub async fn prepare(&self) {
        if let Some(native) = &self.native {
            native.prepare().await;
        }
    }

    /// Downloads yt-dlp and deno if either is missing, or waits for the download running.
    /// The app starts it at startup, in the background: only the yt-dlp steps need them.
    /// Without `with_downloads`, a missing helper is `ToolMissing`.
    pub async fn install_helpers(&self) -> Result<(), ResolveError> {
        match &self.installer {
            Some(installer) => installer.install(&self.sidecars).await,
            None if self.sidecars.installed() => Ok(()),
            None => Err(ResolveError::ToolMissing),
        }
    }

    /// yt-dlp and deno are both there, so a resolve won't wait for a download.
    pub fn helpers_installed(&self) -> bool {
        self.sidecars.installed()
    }

    /// Brings yt-dlp up to date after a failure: at once the first time in a session, then
    /// only when the last update is a day old, so failing songs can't loop on `yt-dlp -U`;
    /// after one that failed (a daily update included), not for `UPDATE_AGAIN_AFTER`. True
    /// when an update ran during the call (this one's, or one it waited for), so trying
    /// again may help; a failed update counts, the error being transient or not.
    pub async fn update_helpers(&self) -> bool {
        let before = self.updates.load(Ordering::SeqCst);
        let _held = self.updating.lock().await;
        if self.updates.load(Ordering::SeqCst) != before {
            return true;
        }
        // The cooldown first: a song failing within it leaves the session's one forced
        // update for the first failure after it (a failed daily update offline at start
        // mustn't cost the session its update when YouTube has moved on).
        if self.update_failed_lately() {
            return false;
        }
        let force = !self.forced.swap(true, Ordering::SeqCst);
        if !force && self.sidecars.updated_recently() {
            return false;
        }
        let updated = self.sidecars.update(force).await;
        self.updated(
            updated
                .as_ref()
                .err()
                .map(|e| format!("yt-dlp -U failed: {e}")),
        );
        true
    }

    /// Whether a `yt-dlp -U` failed within `UPDATE_AGAIN_AFTER`.
    fn update_failed_lately(&self) -> bool {
        self.update_failed
            .lock_or_recover()
            .is_some_and(|at| at.elapsed() < UPDATE_AGAIN_AFTER)
    }

    /// A `yt-dlp -U` ended, failing with `failed` (the log line) or not.
    fn updated(&self, failed: Option<String>) {
        let mut at = self.update_failed.lock_or_recover();
        match failed {
            Some(line) => {
                log::warn!("{line}");
                *at = Some(Instant::now());
            }
            None => *at = None,
        }
        drop(at);
        self.updates.fetch_add(1, Ordering::SeqCst);
    }

    /// The daily `yt-dlp -U`, when the helpers are there and the last update (or the first
    /// download) is a day old; never beside another update. The app asks at startup and when
    /// a song starts a day later. True when it ran (a failed run too: offline, it waits for
    /// the next ask). It doesn't count as the update after a failure (`update_helpers`),
    /// except that a failure starts the `UPDATE_AGAIN_AFTER` cooldown for both.
    pub async fn update_daily(&self) -> bool {
        if !self.sidecars.installed()
            || self.sidecars.updated_recently()
            || self.update_failed_lately()
        {
            return false;
        }
        let _held = self.updating.lock().await;
        if self.sidecars.updated_recently() || self.update_failed_lately() {
            return false;
        }
        let updated = self.sidecars.update_if_stale().await;
        if updated.is_ok() {
            log::info!("yt-dlp -U (daily) done");
        }
        self.updated(
            updated
                .err()
                .map(|e| format!("yt-dlp -U (daily) failed: {e}")),
        );
        true
    }

    /// Another helpers update won't help now: `update_helpers` has run this session, or an
    /// update (a daily one included) failed within `UPDATE_AGAIN_AFTER`.
    pub fn helpers_tried(&self) -> bool {
        self.forced.load(Ordering::SeqCst) || self.update_failed_lately()
    }

    /// Why `id`'s last resolve went to yt-dlp instead of the native request, once.
    pub fn take_fallback_reason(&self, id: &TrackId) -> Option<String> {
        self.chain.take_fallback_reason(id)
    }

    /// The stream URL this resolver gave for `id` was refused (HTTP 403) before it
    /// expired, by the request that started at `at_byte`. Past the first byte (a URL served
    /// only so far): the native step starts from a fresh visitor, the other URLs the old
    /// one got aren't handed out, and the URL's client (`c=`) goes on probation, or off if
    /// it was on it already (`Clients::refused_midstream`). At the first byte: an embedded
    /// URL counts as `Chain::refused` says (the native step starts from a fresh embed page
    /// then, checked; refused twice, `id` skips it for a while), another client's as
    /// `Clients::refused_at_start` says, whichever step gave it (yt-dlp's default clients
    /// include visionOS and a TV). A URL from a visitor dropped already says nothing new,
    /// and the signed-in account's (`WEB_REMIX`, the only route for its songs) is left out
    /// of the clients' health: the song is just resolved again. A URL whose far check
    /// played is no longer handed over for it (`Clients::unverify`).
    pub fn refused(&self, id: &TrackId, url: &str, at_byte: u64) {
        self.clients.unverify(url);
        if let Some(itag) = crate::premium_format(url) {
            self.chain.premium.refused(id, itag);
            return;
        }
        if url.starts_with("https://manifest.googlevideo.com/") {
            self.chain.native_refused(id);
            return;
        }
        let Some(client) = query_param(url, "c") else {
            return;
        };
        if client == SIGNED {
            if self.quality() == Quality::Premium
                && query_param(url, "itag").as_deref() == Some("251")
            {
                self.chain.premium.refused(id, 251);
            }
            log::info!(
                "resolve {}: a signed-in URL was refused at byte {at_byte}",
                id.0
            );
        } else if at_byte > 0 {
            let fresh = self.native.as_ref().is_none_or(|n| n.drop_visitor(url));
            if fresh {
                self.clients.refused_midstream(&client);
            } else {
                log::info!(
                    "resolve {}: a {client} URL of a visitor dropped already was refused",
                    id.0
                );
            }
        } else if client == EMBEDDED {
            if self.chain.refused(id, url)
                && let Some(n) = &self.native
            {
                n.refused();
            }
        } else {
            if direct_client(&client)
                && self.clients.page_of(url).is_some()
                && let Some(n) = &self.native
                && !n.drop_visitor(url)
            {
                return;
            }
            self.clients.refused_at_start(&client);
        }
    }

    /// Whether a stream URL from this resolver may still be handed out: false while the
    /// client that issued it (`c=`) is off, or when the native step got it with a visitor
    /// it dropped after a URL was refused past its first byte (`Clients::usable`).
    pub fn usable(&self, url: &str) -> bool {
        self.clients.usable(url)
    }

    /// Goes up each time a client is turned off or a visitor is dropped after a URL was
    /// refused past its first byte: the kept streams `usable` turns down go then.
    pub fn health_epoch(&self) -> u64 {
        self.clients.epoch()
    }

    /// The route to YouTube changed (DoH, proxy, VPN): clear per-route state (such as
    /// bot-check signed-in fallback and embedded-client backoff) so the next resolve tries
    /// anonymously from the new route.
    pub fn route_changed(&self) {
        self.chain.route_changed();
        self.clients.route_changed();
        if let Some(n) = &self.native {
            n.route_changed();
        }
    }

    /// One step of `resolve` on its own, without cookies: no fallback, no `yt-dlp -U`, no
    /// wait for `available_at`. For the play probe (`crates/controller/tests/it/play_probe.rs`),
    /// which measures which steps get through from where. The error is the step's own text
    /// (the native refusal, or yt-dlp's exit code and stderr tail).
    pub async fn probe(&self, id: &TrackId, step: Probe<'_>) -> Result<ResolvedStream, String> {
        let quality = self.quality();
        let args = match step {
            Probe::Native => {
                let native = self
                    .native
                    .as_ref()
                    .ok_or("no HTTP client for the native step")?;
                return native
                    .resolve(&id.0, quality)
                    .await
                    .map_err(|e| e.to_string());
            }
            Probe::Embedded => Some(EMBEDDED_ARGS),
            Probe::Default => None,
            Probe::Args(a) => Some(a),
        };
        self.run(id, args, quality).await.map_err(|e| e.to_string())
    }

    async fn run(
        &self,
        id: &TrackId,
        extractor_args: Option<&str>,
        quality: Quality,
    ) -> Result<ResolvedStream, ResolveError> {
        if !self.sidecars.installed() {
            return Err(ResolveError::ToolMissing);
        }
        let cmd = self.command(id, extractor_args, quality);
        let out = match tokio::time::timeout(RESOLVE_TIMEOUT, crate::sidecars::output(cmd)).await {
            Ok(Ok(out)) => out,
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(ResolveError::ToolMissing);
            }
            Ok(Err(e)) if not_a_program(&e) => {
                // Damaged (cut short by a crash, or a killed `-U`): taken away, so the next
                // resolve installs the pinned, checked copy instead of failing for good.
                log::warn!("yt-dlp won't start ({e}): removed, to be installed again");
                let _ = std::fs::remove_file(self.sidecars.ytdlp());
                return Err(ResolveError::ToolMissing);
            }
            Ok(Err(e)) => {
                return Err(ResolveError::ToolFailed {
                    code: -1,
                    stderr_tail: format!("spawning yt-dlp: {e}"),
                });
            }
            Err(_) => {
                return Err(ResolveError::ToolFailed {
                    code: -1,
                    stderr_tail: "yt-dlp timed out".into(),
                });
            }
        };
        if !out.status.success() {
            return Err(classify_failure(
                out.status.code().unwrap_or(-1),
                &String::from_utf8_lossy(&out.stderr),
            ));
        }
        parse_ytdlp_json(&String::from_utf8_lossy(&out.stdout), SystemTime::now())
    }

    /// One yt-dlp run for `quality`'s formats of `id`, printing its JSON. Warnings stay on
    /// (stderr): when the format is missing, they say why (a challenge not solved, formats skipped
    /// for a PO token or SABR), and a failure's log line ends with them.
    fn command(
        &self,
        id: &TrackId,
        extractor_args: Option<&str>,
        quality: Quality,
    ) -> tokio::process::Command {
        let mut cmd = self.sidecars.command(&self.sidecars.ytdlp());
        // `--ignore-config` leaves the user's own yt-dlp plugins loaded, which can change
        // the clients asked and add waits; `--no-plugin-dirs` (yt-dlp 2025.02.19 on) doesn't.
        cmd.args([
            "--ignore-config",
            "--no-plugin-dirs",
            "--no-playlist",
            "-J",
            "-f",
        ])
        .arg(quality.ytdlp_formats())
        .arg("--cache-dir")
        .arg(self.sidecars.home().join("yt-dlp-cache"))
        .arg("--js-runtimes")
        .arg(format!("deno:{}", self.sidecars.deno().display()));
        if let Some(a) = extractor_args {
            cmd.arg("--extractor-args").arg(a);
        }
        if let Some(proxy) = (self.proxy)() {
            if let Some(p) = proxy.argument() {
                cmd.arg("--proxy").arg(p);
            } else {
                featherplay_proxy::apply_custom_env(cmd.as_std_mut());
            }
        }
        cmd.arg(format!("https://music.youtube.com/watch?v={}", id.0));
        cmd
    }
}

impl StreamResolver for YtDlpResolver {
    async fn resolve(&self, id: &TrackId) -> Result<ResolvedStream, ResolveError> {
        self.resolve_for_play(id, None, None).await
    }
}

impl YtDlpResolver {
    /// Only playback can spend a login's last try. A preview has no session here.
    /// A hint leaves this try to the player unless the player already took over.
    pub async fn resolve_for_play(
        &self,
        id: &TrackId,
        session: Option<u64>,
        ahead: Option<(&Notify, Ahead)>,
    ) -> Result<ResolvedStream, ResolveError> {
        if id.0.is_empty()
            || !id
                .0
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(ResolveError::Unavailable(format!(
                "not a video id: {:?}",
                id.0
            )));
        }
        let quality = self.quality();
        let mut signed = None;
        if quality == Quality::Premium
            && let Some(native) = &self.native
            && let Some(ask) = &self.signed
        {
            let wanted = self.chain.premium.formats(id);
            if !wanted.is_empty()
                && let Some(answer) = crate::js::for_player(
                    ahead.is_none(),
                    native.resolve_signed(&id.0, wanted, ask, session),
                )
                .await
            {
                match answer {
                    Err(e) if e.rate_limit().is_some() => {
                        return Err(ResolveError::Network(e.to_string()));
                    }
                    Ok(stream) if wanted.contains(&stream.itag) => {
                        if stream.available_at.is_none() {
                            return crate::chain::routed(Ok(stream));
                        }
                    }
                    // This is already the first choice at High. Asking again can
                    // only delay playback or settle for a lower quality.
                    Ok(stream) if stream.itag == 251 && stream.available_at.is_none() => {
                        return crate::chain::routed(Ok(stream));
                    }
                    other => signed = Some(other),
                }
            }
        }
        let steps = Live {
            r: self,
            session,
            signed,
            quality,
            aside: matches!(ahead, Some((_, Ahead::Maybe))),
        };
        match ahead {
            Some((urgent, ahead)) => self.chain.resolve_ahead(&steps, id, urgent, ahead).await,
            None => self.chain.resolve(&steps, id).await,
        }
    }

    /// Before a yt-dlp step of `id`'s resolve: waits for the helpers when they aren't
    /// there (a first run whose native step gave no stream), or for the download already
    /// running for them, and tells `on_wait` so. Without `with_downloads` nothing is
    /// waited for: the step answers `ToolMissing` itself.
    async fn helpers(&self, id: &TrackId) -> Result<(), ResolveError> {
        let Some(installer) = &self.installer else {
            return Ok(());
        };
        if self.sidecars.installed() {
            return Ok(());
        }
        log::info!("resolve {}: waiting for yt-dlp and deno to download", id.0);
        self.waiting.lock_or_recover().push(id.clone());
        // Off the list on every way out, a cancelled resolve's too.
        let _waiting = Waiting(&self.waiting, id);
        if let Some(told) = &self.on_wait {
            told(id);
        }
        installer.install(&self.sidecars).await
    }
}

/// A song on `YtDlpResolver::waiting`, taken off when dropped.
struct Waiting<'a>(&'a Mutex<Vec<TrackId>>, &'a TrackId);

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        let mut waiting = self.0.lock_or_recover();
        if let Some(i) = waiting.iter().position(|id| id == self.1) {
            waiting.swap_remove(i);
        }
    }
}

/// The steps as `resolve` runs them, for `Chain::resolve`.
struct Live<'a> {
    r: &'a YtDlpResolver,
    session: Option<u64>,
    signed: Option<Result<ResolvedStream, NativeError>>,
    /// Read once when the resolve starts.
    quality: Quality,
    /// A song prepared in case it's clicked (`Ahead::Maybe`): its native failure doesn't
    /// count towards turning the native step off.
    aside: bool,
}

impl Steps for Live<'_> {
    fn session(&self) -> Option<u64> {
        self.session
    }

    fn has_signed_answer(&self) -> bool {
        match &self.signed {
            Some(Ok(_)) => true,
            Some(Err(NativeError::Skip(m))) => m.starts_with("UNPLAYABLE"),
            _ => false,
        }
    }

    async fn native(&self, id: &TrackId) -> Option<Result<ResolvedStream, NativeError>> {
        let native = self.r.native.as_ref()?;
        Some(if self.aside {
            native.resolve_aside(&id.0, self.quality).await
        } else {
            native.resolve(&id.0, self.quality).await
        })
    }

    async fn native_fresh(&self, id: &TrackId) -> Option<Result<ResolvedStream, NativeError>> {
        Some(
            self.r
                .native
                .as_ref()?
                .resolve_fresh(&id.0, self.quality)
                .await,
        )
    }

    async fn native_again(&self, id: &TrackId) -> Option<Result<ResolvedStream, NativeError>> {
        Some(
            self.r
                .native
                .as_ref()?
                .resolve_aside(&id.0, self.quality)
                .await,
        )
    }

    async fn signed(&self, id: &TrackId) -> Option<Result<ResolvedStream, NativeError>> {
        if self.r.chain.premium.high_refused(id) {
            return None;
        }
        if let Some(answer) = &self.signed {
            return Some(answer.clone());
        }
        let ask = self.r.signed.as_ref()?;
        self.r
            .native
            .as_ref()?
            .resolve_signed(&id.0, self.quality.itags(), ask, self.session)
            .await
    }

    fn helpers_ready(&self) -> bool {
        self.r.installer.is_none() || self.r.sidecars.installed()
    }

    async fn helpers_downloaded(&self) {
        match &self.r.installer {
            Some(installer) if installer.install(&self.r.sidecars).await.is_ok() => {}
            _ => std::future::pending().await,
        }
    }

    /// yt-dlp's embedded run. One whose formats were skipped for SABR counts as a native
    /// answer without a URL (`Clients::answered`), so the client goes off as soon.
    async fn embedded(&self, id: &TrackId) -> Result<ResolvedStream, ResolveError> {
        self.r.helpers(id).await?;
        let result = self.r.run(id, Some(EMBEDDED_ARGS), self.quality).await;
        if let Err(ResolveError::ToolFailed { stderr_tail, .. }) = &result
            && stderr_tail.contains("SABR")
        {
            let no_url = Err(NativeError::NoUrl("yt-dlp: SABR only".into()));
            self.r
                .clients
                .answered(EMBEDDED, &id.0, &no_url, !self.aside);
        }
        result
    }

    async fn default_clients(&self, id: &TrackId) -> Result<ResolvedStream, ResolveError> {
        self.r.helpers(id).await?;
        self.r.run(id, None, self.quality).await
    }

    async fn update(&self) -> bool {
        self.r.update_helpers().await
    }

    /// A URL whose client is on probation, or whose URLs are off, is read past its first
    /// MiB (`far_check`); others at their first byte.
    async fn check(&self, url: &str) -> Probed {
        let far = query_param(url, "c").is_some_and(|c| self.r.clients.far_check(&c));
        let first = |check| Probed {
            check,
            reach: Reach::First,
        };
        match check_client() {
            Some(http) if far => far_check(&http, url).await,
            Some(http) => first(first_byte(&http, url).await),
            None => first(Check::Unknown),
        }
    }

    /// A far check's verdict goes to its client's health (`Clients::checked`), as the
    /// native step's when the native step gave the URL; a refused first byte of a direct
    /// URL counts as a refusal (`Clients::refused_at_start`). Whether it was a far check is
    /// what the check did, not whether one would be made now.
    fn checked(&self, url: &str, probed: Probed) {
        let Some(client) = query_param(url, "c") else {
            return;
        };
        if direct_client(&client)
            && probed.check == Check::Refused
            && self.r.clients.page_of(url).is_some()
            && let Some(n) = &self.r.native
        {
            n.drop_visitor(url);
        }
        match probed.reach {
            Reach::Short | Reach::Far => {
                let native = self.r.clients.page_of(url).is_some();
                self.r.clients.checked(&client, url, probed, native);
            }
            Reach::First if direct_client(&client) && probed.check == Check::Refused => {
                self.r.clients.refused_at_start(&client);
            }
            Reach::First => {}
        }
    }

    fn usable(&self, url: &str) -> bool {
        self.r.clients.usable(url)
    }

    fn on_probation(&self, url: &str) -> bool {
        query_param(url, "c").is_some_and(|c| self.r.clients.on_probation(&c))
    }

    /// yt-dlp asks it with its own version and visitor: only its URLs refused, or its
    /// answers SABR only, say yt-dlp's run would fail too.
    fn embedded_on(&self) -> bool {
        self.r.clients.urls_on(EMBEDDED) && !self.r.clients.sabr_only(EMBEDDED)
    }

    fn embedded_off(&self, time: Duration) {
        self.r.clients.turn_off(EMBEDDED, time);
    }

    fn waits_at_gate(&self, id: &TrackId) {
        if let Some(told) = &self.r.on_gate {
            told(id);
        }
    }
}

/// A check that takes longer is no answer (a normal one takes ~0.2 s).
const CHECK_TIMEOUT: Duration = Duration::from_secs(3);

/// Shared client for `first_byte`: like the engine's (no User-Agent), keeping no connection
/// idle so no reaper timer runs while paused, and rebuilt when "Look up YouTube directly"
/// changes (`featherplay_proxy::Fresh`).
pub(crate) fn check_client() -> Option<reqwest::Client> {
    static CLIENT: OnceLock<Option<featherplay_proxy::Fresh>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            featherplay_proxy::Fresh::new(|| {
                featherplay_proxy::client()
                    .connect_timeout(CHECK_TIMEOUT)
                    .pool_max_idle_per_host(0)
                    .build()
            })
            .ok()
        })
        .as_ref()
        .map(featherplay_proxy::Fresh::client)
}

/// How much `far_check` reads.
const FAR_CHECK_LEN: u64 = 4096;
/// Where `far_check` reads at most: past the first MiB, where URLs served only so far were
/// refused (2026-12-14: from byte 262144 or 1048576).
const FAR_CHECK_AT: u64 = 4 << 20;
/// Where it reads when the URL doesn't say its length (`clen`): past 1.25 MiB.
const FAR_CHECK_UNSIZED: u64 = 1_310_720;
/// A read from here on is past where URLs served only so far were refused: one that plays
/// says the client's URLs play (`Reach::Far`). A read short of it (a song under ~1 MiB)
/// says only that its own URL plays (`Reach::Short`).
const FAR_ENOUGH: u64 = 1 << 20;

/// Where `far_check` reads `url`: `min(clen - 4096, 4 MiB)`, past 1.25 MiB without `clen`.
fn far_at(url: &str) -> u64 {
    query_param(url, "clen")
        .and_then(|l| l.parse::<u64>().ok())
        .map_or(FAR_CHECK_UNSIZED, |len| {
            len.saturating_sub(FAR_CHECK_LEN).min(FAR_CHECK_AT)
        })
}

/// One `Range` request for 4 KiB of `url` at `far_at`: what a URL served only so far
/// refuses while its first byte plays. A range past the end (`clen` wrong or missing)
/// answers 416, which is no answer.
pub(crate) async fn far_check(http: &reqwest::Client, url: &str) -> Probed {
    let at = far_at(url);
    let reach = if at >= FAR_ENOUGH {
        Reach::Far
    } else {
        Reach::Short
    };
    let check = range_check(http, url, at, at + FAR_CHECK_LEN - 1).await;
    Probed { check, reach }
}

/// One `Range: bytes=0-0` request for `url`: the engine's first request, for one byte.
pub(crate) async fn first_byte(http: &reqwest::Client, url: &str) -> Check {
    range_check(http, url, 0, 0).await
}

/// What a request for bytes `from..=to` of `url` gets.
async fn range_check(http: &reqwest::Client, url: &str, from: u64, to: u64) -> Check {
    let answer = http
        .get(url)
        .header(reqwest::header::RANGE, format!("bytes={from}-{to}"))
        .timeout(CHECK_TIMEOUT)
        .send()
        .await;
    match answer {
        Ok(r) if r.status().is_success() => Check::Plays,
        Ok(r) if r.status() == reqwest::StatusCode::FORBIDDEN => Check::Refused,
        _ => Check::Unknown,
    }
}

fn quality_to_u8(q: Quality) -> u8 {
    match q {
        Quality::High => 0,
        Quality::Standard => 1,
        Quality::Premium => 2,
    }
}

/// A step for `YtDlpResolver::probe`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Probe<'a> {
    /// Step 1: the native clients asked from Rust (`NativeResolver`).
    Native,
    /// Step 2: the embedded client through yt-dlp, with the app's `--extractor-args`.
    Embedded,
    /// Step 3: yt-dlp's default clients.
    Default,
    /// yt-dlp with these `--extractor-args`, such as `youtube:player_client=tv`.
    Args(&'a str),
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod proptests {
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use proptest::prelude::*;
    use serde_json::{Number, Value};

    use super::parse_ytdlp_json;
    use crate::expiry::query_param;
    use crate::lenient::test_support::{
        arb_extra_entries, arb_finite_f64, arb_json_value, arb_tricky_string, arb_unicode_string,
        permute, serialize_entries,
    };
    use crate::{ResolveError, ResolvedStream, Via, expires_at_from_url};

    const KNOWN_KEYS: &[&str] = &[
        "has_drm",
        "url",
        "format_id",
        "ext",
        "abr",
        "tbr",
        "filesize",
        "duration",
        "available_at",
        "title",
        "tags",
    ];

    /// Independent reference implementation over `serde_json::Value` (the DOM parser that
    /// the streaming deserializer replaced).
    fn oracle_parse_ytdlp_json(v: &Value, now: SystemTime) -> Result<ResolvedStream, ResolveError> {
        if v.is_null() {
            return Err(ResolveError::Unavailable(
                "yt-dlp returned no video info".into(),
            ));
        }
        let Some(obj) = v.as_object() else {
            return Err(ResolveError::ToolFailed {
                code: 0,
                stderr_tail: "non-object".into(),
            });
        };
        if obj.get("has_drm").and_then(Value::as_bool) == Some(true) {
            return Err(ResolveError::Unavailable(
                "the stream is DRM-protected".into(),
            ));
        }
        let url = obj
            .get("url")
            .and_then(Value::as_str)
            .filter(|u| u.starts_with("https://"))
            .map(str::to_owned)
            .ok_or_else(|| {
                ResolveError::Unavailable("no stream URL for the selected format".into())
            })?;
        let itag = obj
            .get("format_id")
            .and_then(Value::as_str)
            .and_then(|s| s.split('-').next()?.parse().ok())
            .or_else(|| query_param(&url, "itag")?.parse().ok())
            .ok_or_else(|| ResolveError::Unavailable("the selected format has no itag".into()))?;
        let mime = query_param(&url, "mime")
            .filter(|m| m.contains('/'))
            .unwrap_or_else(|| {
                match obj.get("ext").and_then(Value::as_str) {
                    Some("m4a" | "mp4") => "audio/mp4",
                    Some("webm") => "audio/webm",
                    _ => "application/octet-stream",
                }
                .to_string()
            });
        let abr = obj.get("abr").and_then(Value::as_f64);
        let tbr = obj.get("tbr").and_then(Value::as_f64);
        let kbps = abr.or(tbr).filter(|k| k.is_finite() && *k > 0.0);
        let expires_at = expires_at_from_url(&url, now);
        let content_length = obj
            .get("filesize")
            .and_then(Value::as_u64)
            .or_else(|| query_param(&url, "clen")?.parse().ok());
        let duration = obj
            .get("duration")
            .and_then(Value::as_f64)
            .and_then(|d| Duration::try_from_secs_f64(d).ok())
            .filter(|d| !d.is_zero() && *d <= featherplay_core::model::MAX_LENGTH);
        let available_at = obj
            .get("available_at")
            .and_then(Value::as_u64)
            .and_then(crate::expiry::unix_secs);
        let video_title = obj
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let first_tag = obj
            .get("tags")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        Ok(ResolvedStream {
            hls: None,
            url,
            mime,
            itag,
            bitrate_kbps: kbps.map_or(0, |k| k.round() as u32),
            content_length,
            expires_at,
            duration,
            available_at,
            video_title,
            first_tag,
            loudness_db: None,
            via: Via::YtDlpDefault,
        })
    }

    fn arb_https_url() -> BoxedStrategy<String> {
        let opt_itag = prop::option::of(prop::sample::select(vec![140_u32, 251, 250, 0, 999]));
        let opt_mime = prop::option::of(prop::sample::select(vec![
            "audio%2Fwebm",
            "audio%2Fmp4",
            "invalid",
        ]));
        let opt_clen = prop::option::of(any::<u64>());
        let opt_expire = prop::option::of(prop_oneof![
            1_700_000_000_u64..2_000_000_000_u64,
            Just(u64::MAX),
        ]);
        (opt_itag, opt_mime, opt_clen, opt_expire)
            .prop_map(|(itag, mime, clen, expire)| {
                let mut params = Vec::new();
                if let Some(i) = itag {
                    params.push(format!("itag={i}"));
                }
                if let Some(m) = mime {
                    params.push(format!("mime={m}"));
                }
                if let Some(c) = clen {
                    params.push(format!("clen={c}"));
                }
                if let Some(e) = expire {
                    params.push(format!("expire={e}"));
                }
                if params.is_empty() {
                    "https://rr1.googlevideo.com/videoplayback".to_string()
                } else {
                    format!(
                        "https://rr1.googlevideo.com/videoplayback?{}",
                        params.join("&")
                    )
                }
            })
            .boxed()
    }

    fn arb_field_or_wrong(good: BoxedStrategy<Value>) -> BoxedStrategy<Option<Value>> {
        prop_oneof![
            3 => good.prop_map(Some),
            1 => Just(None),
            1 => arb_json_value().prop_map(Some),
        ]
        .boxed()
    }

    fn f64_value(x: f64) -> Value {
        Number::from_f64(x).map_or_else(|| Value::Number(0.into()), Value::Number)
    }

    /// Generates structured `yt-dlp` JSON entries with a realistic mix of valid, missing,
    /// and wrong-typed values for every field.
    fn arb_ytdlp_entries() -> BoxedStrategy<Vec<(String, Value)>> {
        let has_drm = prop_oneof![
            5 => Just(None),
            2 => Just(Some(Value::Bool(false))),
            1 => Just(Some(Value::Bool(true))),
            1 => arb_json_value().prop_map(Some),
        ];
        let url = prop_oneof![
            5 => arb_https_url().prop_map(|u| Some(Value::String(u))),
            1 => Just(Some(Value::String("http://insecure.example/v?itag=140".into()))),
            1 => Just(None),
            1 => arb_json_value().prop_map(Some),
        ];
        let format_id = arb_field_or_wrong(
            prop_oneof![
                Just(Value::String("251".into())),
                Just(Value::String("140".into())),
                Just(Value::String("251-12".into())),
                Just(Value::String("140-drc".into())),
                Just(Value::String("-3".into())),
                any::<u32>().prop_map(|n| Value::String(n.to_string())),
                arb_tricky_string().prop_map(Value::String),
            ]
            .boxed(),
        );
        let ext = arb_field_or_wrong(
            prop::sample::select(vec!["webm", "m4a", "mp4", "opus", ""])
                .prop_map(|s| Value::String(s.into()))
                .boxed(),
        );
        let abr = arb_field_or_wrong(arb_finite_f64().prop_map(f64_value).boxed());
        let tbr = arb_field_or_wrong(arb_finite_f64().prop_map(f64_value).boxed());
        let filesize =
            arb_field_or_wrong(any::<u64>().prop_map(|n| Value::Number(n.into())).boxed());
        let duration = arb_field_or_wrong(arb_finite_f64().prop_map(f64_value).boxed());
        let available_at = arb_field_or_wrong(
            prop_oneof![1_700_000_000_u64..2_000_000_000_u64, any::<u64>()]
                .prop_map(|n| Value::Number(n.into()))
                .boxed(),
        );
        let title = arb_field_or_wrong(arb_tricky_string().prop_map(Value::String).boxed());
        let tags = arb_field_or_wrong(
            prop::collection::vec(
                prop_oneof![
                    arb_tricky_string().prop_map(Value::String),
                    arb_json_value(),
                ],
                0..5,
            )
            .prop_map(Value::Array)
            .boxed(),
        );

        (
            has_drm,
            url,
            format_id,
            ext,
            abr,
            tbr,
            filesize,
            duration,
            available_at,
            title,
            tags,
        )
            .prop_map(
                |(
                    has_drm,
                    url,
                    format_id,
                    ext,
                    abr,
                    tbr,
                    filesize,
                    duration,
                    available_at,
                    title,
                    tags,
                )| {
                    let fields: [(&str, Option<Value>); 11] = [
                        ("has_drm", has_drm),
                        ("url", url),
                        ("format_id", format_id),
                        ("ext", ext),
                        ("abr", abr),
                        ("tbr", tbr),
                        ("filesize", filesize),
                        ("duration", duration),
                        ("available_at", available_at),
                        ("title", title),
                        ("tags", tags),
                    ];
                    fields
                        .into_iter()
                        .filter_map(|(k, v)| v.map(|v| (k.to_owned(), v)))
                        .collect()
                },
            )
            .boxed()
    }

    /// Generates guaranteed-valid `yt-dlp` payload entries (so every case succeeds and tests
    /// perturbation invariance without filtering).
    fn arb_valid_ytdlp_entries() -> BoxedStrategy<Vec<(String, Value)>> {
        (
            arb_https_url(),
            any::<u32>(),
            prop::sample::select(vec!["webm", "m4a", "mp4", "other"]),
            prop::option::of(0.1_f64..1000.0_f64),
            prop::option::of(0.1_f64..1000.0_f64),
            prop::option::of(any::<u64>()),
            prop::option::of(0.1_f64..86_400.0_f64),
            prop::option::of(1_700_000_000_u64..2_000_000_000_u64),
            prop::option::of(arb_tricky_string()),
            prop::option::of(prop::collection::vec(arb_tricky_string(), 0..4)),
        )
            .prop_map(
                |(url, itag, ext, abr, tbr, filesize, duration, available_at, title, tags)| {
                    let mut entries = vec![
                        ("has_drm".to_owned(), Value::Bool(false)),
                        ("url".to_owned(), Value::String(url)),
                        ("format_id".to_owned(), Value::String(itag.to_string())),
                        ("ext".to_owned(), Value::String(ext.to_owned())),
                    ];
                    if let Some(a) = abr {
                        entries.push(("abr".to_owned(), f64_value(a)));
                    }
                    if let Some(t) = tbr {
                        entries.push(("tbr".to_owned(), f64_value(t)));
                    }
                    if let Some(f) = filesize {
                        entries.push(("filesize".to_owned(), Value::Number(f.into())));
                    }
                    if let Some(d) = duration {
                        entries.push(("duration".to_owned(), f64_value(d)));
                    }
                    if let Some(a) = available_at {
                        entries.push(("available_at".to_owned(), Value::Number(a.into())));
                    }
                    if let Some(t) = title {
                        entries.push(("title".to_owned(), Value::String(t)));
                    }
                    if let Some(ts) = tags {
                        entries.push((
                            "tags".to_owned(),
                            Value::Array(ts.into_iter().map(Value::String).collect()),
                        ));
                    }
                    entries
                },
            )
            .boxed()
    }

    fn assert_stream_invariants(stream: &ResolvedStream) -> Result<(), TestCaseError> {
        prop_assert!(stream.url.starts_with("https://"), "url={}", stream.url);
        prop_assert!(stream.mime.contains('/'), "mime={}", stream.mime);
        prop_assert_eq!(stream.via, Via::YtDlpDefault);
        prop_assert_eq!(stream.loudness_db, None);
        if let Some(title) = &stream.video_title {
            prop_assert!(!title.is_empty());
            prop_assert_eq!(title.as_str(), title.trim());
        }
        if let Some(tag) = &stream.first_tag {
            prop_assert!(!tag.is_empty());
            prop_assert_eq!(tag.as_str(), tag.trim());
        }
        if let Some(dur) = stream.duration {
            prop_assert!(!dur.is_zero());
        }
        Ok(())
    }

    proptest! {
        /// Streaming `parse_ytdlp_json` produces the exact same `ResolvedStream` (or same
        /// `Unavailable` error) as the `serde_json::Value` oracle across valid, missing,
        /// wrong-typed, and unknown fields in arbitrary key order.
        #[test]
        fn parse_ytdlp_json_matches_value_oracle(
            mut entries in arb_ytdlp_entries(),
            extra in arb_extra_entries(KNOWN_KEYS, 8),
            swaps in prop::collection::vec(any::<u8>(), 0..32),
        ) {
            let now = UNIX_EPOCH + Duration::from_secs(1_750_000_000);
            entries.extend(extra);
            let ordered = permute(entries, &swaps);
            let json = serialize_entries(&ordered);

            let got = parse_ytdlp_json(&json, now);
            let dom: Value = serde_json::from_str(&json).expect("valid JSON");
            let expected = oracle_parse_ytdlp_json(&dom, now);

            prop_assert_eq!(&got, &expected);
            if let Ok(stream) = &got {
                assert_stream_invariants(stream)?;
            }
        }

        /// Adding arbitrary extra unknown keys and permuting key order never changes the
        /// `ResolvedStream` parsed from a valid `yt-dlp` payload.
        #[test]
        fn parse_ytdlp_json_ignores_unknown_keys_and_key_order(
            base_entries in arb_valid_ytdlp_entries(),
            extra in arb_extra_entries(KNOWN_KEYS, 10),
            swaps in prop::collection::vec(any::<u8>(), 0..32),
        ) {
            let now = UNIX_EPOCH + Duration::from_secs(1_750_000_000);
            let clean_json = serialize_entries(&base_entries);
            let clean = parse_ytdlp_json(&clean_json, now).expect("valid payload must parse");
            assert_stream_invariants(&clean)?;

            let mut perturbed_entries = base_entries;
            perturbed_entries.extend(extra);
            let ordered = permute(perturbed_entries, &swaps);
            let perturbed_json = serialize_entries(&ordered);
            let perturbed = parse_ytdlp_json(&perturbed_json, now);

            prop_assert_eq!(perturbed, Ok(clean));
        }

        /// Any arbitrary JSON value produces the documented `Ok`/`Err` outcome without
        /// panicking: `null` -> `Unavailable`, non-object -> `ToolFailed`, object -> matches
        /// the DOM oracle.
        #[test]
        fn parse_ytdlp_json_handles_arbitrary_json_values(val in arb_json_value()) {
            let now = UNIX_EPOCH + Duration::from_secs(1_750_000_000);
            let json = serde_json::to_string(&val).unwrap();
            let got = parse_ytdlp_json(&json, now);
            let dom: Value = serde_json::from_str(&json).unwrap();
            match &dom {
                Value::Null => prop_assert!(matches!(got, Err(ResolveError::Unavailable(_)))),
                Value::Object(_) => {
                    prop_assert_eq!(&got, &oracle_parse_ytdlp_json(&dom, now));
                    if let Ok(stream) = &got {
                        assert_stream_invariants(stream)?;
                    }
                }
                _ => prop_assert!(
                    matches!(got, Err(ResolveError::ToolFailed { code: 0, .. })),
                    "expected ToolFailed {{ code: 0 }}, got {got:?}"
                ),
            }
        }

        /// Arbitrary raw Unicode strings never panic `parse_ytdlp_json`.
        #[test]
        fn parse_ytdlp_json_arbitrary_text_never_panics(input in arb_unicode_string()) {
            let now = UNIX_EPOCH + Duration::from_secs(1_750_000_000);
            if let Ok(stream) = parse_ytdlp_json(&input, now) {
                assert_stream_invariants(&stream)?;
            }
        }
    }

    #[test]
    fn positional_array_and_extreme_durations_are_handled_safely() {
        let now = UNIX_EPOCH + Duration::from_secs(1_750_000_000);
        // A JSON array must not be deserialized as positional YtDlpInfo struct fields.
        let arr = r#"[false, "https://rr1.googlevideo.com/videoplayback?itag=140", "140"]"#;
        assert!(matches!(
            parse_ytdlp_json(arr, now),
            Err(ResolveError::ToolFailed { code: 0, .. })
        ));
        // Overflowing, sub-nanosecond and week-long durations become `None` without panicking.
        let huge =
            r#"{"url":"https://rr1.googlevideo.com/videoplayback?itag=140","duration":1e300}"#;
        assert_eq!(parse_ytdlp_json(huge, now).unwrap().duration, None);
        let tiny =
            r#"{"url":"https://rr1.googlevideo.com/videoplayback?itag=140","duration":1e-308}"#;
        assert_eq!(parse_ytdlp_json(tiny, now).unwrap().duration, None);
        let long =
            r#"{"url":"https://rr1.googlevideo.com/videoplayback?itag=140","duration":604801.0}"#;
        assert_eq!(parse_ytdlp_json(long, now).unwrap().duration, None);
    }
}
