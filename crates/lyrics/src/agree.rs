//! Whether a source's timed lines are another's lyrics, timed alike: what keeps a source that
//! is preferred, but wrong for this song, from replacing lyrics that match it. Unison is timed
//! by anyone; an entry can carry another text (vandalised, or another song's) or be timed for
//! another cut of the song (a music video's longer intro), and a word-timed answer otherwise
//! wins over every answer timed by the line.
//!
//! The reference's lines are looked for in the other lyrics, not the other way round: a source
//! timed by the word often has lines the reference doesn't (ad-libs and backing vocals on
//! lines of their own, singers' names, credits, a spoken intro), and those mustn't count
//! against it. Each reference line's words are looked for in the other lyrics' text sung at
//! about the same time, run together, so lines broken differently ("I'm your number one, I'm
//! your number one" as one line or two), words split into syllables ("Scara mouche") and
//! spellings a letter apart ("living", "livin'") still match. When the words can't be
//! compared, check the line starts instead.
//!
//! Calibrated on 35 songs (2026-12-04): every correct answer matched at least 91 %
//! of the reference's lines. The wrong ones (timed for another cut, or vandalised and
//! timed 10 s late) 36 % or less.
//!
//! `on_the_clock_of` is the stricter question of a slowed or sped-up version: are its lines
//! the original's (`lrclib::LrcLib::copied_times`)?

use std::collections::HashMap;
use std::iter::Peekable;
use std::time::Duration;

use crate::{Line, Part};

/// How far apart in the song two sources may put the same words.
const DRIFT: Duration = Duration::from_secs(2);
/// How long the last line is taken to last.
const LAST_LINE: Duration = Duration::from_secs(10);
/// Below this many informative lines there is too little text to judge.
const MIN_LINES: usize = 6;
/// The share of the reference's lines, in tenths, that must be found for the lyrics to agree.
const AGREE_TENTHS: usize = 8;

/// A song needs a few thousand steps. Hours of lines could need billions.
const MAX_STEPS: usize = 1_000_000;

/// Check the reference's words at their times. Even a short or romanized
/// song may have a few lines that identify where we are in the recording.
pub fn agrees(lines: &[Line], reference: &[Line]) -> bool {
    agrees_with_words(lines, &[], reference)
}

/// Compare the first sung word where the line's own stamp can be early.
pub fn agrees_with_words(lines: &[Line], parts: &[Vec<Part>], reference: &[Line]) -> bool {
    if !other_script(lines, reference) {
        let (found, of) = found(lines, reference);
        if of >= MIN_LINES {
            return found * 10 >= of * AGREE_TENTHS && !shifted(lines, parts, reference);
        }
    }
    let mine: Vec<_> = sung_starts(lines).collect();
    let theirs: Vec<_> = sung_starts(reference).collect();
    if theirs.is_empty() {
        return true;
    }
    let mut available = mine.iter().copied().peekable();
    let aligned = theirs
        .iter()
        .filter(|l| pair_start(&mut available, l.start).is_some())
        .count();
    if aligned * 10 < theirs.len() * AGREE_TENTHS {
        return false;
    }

    let unique = distinct_lines(lines);
    let (mut shared, mut matched) = (0, 0);
    for (text, start) in distinct_lines(reference) {
        if let Some(a) = start
            && let Some(&Some(b)) = unique.get(&text)
        {
            shared += 1;
            matched += usize::from(a.abs_diff(b) <= ONE_CLOCK);
        }
    }
    if shared > 0 {
        return matched * 10 >= shared * AGREE_TENTHS;
    }

    // On a regular beat the wrong lines can pair just as well. Without
    // words to tell them apart, only an unambiguous alignment wins.
    !ties_after_shift(&mine, &theirs, aligned) && !ties_after_shift(&theirs, &mine, aligned)
}

