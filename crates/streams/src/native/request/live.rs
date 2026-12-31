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
}
