//! Fast offline search across the headphone catalogue.
//!
//! Matches the board's search contract: ignores spaces, hyphens, punctuation and case,
//! preserves `+`, prefers exact numbers, forgives one Damerau-Levenshtein slip in brand or
//! model when no clean match exists, and returns at most five models.

use super::catalogue::{HeadphoneCatalogue, ModelHit, ModelRec};

/// Maximum number of models returned for any search query.
pub const MAX_RESULTS: usize = 5;

/// Featured models shown before the user types a query.
const FEATURED: [&str; MAX_RESULTS] = [
    "beyerdynamicdt900prox",
    "sennheiserhd600",
    "sonywh1000xm4",
    "appleairpodspro2",
    "audiotechnicaathm50x",
];

/// Lowercase ASCII-folds `s`, stripping spaces, hyphens and punctuation while keeping `+`.
pub(super) fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    fold_into(s, &mut out);
    out
}

/// Appends the folded form of `s` into `out`.
pub(super) fn fold_into(s: &str, out: &mut String) {
    for ch in s.chars() {
        match ch {
            'a'..='z' | '0'..='9' | '+' => out.push(ch),
            'A'..='Z' => out.push(ch.to_ascii_lowercase()),
            'ä' | 'Ä' => out.push_str("ae"),
            'ö' | 'Ö' => out.push_str("oe"),
            'ü' | 'Ü' => out.push_str("ue"),
            'ß' => out.push_str("ss"),
            'ø' | 'Ø' | 'ó' | 'ò' | 'ô' | 'õ' | 'Ó' | 'Ò' | 'Ô' | 'Õ' => out.push('o'),
            'á' | 'à' | 'â' | 'ã' | 'å' | 'Á' | 'À' | 'Â' | 'Ã' | 'Å' => out.push('a'),
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => out.push('e'),
            'í' | 'ì' | 'î' | 'ï' | 'Í' | 'Ì' | 'Î' | 'Ï' => out.push('i'),
            'ú' | 'ù' | 'û' | 'Ú' | 'Ù' | 'Û' => out.push('u'),
            'ñ' | 'Ñ' => out.push('n'),
            'ç' | 'Ç' => out.push('c'),
            'ý' | 'ÿ' | 'Ý' => out.push('y'),
            _ => {}
        }
    }
}

#[derive(Clone, Copy)]
struct Ranked {
    tier: u8,
    exact_num_miss: u8,
    len: u16,
    idx: usize,
}

impl Default for Ranked {
    fn default() -> Self {
        Self {
            tier: u8::MAX,
            exact_num_miss: u8::MAX,
            len: u16::MAX,
            idx: usize::MAX,
        }
    }
}

impl Ranked {
    fn key(self) -> (u8, u8, u16, usize) {
        (self.exact_num_miss, self.tier, self.len, self.idx)
    }
}

#[derive(Default)]
struct TopFive {
    items: [Ranked; MAX_RESULTS],
    len: usize,
    more: bool,
}

impl TopFive {
    fn push(&mut self, cand: Ranked) {
        self.more |= self.len == MAX_RESULTS;
        let k = cand.key();
        if self.len == MAX_RESULTS && k >= self.items[MAX_RESULTS - 1].key() {
            return;
        }
        let pos = (0..self.len)
            .find(|&i| k < self.items[i].key())
            .unwrap_or(self.len);
        let new_len = (self.len + 1).min(MAX_RESULTS);
        for i in (pos + 1..new_len).rev() {
            self.items[i] = self.items[i - 1];
        }
        self.items[pos] = cand;
        self.len = new_len;
    }

    fn indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.items[..self.len].iter().map(|r| r.idx)
    }
}

/// Extracts contiguous ASCII digit runs from `s` (e.g. `"HD 600 (2020)"` -> `["600", "2020"]`).
fn digit_runs(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            out.push(&s[start..i]);
        } else {
            i += 1;
        }
    }
    out
}

/// True if `digits` appears as a whole digit run (not part of a longer number) in `text`.
fn has_whole_number(text: &str, digits: &str) -> bool {
    let bytes = text.as_bytes();
    let needle = digits.as_bytes();
    if needle.is_empty() || needle.len() > bytes.len() {
        return false;
    }
    let mut start = 0;
    while let Some(rel) = text[start..].find(digits) {
        let pos = start + rel;
        let end = pos + needle.len();
        let before_digit = pos > 0 && bytes[pos - 1].is_ascii_digit();
        let after_digit = end < bytes.len() && bytes[end].is_ascii_digit();
        if !before_digit && !after_digit {
            return true;
        }
        start = pos + 1;
    }
    false
}

