//! The WebSocket at `/api/v1/ws` (RFC 6455, the small part a push-only server needs): the
//! handshake, unmasked text frames out, and from the client only close and ping are acted
//! on. No timers: an idle socket costs nothing, and the server sends no pings.

use std::io;
use std::sync::Arc;
use std::time::SystemTime;

use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::header::{
    CONNECTION, HeaderMap, HeaderName, HeaderValue, SEC_WEBSOCKET_ACCEPT, SEC_WEBSOCKET_KEY,
    SEC_WEBSOCKET_VERSION, UPGRADE,
};
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, watch};

use super::routes::{empty, error};
use super::{Shared, Snapshot, events};
use crate::websocket::{self, CLOSE, Frame, PING, PONG, Peer, TEXT, accept_key, frame};

/// The largest frame read from a client. Clients have nothing to say; this is room for a
/// close reason or a ping.
const MAX_FRAME: usize = 1024;

/// "Going away": the server stops.
const GOING_AWAY: u16 = 1001;

/// Answers the upgrade request with 101 and runs the socket on its own task.
pub(super) fn upgrade(mut req: Request<Incoming>, shared: &Shared) -> Response<Full<Bytes>> {
    let h = req.headers();
    let is_ws = has_token(h, &UPGRADE, "websocket")
        && has_token(h, &CONNECTION, "upgrade")
        && h.get(SEC_WEBSOCKET_VERSION).is_some_and(|v| v == "13");
    let key = h.get(SEC_WEBSOCKET_KEY).and_then(|v| v.to_str().ok());
    let (true, Some(key)) = (is_ws, key) else {
        return error(
            StatusCode::BAD_REQUEST,
            "websocket_expected",
            "This route is a WebSocket (version 13).",
        );
    };
    let accept = accept_key(key.trim());
    let Ok(slot) = Arc::clone(&shared.sockets).try_acquire_owned() else {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "too_many_sockets",
            "Too many WebSockets are open.",
        );
    };
    let on_upgrade = hyper::upgrade::on(&mut req);
    let state = shared.state.clone();
    super::spawn_boxed(async move {
        let _slot = slot;
        if let Ok(upgraded) = on_upgrade.await {
            session(TokioIo::new(upgraded), state).await;
        }
    });
    let mut reply = empty(StatusCode::SWITCHING_PROTOCOLS);
    let headers = reply.headers_mut();
    headers.insert(UPGRADE, HeaderValue::from_static("websocket"));
    headers.insert(CONNECTION, HeaderValue::from_static("Upgrade"));
    if let Ok(v) = accept.parse() {
        headers.insert(SEC_WEBSOCKET_ACCEPT, v);
    }
    reply
}

/// Whether a comma-separated header lists `token` (any case).
fn has_token(h: &HeaderMap, name: &HeaderName, token: &str) -> bool {
    h.get_all(name)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|t| t.trim().eq_ignore_ascii_case(token))
}

/// How a client's side ended.
enum Ended {
    /// It sent a close frame with this payload (its status code and reason).
    Close(Vec<u8>),
    /// It went away or broke the protocol.
    Gone,
}

/// Reads the client's frames: pings go to the writer as pongs to send.
async fn read_loop<R: AsyncRead + Unpin>(mut rd: R, pongs: mpsc::Sender<Vec<u8>>) -> Ended {
    loop {
        match websocket::read_frame(&mut rd, Peer::Client, MAX_FRAME).await {
            Ok(Frame {
                opcode: CLOSE,
                payload,
                ..
            }) => return Ended::Close(payload),
            Ok(Frame {
                opcode: PING,
                payload,
                ..
            }) => {
                if pongs.send(payload).await.is_err() {
                    return Ended::Gone;
                }
            }
            // Text, binary and pongs: nothing to do.
            Ok(_) => {}
            Err(_) => return Ended::Gone,
        }
    }
}

/// One client: the whole state first, then the changes as they come, until the client
/// closes or the server stops.
async fn session<S>(io: S, mut state: watch::Receiver<Snapshot>)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (rd, mut wr) = tokio::io::split(io);
    let (pong_tx, mut pongs) = mpsc::channel(4);
    let reader = read_loop(rd, pong_tx);
    tokio::pin!(reader);

    let mut sent = state.borrow_and_update().clone();
    let first = events::player_info(&sent, SystemTime::now());
    if send_text(&mut wr, &first.to_string()).await.is_err() {
        return;
    }
    loop {
        tokio::select! {
            ended = &mut reader => {
                // Echo the close, as RFC 6455 asks (its first two bytes are the code).
                if let Ended::Close(payload) = ended {
                    let code = payload.get(..2).unwrap_or_default();
                    let _ = wr.write_all(&frame(CLOSE, code)).await;
                }
                break;
            }
            Some(ping) = pongs.recv() => {
                if wr.write_all(&frame(PONG, &ping)).await.is_err() {
                    break;
                }
            }
            changed = state.changed() => {
                if changed.is_err() {
                    // The server stopped.
                    let _ = wr.write_all(&frame(CLOSE, &GOING_AWAY.to_be_bytes())).await;
                    break;
                }
                let next = state.borrow_and_update().clone();
                let evs = events::events(&sent, &next, SystemTime::now());
                if evs.is_empty() {
                    continue;
                }
                for ev in &evs {
                    if send_text(&mut wr, &ev.to_string()).await.is_err() {
                        return;
                    }
                }
                sent = next;
            }
        }
    }
    let _ = wr.shutdown().await;
}

