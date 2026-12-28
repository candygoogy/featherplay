//! Episode details are read only when opened. Queue entries keep the parent and date.
use featherplay_core::model::{EpisodeRef, LikeStatus, Track, TrackId, VideoType};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

use super::playlists::{episode_date, episode_length, find_first, linked_show, runs_of};
use super::{available, best_raw, check_error, non_empty, text};
use crate::ApiError;

#[derive(Debug, Default)]
pub struct Notes {
    pub text: String,
    pub links: Vec<String>,
    pub times: Vec<(Duration, String)>,
    pub chapters: bool,
}

const LIMIT: usize = 64 * 1024;
const MAX_ACTIONS: usize = 128;

pub fn episode_page(raw: &str, id: &TrackId) -> Result<(Track, Notes), ApiError> {
    let page = available(raw)?;
    check_error(&page)?;
    let bad = || ApiError::Parse("missing or mismatched episode".into());
    let columns = page
        .pointer("/contents/twoColumnBrowseResultsRenderer")
        .ok_or_else(bad)?;
    let h=columns.pointer("/tabs/0/tabRenderer/content/sectionListRenderer/contents/0/musicResponsiveHeaderRenderer").ok_or_else(bad)?;
    if id.0.is_empty()
        || find_first(h.get("buttons").ok_or_else(bad)?, "watchEndpoint")
            .and_then(|w| w.get("videoId")?.as_str())
            != Some(&id.0)
    {
        return Err(bad());
    }
    let show = linked_show(runs_of(h.get("straplineTextOne")));
    let date = episode_date(h);
    let duration = text(h.pointer("/progress/musicPlaybackProgressRenderer/durationText"))
        .and_then(|s| episode_length(&s))
        .filter(|d| !d.is_zero());
    let track = Track {
        id: id.clone(),
        title: text(h.get("title")).and_then(non_empty).ok_or_else(bad)?,
        artists: vec![],
        album: None,
        duration,
        video_type: VideoType::Episode,
        thumbnail: best_raw(h.pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails")),
        like: LikeStatus::Indifferent,
        like_known: false,
        episode: Some(Arc::new(EpisodeRef { show, date })),
        counterpart: None,
        library: None,
        explicit: false,
    };
    let description = columns
        .pointer("/secondaryContents/sectionListRenderer/contents")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find_map(|s| s.pointer("/musicDescriptionShelfRenderer/description"));
    Ok((track, notes(description, id, duration)))
}

fn timestamp(w: &Value, label: &str, id: &TrackId, length: Option<Duration>) -> Option<Duration> {
    if w.get("videoId")?.as_str()? != id.0 {
        return None;
    }
    let label = label.trim();
    let seconds = match w.get("startTimeSeconds") {
        Some(v) => v.as_u64()?,
        None if matches!(label, "0:00" | "00:00" | "0:00:00" | "00:00:00") => 0,
        None => return None,
    };
    let time = Duration::from_secs(seconds);
    if seconds >= 7 * 86400
        || length.is_some_and(|d| time >= d)
        || !label.contains(':')
        || episode_length(label) != Some(time)
    {
        return None;
    }
    Some(time)
}

fn link(v: &Value) -> Option<String> {
    let raw = v.pointer("/urlEndpoint/url")?.as_str()?;
    let url = crate::comments::unwrap_web(raw)?;
    (url.scheme() == "https").then(|| url.into())
}

fn clean_notes(raw: &str, single: bool) -> String {
    raw.replace("\r\n", "\n")
        .chars()
        .filter_map(|c| match c {
            '\n' | '\r' | '\u{2028}' | '\u{2029}' => Some(if single { ' ' } else { '\n' }),
            '\t' => Some(' '),
            c if crate::comments::is_bidi(c) || c.is_control() => None,
            c => Some(c),
        })
        .collect()
}

fn notes(description: Option<&Value>, id: &TrackId, length: Option<Duration>) -> Notes {
    let mut out = Notes::default();
    let mut budget = LIMIT;
    let mut ordered = true;
    let mut cues = Vec::new();
    if let Some(simple) = description.and_then(|d| d.get("simpleText")?.as_str()) {
        let cleaned = clean_notes(simple, false);
        out.text = cleaned[..cleaned.floor_char_boundary(LIMIT)].into();
        return out;
    }
    for run in runs_of(description) {
        let Some(raw_label) = run.get("text").and_then(Value::as_str) else {
            continue;
        };
        let label = clean_notes(raw_label, false);
        let size = label.floor_char_boundary(budget);
        out.text.push_str(&label[..size]);
        budget -= size;
        if size < label.len() || budget == 0 {
            break;
        }
        let Some(nav) = run.get("navigationEndpoint") else {
            continue;
        };
        if let Some(w) = nav.get("watchEndpoint") {
            if let Some(time) = timestamp(w, &label, id, length) {
                if cues.last().is_some_and(|&(prev, _)| time <= prev) {
                    ordered = false;
                    continue;
                }
                if cues.len() < MAX_ACTIONS {
                    cues.push((time, out.text.len()));
                }
            }
        } else if out.links.len() < MAX_ACTIONS
            && let Some(url) = link(nav)
            && url.len() <= budget
            && !out.links.contains(&url)
        {
            budget -= url.len();
            out.links.push(url);
        }
    }
    for (time, end) in cues {
        let title = out.text[end..]
            .lines()
            .next()
            .unwrap_or("")
            .trim_start_matches([' ', '-', '–', ':', '\t'])
            .trim();
        if title.is_empty() {
            ordered = false;
        }
        let size = title.floor_char_boundary(240);
        out.times.push((time, title[..size].to_owned()));
    }
    out.chapters = ordered && out.times.len() >= 2 && out.times[0].0.is_zero();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::json;

    #[test]
    fn episode_page_matches_the_requested_video_and_reads_the_parent() {
        let header = json!({"musicResponsiveHeaderRenderer":{
            "title":{"simpleText":"Crossing"},
            "buttons":[{"buttonRenderer":{"navigationEndpoint":{"watchEndpoint":{"videoId":"part1"}}}}],
            "straplineTextOne":{"runs":[{"text":"Voyages","navigationEndpoint":{"browseEndpoint":{"browseId":"MPSPPLsea"}}}]},
            "progress":{"musicPlaybackProgressRenderer":{"durationText":{"simpleText":"12:34"}}},
            "subtitle":{"runs":[{"text":"22 views"},{"text":" · "},{"text":"Dec 12"}]}
        }});
        let raw=json!({"contents":{"twoColumnBrowseResultsRenderer":{
            "tabs":[{"tabRenderer":{"content":{"sectionListRenderer":{"contents":[header]}}}}],
            "secondaryContents":{"sectionListRenderer":{"contents":[{"musicDescriptionShelfRenderer":{"description":{"simpleText":"Notes"}}}]}}
        }}}).to_string();
        assert!(episode_page(&raw, &TrackId("part2".into())).is_err());
        let (track, notes) = episode_page(&raw, &TrackId("part1".into())).unwrap();
        let data = track.episode.unwrap();
        assert_eq!(track.duration.unwrap().as_secs(), 754);
        assert_eq!(data.show.as_ref().unwrap().id.0, "MPSPPLsea");
        assert_eq!(data.date.as_deref(), Some("Dec 12"));
        assert_eq!(notes.text, "Notes");
    }

    #[test]
    fn episode_notes_only_offer_verified_targets() {
        let id = TrackId("episode".into());
        let mark = |label: &str, watch: Value| json!({"text":label,"navigationEndpoint":{"watchEndpoint":watch}});
        let url =
            |url: &str| json!({"text":"Link","navigationEndpoint":{"urlEndpoint":{"url":url}}});
        let description = json!({"runs":[
            mark("0:00",json!({"videoId":"episode"})),{"text":" Intro\n"},
            mark("0:12",json!({"videoId":"episode","startTimeSeconds":12})),{"text":" The crossing\n"},
            mark("0:19",json!({"videoId":"other","startTimeSeconds":19})),
            mark("0:20",json!({"videoId":"episode"})),
            mark("1:00",json!({"videoId":"episode","startTimeSeconds":60})),
            mark("0:62",json!({"videoId":"episode","startTimeSeconds":62})),
            url("javascript:alert(1)"),url("https://x@example.org/"),url("https://example.org/")
        ]});
        let n = notes(Some(&description), &id, Some(Duration::from_secs(60)));
        assert!(n.chapters);
        assert_eq!(
            n.times,
            [
                (Duration::ZERO, "Intro".into()),
                (Duration::from_secs(12), "The crossing".into())
            ]
        );
        assert_eq!(n.links, ["https://example.org/"]);
        assert!(n.text.contains("0:19"));
        let plain = json!({"simpleText":"🦀".repeat(LIMIT)});
        assert_eq!(notes(Some(&plain), &id, None).text.len(), LIMIT);
    }

    #[test]
    fn episode_notes_reject_local_links_strip_bidi_and_preserve_chapters_at_budget() {
        let id = TrackId("episode".into());
        let url = |u: &str| json!({"text":"Link","navigationEndpoint":{"urlEndpoint":{"url":u}}});
        let description = json!({"runs":[
            {"text": "0:00", "navigationEndpoint": {"watchEndpoint": {"videoId": "episode"}}},
            {"text": " Intro\u{202e}\x00\n"},
            {"text": "0:10", "navigationEndpoint": {"watchEndpoint": {"videoId": "episode", "startTimeSeconds": 10}}},
            {"text": " Second chapter\n"},
            {"text": "a".repeat(LIMIT)},
            url("https://localhost/admin"),
            url("https://127.0.0.1/secret"),
            url("https://printer.local/"),
            url("https://example.org/\u{202e}spoof"),
            url("https://example.org/good\x00"),
            url("https://example.org/ok")
        ]});
        let n = notes(Some(&description), &id, Some(Duration::from_secs(60)));
        assert!(!n.text.contains('\u{202e}') && !n.text.contains('\x00'));
        assert_eq!(n.times[0].1, "Intro");
        assert_eq!(n.times[1].1, "Second chapter");
        assert!(n.chapters);
        let desc_links = json!({"runs":[
            url("https://localhost/admin"),
            url("https://127.0.0.1/secret"),
            url("https://printer.local/"),
            url("https://example.org/\u{202e}spoof"),
            url("https://example.org/good\x00"),
            url("https://example.org/ok")
        ]});
        let nl = notes(Some(&desc_links), &id, None);
        assert_eq!(nl.links, ["https://example.org/ok"]);
    }

    #[test]
    fn episode_notes_unwrap_youtube_redirects_and_reject_bad_targets() {
        let id = TrackId("episode".into());
        let url = |u: &str| json!({"text":"Link","navigationEndpoint":{"urlEndpoint":{"url":u}}});
        let description = json!({"runs":[
            url("https://www.youtube.com/redirect?event=video_description&redir_token=track&q=https%3A%2F%2Fexample.org%2Fshow%2Fnotes"),
            url("https://youtube.com/redirect?q=https%3A%2F%2Fexample.org%2Fbare"),
            url("https://m.youtube.com/redirect?q=https%3A%2F%2Fexample.org%2Fmobile"),
            url("https://www.youtube.com/redirect?q=https%3A%2F%2Fexample.org%2Fa&q=https%3A%2F%2Fevil.org%2Fb"),
            url("https://www.youtube.com/redirect?q=https%3A%2F%2Flocalhost%2Fadmin"),
            url("https://www.youtube.com/redirect?q=http%3A%2F%2Fexample.org%2Finsecure"),
            url("https://www.youtube.com/redirect?q=https%3A%2F%2Fwww.youtube.com%2Fredirect%3Fq%3Dhttps%253A%252F%252Fexample.org%252Fnested"),
            url("https://www.youtube.com/redirect?event=video_description&redir_token=missing_q")
        ]});
        let n = notes(Some(&description), &id, None);
        assert_eq!(
            n.links,
            [
                "https://example.org/show/notes",
                "https://example.org/bare",
                "https://example.org/mobile",
            ]
        );
    }

    #[test]
    fn episode_notes_keep_handle_urls_with_at_in_path() {
        let id = TrackId("episode".into());
        let url = |u: &str| json!({"text":"Link","navigationEndpoint":{"urlEndpoint":{"url":u}}});
        let description = json!({"runs":[
            url("https://www.youtube.com/@show"),
            url("https://www.tiktok.com/@show"),
            url("https://user@example.org/"),
            url("https://@example.org/")
        ]});
        let n = notes(Some(&description), &id, None);
        assert_eq!(
            n.links,
            [
                "https://www.youtube.com/@show",
                "https://www.tiktok.com/@show",
            ]
        );
    }

    proptest! {
        #[test]
        fn episode_offsets_are_strictly_increasing_and_bounded(seconds in prop::collection::vec(0u64..240,0..50)){
            let runs=seconds.iter().map(|n|json!({"text":format!("{}:{:02}",n/60,n%60),"navigationEndpoint":{"watchEndpoint":{"videoId":"v","startTimeSeconds":n}}})).collect::<Vec<_>>();
            let n=notes(Some(&json!({"runs":runs})),&TrackId("v".into()),Some(Duration::from_secs(120)));
            prop_assert_eq!(n.times.first().map(|t|t.0.as_secs()),seconds.iter().copied().find(|&n|n<120));
            prop_assert!(n.times.windows(2).all(|w|w[0].0<w[1].0));
            prop_assert!(n.times.iter().all(|(t,_)|t.as_secs()<120));
        }
    }
}