/// True when `query` is within one Damerau-Levenshtein edit (substitution, insertion,
/// deletion or adjacent transposition) of a prefix of `candidate`.
fn typo_prefix(candidate: &[u8], query: &[u8]) -> bool {
    if query.len() < 4 || candidate.len() + 1 < query.len() {
        return false;
    }
    let mut i = 0;
    while i < query.len() && i < candidate.len() && candidate[i] == query[i] {
        i += 1;
    }
    if i == query.len() {
        return true;
    }
    let rest = &query[i + 1..];
    // Substitution
    (i < candidate.len() && candidate[i + 1..].starts_with(rest))
        // Extra char in query
        || candidate[i..].starts_with(rest)
        // Missing char in query
        || (i < candidate.len() && candidate[i + 1..].starts_with(&query[i..]))
        // Adjacent transposition
        || (i + 1 < query.len()
            && i + 1 < candidate.len()
            && query[i] == candidate[i + 1]
            && query[i + 1] == candidate[i]
            && candidate[i + 2..].starts_with(&query[i + 2..]))
}

/// True when `query` is within one Damerau-Levenshtein edit of `candidate` (full string).
fn typo_exact(candidate: &[u8], query: &[u8]) -> bool {
    if query.len() < 4 || candidate.len().abs_diff(query.len()) > 1 {
        return false;
    }
    let mut i = 0;
    while i < query.len() && i < candidate.len() && candidate[i] == query[i] {
        i += 1;
    }
    if i == query.len() {
        return candidate.len() <= query.len() + 1;
    }
    let rest = &query[i + 1..];
    (i < candidate.len() && &candidate[i + 1..] == rest)
        || &candidate[i..] == rest
        || (i < candidate.len() && candidate[i + 1..] == query[i..])
        || (i + 1 < query.len()
            && i + 1 < candidate.len()
            && query[i] == candidate[i + 1]
            && query[i + 1] == candidate[i]
            && candidate[i + 2..] == query[i + 2..])
}

fn exact_number_miss(cat: &HeadphoneCatalogue, rec: &ModelRec, digits: &[&str]) -> u8 {
    if digits.is_empty() {
        return 0;
    }
    let vendor = cat.vendor_name(rec);
    let model = cat.model_name(rec);
    u8::from(
        !digits
            .iter()
            .all(|d| has_whole_number(model, d) || has_whole_number(vendor, d)),
    )
}

/// Searches `cat` for `query`, returning at most [`MAX_RESULTS`] (5) models.
pub(super) fn search(cat: &HeadphoneCatalogue, query: &str) -> (Vec<ModelHit>, bool) {
    let q = fold(query);
    if q.is_empty() {
        if !query.trim().is_empty() {
            return (Vec::new(), false);
        }
        let mut out = Vec::with_capacity(MAX_RESULTS);
        for wanted in FEATURED {
            if let Some(idx) = cat.models.iter().position(|r| cat.folded_full(r) == wanted) {
                out.push(cat.model_hit(idx));
            }
        }
        return (out, false);
    }

    let q_bytes = q.as_bytes();
    let digits = digit_runs(query);
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(fold)
        .filter(|t| !t.is_empty())
        .collect();
    let multi_token = tokens.len() >= 2;

    let mut clean = TopFive::default();
    let mut fuzzy = TopFive::default();

    for (idx, rec) in cat.models.iter().enumerate() {
        if rec.alias {
            continue;
        }
        let full = cat.folded_full(rec);
        let model = cat.folded_model(rec);

        let tier = if full == q {
            Some(0)
        } else if model == q {
            Some(1)
        } else if full.starts_with(&q) {
            Some(2)
        } else if model.starts_with(&q) {
            Some(3)
        } else if full.contains(&q) {
            Some(4)
        } else if multi_token && tokens.iter().all(|t| full.contains(t.as_str())) {
            Some(5)
        } else {
            None
        };

        if let Some(tier) = tier {
            clean.push(Ranked {
                tier,
                exact_num_miss: exact_number_miss(cat, rec, &digits),
                len: rec.folded_len,
                idx,
            });
            continue;
        }

        // Only evaluate typo fallback while no clean match has been found.
        if clean.len > 0 {
            continue;
        }
        // Any digits typed by the user must still be present (a slip never swaps 600 -> 650).
        if !digits.iter().all(|d| full.contains(d)) {
            continue;
        }
        let full_b = full.as_bytes();
        let model_b = model.as_bytes();
        let matched = typo_prefix(full_b, q_bytes)
            || typo_prefix(model_b, q_bytes)
            || (multi_token && multi_token_one_slip(cat, rec, full, &tokens));
        if matched {
            fuzzy.push(Ranked {
                tier: 6,
                exact_num_miss: exact_number_miss(cat, rec, &digits),
                len: rec.folded_len,
                idx,
            });
        }
    }

    let chosen = if clean.len > 0 { clean } else { fuzzy };
    (
        chosen.indices().map(|i| cat.model_hit(i)).collect(),
        chosen.more,
    )
}

