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
    /// The cover's hover text: the album, or "Paused".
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
        np.album.as_deref().and_then(field)
    } else {
        Some(paused().to_string())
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
        image: np
            .art_url
            .as_deref()
            .and_then(art_url)
            .or_else(|| fallback_art(np.track_id.as_deref())),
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

    /// Shows the card as a Listening activity.
    pub fn set(&mut self, card: &Card) -> Result<(), SendError> {
        self.send(Some(activity(card)))
    }

    /// Removes the activity.
    pub fn clear(&mut self) -> Result<(), SendError> {
        self.send(None)
    }

    fn send(&mut self, activity: Option<Activity<'_>>) -> Result<(), SendError> {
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
) -> Result<(), SendError> {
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
                return Ok(());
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

/// The cover URL for Discord's `assets.large_image`, if it is a valid `https://` URL
/// within Discord's URL limit (`MAX_URL`). A cut URL would point nowhere, so a URL over
/// the limit is shortened only when a shorter valid URL can be formed: stripping the
/// query string from `i.ytimg.com/vi/` (or `vi_webp/`) thumbnails, or dropping
/// googleusercontent image options after the size (`=w544-h544-l90-rj` becomes `=w544-h544`).
pub fn art_url(url: &str) -> Option<String> {
    if !url.starts_with("https://")
        || url.len() <= "https://".len()
        || url.bytes().any(|b| b <= b' ' || b == 0x7f)
    {
        return None;
    }
    if url.len() <= MAX_URL {
        return Some(url.to_string());
    }
    if url.starts_with("https://i.ytimg.com/vi/") || url.starts_with("https://i.ytimg.com/vi_webp/")
    {
        let (base, _) = url.split_once('?')?;
        return (base.len() <= MAX_URL).then(|| base.to_string());
    }
    let (base, opts) = url.rsplit_once('=')?;
    if base.len() >= MAX_URL || base.contains('?') {
        return None;
    }
    let mut size = opts.split('-').filter(|o| o.starts_with(['w', 'h', 's']));
    let first = size.next()?;
    let mut short = String::with_capacity((base.len() + 1 + opts.len()).min(MAX_URL));
    short.push_str(base);
    short.push('=');
    short.push_str(first);
    for opt in size {
        short.push('-');
        short.push_str(opt);
        if short.len() > MAX_URL {
            return None;
        }
    }
    (short.len() <= MAX_URL).then_some(short)
}

/// Fallback thumbnail URL from a video ID when no usable cover URL was provided.
pub fn fallback_art(track_id: Option<&str>) -> Option<String> {
    const PREFIX: &str = "https://i.ytimg.com/vi/";
    const SUFFIX: &str = "/hqdefault.jpg";
    let id = track_id.filter(|id| {
        !id.is_empty()
            && PREFIX.len() + id.len() + SUFFIX.len() <= MAX_URL
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    })?;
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
        assert_eq!(exchange(&mut client, ask("2"), IPC_WAIT).await, Ok(()));

        peer.write_all(&[1, 0, 0]).await.unwrap();
        assert!(matches!(
            exchange(&mut client, ask("3"), wait).await,
            Err(SendError::Gone(_))
        ));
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
