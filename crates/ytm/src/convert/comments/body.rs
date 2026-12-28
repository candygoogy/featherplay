use crate::comments::{Destination, Link, is_bidi, unwrap_web, video_id, web};
use serde_json::Value;

const MAX_LINKS: usize = 256;

pub(super) fn clean(raw: &str, limit: usize, single: bool) -> String {
    raw.replace("\r\n", "\n")
        .chars()
        .filter_map(|c| match c {
            '\n' | '\r' | '\u{2028}' | '\u{2029}' => Some(if single { ' ' } else { '\n' }),
            '\t' => Some(' '),
            c if is_bidi(c) || c.is_control() => None,
            '\u{00ad}' | '\u{034f}' | '\u{200b}' | '\u{2060}'..='\u{2065}' | '\u{feff}'
                if single =>
            {
                None
            }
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
    unwrap_web(command.pointer("/urlEndpoint/url")?.as_str()?).map(|u| (Destination::Web(u), false))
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

fn split_label(shown: &str) -> (&str, bool) {
    let s = shown.trim_matches(|c: char| c.is_whitespace() || ",!?()[]".contains(c));
    if let Some(prefix) = s.strip_suffix("...") {
        (prefix, true)
    } else if let Some(prefix) = s.strip_suffix('…') {
        (prefix, true)
    } else {
        (s.trim_end_matches('.'), false)
    }
}

fn parse_label(label: &str) -> Option<(Option<&str>, reqwest::Url, &str)> {
    if label.is_empty() || label.chars().any(char::is_whitespace) {
        return None;
    }
    let (scheme, rest) = if let Some(rest) = label.strip_prefix("https://") {
        (Some("https"), rest)
    } else if let Some(rest) = label.strip_prefix("http://") {
        (Some("http"), rest)
    } else {
        if label.contains("://") {
            return None;
        }
        let host_part = label.split(['/', '?', '#']).next().unwrap_or_default();
        if !host_part.contains('.') {
            return None;
        }
        (None, label)
    };
    let url = reqwest::Url::parse(&format!("{}://{rest}", scheme.unwrap_or("https"))).ok()?;
    let _ = url.domain()?;
    let tail = rest.find(['/', '?', '#']).map_or("", |i| &rest[i..]);
    Some((scheme, url, tail))
}

fn url_tail(url: &reqwest::Url) -> &str {
    let rest = url.as_str().split_once("://").map_or("", |(_, r)| r);
    rest.find(['/', '?', '#']).map_or("", |i| &rest[i..])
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
            let (label, shortened) = split_label(shown);
            let Some((scheme, label_url, label_tail)) = parse_label(label) else {
                return from_watch;
            };
            let Some(label_host) = label_url.domain() else {
                return false;
            };
            if scheme.is_some_and(|s| s != target.scheme()) {
                return false;
            }
            let host_ok = canonical_host(label_host)
                .eq_ignore_ascii_case(canonical_host(target_host))
                || (youtube_host(label_host) && youtube_host(target_host));
            if !host_ok {
                return false;
            }
            if shortened {
                label_url.port() == target.port()
                    && (url_tail(target).starts_with(label_tail)
                        || (!label_tail.contains("..")
                            && url_tail(target).starts_with(url_tail(&label_url))))
            } else {
                true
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
        for r in runs.iter().take(MAX_LINKS) {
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
                let cmd = &r["onTap"]["innertubeCommand"];
                let is_link_cmd =
                    cmd.get("watchEndpoint").is_some() || cmd.get("urlEndpoint").is_some();
                ranges.push((a, b, is_link_cmd, destination(cmd, video)))
            }
        }
        ranges.sort_by_key(|r| r.0);
    }
    let mut last = 0;
    let mut claimed = Vec::new();
    for (i, (a, b, is_link_cmd, to)) in ranges.iter().enumerate() {
        if ranges
            .iter()
            .enumerate()
            .any(|(j, (x, y, _, _))| j != i && a < y && b > x)
        {
            continue;
        }
        text.push_str(&clean(&raw[last..*a], 10000, false));
        let start = text.len();
        text.push_str(&clean(&raw[*a..*b], 10000, false));
        if *is_link_cmd && text.len() > start {
            claimed.push(start..text.len());
        }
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
        if links.len() >= MAX_LINKS {
            break;
        }
        let word = part.trim_matches(|c: char| c.is_whitespace() || ",!?()[]".contains(c));
        let shortened = word.ends_with("...") || word.ends_with('…');
        let token = part.trim_matches(|c: char| c.is_whitespace() || ".,!?()[]".contains(c));
        let start = offset + part.find(token).unwrap_or_default();
        offset += part.len();
        if shortened {
            continue;
        }
        let range = start..start + token.len();
        if claimed
            .iter()
            .chain(links.iter().map(|l| &l.range))
            .any(|r| r.start < range.end && range.start < r.end)
        {
            continue;
        }
        let to = if let Some(url) = unwrap_web(token) {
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