/// Nearby text can still match when a whole verse is seconds late. A line
/// stamp tells us when its first word is due. Pair repeated phrases in order
/// only when both sheets have the same number of them, so an extra chorus
/// can't move the rest by one. Ignore lines that break differently.
fn shifted(lines: &[Line], parts: &[Vec<Part>], reference: &[Line]) -> bool {
    if lines.len().min(reference.len()) < MIN_LINES {
        return false;
    }
    fn starts(lines: &[Line], parts: &[Vec<Part>]) -> HashMap<String, Vec<Duration>> {
        let mut starts = HashMap::<_, Vec<_>>::with_capacity(lines.len());
        for (i, line) in lines.iter().enumerate() {
            let text = letters(&line.text);
            if text.is_empty() {
                continue;
            }
            let first = parts.get(i).and_then(|pieces| {
                pieces
                    .iter()
                    .find(|part| part.text.chars().any(char::is_alphanumeric))
            });
            starts
                .entry(text)
                .or_default()
                .push(first.map_or(line.start, |p| p.start));
        }
        starts
    }

    // LRC often leads the voice by nearly a second. Only a consistent
    // shift in the same direction is evidence against the recording.
    const SLACK: Duration = Duration::from_millis(1500);
    let mine = starts(lines, parts);
    let (mut early, mut late, mut pairs) = (0, 0, 0);
    for (text, theirs) in starts(reference, &[]) {
        let Some(ours) = mine.get(&text).filter(|v| v.len() == theirs.len()) else {
            continue;
        };
        for (&a, b) in ours.iter().zip(theirs) {
            pairs += 1;
            early += usize::from(b.saturating_sub(a) > SLACK);
            late += usize::from(a.saturating_sub(b) > SLACK);
        }
    }
    pairs >= MIN_LINES && early.max(late) * 10 >= pairs * AGREE_TENTHS
}

/// A repeated chorus can't tell us which occurrence the other sheet means.
fn distinct_lines(lines: &[Line]) -> HashMap<String, Option<Duration>> {
    let mut starts = HashMap::new();
    for line in lines {
        let text = letters(&line.text);
        if !text.is_empty() {
            starts
                .entry(text)
                .and_modify(|s| *s = None)
                .or_insert(Some(line.start));
        }
    }
    starts
}

/// Slide one sheet later, so far that no line still meets its own partner
/// from the other end of the tolerance. Until a missed line can reach its
/// next partner, the greedy pairing can only lose matches. Jump straight to
/// the first such offset. A sheet too long to compare counts as a tie.
fn ties_after_shift(lines: &[&Line], reference: &[&Line], needed: usize) -> bool {
    let mut shift = ONE_CLOCK * 2 + Duration::from_nanos(1);
    // Even the first reference line must leave room for all needed pairs.
    let latest = lines[lines.len() - needed].start.saturating_add(ONE_CLOCK);
    let mut steps = 0;
    while reference[0].start.saturating_add(shift) <= latest {
        let mut available = lines.iter().copied().peekable();
        let mut next = Duration::MAX;
        let mut matched = 0;
        for (i, line) in reference.iter().enumerate() {
            steps += 1;
            if steps > MAX_STEPS {
                return true;
            }
            let Some(start) = line.start.checked_add(shift) else {
                break;
            };
            if pair_start(&mut available, start).is_some() {
                matched += 1;
                if matched == needed {
                    return true;
                }
            } else if let Some(later) = available.peek() {
                next = next.min(later.start - line.start - ONE_CLOCK);
                if matched + reference.len() - i - 1 < needed {
                    break;
                }
            } else {
                break;
            }
        }
        if next == Duration::MAX {
            break;
        }
        shift = next;
    }
    false
}

/// A pronunciation or backing vocal at the same instant adds no new start.
fn sung_starts(lines: &[Line]) -> impl Iterator<Item = &Line> {
    lines
        .chunk_by(|a, b| a.start == b.start)
        .filter_map(|group| group.iter().find(|line| !line.text.trim().is_empty()))
}

/// Match chronological starts one to one, so one line can't cover a cluster.
fn pair_start<'a>(
    lines: &mut Peekable<impl Iterator<Item = &'a Line>>,
    start: Duration,
) -> Option<&'a Line> {
    let from = start.saturating_sub(ONE_CLOCK);
    while lines.next_if(|l| l.start < from).is_some() {}
    lines.next_if(|l| l.start.abs_diff(start) <= ONE_CLOCK)
}

/// Two fields of the same record should supply the same words, even
/// when there are too few lines to compare independent providers.
pub fn same_words(lines: &[Line], reference: &[Line]) -> bool {
    same_words_with_timing(lines, &[], reference)
}

