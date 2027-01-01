//! Compare the kana we can read and the space left for each run of kanji.
//! Unsupported spellings stay in the song. No dictionary or backtracking.

use std::collections::HashMap;

use super::is_latin;

pub(super) fn han(c: char) -> bool {
    ('\u{3400}'..='\u{9fff}').contains(&c)
}

/// Common kana in Unicode order, indexed from あ.
fn kana(c: char) -> Option<&'static str> {
    const SPELLINGS: &[&str] = &[
        "a", "", "i", "", "u", "", "e", "", "o", "ka", "ga", "ki", "gi", "ku", "gu", "ke", "ge",
        "ko", "go", "sa", "za", "shi", "ji", "su", "zu", "se", "ze", "so", "zo", "ta", "da", "chi",
        "ji", "*", "tsu", "zu", "te", "de", "to", "do", "na", "ni", "nu", "ne", "no", "ha", "ba",
        "pa", "hi", "bi", "pi", "fu", "bu", "pu", "he", "be", "pe", "ho", "bo", "po", "ma", "mi",
        "mu", "me", "mo", "", "ya", "", "yu", "", "yo", "ra", "ri", "ru", "re", "ro", "", "wa", "",
        "", "wo", "n",
    ];
    if c == 'ゔ' {
        return Some("vu");
    }
    let i = (c as usize).checked_sub('あ' as usize)?;
    SPELLINGS.get(i).copied().filter(|s| !s.is_empty())
}

fn contracted(base: &str, small: char) -> Option<String> {
    let vowel = match small {
        'ぁ' | 'ゃ' => 'a',
        'ぃ' => 'i',
        'ぅ' | 'ゅ' => 'u',
        'ぇ' => 'e',
        'ぉ' | 'ょ' => 'o',
        _ => return None,
    };
    let stem = match base {
        "u" => "w",
        "shi" => "sh",
        "chi" => "ch",
        "ji" => "j",
        _ => &base[..base.len() - 1],
    };
    let glide = matches!(small, 'ゃ' | 'ゅ' | 'ょ') && !matches!(stem, "sh" | "ch" | "j");
    Some(format!("{stem}{}{vowel}", if glide { "y" } else { "" }))
}

pub(super) fn morae(text: &str) -> Option<Vec<&str>> {
    const ONSETS: &[&str] = &[
        "", "k", "g", "s", "z", "sh", "j", "t", "d", "ch", "ts", "n", "h", "f", "b", "p", "m", "y",
        "r", "w", "v", "ky", "gy", "ny", "hy", "by", "py", "my", "ry",
    ];
    let mut parts = Vec::new();
    for word in text.split(|c: char| !c.is_alphabetic()) {
        if !word.is_ascii() {
            return None;
        }
        let mut rest = word;
        while !rest.is_empty() {
            if let Some(tail) = rest.strip_prefix('h')
                && parts.last().is_some_and(|p: &&str| p.ends_with('o'))
                && !tail.starts_with(['a', 'e', 'i', 'o', 'u'])
            {
                parts.push("u");
                rest = tail;
                continue;
            }
            let Some(end) = rest.find(['a', 'e', 'i', 'o', 'u']) else {
                if rest != "n" {
                    return None;
                }
                parts.push("n");
                break;
            };
            let (mut part, tail) = rest.split_at(end + 1);
            if end > 1
                && ((part.starts_with('n') && !part.starts_with("ny"))
                    || part.starts_with('m') && part[1..].starts_with(['b', 'm', 'p']))
            {
                parts.push("n");
                part = &part[1..];
            } else if end > 1
                && (part.as_bytes()[0] == part.as_bytes()[1] || part.starts_with("tch"))
            {
                parts.push("*"); // small tsu
                part = &part[1..];
            }
            if !ONSETS.contains(&&part[..part.len() - 1]) {
                return None;
            }
            parts.push(part);
            rest = tail;
        }
    }
    Some(parts)
}

#[derive(Default)]
pub(super) struct Readings(HashMap<Vec<char>, String>);

