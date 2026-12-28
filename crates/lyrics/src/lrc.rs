//! The LRC format: `[mm:ss.xx]` time stamps before each line.

use std::time::Duration;

use crate::parallel::{self, Companion};

/// One timed line. `text` is empty for a stamped blank line (an instrumental gap).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub start: Duration,
    pub text: String,
}

/// A track's lyrics: timed lines, or one block of plain text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lyrics {
    Synced(Vec<Line>),
    Plain(String),
}

/// The most timed lines one song's lyrics give; past it they count as untimed.
pub(crate) const MAX_LINES: usize = 5_000;
/// The most memory they take, in bytes: a real song's take well under one MiB.
pub(crate) const MAX_UNFOLDED: usize = 4 * 1024 * 1024;

/// The most characters one line has. A text with a longer one isn't a song's words: it counts
/// as untimed, and searching the line for its rows would keep the window busy.
pub const MAX_LINE: usize = 5_000;

/// Whether `line` is longer than any line of a song (`MAX_LINE`).
pub(crate) fn too_long(line: &str) -> bool {
    line.len() > MAX_LINE && line.chars().nth(MAX_LINE).is_some()
}

/// What a text may still unfold to. A line is copied once for each of its stamps, so a small
/// text can ask for gigabytes: the copies are counted here before they're made.
pub(crate) struct Room {
    lines: usize,
    bytes: usize,
}

impl Room {
    pub(crate) fn new() -> Room {
        Room {
            lines: MAX_LINES,
            bytes: MAX_UNFOLDED,
        }
    }

    /// Takes the room of `lines` lines of `each` bytes; `None` when there isn't that much.
    pub(crate) fn take(&mut self, lines: usize, each: usize) -> Option<()> {
        self.lines = self.lines.checked_sub(lines)?;
        self.bytes = self.bytes.checked_sub(lines.checked_mul(each)?)?;
        Some(())
    }
}

/// Parses LRC text into lines sorted by time. `None` if no line carries a time stamp, or if
/// they unfold past what a song's lyrics hold (`Room`) or one is too long (`MAX_LINE`), so
/// the caller can fall back to plain lyrics.
///
/// A line may carry several stamps (`[00:10.00][00:42.00]Chorus`), and becomes one line
/// per stamp. `[offset:±ms]` moves every line: a positive offset shows them sooner. Other
/// tags (`[ar:…]`, `[ti:…]`) and untimed lines never enter the clock. A stamp with no
/// text is kept as an empty line, the gap before the next one.
pub fn parse(text: &str) -> Option<Vec<Line>> {
    read(text).map(|(lines, _, _)| lines)
}

/// Keep the file order and the full precision of the stamps until any parallel
/// text has been separated. In particular a positive offset can clamp several
/// different stamps to zero.
struct Rows<'a> {
    timed: Vec<(Stamp, &'a str)>,
    offset_ms: i64,
    companion: Option<Companion>,
    doubled: bool,
}

fn rows(text: &str) -> Option<Rows<'_>> {
    let mut timed = Vec::new();
    let offset_ms = each_timed(text, |stamps, words| {
        timed.extend(stamps.iter().map(|&stamp| (stamp, words)));
    })?;
    let before = timed.len();
    let companion = parallel::separate_by(
        &mut timed,
        |&(stamp, words)| (Duration::from_millis(stamp.ms as u64), words),
        |a, b| a.0.rounds_to(b.0) || b.0.rounds_to(a.0),
    );
    Some(Rows {
        doubled: before != timed.len(),
        timed,
        offset_ms,
        companion,
    })
}

pub(crate) fn read(text: &str) -> Option<(Vec<Line>, Option<Companion>, bool)> {
    let Rows {
        mut timed,
        offset_ms,
        companion,
        doubled,
    } = rows(text)?;
    // Stable, so lines sharing a stamp keep the file's order.
    timed.sort_by_key(|(stamp, _)| stamp.ms);
    let lines = timed
        .into_iter()
        .map(|(stamp, text)| Line {
            start: Duration::from_millis(
                u64::try_from(stamp.ms.saturating_sub(offset_ms)).unwrap_or(0),
            ),
            text: text.to_owned(),
        })
        .collect();
    Some((lines, companion, doubled))
}

