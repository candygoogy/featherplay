//! The relay's WebSocket, client side (RFC 6455, what a room needs): the upgrade goes
//! through reqwest, so it takes the proxy and TLS every other request takes; frames out are
//! masked text, frames in are the relay's small unmasked text frames.
//!
//! No timers beyond the room's own: while a socket is open, a `ping` text every
//! `KEEP_ALIVE`, which the relay answers `pong` without waking its room (its auto
//! response), and the socket counts as lost when nothing at all came for `SILENCE`.

use std::io;
use std::time::Duration;

use base64::Engine;
use reqwest::Url;
use reqwest::header::{CONNECTION, SEC_WEBSOCKET_ACCEPT, SEC_WEBSOCKET_KEY, UPGRADE};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::{ClientMsg, PROTOCOL, RelayMsg, RoomCode, read_message};
use crate::websocket::{self, CLOSE, CONTINUATION, PING, PONG, Peer, TEXT, accept_key};

/// The largest message read from the relay: its own are well under 8 KiB.
pub const MAX_MESSAGE: usize = 64 * 1024;
/// A `ping` this often while the socket is open.
pub const KEEP_ALIVE: Duration = Duration::from_secs(30);
/// Lost when nothing came this long (two keep-alives and some).
pub const SILENCE: Duration = Duration::from_secs(75);
/// How long the connection and upgrade may take.
const CONNECT: Duration = Duration::from_secs(10);
/// How long the relay may take to close after we did.
const GOODBYE: Duration = Duration::from_secs(1);
/// The most of a refusal's or a peek's body read: the relay's are a few dozen bytes.
const MAX_BODY: usize = 16 * 1024;

/// Normal closure.
const NORMAL: u16 = 1000;

/// Which room a socket opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// A new room, its code chosen by the relay.
    Create,
    /// A room by its code; `token` is the host's (brings the host back after a lost
    /// connection) or a guest's member token from its last time in this room.
    Join {
        code: RoomCode,
        token: Option<String>,
    },
}

/// Why the relay wouldn't open a socket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// No room has that code (now).
    NoRoom,
    /// The room has as many people as it takes.
    Full,
    /// Too many rooms made or codes tried from this address lately.
    RateLimited,
    /// The relay speaks another protocol: one of the two needs an update.
    Version,
    /// The host locked the room.
    Locked,
    /// The host removed this person from the room.
    Removed,
    /// The relay is down or out of its daily quota: "Listen together isn't available
    /// right now".
    Unavailable,
    /// Anything else, for the log.
    Other(String),
}

/// What a socket tells its owner.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The socket is open; the relay's welcome comes next.
    Opened,
    /// A message, checked (`RelayMsg::checked`).
    Message(Box<RelayMsg>),
    /// The relay refused the socket before it opened.
    Refused(Refusal),
    /// The connection failed or dropped (the reason is for the log).
    Lost(String),
    /// The owner closed it (its outbox ended).
    Closed,
}

/// The URL a socket for `target` opens on `relay` (`https://`, `wss://`, or `http://` and
/// `ws://` for a local relay).
pub fn socket_url(relay: &str, target: &Target, name: &str) -> Option<Url> {
    let relay = relay.trim().trim_end_matches('/');
    let http = if let Some(rest) = relay.strip_prefix("wss://") {
        format!("https://{rest}")
    } else if let Some(rest) = relay.strip_prefix("ws://") {
        format!("http://{rest}")
    } else {
        relay.to_string()
    };
    let mut url = Url::parse(&http).ok()?;
    if !matches!(url.scheme(), "https" | "http") {
        return None;
    }
    let room = match target {
        Target::Create => "new",
        Target::Join { code, .. } => code.as_str(),
    };
    url.path_segments_mut().ok()?.extend(["v1", "rooms", room]);
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("protocol", &PROTOCOL.to_string());
        q.append_pair("name", name);
        if let Target::Join { token: Some(t), .. } = target {
            q.append_pair("token", t);
        }
    }
    Some(url)
}

