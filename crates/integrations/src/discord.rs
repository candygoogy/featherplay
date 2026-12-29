//! Discord Rich Presence: "Listening to featherplay" with the title and artist (each a
//! link), the album, the cover, the track's time and a "Play song" button, as the
//! settings' [`DiscordOptions`] ask.
//!
//! [`card`] builds what the profile shows without touching Discord, so it can be tested;
//! [`Discord::set`] sends a card. The caller waits for Discord's reply on its own
//! thread, never on the UI thread.

use std::cell::Cell;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use discord_rich_presence::activity::{
    Activity, ActivityType, Assets, Button, StatusDisplayType, Timestamps,
};
use featherplay_core::tr;
use featherplay_store::{DiscordOptions, DiscordStatusText, DiscordTime};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::NowPlaying;

/// Discord rejects longer activity strings.
const MAX_FIELD: usize = 128;
/// Discord rejects shorter activity strings.
const MIN_FIELD: usize = 2;
/// Discord rejects longer URLs.
const MAX_URL: usize = 256;
/// The button's label (Pear's says "Play on …" with the site's name).
pub fn play_label() -> &'static str {
    tr!("Play song")
}
/// The cover's hover text while paused.
pub fn paused() -> &'static str {
    tr!("Paused")
}

/// The longest prefix of `s` that fits in `max_bytes` and ends on a char boundary.
pub fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// What the profile shows: one activity, ready to send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    /// The title.
    pub details: String,
    pub details_url: Option<String>,
    /// The artist or the current lyric.
    pub state: Option<String>,
    pub state_url: Option<String>,
    pub image: Option<String>,
    /// The third line and the cover's hover text: the album, or "Paused".
    pub image_text: Option<String>,
    pub image_url: Option<String>,
    /// Unix ms. Both for the progress bar, `start` alone for the time elapsed.
    pub start: Option<i64>,
    pub end: Option<i64>,
    pub status_text: DiscordStatusText,
    /// The label and the URL.
    pub button: Option<(String, String)>,
}

/// The card for `np`, read at `read_at` (its position was current then).
pub fn card(np: &NowPlaying, read_at: SystemTime, o: &DiscordOptions) -> Card {
    let (start, end) = match (o.time, timeline(np, read_at)) {
        (DiscordTime::Bar, Some((s, e))) => (Some(s), Some(e)),
        (DiscordTime::Elapsed, Some((s, _))) => (Some(s), None),
        _ => (None, None),
    };
    let song = link("https://music.youtube.com/watch?v=", np.track_id.as_deref());
    let image_text = if np.playing {
        // A single is often named after its only song.
        np.album
            .as_deref()
            .filter(|a| *a != np.title)
            .and_then(field)
    } else {
        Some(paused().to_string())
    };
    let image = match np.art_url.as_deref() {
        Some(url) if is_private_art(url) => None,
        art => art
            .and_then(art_url)
            .or_else(|| fallback_art(np.track_id.as_deref())),
    };
    Card {
        details: field(&np.title).unwrap_or_else(|| tr!("Unknown title").into()),
        details_url: song.clone().filter(|_| o.links),
        state: field(&np.artist),
        state_url: link(
            "https://music.youtube.com/channel/",
            np.artist_id.as_deref(),
        )
        .filter(|_| o.links),
        image,
        image_text,
        image_url: link("https://music.youtube.com/browse/", np.album_id.as_deref())
            .filter(|_| o.links),
        start,
        end,
        status_text: if o.live_lyrics && o.lyric_status {
            DiscordStatusText::Title
        } else {
            o.status_text
        },
        button: song
            .filter(|_| o.play_button)
            .map(|url| (play_label().to_string(), url)),
    }
}

/// A line from the player's synced lyrics. Never log the text or send it for another song.
#[derive(Clone, PartialEq, Eq)]
pub struct Lyric {
    pub track_id: String,
    pub text: String,
}

impl std::fmt::Debug for Lyric {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lyric").finish_non_exhaustive()
    }
}

