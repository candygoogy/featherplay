//! The InnerTube clients the native step asks, as data: what each sends and what its
//! answers need. Moving to another client YouTube still serves (as yt-dlp's
//! `INNERTUBE_CLIENTS` in `yt_dlp/extractor/youtube/_base.py` names them) is an entry here
//! and a place in `ORDER`.

use std::time::Duration;

use serde_json::{Value, json};

use super::{EmbedConfig, Player};
use crate::Via;

/// What a client sends as its version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Version {
    Fixed(&'static str),
    /// The embed page's (`EmbedConfig::client_version`, yt-dlp's when it has none).
    Page,
}

/// Which `signatureTimestamp` a client sends, and so which player answers its challenges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sts {
    /// None: its URLs come without challenges, and it needs no player.
    None,
    /// The kept page's player's, whichever variant it is.
    Player,
    /// The 8-digit form that ends in `001` (yt-dlp's `FORCE_STS_SUFFIX`), which only a `tcl`
    /// player has: on a page whose player isn't one, the client takes the `tcl` variant of
    /// it (`Inner::player_for`), skipped while that's installed in the background.
    #[cfg_attr(not(test), expect(dead_code, reason = "the spare TV client's"))]
    Suffix001,
}

/// What an answer with ads before the song (`available_at`) is to the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ads {
    /// No stream: the next client's answer may come without.
    Next,
    /// A stream that opens once they could be skipped, which the chain waits out.
    Wait,
}

/// One InnerTube client.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Client {
    /// `clientName`, and the `c=` of its stream URLs (`crate::health`).
    pub name: &'static str,
    /// `X-YouTube-Client-Name`.
    pub id: &'static str,
    pub version: Version,
    /// In the body and the `User-Agent` header.
    pub user_agent: &'static str,
    /// More fields of the body's `context.client` (the device).
    pub device: &'static [(&'static str, &'static str)],
    /// `context.thirdParty.embedUrl`, and `encryptedHostFlags` from the page: the
    /// embedded player's.
    pub embedded_in: Option<&'static str>,
    pub sts: Sts,
    /// Without a visitor it asks for a sign-in ("confirm you're not a bot").
    pub needs_visitor: bool,
    pub ads: Ads,
    pub timeout: Duration,
    /// Its answers are the kept page's visitor's: a failed one drops the page, and one
    /// without a URL asks once more from a fresh page (some visitors got none every time
    /// while new ones did, 2026-11-09).
    pub page_bound: bool,
    /// What its streams' `via` says.
    pub via: Via,
}

/// yt-dlp's `visionos` (one of its default clients since 2026.08.19) and NewPipe's only one.
/// On 2026-11-10 none of its 43 answers had ads before the song (the embedded client's: 12
/// of 22), and its URLs played to the end from their first byte, with no PO token. On
/// 2026-12-14 one install's URLs were refused past their first 256 KB or 1 MiB while a fresh
/// visitor's played: `crate::health` drops such a visitor. ANDROID_VR and TVHTML5_SIMPLY
/// answered without ads too, but without a PO token their URLs were refused after the
/// first MiB.
pub(crate) const VISIONOS: Client = Client {
    name: "VISIONOS",
    id: "101",
    // yt-dlp's (2026.10.26).
    version: Version::Fixed("1.02"),
    user_agent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15",
    device: &[
        ("deviceMake", "Apple"),
        ("deviceModel", "RealityDevice17,1"),
        ("osName", "visionOS"),
        ("osVersion", "26.5.23O471"),
    ],
    embedded_in: None,
    sts: Sts::None,
    needs_visitor: true,
    ads: Ads::Next,
    // Its answers took 91-154 ms (2026-11-10): one that takes longer goes on to the next
    // client rather than hold the song up.
    timeout: Duration::from_secs(3),
    page_bound: false,
    via: Via::NativeVisionOs,
};