/// Opens a socket for `target` and runs it: `outbox`'s messages go out, the relay's come to
/// `on`, until either side ends it. The last event is `Refused`, `Lost` or `Closed`.
pub async fn run(
    relay: String,
    target: Target,
    name: String,
    mut outbox: mpsc::UnboundedReceiver<ClientMsg>,
    mut on: impl FnMut(Event) + Send,
) {
    let io = match connect(&relay, &target, &name).await {
        Ok(io) => io,
        Err(Opening::Refused(r)) => return on(Event::Refused(r)),
        Err(Opening::Failed(why)) => return on(Event::Lost(why)),
    };
    on(Event::Opened);
    let (rd, mut wr) = tokio::io::split(io);
    let (frames_tx, mut frames) = mpsc::channel(8);
    let reader = read_loop(rd, frames_tx);
    tokio::pin!(reader);
    let mut keep_alive = tokio::time::interval_at(Instant::now() + KEEP_ALIVE, KEEP_ALIVE);
    let mut heard = Instant::now();
    let mut json_buf = Vec::new();
    let mut frame_buf = Vec::new();
    let mut deliver = |text: &str| {
        if let Some(msg) = read_message(text).and_then(RelayMsg::checked) {
            on(Event::Message(Box::new(msg)));
        }
    };
    let end = loop {
        tokio::select! {
            msg = outbox.recv() => {
                let Some(msg) = msg else {
                    let _ = send_client_frame(&mut wr, &mut frame_buf, CLOSE, &NORMAL.to_be_bytes()).await;
                    break Event::Closed;
                };
                json_buf.clear();
                let _ = serde_json::to_writer(&mut json_buf, &msg);
                if let Err(e) = send_client_frame(&mut wr, &mut frame_buf, TEXT, &json_buf).await {
                    break Event::Lost(format!("write: {e}"));
                }
            }
            frame = frames.recv() => {
                heard = Instant::now();
                match frame {
                    Some(In::Text(text)) => deliver(&text),
                    Some(In::Ping(payload)) => {
                        if send_client_frame(&mut wr, &mut frame_buf, PONG, &payload).await.is_err() {
                            break Event::Lost("write failed".into());
                        }
                    }
                    Some(In::Close(code)) => {
                        let _ = send_client_frame(&mut wr, &mut frame_buf, CLOSE, &code.to_be_bytes()).await;
                        break Event::Lost(format!("closed by the relay ({code})"));
                    }
                    None => break Event::Lost("connection ended".into()),
                }
            }
            ended = &mut reader => {
                // What it read before it ended still counts: the relay's `ended` comes just
                // before its close, and `select!` may pick this branch first.
                while let Ok(frame) = frames.try_recv() {
                    if let In::Text(text) = frame {
                        deliver(&text);
                    }
                }
                break Event::Lost(ended);
            }
            _ = keep_alive.tick() => {
                if heard.elapsed() > SILENCE {
                    break Event::Lost("no answer".into());
                }
                if send_client_frame(&mut wr, &mut frame_buf, TEXT, b"ping").await.is_err() {
                    break Event::Lost("write failed".into());
                }
            }
        }
    };
    let _ = wr.shutdown().await;
    if matches!(end, Event::Closed) {
        // Closing over what the relay still sends resets the connection, and can take our last
        // message with it. So what comes is read, and let go, until the relay closes too.
        let rest = async {
            loop {
                tokio::select! {
                    _ = &mut reader => break,
                    Some(_) = frames.recv() => {}
                }
            }
        };
        let _ = tokio::time::timeout(GOODBYE, rest).await;
    }
    on(end);
}

/// What a room's code leads to, before joining: "Join Ana's room?".
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct Peek {
    pub code: String,
    /// The host's name (cleaned), `None` while the host is away.
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub members: u32,
    #[serde(default)]
    pub locked: bool,
}

