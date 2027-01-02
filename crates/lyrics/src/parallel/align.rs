//! One unambiguous reading boundary per timed piece, or none for the whole line.
use std::ops::Range;

use super::japanese::{han, match_kana, morae};
use super::{is_kana, reading};

/// Byte ranges in the unmodified pronunciation. An uncertain line should
/// sweep continuously instead of jumping to an invented word boundary.
pub fn pronunciation(parts: &[&str], latin: &str) -> Option<Vec<Range<usize>>> {
    if !(2..=96).contains(&parts.len())
        || latin.len() > 1024
        || parts.iter().map(|p| p.len()).sum::<usize>() > 2048
    {
        return None;
    }
    let mut original = parts.iter().flat_map(|p| p.chars());
    let hangul = original.clone().any(|c| ('가'..='힣').contains(&c));
    if !hangul && !original.any(is_kana) {
        return pinyin(parts, latin);
    }

    // An expanded macron counts as two vowels but cannot straddle a cut.
    let mut spelling = String::new();
    let mut ends = vec![0];
    for (n, c) in latin.char_indices() {
        let end = n + c.len_utf8();
        let c = c.to_lowercase().next()?;
        let sound = match c {
            'ō' => "ou",
            'ū' => "uu",
            'ē' => "ee",
            'ā' => "aa",
            'ī' => "ii",
            c if c.is_ascii_alphabetic() => {
                spelling.push(c);
                ends.push(end);
                continue;
            }
            c if c.is_alphanumeric() => return None,
            _ => {
                if !spelling.ends_with(' ') {
                    spelling.push(' ');
                }
                continue;
            }
        };
        spelling.push_str(sound);
        ends.extend([0, end]);
    }
    let counts = if hangul {
        korean(parts, &spelling)?
    } else {
        japanese(parts, &spelling)?
    };
    let mut at = 0;
    let mut from = 0;
    let mut out = Vec::new();
    for count in counts {
        at += count;
        let end = *ends.get(at)?;
        if end <= from {
            return None;
        }
        out.push(from..end);
        from = end;
    }
    out.last_mut()?.end = latin.len();
    Some(out)
}

fn korean(parts: &[&str], spelling: &str) -> Option<Vec<usize>> {
    let letters = spelling.replace(' ', "");
    let mut rest = letters.as_str();
    let mut counts = Vec::new();
    for part in parts {
        let before = rest.len();
        for c in part.chars().filter(|c| c.is_alphanumeric()) {
            if c.is_ascii_alphabetic() {
                rest = rest.strip_prefix(c.to_ascii_lowercase())?;
            } else {
                for sound in reading::syllable(c)? {
                    rest = rest.strip_prefix(sound)?;
                }
            }
        }
        counts.push(before - rest.len());
    }
    rest.is_empty().then_some(counts)
}

fn japanese(parts: &[&str], spelling: &str) -> Option<Vec<usize>> {
    let sounds = morae(spelling)?;
    if sounds.len() > 160 {
        return None;
    }
    let mut runs = Vec::new();
    for piece in parts {
        let signs: Vec<_> = piece
            .chars()
            .filter(|c| c.is_alphanumeric())
            .map(|c| {
                if ('ァ'..='ヴ').contains(&c) {
                    char::from_u32(c as u32 - 0x60).unwrap()
                } else {
                    c
                }
            })
            .collect();
        if signs.is_empty() {
            return None;
        }
        runs.push(signs);
    }
    let mut answer = None;
    walk(&runs, &sounds, &mut Vec::new(), &mut answer, &mut 4096)?;
    let mut offset = 0;
    let mut counts = Vec::new();
    for cut in answer? {
        counts.push(sounds[offset..cut].iter().map(|m| m.len()).sum());
        offset = cut;
    }
    Some(counts)
}

// A run of kanji can stand for several morae. Look for a second plausible
// set of cuts, giving up early on a line with too many possible paths.
fn walk(
    runs: &[Vec<char>],
    sounds: &[&str],
    cuts: &mut Vec<usize>,
    answer: &mut Option<Vec<usize>>,
    budget: &mut usize,
) -> Option<()> {
    *budget = budget.checked_sub(1)?;
    let Some((source, rest)) = runs.split_first() else {
        if cuts.last() == Some(&sounds.len()) {
            if answer.as_ref().is_some_and(|got| got != cuts) {
                return None;
            }
            *answer = Some(cuts.clone());
        }
        return Some(());
    };
    let mut here = vec![*cuts.last().unwrap_or(&0)];
    let mut sign = source.as_slice();
    while !sign.is_empty() {
        let ideogram = han(sign[0]);
        let n = sign.iter().take_while(|c| han(**c) == ideogram).count();
        let mut next = Vec::new();
        for at in here {
            *budget = budget.checked_sub(1)?;
            if ideogram {
                next.extend(at + n..=(at + 4 * n).min(sounds.len()));
            } else if let Some((left, _)) = match_kana(&sign[..n], &sounds[at..], budget) {
                next.push(sounds.len() - left.len());
            }
        }
        if *budget == 0 {
            return None;
        }
        next.sort_unstable();
        next.dedup();
        here = next;
        sign = &sign[n..];
    }
    for at in here {
        cuts.push(at);
        walk(rest, sounds, cuts, answer, budget)?;
        cuts.pop();
    }
    Some(())
}

fn pinyin(parts: &[&str], latin: &str) -> Option<Vec<Range<usize>>> {
    const TONES: &str = "āáǎàēéěèīíǐìōóǒòūúǔùǖǘǚǜ";
    if !latin
        .chars()
        .any(|c| c.to_lowercase().any(|c| TONES.contains(c)))
    {
        return None;
    }
    let mut cuts = Vec::new();
    for word in latin
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
    {
        let start = word.as_ptr() as usize - latin.as_ptr() as usize;
        let mut tone = false;
        let mut consonant = None;
        for (i, c) in word.char_indices() {
            let c = c.to_lowercase().next()?;
            if TONES.contains(c) {
                if tone {
                    cuts.push(start + consonant?)
                }
                tone = true;
                consonant = None;
            } else if c.is_ascii_alphabetic() && !"aeiou".contains(c) {
                if c != 'h' || !word[..i].ends_with(['z', 'c', 's', 'Z', 'C', 'S']) {
                    consonant = Some(i)
                }
            } else if !"aeiouü".contains(c) {
                return None;
            }
        }
        cuts.push(start + word.len());
    }
    let mut from = 0;
    let mut at = 0;
    let mut out = Vec::new();
    for p in parts {
        let mut count = 0;
        for c in p.chars().filter(|c| c.is_alphanumeric()) {
            if !han(c) {
                return None;
            }
            count += 1;
        }
        if count == 0 {
            return None;
        }
        at += count;
        let end = *cuts.get(at - 1)?;
        out.push(from..end);
        from = end;
    }
    out.last_mut()?.end = latin.len();
    (at == cuts.len()).then_some(out)
}