/// A direct AAC stream for songs visionOS calls unavailable, including kids' songs.
pub(crate) const IOS_PRODUCER: Client = Client {
    name: "IOS_PRODUCER",
    id: "92",
    version: Version::Fixed("0.147.945"),
    user_agent: "com.google.ios.youtubeproducer/0.147.945 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)",
    device: &[
        ("deviceMake", "Apple"),
        ("deviceModel", "iPhone16,2"),
        ("osName", "iPhone"),
        ("osVersion", "18.3.2.22D82"),
    ],
    via: Via::NativeIosProducer,
    ..VISIONOS
};

/// yt-dlp's `tv_samsung` (2026.12.12), its first default client without cookies: full
/// HTTPS streams without a PO token, and URLs that played to their end fresh and 8 min
/// old on 2026-12-14. Most answers have ads before the song (~5 s), which a resolve ahead
/// waits out before the click. yt-dlp asks it with the player its TV page names (the `tcl`
/// one, as the embed page's now); this sends the kept page's player's timestamp.
pub(crate) const TV_SAMSUNG: Client = Client {
    name: "TVHTML5",
    id: "7",
    // yt-dlp's, which discards the version the TV page has (`DISCARD_FETCHED_CONFIG`).
    version: Version::Fixed("5.20260707"),
    user_agent: "Mozilla/5.0 (SMART-TV; Linux; Tizen 2.4.0) AppleWebKit/538.1 (KHTML, like Gecko) Version/2.4.0 TV Safari/538.1",
    device: &[
        ("deviceMake", "Samsung"),
        ("deviceModel", "UKS9800"),
        ("osName", "Tizen"),
        ("osVersion", "2.4.0"),
    ],
    embedded_in: None,
    sts: Sts::Player,
    needs_visitor: false,
    ads: Ads::Wait,
    timeout: Duration::from_secs(5),
    page_bound: false,
    via: Via::NativeTv,
};

/// yt-dlp's `tv_downgraded` (2026.12.12), its first default client with cookies: the same
/// client as `TV_SAMSUNG` with a Cobalt user agent, and the 8-digit timestamp it needs.
/// Kept to swap in should YouTube turn the Samsung one away.
#[cfg_attr(not(test), expect(dead_code, reason = "the spare TV client"))]
pub(crate) const TV_DOWNGRADED: Client = Client {
    name: "TVHTML5",
    id: "7",
    version: Version::Fixed("5.20260707"),
    user_agent: "Mozilla/5.0 (ChromiumStylePlatform) Cobalt/Version",
    device: &[],
    embedded_in: None,
    sts: Sts::Suffix001,
    needs_visitor: false,
    ads: Ads::Wait,
    timeout: Duration::from_secs(5),
    page_bound: false,
    via: Via::NativeTv,
};

/// The embedded player's client (yt-dlp's `web_embedded`): only for videos that allow
/// embedding, often with ads before the song since 2026-11-05, and SABR only (formats
/// without URLs) since 2026-12-14: `crate::health` turns it off for hours then.
pub(crate) const EMBEDDED: Client = Client {
    name: "WEB_EMBEDDED_PLAYER",
    id: "56",
    version: Version::Page,
    user_agent: super::USER_AGENT,
    device: &[],
    embedded_in: Some(super::EMBED_URL),
    sts: Sts::Player,
    needs_visitor: false,
    ads: Ads::Wait,
    timeout: super::REQUEST_TIMEOUT,
    page_bound: true,
    via: Via::NativeEmbedded,
};

/// The clients a resolve asks, in order, while each is on (`crate::health`).
pub(crate) const ORDER: &[&Client] = &[&VISIONOS, &IOS_PRODUCER, &TV_SAMSUNG, &EMBEDDED];

impl Client {
    fn version<'a>(&'a self, page: &'a EmbedConfig) -> &'a str {
        match self.version {
            Version::Fixed(v) => v,
            Version::Page => &page.client_version,
        }
    }