/// Strips control characters and BiDi overrides and collapses whitespace to single spaces.
fn clean_inline(s: &str) -> String {
    let stripped: String = s
        .chars()
        .map(|c| match c {
            '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}' => ' ',
            c => c,
        })
        .filter(|&c| {
            !c.is_control()
                && !matches!(
                    c,
                    '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{206f}'
                )
        })
        .collect();
    stripped.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Render the two text fields for both the preview and the actual activity.
/// Expand only the template, never placeholders inside titles or lyrics.
pub fn add_lyric(card: &mut Card, np: &NowPlaying, options: &DiscordOptions, lyric: &Lyric) {
    if !options.live_lyrics || !np.playing || np.track_id.as_ref() != Some(&lyric.track_id) {
        return;
    }
    let text = clean_inline(&lyric.text);
    if text.is_empty() {
        return;
    }
    let title = clean_inline(&np.title);
    let artist = clean_inline(&np.artist);
    let format = options.lyric_format.trim();
    let format = if !format.is_empty() && DiscordOptions::valid_lyric_format(format) {
        format
    } else {
        DiscordOptions::DEFAULT_LYRIC_FORMAT
    };
    let mut pieces = format.split('{');
    let mut rendered = String::from(pieces.next().unwrap_or_default());
    for piece in pieces {
        let replacement = [
            ("lyrics}", text.as_str()),
            ("title}", title.as_str()),
            ("artist}", artist.as_str()),
        ]
        .into_iter()
        .find_map(|(key, value)| piece.strip_prefix(key).map(|rest| (value, rest)));
        let (value, rest) = replacement.unwrap_or(("{", piece));
        rendered.push_str(truncate_utf8(value, MAX_FIELD));
        rendered.push_str(rest);
        if rendered.len() >= MAX_FIELD {
            break;
        }
    }
    let Some(rendered) = field(&rendered) else {
        return;
    };
    // The album would read as another line of the lyrics.
    card.image_text = None;
    // An artist status needs the artist in the state field. In other modes
    // put both credits on the first line and give the lyric the whole second line.
    if !options.lyric_status
        && options.status_text == DiscordStatusText::Artist
        && card.state.is_some()
    {
        card.details = field(&format!(
            "{} · {rendered}",
            truncate_utf8(&card.details, 60)
        ))
        .unwrap_or_else(|| card.details.clone());
    } else {
        if let Some(artist) = &card.state {
            card.details = truncate_utf8(&format!("{} · {artist}", card.details), MAX_FIELD).into();
        }
        card.state = Some(rendered);
        card.state_url = None;
        // Discord calls the second line "state", normally the artist.
        card.status_text = if options.lyric_status {
            DiscordStatusText::Artist
        } else {
            options.status_text
        };
    }
}

/// `s` trimmed and cut to Discord's limit, padded to its minimum with blank braille
/// (as Pear does, so a one-letter title isn't refused); `None` when it's empty.
fn field(s: &str) -> Option<String> {
    let clean = clean_inline(s);
    let s = truncate_utf8(&clean, MAX_FIELD);
    if s.is_empty() {
        return None;
    }
    let mut s = s.to_string();
    while s.chars().count() < MIN_FIELD {
        s.push('\u{2800}');
    }
    Some(s)
}

/// `card` as the Listening activity [`Discord::set`] sends. Discord shows the button to
/// everyone who sees the activity but its own user.
pub fn activity(card: &Card) -> Activity<'_> {
    let mut activity = Activity::new()
        .activity_type(ActivityType::Listening)
        .status_display_type(match card.status_text {
            DiscordStatusText::App => StatusDisplayType::Name,
            DiscordStatusText::Artist => StatusDisplayType::State,
            DiscordStatusText::Title => StatusDisplayType::Details,
        })
        .details(card.details.as_str());
    if let Some(url) = &card.details_url {
        activity = activity.details_url(url.as_str());
    }
    if let Some(state) = &card.state {
        activity = activity.state(state.as_str());
    }
    if let Some(url) = &card.state_url {
        activity = activity.state_url(url.as_str());
    }
    if card.start.is_some() || card.end.is_some() {
        let mut t = Timestamps::new();
        if let Some(start) = card.start {
            t = t.start(start);
        }
        if let Some(end) = card.end {
            t = t.end(end);
        }
        activity = activity.timestamps(t);
    }
    if card.image.is_some() || card.image_text.is_some() {
        let mut assets = Assets::new();
        if let Some(image) = &card.image {
            assets = assets.large_image(image.as_str());
            if let Some(url) = &card.image_url {
                assets = assets.large_url(url.as_str());
            }
        }
        if let Some(text) = &card.image_text {
            assets = assets.large_text(text.as_str());
        }
        activity = activity.assets(assets);
    }
    if let Some((label, url)) = &card.button {
        activity = activity.buttons(vec![Button::new(label.as_str(), url.as_str())]);
    }
    activity
}

/// Timeout for checking Discord's public media proxy URL for a new cover.
pub const COVER_CHECK_TIMEOUT: Duration = Duration::from_secs(5);

/// Result of checking Discord's public media proxy URL for an accepted cover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoverCheck {
    /// 2xx with an `image/*` content type.
    Ok,
    /// Definite failure: 4xx (other than 429) or a 2xx response that is not an image.
    Failed,
    /// Inconclusive: 429, 5xx, redirect, timeout, or network error.
    Uncertain,
}

/// Validates a Discord `mp:external/...` asset value and returns the plain relative path
/// (`external/...`) safe to append to `https://media.discordapp.net/`.
pub fn parse_external_asset(raw: &str) -> Option<&str> {
    let path = raw.strip_prefix("mp:")?;
    validate_external_path(path)
}

