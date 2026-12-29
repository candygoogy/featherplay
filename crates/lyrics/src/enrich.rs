//! Translation and romanization for the lyrics view.
//!
//! Both use Google Translate's unauthenticated `translate_a` endpoints, with no account
//! data. The app asks them only after the user turns Translation or Romanization on; this
//! module keeps no disk cache and knows nothing about the view.
//!
//! - Translation posts to `translate_a/t`, which takes one `q` field per line and answers
//!   one entry per field, in order. Lines therefore never share a text and need no marker;
//!   an answer with a different entry count is an error.
//! - Romanization only comes from `translate_a/single` (`dt=rm`), which romanizes one text
//!   as a whole and turns line breaks into spaces. Each line in a batch has a matching
//!   pair of numbered tags. Only uncertain rows are sent again in smaller batches.
//!
//! Repeated lines are sent once, and the lines go out in chunks of at most `MAX_TEXT`
//! characters and `MAX_LINES` lines, one request after another.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::ops::Range;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::http::BodyError;

const BASE: &str = "https://translate.googleapis.com/translate_a";
const USER_AGENT: &str = concat!("featherplay/", env!("CARGO_PKG_VERSION"));
const TIMEOUT: Duration = Duration::from_secs(15);

/// Google's translation and reading endpoints share one pause across songs.
/// A simultaneous refusal can extend it, never shorten it.
static RESUME: Mutex<Option<Instant>> = Mutex::new(None);

/// Whether Google has asked us to pause new lyric requests.
pub fn rate_limited() -> bool {
    RESUME
        .lock()
        .unwrap()
        .is_some_and(|until| until > Instant::now())
}

fn postpone(now: Instant, retry_after: Option<&str>) {
    let seconds = retry_after
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(300)
        .clamp(300, 3600);
    let mut resume = RESUME.lock().unwrap();
    *resume = (*resume).max(Some(now + Duration::from_secs(seconds)));
}

/// Characters of lyric text per request. Google's own translator page takes 5,000 at a
/// time; staying under that keeps us inside what the service is built to answer, while a
/// typical song (1,000 to 3,000 characters) still fits in one or two requests. The text
/// goes in a POST body, so no URL length applies.
const MAX_TEXT: usize = 4_500;
/// Lines per request, so a chunk of very short lines stays a modest form and answer.
const MAX_LINES: usize = 100;
/// An answer is a few times its request at most (translation plus JSON quoting); 1 MiB is
/// far above that and still small enough to hold in memory without a second thought.
const MAX_RESPONSE: usize = 1024 * 1024;

const LINE_MARK: char = '¶';
/// Two tags of at most two digits (0 to 99) and a newline.
const LINE_OVERHEAD: usize = 9;
/// Total for one song lookup, including recovery requests.
const MAX_ROMANIZATION_REQUESTS: usize = 8;

/// One pass over a group of lines. An empty entry means the service returned no useful text
/// for that line (including a translation identical to the original).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Batch {
    pub lines: Vec<Option<String>>,
    pub detected_language: Option<String>,
    /// Input positions with no dependable answer, in order. Other empty
    /// entries are intentional blanks and may be cached.
    pub unresolved: Vec<usize>,
}

/// A translation request failed or returned a shape this client cannot safely line up with
/// the original lyrics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(String);

impl Error {
    fn response(message: impl Into<String>) -> Error {
        Error(message.into())
    }