    /// The timestamp to send with `player`, or `None` when the client can't use it.
    pub(crate) fn sts(&self, player: &Player) -> Option<Option<u64>> {
        match self.sts {
            Sts::None => Some(None),
            Sts::Player => Some(Some(player.sts)),
            Sts::Suffix001 => {
                (player.sts % 1000 == 1 && player.sts >= 10_000_000).then_some(Some(player.sts))
            }
        }
    }

    /// The player API request's body for `video`, with the kept `page`'s visitor.
    pub(crate) fn body(&self, video: &str, page: &EmbedConfig, sts: Option<u64>) -> Value {
        let mut client = json!({
            "clientName": self.name,
            "clientVersion": self.version(page),
            "userAgent": self.user_agent,
            "hl": "en",
            "timeZone": "UTC",
            "utcOffsetMinutes": 0,
        });
        for (k, v) in self.device {
            client[*k] = json!(v);
        }
        if let Some(v) = &page.visitor_data {
            client["visitorData"] = json!(v);
        }
        let mut playback = json!({ "html5Preference": "HTML5_PREF_WANTS" });
        if let Some(sts) = sts {
            playback["signatureTimestamp"] = json!(sts);
        }
        let mut context = json!({ "client": client });
        if let Some(url) = self.embedded_in {
            context["thirdParty"] = json!({ "embedUrl": url });
            if let Some(f) = &page.host_flags {
                playback["encryptedHostFlags"] = json!(f);
            }
        }
        json!({
            "context": context,
            "videoId": video,
            "playbackContext": { "contentPlaybackContext": playback },
            "contentCheckOk": true,
            "racyCheckOk": true,
        })
    }