/// Validates a relative `external/...` media proxy path (no authority, query, fragment,
/// traversal, backslash, control/non-ASCII bytes, or percent-encoded path separators).
pub fn validate_external_path(path: &str) -> Option<&str> {
    const MAX_PATH: usize = 512;
    let tail = path.strip_prefix("external/")?;
    if path.len() > MAX_PATH
        || tail.is_empty()
        || !path.bytes().all(|b| b > b' ' && b < 0x7f)
        || path.contains(['?', '#', '\\', '@', ':'])
        // A URL would encode these, and point somewhere else than the path says.
        || path.contains(['<', '>', '"', '`', '{', '}', '^'])
    {
        return None;
    }
    let bytes = path.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = |b: u8| match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                b'A'..=b'F' => Some(b - b'A' + 10),
                _ => None,
            };
            let val = (hex(*bytes.get(i + 1)?)? << 4) | hex(*bytes.get(i + 2)?)?;
            if val <= b' ' || val == 0x7f || matches!(val, b'/' | b'\\' | b'.') {
                return None;
            }
            i += 3;
            continue;
        }
        i += 1;
    }
    let mut segments = 0usize;
    for seg in tail.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return None;
        }
        segments += 1;
    }
    (segments >= 2).then_some(path)
}

/// Extracts and validates Discord's `mp:external/...` path from an accepted
/// `SET_ACTIVITY` reply. Returns `None` when no cover was sent or the reply carries
/// no `mp:external/...` asset (for example an arRPC bridge).
pub fn external_asset_path(reply: &Value, sent_image: bool) -> Option<String> {
    if !sent_image {
        return None;
    }
    let raw = reply
        .pointer("/data/assets/large_image")
        .and_then(Value::as_str)?;
    parse_external_asset(raw).map(str::to_owned)
}

/// Builds the fixed-host public Discord media proxy URL for a validated `external/...` path.
pub fn external_media_url(path: &str) -> Option<String> {
    let path = validate_external_path(path)?;
    Some(format!("https://media.discordapp.net/{path}"))
}

/// Classifies a response from Discord's media proxy using only status and `Content-Type`.
pub fn classify_media_response(status: u16, content_type: Option<&str>) -> CoverCheck {
    if (200..300).contains(&status) {
        let is_image = content_type
            .and_then(|ct| ct.split(';').next())
            .map(str::trim)
            .is_some_and(|mime| mime.to_ascii_lowercase().starts_with("image/"));
        if is_image {
            CoverCheck::Ok
        } else {
            CoverCheck::Failed
        }
    } else if (400..500).contains(&status) && status != 429 {
        CoverCheck::Failed
    } else {
        CoverCheck::Uncertain
    }
}

/// Checks Discord's public media proxy URL using the app's shared HTTP client
/// (proxy and DNS settings respected, redirects disabled), reading only the status
/// and `Content-Type` header and dropping the response body.
pub async fn check_external_asset(path: &str) -> CoverCheck {
    check_external_asset_at(
        &featherplay_proxy::shared_api_client(),
        "https://media.discordapp.net",
        path,
        COVER_CHECK_TIMEOUT,
    )
    .await
}

/// Same as [`check_external_asset`], against an explicit client, base URL and timeout.
pub async fn check_external_asset_at(
    client: &reqwest::Client,
    base: &str,
    path: &str,
    timeout: Duration,
) -> CoverCheck {
    let Some(path) = validate_external_path(path) else {
        return CoverCheck::Uncertain;
    };
    let url = format!("{}/{path}", base.trim_end_matches('/'));
    let Ok(resp) = client
        .get(&url)
        .header(reqwest::header::USER_AGENT, "featherplay")
        .timeout(timeout)
        .send()
        .await
    else {
        return CoverCheck::Uncertain;
    };
    let status = resp.status().as_u16();
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    drop(resp);
    classify_media_response(status, content_type.as_deref())
}

/// Why sending failed.
#[derive(Debug, PartialEq, Eq)]
pub enum SendError {
    /// The pipe is gone: Discord quit or restarted.
    Gone(String),
    /// Discord answered but refused the activity; the connection is fine.
    Refused(String),
    /// Discord took the activity and gave no answer in time, as it does past its limit on
    /// updates. It may still show it; the connection can be used again.
    NoAnswer,
}

impl std::fmt::Display for SendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SendError::Gone(e) => write!(f, "connection lost: {e}"),
            SendError::Refused(e) => write!(f, "Discord refused the activity: {e}"),
            SendError::NoAnswer => write!(f, "no answer from Discord"),
        }
    }
}

/// A connection to the local Discord client. Keep discord-rich-presence's activity
/// format, but its blocking transport doesn't expose the socket to set a deadline.
/// This runtime only drives the pipe on the existing presence thread.
pub struct Discord {
    pipe: Pipe,
    runtime: tokio::runtime::Runtime,
    nonce: u64,
}

