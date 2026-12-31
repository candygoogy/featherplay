//! Episode details are read only when opened. Queue entries keep the parent and date.
use featherplay_core::model::{LikeStatus, Track, TrackId, VideoType};
use serde_json::Value;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use super::comments::clean as clean_body;
use super::playlists::{episode_byline, episode_date, episode_length, find_first, runs_of};
use super::{ROW_THUMBNAILS, available, best_raw, check_error, non_empty, text};
use crate::ApiError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteLink {
    pub range: Range<usize>,
    pub url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteStyle {
    Bold,
    Italic,
    Heading,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteSpan {
    pub range: Range<usize>,
    pub style: NoteStyle,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Notes {
    pub text: String,
    pub links: Vec<NoteLink>,
    pub styles: Vec<NoteSpan>,
    pub times: Vec<(Duration, String)>,
    pub chapters: bool,
}

const LIMIT: usize = 64 * 1024;
const MAX_ACTIONS: usize = 128;
const TITLE_LIMIT: usize = 240;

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
    let mut artists = Vec::new();
    let mut episode = episode_byline(runs_of(h.get("straplineTextOne")), &mut artists);
    let details = Arc::make_mut(&mut episode);
    if let Some(show) = &mut details.show {
        Arc::make_mut(show).thumbnail = super::playlists::square_cover(h.get("straplineThumbnail"));
    }
    details.date = episode_date(h);
    let duration_text = text(h.pointer("/progress/musicPlaybackProgressRenderer/durationText"));
    let duration = duration_text
        .as_deref()
        .and_then(episode_length)
        .filter(|d| !d.is_zero());
    // Spoken lengths like "4 hr 8 min" truncate seconds, so a final chapter can
    // legitimately start up to 59 seconds past the displayed minute mark.
    let chapter_limit = match (duration_text.as_deref(), duration) {
        (Some(raw), Some(d)) if !raw.contains(':') && d.as_secs().is_multiple_of(60) => {
            Some(d.saturating_add(Duration::from_secs(60)))
        }
        (_, d) => d,
    };
    let track = Track {
        id: id.clone(),
        title: text(h.get("title")).and_then(non_empty).ok_or_else(bad)?,
        artists,
        album: None,
        duration,
        video_type: VideoType::Episode,
        thumbnail: super::playlists::square_cover(h.get("thumbnail"))
            .or_else(|| best_raw(h.pointer(ROW_THUMBNAILS))),
        like: LikeStatus::Indifferent,
        like_known: false,
        episode: Some(episode),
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
    Ok((track, notes(description, id, chapter_limit)))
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
    let url = String::from(crate::comments::unwrap_web(raw)?);
    // The service sometimes includes the sentence's full stop in the target.
    // Keep balanced parentheses and punctuation inside a query or fragment.
    if url.contains(['?', '#']) {
        return Some(url);
    }
    let clean = url.trim_end_matches(['.', ',', ';', '!', '。', '，']);
    Some(clean.to_owned())
}

#[cfg(test)]
fn paragraphs(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut blank = false;
    for line in text.lines() {
        if line.trim().is_empty() {
            blank = true;
            continue;
        }
        if !result.is_empty() {
            result.push('\n');
            if blank {
                result.push('\n');
            }
        }
        result.push_str(line);
        blank = false;
    }
    result
}

/// Bytes inside `line` where formatting marks stay literal: verified link
/// runs, plain-text web addresses (`https://`, `http://`, `www.`) and `@handles`.
fn protected_bytes(
    line: &str,
    line_start: usize,
    raw_links: &[(Range<usize>, String)],
    link_cursor: usize,
) -> Vec<bool> {
    let line_end = line_start + line.len();
    // Both sets of ranges are disjoint within themselves. Marking each
    // byte at most twice avoids sorting and repeated range searches.
    let mut protected = vec![false; line.len()];
    for (range, _) in &raw_links[link_cursor..] {
        if range.start >= line_end {
            break;
        }
        if range.end > line_start {
            let a = range.start.saturating_sub(line_start);
            let b = range.end.min(line_end) - line_start;
            if a < b {
                protected[a..b].fill(true);
            }
        }
    }
    let mut i = 0;
    while i < line.len() {
        let rest = &line[i..];
        let prev = line[..i].chars().next_back();
        if prev.is_none_or(|c| !c.is_alphanumeric()) {
            let url_prefix = ["https://", "http://", "www."]
                .into_iter()
                .find(|p| rest.starts_with(p));
            if let Some(prefix) = url_prefix {
                let end = rest
                    .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''))
                    .unwrap_or(rest.len());
                if end > prefix.len() {
                    protected[i..i + end].fill(true);
                    i += end;
                    continue;
                }
            }
            if let Some(after_at) = rest.strip_prefix('@') {
                let tail = after_at
                    .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.' | '-')))
                    .unwrap_or(after_at.len());
                if tail > 0 {
                    protected[i..i + 1 + tail].fill(true);
                    i += 1 + tail;
                    continue;
                }
            }
        }
        i += rest.chars().next().map_or(1, char::len_utf8);
    }
    protected
}

fn heading_prefix(line: &str, protected: &[bool]) -> usize {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if !(1..=3).contains(&hashes) {
        return 0;
    }
    if line.as_bytes().get(hashes) != Some(&b' ') {
        return 0;
    }
    let prefix = hashes + 1;
    if protected.iter().take(prefix).any(|&p| p) {
        return 0;
    }
    if line[prefix..].chars().any(char::is_alphanumeric) {
        prefix
    } else {
        0
    }
}

fn opener_at(
    line: &str,
    scan_start: usize,
    pos: usize,
    protected: &[bool],
) -> Option<(&'static str, NoteStyle)> {
    let bytes = line.as_bytes();
    let b = *bytes.get(pos)?;
    let (delim, style) = match b {
        b'*' => {
            if pos > scan_start && bytes[pos - 1] == b'*' {
                return None;
            }
            if bytes.get(pos + 1) == Some(&b'*') {
                if bytes.get(pos + 2) == Some(&b'*') {
                    return None;
                }
                ("**", NoteStyle::Bold)
            } else {
                ("*", NoteStyle::Bold)
            }
        }
        b'_' => {
            if pos > scan_start && bytes[pos - 1] == b'_' {
                return None;
            }
            if bytes.get(pos + 1) == Some(&b'_') {
                return None;
            }
            ("_", NoteStyle::Italic)
        }
        _ => return None,
    };
    let after = pos + delim.len();
    if protected[pos..after].contains(&true) {
        return None;
    }
    let prev = line[scan_start..pos].chars().next_back();
    if !prev.is_none_or(|c| !c.is_alphanumeric() && !matches!(c, '_' | '*' | '@' | '/' | '\\')) {
        return None;
    }
    let next = line[after..].chars().next()?;
    if next.is_whitespace() || next == char::from(b) {
        return None;
    }
    Some((delim, style))
}

#[cfg(test)]
thread_local! {
    static CLOSER_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn find_closer(line: &str, after_open: usize, delim: &str, protected: &[bool]) -> Option<usize> {
    let bytes = line.as_bytes();
    let mark = delim.as_bytes()[0];
    let dlen = delim.len();
    let mut has_word = false;
    for (offset, ch) in line[after_open..].char_indices() {
        #[cfg(test)]
        CLOSER_STEPS.set(CLOSER_STEPS.get() + 1);
        // A protected link can supply the text inside a pair of marks.
        if !has_word {
            has_word = ch.is_alphanumeric();
            continue;
        }
        let pos = after_open + offset;
        if bytes[pos] == mark
            && line[pos..].starts_with(delim)
            && bytes[pos - 1] != mark
            && bytes.get(pos + dlen) != Some(&mark)
            && !protected[pos..pos + dlen].contains(&true)
        {
            let before = line[after_open..pos].chars().next_back();
            let after = line[pos + dlen..].chars().next();
            let before_ok = before.is_some_and(|c| !c.is_whitespace() && c != char::from(mark));
            let after_ok = after.is_none_or(|c| !c.is_alphanumeric() && !matches!(c, '_' | '*'));
            if before_ok && after_ok {
                return Some(pos);
            }
        }
    }
    None
}

fn emit_slice(
    raw: &str,
    raw_range: Range<usize>,
    out: &mut String,
    raw_links: &[(Range<usize>, String)],
    link_cursor: &mut usize,
    link_out: &mut [Option<(usize, usize)>],
) {
    if raw_range.is_empty() {
        return;
    }
    let out_start = out.len();
    out.push_str(&raw[raw_range.clone()]);
    while *link_cursor < raw_links.len() && raw_links[*link_cursor].0.end <= raw_range.start {
        *link_cursor += 1;
    }
    let mut k = *link_cursor;
    while k < raw_links.len() && raw_links[k].0.start < raw_range.end {
        let ov_a = raw_range.start.max(raw_links[k].0.start);
        let ov_b = raw_range.end.min(raw_links[k].0.end);
        if ov_a < ov_b {
            let mapped_a = out_start + (ov_a - raw_range.start);
            let mapped_b = out_start + (ov_b - raw_range.start);
            match &mut link_out[k] {
                Some((_, end)) => *end = mapped_b,
                slot @ None => *slot = Some((mapped_a, mapped_b)),
            }
        }
        k += 1;
    }
}

/// Formats cautious inline marks (`*bold*`, `**bold**`, `_italic_`) and line
/// headings (`# ` to `### `) while collapsing blank lines as `paragraphs()`
/// does, keeping link and style byte ranges aligned to the final text.
fn format_notes(
    raw: &str,
    raw_links: &[(Range<usize>, String)],
    visible: Range<usize>,
    omitted: Range<usize>,
) -> (String, Vec<NoteLink>, Vec<NoteSpan>) {
    let mut out = String::with_capacity(visible.len());
    let mut styles = Vec::new();
    let mut link_out = vec![None; raw_links.len()];
    let mut link_cursor = 0usize;
    let mut blank = false;
    let mut line_start = visible.start;

    for line in raw[visible].split('\n') {
        let line_end = line_start + line.len();
        if omitted.contains(&line_start) {
            line_start = line_end + 1;
            continue;
        }
        if line.trim().is_empty() {
            blank = true;
            line_start = line_end + 1;
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
            if blank {
                out.push('\n');
            }
        }
        blank = false;
        while link_cursor < raw_links.len() && raw_links[link_cursor].0.end <= line_start {
            link_cursor += 1;
        }
        let protected = protected_bytes(line, line_start, raw_links, link_cursor);
        let multiline_link = raw_links[link_cursor..]
            .iter()
            .take_while(|(r, _)| r.start < line_end)
            .any(|(r, _)| r.start < line_start || r.end > line_end);
        let scan_start = if multiline_link {
            0
        } else {
            heading_prefix(line, &protected)
        };
        let heading = scan_start > 0;
        let heading_out_start = out.len();
        let heading_style_slot = styles.len();

        let mut i = scan_start;
        let mut unmatched = Vec::new();
        let mut literal_start = scan_start;
        while i < line.len() {
            if let Some((delim, style)) = opener_at(line, scan_start, i, &protected)
                && !unmatched.contains(&delim)
            {
                let Some(close) = find_closer(line, i + delim.len(), delim, &protected) else {
                    // A later opener of the same kind can only shorten the
                    // text before each candidate, never make it eligible.
                    unmatched.push(delim);
                    i += delim.len();
                    continue;
                };
                emit_slice(
                    raw,
                    (line_start + literal_start)..(line_start + i),
                    &mut out,
                    raw_links,
                    &mut link_cursor,
                    &mut link_out,
                );
                let span_start = out.len();
                let inner_start = i + delim.len();
                emit_slice(
                    raw,
                    (line_start + inner_start)..(line_start + close),
                    &mut out,
                    raw_links,
                    &mut link_cursor,
                    &mut link_out,
                );
                let span_end = out.len();
                // Headings are already bold; keep italic inside a heading.
                if span_start < span_end && !(heading && style == NoteStyle::Bold) {
                    styles.push(NoteSpan {
                        range: span_start..span_end,
                        style,
                    });
                }
                i = close + delim.len();
                literal_start = i;
                continue;
            }
            i += line[i..].chars().next().map_or(1, char::len_utf8);
        }
        emit_slice(
            raw,
            (line_start + literal_start)..line_end,
            &mut out,
            raw_links,
            &mut link_cursor,
            &mut link_out,
        );
        if heading && heading_out_start < out.len() {
            styles.insert(
                heading_style_slot,
                NoteSpan {
                    range: heading_out_start..out.len(),
                    style: NoteStyle::Heading,
                },
            );
        }
        line_start = line_end + 1;
    }

    let links = raw_links
        .iter()
        .zip(link_out)
        .filter_map(|((_, url), mapped)| {
            let (start, end) = mapped?;
            (start < end).then(|| NoteLink {
                range: start..end,
                url: url.clone(),
            })
        })
        .collect();
    (out, links, styles)
}

fn chapter_title(line: &str) -> &str {
    line.trim_start_matches([' ', '-', '–', ':', '\t']).trim()
}

/// Only omit whole lines covered by the verified chapter buttons. Keep a
/// partial list together, including any unlinked clocks beside the list.
fn chapter_list(
    raw: &str,
    cues: &[(Duration, usize)],
    times: &[(Duration, String)],
) -> Option<Range<usize>> {
    let first = cues.first()?.1;
    let mut start = raw[..first].rfind('\n').map_or(0, |i| i + 1);
    let mut end = start;
    for (&(time, clock_end), (_, title)) in cues.iter().zip(times) {
        // Between consecutive titles and clocks only line breaks and spacing
        // are allowed. Two cues on the same line cannot form a list.
        let clock = raw.get(end..clock_end)?.trim();
        let rest = raw[clock_end..].split('\n').next()?;
        if !clock.contains(':')
            || episode_length(clock) != Some(time)
            || chapter_title(rest) != title
        {
            return None;
        }
        end = clock_end + rest.len();
    }

    let starts_with_clock = |line: &str| {
        let line = line.trim_start().trim_start_matches('•').trim_start();
        line.split_once(':').is_some_and(|(minutes, _)| {
            !minutes.is_empty() && minutes.bytes().all(|b| b.is_ascii_digit())
        })
    };
    if raw[..start]
        .lines()
        .next_back()
        .is_some_and(starts_with_clock)
        || raw[end..].lines().nth(1).is_some_and(starts_with_clock)
    {
        return None;
    }
    let before = raw[..start].trim_end();
    let previous = before.rsplit('\n').next()?;
    let heading = previous.trim();
    let heading = heading[heading_prefix(heading, &[])..].trim_end_matches(':');
    if heading
        .trim_matches(['*', '_'])
        .trim_end_matches(':')
        .eq_ignore_ascii_case("chapters")
    {
        start = before.len() - previous.len();
    }
    Some(start..end)
}

fn notes(description: Option<&Value>, id: &TrackId, length: Option<Duration>) -> Notes {
    let mut out = Notes::default();
    let mut budget = LIMIT;
    let mut ordered = true;
    let mut cues = Vec::new();
    if let Some(simple) = description.and_then(|d| d.get("simpleText")?.as_str()) {
        let cleaned = clean_body(simple, usize::MAX, false);
        let raw = &cleaned[..cleaned.floor_char_boundary(LIMIT)];
        let (text, links, styles) = format_notes(raw, &[], 0..raw.len(), 0..0);
        out.text = text;
        out.links = links;
        out.styles = styles;
        return out;
    }
    let mut raw = String::new();
    let mut raw_links: Vec<(Range<usize>, String)> = Vec::new();
    let mut truncated = false;
    for run in runs_of(description) {
        let Some(raw_label) = run.get("text").and_then(Value::as_str) else {
            continue;
        };
        let label = clean_body(raw_label, usize::MAX, false);
        let run_start = raw.len();
        let size = label.floor_char_boundary(budget);
        raw.push_str(&label[..size]);
        let run_end = raw.len();
        budget -= size;
        if size < label.len() || budget == 0 {
            truncated = true;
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
                    cues.push((time, run_end));
                }
            }
        } else if raw_links.len() < MAX_ACTIONS
            && let Some(url) = link(nav)
            && url.len() <= budget
        {
            let slice = &raw[run_start..run_end];
            let trimmed = slice.trim();
            if !trimmed.is_empty() {
                let lead = slice.len() - slice.trim_start().len();
                let start = run_start + lead;
                let end = start + trimmed.len();
                budget -= url.len();
                raw_links.push((start..end, url));
            }
        }
    }
    for &(time, end) in &cues {
        let title = chapter_title(raw[end..].lines().next().unwrap_or(""));
        if title.is_empty() {
            ordered = false;
        }
        let size = title.floor_char_boundary(TITLE_LIMIT);
        out.times.push((time, title[..size].to_owned()));
    }
    out.chapters = ordered && out.times.len() >= 2 && out.times[0].0.is_zero();
    // Resolve chapters from raw byte offsets before removing marks and collapsing spacing.
    let omitted = if out.chapters && !truncated {
        chapter_list(&raw, &cues, &out.times).filter(|block| {
            !raw_links
                .iter()
                .any(|(r, _)| r.start < block.end && r.end > block.start)
        })
    } else {
        None
    };
    // Compare the raw titles above before stripping marks from button labels.
    // Format the whole title in its original coordinates so verified links
    // stay literal and a closing mark can fall beyond the label limit.
    for ((_, name), &(_, end)) in out.times.iter_mut().zip(&cues) {
        if name.starts_with('#') || name.contains(['*', '_']) {
            let line = raw[end..].lines().next().unwrap_or("").trim_end();
            let stop = end + line.len();
            let title = stop - chapter_title(line).len()..stop;
            *name = format_notes(&raw, &raw_links, title, 0..0).0;
            name.truncate(name.floor_char_boundary(TITLE_LIMIT));
        }
    }
    let (text, links, styles) =
        format_notes(&raw, &raw_links, 0..raw.len(), omitted.unwrap_or_default());
    out.text = text;
    out.links = links;
    out.styles = styles;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::json;

    fn urls(n: &Notes) -> Vec<&str> {
        n.links.iter().map(|l| l.url.as_str()).collect()
    }

    fn styled(n: &Notes) -> Vec<(NoteStyle, &str)> {
        n.styles
            .iter()
            .map(|s| (s.style, &n.text[s.range.clone()]))
            .collect()
    }

    fn linked(n: &Notes) -> Vec<(&str, &str)> {
        n.links
            .iter()
            .map(|l| (&n.text[l.range.clone()], l.url.as_str()))
            .collect()
    }

    #[test]
    fn episode_page_matches_the_requested_video_and_reads_the_parent() {
        let header = json!({"musicResponsiveHeaderRenderer":{
            "title":{"simpleText":"Crossing"},
            "thumbnail":{"musicThumbnailRenderer":{"thumbnail":{"thumbnails":[{"url":"still","width":640,"height":360}]}}},
            "straplineThumbnail":{"musicThumbnailRenderer":{"thumbnail":{"thumbnails":[
                {"url":"wide","width":640,"height":360},{"url":"square","width":120,"height":120},
                {"url":"tiny","width":48,"height":48},{"url":"unknown"},{"url":"zero","width":0,"height":0}
            ]}}},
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
        assert_eq!(track.square_thumbnail(), Some("square"));
        assert_eq!(track.thumbnail.as_deref(), Some("still"));
        assert!(
            matches!(track.artists.as_slice(), [artist] if artist.id.is_none() && artist.name == "Voyages")
        );
        let data = track.episode.unwrap();
        assert_eq!(track.duration.unwrap().as_secs(), 754);
        assert_eq!(data.show.as_ref().unwrap().id.0, "MPSPPLsea");
        assert_eq!(data.date.as_deref(), Some("Dec 12"));
        assert_eq!(notes.text, "Notes");
    }

    #[test]
    fn episode_notes_keep_sentence_punctuation_out_of_links() {
        let link =
            |text: &str| json!({"text": text, "navigationEndpoint":{"urlEndpoint":{"url":text}}});
        let raw = json!({"runs":[
            {"text":"See "}, link("https://example.org/a_(show)."),
            {"text":"\n\n "}, {"text":"\n\n"}, link("https://example.org/?q=a.")
        ]});
        let result = notes(Some(&raw), &TrackId("episode".into()), None);
        assert_eq!(
            urls(&result),
            ["https://example.org/a_(show)", "https://example.org/?q=a."]
        );
        assert_eq!(
            linked(&result),
            [
                (
                    "https://example.org/a_(show).",
                    "https://example.org/a_(show)"
                ),
                ("https://example.org/?q=a.", "https://example.org/?q=a."),
            ]
        );
        assert_eq!(
            result.text,
            "See https://example.org/a_(show).\n\nhttps://example.org/?q=a."
        );
    }

    #[test]
    fn episode_notes_show_an_exact_chapter_list_only_as_chapter_buttons() {
        let desc = json!({"runs":[
            {"text":"# North Sea\nA crossing.\n\n## Chapters:\n"},
            {"text":"0:00","navigationEndpoint":{"watchEndpoint":{"videoId":"v"}}},
            {"text":" Intro\n"},
            {"text":"1:02","navigationEndpoint":{"watchEndpoint":{"videoId":"v","startTimeSeconds":62}}},
            {"text":" – Arrivée\n\n*Read* the "},
            {"text":"log","navigationEndpoint":{"urlEndpoint":{"url":"https://example.org/log"}}}
        ]});
        let n = notes(Some(&desc), &TrackId("v".into()), None);
        assert!(n.chapters);
        assert_eq!(
            n.times,
            [
                (Duration::ZERO, "Intro".into()),
                (Duration::from_secs(62), "Arrivée".into()),
            ]
        );
        assert_eq!(n.text, "North Sea\nA crossing.\n\nRead the log");
        assert_eq!(linked(&n), [("log", "https://example.org/log")]);
        assert_eq!(
            styled(&n),
            [(NoteStyle::Heading, "North Sea"), (NoteStyle::Bold, "Read")]
        );
    }

    #[test]
    fn episode_chapter_labels_use_the_same_marks_as_the_notes() {
        let desc = json!({"runs":[
            {"text":"Chapters:\n"},
            {"text":"0:00","navigationEndpoint":{"watchEndpoint":{"videoId":"v"}}},
            {"text":" *Intro*\n"},
            {"text":"1:02","navigationEndpoint":{"watchEndpoint":{"videoId":"v","startTimeSeconds":62}}},
            {"text":" _Guest_\n\n*Intro* and _Guest_"}
        ]});
        let n = notes(Some(&desc), &TrackId("v".into()), None);
        assert!(n.chapters);
        assert_eq!(n.text, "Intro and Guest");
        assert_eq!(n.times[0].1, "Intro");
        assert_eq!(n.times[1].1, "Guest");
    }

    #[test]
    fn episode_chapter_labels_keep_literal_marks_and_link_text() {
        let desc = json!({"runs":[
            {"text":"0:00","navigationEndpoint":{"watchEndpoint":{"videoId":"v"}}},
            {"text":" **The log** and "},
            {"text":"*link*","navigationEndpoint":{"urlEndpoint":{"url":"https://example.org"}}},
            {"text":"\n"},
            {"text":"1:02","navigationEndpoint":{"watchEndpoint":{"videoId":"v","startTimeSeconds":62}}},
            {"text":" snake_case, 5 * 3 and @_guest_"}
        ]});
        let n = notes(Some(&desc), &TrackId("v".into()), None);
        assert_eq!(n.times[0].1, "The log and *link*");
        assert_eq!(n.times[1].1, "snake_case, 5 * 3 and @_guest_");
        assert_eq!(
            n.text,
            "0:00 The log and *link*\n1:02 snake_case, 5 * 3 and @_guest_"
        );
    }

    #[test]
    fn episode_chapter_labels_format_before_shortening_at_a_character_boundary() {
        let title = "航".repeat(81);
        let desc = json!({"runs":[
            {"text":"0:00","navigationEndpoint":{"watchEndpoint":{"videoId":"v"}}},
            {"text":" Intro\n"},
            {"text":"1:02","navigationEndpoint":{"watchEndpoint":{"videoId":"v","startTimeSeconds":62}}},
            {"text":format!(" *{title}*")}
        ]});
        let n = notes(Some(&desc), &TrackId("v".into()), None);
        assert_eq!(n.times[1].1, "航".repeat(80));
        assert_eq!(n.text, format!("0:00 Intro\n1:02 {title}"));
    }

    #[test]
    fn episode_notes_keep_a_partly_matching_chapter_list_intact() {
        for (middle, after) in [
            ("0:30 Unlinked stop\n", ""),
            ("", "\n1:45 Unlinked stop"),
            ("The sea was rough.\n", ""),
        ] {
            let desc = json!({"runs":[
                {"text":"Chapters:\n"},
                {"text":"0:00","navigationEndpoint":{"watchEndpoint":{"videoId":"v"}}},
                {"text":format!(" Intro\n{middle}")},
                {"text":"1:02","navigationEndpoint":{"watchEndpoint":{"videoId":"v","startTimeSeconds":62}}},
                {"text":format!(" Arrival{after}")}
            ]});
            let n = notes(Some(&desc), &TrackId("v".into()), None);
            assert!(n.chapters);
            assert_eq!(
                n.text,
                format!("Chapters:\n0:00 Intro\n{middle}1:02 Arrival{after}")
            );
        }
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
        assert_eq!(urls(&n), ["https://example.org/"]);
        assert_eq!(linked(&n), [("Link", "https://example.org/")]);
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
            {"text": "a".repeat(LIMIT)}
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
        assert_eq!(urls(&nl), ["https://example.org/ok"]);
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
            url("https://www.youtube.com/redirect?q=http%3A%2F%2Fexample.org%2Fplain"),
            url("https://www.youtube.com/redirect?q=https%3A%2F%2Fwww.youtube.com%2Fredirect%3Fq%3Dhttps%253A%252F%252Fexample.org%252Fnested"),
            url("https://www.youtube.com/redirect?event=video_description&redir_token=missing_q")
        ]});
        let n = notes(Some(&description), &id, None);
        assert_eq!(
            urls(&n),
            [
                "https://example.org/show/notes",
                "https://example.org/bare",
                "https://example.org/mobile",
                "http://example.org/plain",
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
            urls(&n),
            [
                "https://www.youtube.com/@show",
                "https://www.tiktok.com/@show",
            ]
        );
    }

    #[test]
    fn episode_page_keeps_final_minute_chapter_when_duration_is_spoken() {
        let header = json!({"musicResponsiveHeaderRenderer":{
            "title":{"simpleText":"Episode"},
            "buttons":[{"buttonRenderer":{"navigationEndpoint":{"watchEndpoint":{"videoId":"ep1"}}}}],
            "progress":{"musicPlaybackProgressRenderer":{"durationText":{"runs":[{"text":" • "},{"text":"4 hr 8 min"}]}}}
        }});
        let description = json!({"runs":[
            {"text":"0:00","navigationEndpoint":{"watchEndpoint":{"videoId":"ep1"}}},{"text":" Start\n"},
            {"text":"4:08:08","navigationEndpoint":{"watchEndpoint":{"videoId":"ep1","startTimeSeconds":14888}}},{"text":" Outro\n"},
            {"text":"4:09:00","navigationEndpoint":{"watchEndpoint":{"videoId":"ep1","startTimeSeconds":14940}}},{"text":" Past end\n"}
        ]});
        let raw = json!({"contents":{"twoColumnBrowseResultsRenderer":{
            "tabs":[{"tabRenderer":{"content":{"sectionListRenderer":{"contents":[header]}}}}],
            "secondaryContents":{"sectionListRenderer":{"contents":[{"musicDescriptionShelfRenderer":{"description":description}}]}}
        }}}).to_string();
        let (track, notes) = episode_page(&raw, &TrackId("ep1".into())).unwrap();
        assert_eq!(track.duration, Some(Duration::from_secs(14880)));
        assert!(track.artists.is_empty());
        assert!(notes.chapters);
        assert_eq!(
            notes.times,
            [
                (Duration::ZERO, "Start".into()),
                (Duration::from_secs(14888), "Outro".into()),
            ]
        );
    }

    #[test]
    fn episode_notes_format_report_shaped_description_with_inline_links_and_emoji() {
        let id = TrackId("ep1".into());
        let description = json!({"runs":[
            {"text": "Originally broadcast: *Jun 14, 2024*\nArchive edition by **Harbour Radio** (_North Sea Desk_)\n\n\n# *Original Description*\n🔔 Follow for weekly dispatches: "},
            {"text": "https://example.org/soundings/V4Ijq...", "navigationEndpoint": {"urlEndpoint": {"url": "https://example.org/soundings/V4Ijq987654"}}},
            {"text": "\n🎧 Photographs: "},
            {"text": "https://example.com/archive/lightship_01", "navigationEndpoint": {"urlEndpoint": {"url": "https://example.com/archive/lightship_01"}}},
            {"text": "\n\n### _Subheading_ notes\nRepeat link: "},
            {"text": "https://example.org/soundings/V4Ijq...", "navigationEndpoint": {"urlEndpoint": {"url": "https://example.org/soundings/V4Ijq987654"}}}
        ]});
        let n = notes(Some(&description), &id, None);
        assert_eq!(
            n.text,
            "Originally broadcast: Jun 14, 2024\n\
             Archive edition by Harbour Radio (North Sea Desk)\n\n\
             Original Description\n\
             🔔 Follow for weekly dispatches: https://example.org/soundings/V4Ijq...\n\
             🎧 Photographs: https://example.com/archive/lightship_01\n\n\
             Subheading notes\n\
             Repeat link: https://example.org/soundings/V4Ijq..."
        );
        assert_eq!(
            styled(&n),
            [
                (NoteStyle::Bold, "Jun 14, 2024"),
                (NoteStyle::Bold, "Harbour Radio"),
                (NoteStyle::Italic, "North Sea Desk"),
                (NoteStyle::Heading, "Original Description"),
                (NoteStyle::Heading, "Subheading notes"),
                (NoteStyle::Italic, "Subheading"),
            ]
        );
        assert_eq!(
            linked(&n),
            [
                (
                    "https://example.org/soundings/V4Ijq...",
                    "https://example.org/soundings/V4Ijq987654",
                ),
                (
                    "https://example.com/archive/lightship_01",
                    "https://example.com/archive/lightship_01",
                ),
                (
                    "https://example.org/soundings/V4Ijq...",
                    "https://example.org/soundings/V4Ijq987654",
                ),
            ]
        );
    }

    #[test]
    fn episode_notes_leave_non_markdown_prose_and_unsupported_syntax_literal() {
        let id = TrackId("ep1".into());
        let raw = "\
5 * 3 * 2 and a lone * star\n\
* item one\n\
* item two\n\
#music #podcast #### not heading\n\
snake_case and foo_bar_baz and __double__\n\
handles @_host_ and @radio_desk_1\n\
address https://example.com/_a_b_ and www.example.com/*x*\n\
[label](https://example.com) `code` <b>html</b> ***stars***\n\
*across\nlines* and _across\nlines_";
        let n = notes(Some(&json!({"simpleText": raw})), &id, None);
        assert_eq!(n.text, raw);
        assert!(n.styles.is_empty(), "{:?}", styled(&n));
        assert!(n.links.is_empty());
    }

    #[test]
    fn episode_notes_scan_unmatched_marks_in_linear_work() {
        for raw in [
            "*a ".repeat(2048),
            format!("*{}", "!* ".repeat(2048)),
            "*a **b _c ".repeat(LIMIT / 10),
        ] {
            CLOSER_STEPS.set(0);
            let n = notes(
                Some(&json!({"simpleText": raw})),
                &TrackId("v".into()),
                None,
            );
            assert_eq!(n.text, raw);
            assert!(n.styles.is_empty());
            let steps = CLOSER_STEPS.get();
            assert!(
                (1..=3 * raw.len()).contains(&steps),
                "{steps} steps for {} bytes",
                raw.len()
            );
        }
    }

    #[test]
    fn episode_notes_simple_text_also_formats_headings_bold_and_italic() {
        let id = TrackId("ep1".into());
        let n = notes(
            Some(&json!({"simpleText": "## Credits\n*Host* and _Producer_"})),
            &id,
            None,
        );
        assert_eq!(n.text, "Credits\nHost and Producer");
        assert_eq!(
            styled(&n),
            [
                (NoteStyle::Heading, "Credits"),
                (NoteStyle::Bold, "Host"),
                (NoteStyle::Italic, "Producer"),
            ]
        );
    }

    fn no_cross_overlap(a: &Range<usize>, b: &Range<usize>) -> bool {
        let disjoint = a.end <= b.start || b.end <= a.start;
        let a_in_b = b.start <= a.start && a.end <= b.end;
        let b_in_a = a.start <= b.start && b.end <= a.end;
        disjoint || a_in_b || b_in_a
    }

    fn run_strategy() -> impl Strategy<Value = (String, Option<String>)> {
        let piece = prop_oneof![
            Just("word".to_owned()),
            Just("*bold*".to_owned()),
            Just("**strong**".to_owned()),
            Just("_italic_".to_owned()),
            Just("# ".to_owned()),
            Just("## ".to_owned()),
            Just("### ".to_owned()),
            Just("#tag".to_owned()),
            Just("5 * 3 * 2".to_owned()),
            Just("* item".to_owned()),
            Just("snake_case".to_owned()),
            Just("@_handle_".to_owned()),
            Just("https://example.com/_a_b_".to_owned()),
            Just("🔔".to_owned()),
            Just("🎧 ".to_owned()),
            Just("🦀".to_owned()),
            Just("\n".to_owned()),
            Just("\n\n ".to_owned()),
            Just(" ".to_owned()),
            Just("*".to_owned()),
            Just("_".to_owned()),
            Just("\u{202e}".to_owned()),
            "[a-zA-Z0-9*_# @./:\\n🦀🔔-]{0,16}",
        ];
        let text = prop::collection::vec(piece, 1..6).prop_map(|parts| parts.concat());
        let url = prop_oneof![
            3 => Just(None),
            2 => Just(Some("https://example.com/a/b".to_owned())),
            1 => Just(Some("https://example.org/long/path?x=1".to_owned())),
            1 => Just(Some("javascript:alert(1)".to_owned())),
        ];
        (text, url)
    }

    proptest! {
        #[test]
        fn episode_notes_keep_the_original_if_a_chapter_title_is_cut_short(
            title in "[a-zé航🔔]{1,260}"
        ) {
            let desc = json!({"runs":[
                {"text":"0:00","navigationEndpoint":{"watchEndpoint":{"videoId":"v"}}},
                {"text":" Intro\n"},
                {"text":"0:30","navigationEndpoint":{"watchEndpoint":{"videoId":"v","startTimeSeconds":30}}},
                {"text":format!(" {title}")}
            ]});
            let n = notes(Some(&desc), &TrackId("v".into()), None);
            prop_assert!(n.chapters);
            if title.len() > 240 {
                prop_assert_eq!(n.text, format!("0:00 Intro\n0:30 {title}"));
            } else {
                prop_assert!(n.text.is_empty());
                prop_assert_eq!(&n.times[1].1, &title);
            }
        }

        #[test]
        fn episode_paragraphs_keep_at_most_one_blank_line(gap in "[ \\t\\n]{0,80}") {
            let raw = format!("First\n{gap}\nNext\nLine");
            let short = paragraphs(&raw);
            prop_assert_eq!(&short, "First\n\nNext\nLine");
            prop_assert_eq!(paragraphs(&short), short);
        }

        #[test]
        fn episode_offsets_are_strictly_increasing_and_bounded(seconds in prop::collection::vec(0u64..240,0..50)){
            let runs=seconds.iter().map(|n|json!({"text":format!("{}:{:02}",n/60,n%60),"navigationEndpoint":{"watchEndpoint":{"videoId":"v","startTimeSeconds":n}}})).collect::<Vec<_>>();
            let n=notes(Some(&json!({"runs":runs})),&TrackId("v".into()),Some(Duration::from_secs(120)));
            prop_assert_eq!(n.times.first().map(|t|t.0.as_secs()),seconds.iter().copied().find(|&n|n<120));
            prop_assert!(n.times.windows(2).all(|w|w[0].0<w[1].0));
            prop_assert!(n.times.iter().all(|(t,_)|t.as_secs()<120));
        }

        #[test]
        fn episode_notes_ranges_stay_valid_ordered_and_preserve_link_text(
            runs in prop::collection::vec(run_strategy(), 0..24)
        ) {
            let json_runs: Vec<Value> = runs
                .iter()
                .map(|(text, url)| match url {
                    Some(u) => json!({"text": text, "navigationEndpoint": {"urlEndpoint": {"url": u}}}),
                    None => json!({"text": text}),
                })
                .collect();
            let n = notes(Some(&json!({"runs": json_runs})), &TrackId("v".into()), None);
            prop_assert!(n.text.len() <= LIMIT);
            prop_assert!(!n.text.contains("\n\n\n"));
            prop_assert!(!n.text.contains('\r'));
            prop_assert!(n.links.len() <= MAX_ACTIONS);
            for l in &n.links {
                prop_assert!(l.range.start < l.range.end && l.range.end <= n.text.len());
                prop_assert!(n.text.is_char_boundary(l.range.start));
                prop_assert!(n.text.is_char_boundary(l.range.end));
                prop_assert!(crate::comments::web(&l.url).is_some());
            }
            prop_assert!(n.links.windows(2).all(|w| w[0].range.end <= w[1].range.start));
            for s in &n.styles {
                prop_assert!(s.range.start < s.range.end && s.range.end <= n.text.len());
                prop_assert!(n.text.is_char_boundary(s.range.start));
                prop_assert!(n.text.is_char_boundary(s.range.end));
            }
            for (i, a) in n.styles.iter().enumerate() {
                for b in &n.styles[i + 1..] {
                    prop_assert!(no_cross_overlap(&a.range, &b.range));
                    if a.style == b.style {
                        prop_assert!(a.range.end <= b.range.start || b.range.end <= a.range.start);
                    }
                }
                for l in &n.links {
                    prop_assert!(no_cross_overlap(&a.range, &l.range));
                }
            }
        }

        #[test]
        fn episode_notes_single_line_links_keep_exact_run_text(
            before in "[a-zA-Z0-9*_# \\n🔔]{0,40}",
            link_label in "[a-zA-Z0-9._/:*?=&-]{1,32}",
            after in "[a-zA-Z0-9*_# \\n🎧]{0,40}",
        ) {
            let target = "https://example.org/full/target";
            let raw = json!({"runs": [
                {"text": &before},
                {"text": &link_label, "navigationEndpoint": {"urlEndpoint": {"url": target}}},
                {"text": &after},
            ]});
            let n = notes(Some(&raw), &TrackId("v".into()), None);
            prop_assert_eq!(n.links.len(), 1);
            prop_assert_eq!(&n.links[0].url, target);
            prop_assert_eq!(&n.text[n.links[0].range.clone()], link_label.as_str());
        }
    }
}