    /// Reqwest's Display text can include the request URL. Report only the kind, so no
    /// request detail reaches the app's log.
    fn request(error: &reqwest::Error) -> Error {
        let kind = if error.is_timeout() {
            "timed out"
        } else if error.is_connect() {
            "couldn't connect"
        } else if error.is_redirect() {
            "redirect failed"
        } else if error.is_body() || error.is_decode() {
            "response failed"
        } else {
            "request failed"
        };
        Error(format!("Google Translate {kind}"))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

/// The Google Translate client. Cheap to clone.
#[derive(Clone, Debug)]
pub struct Client;

impl Client {
    pub fn new() -> Result<Client, Error> {
        Ok(Client)
    }

    /// Translates non-empty `lines` to `target` (`"en"`, for example), in a few batched
    /// requests. The returned vector always has one entry per input line.
    pub async fn translate(&self, lines: &[String], target: &str) -> Result<Batch, Error> {
        let plan = Plan::new(lines, |text| text.chars().count() <= MAX_TEXT);
        let source_lang = infer_script_language(lines);
        let mut answers = vec![None; plan.unique.len()];
        let mut languages = Vec::new();
        for range in chunks(plan.unique.iter().map(|text| text.chars().count())) {
            let texts = &plan.unique[range.clone()];
            let form: Vec<(&str, &str)> = texts.iter().map(|text| ("q", text.as_str())).collect();
            let params = [("client", "gtx"), ("sl", source_lang), ("tl", target)];
            let body = self.post("t", &params, &form).await?;
            let read = read_translations(&body, texts.len())?;
            for ((slot, text), (translation, language)) in
                answers[range].iter_mut().zip(texts).zip(read)
            {
                // A song may switch languages between two lines. Keep detection for
                // the whole batch independent of what is worth showing under each line.
                *slot = translation_for(
                    text,
                    &translation,
                    language.as_deref().unwrap_or(source_lang),
                    target,
                );
                languages.extend(language);
            }
        }
        Ok(Batch {
            lines: plan.spread(&answers),
            unresolved: Vec::new(),
            detected_language: most_common(languages)
                .or_else(|| (source_lang != "auto").then(|| source_lang.to_owned())),
        })
    }

    /// Romanizes lines that contain a non-Latin writing system. Pins unambiguous scripts
    /// (Japanese kana, Korean Hangul) across the song so kanji-heavy Japanese lines don't
    /// fall back to Chinese pinyin; other scripts stay on automatic detection. `song` is all of
    /// it, when only some `lines` are asked for. The returned vector always has one entry per
    /// input line.
    pub async fn romanize(&self, lines: &[String], song: &[String]) -> Result<Batch, Error> {
        let source_lang = infer_script_language(song);
        let params = [
            ("client", "gtx"),
            ("sl", source_lang),
            ("tl", "en"),
            ("dt", "rm"),
            ("dj", "1"),
        ];
        romanize_with(lines, source_lang, |joined| async move {
            self.post("single", &params, &[("q", &joined)]).await
        })
        .await
    }

    /// The body of a form POST to `{BASE}/{path}`, read up to [`MAX_RESPONSE`] bytes.
    async fn post(
        &self,
        path: &str,
        params: &[(&str, &str)],
        form: &[(&str, &str)],
    ) -> Result<String, Error> {
        if rate_limited() {
            return Err(Error::response("Google Translate rate limit"));
        }
        let response = featherplay_proxy::shared_api_client()
            .post(format!("{BASE}/{path}"))
            .header(reqwest::header::USER_AGENT, USER_AGENT)
            .timeout(TIMEOUT)
            .query(params)
            .form(form)
            .send()
            .await
            .map_err(|e| Error::request(&e))?;
        let status = response.status();
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            postpone(
                Instant::now(),
                response
                    .headers()
                    .get("Retry-After")
                    .and_then(|v| v.to_str().ok()),
            );
        }
        if !status.is_success() {
            return Err(Error::response(format!(
                "Google Translate answered {status}"
            )));
        }
        let body = crate::http::capped_body(response, MAX_RESPONSE)
            .await
            .map_err(|e| match e {
                BodyError::TooLarge => Error::response("Google Translate's answer is too large"),
                BodyError::Read(e) => Error::request(&e),
            })?;
        String::from_utf8(body).map_err(|_| Error::response("Google Translate's answer isn't text"))
    }
}

/// Keep a successful row even if a later request fails. An HTTP error (including
/// a rate limit) stops this pass. Only an unaligned reply merits smaller batches.
async fn romanize_with<F: Future<Output = Result<String, Error>>>(
    lines: &[String],
    source_lang: &str,
    mut request: impl FnMut(String) -> F,
) -> Result<Batch, Error> {
    let plan = Plan::new(lines, |line| {
        has_non_latin(line) && line.chars().count() <= MAX_TEXT
    });
    let mut answers = vec![None; plan.unique.len()];
    let mut detected_language = None;
    let mut resolved = vec![false; plan.unique.len()];
    // A literal mark in a line is safe on its own, without any framing.
    let costs = plan.unique.iter().map(|line| {
        if line.contains(LINE_MARK) {
            MAX_TEXT
        } else {
            line.chars().count() + LINE_OVERHEAD
        }
    });
    let mut pending: VecDeque<Vec<usize>> = chunks(costs)
        .into_iter()
        .take(MAX_ROMANIZATION_REQUESTS)
        .map(Iterator::collect)
        .collect();
    let original_chunks = pending.len();
    for attempt in 0..MAX_ROMANIZATION_REQUESTS {
        let Some(indices) = pending.pop_front() else {
            break;
        };
        let texts: Vec<_> = indices.iter().map(|&i| plan.unique[i].as_str()).collect();
        let joined = join_lines(&texts);
        let body = match request(joined).await {
            Ok(body) => body,
            Err(error) if !resolved.contains(&true) => return Err(error),
            Err(_) => break,
        };
        let (text, language) = read_romanization(&body).unwrap_or_default();
        let count = indices.len();
        let pieces = match text.as_deref() {
            Some(text) => split_lines(text, count),
            // An empty song-sized response alone cannot settle every row.
            // Confirm no transliteration on a smaller request or a singleton.
            None if language.is_some() && (count == 1 || attempt >= original_chunks) => {
                vec![Some(""); count]
            }
            None => vec![None; count],
        };
        if detected_language.is_none() {
            detected_language =
                language.or_else(|| (source_lang != "auto").then(|| source_lang.to_owned()));
        }
        let mut missing = Vec::new();
        for (i, piece) in indices.into_iter().zip(pieces) {
            let Some(piece) = piece else {
                missing.push(i);
                continue;
            };
            resolved[i] = true;
            if piece.chars().any(|c| is_latin(c) && c.is_alphabetic()) {
                answers[i] = useful(&plan.unique[i], piece);
            }
        }
        if count > 1 {
            // Queue behind untouched chunks. If even a smaller request loses
            // every mark, use the remaining budget for unmarked single lines.
            let unmarked = text.is_some_and(|s| !s.contains(LINE_MARK));
            let size = if attempt >= original_chunks && unmarked {
                1
            } else {
                count.div_ceil(2)
            };
            pending.extend(missing.chunks(size).map(<[usize]>::to_vec));
        }
    }
    Ok(Batch {
        lines: plan.spread(&answers),
        detected_language,
        unresolved: plan
            .slots
            .iter()
            .enumerate()
            .filter_map(|(i, slot)| slot.is_some_and(|n| !resolved[n]).then_some(i))
            .collect(),
    })
}

/// The distinct lines to send, and which of them each input line is.
#[derive(Debug, PartialEq, Eq)]
struct Plan {
    unique: Vec<String>,
    slots: Vec<Option<usize>>,
}

impl Plan {
    /// Trimmed, non-blank lines that pass `wanted`, each kept once.
    fn new(lines: &[String], wanted: impl Fn(&str) -> bool) -> Plan {
        let mut unique: Vec<String> = Vec::new();
        let mut seen: HashMap<&str, usize> = HashMap::new();
        let slots = lines
            .iter()
            .map(|line| {
                let text = line.trim();
                if text.is_empty() || !wanted(text) {
                    return None;
                }
                Some(*seen.entry(text).or_insert_with(|| {
                    unique.push(text.to_owned());
                    unique.len() - 1
                }))
            })
            .collect();
        Plan { unique, slots }
    }

