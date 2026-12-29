//! The liked videos (`YtMusic::liked_videos`): the rows of youtube.com, and what YouTube Music
//! says of each when it makes a queue of them.

use std::collections::HashSet;

use featherplay_core::model::{ArtistRef, LikeStatus, PlaylistId, Track, TrackId, VideoType};
use serde_json::Value;

use super::playlists::find_first;
use super::radio::panel_track;
use super::{best_raw, check_error, json, logged_in_of, parse_duration};
use crate::{ApiError, Playlist, PlaylistSummary};

/// A page of the liked videos, the last one liked first. It doesn't say which are music.
#[derive(Debug, Default)]
pub struct LikedPage {
    pub videos: Vec<Track>,
    /// The rows without a name or a picture: gone, or private.
    pub gone: usize,
    pub next: Option<String>,
}

/// What becomes of a liked video.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Liked {
    /// It isn't music, or Liked songs doesn't have it. With who made it, where that is linked,
    /// and its kind (`VideoType::Episode` for a podcast episode, else `VideoType::UserVideo`).
    Video {
        artists: Vec<ArtistRef>,
        video_type: VideoType,
    },
    /// It is a song or a music video, or among the liked songs.
    Song,
    /// It plays as music, and nobody knows whether the liked songs have it.
    Unsure,
}

/// Every value under this name, wherever it is, in the order of the page.
fn each<'v>(v: &'v Value, name: &str, found: &mut Vec<&'v Value>) {
    match v {
        Value::Object(fields) => {
            for (key, v) in fields {
                if key == name {
                    found.push(v);
                } else {
                    each(v, name, found);
                }
            }
        }
        Value::Array(all) => all.iter().for_each(|v| each(v, name, found)),
        _ => {}
    }
}

fn every<'v>(v: &'v Value, name: &str) -> Vec<&'v Value> {
    let mut found = Vec::new();
    each(v, name, &mut found);
    found
}

/// A page of them. One without rows is an empty list only if it is the page of a playlist.
pub fn liked_page(raw: &str) -> Result<LikedPage, ApiError> {
    let v = json(raw)?;
    check_error(&v)?;
    if logged_in_of(&v) == Some(false) {
        return Err(ApiError::AuthExpired);
    }
    let rows = every(&v, "lockupViewModel");
    let known = |name| find_first(&v, name).is_some();
    if rows.is_empty() && (!known("playlistHeaderRenderer") || known("playlistVideoRenderer")) {
        return Err(ApiError::Parse("no liked videos in the answer".into()));
    }
    let mut page = LikedPage::default();
    for row in rows {
        match row.get("contentType").and_then(Value::as_str) {
            Some("LOCKUP_CONTENT_TYPE_VIDEO") | None => match liked_row(row) {
                Some(video) => page.videos.push(video),
                None => page.gone += 1,
            },
            Some(_) => {}
        }
    }
    let next = find_first(&v, "continuationItemRenderer");
    let next = next.and_then(|item| find_first(item, "token")?.as_str());
    page.next = next.map(str::to_owned);
    Ok(page)
}

fn liked_row(row: &Value) -> Option<Track> {
    let said = |v: Option<&Value>| {
        let text = v?.get("content")?.as_str()?.trim();
        (!text.is_empty()).then(|| text.to_owned())
    };
    let id = row.get("contentId")?.as_str().filter(|id| !id.is_empty())?;
    let about = row.pointer("/metadata/lockupMetadataViewModel")?;
    let title = said(about.get("title"))?;
    let by =
        about.pointer("/metadata/contentMetadataViewModel/metadataRows/0/metadataParts/0/text");
    let picture = row.get("contentImage")?;
    let thumbnail = best_raw(picture.pointer("/thumbnailViewModel/image/sources"))?;
    // The length is one of the badges on the picture. A live one says so instead.
    let badges = every(picture, "thumbnailBadgeViewModel");
    let badges = badges.iter().filter_map(|b| b.get("text")?.as_str());
    let duration = badges
        .filter(|text| text.contains(':'))
        .find_map(parse_duration);
    Some(Track {
        id: TrackId(id.to_owned()),
        title,
        artists: said(by)
            .map(|name| ArtistRef { id: None, name })
            .into_iter()
            .collect(),
        album: None,
        duration,
        video_type: VideoType::UserVideo,
        thumbnail: Some(thumbnail),
        like: LikeStatus::Like,
        like_known: true,
        episode: None,
        counterpart: None,
        explicit: false,
        library: None,
    })
}

