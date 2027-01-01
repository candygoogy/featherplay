//! LRCLIB Lyricsfile 1.0, the block lists emitted by LRCLIB. This optional
//! representation can split lines differently from syncedLyrics. Read it as
//! a unit and fall back to the original LRC on unfamiliar YAML or bad timing.
//! No YAML tags, aliases, recursive structures or folded text are expanded.

use std::borrow::Cow;
use std::iter::Peekable;
use std::time::Duration;

use super::{MAX_SECONDS, Raw, WordLine, collapse, finish, has_words, sung};

fn scalar(value: &str) -> Option<Cow<'_, str>> {
    let value = value.trim();
    match value.as_bytes().first()? {
        b'\'' => Some(
            value
                .strip_prefix('\'')?
                .strip_suffix('\'')?
                .replace("''", "'")
                .into(),
        ),
        b'"' => serde_json::from_str::<String>(value).ok().map(Cow::Owned),
        b'|' | b'>' | b'!' | b'*' | b'&' | b'[' | b'{' => None,
        _ => Some(Cow::Borrowed(value)),
    }
}

fn ms(value: &str) -> Option<Duration> {
    let ms = value.trim().parse::<u64>().ok()?;
    (ms <= MAX_SECONDS * 1000).then(|| Duration::from_millis(ms))
}

/// Read the same fields for the line and each word. The last word may have
/// no end of its own, in which case it ends with its line.
fn timed<'a>(
    rows: &mut Peekable<impl Iterator<Item = &'a str>>,
) -> Option<(Cow<'a, str>, Duration, Option<Duration>)> {
    let text = scalar(rows.next()?.trim_start().strip_prefix("- text:")?)?;
    let start = ms(rows.next()?.trim_start().strip_prefix("start_ms:")?)?;
    let end = if let Some(row) = rows.next_if(|r| r.trim_start().starts_with("end_ms:")) {
        Some(ms(row.trim_start().strip_prefix("end_ms:")?)?)
    } else {
        None
    };
    (end.is_none_or(|e| e >= start)).then_some((text, start, end))
}

/// Word-timed lines in LRCLIB's optional lyricsfile field. The line's text
/// supplies the word breaks, so syllables stay joined even in scripts without spaces.
pub fn parse_lyricsfile(file: &str) -> Option<Vec<WordLine>> {
    if file.len() > super::MAX_LYRICSFILE {
        return None;
    }
    let mut source = file.lines().filter(|l| !l.trim().is_empty());
    let version = source
        .next()?
        .trim_start_matches('\u{feff}')
        .strip_prefix("version:")?;
    if scalar(version)? != "1.0" {
        return None;
    }
    source.find(|s| s.trim_end() == "lines:")?;
    let mut rows = source.take_while(|r| !r.starts_with("plain:")).peekable();
    let indent = |s: &str| s.len() - s.trim_start().len();
    let line_indent = indent(rows.peek()?);
    let mut lines = Vec::new();
    while let Some(row) = rows.peek() {
        if indent(row) != line_indent {
            return None;
        }
        let (text, start, end) = timed(&mut rows)?;
        let text = collapse(text.as_ref());
        let mut pieces = Vec::new();
        if rows.next_if(|r| r.trim() == "words:").is_some() {
            let mut rest = text.as_str();
            let mut prev = start;
            while rows.peek().is_some_and(|r| indent(r) > line_indent) {
                let (word, at, until) = timed(&mut rows)?;
                let word = collapse(word.as_ref());
                if word.is_empty() || at < prev || end.is_some_and(|e| until.unwrap_or(at) > e) {
                    return None;
                }
                let spaced = rest.starts_with(' ');
                rest = rest.trim_start().strip_prefix(&word)?;
                prev = at;
                pieces.push(Raw {
                    start: at,
                    end: until,
                    text: word,
                    spaced,
                });
            }
            if !rest.is_empty() {
                return None;
            }
        }
        lines.push(WordLine {
            answer: false,
            start,
            text,
            parts: finish(pieces, end),
        });
    }
    let mut lines = sung(lines)?;
    if !has_words(&lines) {
        return None;
    }
    lines.sort_by_key(|line| line.start);
    Some(lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const FILE: &str = "version: '1.0'
metadata:
  instrumental: false
lines:
- text: 'It''s 歌声'
  start_ms: 1000
  end_ms: 2500
  words:
  - text: 'It''s '
    start_ms: 1000
  - text: 歌
    start_ms: 1300
    end_ms: 1500
  - text: \"声\"
    start_ms: 1700
- text: End
  start_ms: 3000
plain: |-
  It's 歌声
  End";

    #[test]
    fn only_the_original_words_get_a_sweep() {
        let mut file = String::from("version: 1.0\nlines:\n");
        for i in 1..=6 {
            let ms = i * 2_000;
            file.push_str(&format!(
                "- text: 青い小包です {i}\n  start_ms: {ms}\n  words:\n  - text: 青い\n    start_ms: {ms}\n  - text: 小包です {i}\n    start_ms: {}\n- text: Aoi kozutsumi desu {i}\n  start_ms: {ms}\n",
                ms + 500
            ));
        }
        let lines = parse_lyricsfile(&file).unwrap();
        assert_eq!(lines.len(), 12);
        assert_eq!(lines[4].parts[1].start, Duration::from_millis(6500));
        assert_eq!(lines[5].text, "Aoi kozutsumi desu 3");
        assert!(lines[5].parts.is_empty());
    }

    #[test]
    fn word_boundaries_and_last_end_come_from_the_line() {
        let lines = parse_lyricsfile(FILE).unwrap();
        assert_eq!(lines.len(), 2);
        let parts = &lines[0].parts;
        assert_eq!(super::super::joined(parts), "It's 歌声");
        assert_eq!(parts[0].end, Duration::from_millis(1300));
        assert_eq!(parts[1].end, Duration::from_millis(1500));
        assert_eq!(parts[2].end, Duration::from_millis(2500));
        assert!(lines[1].parts.is_empty());
        for malformed in ["999", "2501", "18446744073709551615", "bad"] {
            assert!(parse_lyricsfile(&FILE.replace("1700", malformed)).is_none());
        }
        assert!(parse_lyricsfile(&FILE.replace("歌声", "歌")).is_none());
        assert!(parse_lyricsfile(&FILE.replace("1.0", "2.0")).is_none());
    }

    proptest! {
        #[test]
        fn canonical_pieces_round_trip(
            pieces in prop::collection::vec(("[a-z界]{1,6}", any::<bool>(), 1u32..1000), 1..16)
        ) {
            let mut line = String::new();
            let mut words = String::new();
            let mut time = 0;
            for (piece, spaced, length) in &pieces {
                if *spaced && !line.is_empty() { line.push(' '); }
                line.push_str(piece);
                words.push_str(&format!("  - text: {piece}\n    start_ms: {time}\n"));
                time += length;
            }
            let file = format!("version: 1.0\nlines:\n- text: {line}\n  start_ms: 0\n  end_ms: {time}\n  words:\n{words}");
            let actual = parse_lyricsfile(&file).unwrap();
            let parts = &actual[0].parts;
            prop_assert_eq!(super::super::joined(parts), line);
            prop_assert_eq!(parts.len(), pieces.len());
            for (part, (piece, _, length)) in parts.iter().zip(pieces) {
                prop_assert_eq!(&part.text, &piece);
                prop_assert_eq!(part.end - part.start, Duration::from_millis(length.into()));
            }
        }
    }
}