const IPC_WAIT: Duration = Duration::from_secs(3);

#[cfg(windows)]
type Pipe = tokio::net::windows::named_pipe::NamedPipeClient;
#[cfg(unix)]
type Pipe = tokio::net::UnixStream;

#[cfg(windows)]
async fn open_pipe() -> Option<Pipe> {
    let session = featherplay_platform::peer::own_session()?;
    first_served_in(
        session,
        (0..10).map(|i| format!(r"\\?\pipe\discord-ipc-{i}")),
    )
}

/// The first of the pipes `names` that opens and that a program in the Windows session
/// `session` serves. Another user of the PC can serve a pipe under any free name, so what
/// answers there needn't be this user's Discord.
#[cfg(windows)]
fn first_served_in(session: u32, mut names: impl Iterator<Item = String>) -> Option<Pipe> {
    let opts = tokio::net::windows::named_pipe::ClientOptions::new();
    names.find_map(|name| {
        let pipe = opts.open(name).ok()?;
        (featherplay_platform::peer::server_session(&pipe) == Some(session)).then_some(pipe)
    })
}

#[cfg(unix)]
async fn open_pipe() -> Option<Pipe> {
    // Match discord-rich-presence's desktop, Flatpak and Snap search order.
    use std::{env, path::PathBuf};
    for key in ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"] {
        let Some(dir) = env::var_os(key).filter(|s| !s.is_empty()) else {
            continue;
        };
        let mut dir = PathBuf::from(dir);
        if key == "XDG_RUNTIME_DIR" && env::var_os("SNAP").is_some() {
            dir.pop();
        }
        for i in 0..10 {
            let name = format!("discord-ipc-{i}");
            for sub in [
                "",
                "app/com.discordapp.Discord",
                "app/dev.vencord.Vesktop",
                ".flatpak/com.discordapp.Discord/xdg-run",
                ".flatpak/dev.vencord.Vesktop/xdg-run",
                "snap.discord-canary",
                "snap.discord",
            ] {
                let user = featherplay_platform::peer::own_user();
                if let Some(pipe) = served_by(user, &dir.join(sub).join(&name)).await {
                    return Some(pipe);
                }
            }
        }
    }
    None
}

/// The socket at `path`, if a program of `user`'s serves it: some of the folders searched can
/// be ones that other users write to.
#[cfg(unix)]
async fn served_by(user: u32, path: &std::path::Path) -> Option<Pipe> {
    let pipe = Pipe::connect(path).await.ok()?;
    (pipe.peer_cred().ok()?.uid() == user).then_some(pipe)
}

impl Discord {
    /// `None` if Discord isn't running (no IPC pipe) or the handshake fails.
    pub fn connect(client_id: &str) -> Option<Discord> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?;
        let pipe = runtime.block_on(async {
            let mut pipe = tokio::time::timeout(IPC_WAIT, open_pipe()).await.ok()??;
            exchange(&mut pipe, json!({"v": 1, "client_id": client_id}), IPC_WAIT)
                .await
                .ok()?;
            Some(pipe)
        })?;
        Some(Discord {
            pipe,
            runtime,
            nonce: 0,
        })
    }

    /// Shows the card as a Listening activity and returns Discord's validated
    /// `external/...` media proxy path when present.
    pub fn set(&mut self, card: &Card) -> Result<Option<String>, SendError> {
        let sent_image = card.image.is_some();
        let reply = self.send(Some(activity(card)))?;
        Ok(external_asset_path(&reply, sent_image))
    }

    /// Removes the activity.
    pub fn clear(&mut self) -> Result<(), SendError> {
        self.send(None).map(|_| ())
    }

    fn send(&mut self, activity: Option<Activity<'_>>) -> Result<Value, SendError> {
        self.nonce += 1;
        let request = json!({
            "cmd": "SET_ACTIVITY",
            "args": {"pid": std::process::id(), "activity": activity},
            "nonce": self.nonce.to_string(),
        });
        self.runtime
            .block_on(exchange(&mut self.pipe, request, IPC_WAIT))
    }
}

impl From<std::io::Error> for SendError {
    fn from(e: std::io::Error) -> Self {
        Self::Gone(e.to_string())
    }
}

async fn write_frame(
    pipe: &mut (impl AsyncWrite + Unpin),
    opcode: u32,
    body: &[u8],
) -> std::io::Result<()> {
    let mut header = [0; 8];
    header[..4].copy_from_slice(&opcode.to_le_bytes());
    header[4..].copy_from_slice(&(body.len() as u32).to_le_bytes());
    pipe.write_all(&header).await?;
    pipe.write_all(body).await
}