/// The word file's starts must also fit its record's synced lyrics.
pub fn same_words_with_timing(lines: &[Line], parts: &[Vec<Part>], reference: &[Line]) -> bool {
    let (found, of) = found(lines, reference);
    if of == 0 {
        let joined = |lines: &[Line]| lines.iter().map(|l| letters(&l.text)).collect::<String>();
        return joined(lines) == joined(reference);
    }
    (found * 10 >= of * AGREE_TENTHS || matches_romanization(lines, reference, of))
        && !shifted(lines, parts, reference)
}

// Some records put the native script in the word file and its romanization
// in the synced lines (or return separate records for the same song).
// Require nine in ten informative starts in both directions, one to one,
// plus either shared Latin lines or matching Japanese/Korean readings.
fn matches_romanization(lines: &[Line], reference: &[Line], of: usize) -> bool {
    use crate::enrich::{Script, has_non_latin};
    let mine = Script::of(lines.iter().map(|l| l.text.as_str()));
    let theirs = Script::of(reference.iter().map(|l| l.text.as_str()));
    if !mine.more_native_than(theirs) || !other_script(lines, reference) {
        return false;
    }
    let mut reading = reference
        .iter()
        .filter(|l| !telling_words(&l.text).is_empty())
        .peekable();
    let (mut count, mut aligned, mut latin, mut matched) = (0, 0, 0, 0);
    let mut readings = Vec::new();
    let mut shared = std::collections::HashSet::new();
    for line in lines {
        let words = telling_words(&line.text);
        if words.is_empty() {
            continue;
        }
        count += 1;
        let pair = pair_start(&mut reading, line.start);
        aligned += usize::from(pair.is_some());
        if !has_non_latin(&line.text) {
            latin += 1;
            matched += usize::from(pair.is_some_and(|l| mostly_in(&words, &letters(&l.text))));
        } else if let Some(other) = pair {
            if has_non_latin(&other.text) {
                if line.text == other.text {
                    shared.insert(line.text.as_str());
                    continue;
                }
                if mostly_in(&words, &letters(&other.text)) {
                    continue;
                }
                if Script::of([other.text.as_str()]).is_native() {
                    return false;
                }
            }
            readings.push((line.text.as_str(), other.text.as_str()));
        }
    }
    if aligned * 10 < 9 * of.max(count) {
        return false;
    }
    let shared_latin = latin >= MIN_LINES && matched * 10 >= latin * AGREE_TENTHS;
    // On a partly romanized sheet there can be fewer than four readings.
    // Count unchanged originals too, only on an otherwise complete match.
    if aligned != count || count != of || matched != latin {
        shared.clear();
    }
    let phonetic = crate::parallel::reading::select(readings.into_iter(), shared).is_some()
        && (latin < 3 || matched * 10 >= latin * AGREE_TENTHS);
    shared_latin || phonetic
}

/// How far apart lines of one clock may start in two sources.
const ONE_CLOCK: Duration = Duration::from_secs(1);
/// The share of lines, in tenths, that must start so.
const ONE_CLOCK_TENTHS: usize = 6;

/// Whether the later half of `original`'s lines start in `lines` when they do in it: whether a
/// slowed or sped-up version's `lines` run on the original's clock. The version's own lines
/// fall further from it as the song plays. `None` for lyrics too short to judge or in another
/// script.
///
/// On 16 versions (2026-12-26) the 8 with the original's times came to 69 % or more against
/// most of its records, and stretched by 2 % to 56 % at most; the other 8 to 10 % or less.
pub fn on_the_clock_of(original: &[Line], lines: &[Line]) -> Option<bool> {
    if other_script(lines, original) {
        return None;
    }
    let half = original.last()?.start / 2;
    let mut mine: Vec<_> = lines.iter().map(|l| (l.start, letters(&l.text))).collect();
    mine.sort_by_key(|(start, _)| *start);
    let (mut found, mut of) = (0, 0);
    for line in original.iter().filter(|l| l.start >= half) {
        let words = telling_words(&line.text);
        if words.is_empty() {
            continue;
        }
        of += 1;
        let from = line.start.saturating_sub(ONE_CLOCK);
        let first = mine.partition_point(|(start, _)| *start < from);
        found += usize::from(
            (mine[first..].iter())
                .take_while(|(start, _)| *start <= line.start.saturating_add(ONE_CLOCK))
                .any(|(_, text)| mostly_in(&words, text)),
        );
    }
    (of >= MIN_LINES).then_some(found * 10 >= of * ONE_CLOCK_TENTHS)
}