/// The first page as a playlist.
pub(crate) fn liked_videos(page: LikedPage) -> Playlist {
    Playlist {
        summary: PlaylistSummary {
            id: PlaylistId(super::LIKED_VIDEOS.into()),
            title: "Liked videos".into(),
            author: None,
            count: None,
            views: None,
            avatar: None,
            thumbnail: None,
            web_only: false,
            owned: false,
        },
        tracks: page.videos,
        pages: 1,
        show_order: None,
        from_show_card: false,
        missing_shelf: false,
        entries: Vec::new(),
        added: Vec::new(),
        gone: page.gone,
        gone_at: Vec::new(),
        editable: false,
        privacy: None,
        saved: None,
    }
}

/// What becomes of each of these, by the queue that was made of them. `songs` are the ids of
/// the liked songs and of their other versions, or `None` where not all of them are known. An
/// answer that isn't one entry for each of them, in their order, says nothing.
pub fn liked_kinds(
    raw: &str,
    ids: &[TrackId],
    songs: Option<&HashSet<TrackId>>,
) -> Result<Vec<Liked>, ApiError> {
    let other = || ApiError::Parse("another queue than the one asked for".into());
    let v = json(raw)?;
    check_error(&v)?;
    let entries = v.get("queueDatas").and_then(Value::as_array);
    let entries = entries.filter(|all| all.len() == ids.len());
    let entries = entries.ok_or_else(other)?;
    let one = |(entry, id): (&Value, &TrackId)| {
        // A music video comes with its song, either of them first.
        let versions = every(entry, "playlistPanelVideoRenderer");
        let tracks: Vec<_> = versions.iter().filter_map(|r| panel_track(r)).collect();
        if !tracks.iter().any(|track| track.id == *id) {
            return Err(other());
        }
        let music = |t: &Track| matches!(t.video_type, VideoType::Song | VideoType::MusicVideo);
        let there = |t: &Track| songs.is_some_and(|songs| songs.contains(&t.id));
        if tracks.iter().any(|track| music(track) || there(track)) {
            return Ok(Liked::Song);
        }
        let plays = !versions.iter().any(|r| r.get("unplayableText").is_some());
        if plays && songs.is_none() {
            return Ok(Liked::Unsure);
        }
        let video_type = if tracks
            .iter()
            .any(|track| track.id == *id && track.video_type == VideoType::Episode)
        {
            VideoType::Episode
        } else {
            VideoType::UserVideo
        };
        let makers = tracks.into_iter().flat_map(|track| track.artists);
        Ok(Liked::Video {
            artists: makers.filter(|a| a.id.is_some()).collect(),
            video_type,
        })
    };
    entries.iter().zip(ids).map(one).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A row in the shape that youtube.com answered with on 2026-12-24.
    fn row(id: &str, title: &str, length: &str) -> Value {
        let badge = json!({ "thumbnailBadgeViewModel": { "text": length } });
        json!({ "lockupViewModel": {
            "contentId": id,
            "contentType": "LOCKUP_CONTENT_TYPE_VIDEO",
            "contentImage": { "thumbnailViewModel": {
                "image": { "sources": [
                    { "url": format!("https://i.ytimg.com/vi/{id}/small.jpg"), "width": 168 },
                    { "url": format!("https://i.ytimg.com/vi/{id}/large.jpg"), "width": 336 },
                ] },
                "overlays": [
                    { "thumbnailBottomOverlayViewModel": { "badges": [badge] } },
                ],
            } },
            "metadata": { "lockupMetadataViewModel": {
                "title": { "content": title },
                "metadata": { "contentMetadataViewModel": { "metadataRows": [
                    { "metadataParts": [{ "text": { "content": "The Slow Oven\u{a0}" } }] },
                    { "metadataParts": [{ "text": { "content": "2 views" } }] },
                ] } },
            } },
        } })
    }

    fn page(rows: &[Value]) -> Value {
        json!({ "header": { "playlistHeaderRenderer": {} }, "contents": rows })
    }

    /// One entry of a queue: each of its versions by id and kind, and the page of who made it.
    fn entry(versions: &[(&str, &str)], by: Option<&str>) -> Value {
        let video = |(id, kind): &(&str, &str)| {
            let mut maker = json!({ "text": "Someone" });
            if let Some(page) = by {
                maker["navigationEndpoint"] = json!({ "browseEndpoint": {
                    "browseId": "UCsomeone",
                    "browseEndpointContextSupportedConfigs": {
                        "browseEndpointContextMusicConfig": { "pageType": page },
                    },
                } });
            }
            let mut video = json!({
                "videoId": id,
                "title": { "runs": [{ "text": "A title" }] },
                "longBylineText": { "runs": [maker] },
                "navigationEndpoint": { "watchEndpoint": {
                    "videoId": id,
                    "watchEndpointMusicSupportedConfigs": { "watchEndpointMusicConfig": {
                        "musicVideoType": format!("MUSIC_VIDEO_TYPE_{kind}"),
                    } },
                } },
            });
            if by.is_none() {
                video["unplayableText"] = json!({ "runs": [{ "text": "Not here" }] });
            }
            json!({ "playlistPanelVideoRenderer": video })
        };
        let content = match versions {
            [one] => video(one),
            [one, other] => json!({ "playlistPanelVideoWrapperRenderer": {
                "primaryRenderer": video(one),
                "counterpart": [{ "counterpartRenderer": video(other) }],
            } }),
            _ => panic!("one or two versions"),
        };
        json!({ "content": content })
    }

    #[test]
    fn a_row_has_what_a_song_has_and_one_that_is_gone_is_counted() {
        let mut private = row("private", "", "");
        private["lockupViewModel"]["contentImage"] = json!({});
        let mut raw = page(&[
            row("bread", "Bread for beginners", "18:42"),
            row("now", "A harbour, live", "LIVE"),
            private,
        ]);
        raw["more"] = json!({ "continuationItemRenderer": { "continuationEndpoint": {
            "continuationCommand": { "token": "more" },
        } } });
        let read = liked_page(&raw.to_string()).unwrap();
        assert_eq!((read.gone, read.next.as_deref()), (1, Some("more")));
        let [bread, now] = &read.videos[..] else {
            panic!("{:?}", read.videos)
        };
        assert_eq!(bread.artists[0].name, "The Slow Oven");
        assert_eq!(bread.duration.unwrap().as_secs(), 18 * 60 + 42);
        assert!(bread.thumbnail.as_deref().unwrap().ends_with("large.jpg"));
        assert_eq!(now.duration, None);
        assert_eq!(bread.like, LikeStatus::Like);
    }

    #[test]
    fn an_empty_list_is_no_failure_and_another_shape_is() {
        assert!(
            liked_page(&page(&[]).to_string())
                .unwrap()
                .videos
                .is_empty()
        );
        let old = page(&[json!({ "playlistVideoRenderer": {} })]);
        for other in [old, json!({ "contents": {} })] {
            let read = liked_page(&other.to_string());
            assert!(matches!(read, Err(ApiError::Parse(_))));
        }
    }

    #[test]
    fn what_liked_songs_lacks_is_a_video_and_music_never_is() {
        let (artist, channel) = ("MUSIC_PAGE_TYPE_ARTIST", "MUSIC_PAGE_TYPE_USER_CHANNEL");
        let entries = [
            entry(&[("plain", "UGC")], None),
            entry(&[("song", "ATV"), ("clip", "OMV")], Some(artist)),
            entry(&[("alone", "OMV")], Some(artist)),
            entry(&[("cover", "UGC")], Some(channel)),
            entry(&[("lost", "UGC")], Some(channel)),
            entry(&[("pod", "PODCAST_EPISODE")], Some(channel)),
        ];
        let ids = ["plain", "clip", "alone", "cover", "lost", "pod"].map(|id| TrackId(id.into()));
        let raw = json!({ "queueDatas": entries }).to_string();
        let songs = HashSet::from([TrackId("cover".into())]);
        let kinds = |songs| liked_kinds(&raw, &ids, songs).unwrap();
        let video = |kind: &Liked| match kind {
            Liked::Video {
                artists,
                video_type,
            } => Some((artists.len(), *video_type)),
            _ => None,
        };
        let judged = kinds(Some(&songs));
        let shown: Vec<_> = judged.iter().map(video).collect();
        assert_eq!(
            shown,
            [
                Some((0, VideoType::UserVideo)),
                None,
                None,
                None,
                Some((1, VideoType::UserVideo)),
                Some((1, VideoType::Episode)),
            ]
        );
        // Without all of the liked songs, what plays as music can be one of them.
        let judged = kinds(None);
        assert_eq!(judged[3..], [Liked::Unsure, Liked::Unsure, Liked::Unsure]);
        assert_eq!(video(&judged[0]), Some((0, VideoType::UserVideo)));
        // An answer about others says nothing of these.
        let mut turned = ids.clone();
        turned.swap(0, 3);
        for asked in [&ids[..4], &turned] {
            let read = liked_kinds(&raw, asked, Some(&songs));
            assert!(matches!(read, Err(ApiError::Parse(_))));
        }
    }
}