impl Readings {
    pub(super) fn agrees(&mut self, original: &str, lower: &str) -> bool {
        let original = original.to_lowercase();
        let lower = lower
            .replace('ō', "ou")
            .replace('ū', "uu")
            .replace('ā', "aa")
            .replace('ē', "ee")
            .replace('ī', "ii");
        let (mut text, mut reading) = (original.as_str(), lower.as_str());
        // Latin words and numbers divide the line into independently matched
        // spans. Never let a kanji stand in for a missing literal or vice versa.
        let mut line = Self::default();
        let mut matched = 0;
        for token in original
            .split(|c: char| !is_latin(c) || !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
        {
            let Some((before, after)) = text.split_once(token) else {
                return false;
            };
            let Some((left, right)) = reading.split_once(token) else {
                return false;
            };
            if !line.span(before, left, &mut matched) {
                return false;
            }
            (text, reading) = (after, right);
        }
        // A failed attempt must not teach subsequent lines a wrong reading.
        if !line.span(text, reading, &mut matched)
            || matched < 2
            || line
                .0
                .iter()
                .any(|(sign, sound)| self.0.get(sign).is_some_and(|old| old != sound))
        {
            return false;
        }
        self.0.extend(line.0);
        true
    }

    fn span(&mut self, text: &str, latin: &str, matched: &mut usize) -> bool {
        if latin.chars().any(char::is_numeric) {
            return false;
        }
        let source: Vec<_> = text
            .chars()
            .filter(|c| c.is_alphabetic())
            .map(|c| {
                if ('ァ'..='ヴ').contains(&c) {
                    char::from_u32(c as u32 - 0x60).unwrap_or(c)
                } else {
                    c
                }
            })
            .collect();
        let Some(parts) = morae(latin) else {
            return false;
        };
        let mut rest = parts.as_slice();
        let mut text = source.as_slice();
        // Bound comparisons even on a long run of the same vowel.
        let mut budget = source.len() * 8;
        while !text.is_empty() {
            let signs = text.iter().take_while(|&&c| han(c) || c == '々').count();
            let (kanji, after) = text.split_at(signs);
            if kanji.first() == Some(&'々') {
                return false;
            }
            let n = after.iter().take_while(|&&c| !han(c)).count();
            let (run, next) = after.split_at(n);
            // Match the whole run. In 中から the first "ka" completes
            // the reading of 中, and the second one begins から.
            if next.is_empty() && run.is_empty() {
                return self.agrees_on(kanji, rest);
            }
            let mut room = signs..=(signs * 4).min(rest.len());
            let Some((at, left, count)) = room.find_map(|at| {
                let (left, count) = match_kana(run, &rest[at..], &mut budget)?;
                (left.is_empty() == next.is_empty()).then_some((at, left, count))
            }) else {
                return false;
            };
            if !self.agrees_on(kanji, &rest[..at]) {
                return false;
            }
            // A single sound between two guessed readings can slide
            // to fit an unrelated word. Count it only at a fixed edge.
            if count >= 2 || kanji.is_empty() || next.is_empty() {
                *matched += count;
            }
            text = next;
            rest = left;
        }
        rest.is_empty()
    }

    fn agrees_on(&mut self, kanji: &[char], sound: &[&str]) -> bool {
        if kanji.is_empty() {
            return sound.is_empty();
        }
        let spelling = sound.concat();
        (kanji.len()..=kanji.len() * 4).contains(&sound.len())
            && match self.0.get(kanji) {
                Some(first) => *first == spelling,
                None => {
                    self.0.insert(kanji.to_vec(), spelling);
                    true
                }
            }
    }
}

pub(super) fn match_kana<'a>(
    mut text: &[char],
    mut rest: &'a [&'a str],
    budget: &mut usize,
) -> Option<(&'a [&'a str], usize)> {
    let mut count = 0;
    let mut previous = "";
    while let Some((&c, after)) = text.split_first() {
        *budget = budget.checked_sub(1)?;
        text = after;
        if c == 'ー' || (previous.ends_with('o') && matches!(c, 'う' | 'お')) {
            if previous.is_empty() {
                return None;
            }
            if rest.first().is_some_and(|s| {
                s.len() == 1 && (previous.ends_with(*s) || previous.ends_with('o') && *s == "u")
            }) {
                rest = &rest[1..];
            }
            continue;
        }
        let base = kana(c)?;
        let combined = text.first().and_then(|&small| contracted(base, small));
        if combined.is_some() {
            text = &text[1..];
        }
        let (&part, tail) = rest.split_first()?;
        if combined.as_deref().unwrap_or(base) != part
            && !matches!((c, part), ('は', "wa") | ('へ', "e") | ('を', "o"))
        {
            return None;
        }
        count += 1;
        previous = part;
        rest = tail;
    }
    Some((rest, count))
}