/// How many of `reference`'s lines with words have them mostly in `lines` at about the same
/// time, and how many have words.
fn found(lines: &[Line], reference: &[Line]) -> (usize, usize) {
    // Chronological lines have nondecreasing ends too, even with blank lines
    // and shared timestamps. Preserve the full scan for unordered input.
    let sorted = lines.is_sorted_by_key(|l| l.start) && reference.is_sorted_by_key(|l| l.start);
    let mine: Vec<_> = spans(lines)
        .map(|(start, end, text)| (start, end, letters(text)))
        .filter(|(_, _, text)| !text.is_empty())
        .collect();
    let (mut first, mut last) = (0, 0);
    let mut near = String::new();
    let (mut found, mut of) = (0, 0);
    for (start, end, text) in spans(reference) {
        let words = telling_words(text);
        if words.is_empty() {
            continue;
        }
        of += 1;
        let (from, to) = (start.saturating_sub(DRIFT), end.saturating_add(DRIFT));
        let nearby = if sorted {
            while first < mine.len() && mine[first].1 < from {
                first += 1;
            }
            last = last.max(first);
            while last < mine.len() && mine[last].0 <= to {
                last += 1;
            }
            &mine[first..last]
        } else {
            &mine[..]
        };
        near.clear();
        for (s, e, text) in nearby {
            if *s <= to && *e >= from {
                near.push_str(text);
            }
        }
        found += usize::from(mostly_in(&words, &near));
    }
    (found, of)
}

/// A line's words run together, backing vocals included, without a String per word.
pub(crate) fn letters(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn telling_words(text: &str) -> Vec<String> {
    let mut words = words(text);
    words.retain(|w| telling(w));
    words
}

/// Whether half of `words` or more are in `text` (`letters`).
fn mostly_in(words: &[String], text: &str) -> bool {
    2 * words.iter().filter(|w| sung_in(w, text)).count() >= words.len()
}

/// Each line lasts until the next timestamp, including an instrumental gap.
fn spans(lines: &[Line]) -> impl Iterator<Item = (Duration, Duration, &str)> {
    lines.iter().enumerate().map(|(i, line)| {
        let end = lines.get(i + 1).map_or_else(
            || line.start.saturating_add(LAST_LINE),
            |next| next.start.max(line.start),
        );
        (line.start, end, line.text.as_str())
    })
}

/// A character of a script written without spaces (Chinese, Japanese), or Hangul: each one a
/// word of its own.
fn spaceless(c: char) -> bool {
    c.is_alphanumeric() && u32::from(c) >= 0x2E80
}

/// A word that tells lyrics apart: three letters or more, or one of a script written without
/// spaces ("a", "I", "to" are in any lyrics).
fn telling(word: &str) -> bool {
    word.chars().count() >= 3 || word.chars().any(spaceless)
}

/// Whether `word` is in `text` (words run together), or a letter short of it ("living" in
/// "livin").
fn sung_in(word: &str, text: &str) -> bool {
    if text.contains(word) {
        return true;
    }
    let mut chars = word.chars();
    let last = chars.next_back();
    word.chars().count() >= 4
        && last.is_some_and(|c| !spaceless(c))
        && text.contains(chars.as_str())
}

/// A line's words, lower case, without punctuation, and without what's in brackets (ad-libs,
/// notes).
fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut depth = 0u32;
    for c in text.chars() {
        match c {
            '(' | '[' | '（' => depth += 1,
            ')' | ']' | '）' => depth = depth.saturating_sub(1),
            _ if depth > 0 => {}
            // An apostrophe joins a word: "it's", "livin'".
            '\'' | '’' => {}
            _ if spaceless(c) => {
                take(&mut word, &mut out);
                out.push(c.to_lowercase().collect());
            }
            _ if c.is_alphanumeric() => word.extend(c.to_lowercase()),
            _ => take(&mut word, &mut out),
        }
        if depth > 0 {
            take(&mut word, &mut out);
        }
    }
    take(&mut word, &mut out);
    out
}

fn take(word: &mut String, out: &mut Vec<String>) {
    if !word.is_empty() {
        out.push(std::mem::take(word));
    }
}

