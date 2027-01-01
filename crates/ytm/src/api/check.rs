//! The independent read after a refusal. ytmapi-rs returns just the body.
//! Keep the status and the final address of this one request as well.
use reqwest::{StatusCode, Url};
use ytmapi_rs::auth::AuthToken;

use super::{YtMusic, http, query};
use crate::convert;

#[derive(Clone, Copy)]
pub(super) enum Check<'a> {
    Switcher(&'a str),
    Menu(&'a str),
    // A loopback server supplies the bytes, the fixture supplies the final HTTPS URL.
    #[cfg(test)]
    Recorded(&'a str, &'a str),
}

pub(super) const SWITCHER: Check<'static> = Check::Switcher(query::SWITCHER.0);
pub(super) const MENU: Check<'static> = Check::Menu(
    "https://music.youtube.com/youtubei/v1/account/account_menu?alt=json&prettyPrint=false",
);

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Evidence {
    SignedIn,
    SignedOut,
    Consent,
}

impl YtMusic {
    /// Called only after an authentication refusal. An unknown page or a broken
    /// transfer says nothing about the login. Never put a redirect URL in an error.
    pub(super) async fn check_account(&self, check: Check<'_>) -> Option<Evidence> {
        let (_, http, token) = self.account_snapshot().ok()?;
        let request = match check {
            Check::Switcher(url) => http.get(url),
            Check::Menu(url) => http.post(url).json(&serde_json::json!({
                "context": { "client": {
                    "clientName": "WEB_REMIX", "clientVersion": token.client_version(), "user": {}
                } }
            })),
            #[cfg(test)]
            Check::Recorded(url, _) => http.get(url),
        };
        let answer = http::signed_request(request, &token)
            .ok()?
            .send()
            .await
            .ok()?;
        let status = answer.status();
        if !matches!(status.as_u16(), 200 | 401 | 403) {
            return None;
        }
        let url = answer.url().clone();
        #[cfg(test)]
        let url = match check {
            Check::Recorded(_, to) => Url::parse(to).unwrap(),
            _ => url,
        };
        let body = http::sized_body(answer).await.ok()?;
        if let Some(active) = convert::account_check(&body) {
            return Some(if active {
                Evidence::SignedIn
            } else {
                Evidence::SignedOut
            });
        }
        if status != StatusCode::OK {
            return None;
        }
        google_page(&url, &body)
    }
}

/// Only a complete document at a known destination counts. Look for the form's
/// language-independent attributes, never for a translated title or sign-in link.
pub(super) fn google_page(url: &Url, body: &str) -> Option<Evidence> {
    if url.scheme() != "https" || url.port().is_some() {
        return None;
    }
    let body = body.trim();
    if !body
        .as_bytes()
        .last_chunk::<7>()?
        .eq_ignore_ascii_case(b"</html>")
    {
        return None;
    }
    let head = body[..body.floor_char_boundary(128 * 1024)].to_ascii_lowercase();
    if !(head.starts_with("<!doctype html") || head.starts_with("<html")) {
        return None;
    }
    let has = |start: &str, attributes: &[&str]| {
        head.split(start).skip(1).any(|part| {
            let Some((tag, _)) = part.split_once('>') else {
                return false;
            };
            attributes.iter().all(|&attr| {
                tag.trim_end_matches('/')
                    .split_ascii_whitespace()
                    .any(|a| a == attr)
            })
        })
    };
    match url.host_str()? {
        "accounts.google.com" | "accounts.youtube.com"
            if matches!(
                url.path(),
                "/ServiceLogin"
                    | "/signin/v2/identifier"
                    | "/v3/signin/identifier"
                    | "/signin/identifier"
            ) && (has("<input ", &[r#"id="identifierid""#, r#"name="identifier""#])
                || has("<form ", &[r#"id="gaia_loginform""#])) =>
        {
            Some(Evidence::SignedOut)
        }
        "consent.youtube.com" | "consent.google.com"
            if matches!(url.path(), "/m" | "/ml")
                && head.contains("<form")
                && has("<input ", &[r#"name="continue""#]) =>
        {
            Some(Evidence::Consent)
        }
        _ => None,
    }
}