/// Asks the relay who hosts `code`, without joining.
pub async fn peek(relay: &str, code: &RoomCode) -> Result<Peek, Refusal> {
    let target = Target::Join {
        code: code.clone(),
        token: None,
    };
    let mut url =
        socket_url(relay, &target, "").ok_or_else(|| Refusal::Other("not a URL".into()))?;
    url.path_segments_mut()
        .map_err(|()| Refusal::Other("not a URL".into()))?
        .push("peek");
    url.set_query(Some(&format!("protocol={PROTOCOL}")));
    let client = featherplay_proxy::client()
        .connect_timeout(CONNECT)
        .timeout(CONNECT)
        .build()
        .map_err(|e| Refusal::Other(format!("client: {e}")))?;
    let reply = client
        .get(url)
        .send()
        .await
        .map_err(|_| Refusal::Unavailable)?;
    let status = reply.status().as_u16();
    let body = short_body(reply, Instant::now() + CONNECT).await;
    if status != 200 {
        return Err(refusal(status, &body));
    }
    let mut peek: Peek =
        serde_json::from_str(&body).map_err(|e| Refusal::Other(format!("peek: {e}")))?;
    peek.host = peek
        .host
        .map(|h| super::clean_name(&h))
        .filter(|h| !h.is_empty());
    Ok(peek)
}

/// A refusal's or a peek's body: at most `MAX_BODY` bytes, read until `by`, so a relay that
/// streams one without end, or stalls, can't fill memory or hold the room's opening. What
/// came by then is the body.
async fn short_body(mut reply: reqwest::Response, by: Instant) -> String {
    let mut body = Vec::new();
    while body.len() < MAX_BODY {
        match tokio::time::timeout_at(by, reply.chunk()).await {
            Ok(Ok(Some(chunk))) => {
                let room = MAX_BODY - body.len();
                body.extend_from_slice(&chunk[..chunk.len().min(room)]);
            }
            _ => break,
        }
    }
    String::from_utf8_lossy(&body).into_owned()
}

enum Opening {
    Refused(Refusal),
    Failed(String),
}

async fn connect(relay: &str, target: &Target, name: &str) -> Result<reqwest::Upgraded, Opening> {
    let url = socket_url(relay, target, name)
        .ok_or_else(|| Opening::Failed("the relay's address isn't a URL".into()))?;
    let client = featherplay_proxy::client()
        .http1_only()
        .connect_timeout(CONNECT)
        .build()
        .map_err(|e| Opening::Failed(format!("client: {e}")))?;
    let mut key = [0u8; 16];
    getrandom::fill(&mut key).map_err(|e| Opening::Failed(e.to_string()))?;
    let key = base64::engine::general_purpose::STANDARD.encode(key);
    // The whole opening, a refusal's body included, within `CONNECT`.
    let by = Instant::now() + CONNECT;
    let reply = tokio::time::timeout_at(
        by,
        client
            .get(url)
            .header(CONNECTION, "Upgrade")
            .header(UPGRADE, "websocket")
            .header("Sec-WebSocket-Version", "13")
            .header(SEC_WEBSOCKET_KEY, &key)
            .send(),
    )
    .await
    .map_err(|_| Opening::Failed("timed out".into()))?
    // Without the URL: it carries the room's code, the name and the reconnect token, and the
    // reason goes to the log, which people paste into chats.
    .map_err(|e| Opening::Failed(format!("connect: {}", e.without_url())))?;
    let status = reply.status();
    if status != reqwest::StatusCode::SWITCHING_PROTOCOLS {
        let body = short_body(reply, by).await;
        return Err(Opening::Refused(refusal(status.as_u16(), &body)));
    }
    let accepted = reply
        .headers()
        .get(SEC_WEBSOCKET_ACCEPT)
        .is_some_and(|v| v.as_bytes() == accept_key(&key).as_bytes());
    if !accepted {
        return Err(Opening::Failed(
            "the relay's accept key doesn't match".into(),
        ));
    }
    reply
        .upgrade()
        .await
        .map_err(|e| Opening::Failed(format!("upgrade: {e}")))
}