    /// One entry per input line: the answer for its distinct line.
    fn spread(&self, answers: &[Option<String>]) -> Vec<Option<String>> {
        self.slots
            .iter()
            .map(|slot| slot.and_then(|i| answers.get(i)?.clone()))
            .collect()
    }
}

/// Splits items with the given costs into consecutive ranges of at most [`MAX_TEXT`] total
/// cost and [`MAX_LINES`] items. An item that alone costs more gets a range of its own.
fn chunks(costs: impl IntoIterator<Item = usize>) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let (mut start, mut total, mut end) = (0, 0, 0);
    for (i, cost) in costs.into_iter().enumerate() {
        if i > start && (total + cost > MAX_TEXT || i - start == MAX_LINES) {
            ranges.push(start..i);
            (start, total) = (i, 0);
        }
        total += cost;
        end = i + 1;
    }
    if start < end {
        ranges.push(start..end);
    }
    ranges
}

/// `translate_a/t`'s answer: a JSON array with one entry per `q`, each entry either the
/// translation or `[translation, detected source language]`. Anything else, including a
/// different entry count, is an error.
fn read_translations(body: &str, expected: usize) -> Result<Vec<(String, Option<String>)>, Error> {
    let unexpected = || Error::response("Google Translate's answer has an unexpected shape");
    let value: Value = serde_json::from_str(body).map_err(|_| unexpected())?;
    let entries = value.as_array().ok_or_else(unexpected)?;
    if entries.len() != expected {
        return Err(Error::response(format!(
            "Google Translate answered {} of {expected} lines",
            entries.len()
        )));
    }
    entries
        .iter()
        .map(|entry| match entry {
            Value::String(text) => Ok((text.clone(), None)),
            Value::Array(parts) => {
                let text = parts
                    .first()
                    .and_then(Value::as_str)
                    .ok_or_else(unexpected)?;
                let language = parts.get(1).and_then(Value::as_str).map(str::to_owned);
                Ok((text.to_owned(), language))
            }
            _ => Err(unexpected()),
        })
        .collect()
}

/// `translate_a/single`'s `dj=1` answer for `dt=rm`: the romanized source text (the
/// `src_translit` fields of its `sentences`, in order) and the detected language (`src`).
fn read_romanization(body: &str) -> Result<(Option<String>, Option<String>), Error> {
    let unexpected = || Error::response("Google Translate's answer has an unexpected shape");
    let value: Value = serde_json::from_str(body).map_err(|_| unexpected())?;
    let object = value.as_object().ok_or_else(unexpected)?;
    let language = object.get("src").and_then(Value::as_str).map(str::to_owned);
    let sentences = match object.get("sentences") {
        None | Some(Value::Null) => return Ok((None, language)),
        Some(Value::Array(sentences)) => sentences,
        Some(_) => return Err(unexpected()),
    };
    let romanized: String = sentences
        .iter()
        .filter_map(|sentence| sentence.get("src_translit").and_then(Value::as_str))
        .collect();
    Ok((
        (!romanized.trim().is_empty()).then_some(romanized),
        language,
    ))
}

