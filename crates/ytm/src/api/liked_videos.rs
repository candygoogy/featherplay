//! The videos that the account liked, and which of them are music.
//!
//! YouTube Music lists the songs alone. youtube.com's web client is answered with all liked
//! videos, the last one liked first, but doesn't say which are music. YouTube Music's client
//! says that of several at once, where it makes a queue of them. Neither is documented, and
//! an answer in another shape is an error that only costs this list.

use std::collections::HashSet;
use std::ops::ControlFlow;
use std::sync::Arc;

use featherplay_core::model::{Track, TrackId};
use serde_json::{Value, json};
use ytmapi_rs::query::PostQuery;

use super::query::Post;
use super::{Boxed, YtMusic};
use crate::convert::{self, Liked, LikedPage, PlaylistRest};
use crate::{ApiError, Playlist, PlaylistPart};

/// Several videos as YouTube Music puts them into a queue.
struct Queue<'a>(&'a [TrackId]);

impl PostQuery for Queue<'_> {
    fn header(&self) -> serde_json::Map<String, Value> {
        let ids: Vec<_> = self.0.iter().map(|id| id.0.as_str()).collect();
        serde_json::Map::from_iter([("videoIds".to_owned(), json!(ids))])
    }

    fn params(&self) -> Vec<(&str, std::borrow::Cow<'_, str>)> {
        vec![]
    }

    fn path(&self) -> &str {
        "music/get_queue"
    }
}

/// So many of them are asked about at once. A queue of 50 is about 650 KB.
const AT_ONCE: usize = 50;

/// The ids of the liked songs, and of their other versions.
pub type SongIds = Arc<HashSet<TrackId>>;

pub fn song_ids(songs: &[Track]) -> SongIds {
    let other = |song: &Track| song.counterpart.as_ref().map(|other| other.id.clone());
    let ids = songs.iter().map(|song| song.id.clone());
    Arc::new(ids.chain(songs.iter().filter_map(other)).collect())
}

impl YtMusic {
    /// The first page of the liked videos that Liked songs doesn't have, the last one liked
    /// first, and where the list goes on. Songs and music videos are left out. `songs` are all
    /// of the liked songs. Without them they are read only if a video needs it: one that plays
    /// as music can be among them. If they don't come whole, it is left out. Two requests for a
    /// page of up to 50. A failure of either is one of this list alone. Boxed (`raw_post`).
    #[inline(never)]
    pub fn liked_videos(
        &self,
        songs: Option<SongIds>,
    ) -> Boxed<'_, (Playlist, Option<PlaylistRest>)> {
        Box::pin(async move {
            self.account()?;
            let (page, rest) = self.liked_videos_page(None, songs).await?;
            Ok((convert::liked_videos(page), rest))
        })
    }

    pub(super) async fn liked_videos_rest(
        &self,
        mut rest: PlaylistRest,
        each: &mut (impl FnMut(PlaylistPart) -> ControlFlow<()> + Send),
    ) -> Result<usize, ApiError> {
        loop {
            let pages = rest.pages();
            if pages >= super::MAX_PAGES {
                log::warn!("ytm: more than {pages} pages of liked videos; the rest is left out");
                return Ok(pages);
            }
            let songs = rest.songs.clone();
            let (page, next) = self.liked_videos_page(Some(&rest), songs).await?;
            let more = each(PlaylistPart::More {
                tracks: page.videos,
                entries: Vec::new(),
                added: Vec::new(),
                gone: page.gone,
                gone_at: Vec::new(),
            });
            match next {
                Some(next) if more.is_continue() => rest = next,
                _ => return Ok(pages + 1),
            }
        }
    }

    async fn liked_videos_page(
        &self,
        at: Option<&PlaylistRest>,
        mut songs: Option<SongIds>,
    ) -> Result<(LikedPage, Option<PlaylistRest>), ApiError> {
        let raw = self.ask_liked_videos(at.map(PlaylistRest::token)).await?;
        let mut page = convert::liked_page(&raw)?;
        drop(raw);
        let mut kept = Vec::new();
        let mut read = false;
        let mut left = std::mem::take(&mut page.videos).into_iter();
        loop {
            let some: Vec<_> = left.by_ref().take(AT_ONCE).collect();
            if some.is_empty() {
                break;
            }
            let ids: Vec<_> = some.iter().map(|video| video.id.clone()).collect();
            let raw = self.ask_queue(&ids).await?;
            let mut kinds = convert::liked_kinds(&raw, &ids, songs.as_deref())?;
            if kinds.contains(&Liked::Unsure) && !std::mem::replace(&mut read, true) {
                songs = match self.liked_songs().await {
                    Ok(all) if all.complete => Some(song_ids(&all.rows)),
                    Ok(_) => None,
                    Err(e) => {
                        log::info!("no liked songs to tell the videos from: {e}");
                        None
                    }
                };
                kinds = convert::liked_kinds(&raw, &ids, songs.as_deref())?;
            }
            kept.extend(keep_liked(some, kinds));
        }
        page.videos = kept;
        let next = page.next.take();
        let pages = at.map_or(0, PlaylistRest::pages) + 1;
        let next = next.map(|token| PlaylistRest::of_videos(pages, token, songs));
        Ok((page, next))
    }

    /// A page of all liked videos: the first, or the one that `next` stands for. One read.
    async fn ask_liked_videos(&self, next: Option<&str>) -> Result<String, ApiError> {
        let body = match next {
            None => json!({ "browseId": format!("VL{}", convert::LIKED_VIDEOS) }),
            Some(token) => json!({ "continuation": token }),
        };
        self.ask_web("browse", body, "the liked videos").await
    }

    async fn ask_queue(&self, ids: &[TrackId]) -> Result<String, ApiError> {
        self.account_post(&Post::of(&Queue(ids))).await
    }
}

