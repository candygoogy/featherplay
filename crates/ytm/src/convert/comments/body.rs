use crate::comments::{Destination, Link, is_bidi, video_id, web};
use serde_json::Value;

pub(super) fn clean(raw: &str, limit: usize, single: bool) -> String {
    raw.replace("\r\n", "\n")
        .chars()
        .filter_map(|c| match c {
            '\n' | '\r' | '\u{2028}' | '\u{2029}' => Some(if single { ' ' } else { '\n' }),
            '\t' => Some(' '),
            c if is_bidi(c) || c.is_control() => None,
            c => Some(c),
        })
        .take(limit)
        .collect()
}

fn seconds(label: &str) -> Option<u64> {
    let parts: Vec<_> = label.split(':').collect();
    if !(2..=3).contains(&parts.len()) || parts[0].is_empty() || parts[0].len() > 5 {
        return None;
    }
    let mut total = 0u64;
    for (i, p) in parts.iter().enumerate() {
        if !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let n = p.parse::<u64>().ok()?;
        if i > 0 && (p.len() != 2 || n >= 60) {
            return None;
        }
        total = total * 60 + n;
    }
    Some(total)
}

fn destination(command: &Value, video: &str) -> Option<(Destination, bool)> {
    if let Some(w) = command.get("watchEndpoint") {
        let id = w["videoId"].as_str()?;
        if !video_id(id) {
            return None;
        }
        if id == video {
            let secs = w["startTimeSeconds"].as_u64()?;
            if secs >= 7 * 86400 {
                return None;
            }
            return Some((Destination::Seek(secs.checked_mul(1000)?), true));
        }
        return web(&format!("https://www.youtube.com/watch?v={id}"))
            .map(|u| (Destination::Web(u), true));
    }
    web(command.pointer("/urlEndpoint/url")?.as_str()?).map(|u| (Destination::Web(u), false))
}

fn canonical_host(host: &str) -> &str {
    let host = host.trim_end_matches('.');
    host.strip_prefix("www.").unwrap_or(host)
}

fn youtube_host(host: &str) -> bool {
    let host = host.trim_end_matches('.');
    host.eq_ignore_ascii_case("youtu.be")
        || host.eq_ignore_ascii_case("youtube.com")
        || host.to_ascii_lowercase().ends_with(".youtube.com")
}

fn shown_host(shown: &str) -> Option<String> {
    let trimmed = shown.trim_matches(|c: char| c.is_whitespace() || ".,!?()[]…".contains(c));
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return None;
    }
    if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        return reqwest::Url::parse(trimmed)
            .ok()?
            .domain()
            .map(str::to_owned);
    }
    if trimmed.contains("://") {
        return None;
    }
    let host_part = trimmed.split('/').next().unwrap_or_default();
    if !host_part.contains('.') {
        return None;
    }
    reqwest::Url::parse(&format!("https://{trimmed}"))
        .ok()?
        .domain()
        .map(str::to_owned)
}

fn command_matches_label(shown: &str, to: &Destination, from_watch: bool) -> bool {
    match to {
        Destination::Seek(ms) => {
            *ms < 7 * 86400 * 1000 && seconds(shown.trim()) == Some(*ms / 1000)
        }
        Destination::Web(target) => {
            let Some(target_host) = target.domain() else {
                return false;
            };
            match shown_host(shown) {
                Some(label_host) => {
                    canonical_host(&label_host).eq_ignore_ascii_case(canonical_host(target_host))
                        || (youtube_host(&label_host) && youtube_host(target_host))
                }
                None => from_watch,
            }
        }
    }
}

/// The service counts UTF-16 units. Index the *original* text, leaving no
/// boundary in the middle of a surrogate pair. Strip controls only afterwards.
pub(super) fn read(content: &Value, video: &str) -> Option<(String, Vec<Link>)> {
    let raw = content["content"].as_str()?;
    if raw.len() > 40000 || raw.chars().count() > 10000 {
        return None;
    }
    let runs = content["commandRuns"].as_array();
    let mut links = Vec::new();
    let mut ranges = Vec::new();
    let mut text = String::new();
    if let Some(runs) = runs {
        let mut offsets = vec![Some(0)];
        for (i, c) in raw.char_indices() {
            if c.len_utf16() == 2 {
                offsets.push(None)
            }
            offsets.push(Some(i + c.len_utf8()));
        }
        for r in runs.iter().take(64) {
            let Some(from) = r["startIndex"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
            else {
                continue;
            };
            let Some(to) = r["length"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .and_then(|n| from.checked_add(n))
            else {
                continue;
            };
            let (Some(&Some(a)), Some(&Some(b))) = (offsets.get(from), offsets.get(to)) else {
                continue;
            };
            if a < b {
                ranges.push((a, b, destination(&r["onTap"]["innertubeCommand"], video)))
            }
        }
        ranges.sort_by_key(|r| r.0);
    }
    let mut last = 0;
    for (i, (a, b, to)) in ranges.iter().enumerate() {
        if ranges
            .iter()
            .enumerate()
            .any(|(j, (x, y, _))| j != i && a < y && b > x)
        {
            continue;
        }
        text.push_str(&clean(&raw[last..*a], 10000, false));
        let start = text.len();
        text.push_str(&clean(&raw[*a..*b], 10000, false));
        if let Some((to, from_watch)) = to
            && text.len() > start
            && command_matches_label(&text[start..], to, *from_watch)
        {
            links.push(Link {
                range: start..text.len(),
                to: to.clone(),
            });
        }
        last = *b;
    }
    text.push_str(&clean(&raw[last..], 10000, false));
    // Don't infer a time inside a URL, a damaged run or a different video's link.
    let mut offset = 0;
    for part in text.split_inclusive(char::is_whitespace) {
        if links.len() >= 64 {
            break;
        }
        let token = part.trim_matches(|c: char| c.is_whitespace() || ".,!?()[]".contains(c));
        let start = offset + part.find(token).unwrap_or_default();
        offset += part.len();
        let range = start..start + token.len();
        if links
            .iter()
            .any(|l| l.range.start < range.end && range.start < l.range.end)
        {
            continue;
        }
        let to = if let Some(url) = web(token) {
            Destination::Web(url)
        } else if runs.is_none_or(Vec::is_empty)
            && let Some(n) = seconds(token)
        {
            Destination::Seek(n * 1000)
        } else {
            continue;
        };
        links.push(Link { range, to });
    }
    links.sort_by_key(|l| l.range.start);
    Some((text, links))
}
