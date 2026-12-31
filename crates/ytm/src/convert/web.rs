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

// WEB may decline playback on this client while still confirming the
// broadcast. Playback always requires its own playable answer.
pub(crate) fn broadcast(raw: &str, id: &TrackId) -> Option<crate::LinkedTrack> {
    use crate::LinkedTrack;
    let v = json(raw).ok()?;
    let d = &v["videoDetails"];
    if d["videoId"].as_str()? != id.0 {
        return None;
    }
    let live = v.pointer("/microformat/playerMicroformatRenderer/liveBroadcastDetails")?;
    if live["endTimestamp"].as_str().is_some() {
        return Some(LinkedTrack::NoLongerLive);
    }
    if d["isLive"] != true
        || live["isLiveNow"] != true
        || v["playabilityStatus"]["status"] == "LIVE_STREAM_OFFLINE"
    {
        return None;
    }
    Some(LinkedTrack::Track(Box::new(Track {
        id: id.clone(),
        title: non_empty(d["title"].as_str()?.into())?,
        artists: vec![ArtistRef {
            id: None,
            name: non_empty(d["author"].as_str()?.into())?,
        }],
        album: None,
        duration: None,
        video_type: VideoType::Live,
        thumbnail: best_raw(d.pointer("/thumbnail/thumbnails")),
        like: LikeStatus::Indifferent,
        like_known: false,
        episode: None,
        counterpart: None,
        explicit: false,
        library: None,
    })))
}

#[test]
fn a_link_needs_both_current_flags_for_the_requested_video() {
    use crate::LinkedTrack;
    use serde_json::json;
    let id = TrackId("abcdefghijk".into());
    let mut v = json!({
        "videoDetails":{"videoId":id.0,"isLiveContent":true,"title":"Radio","author":"Host"},
        "microformat":{"playerMicroformatRenderer":{"liveBroadcastDetails":{"isLiveNow":true}}}
    });
    let linked = |v: &Value| broadcast(&v.to_string(), &id);
    assert_eq!(linked(&v), None);
    v["videoDetails"]["isLive"] = json!(true);
    let station = linked(&v).unwrap().track().unwrap();
    assert!(station.is_live() && station.duration.is_none());
    assert_eq!(
        broadcast(&v.to_string(), &TrackId("replacement".into())),
        None
    );
    let details = "/microformat/playerMicroformatRenderer/liveBroadcastDetails";
    v.pointer_mut(details).unwrap()["isLiveNow"] = json!(false);
    assert_eq!(linked(&v), None);
    v.pointer_mut(details).unwrap()["endTimestamp"] = json!("2026-05-20T02:11:23+00:00");
    assert_eq!(linked(&v), Some(LinkedTrack::NoLongerLive));
}

fn unavailable(video: &Value) -> bool {
    let endpoint = &video["navigationEndpoint"];
    endpoint.get("reelWatchEndpoint").is_some()
        || endpoint
            .pointer("/commandMetadata/webCommandMetadata/url")
            .and_then(Value::as_str)
            .is_some_and(|url| url.starts_with("/shorts/"))
        || video.pointer("/upcomingEventData/startTime").is_some()
        || (live(video) && video.get("lengthText").is_some())
        || video["thumbnailOverlays"].as_array().is_some_and(|items| {
            items.iter().any(|o| {
                matches!(
                    o["thumbnailOverlayTimeStatusRenderer"]["style"].as_str(),
                    Some("SHORTS" | "UPCOMING")
                )
            })
        })
}

fn live(video: &Value) -> bool {
    video["badges"].as_array().is_some_and(|badges| {
        badges
            .iter()
            .any(|b| b["metadataBadgeRenderer"]["style"] == "BADGE_STYLE_TYPE_LIVE_NOW")
    }) || video["thumbnailOverlays"]
        .as_array()
        .is_some_and(|overlays| {
            overlays
                .iter()
                .any(|o| o["thumbnailOverlayTimeStatusRenderer"]["style"] == "LIVE")
        })
}