/// The relay's answer to an upgrade it refused: a status and `{"error": "..."}`.
pub fn refusal(status: u16, body: &str) -> Refusal {
    let code = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("error")?.as_str().map(str::to_string));
    match (status, code.as_deref()) {
        (_, Some("no_room")) | (404, None) => Refusal::NoRoom,
        (_, Some("full")) => Refusal::Full,
        (_, Some("rate_limited")) => Refusal::RateLimited,
        (_, Some("locked")) => Refusal::Locked,
        (_, Some("removed")) => Refusal::Removed,
        (_, Some("protocol")) | (426, None) => Refusal::Version,
        // Cloudflare's own pages: a Worker over its quota, or down.
        (429 | 500..=599, _) => Refusal::Unavailable,
        (s, c) => Refusal::Other(format!("HTTP {s} {}", c.unwrap_or(""))),
    }
}

/// Encodes a client frame (final, masked with a fresh mask) into `out` and writes it.
async fn send_client_frame<W: AsyncWrite + Unpin>(
    wr: &mut W,
    out: &mut Vec<u8>,
    opcode: u8,
    payload: &[u8],
) -> io::Result<()> {
    let mut mask = [0u8; 4];
    // A mask only has to be unpredictable to the page of a browser; zeros still frame.
    let _ = getrandom::fill(&mut mask);
    write_masked_frame(out, opcode, payload, mask);
    wr.write_all(out).await
}

fn write_masked_frame(out: &mut Vec<u8>, opcode: u8, payload: &[u8], mask: [u8; 4]) {
    out.clear();
    out.reserve(payload.len() + 14);
    websocket::header(out, opcode, payload.len(), true);
    out.extend_from_slice(&mask);
    out.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
}

#[cfg(test)]
fn masked_frame(opcode: u8, payload: &[u8], mask: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::new();
    write_masked_frame(&mut out, opcode, payload, mask);
    out
}

/// The relay's side of a socket, for tests that stand in for the relay (feature
/// `test-support`): the accept key, its unmasked frames, and a client's masked frames read.
#[cfg(feature = "test-support")]
pub mod relay_side {
    use super::*;

    /// `Sec-WebSocket-Accept` for a client's `Sec-WebSocket-Key`.
    pub fn accept(key: &str) -> String {
        accept_key(key)
    }

    /// A text frame, as the relay sends one.
    pub fn text(msg: &str) -> Vec<u8> {
        crate::websocket::frame(TEXT, msg.as_bytes())
    }

    /// A normal close, as the relay sends one.
    pub fn close() -> Vec<u8> {
        crate::websocket::frame(CLOSE, &NORMAL.to_be_bytes())
    }

    /// A client's next text (its own `ping` included); `None` once it closes. Its pings and
    /// pongs are skipped.
    pub async fn read_text<R: AsyncRead + Unpin>(rd: &mut R) -> io::Result<Option<String>> {
        loop {
            let f = websocket::read_frame(rd, Peer::Client, MAX_MESSAGE).await?;
            match f.opcode {
                TEXT => return Ok(Some(String::from_utf8_lossy(&f.payload).into_owned())),
                CLOSE => return Ok(None),
                _ => {}
            }
        }
    }
}

/// A whole message or a control frame from the relay.
#[derive(Debug, PartialEq)]
enum In {
    Text(String),
    Ping(Vec<u8>),
    /// The relay's close code (1005 when it gave none).
    Close(u16),
}