/// Gives `line` each timed line of `text` in the file's order: its stamps and its words, once
/// there is room for a copy per stamp. The text's offset, or `None` as `parse` has it.
fn each_timed<'a>(text: &'a str, mut line: impl FnMut(&[Stamp], &'a str)) -> Option<i64> {
    let (mut stamps, mut offset_ms) = (Vec::new(), 0);
    let (mut room, mut any) = (Room::new(), false);
    for raw in text.lines() {
        let words = stamped(raw, &mut stamps, &mut offset_ms).trim();
        if stamps.is_empty() {
            continue;
        }
        if too_long(words) {
            return None;
        }
        room.take(stamps.len(), size_of::<Line>() + words.len())?;
        any = true;
        line(&stamps, words);
    }
    any.then_some(offset_ms)
}

/// The words of a text whose timing `parse` refuses, each line once and as written: more lines
/// than can be followed can still be read. `None` when no stamped line has any.
pub(crate) fn words(text: &str) -> Option<String> {
    let (mut stamps, mut offset_ms) = (Vec::new(), 0);
    let mut words = String::new();
    for raw in text.lines() {
        let line = stamped(raw, &mut stamps, &mut offset_ms).trim();
        if !stamps.is_empty() {
            words.push_str(line);
            words.push('\n');
        }
    }
    let words = words.trim();
    (!words.is_empty()).then(|| words.to_string())
}

/// Whether the parsed lines include any words. A gap alone isn't a lyric.
pub(crate) fn has_timed_words(text: &str) -> bool {
    let mut sung = false;
    each_timed(text, |_, words| sung |= !words.is_empty()).is_some() && sung
}

/// The first sung text after separating the editions, without copying every line.
pub(crate) fn first_words(text: &str) -> Option<&str> {
    rows(text)?
        .timed
        .into_iter()
        .filter(|(_, words)| !words.is_empty())
        .min_by_key(|(stamp, _)| stamp.ms)
        .map(|(_, words)| words)
}

#[derive(Clone, Copy)]
pub(crate) struct Stamp {
    pub ms: i64,
    digits: usize,
}

impl Stamp {
    fn rounds_to(self, other: Self) -> bool {
        self.digits == 3 && other.digits == 2 && (self.ms as u64 + 5) / 10 == other.ms as u64 / 10
    }
}

/// Reads the tags at the start of one line of LRC: its time stamps into `stamps` (emptied
/// first; left empty on a line with a metadata tag, which holds no lyrics), and an
/// `[offset:±ms]` into `offset_ms`. Returns the text after the tags, as written.
pub(crate) fn stamped<'a>(raw: &'a str, stamps: &mut Vec<Stamp>, offset_ms: &mut i64) -> &'a str {
    stamps.clear();
    let mut rest = raw.trim();
    while let Some(tag) = rest.strip_prefix('[') {
        let Some(end) = tag.find(']') else { break };
        let inner = &tag[..end];
        if let Some(stamp) = stamp(inner) {
            stamps.push(stamp);
        } else if let Some(value) = inner.strip_prefix("offset:") {
            *offset_ms = value.trim().parse().unwrap_or(0);
        } else {
            // A metadata tag: nothing on this line is lyrics.
            stamps.clear();
            break;
        }
        rest = &tag[end + 1..];
    }
    rest
}