/// A number on both sides lets each line stand on its own, even if a
/// neighbouring mark disappears or doubles. Google can change whitespace.
fn join_lines(lines: &[&str]) -> String {
    if let [only] = lines {
        return (*only).to_owned();
    }
    lines
        .iter()
        .enumerate()
        .map(|(i, line)| format!("¶{i}¶{line}¶{i}¶"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Accept only a complete pair of identical tags, exactly once. Never infer
/// a position from the number of pieces or from the neighbouring answers.
fn split_lines(text: &str, count: usize) -> Vec<Option<&str>> {
    if count == 1 {
        return vec![Some(text.trim())];
    }
    let mut pieces = vec![None; count];
    let mut seen = vec![false; count];
    let fields = text.split(LINE_MARK).map(str::trim).collect::<Vec<_>>();
    // Both tags need their outer mark, hence a field on either side.
    for window in fields.windows(5) {
        if window[1] == window[3]
            && let Ok(i) = window[1].parse::<usize>()
            && i < count
        {
            pieces[i] = (!seen[i]).then_some(window[2]);
            seen[i] = true;
        }
    }
    pieces
}

/// The answer, unless it is empty or only repeats the source line. Google writes quotes as
/// TeX does (``like this'', and `this' for 「」): they become the quotes people type.
fn useful(source: &str, answer: &str) -> Option<String> {
    let answer = answer
        .trim()
        .replace("``", "\u{201C}")
        .replace("''", "\u{201D}")
        .replace('`', "'");
    (!answer.is_empty() && !words(source).eq(words(&answer))).then_some(answer)
}

/// Ignore typographic changes around words but keep word boundaries, accents,
/// numbers and punctuation inside a word (including apostrophes).
fn words(text: &str) -> impl Iterator<Item = char> + '_ {
    text.split_whitespace()
        .map(|w| {
            w.trim_matches(
                &[
                    '.', ',', ';', ':', '!', '?', '…', '。', '、', '，', '！', '？', '"', '“', '”',
                    '「', '」',
                ][..],
            )
        })
        .filter(|w| !w.is_empty())
        .flat_map(|w| w.chars().flat_map(char::to_lowercase).chain([' ']))
}

fn translation_for(source: &str, answer: &str, detected: &str, target: &str) -> Option<String> {
    if already_in_target(Some(detected), target) {
        return None;
    }
    useful(source, answer)
}

/// A bare language matches a regional target, but two distinct regions or
/// scripts (such as zh-TW and zh-CN) may still need translation.
pub fn already_in_target(detected: Option<&str>, target: &str) -> bool {
    let Some(detected) = detected else {
        return false;
    };
    let (language, detail) = detected.split_once(['-', '_']).unwrap_or((detected, ""));
    let (want, want_detail) = target.split_once(['-', '_']).unwrap_or((target, ""));
    language.eq_ignore_ascii_case(want)
        && (detail.is_empty() || want_detail.is_empty() || detail.eq_ignore_ascii_case(want_detail))
}

/// The language most lines came back with; on a tie, the one seen first.
fn most_common(languages: Vec<String>) -> Option<String> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for language in languages {
        match counts.iter_mut().find(|(seen, _)| *seen == language) {
            Some((_, n)) => *n += 1,
            None => counts.push((language, 1)),
        }
    }
    let best = counts.iter().map(|(_, n)| *n).max()?;
    counts.into_iter().find(|(_, n)| *n == best).map(|(l, _)| l)
}

/// Infers an unambiguous source language from song-wide script markers so Google Translate
/// doesn't mis-detect kanji-heavy Japanese lines as Chinese (`zh`) and emit pinyin. A script
/// pins the song only when at least a quarter of its lines in other scripts than Latin carry
/// it: one Japanese word in a Chinese song, or one Korean line in a Japanese one, doesn't.
/// Only real kana count: the middle dot (U+30FB) and the long-vowel mark (U+30FC) turn up in
/// Chinese text too.
fn infer_script_language(lines: &[String]) -> &'static str {
    let (mut other, mut kana, mut hangul) = (0usize, 0usize, 0usize);
    for line in lines.iter().filter(|line| has_non_latin(line)) {
        other += 1;
        kana += usize::from(line.chars().any(is_kana));
        hangul += usize::from(line.chars().any(is_hangul));
    }
    let pins = |n: usize| n > 0 && n * 4 >= other;
    if pins(kana) && kana >= hangul {
        "ja"
    } else if pins(hangul) {
        "ko"
    } else {
        "auto"
    }
}