/// Whether the two lyrics are written in different scripts: their shares of letters outside
/// the Latin alphabet a tenth or more apart, or one with none and the other with some. Korean
/// lyrics with English in them came to 13-24 % against their romanization's 0 %; the same
/// lyrics from two sources within 2 % of each other.
fn other_script(a: &[Line], b: &[Line]) -> bool {
    let (a, b) = (non_latin(a), non_latin(b));
    let (low, high) = (a.min(b), a.max(b));
    high - low >= 0.1 || (low < 0.02 && high >= 0.05)
}

/// The share of the lyrics' letters outside the Latin alphabet (with its accented letters).
fn non_latin(lines: &[Line]) -> f64 {
    let (mut latin, mut other) = (0u32, 0u32);
    for c in lines
        .iter()
        .flat_map(|l| l.text.chars())
        .filter(|c| c.is_alphabetic())
    {
        let n = u32::from(c);
        if n < 0x250 || (0x1E00..0x1F00).contains(&n) {
            latin += 1;
        } else {
            other += 1;
        }
    }
    f64::from(other) / f64::from((latin + other).max(1))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn line(start_ms: u64, text: &str) -> Line {
        Line {
            start: Duration::from_millis(start_ms),
            text: text.into(),
        }
    }

    /// Made-up lyrics, a line every four seconds from `first` ms.
    fn song(first: u64) -> Vec<Line> {
        [
            "Placeholder morning over the harbour",
            "Every light along the water",
            "I'm your lantern, I'm your lantern",
            "Keep the window open (open)",
            "Paper boats are drifting slowly",
            "Nobody counts the hours",
            "I'm your lantern, yeah, I'm living that",
            "Sing it back across the river",
        ]
        .iter()
        .enumerate()
        .map(|(i, t)| line(first + 4000 * i as u64, t))
        .collect()
    }

    #[test]
    fn the_same_lyrics_from_another_source_should_agree() {
        let reference = song(500);
        // Spelt and broken into lines differently, split into syllables, an ad-lib dropped,
        // half a second later, with lines of its own: a singer's name, an ad-lib, a credit.
        let mut other = song(1000);
        other[6].text = "I'm your lan tern, yeah, I'm livin' that".into();
        other[3].text = "Keep the window open".into();
        let split = other.remove(2).start.as_millis() as u64;
        other.insert(2, line(split, "I'm your lantern"));
        other.insert(3, line(split + 2000, "I'm your lantern"));
        other.insert(0, line(0, "Lyrics by: Someone Else"));
        other.insert(1, line(200, "Singer:"));
        other.push(line(31_000, "Yes"));
        assert!(agrees(&other, &reference));
    }

    #[test]
    fn a_small_shift_cannot_hide_inside_the_nearby_lines() {
        let reference = song(5000);
        for start in [2000, 3000, 7000, 8000] {
            assert!(!agrees(&song(start), &reference), "{start}");
        }
        assert!(agrees(&song(5900), &reference));
    }

    #[test]
    fn lyrics_timed_for_another_cut_or_with_lines_made_up_should_not_agree() {
        let reference = song(500);
        // Ten seconds later throughout: a music video's intro.
        assert!(!agrees(&song(10_500), &reference));
        // On time, but a third of the lines replaced.
        let mut vandalised = song(500);
        for i in [1, 4, 7] {
            vandalised[i].text = "Send a parcel to the moon tonight".into();
        }
        assert!(!agrees(&vandalised, &reference));

        // A word file in the original script and romanized synced lines.
        let mut reading = song(500);
        let mut native = song(700);
        for i in [1, 5] {
            reading[i].text = "dalbit upyeonham paran sopo".into();
            native[i].text = "달빛 우편함 파란 소포".into();
        }
        let mut wrong = native.clone();
        for i in [0, 3] {
            wrong[i].text = "Violet postcards drifting inland".into();
        }
        let mut late = native.clone();
        for line in &mut late {
            line.start += Duration::from_secs(2);
        }
        for (file, want) in [(&native, true), (&wrong, false), (&late, false)] {
            assert_eq!(same_words(file, &reading), want);
        }
        assert!(!same_words(&native[..7], &reading[..7]));
        assert!(!same_words(&vandalised, &reference));
    }

    #[test]
    fn lines_should_only_be_on_the_originals_clock_at_its_speed() {
        let words = [
            "bamo", "dori", "gixa", "lemu", "nora", "paxi", "rilo", "tovu", "vina", "zemo", "koru",
            "mila",
        ];
        let at = |speed: f64, late: f64| -> Vec<Line> {
            (words.iter().enumerate())
                .map(|(i, word)| line(((5.0 * i as f64 * speed + late) * 1000.0) as u64, word))
                .collect()
        };
        let original = at(1.0, 0.0);
        for (speed, late, want) in [
            (1.0, 0.0, true),
            (1.0, 0.6, true),
            (1.03, 0.0, false),
            (1.12, 0.0, false),
            (0.95, 0.0, false),
        ] {
            let got = on_the_clock_of(&original, &at(speed, late));
            assert_eq!(got, Some(want), "x{speed}, {late} s late");
        }
        assert_eq!(on_the_clock_of(&original[..10], &original), None);
        assert_eq!(on_the_clock_of(&[], &original), None);
    }

    #[test]
    fn lyrics_too_short_or_in_another_script_need_matching_starts() {
        let reference = song(500);
        // Extra lines are fine. Blank stamps and duplicate matches don't count.
        assert!(agrees(&reference, &reference[..1]));
        assert!(!agrees(&reference, &[line(0, "Something else entirely")]));
        assert!(agrees(&reference, &[]));
        let short = [line(0, "I"), line(800, "am")];
        assert!(!agrees(&reference, &short));
        assert!(!agrees(&[line(0, "I"), line(800, "")], &short));
        assert!(agrees(&short, &short));
        assert!(!agrees(&[line(0, "Something else entirely")], &reference));
        // Hangul with some English, against its romanization: nothing to compare.
        let romanized: Vec<Line> = (0..8)
            .map(|i| {
                line(
                    500 + 4000 * i,
                    "Boran deusi muneojyeosseo, light up the sky",
                )
            })
            .collect();
        let hangul: Vec<Line> = (0..8)
            .map(|i| line(500 + 4000 * i, "보란 듯이 무너졌어 light up the sky"))
            .collect();
        assert!(agrees(&hangul, &romanized));
        assert!(
            !agrees(&song(500), &romanized),
            "the same script is compared"
        );
    }

    #[test]
    fn a_regular_beat_cannot_hide_a_whole_line_shift() {
        // Shared lines every fourth line, just one, all five, or none.
        let mut accepted = Vec::new();
        for (count, every, early) in [(40, 4, 8000), (40, 40, 8000), (5, 1, 4000), (40, 0, 8000)] {
            let mut reference = Vec::new();
            let mut copy = Vec::new();
            for i in 0..count {
                let at = 12_000 + i * 4000 + (i * 17 % 42) * 10;
                let shared = format!("marker{i}x");
                let same = every != 0 && i % every == every / 2;
                reference.push(line(at, if same { &shared } else { "파란 소포" }));
                copy.push(line(at - early, if same { &shared } else { "paran sopo" }));
            }
            if agrees(&copy, &reference) {
                accepted.push((count, every));
            }
            for (i, l) in copy.iter_mut().enumerate() {
                l.start += Duration::from_millis(early + (i as u64 * 137 % 601) - 300);
            }
            assert!(agrees(&copy, &reference));
            // A copy that is a little late or early throughout is still in time.
            for late in [400, 1600] {
                let mut even = copy.clone();
                for (l, r) in even.iter_mut().zip(&reference) {
                    l.start = r.start + Duration::from_millis(late) - ONE_CLOCK;
                }
                assert!(agrees(&even, &reference), "{late}");
            }
            // Without a shared line, trimming either end ties a one-line shift.
            assert_eq!(agrees(&copy[1..], &reference), every != 0);
            assert_eq!(agrees(&copy[..copy.len() - 1], &reference), every != 0);
            copy.insert(0, line(2000, "intro"));
            copy.push(line(180_000, "outro"));
            assert!(agrees(&copy, &reference));
            if every != 0 {
                // Every start still pairs, but the shared words moved.
                let mut previous = String::from("extra");
                for l in &mut copy {
                    std::mem::swap(&mut l.text, &mut previous);
                }
                assert!(!agrees(&copy, &reference));
            }
        }
        assert!(accepted.is_empty(), "{accepted:?}");
    }

    #[test]
    fn an_endless_comparison_gives_up_and_keeps_the_reference() {
        let (mut at, mut seed) = (1000, 2718);
        let (mut copy, mut reference) = (Vec::new(), Vec::new());
        for i in 0..5000 {
            seed = seed * 48_271 % 2_147_483_647;
            at += 2500 + seed % 3000;
            copy.push(line(at, "파란 소포"));
            reference.push(line(at + if i % 6 == 0 { 1100 } else { 0 }, "paran sopo"));
        }
        let began = std::time::Instant::now();
        assert!(!agrees(&copy, &reference));
        assert!(began.elapsed() < Duration::from_secs(5));
        assert!(agrees(&copy[..200], &reference[..200]));
    }

    #[test]
    fn simultaneous_readings_share_one_start() {
        let native: Vec<_> = (1..=8).map(|i| line(i * 4000, "달빛 우편함")).collect();
        let bilingual: Vec<_> = native
            .iter()
            .flat_map(|l| {
                [
                    l.clone(),
                    Line {
                        start: l.start,
                        text: "dalbit upyeonham".into(),
                    },
                ]
            })
            .collect();
        assert!(agrees(&native, &bilingual));
        assert!(!agrees(&native[..5], &bilingual));
    }

    #[test]
    fn words_should_drop_brackets_and_punctuation_and_split_scripts_without_spaces() {
        assert_eq!(
            words("Livin' (livin') that LIFE!"),
            ["livin", "that", "life"]
        );
        assert_eq!(words("夜に駆ける"), ["夜", "に", "駆", "け", "る"]);
        assert_eq!(words("[Chorus]"), Vec::<String>::new());
    }

    proptest! {
        /// A steady chorus shifts as a whole even when each late word is
        /// closer to the next line and the line stamps themselves are right.
        #[test]
        fn repeated_words_keep_their_own_place(
            late in 2000u64..4000,
            lead in 0u64..=900,
            count in MIN_LINES..25,
        ) {
            let lines: Vec<_> = (0..count)
                .map(|i| line(4000 * i as u64, "Lantern"))
                .collect();
            for (ms, expected) in [(late, false), (lead, true)] {
                let parts: Vec<_> = lines.iter().map(|l| {
                    let start = l.start + Duration::from_millis(ms);
                    vec![Part { start, end: start + Duration::from_millis(100), text: l.text.clone(), spaced: false }]
                }).collect();
                prop_assert_eq!(agrees_with_words(&lines, &parts, &lines), expected);
                prop_assert_eq!(same_words_with_timing(&lines, &parts, &lines), expected);
            }
        }

        /// On a quarter-second grid every possible pairing has a grid
        /// offset. Check the jumps against trying them all.
        #[test]
        fn skipping_offsets_never_misses_a_tie(
            a in prop::collection::vec(0u64..40, 1..12),
            b in prop::collection::vec(0u64..40, 1..12),
        ) {
            let sheet = |mut starts: Vec<u64>| {
                starts.sort_unstable();
                starts.dedup();
                starts.into_iter().map(|t| line(t * 250, "x")).collect::<Vec<_>>()
            };
            let (a, b) = (sheet(a), sheet(b));
            let mine: Vec<_> = a.iter().collect();
            let theirs: Vec<_> = b.iter().collect();
            let best = (9..=43).map(|offset| {
                let mut available = a.iter().peekable();
                let shift = Duration::from_millis(offset * 250);
                b.iter().filter(|l| pair_start(&mut available, l.start + shift).is_some()).count()
            }).max().unwrap();
            for needed in 1..=a.len().min(b.len()) {
                prop_assert_eq!(ties_after_shift(&mine, &theirs, needed), best >= needed);
            }
        }

        /// Any lyrics agree with themselves, and the check never panics on any text.
        #[test]
        fn any_lyrics_agree_with_themselves(
            lines in prop::collection::vec((0u64..300_000, ".{0,40}"), 0..60)
        ) {
            let mut lines: Vec<Line> = lines.iter().map(|(ms, t)| line(*ms, t)).collect();
            prop_assert!(agrees(&lines, &lines));
            lines.sort_by_key(|l| l.start);
            prop_assert!(agrees(&lines, &lines));
        }
    }
}