/// `mm:ss`, `mm:ss.x`, `mm:ss.xx`, `mm:ss.xxx` or `mm:ss:xx`, in milliseconds.
pub(crate) fn stamp(tag: &str) -> Option<Stamp> {
    let (minutes, rest) = tag.trim().split_once(':')?;
    let (seconds, fraction) = match rest.split_once(['.', ':']) {
        Some((s, f)) => (s, f),
        None => (rest, ""),
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(minutes) || !digits(seconds) || !(fraction.is_empty() || digits(fraction)) {
        return None;
    }
    let minutes: i64 = minutes.parse().ok()?;
    let seconds: i64 = seconds.parse().ok()?;
    // Tenths, hundredths or thousandths, by how many digits there are.
    let frac_ms = match fraction.len() {
        0 => 0,
        1 => fraction.parse::<i64>().ok()? * 100,
        2 => fraction.parse::<i64>().ok()? * 10,
        _ => fraction.get(..3)?.parse::<i64>().ok()?,
    };
    // A stamp too far out for milliseconds in an `i64` is no stamp.
    let ms = minutes
        .checked_mul(60)?
        .checked_add(seconds)?
        .checked_mul(1000)?
        .checked_add(frac_ms)?;
    Some(Stamp {
        ms,
        digits: fraction.len(),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use proptest::prelude::*;

    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn line(start: u64, text: &str) -> Line {
        Line {
            start: ms(start),
            text: text.into(),
        }
    }

    #[test]
    fn a_second_clock_with_different_breaks_is_not_another_voice() {
        let mut sung = String::from("[offset:+120]\n");
        let mut second = String::new();
        for i in 0..78 {
            let a = match i {
                75 | 77 => "",
                5 | 76 => "Blue parcel",
                _ => &format!("青い小包です {i}"),
            };
            let b = match i {
                33 | 75 | 77 => "",
                5 | 76 => "Blue parcel",
                _ => &format!("Aoi kozutsumi desu {i}"),
            };
            sung.push_str(&format!("[00:{}.40]{a}\n", 2 * i + 1));
            second.push_str(&format!("[00:{}.40]{b}\n", 2 * i + 1));
        }
        let sheet = format!("{sung}{second}");
        let lines = parse(&sheet).unwrap();
        assert_eq!(lines.len(), 78);
        assert_eq!(Some(lines), parse(&sung));
        assert_eq!(first_words(&sheet), Some("青い小包です 0"));

        // Even a single ad-lib in the second part deserves its own place.
        let duet = sheet.replacen("Aoi kozutsumi desu 0", "Oh", 1);
        assert_eq!(parse(&duet).unwrap().len(), 79);
        for reply in ["You take it all", "I came home", "Come over here"] {
            let duet = sheet.replacen("青い小包です 0", "昼の星", 1).replacen(
                "Aoi kozutsumi desu 0",
                reply,
                1,
            );
            assert_eq!(parse(&duet).unwrap().len(), 79);
        }
    }

    #[test]
    fn parse_should_sort_stamps_apply_the_offset_and_keep_blank_gaps() {
        let text = "[ar:Someone]\n\
                    [offset:+500]\n\
                    [00:10.00][00:30.50]Chorus line\n\
                    [00:05.20]First line\n\
                    \n\
                    [00:20.000]\n\
                    [00:25:10] Second line  \n\
                    not a timed line\n\
                    [01:02.5]Last\r\n";
        assert_eq!(
            parse(text),
            Some(vec![
                line(4_700, "First line"),
                line(9_500, "Chorus line"),
                line(19_500, ""),
                line(24_600, "Second line"),
                line(30_000, "Chorus line"),
                line(62_000, "Last"),
            ])
        );
        // No stamps at all: plain text, for the caller's unsynced fallback.
        assert_eq!(parse("[ti:Title]\nJust words\nMore words"), None);
        // A negative offset delays the lines.
        assert_eq!(
            parse("[offset:-250]\n[00:01.00]One"),
            Some(vec![line(1_250, "One")])
        );
        // A stamp past what milliseconds in an `i64` hold is left out; an offset that
        // would push a line past them stops it there.
        assert_eq!(
            parse("[200000000000000:00]Too late\n[00:01.00]One"),
            Some(vec![line(1_000, "One")])
        );
        assert_eq!(
            parse("[offset:-9223372036854775808]\n[153722867280912:00]Last"),
            Some(vec![line(i64::MAX as u64, "Last")])
        );
    }

    /// Text made of LRC's own pieces (brackets, colons, digit runs of any length, offsets,
    /// tags, line breaks) as well as any characters, so most lines get far into the parser.
    pub(crate) fn lrc_like() -> impl Strategy<Value = String> {
        let piece = prop_oneof![
            Just("[".to_string()),
            Just("]".to_string()),
            Just(":".to_string()),
            Just(".".to_string()),
            Just("offset:".to_string()),
            Just("ar:".to_string()),
            Just("+".to_string()),
            Just("-".to_string()),
            Just("\n".to_string()),
            Just("\r\n".to_string()),
            "[0-9]{1,22}",
            "\\[[0-9]{1,20}:[0-9]{1,20}([.:][0-9]{1,5})?\\]",
            "\\[offset:[+-]?[0-9]{1,20}\\]",
            any::<String>(),
        ];
        prop::collection::vec(piece, 0..40).prop_map(|p| p.concat())
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        /// However often its lines are stamped, a text gives all of them or none, never more
        /// than the room there is, and none when one is longer than a song's. Both readers.
        #[test]
        fn lines_never_unfold_past_the_room_there_is(
            lines in prop::collection::vec((1usize..600, 0usize..20_000), 1..5),
        ) {
            let copies: usize = lines.iter().map(|(stamps, _)| stamps).sum();
            for stamp in ["", "<00:01.00>"] {
                let text: String = lines
                    .iter()
                    .map(|(n, len)| {
                        format!("{}{stamp}{}\n", "[00:01.00]".repeat(*n), "a".repeat(*len))
                    })
                    .collect();
                let (count, held) = if stamp.is_empty() {
                    let lines = parse(&text).unwrap_or_default();
                    let held = lines.iter().map(|l| size_of::<Line>() + l.text.len()).sum();
                    (lines.len(), held)
                } else {
                    let lines = crate::words::parse_enhanced_lrc_lines(&text).unwrap_or_default();
                    let held = lines.iter().map(|l| size_of_val(l) + l.text.len()).sum::<usize>();
                    (lines.len(), held)
                };
                prop_assert!(count == 0 || count == copies, "{count} of {copies}");
                prop_assert!(held <= MAX_UNFOLDED, "{held}");
                let asked: usize = lines.iter().map(|(n, len)| n * len).sum();
                if lines.iter().any(|(_, len)| *len > MAX_LINE) {
                    prop_assert_eq!(count, 0);
                } else if asked < MAX_UNFOLDED / 2 {
                    prop_assert_eq!(count, copies);
                }
            }
        }
    }

    proptest! {
        /// Any text gives lines or `None`, never a panic, and the lines are in time order.
        #[test]
        fn any_text_parses_into_lines_in_time_order(text in lrc_like()) {
            if let Some(lines) = parse(&text) {
                prop_assert!(lines.is_sorted_by_key(|l| l.start), "{lines:?}");
            }
        }

        /// `has_timed_words` and `first_words` say what `parse` would give, without it.
        #[test]
        fn the_quick_reads_agree_with_parse(text in lrc_like()) {
            let lines = parse(&text);
            prop_assert_eq!(each_timed(&text, |_, _| {}).is_some(), lines.is_some());
            let first = lines
                .iter()
                .flatten()
                .map(|l| l.text.as_str())
                .find(|t| !t.is_empty());
            prop_assert_eq!(first_words(&text), first);
            prop_assert_eq!(has_timed_words(&text), first.is_some());
        }

        /// Well-formed timed lines, in any order, come back sorted by time; lines that share
        /// a time keep the file's order.
        #[test]
        fn timed_lines_come_back_in_time_order(
            written in prop::collection::vec((0u64..6_000_000, "[a-zA-Z0-9 ,.'!?]{0,24}"), 1..20),
        ) {
            let text: String = written
                .iter()
                .map(|(t, words)| {
                    format!("[{:02}:{:02}.{:03}]{words}\n", t / 60_000, t / 1_000 % 60, t % 1_000)
                })
                .collect();
            let mut want: Vec<Line> = written
                .iter()
                .map(|(t, words)| line(*t, words.trim()))
                .collect();
            want.sort_by_key(|l| l.start);
            prop_assert_eq!(parse(&text), Some(want));
        }
    }
}
