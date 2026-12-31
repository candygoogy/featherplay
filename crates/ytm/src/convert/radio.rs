//! Watch playlist (radio)

use featherplay_core::model::{
    AlbumId, AlbumRef, ArtistId, ArtistRef, LikeStatus, Track, TrackId, VideoType,
};
use featherplay_core::radio::{RadioChoice, RadioPage, Tuning};
use serde_json::Value;

use super::{MUSIC_VIDEO_TYPE, best_raw, check_error, json, parse_duration, text, video_type};
use crate::ApiError;

const WATCH_QUEUE: &str = "/contents/singleColumnMusicWatchNextResultsRenderer/tabbedRenderer/watchNextTabbedResultsRenderer/tabs/0/tabRenderer/content/musicQueueRenderer";
pub(super) const PAGE_TYPE: &str =
    "/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType";

/// Tracks of the watch playlist. Items without a video id (automix
/// previews and the like) are skipped. A music video whose counterpart is a
/// song gets that song as its `counterpart` (its song version).
pub fn radio(raw: &str) -> Result<Vec<Track>, ApiError> {
    Ok(radio_page(raw)?.tracks)
}

pub fn radio_page(raw: &str) -> Result<RadioPage, ApiError> {
    let v = json(raw)?;
    check_error(&v)?;
    let queue = v.pointer(WATCH_QUEUE);
    let more = v.pointer("/continuationContents/playlistPanelContinuation");
    let panel = more
        .or_else(|| queue?.pointer("/content/playlistPanelRenderer"))
        .ok_or_else(|| ApiError::Parse("watch playlist has no queue".into()))?;
    let items = panel
        .get("contents")
        .and_then(Value::as_array)
        .ok_or_else(|| ApiError::Parse("watch playlist has no queue".into()))?;
    let continuation = panel
        .get("continuations")
        .and_then(Value::as_array)
        .and_then(|list| {
            list.iter().find_map(|v| {
                v.pointer("/nextRadioContinuationData/continuation")?
                    .as_str()
            })
        })
        .filter(|s| !s.trim().is_empty() && s.len() <= 16384)
        .map(str::to_owned);
    let tuning = if more.is_none() {
        queue.and_then(choices).map(Into::into)
    } else {
        None
    };
    Ok(RadioPage {
        tracks: items.iter().filter_map(watch_item).collect(),
        tuning,
        continuation,
    })
}

fn choices(queue: &Value) -> Option<Tuning> {
    let mut choices = Vec::new();
    let mut selected = None;
    for path in [
        "/subHeaderChipCloud/chipCloudRenderer/chips",
        "/header/musicQueueHeaderRenderer/buttons",
    ] {
        let Some(items) = queue.pointer(path).and_then(Value::as_array) else {
            continue;
        };
        for item in items {
            let Some(chip) = item.get("chipCloudChipRenderer") else {
                continue;
            };
            let Some(watch) = chip.pointer(
                "/navigationEndpoint/queueUpdateCommand/fetchContentsCommand/watchEndpoint",
            ) else {
                continue;
            };
            let choice = RadioChoice {
                label: text(chip.get("text"))?,
                playlist: watch.get("playlistId")?.as_str()?.into(),
                params: watch.get("params")?.as_str()?.into(),
            };
            if choices.len() >= 64 {
                return None;
            }
            if chip.get("isSelected").and_then(Value::as_bool) == Some(true)
                && selected.replace(choices.len()).is_some()
            {
                return None;
            }
            choices.push(choice);
        }
    }
    let tuning = Tuning {
        choices: choices.into(),
        original: selected?,
        selected: selected?,
        continuation: None,
    };
    tuning.valid().then_some(tuning)
}

/// The `seed` track itself from its watch playlist: what a pasted link shows. `None` when
/// the queue doesn't hold it, or there's no queue at all (an id that doesn't play).
pub fn seed_track(raw: &str, seed: &TrackId) -> Result<Option<Track>, ApiError> {
    let v = json(raw)?;
    check_error(&v)?;
    let Some(items) = v
        .pointer(WATCH_QUEUE)
        .and_then(|q| q.pointer("/content/playlistPanelRenderer/contents"))
        .and_then(Value::as_array)
    else {
        return Ok(None);
    };
    Ok(items.iter().filter_map(watch_item).find(|t| t.id == *seed))
}