/// Hiragana and Katakana letters (full and halfwidth), without the marks Chinese text shares.
pub(crate) fn is_kana(c: char) -> bool {
    matches!(
        u32::from(c),
        0x3041..=0x3096 | 0x309D..=0x309F | 0x30A1..=0x30FA | 0x30FD..=0x30FF
            | 0xFF66..=0xFF6F | 0xFF71..=0xFF9D
    )
}

/// Hangul Syllables, Jamo, and Compatibility Jamo.
fn is_hangul(c: char) -> bool {
    matches!(u32::from(c), 0xAC00..=0xD7AF | 0x1100..=0x11FF | 0x3130..=0x318F)
}

/// Non-Latin letters a sheet needs before it counts as native script (not a stray
/// letter or a single credit line in a romanized sheet).
const MIN_NATIVE: usize = 4;

/// How much of a sheet is written outside the Latin alphabet: non-Latin letters,
/// all alphabetic letters, lines carrying non-Latin letters, and all non-blank lines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Script {
    pub native: usize,
    pub letters: usize,
    pub native_lines: usize,
    pub sung_lines: usize,
}

impl Script {
    pub fn of<'a>(lines: impl IntoIterator<Item = &'a str>) -> Script {
        let mut s = Script::default();
        for line in lines.into_iter().filter(|l| !l.trim().is_empty()) {
            let mut native = 0;
            for c in line.chars().filter(|c| c.is_alphabetic()) {
                s.letters += 1;
                if !is_latin(c) {
                    native += 1;
                }
            }
            s.native += native;
            s.native_lines += usize::from(native > 0);
            s.sung_lines += 1;
        }
        s
    }

    /// Whether the sheet carries real non-Latin text rather than a stray letter or
    /// single credit line in a romanized sheet.
    pub fn is_native(self) -> bool {
        self.native >= MIN_NATIVE && (self.native_lines >= 2 || self.native * 10 >= self.letters)
    }

    /// Whether `self` carries clearly more native text than `other`: native on its own
    /// and over a quarter more non-Latin letters than `other`.
    pub fn more_native_than(self, other: Self) -> bool {
        self.is_native() && self.native * 4 > other.native * 5
    }
}

/// Whether `text` contains a letter outside the Latin writing-system blocks. Combining
/// marks and punctuation do not count; accented Latin lyrics therefore do not offer a
/// romanization that would merely repeat them.
pub fn has_non_latin(text: &str) -> bool {
    text.chars().any(|c| c.is_alphabetic() && !is_latin(c))
}