/// One deadline covers the whole exchange, including partial reads and pings.
/// A late reply to an earlier song must never acknowledge the current one.
async fn exchange(
    pipe: &mut (impl AsyncRead + AsyncWrite + Unpin),
    request: Value,
    wait: Duration,
) -> Result<Value, SendError> {
    let nonce = request.get("nonce");
    // Not in the middle of a frame, so the pipe is good for the next request.
    let between_frames = Cell::new(false);
    tokio::time::timeout(wait, async {
        write_frame(
            pipe,
            u32::from(nonce.is_some()),
            request.to_string().as_bytes(),
        )
        .await?;
        loop {
            let mut header = [0u8; 8];
            between_frames.set(true);
            pipe.read_exact(&mut header[..1]).await?;
            between_frames.set(false);
            pipe.read_exact(&mut header[1..]).await?;
            let len = frame_len(&header)
                .ok_or_else(|| SendError::Gone(format!("a reply over {MAX_FRAME} bytes")))?;
            let mut body = vec![0u8; len];
            pipe.read_exact(&mut body).await?;
            match u32::from_le_bytes(header[..4].try_into().unwrap()) {
                1 => {}
                3 => {
                    write_frame(pipe, 4, &body).await?;
                    continue;
                }
                4 => continue,
                _ => return Err(SendError::Gone("IPC closed or invalid opcode".into())),
            }
            let data: Value = serde_json::from_slice(&body)
                .map_err(|_| SendError::Gone("invalid IPC JSON".into()))?;
            if nonce.is_some() && data.get("nonce") != nonce {
                continue;
            }
            if data["evt"] == "ERROR" {
                // Error messages can echo the URL or client ID. Keep only the field or code.
                let message = data["data"]["message"].as_str().unwrap_or_default();
                if message.to_ascii_lowercase().contains("large_image") {
                    return Err(SendError::Refused("large_image".into()));
                }
                let code = data["data"]["code"].as_i64().unwrap_or_default();
                return Err(SendError::Refused(format!("code {code}")));
            }
            if nonce.is_none() && data["evt"] == "READY"
                || nonce.is_some() && data["cmd"] == "SET_ACTIVITY" && data["evt"].is_null()
            {
                return Ok(data);
            }
        }
    })
    .await
    .map_err(|_| match nonce {
        Some(_) if between_frames.get() => SendError::NoAnswer,
        _ => SendError::Gone("IPC timed out".into()),
    })?
}

/// The longest reply frame read from Discord: its answers to an activity are a few KB.
const MAX_FRAME: usize = 64 * 1024;

/// The body length an IPC frame's header (opcode, then length, both little-endian `u32`)
/// gives, if at most `MAX_FRAME`.
fn frame_len(header: &[u8; 8]) -> Option<usize> {
    let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
    usize::try_from(len).ok().filter(|&n| n <= MAX_FRAME)
}

/// The progress bar for `np`, read at `read_at`: the Unix times in ms the track started
/// (`read_at` minus the position) and ends (start plus the duration). Discord's bar runs
/// on the clock, so away from 1x both are in listening time (the song's divided by the
/// speed): the bar then ends when the song does. `None` while paused or when the duration
/// is unknown.
pub fn timeline(np: &NowPlaying, read_at: SystemTime) -> Option<(i64, i64)> {
    let duration = np.duration.filter(|d| !d.is_zero())?;
    if !np.playing {
        return None;
    }
    let ms = |d: Duration| i64::try_from(d.as_millis()).ok();
    let listening = |d: Duration| -> Option<Duration> {
        if !np.speed.is_finite() || np.speed <= 0.0 || np.speed == 1.0 {
            return Some(d);
        }
        Duration::try_from_secs_f64(d.as_secs_f64() / f64::from(np.speed)).ok()
    };
    let now = ms(read_at.duration_since(UNIX_EPOCH).ok()?)?;
    let start = now.checked_sub(ms(listening(np.position)?)?)?;
    let end = start.checked_add(ms(listening(duration)?)?)?;
    Some((start, end))
}

/// `prefix` + `id`, or `None` when there's no id or the URL is too long. A cut URL would
/// point somewhere else, so it's never cut.
fn link(prefix: &str, id: Option<&str>) -> Option<String> {
    let url = format!("{prefix}{}", id.filter(|id| !id.is_empty())?);
    (url.len() <= MAX_URL).then_some(url)
}

/// Private YouTube Music upload covers (`*.ytimg.com/vi_locker/...`) carry account-scoped
/// signed parameters and have no public video thumbnail for Discord's proxy to fetch.
pub fn is_private_art(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let Some((host, path)) = rest.split_once('/') else {
        return false;
    };
    !host.contains('@')
        && (host == "ytimg.com" || host.ends_with(".ytimg.com"))
        && path.starts_with("vi_locker/")
}