fn keep_liked(videos: Vec<Track>, kinds: Vec<Liked>) -> Vec<Track> {
    let mut kept = Vec::new();
    for (mut video, kind) in videos.into_iter().zip(kinds) {
        if let Liked::Video {
            artists,
            video_type,
        } = kind
        {
            if !artists.is_empty() {
                video.artists = artists;
            }
            video.video_type = video_type;
            kept.push(video);
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use featherplay_core::model::VideoType;

    use super::*;

    #[test]
    fn liked_podcast_episode_keeps_episode_kind_while_music_video_is_excluded() {
        let row = |id: &str, title: &str| {
            json!({ "lockupViewModel": {
                "contentId": id,
                "contentType": "LOCKUP_CONTENT_TYPE_VIDEO",
                "contentImage": { "thumbnailViewModel": {
                    "image": { "sources": [
                        { "url": format!("https://i.ytimg.com/vi/{id}/large.jpg"), "width": 336 },
                    ] },
                } },
                "metadata": { "lockupMetadataViewModel": {
                    "title": { "content": title },
                    "metadata": { "contentMetadataViewModel": { "metadataRows": [
                        { "metadataParts": [{ "text": { "content": "A Show" } }] },
                    ] } },
                } },
            } })
        };
        let queue_entry = |id: &str, kind: Option<&str>, by: Option<(&str, &str)>| {
            let mut maker = json!({ "text": "Linked Maker" });
            if let Some((browse_id, page)) = by {
                maker["navigationEndpoint"] = json!({ "browseEndpoint": {
                    "browseId": browse_id,
                    "browseEndpointContextSupportedConfigs": {
                        "browseEndpointContextMusicConfig": { "pageType": page },
                    },
                } });
            }
            let mut watch = json!({ "videoId": id });
            if let Some(kind) = kind {
                watch["watchEndpointMusicSupportedConfigs"] = json!({
                    "watchEndpointMusicConfig": {
                        "musicVideoType": format!("MUSIC_VIDEO_TYPE_{kind}"),
                    },
                });
            }
            json!({ "content": { "playlistPanelVideoRenderer": {
                "videoId": id,
                "title": { "runs": [{ "text": "A title" }] },
                "longBylineText": { "runs": [maker] },
                "navigationEndpoint": { "watchEndpoint": watch },
            } } })
        };
        let page_raw = json!({
            "header": { "playlistHeaderRenderer": {} },
            "contents": [
                row("ep1", "Episode one"),
                row("ep2", "Episode two"),
                row("vid1", "Plain video"),
                row("other1", "Untyped video"),
                row("mv1", "Official video"),
                row("song1", "Album track"),
            ],
        })
        .to_string();
        let page = convert::liked_page(&page_raw).unwrap();
        let ids: Vec<_> = page.videos.iter().map(|v| v.id.clone()).collect();
        let queue_raw = json!({ "queueDatas": [
            queue_entry("ep1", Some("PODCAST_EPISODE"), Some(("MPSPPLshow1234567890", "MUSIC_PAGE_TYPE_PODCAST_SHOW_DETAIL_PAGE"))),
            queue_entry("ep2", Some("PODCAST_EPISODE"), Some(("UCsomeone", "MUSIC_PAGE_TYPE_USER_CHANNEL"))),
            queue_entry("vid1", Some("UGC"), Some(("UCsomeone", "MUSIC_PAGE_TYPE_USER_CHANNEL"))),
            queue_entry("other1", None, None),
            queue_entry("mv1", Some("OMV"), Some(("UCsomeone", "MUSIC_PAGE_TYPE_ARTIST"))),
            queue_entry("song1", Some("ATV"), Some(("UCsomeone", "MUSIC_PAGE_TYPE_ARTIST"))),
        ] })
        .to_string();
        let songs = HashSet::new();
        let kinds = convert::liked_kinds(&queue_raw, &ids, Some(&songs)).unwrap();
        let kept = keep_liked(page.videos, kinds);
        let summary: Vec<_> = kept
            .iter()
            .map(|t| (t.id.0.as_str(), t.video_type, t.artists[0].name.as_str()))
            .collect();
        assert_eq!(
            summary,
            [
                ("ep1", VideoType::Episode, "A Show"),
                ("ep2", VideoType::Episode, "Linked Maker"),
                ("vid1", VideoType::UserVideo, "Linked Maker"),
                ("other1", VideoType::UserVideo, "A Show"),
            ]
        );

        // An old kept copy saved on disk as UserVideo without episode metadata still loads.
        let legacy = json!({
            "id": "ep1",
            "title": "Episode one",
            "artists": [{ "id": null, "name": "A Show" }],
            "album": null,
            "duration": null,
            "video_type": "UserVideo",
            "thumbnail": null,
            "like": "Like"
        });
        let loaded: Track = serde_json::from_value(legacy).unwrap();
        assert_eq!(loaded.id, TrackId("ep1".into()));
        assert_eq!(loaded.video_type, VideoType::UserVideo);
        assert!(loaded.episode.is_none());
    }

    fn all<'v>(v: &'v Value, key: &str, found: &mut Vec<&'v Value>) {
        match v {
            Value::Object(m) => {
                for (k, v) in m {
                    if k == key {
                        found.push(v);
                    } else {
                        all(v, key, found);
                    }
                }
            }
            Value::Array(a) => a.iter().for_each(|v| all(v, key, found)),
            _ => {}
        }
    }

    fn every<'v>(v: &'v Value, key: &str) -> Vec<&'v Value> {
        let mut found = Vec::new();
        all(v, key, &mut found);
        found
    }

    fn names(v: &Value) -> BTreeSet<&str> {
        let fields = v.as_object().into_iter().flatten();
        fields.map(|(name, _)| name.as_str()).collect()
    }

    /// Only a word of the service's own, never what could say something of the account.
    fn word(v: Option<&Value>) -> String {
        let known = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_';
        match v.map(Value::as_str) {
            None => "(absent)".into(),
            Some(Some(word)) if word.len() < 60 && word.chars().all(known) => word.into(),
            Some(_) => "(something else)".into(),
        }
    }

    /// The build of an answer without what it says: words of the service's own stay, and of
    /// every other text only what kind it is. Of a list, the first two.
    fn bones(v: &Value) -> Value {
        match v {
            Value::Object(m) => {
                let quiet = |k: &str| k.contains("racking") || k.contains("oggingDirectives");
                let kept = m.iter().filter(|(k, _)| !quiet(k));
                kept.map(|(k, v)| (k.clone(), bones(v))).collect()
            }
            Value::Array(a) => a.iter().take(2).map(bones).collect(),
            Value::String(text) => {
                let clock = |c: char| c.is_ascii_digit() || c == ':';
                let host = |part: &str| text.contains(part).then(|| part.to_owned());
                let kind = word(Some(v));
                json!(if kind != "(something else)" && kind.contains('_') {
                    kind
                } else if text.chars().all(clock) {
                    "(numbers)".into()
                } else {
                    host("ytimg.com/vi/")
                        .or_else(|| host("ytimg.com"))
                        .or_else(|| host("googleusercontent.com"))
                        .unwrap_or_else(|| "(text)".into())
                })
            }
            Value::Number(_) => json!("(number)"),
            other => other.clone(),
        }
    }

    /// What says of one entry of a queue whether it is music.
    fn kind(entry: &Value) -> String {
        let content = entry.get("content").unwrap_or(entry);
        let first = every(content, "playlistPanelVideoRenderer");
        let Some(video) = first.first() else {
            return format!("no video, but {:?}", names(content));
        };
        let of = |v: &Value| word(every(v, "musicVideoType").first().copied());
        let byline = video.get("longBylineText").unwrap_or(&Value::Null);
        let pages: BTreeSet<_> = every(byline, "pageType")
            .into_iter()
            .map(|page| word(Some(page)))
            .collect();
        format!(
            "{}, {} renderers{}, byline {pages:?}, unplayable {}, length {}, badges {}",
            of(video),
            first.len(),
            first
                .get(1)
                .map_or(String::new(), |other| format!(" (the other {})", of(other))),
            video.get("unplayableText").is_some(),
            video.get("lengthText").is_some(),
            video.get("badges").is_some(),
        )
    }

    /// Reads the liked videos, two pages at most, and asks what kind each one is: all of the
    /// first page at once, and the first three alone as well. Prints how many there are, the
    /// names of the fields and the service's own words. No titles, no ids. Nothing is written.
    #[tokio::test]
    #[ignore = "live: needs FEATHERPLAY_COOKIES_FILE; about eight reads, no write"]
    #[allow(clippy::print_stdout, reason = "the shape is what it is run for")]
    async fn live_which_liked_videos_are_music() {
        let path = std::env::var("FEATHERPLAY_COOKIES_FILE").expect("set FEATHERPLAY_COOKIES_FILE");
        let cookies = std::fs::read_to_string(path).expect("cookie file is not readable");
        let yt = YtMusic::from_cookie_header(cookies.trim())
            .await
            .expect("sign in");
        let songs = yt.liked_songs().await.expect("liked songs").rows;
        let known: HashSet<_> = songs
            .iter()
            .flat_map(|song| [Some(&song.id), song.counterpart.as_ref().map(|c| &c.id)])
            .flatten()
            .map(|id| id.0.clone())
            .collect();
        println!("Liked songs: {}", songs.len());

        let raw = yt.ask_liked_videos(None).await.expect("liked videos");
        println!("The first page: {} bytes", raw.len());
        let page: Value = serde_json::from_str(&raw).expect("JSON");
        let rows = every(&page, "lockupViewModel");
        println!("  {} rows, top fields {:?}", rows.len(), names(&page));
        let mut shapes = BTreeMap::<_, usize>::new();
        for row in &rows {
            let id = row.get("contentId").and_then(Value::as_str);
            let shape = (
                word(row.get("contentType")),
                names(row),
                id.map(str::len),
                every(row, "thumbnailBadgeViewModel").len(),
                every(row, "metadataParts").len(),
                every(row, "browseEndpoint").len(),
            );
            *shapes.entry(shape).or_default() += 1;
        }
        for (shape, n) in shapes {
            println!("  {n} x {shape:?} (type, fields, id length, badges, lines, links)");
        }
        if let Some(row) = rows.first() {
            println!("  the first row: {}", bones(row));
        }
        if let Some(next) = every(&page, "continuationItemRenderer").first() {
            println!("  what goes on: {}", bones(next));
        }
        let header = page.get("header").unwrap_or(&Value::Null);
        println!("  header {:?}", names(header));
        let alerts = every(&page, "alerts").len();
        let tokens = every(&page, "continuationCommand");
        println!("  {} continuations, {alerts} alerts", tokens.len());
        if let Some(token) = tokens.first().and_then(|c| c.get("token")?.as_str()) {
            let more = yt.ask_liked_videos(Some(token)).await.expect("second page");
            let more: Value = serde_json::from_str(&more).expect("JSON");
            let n = every(&more, "lockupViewModel").len();
            println!("The second page: {n} rows, top fields {:?}", names(&more));
        }

        let ids: Vec<_> = rows
            .iter()
            .filter_map(|row| Some(TrackId(row.get("contentId")?.as_str()?.to_owned())))
            .collect();
        for some in [&ids[..], &ids[..ids.len().min(3)]] {
            println!("A queue of {}:", some.len());
            let raw = match yt.ask_queue(some).await {
                Ok(raw) => raw,
                Err(e) => {
                    println!("  failed: {e}");
                    continue;
                }
            };
            let queue: Value = serde_json::from_str(&raw).expect("JSON");
            let entries = queue.get("queueDatas").and_then(Value::as_array);
            let Some(entries) = entries else {
                println!("  another shape: {:?}", names(&queue));
                continue;
            };
            println!("  {} entries, {} bytes", entries.len(), raw.len());
            if let Some(entry) = entries.first() {
                println!("  the first one: {}", bones(entry));
            }
            for (i, entry) in entries.iter().enumerate() {
                let same = some.get(i).is_some_and(|id| {
                    let found = every(entry, "videoId");
                    found.first().and_then(|v| v.as_str()) == Some(id.0.as_str())
                });
                let there = every(entry, "videoId")
                    .into_iter()
                    .filter_map(Value::as_str)
                    .any(|id| known.contains(id));
                println!(
                    "  {i}: {}; as asked {same}; in Liked songs {there}",
                    kind(entry)
                );
            }
        }
        for id in ids.iter().take(3) {
            let kind = yt.track(id).await.map(|t| t.map(|t| t.video_type));
            println!("One alone: {kind:?}");
        }
    }
    /// Reads the list as the player does, six pages at most, and then page by page to count
    /// what became of each row. Prints numbers only. Nothing is written.
    #[tokio::test]
    #[ignore = "live: needs FEATHERPLAY_COOKIES_FILE; up to about thirty reads, no write"]
    #[allow(clippy::print_stdout, reason = "the numbers are what it is run for")]
    async fn live_how_many_liked_videos_are_kept() {
        const PAGES: usize = 6;
        let path = std::env::var("FEATHERPLAY_COOKIES_FILE").expect("set FEATHERPLAY_COOKIES_FILE");
        let cookies = std::fs::read_to_string(path).expect("cookie file is not readable");
        let yt = YtMusic::from_cookie_header(cookies.trim())
            .await
            .expect("sign in");

        let (first, rest) = yt.liked_videos(None).await.expect("the first page");
        let (mut kept, mut gone, mut pages) = (first.tracks, first.gone, 1);
        if let Some(rest) = rest {
            let mut read = 1;
            let mut each = |part| {
                if let PlaylistPart::More {
                    tracks, gone: more, ..
                } = part
                {
                    kept.extend(tracks);
                    gone += more;
                }
                read += 1;
                if read < PAGES {
                    ControlFlow::Continue(())
                } else {
                    ControlFlow::Break(())
                }
            };
            let result = yt.liked_videos_rest(rest, &mut each).await;
            pages = result.expect("the other pages");
        }
        let all = yt.liked_songs().await.expect("liked songs");
        let songs = song_ids(&all.rows);
        let ids: HashSet<_> = kept.iter().map(|video| &video.id).collect();
        let bracketed = |t: &&Track| t.title.starts_with('[') && t.title.ends_with(']');
        println!(
            "The player's way: {pages} pages, {} kept, {gone} gone",
            kept.len()
        );
        println!("  {} kept twice", kept.len() - ids.len());
        println!(
            "  {} kept that are in Liked songs ({}, whole {})",
            ids.iter().filter(|id| songs.contains(**id)).count(),
            all.rows.len(),
            all.complete
        );
        println!(
            "  {} kept with a name in brackets, {} without a length",
            kept.iter().filter(bracketed).count(),
            kept.iter().filter(|t| t.duration.is_none()).count()
        );

        let (mut token, mut expected) = (None::<String>, Vec::new());
        for n in 1..=PAGES {
            let raw = yt.ask_liked_videos(token.as_deref()).await.expect("a page");
            let page = convert::liked_page(&raw).expect("the rows");
            let ids: Vec<_> = page.videos.iter().map(|video| video.id.clone()).collect();
            let [mut music, mut unsure, mut unplayable] = [0; 3];
            for some in ids.chunks(AT_ONCE) {
                let raw = yt.ask_queue(some).await.expect("a queue");
                let queue: Value = serde_json::from_str(&raw).expect("JSON");
                unplayable += every(&queue, "unplayableText").len();
                let before = convert::liked_kinds(&raw, some, None).expect("kinds");
                unsure += before.iter().filter(|kind| **kind == Liked::Unsure).count();
                let kinds = convert::liked_kinds(&raw, some, Some(&songs)).expect("kinds");
                for (id, kind) in some.iter().zip(kinds) {
                    match kind {
                        Liked::Video { .. } => expected.push(id.clone()),
                        _ => music += 1,
                    }
                }
            }
            println!(
                "Page {n}: {} rows with a name, {} without, {music} left out as songs, \
                 {unsure} unsure without the liked songs, {unplayable} unavailable",
                ids.len(),
                page.gone
            );
            token = page.next;
            if token.is_none() {
                break;
            }
        }
        let same = kept.iter().map(|video| &video.id).eq(&expected);
        println!("The same videos in the same order: {same}");
        assert!(same && !ids.iter().any(|id| songs.contains(*id)));
    }
}
