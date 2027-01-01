//! A clock identifies candidates. Only a matching pronunciation can remove
//! an individual reply, once four distinct pairs establish the pattern.

use std::collections::{HashMap, HashSet};

use super::{MIN_PAIRS, is_kana};

/// When comparing two sheets, unchanged originals can corroborate a smaller
/// set of readings only if every one of those readings matches.
pub(crate) fn select<'a>(
    lines: impl Iterator<Item = (&'a str, &'a str)>,
    unchanged: HashSet<&'a str>,
) -> Option<Vec<bool>> {
    let mut candidates = Vec::new();
    let mut kana = super::japanese::Readings::default();
    for (original, other) in lines {
        let lower = other.trim().to_lowercase();
        let original = original.trim();
        let reading = !chant(&lower)
            && if original.chars().any(is_kana) {
                kana.agrees(original, &lower)
            } else {
                let latin: String = lower.chars().filter(|c| c.is_alphanumeric()).collect();
                korean(original, &latin)
            };
        candidates.push(reading.then_some((original, lower)));
    }
    if candidates.is_empty() || candidates.len() + unchanged.len() < MIN_PAIRS {
        return None;
    }
    // A common answer to different calls could be a second voice. Keep
    // every occurrence of it without invalidating unrelated pairs.
    let mut meanings = HashMap::new();
    for (original, reading) in candidates.iter().flatten() {
        let seen = meanings.entry(reading).or_insert(Some(original));
        if *seen != Some(original) {
            *seen = None;
        }
    }
    let mut originals = HashSet::new();
    let matched: Vec<_> = candidates
        .iter()
        .map(|candidate| {
            if let Some((original, reading)) = candidate
                && meanings[reading].is_some()
            {
                originals.insert(*original);
                return true;
            }
            false
        })
        .collect();
    if !unchanged.is_empty() && matched.iter().all(|&m| m) {
        originals.extend(unchanged);
    }
    (originals.len() >= MIN_PAIRS).then_some(matched)
}

fn chant(lower: &str) -> bool {
    let mut words = lower
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty());
    let first = words.next();
    if words.clone().next().is_none() {
        return matches!(first, Some("oh" | "ooh" | "ah" | "la"));
    }
    words.all(|word| Some(word) == first)
}

const ONSET: [&str; 19] = [
    "g", "kk", "n", "d", "tt", "r", "m", "b", "pp", "s", "ss", "", "j", "jj", "ch", "k", "t", "p",
    "h",
];
const VOWEL: [&str; 21] = [
    "a", "ae", "ya", "yae", "eo", "e", "yeo", "ye", "o", "wa", "wae", "oe", "yo", "u", "wo", "we",
    "wi", "yu", "eu", "ui", "i",
];

/// The line transliterator spells each jamo independently of its neighbours.
pub(super) fn syllable(c: char) -> Option<[&'static str; 3]> {
    if !('가'..='힣').contains(&c) {
        return None;
    }
    let i = c as usize - '가' as usize;
    let end = [
        "", "g", "kk", "gs", "n", "nj", "nh", "d", "l", "lg", "lm", "lb", "ls", "lt", "lp", "lh",
        "m", "b", "bs", "s", "ss", "ng", "j", "ch", "k", "t", "p", "h",
    ];
    Some([
        if i / 588 == 5 { "l" } else { ONSET[i / 588] },
        VOWEL[i / 28 % 21],
        end[i % 28],
    ])
}

/// Each Hangul syllable encodes its onset, vowel and optional final.
fn korean(source: &str, mut latin: &str) -> bool {
    // A final before a vowel moves to the following syllable, retaining
    // the first consonant of a cluster. ㅇ stays ng and ㅎ falls silent.
    let closed = [
        "", "k", "k", "k", "n", "n", "n", "t", "l", "k", "m", "l", "l", "l", "p", "l", "m", "p",
        "p", "t", "t", "ng", "t", "t", "k", "t", "p", "t",
    ];
    let linked = [
        "", "g", "kk", "ks", "n", "nj", "n", "d", "r", "lg", "lm", "lb", "ls", "lt", "lp", "r",
        "m", "b", "ps", "s", "ss", "ng", "j", "ch", "k", "t", "p", "",
    ];
    // Keep word boundaries. A final before a space stays with its own word.
    let mut syllables = source.chars().peekable();
    let mut double_l = false;
    let mut count = 0;
    while let Some(c) = syllables.next() {
        if !c.is_alphanumeric() {
            continue;
        }
        if !('가'..='힣').contains(&c) {
            return false;
        }
        count += 1;
        let i = c as usize - '가' as usize;
        let first = if double_l { "l" } else { ONSET[i / 588] };
        let next = syllables
            .peek()
            .filter(|c| ('가'..='힣').contains(*c))
            .map(|&c| ONSET[(c as usize - '가' as usize) / 588]);
        let last = closed[i % 28];
        double_l = matches!((last, next), ("l", Some("r" | "n")) | ("n", Some("r")));
        let final_sound = match (last, next) {
            (_, Some("")) => linked[i % 28],
            _ if double_l => "l",
            ("t", Some("n" | "m")) => "n",
            ("k", Some("n" | "m")) => "ng",
            ("p", Some("n" | "m")) => "m",
            _ => last,
        };
        for piece in [first, VOWEL[(i / 28) % 21], final_sound] {
            let Some(rest) = latin.strip_prefix(piece) else {
                return false;
            };
            latin = rest;
        }
    }
    count >= 2 && latin.is_empty()
}