fn is_ytimg_host(host: &str) -> bool {
    let Some(sub) = host.strip_suffix(".ytimg.com") else {
        return false;
    };
    sub == "i"
        || (sub.starts_with('i') && sub.len() > 1 && sub[1..].bytes().all(|b| b.is_ascii_digit()))
}

fn is_video_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// Canonical, plain, stable JPEG cover URL for Discord's `assets.large_image`, within
/// Discord's URL limit (`MAX_URL`).
///
/// - Rejects private upload covers (`*.ytimg.com/vi_locker/...`) and malformed URLs.
/// - Normalizes Google image CDN covers (`lh3.googleusercontent.com`,
///   `yt3.googleusercontent.com`, `yt3.ggpht.com`, without a query string) to a single
///   square JPEG form (`=w544-h544-l90-rj`, or `=s544-rj` when the base is long) and
///   unifies `yt3.googleusercontent.com` onto `lh3.googleusercontent.com`, so every
///   surface and update for the same cover sends the same JPEG URL regardless of request
///   `Accept` headers.
/// - Normalizes YouTube video thumbnails (`i*.ytimg.com/vi/...` and `vi_webp/...`) to
///   plain `https://i.ytimg.com/vi/<id>/<variant>.jpg` with no expiring `sqp`/`rs` query
///   string and no WebP.
pub fn art_url(url: &str) -> Option<String> {
    const GUC_OPTS: &str = "=w544-h544-l90-rj";
    const GUC_SHORT_OPTS: &str = "=s544-rj";

    let rest = url.strip_prefix("https://")?;
    if rest.is_empty() || url.bytes().any(|b| b <= b' ' || b == 0x7f) {
        return None;
    }
    let (host, path_and_query) = rest.split_once('/')?;
    if host.is_empty()
        || host.contains('@')
        || path_and_query.is_empty()
        || path_and_query.starts_with(['?', '#'])
    {
        return None;
    }
    if is_private_art(url) {
        return None;
    }

    if is_ytimg_host(host) {
        let path = path_and_query.split(['?', '#']).next().unwrap_or_default();
        if let Some(tail) = path
            .strip_prefix("vi/")
            .or_else(|| path.strip_prefix("vi_webp/"))
        {
            let (id, file) = tail.split_once('/')?;
            if !is_video_id(id) || file.is_empty() || file.contains('/') {
                return None;
            }
            let stem = file
                .strip_suffix(".jpg")
                .or_else(|| file.strip_suffix(".jpeg"))
                .or_else(|| file.strip_suffix(".webp"))
                .unwrap_or("");
            let variant = match stem {
                "hq720" | "sddefault" | "hqdefault" | "mqdefault" | "maxresdefault" => stem,
                _ => "hqdefault",
            };
            let out = format!("https://i.ytimg.com/vi/{id}/{variant}.jpg");
            return (out.len() <= MAX_URL).then_some(out);
        }
        return (url.len() <= MAX_URL).then(|| url.to_string());
    }

    if matches!(
        host,
        "lh3.googleusercontent.com" | "yt3.googleusercontent.com" | "yt3.ggpht.com"
    ) {
        if path_and_query.contains(['?', '#']) {
            return (url.len() <= MAX_URL).then(|| url.to_string());
        }
        let canonical_host = if host == "yt3.googleusercontent.com" {
            "lh3.googleusercontent.com"
        } else {
            host
        };
        let last_slash = path_and_query.rfind('/');
        let seg_start = last_slash.map_or(0, |slash| slash + 1);
        let (base_path, had_opts) = match path_and_query[seg_start..].find('=') {
            Some(eq) => (&path_and_query[..seg_start + eq], true),
            None => (path_and_query, false),
        };
        if base_path.is_empty() || base_path.ends_with('/') {
            return None;
        }
        let last_seg = &base_path[seg_start..];
        if !had_opts && last_seg.contains('.') {
            let out = format!("https://{canonical_host}/{base_path}");
            return (out.len() <= MAX_URL).then_some(out);
        }
        let prefix = format!("https://{canonical_host}/{base_path}");
        for opts in [GUC_OPTS, GUC_SHORT_OPTS] {
            if prefix.len() + opts.len() <= MAX_URL {
                return Some(format!("{prefix}{opts}"));
            }
        }
        return None;
    }

    (url.len() <= MAX_URL).then(|| url.to_string())
}

/// Fallback thumbnail URL from a video ID when no usable cover URL was provided.
pub fn fallback_art(track_id: Option<&str>) -> Option<String> {
    const PREFIX: &str = "https://i.ytimg.com/vi/";
    const SUFFIX: &str = "/hqdefault.jpg";
    let id = track_id
        .filter(|id| PREFIX.len() + id.len() + SUFFIX.len() <= MAX_URL && is_video_id(id))?;
    Some(format!("{PREFIX}{id}{SUFFIX}"))
}

#[cfg(test)]
mod frame_tests {
    use super::*;

