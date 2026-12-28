//! First page of a signed-out YouTube search. Only direct results count:
//! shelves, previews and suggestions can contain unrelated videos.

use std::collections::HashSet;

use super::{best_raw, json, non_empty, parse_duration, text};
use crate::ApiError;
use featherplay_core::model::{ArtistRef, LikeStatus, Track, TrackId, VideoType};
use serde_json::Value;

const MAX_RESULTS: usize = 200;

// A refusal here says nothing about the listener's sign-in.
pub(crate) fn public_search_error(code: u64) -> ApiError {
    ApiError::Network(if code == 429 {
        crate::TOO_MANY.into()
    } else {
        format!("video search failed ({code})")
    })
}

pub fn search_all_videos(raw: &str) -> Result<Vec<Track>, ApiError> {
    let v = json(raw)?;
    if let Some(error) = v.get("error") {
        return Err(public_search_error(
            error["code"].as_u64().unwrap_or_default(),
        ));
    }
    let changed = || ApiError::Parse("unrecognized video search results".into());
    let sections = v
        .pointer(
            "/contents/twoColumnSearchResultsRenderer/primaryContents/sectionListRenderer/contents",
        )
        .and_then(Value::as_array)
        .ok_or_else(changed)?;
    let mut tracks = Vec::new();
    let mut seen = HashSet::new();
    let mut excluded = false;
    let mut broken = false;
    for section in sections {
        let Some(items) = section
            .pointer("/itemSectionRenderer/contents")
            .and_then(Value::as_array)
        else {
            continue;
        };
        for item in items {
            if let Some(video) = item.get("videoRenderer") {
                if unavailable(video) {
                    excluded = true;
                } else if let Some(track) = upload(video) {
                    if seen.insert(track.id.clone()) && tracks.len() < MAX_RESULTS {
                        tracks.push(track);
                    }
                } else {
                    broken = true;
                }
            } else if item
                .pointer("/backgroundPromoRenderer/icon/iconType")
                .and_then(Value::as_str)
                == Some("EMPTY_SEARCH")
                || [
                    "reelItemRenderer",
                    "reelShelfRenderer",
                    "shortsLockupViewModel",
                    "channelRenderer",
                    "playlistRenderer",
                ]
                .iter()
                .any(|key| item.get(key).is_some())
            {
                excluded = true;
            }
        }
    }
    if tracks.is_empty() && (broken || !excluded) {
        return Err(changed());
    }
    Ok(tracks)
}

fn unavailable(video: &Value) -> bool {
    let endpoint = &video["navigationEndpoint"];
    endpoint.get("reelWatchEndpoint").is_some()
        || endpoint
            .pointer("/commandMetadata/webCommandMetadata/url")
            .and_then(Value::as_str)
            .is_some_and(|url| url.starts_with("/shorts/"))
        || video.pointer("/upcomingEventData/startTime").is_some()
        || video["badges"].as_array().is_some_and(|badges| {
            badges
                .iter()
                .any(|b| b["metadataBadgeRenderer"]["style"] == "BADGE_STYLE_TYPE_LIVE_NOW")
        })
        || video["thumbnailOverlays"]
            .as_array()
            .is_some_and(|overlays| {
                overlays.iter().any(|o| {
                    matches!(
                        o["thumbnailOverlayTimeStatusRenderer"]["style"].as_str(),
                        Some("LIVE" | "SHORTS" | "UPCOMING")
                    )
                })
            })
}

fn upload(video: &Value) -> Option<Track> {
    let id = video["videoId"].as_str()?;
    if id.len() != 11
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return None;
    }
    let duration = parse_duration(video["lengthText"]["simpleText"].as_str()?)?;
    if duration.is_zero() {
        return None;
    }
    let name = ["ownerText", "longBylineText", "shortBylineText"]
        .into_iter()
        .find_map(|key| text(video.get(key)).and_then(non_empty))?;
    Some(Track {
        id: TrackId(id.into()),
        title: text(video.get("title")).and_then(non_empty)?,
        // A channel need not have a Music artist page.
        artists: vec![ArtistRef { id: None, name }],
        album: None,
        duration: Some(duration),
        video_type: VideoType::UserVideo,
        thumbnail: best_raw(video.pointer("/thumbnail/thumbnails")),
        like: LikeStatus::Indifferent,
        like_known: false,
        episode: None,
        counterpart: None,
        explicit: false,
        library: None,
    })
}
