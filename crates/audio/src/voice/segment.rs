//! A bounded whole response for a live fragment, playlist or packed AAC piece.
//! The caller decides which failures call for a fresh address.

use std::pin::Pin;
use std::time::Duration;

use reqwest::{Client, StatusCode, Url};

pub(super) enum Kind {
    Live,
    Playlist,
    Audio,
}

pub(super) struct Fragment {
    pub seq: u64,
    pub head: u64,
    pub bytes: Vec<u8>,
}

pub(super) enum Error {
    Cut,
    NoSequence,
    TooLarge,
    Status(StatusCode),
}

pub(super) fn client() -> reqwest::Result<Client> {
    featherplay_proxy::client()
        .http1_only()
        .retry(reqwest::retry::never())
        .redirect(reqwest::redirect::Policy::custom(|a| {
            if a.previous().len() < 3 && featherplay_proxy::media_url(a.url()) {
                a.follow()
            } else {
                a.stop()
            }
        }))
        .timeout(Duration::from_secs(8))
        .build()
}

// Keep one copy of the HTTP future across the live edge race and HLS tasks.
pub(super) fn read(
    http: &Client,
    url: Url,
    kind: Kind,
) -> Pin<Box<dyn Future<Output = Result<Fragment, Error>> + Send + '_>> {
    Box::pin(async move {
        let mut response = http.get(url).send().await.map_err(|_| Error::Cut)?;
        if response.status() != StatusCode::OK {
            return Err(Error::Status(response.status()));
        }
        let number = |name: &str| {
            response
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
                .ok_or(Error::NoSequence)
        };
        // Expired broadcasts can reply 200 without a sequence. Ask for
        // the broadcast again before reading a possibly endless response.
        let (seq, head, limit) = match kind {
            Kind::Live => (
                number("X-Sequence-Num")?,
                number("X-Head-Seqnum")?,
                512 << 10,
            ),
            Kind::Audio => (0, 0, 512 << 10),
            Kind::Playlist => (0, 0, 8 << 20),
        };
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| Error::Cut)? {
            if chunk.len() > limit - bytes.len() {
                return Err(Error::TooLarge);
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(Fragment { seq, head, bytes })
    })
}
