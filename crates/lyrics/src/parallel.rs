//! Some files contain two editions on one clock. Decide this in file order,
//! before sorting can put the second edition's blanks between sung lines.
//! The sheet establishes a pattern, then each spelling has to fit its line.

use std::sync::Arc;
use std::time::Duration;

use crate::enrich::{has_non_latin, is_kana, is_latin};
use crate::lrc::{Line, MAX_LINES};

mod align;
pub use align::pronunciation;
mod japanese;
pub(crate) mod reading;

#[cfg(test)]
mod tests;

/// Pronunciations aligned with the sung lines, gaps included. The reading belongs
/// to this sheet, even when the same phrase has different readings elsewhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Companion {
    pub rows: Arc<[Option<String>]>,
}

impl Companion {
    /// A word provider can keep the same sung text with different gaps.
    /// Match the entire sequence, never a few coincident starts or a chorus.
    pub fn for_lines(&self, source: &[Line], target: &[Line]) -> Option<Self> {
        if source.len() != self.rows.len() {
            return None;
        }
        let mut sung = source
            .iter()
            .zip(self.rows.iter())
            .filter(|(l, _)| !l.text.trim().is_empty());
        let mut rows = Vec::with_capacity(target.len());
        for line in target {
            if line.text.trim().is_empty() {
                rows.push(None);
                continue;
            }
            let (original, other) = sung.next()?;
            if !original
                .text
                .split_whitespace()
                .eq(line.text.split_whitespace())
            {
                return None;
            }
            rows.push(other.clone());
        }
        sung.next().is_none().then(|| Self { rows: rows.into() })
    }
}

const MIN_PAIRS: usize = 4;
type Row<'a> = (Duration, &'a str);
type Pair = (usize, Option<usize>);

#[derive(Clone, Copy, PartialEq)]
enum Script {
    Gap,
    Symbols,
    Latin,
    Other,
}

fn script(text: &str) -> Script {
    if text.trim().is_empty() {
        return Script::Gap;
    }
    if has_non_latin(text) {
        Script::Other
    } else if text.chars().any(char::is_alphabetic) {
        Script::Latin
    } else {
        Script::Symbols
    }
}

/// Only pair lines that share a source timestamp.
pub fn separate(lines: &mut Vec<Line>) -> Option<Companion> {
    separate_by(lines, |line| (line.start, &line.text), |_, _| false)
}

/// Only LRC carries the written precision needed to check rounding.
pub(crate) fn separate_by<T>(
    lines: &mut Vec<T>,
    read: impl Fn(&T) -> (Duration, &str),
    rounded: impl Fn(&T, &T) -> bool,
) -> Option<Companion> {
    if !(MIN_PAIRS * 2..=MAX_LINES).contains(&lines.len()) {
        return None;
    }
    let rows: Vec<_> = lines.iter().map(read).collect();
    let same = |i: usize, j: usize| rows[i].0 == rows[j].0 || rounded(&lines[i], &lines[j]);
    let reset = (1..rows.len()).find(|&i| rows[i - 1].0 > rows[i].0 && !same(i - 1, i));
    // Only two increasing passes can establish duplicate blanks and interludes.
    if let Some(at) = reset {
        let (a, b) = rows.split_at(at);
        if ![a, b]
            .iter()
            .all(|pass| pass.windows(2).all(|p| p[0].0 < p[1].0))
        {
            return None;
        }
    }
    let mut order: Vec<_> = (0..rows.len()).collect();
    order.sort_by_key(|&i| rows[i].0);
    let mut pairs = Vec::new();
    let mut complete = true;
    for group in order.chunk_by(|&a, &b| same(a, b)) {
        if let &[a, b] = group {
            let (i, j) = (a.min(b), a.max(b));
            if reset.is_none_or(|at| i < at && at <= j) {
                let (left, right) = (script(rows[i].1), script(rows[j].1));
                if (left, right) == (Script::Other, Script::Latin) {
                    pairs.push((i, Some(j)));
                    continue;
                }
                if reset.is_none() && (left, right) == (Script::Latin, Script::Other) {
                    pairs.push((j, Some(i)));
                    continue;
                }
                if reset.is_some()
                    && rows[i].0 == rows[j].0
                    && (right == Script::Gap
                        || (left == Script::Latin && rows[i].1.eq_ignore_ascii_case(rows[j].1)))
                {
                    complete &= left == right;
                    pairs.push((i, None));
                    continue;
                }
            }
        }
        // Keep these as independent lines. A missing stamp on a repeated
        // clock still prevents reuse of the whole edition for display.
        complete &= reset.is_none() || group.len() == 2;
        pairs.extend(group.iter().map(|&i| (i, None)));
    }
    let companion = companion(&rows, &mut pairs)?;
    // Keep the original objects in the same order as their companion.
    let mut originals: Vec<_> = lines.drain(..).map(Some).collect();
    lines.extend(pairs.into_iter().filter_map(|(i, _)| originals[i].take()));
    complete.then_some(companion)
}

fn companion(rows: &[Row], pairs: &mut Vec<Pair>) -> Option<Companion> {
    let samples = pairs
        .iter()
        .filter_map(|&(i, j)| Some((rows[i].1, rows[j?].1)));
    let mut matched = reading::select(samples, Default::default())?.into_iter();
    let mut replies = Vec::new();
    for (_, other) in pairs.iter_mut() {
        let Some(j) = *other else { continue };
        if !matched.next()? {
            replies.push((j, None));
            *other = None;
        }
    }
    pairs.extend(replies);
    pairs.sort_by_key(|&(i, _)| (rows[i].0, i));
    let rows = pairs
        .iter()
        .map(|&(_, j)| j.map(|j| rows[j].1.to_string()))
        .collect();
    Some(Companion { rows })
}