/// True when at most one token fails to match `full` cleanly and that single token matches a
/// word of `vendor` or `model` within one edit (e.g. `"Sennhieser 600"`).
fn multi_token_one_slip(
    cat: &HeadphoneCatalogue,
    rec: &ModelRec,
    full: &str,
    tokens: &[String],
) -> bool {
    let mut missed: Option<&str> = None;
    for t in tokens {
        if !full.contains(t.as_str()) {
            if missed.is_some() {
                return false;
            }
            missed = Some(t.as_str());
        }
    }
    let Some(slip) = missed else { return true };
    if slip.len() < 4 {
        return false;
    }
    let slip_b = slip.as_bytes();
    let vendor_folded = &full[..usize::from(rec.folded_brand_len)];
    if typo_exact(vendor_folded.as_bytes(), slip_b) {
        return true;
    }
    cat.vendor_name(rec)
        .split(|c: char| !c.is_alphanumeric() && c != '+')
        .chain(
            cat.model_name(rec)
                .split(|c: char| !c.is_alphanumeric() && c != '+'),
        )
        .any(|word| {
            let fw = fold(word);
            typo_exact(fw.as_bytes(), slip_b)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn required_search_examples_return_expected_top_hits() {
        let cat = HeadphoneCatalogue::open_blocking().expect("embedded catalogue");

        let cases: &[(&str, &str)] = &[
            ("DT900", "Beyerdynamic DT 900 Pro X"),
            ("dt 900 pro x", "Beyerdynamic DT 900 Pro X"),
            ("Sennhieser HD600", "Sennheiser HD 600"),
            ("wh1000xm4", "Sony WH-1000XM4"),
            ("airpods pro 2", "Apple AirPods Pro 2"),
            ("hd6xx", "Sennheiser HD 6XX"),
            // Preserves '+'
            ("capsule 3 pro+", "SoundPEATS Capsule3 Pro+"),
            ("capsule 3 pro", "SoundPEATS Capsule 3 Pro"),
            // Multi-word with omitted middle word & brand slip
            ("Sennhieser 600", "Sennheiser HD 600"),
            // Model-side slip
            ("Airpds Pro 2", "Apple AirPods Pro 2"),
        ];

        for &(query, expected_first) in cases {
            let hits = cat.search(query);
            assert!(
                !hits.is_empty() && hits.len() <= MAX_RESULTS,
                "query {query:?} returned {} hits",
                hits.len()
            );
            assert_eq!(
                hits[0].display_name,
                expected_first,
                "query {query:?}: got {:?}",
                hits.iter().map(|h| &h.display_name).collect::<Vec<_>>()
            );
        }

        // Multi-word query matching both WF-1000XM4 and WH-1000XM4 puts both in the top 2.
        let xm4: Vec<String> = cat
            .search("sony xm4")
            .into_iter()
            .take(2)
            .map(|h| h.display_name)
            .collect();
        assert!(
            xm4.contains(&"Sony WH-1000XM4".to_owned())
                && xm4.contains(&"Sony WF-1000XM4".to_owned()),
            "query \"sony xm4\" top 2: {xm4:?}"
        );

        // Empty query returns the 5 featured picks.
        let (featured, more) = cat.search_with_limit("");
        assert!(!more);
        assert!(cat.search_with_limit("Sony").1);
        assert!(!cat.search_with_limit("DT900").1);
        assert_eq!(featured.len(), MAX_RESULTS);
        assert_eq!(featured[0].display_name, "Beyerdynamic DT 900 Pro X");

        // Unknown model returns empty without false fuzzy matches.
        assert!(cat.search("Juniper 42XZ").is_empty());
    }

    #[test]
    fn exact_number_wins_over_longer_number_prefix() {
        let cat = HeadphoneCatalogue::open_blocking().expect("embedded catalogue");
        // "HD 600" has exact number 600 and must beat any 6000-series model.
        let hits = cat.search("HD 600");
        assert_eq!(hits[0].display_name, "Sennheiser HD 600");
        // Bare number "600" must prefer exact number 600 over a model starting with 6000.
        let bare = cat.search("600");
        assert!(!bare.is_empty());
        assert!(
            has_whole_number(&bare[0].model, "600") || has_whole_number(&bare[0].vendor, "600"),
            "expected whole number 600 at top, got {:?}",
            bare.iter().map(|h| &h.display_name).collect::<Vec<_>>()
        );
        // "HD 650" with a brand typo must keep the exact number 650, never match HD 600.
        let typo_hits = cat.search("Sennhieser HD650");
        assert!(!typo_hits.is_empty());
        assert_eq!(typo_hits[0].display_name, "Sennheiser HD 650");
    }
}
