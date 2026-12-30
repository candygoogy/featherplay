use super::{PlayerResponse, lenient, preroll_gate};
use featherplay_core::live::LiveState;
use reqwest::Url;

/// Only a confirmed active broadcast can supply a live address. Never take
/// a recording, an upcoming event, a cipher or a manifest as a substitute.
pub(crate) fn station(body: &str, video: &str) -> Result<Url, LiveState> {
    use LiveState::{NoLongerLive, Unavailable};
    let lenient::ObjectOnly(v) = serde_json::from_str::<lenient::ObjectOnly<PlayerResponse>>(body)
        .map_err(|_| Unavailable)?;
    let details = v.video_details.as_ref().ok_or(Unavailable)?;
    if details.video_id.as_deref() != Some(video) {
        return Err(Unavailable);
    }
    let status = v
        .playability_status
        .as_ref()
        .and_then(|s| s.status.as_deref());
    if details.is_live != Some(true) {
        return Err(
            if details.is_live_content == Some(true)
                && matches!(status, Some("OK" | "LIVE_STREAM_OFFLINE" | "UNPLAYABLE"))
            {
                NoLongerLive
            } else {
                Unavailable
            },
        );
    }
    if status != Some("OK") || preroll_gate(&v).map_err(|_| Unavailable)?.is_some() {
        return Err(Unavailable);
    }
    let format = v
        .streaming_data
        .as_ref()
        .ok_or(Unavailable)?
        .adaptive_formats
        .iter()
        .filter(|f| {
            f.itag == Some(140)
                && !f.has_drm_families
                && f.target_duration_sec == Some(5)
                && f.mime_type
                    .as_deref()
                    .is_some_and(|m| m.split(';').next() == Some("audio/mp4"))
        })
        .min_by_key(|f| f.track_rank())
        .ok_or(Unavailable)?;
    let url = Url::parse(format.url.as_deref().ok_or(Unavailable)?).map_err(|_| Unavailable)?;
    if url.scheme() != "https"
        || !url
            .host_str()
            .is_some_and(|h| h.ends_with(".googlevideo.com"))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.query_pairs().any(|(key, _)| key == "sq")
    {
        return Err(Unavailable);
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_matching_active_broadcast_with_a_direct_audio_format_plays() {
        let mut v = json!({
            "videoDetails":{"videoId":"station","isLiveContent":true},
            "playabilityStatus":{"status":"OK"},
            "streamingData":{"adaptiveFormats":[{"itag":140,"mimeType":"audio/mp4","targetDurationSec":5,
                "url":"https://example.googlevideo.com/audio"}]}
        });
        let read = |v: &serde_json::Value| station(&v.to_string(), "station");
        assert_eq!(read(&v), Err(LiveState::NoLongerLive));
        v["videoDetails"]["isLive"] = json!(true);
        assert!(read(&v).is_ok());
        assert!(station(&v.to_string(), "replacement").is_err());
        assert!(super::super::parse_player_response(&v.to_string(), "station", &[140]).is_err());
        v["playabilityStatus"]["status"] = json!("LIVE_STREAM_OFFLINE");
        assert!(read(&v).is_err());
        v["playabilityStatus"]["status"] = json!("OK");
        for (field, invalid) in [
            ("targetDurationSec", json!(0)),
            ("url", json!("https://example.invalid/")),
            ("drmFamilies", json!([])),
        ] {
            let mut changed = v.clone();
            changed["streamingData"]["adaptiveFormats"][0][field] = invalid;
            assert_eq!(read(&changed), Err(LiveState::Unavailable));
        }
    }

    proptest::proptest! {
        #[test]
        fn station_enforces_broadcast_and_url_gates_and_never_panics(
            junk in proptest::prelude::any::<String>(),
            video_matches in proptest::bool::ANY,
            is_live in proptest::option::of(proptest::bool::ANY),
            is_live_content in proptest::option::of(proptest::bool::ANY),
            status in proptest::sample::select(vec![
                Some("OK"),
                Some("LIVE_STREAM_OFFLINE"),
                Some("UNPLAYABLE"),
                Some("LOGIN_REQUIRED"),
                None,
            ]),
            target_sec in proptest::sample::select(vec![Some(5u64), Some(0), Some(10), None]),
            has_drm in proptest::bool::ANY,
            mime in proptest::sample::select(vec![
                "audio/mp4; codecs=\"mp4a.40.2\"",
                "audio/mp4",
                "audio/mp4x",
                "audio/webm; codecs=\"opus\"",
            ]),
            url_kind in 0u8..7,
            query_key in "[a-z]{1,6}",
        ) {
            if let Ok(url) = station(&junk, "station") {
                proptest::prop_assert_eq!(url.scheme(), "https");
                proptest::prop_assert!(
                    url.host_str().is_some_and(|h| h.ends_with(".googlevideo.com"))
                );
                proptest::prop_assert!(
                    url.username().is_empty() && url.password().is_none() && url.port().is_none()
                );
                proptest::prop_assert!(!url.query_pairs().any(|(k, _)| k == "sq"));
            }

            let url = match url_kind {
                0 => format!("https://rr1.googlevideo.com/videoplayback?{query_key}=1"),
                1 => "http://rr1.googlevideo.com/videoplayback".to_owned(),
                2 => "https://example.invalid/videoplayback".to_owned(),
                3 => "https://user@rr1.googlevideo.com/videoplayback".to_owned(),
                4 => "https://rr1.googlevideo.com:8443/videoplayback".to_owned(),
                5 => "https://rr1.googlevideo.com/videoplayback?sq=12".to_owned(),
                _ => "not a url".to_owned(),
            };
            let mut details = serde_json::Map::new();
            details.insert(
                "videoId".into(),
                json!(if video_matches { "station" } else { "other" }),
            );
            if let Some(v) = is_live {
                details.insert("isLive".into(), json!(v));
            }
            if let Some(v) = is_live_content {
                details.insert("isLiveContent".into(), json!(v));
            }
            let mut fmt = serde_json::Map::new();
            fmt.insert("itag".into(), json!(140));
            fmt.insert("mimeType".into(), json!(mime));
            fmt.insert("url".into(), json!(&url));
            if let Some(sec) = target_sec {
                fmt.insert("targetDurationSec".into(), json!(sec));
            }
            if has_drm {
                fmt.insert("drmFamilies".into(), json!([]));
            }
            let mut body = serde_json::Map::new();
            body.insert("videoDetails".into(), serde_json::Value::Object(details));
            if let Some(s) = status {
                body.insert("playabilityStatus".into(), json!({ "status": s }));
            }
            body.insert(
                "streamingData".into(),
                json!({ "adaptiveFormats": [serde_json::Value::Object(fmt)] }),
            );
            let got = station(&serde_json::Value::Object(body).to_string(), "station");

            if !video_matches {
                proptest::prop_assert_eq!(got, Err(LiveState::Unavailable));
            } else if is_live != Some(true) {
                let want = if is_live_content == Some(true)
                    && matches!(status, Some("OK" | "LIVE_STREAM_OFFLINE" | "UNPLAYABLE"))
                {
                    LiveState::NoLongerLive
                } else {
                    LiveState::Unavailable
                };
                proptest::prop_assert_eq!(got, Err(want));
            } else if status == Some("OK")
                && target_sec == Some(5)
                && !has_drm
                && mime.split(';').next() == Some("audio/mp4")
                && url_kind == 0
                && query_key != "sq"
            {
                proptest::prop_assert_eq!(got.map(|u| u.as_str().to_owned()), Ok(url));
            } else {
                proptest::prop_assert_eq!(got, Err(LiveState::Unavailable));
            }
        }
    }
}