fn upload(video: &Value) -> Option<Track> {
    let id = video["videoId"].as_str()?;
    if !crate::comments::video_id(id) {
        return None;
    }
    let (video_type, duration) = if live(video) {
        (VideoType::Live, None)
    } else {
        let duration = parse_duration(video["lengthText"]["simpleText"].as_str()?)?;
        if duration.is_zero() {
            return None;
        }
        (VideoType::UserVideo, Some(duration))
    };
    let name = ["ownerText", "longBylineText", "shortBylineText"]
        .into_iter()
        .find_map(|key| text(video.get(key)).and_then(non_empty))?;
    Some(Track {
        id: TrackId(id.into()),
        title: text(video.get("title")).and_then(non_empty)?,
        // A channel need not have a Music artist page.
        artists: vec![ArtistRef { id: None, name }],
        album: None,
        duration,
        video_type,
        thumbnail: best_raw(video.pointer("/thumbnail/thumbnails")),
        like: LikeStatus::Indifferent,
        like_known: false,
        episode: None,
        counterpart: None,
        explicit: false,
        library: None,
    })
}

#[cfg(test)]
mod broadcast_proptests {
    use super::*;
    use crate::LinkedTrack;
    use proptest::prelude::*;
    use serde_json::{Map, json};

    fn opt_flag() -> impl Strategy<Value = Option<Value>> {
        prop::option::of(prop_oneof![
            Just(json!(true)),
            Just(json!(false)),
            Just(json!("true")),
            Just(Value::Null),
        ])
    }

    proptest! {
        #[test]
        fn broadcast_enforces_live_flags_and_never_panics(
            junk in any::<String>(),
            video_matches in any::<bool>(),
            has_microformat in any::<bool>(),
            is_live in opt_flag(),
            is_live_now in opt_flag(),
            end_ts in prop::option::of(prop_oneof![
                Just(json!("2026-05-20T02:11:23+00:00")),
                Just(json!("")),
                Just(json!(12345)),
                Just(Value::Null),
            ]),
            status in prop::sample::select(vec![
                Some("OK"),
                Some("LIVE_STREAM_OFFLINE"),
                Some("UNPLAYABLE"),
                None,
            ]),
            title in any::<String>(),
            author in any::<String>(),
        ) {
            let id = TrackId("abcdefghijk".into());
            if let Some(LinkedTrack::Track(t)) = broadcast(&junk, &id) {
                prop_assert_eq!(&t.id, &id);
                prop_assert!(t.is_live() && t.duration.is_none());
                prop_assert!(!t.title.trim().is_empty());
                prop_assert_eq!(t.artists.len(), 1);
                prop_assert!(!t.artists[0].name.trim().is_empty());
            }

            let mut details = Map::new();
            details.insert(
                "videoId".into(),
                json!(if video_matches { "abcdefghijk" } else { "other123456" }),
            );
            details.insert("title".into(), json!(&title));
            details.insert("author".into(), json!(&author));
            if let Some(v) = &is_live {
                details.insert("isLive".into(), v.clone());
            }
            let mut body = Map::new();
            body.insert("videoDetails".into(), Value::Object(details));
            if let Some(s) = status {
                body.insert("playabilityStatus".into(), json!({ "status": s }));
            }
            if has_microformat {
                let mut live = Map::new();
                if let Some(v) = &is_live_now {
                    live.insert("isLiveNow".into(), v.clone());
                }
                if let Some(v) = &end_ts {
                    live.insert("endTimestamp".into(), v.clone());
                }
                body.insert(
                    "microformat".into(),
                    json!({ "playerMicroformatRenderer": { "liveBroadcastDetails": Value::Object(live) } }),
                );
            }

            let got = broadcast(&Value::Object(body).to_string(), &id);
            if !video_matches || !has_microformat {
                prop_assert_eq!(got, None);
            } else if matches!(end_ts, Some(Value::String(_))) {
                prop_assert_eq!(got, Some(LinkedTrack::NoLongerLive));
            } else if is_live == Some(json!(true))
                && is_live_now == Some(json!(true))
                && status != Some("LIVE_STREAM_OFFLINE")
                && !title.trim().is_empty()
                && !author.trim().is_empty()
            {
                let Some(LinkedTrack::Track(t)) = got else {
                    return Err(TestCaseError::fail("expected live track"));
                };
                prop_assert_eq!(&t.id, &id);
                prop_assert!(t.is_live() && t.duration.is_none());
                prop_assert_eq!(t.title, title.trim());
                prop_assert_eq!(t.artists.len(), 1);
                prop_assert_eq!(t.artists[0].name.as_str(), author.trim());
            } else {
                prop_assert_eq!(got, None);
            }
        }
    }
}