/// Reads frames into messages (joining fragments, `MAX_MESSAGE` in all) until the
/// connection ends or breaks the protocol; returns why.
async fn read_loop<R: AsyncRead + Unpin>(mut rd: R, out: mpsc::Sender<In>) -> String {
    let mut parts: Option<(u8, Vec<u8>)> = None;
    loop {
        let frame = match websocket::read_frame(&mut rd, Peer::Server, MAX_MESSAGE).await {
            Ok(f) => f,
            Err(e) => return format!("read: {e}"),
        };
        let msg = match frame.opcode {
            PING => Some(In::Ping(frame.payload)),
            PONG => None,
            CLOSE => {
                let code = frame
                    .payload
                    .get(..2)
                    .map_or(1005, |b| u16::from_be_bytes([b[0], b[1]]));
                Some(In::Close(code))
            }
            op => {
                let (kind, data) = match (op, parts.take()) {
                    (CONTINUATION, Some((kind, mut started))) => {
                        if started.len() + frame.payload.len() > MAX_MESSAGE {
                            return "a message too large".into();
                        }
                        started.extend_from_slice(&frame.payload);
                        (kind, started)
                    }
                    (CONTINUATION, None) => return "a stray continuation".into(),
                    (_, Some(_)) => return "a new message inside another".into(),
                    // Unfragmented (the common case): reuse `frame.payload` without copying.
                    (op, None) => (op, frame.payload),
                };
                if !frame.fin {
                    parts = Some((kind, data));
                    None
                } else if kind == TEXT {
                    match String::from_utf8(data) {
                        Ok(text) => Some(In::Text(text)),
                        Err(_) => return "text that isn't UTF-8".into(),
                    }
                } else {
                    // Binary: nothing the relay sends.
                    None
                }
            }
        };
        let closing = matches!(msg, Some(In::Close(_)));
        if let Some(msg) = msg
            && out.send(msg).await.is_err()
        {
            return "closed".into();
        }
        if closing {
            return "closed by the relay".into();
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use tokio::io::AsyncReadExt;

    use super::*;
    use crate::websocket::{Frame, frame};

    fn read_from(bytes: &[u8]) -> io::Result<Frame> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime");
        rt.block_on(websocket::read_frame(
            &mut &bytes[..],
            Peer::Server,
            MAX_MESSAGE,
        ))
    }

    fn messages(bytes: Vec<u8>) -> (Vec<In>, String) {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime");
        rt.block_on(async move {
            let (tx, mut rx) = mpsc::channel(64);
            let why = read_loop(&bytes[..], tx).await;
            let mut got = Vec::new();
            while let Ok(m) = rx.try_recv() {
                got.push(m);
            }
            (got, why)
        })
    }

    #[test]
    fn urls_name_the_room_and_the_protocol() {
        let code = RoomCode::parse("abcd2345").unwrap();
        let join = Target::Join {
            code,
            token: Some("t0k".into()),
        };
        let url = socket_url("wss://relay.example/", &join, "Ana & Bo").unwrap();
        assert_eq!(
            url.as_str(),
            "https://relay.example/v1/rooms/ABCD-2345?protocol=1&name=Ana+%26+Bo&token=t0k"
        );
        let url = socket_url("http://127.0.0.1:8787", &Target::Create, "x").unwrap();
        assert_eq!(
            url.as_str(),
            "http://127.0.0.1:8787/v1/rooms/new?protocol=1&name=x"
        );
        assert_eq!(socket_url("", &Target::Create, "x"), None);
        assert_eq!(socket_url("ftp://a.b", &Target::Create, "x"), None);
    }

    /// A local server that answers one request with `head` then `body`, then either streams
    /// without end (`endless`) or stalls.
    async fn answering(head: &'static str, body: &'static str, endless: bool) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut conn, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 1024];
            let _ = conn.read(&mut buf).await;
            let _ = conn.write_all(head.as_bytes()).await;
            let _ = conn.write_all(body.as_bytes()).await;
            let fill = [b'x'; 8192];
            while endless && conn.write_all(&fill).await.is_ok() {}
            tokio::time::sleep(Duration::from_secs(30)).await;
        });
        url
    }

    async fn reply_from(url: &str) -> reqwest::Response {
        reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .get(url)
            .send()
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_refusals_body_is_capped_and_timed() {
        let head = "HTTP/1.1 403 Forbidden\r\nContent-Length: 1000000000\r\n\r\n";
        let url = answering(head, "", true).await;
        let body = short_body(reply_from(&url).await, Instant::now() + CONNECT).await;
        assert_eq!(body.len(), MAX_BODY, "an endless body is cut");

        let url = answering(head, r#"{"error":"locked"}"#, false).await;
        let started = Instant::now();
        let body = short_body(
            reply_from(&url).await,
            Instant::now() + Duration::from_millis(300),
        )
        .await;
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "a stalled body ends"
        );
        assert_eq!(refusal(403, &body), Refusal::Locked);
    }

    /// A connection that fails says why, without the address: it carries the room's code, the
    /// name and the token, and the reason goes to the log.
    #[tokio::test]
    async fn a_failed_connection_keeps_the_room_out_of_its_reason() {
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let target = Target::Join {
            code: RoomCode::parse("WXYZ-9999").unwrap(),
            token: Some("tok3n-secret".into()),
        };
        let Err(Opening::Failed(why)) =
            connect(&format!("ws://127.0.0.1:{port}"), &target, "Ana").await
        else {
            panic!("a closed port fails");
        };
        assert!(why.starts_with("connect: "), "{why}");
        for secret in ["WXYZ", "tok3n", "Ana", "127.0.0.1"] {
            assert!(!why.contains(secret), "{secret} in {why}");
        }
    }

    /// A host that quits opens a socket just to leave. What the relay greets it with is still
    /// on its way then, and closing over that must not cost the relay the message.
    #[tokio::test]
    async fn the_last_message_arrives_though_the_relay_was_still_talking() {
        use tokio::io::AsyncReadExt;
        let relay = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", relay.local_addr().unwrap());
        let (out, outbox) = mpsc::unbounded_channel();
        out.send(ClientMsg::Leave).unwrap();
        drop(out);
        let run = run(address, Target::Create, "Ana".into(), outbox, |_| {});
        let client = tokio::spawn(run);

        let (mut io, _) = relay.accept().await.unwrap();
        let mut asked = Vec::new();
        while !asked.ends_with(b"\r\n\r\n") {
            asked.push(io.read_u8().await.unwrap());
        }
        let asked = String::from_utf8(asked).unwrap();
        let key = asked.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("sec-websocket-key")
                .then(|| value.trim())
        });
        let accept = accept_key(key.unwrap());
        let mut greeting = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Accept: {accept}\r\n\r\n"
        )
        .into_bytes();
        // More than the client can have read by the time it is through.
        for _ in 0..400 {
            greeting.extend(websocket::frame(TEXT, &[b'x'; 20_000]));
        }
        io.write_all(&greeting).await.unwrap();
        let heard = websocket::read_frame(&mut io, Peer::Client, MAX_MESSAGE).await;
        let heard = heard.expect("the message got lost");
        assert_eq!(heard.payload, br#"{"type":"leave"}"#);
        drop(io);
        client.await.unwrap();
    }

    #[test]
    fn refusals_read_the_relays_reason() {
        assert_eq!(refusal(404, r#"{"error":"no_room"}"#), Refusal::NoRoom);
        assert_eq!(refusal(403, r#"{"error":"full"}"#), Refusal::Full);
        assert_eq!(
            refusal(429, r#"{"error":"rate_limited"}"#),
            Refusal::RateLimited
        );
        assert_eq!(
            refusal(429, "<html>error 1027</html>"),
            Refusal::Unavailable
        );
        assert_eq!(refusal(503, ""), Refusal::Unavailable);
        assert_eq!(refusal(403, r#"{"error":"removed"}"#), Refusal::Removed);
        assert_eq!(refusal(426, r#"{"error":"protocol"}"#), Refusal::Version);
        assert!(matches!(refusal(400, "oops"), Refusal::Other(_)));
    }

    #[test]
    fn client_frames_are_masked() {
        let f = masked_frame(TEXT, b"hi", [1, 2, 3, 4]);
        assert_eq!(f, [0x81, 0x82, 1, 2, 3, 4, b'h' ^ 1, b'i' ^ 2]);
        assert_eq!(
            &masked_frame(TEXT, &[0; 300], [0; 4])[..4],
            [0x81, 0x80 | 126, 1, 44]
        );
    }

    #[test]
    fn fragments_join_and_control_frames_come_between() {
        let mut bytes = vec![0x01, 3];
        bytes.extend_from_slice(b"{\"t");
        bytes.extend(frame(PING, b"p"));
        bytes.extend([0x80, 2]);
        bytes.extend_from_slice(b"\"}");
        bytes.extend(frame(CLOSE, &1000u16.to_be_bytes()));
        let (got, why) = messages(bytes);
        assert_eq!(
            got,
            [
                In::Ping(b"p".to_vec()),
                In::Text("{\"t\"}".into()),
                In::Close(1000)
            ]
        );
        assert_eq!(why, "closed by the relay");
    }

    #[test]
    fn a_masked_or_huge_frame_is_refused() {
        assert!(read_from(&masked_frame(TEXT, b"x", [1, 1, 1, 1])).is_err());
        let mut huge = vec![0x81, 127];
        huge.extend_from_slice(&65_537u64.to_be_bytes());
        assert_eq!(
            read_from(&huge).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        let limit = frame(TEXT, &vec![0; 65_536]);
        assert_eq!(read_from(&limit).unwrap().payload.len(), 65_536);
    }

    proptest! {
        /// A relay frame is read back as sent, whatever form its length takes.
        #[test]
        fn a_relay_frame_is_read_back(
            (opcode, payload) in prop_oneof![
                (Just(TEXT), prop::collection::vec(any::<u8>(), 0..70_000)),
                (prop::sample::select(vec![CLOSE, PING, PONG]),
                    prop::collection::vec(any::<u8>(), 0..=125)),
            ],
        ) {
            let bytes = frame(opcode, &payload);
            let f = read_from(&bytes);
            if payload.len() > MAX_MESSAGE {
                prop_assert!(f.is_err());
            } else {
                let f = f.unwrap();
                prop_assert_eq!((f.fin, f.opcode), (true, opcode));
                prop_assert_eq!(f.payload, payload);
            }
        }

        /// Any bytes give messages or an end, never a panic, and never a message larger
        /// than `MAX_MESSAGE`.
        #[test]
        fn any_bytes_give_small_messages(bytes in prop::collection::vec(any::<u8>(), 0..600)) {
            let (got, _) = messages(bytes);
            for m in got {
                if let In::Text(t) = m {
                    prop_assert!(t.len() <= MAX_MESSAGE);
                }
            }
        }

        /// A text cut into fragments at any points reads back whole.
        #[test]
        fn fragments_read_back_whole(text in "\\PC{0,300}", cuts in prop::collection::vec(any::<prop::sample::Index>(), 0..4)) {
            let data = text.as_bytes();
            let mut at: Vec<usize> = cuts.iter().map(|c| c.index(data.len() + 1)).collect();
            at.sort_unstable();
            at.dedup();
            let mut bounds = vec![0];
            bounds.extend(at.into_iter().filter(|&a| a > 0 && a < data.len()));
            bounds.push(data.len());
            let mut bytes = Vec::new();
            let n = bounds.len() - 1;
            for i in 0..n {
                let mut f = frame(if i == 0 { TEXT } else { CONTINUATION }, &data[bounds[i]..bounds[i + 1]]);
                if i + 1 < n {
                    f[0] &= 0x7F;
                }
                bytes.extend(f);
            }
            let (got, _) = messages(bytes);
            prop_assert_eq!(got, vec![In::Text(text)]);
        }
    }
}