fn watch_item(item: &Value) -> Option<Track> {
    let (primary, counterpart) = match item.get("playlistPanelVideoWrapperRenderer") {
        Some(w) => (
            w.pointer("/primaryRenderer/playlistPanelVideoRenderer")?,
            w.pointer("/counterpart/0/counterpartRenderer/playlistPanelVideoRenderer"),
        ),
        None => (item.get("playlistPanelVideoRenderer")?, None),
    };
    let mut track = panel_track(primary)?;
    if track.video_type == VideoType::MusicVideo
        && let Some(mut song) = counterpart.and_then(panel_track)
        && song.video_type == VideoType::Song
    {
        // The counterpart's byline names its artists without links; the video's has them.
        for a in song.artists.iter_mut().filter(|a| a.id.is_none()) {
            a.id = track
                .artists
                .iter()
                .find(|v| v.name == a.name)
                .and_then(|v| v.id.clone());
        }
        track.counterpart = Some(Box::new(song));
    }
    Some(track)
}

pub(super) fn panel_track(r: &Value) -> Option<Track> {
    let id = r
        .get("videoId")
        .or_else(|| r.pointer("/navigationEndpoint/watchEndpoint/videoId"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())?;
    let (artists, album) = byline(
        r.pointer("/longBylineText/runs")
            .or_else(|| r.pointer("/shortBylineText/runs"))
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default(),
    );
    let video_type = if super::live_badge(r) {
        VideoType::Live
    } else {
        r.pointer("/navigationEndpoint/watchEndpoint")
            .and_then(|w| w.pointer(MUSIC_VIDEO_TYPE))
            .and_then(Value::as_str)
            .map(video_type)
            .unwrap_or(VideoType::Other)
    };
    Some(Track {
        id: TrackId(id.to_string()),
        title: text(r.get("title")).unwrap_or_default(),
        artists,
        album,
        duration: text(r.get("lengthText"))
            .as_deref()
            .and_then(parse_duration),
        video_type,
        thumbnail: best_raw(r.pointer("/thumbnail/thumbnails")),
        // The watch playlist carries no rating.
        like: LikeStatus::Indifferent,
        like_known: false,
        episode: None,
        counterpart: None,
        explicit: super::explicit::has_explicit_badge(r, "badges"),
        library: super::library::row_library(r),
    })
}

/// Artists and album from byline runs such as
/// `Artist • Album • 1997` or `Artist & Other • 139M views • 1.1M likes`.
/// Even runs are values, odd runs are separators. Linked runs are typed by
/// their browse page; unlinked runs count as artists only before the first
/// `•`.
pub(super) fn byline(runs: &[Value]) -> (Vec<ArtistRef>, Option<AlbumRef>) {
    let mut artists = Vec::new();
    let mut album = None;
    let mut group = 0;
    for (i, run) in runs.iter().enumerate() {
        let t = super::run_text(run);
        if i % 2 == 1 {
            if t.trim() == "•" {
                group += 1;
            }
            continue;
        }
        match browse_target(run) {
            Some((id, page)) if page == "MUSIC_PAGE_TYPE_ALBUM" || id.starts_with("MPRE") => {
                album = Some(AlbumRef {
                    id: AlbumId(id.to_string()),
                    title: t.to_string(),
                });
            }
            Some((id, page))
                if page == "MUSIC_PAGE_TYPE_ARTIST"
                    || page == "MUSIC_PAGE_TYPE_USER_CHANNEL"
                    || id.starts_with("UC") =>
            {
                artists.push(ArtistRef {
                    id: Some(ArtistId(id.to_string())),
                    name: t.to_string(),
                });
            }
            Some(_) => {}
            None if group == 0 && !t.trim().is_empty() => artists.push(ArtistRef {
                id: None,
                name: t.to_string(),
            }),
            None => {}
        }
    }
    (artists, album)
}

/// (browseId, pageType) of a run's browse endpoint.
pub(super) fn browse_target(run: &Value) -> Option<(&str, &str)> {
    let b = run.pointer("/navigationEndpoint/browseEndpoint")?;
    let id = b.get("browseId").and_then(Value::as_str)?;
    let page = b
        .pointer(PAGE_TYPE)
        .and_then(Value::as_str)
        .unwrap_or_default();
    Some((id, page))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn radio_choices_belong_to_the_queue_and_exclude_save() {
        let raw = include_str!("../../tests/fixtures/radio.json");
        let page = radio_page(raw).unwrap();
        assert_eq!(page.tracks, radio(raw).unwrap());
        let tuning = page.tuning.expect("radio choices");
        assert_eq!(tuning.choices[tuning.selected].label, "All");
        assert!(
            tuning
                .choices
                .iter()
                .any(|c| c.label == "Discover" && c.playlist.starts_with("RDAT"))
        );
        assert!(tuning.choices.iter().all(|c| c.label != "Save"));
        assert!(page.continuation.is_some());
    }

    #[test]
    fn header_choices_need_one_default_and_continuations_precede_the_old_panel() {
        use serde_json::json;
        let chip = |selected| {
            json!({"chipCloudChipRenderer":{
                "text":{"runs":[{"text":"Anos "},{"text":"90"}]}, "isSelected":selected,
                "navigationEndpoint":{"queueUpdateCommand":{"fetchContentsCommand":{"watchEndpoint":{"playlistId":"RDtest","params":"p"}}}}
            }})
        };
        let queue =
            |a, b| json!({"header":{"musicQueueHeaderRenderer":{"buttons":[chip(a), chip(b)]}}});
        assert!(choices(&queue(true, true)).is_none());
        let tuning = choices(&queue(false, true)).unwrap();
        assert_eq!(tuning.original, 1);
        assert_eq!(tuning.choices[0].label, "Anos 90");
        let page = radio_page(r#"{"contents":{},"continuationContents":{"playlistPanelContinuation":{"contents":[{"playlistPanelVideoRenderer":{"videoId":"new"}}],"continuations":[{"nextRadioContinuationData":{"continuation":"page"}}]}}}"#).unwrap();
        assert_eq!(page.tracks[0].id.0, "new");
        assert_eq!(page.continuation.as_deref(), Some("page"));
    }

    proptest::proptest! {
        #[test]
        fn broken_choices_never_lose_the_songs(
            field in 0..4usize, value in ".{0,32}", selected in proptest::bool::ANY
        ) {
            use serde_json::json;
            let mut raw = json!({});
            let mut queue = &mut raw;
            for k in WATCH_QUEUE[1..].split('/') {
                if k == "0" { *queue = json!([{}]); queue = &mut queue[0]; }
                else { queue = &mut queue[k]; }
            }
            queue["content"]["playlistPanelRenderer"]["contents"] = json!([
                {"playlistPanelVideoRenderer":{"videoId":"keep"}},
                {"playlistPanelVideoRenderer":{"videoId":"also"}}
            ]);
            let mut chip = json!({
                "text":{"runs":[{"text":value}]}, "isSelected":selected,
                "navigationEndpoint":{"queueUpdateCommand":{"fetchContentsCommand":{"watchEndpoint":{"playlistId":"RDa","params":"p"}}}}
            });
            let mut other = chip.clone();
            other["isSelected"] = json!(!selected);
            let path = ["/text", "/isSelected",
                "/navigationEndpoint/queueUpdateCommand/fetchContentsCommand/watchEndpoint/playlistId",
                "/navigationEndpoint/queueUpdateCommand/fetchContentsCommand/watchEndpoint/params"][field];
            *chip.pointer_mut(path).unwrap() = Value::Null;
            queue["header"]["musicQueueHeaderRenderer"]["buttons"] = json!([
                {"chipCloudChipRenderer":chip},{"chipCloudChipRenderer":other}
            ]);
            let page = radio_page(&raw.to_string()).unwrap();
            proptest::prop_assert_eq!(page.tuning.is_some(),field == 1 && !selected && !value.trim().is_empty());
            proptest::prop_assert_eq!(page.tracks.iter().map(|t| t.id.0.as_str()).collect::<Vec<_>>(),["keep","also"]);
        }
    }
}