    #[tokio::test]
    async fn handshake_and_activity_accept_matching_replies_on_a_local_pipe() {
        #[cfg(windows)]
        let (mut client, mut peer) = {
            use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};
            let name = format!(r"\\?\pipe\featherplay-test-{}", std::process::id());
            let peer = ServerOptions::new()
                .first_pipe_instance(true)
                .create(&name)
                .unwrap();
            let client = ClientOptions::new().open(&name).unwrap();
            peer.connect().await.unwrap();
            (client, peer)
        };
        #[cfg(unix)]
        let (mut client, mut peer) = Pipe::pair().unwrap();
        for (request, response) in [
            (json!({"v":1, "client_id":"test"}), json!({"evt":"READY"})),
            (
                json!({"cmd":"SET_ACTIVITY", "nonce":"1"}),
                json!({"cmd":"SET_ACTIVITY", "nonce":"1", "evt":null}),
            ),
        ] {
            write_frame(&mut peer, 1, response.to_string().as_bytes())
                .await
                .unwrap();
            exchange(&mut client, request, IPC_WAIT).await.unwrap();
        }
    }

    /// A pipe served from another Windows session is passed over for the next name. The test
    /// can't start a program in another session, so it looks from one.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_pipe_of_another_session_is_passed_over() {
        use tokio::net::windows::named_pipe::ServerOptions;
        let mut random = [0; 8];
        getrandom::fill(&mut random).unwrap();
        let name = format!(
            r"\\?\pipe\featherplay-test-{:x}",
            u64::from_le_bytes(random)
        );
        let serve = || ServerOptions::new().create(&name).unwrap();
        let own = featherplay_platform::peer::own_session().unwrap();
        let names = || [format!("{name}-none"), name.clone()].into_iter();

        let _first = serve();
        assert!(first_served_in(own + 1, names()).is_none());
        let _second = serve();
        assert!(first_served_in(own, names()).is_some());
    }

    /// A socket that another user serves is left alone. The test can't be two users, so it
    /// looks as another one.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_socket_of_another_user_is_left_alone() {
        let mut random = [0; 8];
        getrandom::fill(&mut random).unwrap();
        let name = format!("featherplay-test-{:x}", u64::from_le_bytes(random));
        let path = std::env::temp_dir().join(name);
        let _server = tokio::net::UnixListener::bind(&path).unwrap();
        let own = featherplay_platform::peer::own_user();
        let others = served_by(own + 1, &path).await.is_some();
        let ours = served_by(own, &path).await.is_some();
        std::fs::remove_file(&path).unwrap();
        assert!(!others);
        assert!(ours);
    }

    #[tokio::test]
    async fn ping_and_stale_ack_do_not_hide_a_cover_refusal() {
        let (mut client, mut peer) = tokio::io::duplex(1024);
        write_frame(&mut peer, 3, b"ping").await.unwrap();
        write_frame(&mut peer, 1, br#"{"cmd":"SET_ACTIVITY","nonce":"1"}"#)
            .await
            .unwrap();
        write_frame(&mut peer, 1, br#"{"cmd":"SET_ACTIVITY","nonce":"2","evt":"ERROR","data":{"message":"assets.large_image: rejected URL"}}"#).await.unwrap();
        let request = json!({"cmd": "SET_ACTIVITY", "nonce": "2"});
        let sent = request.to_string();
        assert_eq!(
            exchange(&mut client, request, IPC_WAIT).await,
            Err(SendError::Refused("large_image".into()))
        );
        drop(client);
        let mut bytes = vec![];
        peer.read_to_end(&mut bytes).await.unwrap();
        assert_eq!(&bytes[8..8 + sent.len()], sent.as_bytes());
        assert_eq!(&bytes[8 + sent.len()..], b"\x04\0\0\0\x04\0\0\0ping");
    }

    #[tokio::test]
    async fn a_partial_handshake_reply_cannot_block_the_worker_forever() {
        let (mut client, mut peer) = tokio::io::duplex(1024);
        peer.write_all(&[1, 0, 0, 0, 10, 0, 0, 0, b'{'])
            .await
            .unwrap();
        let result = exchange(&mut client, json!({"v":1}), Duration::from_millis(10)).await;
        assert_eq!(result, Err(SendError::Gone("IPC timed out".into())));
    }

    /// Past its limit on updates, Discord answers late: that answer isn't taken for the next
    /// activity's, which goes over the same pipe.
    #[tokio::test]
    async fn an_activity_without_an_answer_leaves_the_pipe_usable() {
        let (mut client, mut peer) = tokio::io::duplex(1024);
        let ask = |nonce: &str| json!({"cmd": "SET_ACTIVITY", "nonce": nonce});
        let wait = Duration::from_millis(10);
        assert_eq!(
            exchange(&mut client, ask("1"), wait).await,
            Err(SendError::NoAnswer)
        );
        for nonce in ["1", "2"] {
            let answer = ask(nonce).to_string();
            write_frame(&mut peer, 1, answer.as_bytes()).await.unwrap();
        }
        assert_eq!(
            exchange(&mut client, ask("2"), IPC_WAIT).await,
            Ok(ask("2"))
        );

        peer.write_all(&[1, 0, 0]).await.unwrap();
        assert!(matches!(
            exchange(&mut client, ask("3"), wait).await,
            Err(SendError::Gone(_))
        ));
    }

    #[tokio::test]
    async fn accepted_activity_reply_extracts_valid_external_path_only() {
        let (mut client, mut peer) = tokio::io::duplex(4096);
        let cases = [
            (
                "1",
                json!({
                    "cmd": "SET_ACTIVITY",
                    "nonce": "1",
                    "evt": null,
                    "data": {
                        "name": "featherplay",
                        "assets": {
                            "large_image": "mp:external/hash123/https/lh3.googleusercontent.com/cover"
                        }
                    }
                }),
                Some("external/hash123/https/lh3.googleusercontent.com/cover"),
            ),
            (
                "2",
                json!({
                    "cmd": "SET_ACTIVITY",
                    "nonce": "2",
                    "evt": null,
                    "data": {
                        "name": "",
                        "assets": {
                            "large_image": "https://lh3.googleusercontent.com/cover=w544-h544-l90-rj"
                        }
                    }
                }),
                None,
            ),
            (
                "3",
                json!({
                    "cmd": "SET_ACTIVITY",
                    "nonce": "3",
                    "evt": null,
                    "data": {
                        "name": "featherplay",
                        "assets": {
                            "large_image": "mp:external/hash/../secret"
                        }
                    }
                }),
                None,
            ),
        ];
        for (nonce, reply, expected) in cases {
            write_frame(&mut peer, 1, reply.to_string().as_bytes())
                .await
                .unwrap();
            let got = exchange(
                &mut client,
                json!({"cmd": "SET_ACTIVITY", "nonce": nonce}),
                IPC_WAIT,
            )
            .await
            .unwrap();
            assert_eq!(external_asset_path(&got, true).as_deref(), expected);
            assert_eq!(external_asset_path(&got, false), None);
        }
    }

    #[tokio::test]
    async fn check_external_asset_classifies_200_404_non_image_redirect_and_timeout() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let first = std::str::from_utf8(&buf[..n])
                        .unwrap_or("")
                        .lines()
                        .next()
                        .unwrap_or("");
                    let path = first.split_whitespace().nth(1).unwrap_or("");
                    if path.contains("slow") {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                        return;
                    }
                    let resp = if path.contains("ok") {
                        "HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: 4\r\nConnection: close\r\n\r\nJFIF"
                    } else if path.contains("not-image") {
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
                    } else if path.contains("redir") {
                        "HTTP/1.1 302 Found\r\nLocation: https://evil.example/x.jpg\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    } else if path.contains("limit") {
                        "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    } else if path.contains("err500") {
                        "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    } else {
                        "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}"
                    };
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let base = format!("http://{addr}");
        let wait = Duration::from_millis(80);

        assert_eq!(
            check_external_asset_at(&client, &base, "external/h/ok", wait).await,
            CoverCheck::Ok
        );
        assert_eq!(
            check_external_asset_at(&client, &base, "external/h/missing", wait).await,
            CoverCheck::Failed
        );
        assert_eq!(
            check_external_asset_at(&client, &base, "external/h/not-image", wait).await,
            CoverCheck::Failed
        );
        assert_eq!(
            check_external_asset_at(&client, &base, "external/h/redir", wait).await,
            CoverCheck::Uncertain
        );
        assert_eq!(
            check_external_asset_at(&client, &base, "external/h/limit", wait).await,
            CoverCheck::Uncertain
        );
        assert_eq!(
            check_external_asset_at(&client, &base, "external/h/err500", wait).await,
            CoverCheck::Uncertain
        );
        assert_eq!(
            check_external_asset_at(&client, &base, "external/h/slow", wait).await,
            CoverCheck::Uncertain
        );
        server.abort();
    }

    #[test]
    fn a_reply_frame_longer_than_the_cap_is_refused() {
        let header = |len: u32| {
            let mut h = [0u8; 8];
            h[..4].copy_from_slice(&1u32.to_le_bytes());
            h[4..].copy_from_slice(&len.to_le_bytes());
            h
        };
        assert_eq!(frame_len(&header(512)), Some(512));
        assert_eq!(frame_len(&header(MAX_FRAME as u32)), Some(MAX_FRAME));
        assert_eq!(frame_len(&header(MAX_FRAME as u32 + 1)), None);
        assert_eq!(frame_len(&header(u32::MAX)), None);
    }
}