pub(crate) fn is_latin(c: char) -> bool {
    matches!(
        u32::from(c),
        // Basic Latin through combining diacritical marks (Latin-1, Extended-A and -B, IPA,
        // spacing modifiers).
        0x0000..=0x036F
            // Phonetic extensions and Latin Extended Additional.
            | 0x1D00..=0x1EFF
            // Super- and subscripts, letterlike symbols, number forms, enclosed letters.
            | 0x2070..=0x218F
            | 0x2460..=0x24FF
            // Latin Extended-C, -D and -E.
            | 0x2C60..=0x2C7F
            | 0xA720..=0xA7FF
            | 0xAB30..=0xAB6F
            // Latin ligatures and fullwidth Latin letters.
            | 0xFB00..=0xFB06
            | 0xFF21..=0xFF3A
            | 0xFF41..=0xFF5A
    )
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn owned(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|&line| line.to_owned()).collect()
    }

    #[test]
    fn translations_are_read_one_per_line_with_their_language() {
        let body = r#"[["singing here now","ja"],["The night is dark","ru"],"plain"]"#;
        let read = read_translations(body, 3).expect("the answer reads");
        assert_eq!(
            read,
            [
                ("singing here now".to_owned(), Some("ja".to_owned())),
                ("The night is dark".to_owned(), Some("ru".to_owned())),
                ("plain".to_owned(), None),
            ]
        );
    }

    #[test]
    fn a_translation_answer_with_another_line_count_or_shape_is_an_error() {
        assert!(read_translations(r#"[["one","ja"]]"#, 2).is_err());
        assert!(read_translations(r#"["one","ja"]"#, 1).is_err());
        assert!(read_translations(r#"[[1,"ja"]]"#, 1).is_err());
        assert!(read_translations(r#"{"sentences":[]}"#, 1).is_err());
        assert!(read_translations("<html>", 1).is_err());
    }

    #[test]
    fn romanization_is_read_from_its_sentences_and_split_at_the_marks() {
        let body = r#"{"sentences":[{"src_translit":"¶0¶ Kaban ¶0¶\n¶ 1 ¶"},{"src_translit":"Tsukue¶ 1 ¶"}],"src":"ja"}"#;
        let (text, language) = read_romanization(body).expect("the answer reads");
        assert_eq!(language.as_deref(), Some("ja"));
        let text = text.expect("romanized text");
        assert_eq!(split_lines(&text, 2), [Some("Kaban"), Some("Tsukue")]);
        assert_eq!(split_lines("one¶two¶three", 3), [None; 3]);
        assert_eq!(split_lines("¶0¶one¶0¶ ¶0¶two¶0¶", 2), [None; 2]);
        assert_eq!(
            read_romanization(r#"{"sentences":[{"trans":"x"}],"src":"ja"}"#),
            Ok((None, Some("ja".to_owned())))
        );
    }

    #[tokio::test]
    async fn only_damaged_readings_are_asked_again() {
        let lines = owned(&[
            "かばん",
            "つくえ",
            "さくら",
            "ひかり",
            " つくえ ",
            "Desk",
            "♪",
        ]);
        let mut calls = 0;
        let result = romanize_with(&lines, "ja", |query| {
            calls += 1;
            let response = match calls {
                1 => {
                    assert_eq!(query, join_lines(&["かばん", "つくえ", "さくら", "ひかり"]));
                    // Same total mark count. One lost at row 1 and one doubled at row 2.
                    "¶0¶Kaban¶0¶ ¶1Tsukue¶1¶ ¶2¶¶Sakura¶2¶ ¶3¶Hikari¶3¶"
                }
                2 => {
                    assert_eq!(query, join_lines(&["つくえ", "さくら"]));
                    "¶0¶Tsukue¶0¶"
                }
                3 => {
                    assert_eq!(query, "さくら");
                    "Sakura"
                }
                _ => panic!("a successful line was asked again"),
            };
            std::future::ready(Ok(format!(
                r#"{{"sentences":[{{"src_translit":"{response}"}}]}}"#
            )))
        })
        .await
        .unwrap();
        assert_eq!(calls, 3);
        assert!(result.unresolved.is_empty());
        assert_eq!(
            result
                .lines
                .iter()
                .map(Option::as_deref)
                .collect::<Vec<_>>(),
            [
                Some("Kaban"),
                Some("Tsukue"),
                Some("Sakura"),
                Some("Hikari"),
                Some("Tsukue"),
                None,
                None
            ]
        );
    }

    #[tokio::test]
    async fn a_refusal_stops_requests_and_preserves_previous_readings() {
        let lines = owned(&["かばん", "つくえ", "ひかり"]);
        let mut calls = 0;
        let result = romanize_with(&lines, "ja", |_| {
            calls += 1;
            std::future::ready(if calls == 1 {
                Ok(r#"{"sentences":[{"src_translit":"¶1¶Tsukue¶1¶"}]}"#.into())
            } else {
                Err(Error::response("429"))
            })
        })
        .await
        .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(result.lines, [None, Some("Tsukue".into()), None]);
        assert_eq!(result.unresolved, [0, 2]);

        let lines: Vec<_> = (0..100).map(|i| format!("つくえ {i}")).collect();
        let mut count = 0;
        let result = romanize_with(&lines, "ja", |query| {
            count += 1;
            let response = if query.contains(LINE_MARK) {
                "no marks".to_owned()
            } else {
                query.replace("つくえ", "Tsukue")
            };
            std::future::ready(Ok(format!(
                r#"{{"sentences":[{{"src_translit":"{response}"}}]}}"#
            )))
        })
        .await
        .unwrap();
        assert_eq!(count, MAX_ROMANIZATION_REQUESTS);
        assert_eq!(
            result.unresolved,
            (count - 3..lines.len()).collect::<Vec<_>>()
        );
        // Full batch and both halves lost their tags. The remaining requests
        // were singletons, so even this song gets some certain readings.
        for (i, row) in result.lines.iter().enumerate() {
            assert_eq!(row, &(i < count - 3).then(|| format!("Tsukue {i}")));
        }
    }

    #[tokio::test]
    async fn confirmed_blanks_are_distinct_from_unanswered_repeats() {
        let lines = owned(&["かばん", "つくえ", "かばん", "ひかり"]);
        let result = romanize_with(&lines, "ja", |query| {
            std::future::ready(Ok(if query.contains(LINE_MARK) {
                r#"{"sentences":[{"src_translit":"¶1¶¶1¶ ¶2¶Hikari¶2¶"}]}"#
            } else {
                "not JSON"
            }
            .into()))
        })
        .await
        .unwrap();
        assert_eq!(result.lines, [None, None, None, Some("Hikari".into())]);
        assert_eq!(result.unresolved, [0, 2]);

        // Keep a confirmed blank even when it is the only result before a refusal.
        let result = romanize_with(&lines[..2], "ja", |query| {
            std::future::ready(if query.contains(LINE_MARK) {
                Ok(r#"{"sentences":[{"src_translit":"¶0¶¶0¶"}]}"#.into())
            } else {
                Err(Error::response("429"))
            })
        })
        .await
        .unwrap();
        assert_eq!(result.unresolved, [1]);

        // A whole answer with only a language must not cost both lines.
        let result = romanize_with(&lines[..2], "ja", |query| {
            let body = if query == "かばん" {
                r#"{"src":"ja","sentences":[{"src_translit":"Kaban"}]}"#
            } else {
                r#"{"src":"ja","sentences":[]}"#
            };
            std::future::ready(Ok(body.into()))
        })
        .await
        .unwrap();
        assert_eq!(result.lines, [Some("Kaban".into()), None]);
        assert!(result.unresolved.is_empty());
    }

    #[test]
    fn a_rate_limit_pauses_both_google_endpoints_across_songs() {
        let now = Instant::now();
        postpone(now, None);
        assert!(rate_limited());
        assert_eq!(
            *RESUME.lock().unwrap(),
            Some(now + Duration::from_secs(300))
        );
        postpone(now, Some("720"));
        postpone(now, Some("1"));
        assert_eq!(
            *RESUME.lock().unwrap(),
            Some(now + Duration::from_secs(720))
        );
        *RESUME.lock().unwrap() = Some(now);
        assert!(!rate_limited());
    }

    #[test]
    fn repeated_and_blank_lines_are_planned_once_and_answered_at_every_index() {
        let lines = owned(&["夜", "", " 夜 ", "朝", "  "]);
        let plan = Plan::new(&lines, |_| true);
        assert_eq!(plan.unique, ["夜", "朝"]);
        let answers = [Some("night".to_owned()), None];
        assert_eq!(
            plan.spread(&answers),
            [
                Some("night".to_owned()),
                None,
                Some("night".to_owned()),
                None,
                None
            ]
        );
        assert_eq!(useful("Hello", " hello "), None);
        assert_eq!(useful("夜", ""), None);
        // Google's TeX-style quotes, as for 「終わりにしたい」だなんてさ.
        assert_eq!(
            useful("「終わり」", "``I want to end it.''").as_deref(),
            Some("\u{201C}I want to end it.\u{201D}")
        );
        assert_eq!(useful("「終わり」", "`owari'").as_deref(), Some("'owari'"));
    }

    #[test]
    fn a_translation_that_only_changes_spacing_or_punctuation_is_an_echo() {
        assert_eq!(useful("Ticket, please!", "TICKET  please."), None);
        assert_eq!(useful("Ticket", "Tickets").as_deref(), Some("Tickets"));
        assert_eq!(useful("tres", "très").as_deref(), Some("très"));
        assert_eq!(useful("a part", "apart").as_deref(), Some("apart"));
    }

    #[test]
    fn chunks_keep_to_the_text_and_line_limits() {
        assert_eq!(chunks([]), Vec::<Range<usize>>::new());
        assert_eq!(chunks([3_000, 1_500, 1]), [0..2, 2..3]);
        assert_eq!(chunks([9_000, 10]), [0..1, 1..2]);
        let many = chunks(std::iter::repeat_n(1, MAX_LINES * 2 + 1));
        assert_eq!(
            many,
            [
                0..MAX_LINES,
                MAX_LINES..MAX_LINES * 2,
                MAX_LINES * 2..MAX_LINES * 2 + 1
            ]
        );
    }

    #[test]
    fn non_latin_letters_are_told_from_accented_latin() {
        assert!(has_non_latin("今ここで"));
        assert!(has_non_latin("Ночь"));
        assert!(has_non_latin("밤하늘"));
        assert!(has_non_latin("Καλημέρα"));
        assert!(!has_non_latin("Déjà vu, ça va? Ægir, łza, Đorđe"));
        assert!(!has_non_latin("1, 2, 3 ... ♪ ¶"));
    }

    #[test]
    fn script_language_inference_pins_japanese_and_korean_songs() {
        assert_eq!(
            infer_script_language(&owned(&[
                "Antipathy world",
                "絶望の雨はあたしの傘を突いて",
                "湿らす前髪とこころの裏面",
            ])),
            "ja"
        );
        assert_eq!(
            infer_script_language(&owned(&["Hello", "밤하늘의 별빛"])),
            "ko"
        );
        assert_eq!(
            infer_script_language(&owned(&["絶望の裏面", "言の葉"])),
            "ja"
        );
        assert_eq!(infer_script_language(&owned(&["世界真美丽"])), "auto");
        assert_eq!(infer_script_language(&owned(&["Ночь", "Hello"])), "auto");
    }

    #[test]
    fn a_stray_kana_word_or_mark_does_not_pin_a_chinese_song() {
        let mut chinese = vec!["世界真美丽"; 7];
        // A katakana word on one line of eight.
        chinese.push("我爱你 ラブ");
        assert_eq!(infer_script_language(&owned(&chinese)), "auto");
        // The middle dot and the long-vowel mark are not kana.
        assert_eq!(
            infer_script_language(&owned(&["约翰・列侬", "咖啡ー杯"])),
            "auto"
        );
        // A Japanese song with one Korean line stays Japanese; a Korean song with one
        // Japanese line, Korean.
        assert_eq!(
            infer_script_language(&owned(&["夜空の星", "君を想う", "사랑해"])),
            "ja"
        );
        assert_eq!(
            infer_script_language(&owned(&["밤하늘", "별빛", "사랑해", "그대", "愛してる"])),
            "ko"
        );
    }

    #[test]
    fn a_translation_keeps_its_own_language_even_when_another_is_more_common() {
        assert_eq!(
            translation_for("駅", "Station", "ja", "en").as_deref(),
            Some("Station")
        );
        assert_eq!(translation_for("Station", "The station", "en", "en"), None);
        assert_eq!(
            translation_for("trem", "comboio", "pt-BR", "pt-PT").as_deref(),
            Some("comboio")
        );
    }

    proptest! {
        #[test]
        fn changes_around_words_are_not_an_extra_line(parts in prop::collection::vec("[a-z]{1,10}", 1..16)) {
            let source = parts.join(" ");
            let echo = format!("“{}!”", parts.join(",  ").to_uppercase());
            prop_assert_eq!(useful(&source, &echo), None);
            let changed = format!("{echo} 42");
            prop_assert_eq!(useful(&source, &changed), Some(changed));
        }

        /// Lines joined with the mark split back into the same lines, trimmed, whatever
        /// spaces or line breaks the service leaves around the mark.
        #[test]
        fn marked_lines_split_back_into_the_same_lines(
            lines in prop::collection::vec("[^¶]{0,16}", 1..12),
            gap in prop::sample::select(vec!["\n¶\n", "¶ ", "¶", " ¶ ", "\n\n¶\n\n"]),
        ) {
            let refs: Vec<_> = lines.iter().map(String::as_str).collect();
            let joined = join_lines(&refs).replace(LINE_MARK, gap);
            let split = split_lines(&joined, lines.len());
            let trimmed: Vec<_> = lines.iter().map(|line| Some(line.trim())).collect();
            prop_assert_eq!(split, trimmed);
        }

        /// Removing and duplicating marks can leave holes but never shift a reading.
        #[test]
        fn damaged_marks_never_move_an_answer(
            damage in prop::collection::vec(0..=2usize, 8..=4 * MAX_LINES),
        ) {
            let count = damage.len() / 4;
            let rows: Vec<_> = (0..count).map(|i| format!("row{i}")).collect();
            let refs: Vec<_> = rows.iter().map(String::as_str).collect();
            let mut edits = damage.into_iter();
            let damaged: String = join_lines(&refs).chars().flat_map(|c| {
                let copies = if c == LINE_MARK { edits.next().unwrap() } else { 1 };
                std::iter::repeat_n(c, copies)
            }).collect();
            for (i, answer) in split_lines(&damaged, count).into_iter().enumerate() {
                if let Some(text) = answer {
                    prop_assert_eq!(text, rows[i].as_str());
                }
            }
        }

        /// Whatever the repeats and blanks, every line gets the answer of its own trimmed
        /// text, and every distinct text is planned once.
        #[test]
        fn planned_answers_land_on_every_line_with_that_text(
            lines in prop::collection::vec(prop::sample::select(vec!["", " ", "夜", " 夜", "朝 ", "星"]), 0..24),
        ) {
            let lines = owned(&lines);
            let plan = Plan::new(&lines, |_| true);
            let distinct: std::collections::HashSet<&String> = plan.unique.iter().collect();
            prop_assert_eq!(distinct.len(), plan.unique.len());
            let answers: Vec<Option<String>> =
                plan.unique.iter().map(|text| Some(format!("<{text}>"))).collect();
            let spread = plan.spread(&answers);
            prop_assert_eq!(spread.len(), lines.len());
            for (line, answer) in lines.iter().zip(spread) {
                let text = line.trim();
                prop_assert_eq!(answer, (!text.is_empty()).then(|| format!("<{text}>")));
            }
        }

        /// Any JSON array of entries gives one result per line sent or an error.
        #[test]
        fn any_translation_answer_gives_one_result_per_line_or_fails(
            entries in prop::collection::vec(
                prop_oneof![
                    "[a-z ]{0,8}".prop_map(Value::from),
                    ("[a-z ]{0,8}", "[a-z]{2}").prop_map(|(t, l)| Value::from(vec![t, l])),
                    Just(Value::Null),
                    any::<i32>().prop_map(Value::from),
                ],
                0..8,
            ),
            expected in 0usize..8,
        ) {
            let body = Value::Array(entries).to_string();
            if let Ok(read) = read_translations(&body, expected) {
                prop_assert_eq!(read.len(), expected);
            }
        }
    }
}