async fn send_text<W: AsyncWrite + Unpin>(wr: &mut W, text: &str) -> io::Result<()> {
    wr.write_all(&frame(TEXT, text.as_bytes())).await
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::websocket::{BINARY, CONTINUATION};

    #[test]
    fn the_accept_key_is_rfc_6455s_example() {
        assert_eq!(
            accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn frames_carry_their_length() {
        assert_eq!(frame(TEXT, b"hi"), [0x81, 2, b'h', b'i']);
        let long = frame(TEXT, &[0; 300]);
        assert_eq!(&long[..4], [0x81, 126, 1, 44]);
        assert_eq!(long.len(), 304);
        let huge = frame(BINARY, &[0; 70_000]);
        assert_eq!(&huge[..2], [0x82, 127]);
        assert_eq!(u64::from_be_bytes(huge[2..10].try_into().unwrap()), 70_000);
    }

    #[test]
    fn client_frames_require_a_mask_and_obey_data_and_control_limits() {
        let refused = |bytes: &[u8]| {
            assert_eq!(
                read_from(bytes).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
        };
        refused(&frame(TEXT, b"hi"));
        let mut big = vec![0x81, 0x80 | 127];
        big.extend_from_slice(&(10_000u64).to_be_bytes());
        refused(&big);

        let masked = |op, fin, bytes: &[u8]| client_frame(op, fin, bytes, [1, 2, 3, 4], 0);
        let ping = read_from(&masked(PING, true, b"abc")).expect("masked ping");
        assert_eq!((ping.opcode, ping.payload.as_slice()), (PING, &b"abc"[..]));
        refused(&masked(PING, false, b"abc"));
        refused(&masked(PING, true, &[0; 126]));
        let data = read_from(&masked(TEXT, true, &[0; 1024])).expect("at the limit");
        assert_eq!(data.payload.len(), 1024);
        refused(&masked(TEXT, true, &[0; 1025]));
    }

    /// Reads one frame from `bytes` to completion: reading a slice never waits.
    fn read_from(bytes: &[u8]) -> io::Result<Frame> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime");
        rt.block_on(websocket::read_frame(
            &mut &bytes[..],
            Peer::Client,
            MAX_FRAME,
        ))
    }

    /// A client frame of `opcode` and `payload`, masked with `mask`, its length written
    /// in the 7-bit, 16-bit or 64-bit form (`wide`: 0, 1 or 2; any that holds it).
    fn client_frame(opcode: u8, fin: bool, payload: &[u8], mask: [u8; 4], wide: u8) -> Vec<u8> {
        let n = payload.len();
        let mut out = vec![if fin { 0x80 } else { 0 } | opcode];
        match wide {
            0 if n <= 125 => out.push(0x80 | n as u8),
            0 | 1 => {
                out.push(0x80 | 126);
                out.extend_from_slice(&(n as u16).to_be_bytes());
            }
            _ => {
                out.push(0x80 | 127);
                out.extend_from_slice(&(n as u64).to_be_bytes());
            }
        }
        out.extend_from_slice(&mask);
        out.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        out
    }

    proptest! {
        /// A masked frame the server takes is read back as sent, whatever its mask and
        /// the form its length is written in.
        #[test]
        fn a_client_frame_is_read_back(
            (opcode, fin, payload) in prop_oneof![
                (prop::sample::select(vec![CONTINUATION, TEXT, BINARY]), any::<bool>(),
                    prop::collection::vec(any::<u8>(), 0..=MAX_FRAME)),
                (prop::sample::select(vec![CLOSE, PING, PONG]), Just(true),
                    prop::collection::vec(any::<u8>(), 0..=125)),
            ],
            mask in any::<[u8; 4]>(),
            wide in 0u8..3,
        ) {
            let f = read_from(&client_frame(opcode, fin, &payload, mask, wide)).unwrap();
            prop_assert_eq!((f.fin, f.opcode), (fin, opcode));
            prop_assert_eq!(f.payload, payload);
        }

        /// Any bytes give a frame or an error, never a panic, and never a payload larger
        /// than the server takes.
        #[test]
        fn any_bytes_give_a_small_frame_or_an_error(bytes in prop::collection::vec(any::<u8>(), 0..1200)) {
            if let Ok(f) = read_from(&bytes) {
                prop_assert!(f.payload.len() <= MAX_FRAME);
            }
        }
    }
}