    /// The request's client headers (the body and origin aside).
    pub(crate) fn headers(&self, page: &EmbedConfig) -> Vec<(&'static str, String)> {
        let mut h = vec![
            ("User-Agent", self.user_agent.to_string()),
            ("X-YouTube-Client-Name", self.id.to_string()),
            ("X-YouTube-Client-Version", self.version(page).to_string()),
        ];
        if let Some(v) = &page.visitor_data {
            h.push(("X-Goog-Visitor-Id", v.clone()));
        }
        h
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::tests::{VIDEO, config};

    fn player(sts: u64) -> Player {
        Player {
            key: config().player,
            sts,
            path: "p.js".into(),
        }
    }

    #[test]
    fn the_embedded_request_is_yt_dlps_web_embedded() {
        let body = EMBEDDED.body(VIDEO, &config(), Some(20752));
        let client = &body["context"]["client"];
        assert_eq!(client["clientName"], "WEB_EMBEDDED_PLAYER");
        assert_eq!(client["clientVersion"], "2.20261028.01.00");
        assert_eq!(client["visitorData"], "CgtTY3J1YmJlZA%3D%3D");
        assert_eq!(
            body["context"]["thirdParty"]["embedUrl"],
            super::super::EMBED_URL
        );
        assert_eq!(body["videoId"], VIDEO);
        let pb = &body["playbackContext"]["contentPlaybackContext"];
        assert_eq!(pb["signatureTimestamp"], 20752);
        assert_eq!(pb["encryptedHostFlags"], "AEZHscrubbed==");
        assert_eq!(
            (&body["contentCheckOk"], &body["racyCheckOk"]),
            (&json!(true), &json!(true))
        );
        let h = EMBEDDED.headers(&config());
        assert!(h.contains(&("X-YouTube-Client-Name", "56".into())));
        assert!(h.contains(&("X-YouTube-Client-Version", "2.20261028.01.00".into())));
        assert!(h.contains(&("X-Goog-Visitor-Id", "CgtTY3J1YmJlZA%3D%3D".into())));
        // No visitor data or host flags: neither the fields nor the header.
        let bare = EmbedConfig {
            visitor_data: None,
            host_flags: None,
            ..config()
        };
        let body = EMBEDDED.body(VIDEO, &bare, Some(1));
        assert!(body["context"]["client"].get("visitorData").is_none());
        let pb = &body["playbackContext"]["contentPlaybackContext"];
        assert!(pb.get("encryptedHostFlags").is_none());
        assert_eq!(EMBEDDED.headers(&bare).len(), 3);
    }

    #[test]
    fn the_visionos_request_is_yt_dlps() {
        let body = VISIONOS.body(VIDEO, &config(), VISIONOS.sts(&player(20752)).unwrap());
        let client = &body["context"]["client"];
        assert_eq!(
            (&client["clientName"], &client["clientVersion"]),
            (&json!("VISIONOS"), &json!("1.02"))
        );
        assert_eq!(client["deviceModel"], "RealityDevice17,1");
        assert!(body["context"].get("thirdParty").is_none());
        let pb = &body["playbackContext"]["contentPlaybackContext"];
        assert!(pb.get("signatureTimestamp").is_none(), "no player");
        let h = VISIONOS.headers(&config());
        assert!(h.contains(&("User-Agent", VISIONOS.user_agent.into())));
        assert!(h.contains(&("X-YouTube-Client-Name", "101".into())));
    }

    /// The TV client as yt-dlp's `tv_samsung` (2026.12.12) sends it, with the player's
    /// timestamp, whichever variant.
    #[test]
    fn the_tv_request_is_yt_dlps_tv_samsung() {
        let body = TV_SAMSUNG.body(VIDEO, &config(), TV_SAMSUNG.sts(&player(20796001)).unwrap());
        let client = &body["context"]["client"];
        assert_eq!(client["clientName"], "TVHTML5");
        assert_eq!(client["clientVersion"], "5.20260707");
        assert_eq!(client["deviceMake"], "Samsung");
        assert_eq!(client["deviceModel"], "UKS9800");
        assert_eq!(
            (&client["osName"], &client["osVersion"]),
            (&json!("Tizen"), &json!("2.4.0"))
        );
        assert!(
            client["userAgent"]
                .as_str()
                .unwrap()
                .contains("Tizen 2.4.0")
        );
        assert_eq!(client["visitorData"], "CgtTY3J1YmJlZA%3D%3D");
        assert!(body["context"].get("thirdParty").is_none());
        let pb = &body["playbackContext"]["contentPlaybackContext"];
        assert_eq!(pb["signatureTimestamp"], 20796001);
        assert!(pb.get("encryptedHostFlags").is_none());
        assert_eq!(
            TV_SAMSUNG.sts(&player(20796)),
            Some(Some(20796)),
            "any variant"
        );
        let h = TV_SAMSUNG.headers(&config());
        assert!(h.contains(&("User-Agent", TV_SAMSUNG.user_agent.into())));
        assert!(h.contains(&("X-YouTube-Client-Name", "7".into())));
        assert!(h.contains(&("X-YouTube-Client-Version", "5.20260707".into())));
    }

    /// The spare TV client sends only the 8-digit timestamp, so it needs a `tcl` player.
    #[test]
    fn the_spare_tv_client_needs_an_8_digit_timestamp() {
        assert_eq!(TV_DOWNGRADED.sts(&player(20796)), None);
        assert_eq!(TV_DOWNGRADED.sts(&player(20796001)), Some(Some(20796001)));
        let body = TV_DOWNGRADED.body(VIDEO, &config(), Some(20796001));
        assert!(body["context"]["client"].get("deviceMake").is_none());
    }

    /// Every client of the order is asked under the name its URLs carry.
    #[test]
    fn the_client_order_leaves_the_embed_for_last() {
        let names: Vec<&str> = ORDER.iter().map(|c| c.name).collect();
        assert_eq!(
            names,
            ["VISIONOS", "IOS_PRODUCER", "TVHTML5", "WEB_EMBEDDED_PLAYER"]
        );
    }
}
