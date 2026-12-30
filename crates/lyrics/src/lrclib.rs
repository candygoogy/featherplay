//! LRCLIB (https://lrclib.net): free, no key. `/api/get` matches the track by title,
//! artist, album and length; `/api/search` is the fallback when that finds nothing or
//! fails, matched here by title, artist and length (see `best_match`).
//!
//! A version's title ("Aurora Vip", "Song (Club Mix)": `title::version_of`) may get a record
//! labelled right but carrying the original recording's timing, which drifts against the
//! version: its synced record is checked against the original's (`LrcLib::find`).
//!
//! Lines from elsewhere (YouTube Music's own) for a slowed or sped-up version may be the
//! original's too: `LrcLib::copied_times`. They are never stretched to fit. A version runs at
//! one speed throughout, but its length against the original's doesn't give that speed well
//! enough: of 22 versions measured against their originals' audio (2026-12-26), 7 would have
//! been more than half a second off somewhere, one by 24 s, and nothing told those apart.
//!
//! Every request is sent once, with a `User-Agent` naming featherplay (LRCLIB asks for
//! one), no cookies, redirects only within lrclib.net, a timeout and a cap on the body.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt;
use std::future::{Future, poll_fn};
use std::pin::pin;
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use serde::Deserialize;

use crate::agree;
use crate::enrich::{self, Script};
use crate::lrc::{self, Line, Lyrics};
use crate::parallel::Companion;
use crate::title::{self, GUEST};

const BASE: &str = "https://lrclib.net/api/";
const TIMEOUT: Duration = Duration::from_secs(10);
/// A record is a few kB; a search answers with up to 20 of them.
const MAX_BODY: usize = 1024 * 1024;
/// How far a record's length may be from the track's to count as the same recording.
const LENGTH_SLACK_S: f64 = 3.0;
/// How many of a version's artists the original is looked for under. Labels that put versions
/// out come first in the credits, and LRCLIB knows the original under the next name.
const MAX_ARTISTS: usize = 3;
/// How far a record's length must be from a version's, as a share of it, to be the original
/// at another speed. Nearer, its lines are close to right for the version too.
const SPEED_CHANGE: f64 = 0.08;
/// How far apart two records may start the same line and still be timed alike.
const SAME_START: Duration = Duration::from_millis(350);
/// Below this many lines with words there is too little to tell two timings apart.
const MIN_TIMED_LINES: usize = 6;

/// One LRCLIB record (`/api/get` and `/api/get/{id}` return one, `/api/search` an array).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Record {
    /// LRCLIB's id for the record.
    pub id: Option<u64>,
    pub track_name: Option<String>,
    /// May join or repeat names: "A, B", "A/A".
    pub artist_name: Option<String>,
    pub album_name: Option<String>,
    /// Seconds.
    pub duration: Option<f64>,
    /// `null` in some records.
    pub instrumental: Option<bool>,
    pub plain_lyrics: Option<String>,
    pub synced_lyrics: Option<String>,
    /// Retain the optional Lyricsfile only when it can add word timing. The
    /// legacy lyrics still work if this newer field has the wrong type.
    #[serde(default, deserialize_with = "word_file")]
    pub lyricsfile: Option<Arc<str>>,
}

fn word_file<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Arc<str>>, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(file)
            if file.len() <= crate::words::MAX_LYRICSFILE && file.contains("words:") =>
        {
            Some(file.into())
        }
        _ => None,
    })
}

type Reading = (Lyrics, Option<Companion>, bool);

struct Candidate {
    found: Lookup,
    plain: Option<String>,
    synced: bool,
    known_length: bool,
    script: Script,
}

/// Whether `script` brings back the original writing. A sheet that already has most of
/// its letters in it isn't replaced by a longer one from another cut.
fn restores(script: Script, best: Script) -> bool {
    best.native * 4 < best.letters * 3 && script.more_native_than(best)
}

impl Candidate {
    fn beats(&self, exact: &Candidate, non_latin_query: bool) -> bool {
        (self.known_length || !exact.known_length)
            && match (self.synced, exact.synced) {
                (true, false) => true,
                (true, true) => {
                    (self.known_length && !exact.known_length)
                        || restores(self.script, exact.script)
                }
                (false, false) => non_latin_query && restores(self.script, exact.script),
                (false, true) => false,
            }
    }
}

impl Record {
    /// Synced lines when the record has them, else its plain text (`plain_text`). `None` for
    /// an instrumental or an empty record.
    pub fn lyrics(&self) -> Option<Lyrics> {
        self.with_companion().map(|(lyrics, _)| lyrics)
    }

    /// The same reading for a fresh lookup and a saved pick. The latter keeps
    /// LRCLIB's original fields, including any parallel edition.
    pub fn with_companion(&self) -> Option<(Lyrics, Option<Companion>)> {
        self.read(None)
            .map(|(lyrics, companion, _)| (lyrics, companion))
    }

    fn length_difference(&self, length: Option<Duration>) -> Option<f64> {
        match (length, self.duration) {
            (Some(want), Some(have)) if !want.is_zero() && have.is_finite() && have > 0.0 => {
                Some((want.as_secs_f64() - have).abs())
            }
            _ => None,
        }
    }

    fn read(&self, length: Option<Duration>) -> Option<Reading> {
        if self.instrumental == Some(true) {
            return None;
        }
        if let Some((lines, companion, doubled)) = self.synced_lyrics.as_deref().and_then(lrc::read)
        {
            if self
                .length_difference(length)
                .is_none_or(|off| off <= LENGTH_SLACK_S)
                && plausible_timing(&lines, length)
            {
                return Some((Lyrics::Synced(lines), companion, doubled));
            }
            // The plain field can include a second edition. Keep the
            // separated lines and their indices when dropping the timing.
            if lines.iter().any(|line| !line.text.is_empty()) {
                let text = untimed_lines(
                    self.plain_lyrics.as_deref(),
                    &lines,
                    doubled || companion.is_some(),
                )?;
                return Some((Lyrics::Plain(text), companion, doubled));
            }
        }
        Some((Lyrics::Plain(self.plain_text()?.into_owned()), None, false))
    }

    /// The words without their timing: the plain text, or in a record that has none the words
    /// of the synced text (`lrc::words`), for one too long to follow.
    fn plain_text(&self) -> Option<Cow<'_, str>> {
        let plain = self.plain_lyrics.as_deref().map(str::trim);
        match plain.filter(|t| !t.is_empty()) {
            Some(text) => Some(text.into()),
            None => lrc::words(self.synced_lyrics.as_deref()?).map(Cow::Owned),
        }
    }

    /// The first line of its words, for telling records apart: the first timed line with
    /// text, or the plain text's first line. `None` for a record without words.
    ///
    /// The dialog shows one per record, using the same clock as the full view.
    pub fn first_line(&self) -> Option<String> {
        if self.instrumental == Some(true) {
            return None;
        }
        if let Some(synced) = self.synced_text() {
            return lrc::first_words(synced).map(str::to_string);
        }
        self.plain_text()?
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(str::to_string)
    }

    /// Whether `lyrics` gives any, without parsing them.
    fn has_lyrics(&self) -> bool {
        self.instrumental != Some(true)
            && (self.synced_text().is_some() || self.plain_text().is_some())
    }

    /// The synced lyrics, when `lyrics` would take them: some words have a time stamp.
    fn synced_text(&self) -> Option<&str> {
        self.synced_lyrics
            .as_deref()
            .filter(|s| lrc::has_timed_words(s))
    }

    /// Whether its lyrics are synced, as `lyrics` would give them.
    pub fn synced(&self) -> bool {
        self.instrumental != Some(true) && self.synced_text().is_some()
    }

    /// Its synced lines, when `lyrics` would give them.
    fn lines(&self) -> Option<Vec<Line>> {
        match self.lyrics()? {
            Lyrics::Synced(lines) => Some(lines),
            Lyrics::Plain(_) => None,
        }
    }

    fn candidate(
        self,
        reading: Reading,
        via: Via,
        length: Option<Duration>,
        script: Script,
    ) -> Candidate {
        let known_length = self.length_difference(length).is_some();
        let synced = matches!(reading.0, Lyrics::Synced(_));
        let (found, plain) = self.found(reading, via);
        Candidate {
            found,
            plain,
            synced,
            known_length,
            script,
        }
    }

    /// Keep a plain fallback for version checks without retaining the raw timed text.
    fn found(self, (lyrics, companion, doubled): Reading, via: Via) -> (Lookup, Option<String>) {
        let found = Lookup::Found {
            lyrics,
            companion,
            via,
            id: self.id,
            lyricsfile: self.lyricsfile,
            copied_timing: None,
        };
        // The separate plain field can contain both editions again.
        (found, self.plain_lyrics.filter(|_| !doubled))
    }
}

fn line_text(lines: &[Line]) -> String {
    lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Check the sorted starts of sung lines, ignoring instrumental gaps.
/// One bad record had 35 lines in 5.7 s of a 200 s song. Require both
/// a tiny share of the song and more than four lines per second on average
/// so a short verse or a fast song alone still counts.
pub fn plausible_timing(lines: &[Line], length: Option<Duration>) -> bool {
    let mut sung = lines.iter().filter(|l| !l.text.trim().is_empty());
    let Some(first) = sung.next() else {
        return false;
    };
    let Some(length) = length.filter(|d| !d.is_zero()) else {
        return true;
    };
    // Credits may run over only if at least one sung line can play.
    if first.start >= length {
        return false;
    }
    let end = length.as_secs_f64() + LENGTH_SLACK_S;
    let mut last = first.start;
    let mut count = 0;
    let mut playable = 0;
    let mut late = 0;
    for line in std::iter::once(first).chain(sung) {
        count += 1;
        if line.start < length {
            playable += 1;
            last = line.start;
        } else if line.start.as_secs_f64() > end {
            late += 1;
        }
    }
    // A credit or two can fall past the end of a shorter cut.
    if late >= 3 && late * 10 >= count {
        return false;
    }
    // A tolerated credit cannot spread out the lines that actually play.
    let span = last.saturating_sub(first.start);
    let crowded = length >= Duration::from_secs(60)
        && playable >= 20
        && span <= length / 20
        && span < Duration::from_millis(250) * (playable - 1);
    !crowded
}

/// Prefer a record's plain text unless line indices must stay aligned with
/// `lines`, falling back to the already parsed lines.
fn untimed_lines(plain: Option<&str>, lines: &[Line], keep_indices: bool) -> Option<String> {
    if keep_indices {
        return Some(line_text(lines));
    }
    if let Some(text) = plain.map(str::trim).filter(|t| !t.is_empty()) {
        return Some(text.to_string());
    }
    let text = line_text(lines);
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// Whether `b` is timed as `a` is: `a` has `MIN_TIMED_LINES` lines with words or more, and
/// at least 80 % of them have a line with the same words (case, spaces and punctuation aside)
/// in `b` starting within `SAME_START`. LRCLIB's copies of one record agree within 0.06 s;
/// another cut of the song (a VIP at 96 % of the tempo) was 2 s off at its first line and
/// 10 s by its last.
pub fn same_timing(a: &[Line], b: &[Line]) -> bool {
    // Their starts by line text: each of `a`'s lines looks up only its own text's, so a
    // record of many lines compares in linear time.
    let mut theirs: std::collections::HashMap<String, Vec<Duration>> =
        std::collections::HashMap::new();
    for l in b {
        let k = agree::letters(&l.text);
        if !k.is_empty() {
            theirs.entry(k).or_default().push(l.start);
        }
    }
    let (mut of, mut found) = (0usize, 0usize);
    for line in a {
        let k = agree::letters(&line.text);
        if k.is_empty() {
            continue;
        }
        of += 1;
        if theirs
            .get(&k)
            .is_some_and(|starts| starts.iter().any(|s| s.abs_diff(line.start) <= SAME_START))
        {
            found += 1;
        }
    }
    of >= MIN_TIMED_LINES && found * 10 >= of * 8
}

/// What a lookup is matched on.
#[derive(Clone, Debug, PartialEq)]
pub struct Query {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration: Option<Duration>,
}

impl Query {
    fn has_non_latin(&self) -> bool {
        enrich::has_non_latin(&self.title) || enrich::has_non_latin(&self.artist)
    }
}

crate::http::server_error!("LRCLIB");

pub fn parse_record(json: &str) -> Result<Record, Error> {
    serde_json::from_str(json).map_err(|e| Error::Parse(e.to_string()))
}

pub fn parse_search(json: &str) -> Result<Vec<Record>, Error> {
    serde_json::from_str(json).map_err(|e| Error::Parse(e.to_string()))
}

/// The record that best fits the track: the same title and artist (see `same_title` and
/// `same_artist`; the album is ignored, since compilations repeat a recording under many),
/// lyrics, and a length within a few seconds of the track's (any length when it's
/// unknown). Synced before plain, then the closest length.
pub fn best_match(records: Vec<Record>, q: &Query) -> Option<Record> {
    let (mut record, (lyrics, ..), _) = best_reading(records, q)?;
    // A caller reading this record on its own won't have the track length.
    if let Lyrics::Plain(text) = lyrics {
        record.synced_lyrics = None;
        record.lyricsfile = None;
        record.plain_lyrics = Some(text);
    }
    Some(record)
}

fn same_recording(title: &str, artist: &str) -> impl Fn(&Record) -> bool {
    // The track's side of `same_title` and `same_artist`, once for all the records.
    let title = normalise(title);
    let artists = artist_names(artist);
    move |r: &Record| {
        !title.is_empty()
            && r.track_name
                .as_deref()
                .is_some_and(|t| normalise(t) == title)
            && r.artist_name
                .as_deref()
                .is_some_and(|a| artist_names(a).iter().any(|n| artists.contains(n)))
    }
}

fn synced_script(lines: &[Line], lyricsfile: Option<&str>, length: Option<Duration>) -> Script {
    let main = Script::of(lines.iter().map(|l| l.text.as_str()));
    let Some(raw) = lyricsfile.filter(|f| enrich::has_non_latin(f)) else {
        return main;
    };
    let Some(parts) = crate::words::parse_lyricsfile(raw) else {
        return main;
    };
    let (timed, words): (Vec<_>, Vec<_>) = parts
        .into_iter()
        .map(|line| {
            (
                Line {
                    start: line.start,
                    text: line.text,
                },
                line.parts,
            )
        })
        .unzip();
    let file = Script::of(timed.iter().map(|l| l.text.as_str()));
    if file.more_native_than(main)
        && plausible_timing(&timed, length)
        && agree::same_words_with_timing(&timed, &words, lines)
    {
        file
    } else {
        main
    }
}

// Parse a candidate just once. A nearer but unusable timing must not
// hide another recording with good lines, nor a weaker sheet a more native one.
fn best_reading(records: Vec<Record>, q: &Query) -> Option<(Record, Reading, Script)> {
    let off = |r: &Record| r.length_difference(q.duration);
    let same = same_recording(&q.title, &q.artist);
    let mut candidates: Vec<_> = records
        .into_iter()
        .filter(|r| same(r) && off(r).is_none_or(|d| d <= LENGTH_SLACK_S))
        .collect();
    // Unknown lengths can still supply lyrics, after known close matches.
    candidates.sort_by(|a, b| {
        off(a)
            .unwrap_or(f64::INFINITY)
            .total_cmp(&off(b).unwrap_or(f64::INFINITY))
    });
    let non_latin_query = q.has_non_latin();
    let mut synced: Option<(Record, Reading, Script)> = None;
    let mut plain: Option<(Record, Reading, Script)> = None;
    for record in candidates {
        let Some(reading) = record.read(q.duration) else {
            continue;
        };
        match &reading.0 {
            Lyrics::Synced(lines) => {
                let script = synced_script(lines, record.lyricsfile.as_deref(), q.duration);
                if let Some((best_record, (Lyrics::Synced(best), ..), best_script)) = &synced {
                    let same_length_tier = off(&record).is_some() || off(best_record).is_none();
                    if restores(script, *best_script)
                        && (agree::same_words(lines, best) || (non_latin_query && same_length_tier))
                    {
                        synced = Some((record, reading, script));
                    }
                } else {
                    synced = Some((record, reading, script));
                }
            }
            Lyrics::Plain(text) if synced.is_none() => {
                let script = Script::of(text.lines());
                if let Some((best_record, _, best_script)) = &plain {
                    let same_length_tier = off(&record).is_some() || off(best_record).is_none();
                    if non_latin_query && same_length_tier && restores(script, *best_script) {
                        plain = Some((record, reading, script));
                    }
                } else {
                    plain = Some((record, reading, script));
                }
            }
            Lyrics::Plain(_) => {}
        }
    }
    synced.or(plain)
}

/// Two titles name the same song: equal once `normalise`d, which drops case, accents,
/// apostrophes, punctuation and any "feat." part.
pub fn same_title(a: &str, b: &str) -> bool {
    let a = normalise(a);
    !a.is_empty() && a == normalise(b)
}

/// The track's artist `want` is among a record's `artists`. LRCLIB's artist field may join
/// several ("A, B", "A & B", "A/B", "A feat. B") or repeat one ("A/A", "a a").
pub fn same_artist(want: &str, artists: &str) -> bool {
    let wanted = artist_names(want);
    artist_names(artists).iter().any(|n| wanted.contains(n))
}

/// Every name an artist field may stand for: the whole of it, the whole without a
/// repetition, and each of its joined parts.
fn artist_names(field: &str) -> Vec<String> {
    let whole = normalise(field);
    let mut names = vec![undouble(&whole).to_string(), whole.clone()];
    names.extend(field.split(['/', ',', ';', '&']).map(normalise));
    names.retain(|n| !n.is_empty());
    names
}

/// "a b a b" → "a b": the first half of a name made of the same words twice.
fn undouble(name: &str) -> &str {
    let words: Vec<&str> = name.split(' ').collect();
    let half = words.len() / 2;
    if half > 0 && words.len().is_multiple_of(2) && words[..half] == words[half..] {
        let end = words[..half].iter().map(|w| w.len()).sum::<usize>() + half - 1;
        &name[..end]
    } else {
        name
    }
}

/// Lower case without accents or apostrophes, the "feat." part dropped, every other run of
/// punctuation and spaces as one space: "Don't Stop the Music (feat. X)" → "dont stop the
/// music".
fn normalise(name: &str) -> String {
    let lower = without_feat(&name.to_lowercase());
    let mut out = String::with_capacity(lower.len());
    for c in lower.chars() {
        match c {
            '\'' | '\u{2018}' | '\u{2019}' | '`' | '\u{b4}' => {}
            c if c.is_alphanumeric() => out.push(unaccented(c)),
            _ if !out.is_empty() && !out.ends_with(' ') => out.push(' '),
            _ => {}
        }
    }
    out.truncate(out.trim_end().len());
    out
}

/// `GUEST` without a bracket: "ft" without its dot is only taken in brackets, as a bare one
/// is often a real word ("Six Ft Under").
const BARE_FEAT: [&str; 4] = ["feat.", "feat ", "ft.", "featuring "];

/// `lower` without its "feat." part: bracketed ones ("(feat. X)", "[ft X]") are cut out first
/// (so a title ending in a word like "2000 ft (feat. X)" keeps "2000 ft"), then a bare one
/// ("feat. X") runs to the end.
fn without_feat(lower: &str) -> String {
    let mut s = lower.to_string();
    loop {
        let bracketed = GUEST
            .iter()
            .filter_map(|f| find_bracketed_word(&s, f))
            .min();
        let Some((open_at, at, close)) = bracketed else {
            break;
        };
        let end = s[at..].find(close).map_or(s.len(), |i| at + i + 1);
        s.replace_range(open_at..end, " ");
    }
    if let Some(at) = BARE_FEAT.iter().filter_map(|f| find_word(&s, f)).min() {
        s.truncate(at);
    }
    s
}

/// Where `word` starts a bracketed guest credit ("(feat. X)", "[ft. X]"): returns
/// `(open_bracket_idx, word_idx, closing_bracket)`.
fn find_bracketed_word(s: &str, word: &str) -> Option<(usize, usize, char)> {
    s.match_indices(word).find_map(|(i, _)| {
        let before = s[..i].trim_end();
        let close = match before.chars().last() {
            Some('(') => ')',
            Some('[') => ']',
            _ => return None,
        };
        Some((before.len() - 1, i, close))
    })
}

/// Where `word` starts a bare guest credit in `s` past its first character (after a space,
/// followed by non-whitespace text).
fn find_word(s: &str, word: &str) -> Option<usize> {
    s.match_indices(word).map(|(i, _)| i).find(|&i| {
        i > 0 && s[..i].ends_with([' ', '(', '[']) && !s[i + word.len()..].trim().is_empty()
    })
}

/// The base letter of a lower-case Latin letter with an accent.
fn unaccented(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' | 'ı' => 'i',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' | 'ų' => 'u',
        'ý' | 'ÿ' => 'y',
        'ś' | 'š' | 'ş' => 's',
        'ź' | 'ż' | 'ž' => 'z',
        'ğ' => 'g',
        'ł' => 'l',
        'ř' => 'r',
        'ť' => 't',
        'ď' => 'd',
        c => c,
    }
}

/// Which request found the lyrics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    /// `/api/get`: title, artist, album and length all matched.
    Exact,
    /// `/api/search`, which answered with `results` records.
    Search { results: usize },
}

/// What a lookup came to.
#[derive(Clone, Debug, PartialEq)]
pub enum Lookup {
    Found {
        lyrics: Lyrics,
        /// A local reading paired with these lines.
        companion: Option<Companion>,
        via: Via,
        /// The record's LRCLIB id, when it has one.
        id: Option<u64>,
        /// The record's synced lines when they turned out timed for the original recording
        /// of the version the track is (`LrcLib::find`): `lyrics` are then its words untimed.
        copied_timing: Option<Vec<Line>>,
        /// Word timing belonging to the selected recording, never a rejected copy.
        lyricsfile: Option<Arc<str>>,
    },
    /// LRCLIB has nothing for the track: no exact record, and none of the search's
    /// `results` matched it.
    Missed { results: usize },
}

impl fmt::Display for Lookup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = |l: &Lyrics| match l {
            Lyrics::Synced(_) => "synced",
            Lyrics::Plain(_) => "plain",
        };
        match self {
            Lookup::Found {
                lyrics,
                via,
                copied_timing,
                ..
            } => {
                match via {
                    Via::Exact => write!(f, "{} (exact match)", kind(lyrics))?,
                    Via::Search { results } => {
                        write!(f, "{} (search, {results} results)", kind(lyrics))?;
                    }
                }
                if copied_timing.is_some() {
                    f.write_str(", its timing the original recording's")?;
                }
                Ok(())
            }
            Lookup::Missed { results } => write!(f, "no match (search, {results} results)"),
        }
    }
}

/// Whether `title` names another speed of a recording, so that `LrcLib::copied_times` would
/// question lines found for it.
pub fn at_another_speed(title: &str) -> bool {
    title::speed_version_of(title).is_some()
}

/// The LRCLIB client. Cheap to clone.
#[derive(Clone, Debug)]
pub struct LrcLib {
    client: Arc<crate::http::Client>,
    base: String,
}

impl LrcLib {
    pub fn new() -> Result<LrcLib, Error> {
        LrcLib::with_base(BASE)
    }

    /// A client of an LRCLIB at `base` (`…/api/`): another instance, or a local stand-in
    /// in tests.
    pub fn with_base(base: &str) -> Result<LrcLib, Error> {
        let client = crate::http::client("lrclib.net", TIMEOUT).map_err(Error::Network)?;
        Ok(LrcLib {
            client,
            base: base.to_string(),
        })
    }

    /// Prefer exact synced lyrics with a known matching length. Otherwise try
    /// the search for better timing before falling back to the exact record.
    /// At most two requests, and one more for a synced version (`check_version`).
    ///
    /// Unless rate limited, a failed exact lookup can still lead to a search. An error
    /// only when no lyrics were found and a request failed, since the miss isn't certain.
    pub async fn find(&self, q: &Query) -> Result<Lookup, Error> {
        self.find_with_retry(q, || true).await
    }

    /// Like `find`, but ask whether to search after a network failure on
    /// the exact request. An empty or mismatched reply still needs a search.
    pub async fn find_with_retry(
        &self,
        q: &Query,
        retry: impl FnOnce() -> bool,
    ) -> Result<Lookup, Error> {
        let (lookup, plain) = self.match_track(q, retry).await?;
        match title::version_of(&q.title) {
            Some(base) => Ok(self.check_version(q, base, lookup, plain).await),
            None => Ok(lookup),
        }
    }

    /// Keep only the plain fallback alongside synced lyrics for the version check.
    async fn match_track(
        &self,
        q: &Query,
        retry: impl FnOnce() -> bool,
    ) -> Result<(Lookup, Option<String>), Error> {
        let mut exact = None;
        let mut failed = None;
        let non_latin_query = q.has_non_latin();
        if let (Some(album), Some(duration)) = (&q.album, q.duration) {
            let seconds = duration.as_secs().to_string();
            let params = [
                ("track_name", q.title.as_str()),
                ("artist_name", q.artist.as_str()),
                ("album_name", album.as_str()),
                ("duration", seconds.as_str()),
            ];
            let record = match self.fetch("get", &params).await {
                Ok(body) => body.map(|b| parse_record(&b)).transpose(),
                Err(e) => Err(e),
            };
            match record {
                Ok(Some(r)) if same_recording(&q.title, &q.artist)(&r) => {
                    if let Some(reading) = r.read(q.duration) {
                        let script = match &reading.0 {
                            Lyrics::Synced(lines) => {
                                synced_script(lines, r.lyricsfile.as_deref(), q.duration)
                            }
                            Lyrics::Plain(text) => Script::of(text.lines()),
                        };
                        let candidate = r.candidate(reading, Via::Exact, q.duration, script);
                        if candidate.synced
                            && candidate.known_length
                            && (!non_latin_query || candidate.script.is_native())
                        {
                            return Ok((candidate.found, candidate.plain));
                        }
                        exact = Some(candidate);
                    }
                }
                Ok(_) => {}
                Err(e @ Error::RateLimited) => return Err(e),
                Err(e @ Error::Network(_)) if !retry() => return Err(e),
                Err(e) => failed = Some(e),
            }
        }
        match (self.search(q).await, exact, failed) {
            (Ok((Some(found), _)), Some(exact), _) if found.beats(&exact, non_latin_query) => {
                Ok((found.found, found.plain))
            }
            (_, Some(exact), _) => Ok((exact.found, exact.plain)),
            (Ok((Some(found), _)), None, _) => Ok((found.found, found.plain)),
            (Ok((None, _)), None, Some(e)) => Err(e),
            (Ok((None, results)), None, None) => Ok((Lookup::Missed { results }, None)),
            (Err(e), None, _) => Err(e),
        }
    }

    /// Check a synced version against the original with one search for `base`.
    /// Only a timing match with the original justifies replacing the result.
    /// Prefer the version's own timing, otherwise show its words untimed.
    async fn check_version(
        &self,
        q: &Query,
        base: &str,
        lookup: Lookup,
        plain: Option<String>,
    ) -> Lookup {
        let (mine, via, id, lyricsfile, companion) = match lookup {
            Lookup::Found {
                lyrics: Lyrics::Synced(lines),
                via,
                id,
                lyricsfile,
                companion,
                ..
            } => (lines, via, id, lyricsfile, companion),
            other => return other,
        };
        let keep = |lines| Lookup::Found {
            lyrics: Lyrics::Synced(lines),
            companion: companion.clone(),
            lyricsfile,
            via,
            id,
            copied_timing: None,
        };
        let base = title::without_guests(base);
        let params = [
            ("track_name", base.as_str()),
            ("artist_name", q.artist.as_str()),
        ];
        let Ok(Some(body)) = self.fetch("search", &params).await else {
            return keep(mine);
        };
        let Ok(records) = parse_search(&body) else {
            return keep(mine);
        };
        let results = records.len();
        let is_original = same_recording(&base, &q.artist);
        let originals: Vec<Vec<Line>> = records
            .iter()
            // The version's own record never counts as its original, whatever it's titled.
            .filter(|r| r.id != id && is_original(r))
            .filter_map(Record::lines)
            .collect();
        let copied = |lines: &[Line]| originals.iter().any(|o| same_timing(o, lines));
        if !copied(&mine) {
            return keep(mine);
        }
        let own: Vec<Record> = records
            .into_iter()
            .filter(|r| r.id != id && r.lines().is_some_and(|l| !copied(&l)))
            .collect();
        if let Some((r, lyrics @ (Lyrics::Synced(_), ..), _)) = best_reading(own, q) {
            return r.found(lyrics, Via::Search { results }).0;
        }
        // Keep the companion's exact line indices even without timing.
        match untimed_lines(plain.as_deref(), &mine, companion.is_some()) {
            Some(text) => Lookup::Found {
                lyrics: Lyrics::Plain(text),
                companion,
                via,
                id,
                lyricsfile: None,
                copied_timing: Some(mine),
            },
            None => keep(mine),
        }
    }

    /// Whether `lines`, found elsewhere for a song of `length`, are the original's though its
    /// title names another speed of it; `false` without a request for any other title.
    ///
    /// They are when they go on after the song has ended (known with no `client` too: LRCLIB
    /// is off), or when most of LRCLIB's records of the original run on the same clock
    /// (`agree::on_the_clock_of`, both ways). Most, not any: a record under the original's
    /// title may be a mislabelled version's. One about as long as the song (`SPEED_CHANGE`)
    /// says nothing.
    ///
    /// The searches, one for each of `artists`, run side by side. At `deadline` the records
    /// that came decide. Without any the lines stand: most versions' are right.
    pub async fn copied_times(
        client: Option<&LrcLib>,
        title: &str,
        artists: &[String],
        length: Option<Duration>,
        lines: &[Line],
        deadline: impl Future<Output = ()>,
    ) -> bool {
        // A length of nothing is an unknown one.
        let length = length.filter(|d| !d.is_zero());
        let Some((base, length)) = title::speed_version_of(title).zip(length) else {
            return false;
        };
        let length = length.as_secs_f64();
        let last = lines.last().map_or(0.0, |l| l.start.as_secs_f64());
        if last > length + LENGTH_SLACK_S {
            return true;
        }
        let Some(client) = client else {
            return false;
        };
        let base = title::without_guests(base);
        let mut searches: Vec<_> = (artists.iter().take(MAX_ARTISTS))
            .map(|artist| Box::pin(client.originals(&base, artist)))
            .collect();
        let mut deadline = pin!(deadline);
        let mut records = Vec::new();
        poll_fn(|cx| {
            searches.retain_mut(|search| match search.as_mut().poll(cx) {
                Poll::Ready(found) => {
                    records.extend(found);
                    false
                }
                Poll::Pending => true,
            });
            if searches.is_empty() {
                Poll::Ready(())
            } else {
                deadline.as_mut().poll(cx)
            }
        })
        .await;
        // One record may come under several artists.
        let mut seen = HashSet::new();
        records.retain(|r| {
            r.id.is_none_or(|id| seen.insert(id))
                && r.duration
                    .is_some_and(|d| (d - length).abs() >= length * SPEED_CHANGE)
        });
        let verdicts: Vec<bool> = (records.iter().filter_map(Record::lines))
            .filter_map(|theirs| {
                let there = agree::on_the_clock_of(&theirs, lines)?;
                Some(there && agree::on_the_clock_of(lines, &theirs)?)
            })
            .collect();
        verdicts.iter().filter(|copied| **copied).count() * 2 > verdicts.len()
    }

    /// The records of the song `title` by `artist`; none when LRCLIB doesn't answer.
    async fn originals(&self, title: &str, artist: &str) -> Vec<Record> {
        let params = [("track_name", title), ("artist_name", artist)];
        let body = self.fetch("search", &params).await.ok().flatten();
        let mut records = body.and_then(|b| parse_search(&b).ok()).unwrap_or_default();
        records.retain(same_recording(title, artist));
        records
    }

    /// The best match from `/api/search` by title and artist and its plain fallback.
    async fn search(&self, q: &Query) -> Result<(Option<Candidate>, usize), Error> {
        let params = [
            ("track_name", q.title.as_str()),
            ("artist_name", q.artist.as_str()),
        ];
        let Some(body) = self.fetch("search", &params).await? else {
            return Ok((None, 0));
        };
        let records = parse_search(&body)?;
        let results = records.len();
        let best = best_reading(records, q).map(|(r, lyrics, script)| {
            r.candidate(lyrics, Via::Search { results }, q.duration, script)
        });
        Ok((best, results))
    }

    /// `/api/search` for `text` (any of title, artist and album, as typed): every record
    /// with words, in LRCLIB's order. One request; what "Choose other lyrics" lists.
    pub async fn search_text(&self, text: &str) -> Result<Vec<Record>, Error> {
        let Some(body) = self.fetch("search", &[("q", text)]).await? else {
            return Ok(Vec::new());
        };
        let mut records = parse_search(&body)?;
        records.retain(Record::has_lyrics);
        Ok(records)
    }

    /// `/api/get/{id}`: the record with that id, or `None` when LRCLIB has it no more.
    pub async fn record(&self, id: u64) -> Result<Option<Record>, Error> {
        let body = self.fetch(&format!("get/{id}"), &[]).await?;
        body.map(|b| parse_record(&b)).transpose()
    }

    /// The body of `GET {base}{path}?{params}`, or `None` on a 404.
    async fn fetch(&self, path: &str, params: &[(&str, &str)]) -> Result<Option<String>, Error> {
        Ok(crate::http::get(&self.client, &self.base, path, params, MAX_BODY).await?)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn short_verses_fast_lines_and_stray_credits_can_still_be_timed() {
        let verse = |n: u64, start: u64, step: u64| {
            (0..n)
                .map(|i| Line {
                    start: Duration::from_millis(start + i * step),
                    text: format!("Paper bird {i}"),
                })
                .collect::<Vec<_>>()
        };
        let length = Some(Duration::from_secs(200));
        let short = verse(35, 1_000, 10);
        assert!(plausible_timing(&short, Some(Duration::from_secs(20))));
        assert!(plausible_timing(&short, None));
        assert!(plausible_timing(&verse(4, 190_000, 0), length));
        assert!(plausible_timing(&verse(20, 190_000, 500), length));
        assert!(plausible_timing(&verse(100, 10_000, 200), length));

        let mut crowded = verse(35, 0, 165);
        assert!(!plausible_timing(&crowded, length));
        crowded.extend(verse(1, 204_000, 0));
        assert!(!plausible_timing(&crowded, length));

        // Three late lines out of 31 are below a tenth. A gap isn't a line.
        let mut lines = verse(31, 176_000, 1_000);
        assert!(plausible_timing(&lines, length));
        lines[0].text.clear();
        assert!(!plausible_timing(&lines, length));
        lines[30].text.clear();
        assert!(plausible_timing(&lines, length));
    }

    #[test]
    fn known_lengths_win_and_credits_alone_are_not_playable() {
        let q = Query {
            title: "Song".into(),
            artist: "Artist".into(),
            album: None,
            duration: Some(Duration::from_secs(200)),
        };
        let record = |duration| Record {
            track_name: Some(q.title.clone()),
            artist_name: Some(q.artist.clone()),
            duration,
            synced_lyrics: Some("[00:05]Paper bird".into()),
            ..Record::default()
        };
        for missing in [Some(0.), Some(-1.), None] {
            let best = best_match(vec![record(missing), record(Some(201.))], &q).unwrap();
            assert_eq!(best.duration, Some(201.));
        }
        let mut r = record(Some(200.));
        r.synced_lyrics = Some("[00:01]\n[03:20]Credit\n[04:00]Echo".into());
        assert!(!best_match(vec![r], &q).unwrap().synced());
    }

    #[test]
    fn blank_stamps_leave_the_plain_text_or_no_match() {
        let mut r = Record {
            synced_lyrics: Some("[00:01]\n[00:05]   ".into()),
            ..Record::default()
        };
        assert!(!r.synced() && !r.has_lyrics());
        assert_eq!(r.lyrics(), None);
        r.plain_lyrics = Some("Paper lantern".into());
        assert_eq!(r.first_line().as_deref(), Some("Paper lantern"));
        assert!(matches!(r.lyrics(), Some(Lyrics::Plain(_))));
    }

    #[test]
    fn untimed_synced_lyrics_should_not_count_as_synced_or_beat_real_synced() {
        let untimed_with_plain = Record {
            track_name: Some("Song".into()),
            artist_name: Some("Artist".into()),
            duration: Some(200.0),
            synced_lyrics: Some("Just plain text\nwithout timestamps".into()),
            plain_lyrics: Some("Fallback plain".into()),
            ..Record::default()
        };
        assert!(!untimed_with_plain.synced());
        assert_eq!(
            untimed_with_plain.lyrics(),
            Some(Lyrics::Plain("Fallback plain".into()))
        );

        let untimed_only = Record {
            synced_lyrics: Some("Just plain text".into()),
            ..Record::default()
        };
        assert!(!untimed_only.synced());
        assert!(!untimed_only.has_lyrics());
        assert_eq!(untimed_only.lyrics(), None);

        let instrumental = Record {
            instrumental: Some(true),
            synced_lyrics: Some("[00:01.00]Line".into()),
            ..Record::default()
        };
        assert!(!instrumental.synced());
        assert_eq!(instrumental.lyrics(), None);

        let real_synced = Record {
            track_name: Some("Song".into()),
            artist_name: Some("Artist".into()),
            duration: Some(201.0),
            synced_lyrics: Some("[00:01.00]Real line".into()),
            ..Record::default()
        };
        let q = Query {
            title: "Song".into(),
            artist: "Artist".into(),
            album: None,
            duration: Some(Duration::from_secs(200)),
        };
        let picked = best_match(vec![untimed_with_plain, real_synced], &q).expect("a match");
        assert!(picked.synced());
        assert!(matches!(picked.lyrics(), Some(Lyrics::Synced(_))));
    }

    /// More timed lines than can be followed show as plain text, unless there is one already.
    #[test]
    fn synced_lyrics_too_long_to_follow_give_their_words() {
        let mut record = Record {
            synced_lyrics: Some("[00:01.00][00:09.00]La\n".repeat(lrc::MAX_LINES)),
            ..Record::default()
        };
        assert!(record.has_lyrics() && !record.synced());
        assert_eq!(record.first_line().as_deref(), Some("La"));
        let words = "La\n".repeat(lrc::MAX_LINES);
        assert_eq!(record.lyrics(), Some(Lyrics::Plain(words.trim().into())));
        record.plain_lyrics = Some("Plain".into());
        assert_eq!(record.lyrics(), Some(Lyrics::Plain("Plain".into())));
    }

    #[test]
    fn best_match_prefers_native_script_over_a_closer_romanized_record() {
        let rec = |id, title: &str, artist: &str, duration, synced: &str| Record {
            id: Some(id),
            track_name: Some(title.into()),
            artist_name: Some(artist.into()),
            duration,
            synced_lyrics: Some(synced.into()),
            ..Record::default()
        };
        let mixed_rom = "\
[00:01.00]Placeholder morning over the harbour
[00:05.00]dalbit sopo
[00:09.00]Every light along the water
[00:13.00]Keep the window open
[00:17.00]Paper boats are drifting slowly
[00:21.00]paran bada
[00:25.00]Nobody counts the hours
[00:29.00]Sing it back across the river";
        let mixed_nat = "\
[00:01.00]Placeholder morning over the harbour
[00:05.00]달빛 소포
[00:09.00]Every light along the water
[00:13.00]Keep the window open
[00:17.00]Paper boats are drifting slowly
[00:21.00]파란 바다
[00:25.00]Nobody counts the hours
[00:29.00]Sing it back across the river";

        // Mixed K-pop with Latin title & artist: native synced record beats closer romanized one.
        let q = Query {
            title: "Harbour".into(),
            artist: "Group".into(),
            album: None,
            duration: Some(Duration::from_secs(200)),
        };
        let picked = best_match(
            vec![
                rec(1, "Harbour", "Group", Some(200.0), mixed_rom),
                rec(2, "Harbour", "Group", Some(201.0), mixed_nat),
            ],
            &q,
        )
        .unwrap();
        assert_eq!(picked.id, Some(2));

        // Pure Korean with Latin title & artist: phonetic match prefers native script.
        let pure_rom = "\
[00:01.00]dalbit sopo
[00:05.00]paran bada
[00:09.00]haneul gureum
[00:13.00]baram norae
[00:17.00]maeum sarang
[00:21.00]sigan byeolbit";
        let pure_nat = "\
[00:01.00]달빛 소포
[00:05.00]파란 바다
[00:09.00]하늘 구름
[00:13.00]바람 노래
[00:17.00]마음 사랑
[00:21.00]시간 별빛";
        let picked = best_match(
            vec![
                rec(1, "Harbour", "Group", Some(200.0), pure_rom),
                rec(2, "Harbour", "Group", Some(201.5), pure_nat),
            ],
            &q,
        )
        .unwrap();
        assert_eq!(picked.id, Some(2));

        // Closer record with romanized syncedLyrics AND a native lyricsfile keeps its lead.
        let mut with_word_file = rec(1, "Harbour", "Group", Some(200.0), pure_rom);
        with_word_file.lyricsfile = Some(
            "version: 1.0\nlines:\n\
- text: \"달빛 소포\"\n  start_ms: 1000\n  words:\n  - text: \"달빛\"\n    start_ms: 1000\n  - text: \"소포\"\n    start_ms: 1200\n\
- text: \"파란 바다\"\n  start_ms: 5000\n\
- text: \"하늘 구름\"\n  start_ms: 9000\n\
- text: \"바람 노래\"\n  start_ms: 13000\n\
- text: \"마음 사랑\"\n  start_ms: 17000\n\
- text: \"시간 별빛\"\n  start_ms: 21000\n"
                .into(),
        );
        let picked = best_match(
            vec![
                with_word_file,
                rec(2, "Harbour", "Group", Some(201.0), pure_nat),
            ],
            &q,
        )
        .unwrap();
        assert_eq!(picked.id, Some(1));

        // Non-Latin title: native record wins within slack even when timestamps differ.
        let q_jp = Query {
            title: "青い小包".into(),
            artist: "Artist".into(),
            album: None,
            duration: Some(Duration::from_secs(200)),
        };
        let picked = best_match(
            vec![
                rec(
                    1,
                    "青い小包",
                    "Artist",
                    Some(200.0),
                    "[00:02.00]Aoi kozutsumi",
                ),
                rec(2, "青い小包", "Artist", Some(202.0), "[00:04.00]青い小包"),
            ],
            &q_jp,
        )
        .unwrap();
        assert_eq!(picked.id, Some(2));

        // Control: an English song must NOT be displaced by an unrelated non-Latin translation.
        let english = "\
[00:01.00]Placeholder morning over the harbour
[00:05.00]Every light along the water
[00:09.00]Keep the window open tonight
[00:13.00]Paper boats are drifting slowly
[00:17.00]Nobody counts the hours here
[00:21.00]Sing it back across the river";
        let picked = best_match(
            vec![
                rec(1, "Harbour", "Group", Some(200.0), english),
                rec(2, "Harbour", "Group", Some(201.0), pure_nat),
            ],
            &q,
        )
        .unwrap();
        assert_eq!(picked.id, Some(1));

        // Control: an unknown-length native record with unrelated timing does not beat a known-length one.
        let picked = best_match(
            vec![
                rec(
                    1,
                    "青い小包",
                    "Artist",
                    Some(200.0),
                    "[00:02.00]Aoi kozutsumi",
                ),
                rec(2, "青い小包", "Artist", None, "[00:20.00]青い小包"),
            ],
            &q_jp,
        )
        .unwrap();
        assert_eq!(picked.id, Some(1));
    }

    #[test]
    fn stray_letter_or_partial_romanization_does_not_beat_a_more_native_sheet() {
        let rec = |id, title: &str, artist: &str, duration, synced: &str| Record {
            id: Some(id),
            track_name: Some(title.into()),
            artist_name: Some(artist.into()),
            duration,
            synced_lyrics: Some(synced.into()),
            ..Record::default()
        };
        let q = Query {
            title: "Harbour".into(),
            artist: "Group".into(),
            album: None,
            duration: Some(Duration::from_secs(200)),
        };
        let pure_rom = "\
[00:01.00]dalbit sopo
[00:05.00]paran bada
[00:09.00]haneul gureum
[00:13.00]baram norae
[00:17.00]maeum sarang
[00:21.00]sigan byeolbit";
        let stray_rom = "\
[00:01.00]dalbit sopo (달)
[00:05.00]paran bada
[00:09.00]haneul gureum
[00:13.00]baram norae
[00:17.00]maeum sarang
[00:21.00]sigan byeolbit";
        let partly_rom = "\
[00:01.00]달빛 소포
[00:05.00]paran bada
[00:09.00]haneul gureum
[00:13.00]baram norae
[00:17.00]maeum sarang
[00:21.00]sigan byeolbit";
        let half_rom = "\
[00:01.00]달빛 소포
[00:05.00]파란 바다
[00:09.00]하늘 구름
[00:13.00]baram norae
[00:17.00]maeum sarang
[00:21.00]sigan byeolbit";
        let pure_nat = "\
[00:01.00]달빛 소포
[00:05.00]파란 바다
[00:09.00]하늘 구름
[00:13.00]바람 노래
[00:17.00]마음 사랑
[00:21.00]시간 별빛";

        // A single stray native letter does not make a sheet native over a closer romanized one.
        let picked = best_match(
            vec![
                rec(1, "Harbour", "Group", Some(200.0), pure_rom),
                rec(2, "Harbour", "Group", Some(201.0), stray_rom),
            ],
            &q,
        )
        .unwrap();
        assert_eq!(picked.id, Some(1));

        // A fully native sheet beats a closer romanized one with a stray letter or partial native text.
        for (label, weaker) in [
            ("stray", stray_rom),
            ("partly", partly_rom),
            ("half", half_rom),
        ] {
            let picked = best_match(
                vec![
                    rec(1, "Harbour", "Group", Some(200.0), weaker),
                    rec(2, "Harbour", "Group", Some(201.0), pure_nat),
                ],
                &q,
            )
            .unwrap();
            assert_eq!(picked.id, Some(2), "{label}");
        }

        // Matching starts and a few intact lines cannot vouch for a different verse.
        let unrelated = half_rom.replace("baram norae", "another story");
        let picked = best_match(
            vec![
                rec(1, "Harbour", "Group", Some(200.0), &unrelated),
                rec(2, "Harbour", "Group", Some(201.0), pure_nat),
            ],
            &q,
        )
        .unwrap();
        assert_eq!(picked.id, Some(1));

        // Two fully native sheets: more lines do not override the closer duration.
        let native_query = Query {
            title: "항구".into(),
            ..q
        };
        for more in [
            "[00:25.00]달빛",
            "[00:25.00]달빛 소포\n[00:29.00]파란 바다 하늘",
        ] {
            let longer = format!("{pure_nat}\n{more}");
            let picked = best_match(
                vec![
                    rec(1, "항구", "Group", Some(200.0), pure_nat),
                    rec(2, "항구", "Group", Some(202.5), &longer),
                ],
                &native_query,
            )
            .unwrap();
            assert_eq!(picked.id, Some(1), "{more}");
        }
    }

    proptest! {
        /// Lines are timed as themselves when there are enough of them to tell (whatever
        /// their text), and the check never panics.
        #[test]
        fn any_lines_should_be_timed_as_themselves_once_there_are_enough(
            lines in prop::collection::vec((0u64..300_000, ".{0,30}"), 0..40),
        ) {
            let lines: Vec<Line> = lines
                .into_iter()
                .map(|(ms, text)| Line { start: Duration::from_millis(ms), text })
                .collect();
            let worded = lines
                .iter()
                .filter(|l| l.text.chars().any(char::is_alphanumeric))
                .count();
            prop_assert_eq!(same_timing(&lines, &lines), worded >= MIN_TIMED_LINES);
        }

        /// The same lines a little sooner or later (under `SAME_START`) are timed alike; moved
        /// further everywhere, or stretched as another cut of the song is, they aren't.
        #[test]
        fn lines_moved_past_the_slack_should_not_be_timed_alike(
            gaps in prop::collection::vec(1_000u64..8_000, MIN_TIMED_LINES..40),
            near in -350i64..=350,
            far in 351i64..20_000,
            sooner in any::<bool>(),
            stretch in 1.03f64..1.10,
            lead in 1_000f64..3_000.0,
        ) {
            let mut at = 0;
            let lines: Vec<Line> = gaps
                .iter()
                .enumerate()
                .map(|(i, gap)| {
                    at += gap;
                    Line { start: Duration::from_millis(at), text: format!("Line {i} of words") }
                })
                .collect();
            let moved = |to: &dyn Fn(f64) -> f64| -> Vec<Line> {
                lines
                    .iter()
                    .map(|l| Line {
                        start: Duration::from_millis(to(l.start.as_millis() as f64).max(0.0) as u64),
                        text: l.text.clone(),
                    })
                    .collect()
            };
            let far = if sooner { -far } else { far };
            prop_assert!(same_timing(&lines, &moved(&|ms| ms + near as f64)));
            prop_assert!(!same_timing(&lines, &moved(&|ms| ms + far as f64)));
            prop_assert!(!same_timing(&lines, &moved(&|ms| ms * stretch + lead)));
        }

        /// Every supported guest marker strips the guest credit so the titled song matches its
        /// bare title, both ways; `ft ` without its dot only in brackets.
        #[test]
        fn guest_credits_in_title_should_match_the_bare_title(
            base in "[A-Za-z][a-z]{1,6}( [A-Za-z][a-z]{1,6}){0,2}",
            guest in "[A-Za-z][a-z]{1,6}",
            marker in prop_oneof![
                Just("feat."),
                Just("feat "),
                Just("ft."),
                Just("ft "),
                Just("featuring "),
            ],
            style in 0u8..3,
        ) {
            let with_guest = match style {
                0 => format!("{base} ({marker}{guest})"),
                1 => format!("{base} [{marker}{guest}]"),
                _ => format!("{base} {marker}{guest}"),
            };
            // A bare trailing credit after a title already ending in a bare marker word ("aa Ft feat. X")
            // is inherently ambiguous for any bare-marker stripper.
            let base_has_marker_word = base
                .split_whitespace()
                .skip(1)
                .any(|w| matches!(w.to_ascii_lowercase().as_str(), "ft" | "feat" | "featuring"));
            prop_assume!(style < 2 || (marker != "ft " && !base_has_marker_word));
            prop_assert!(same_title(&with_guest, &base), "{with_guest:?} vs {base:?}");
            prop_assert!(same_title(&base, &with_guest), "{base:?} vs {with_guest:?}");
        }

        /// `first_line` and `has_lyrics` read the text as `lyrics` would, without parsing it.
        #[test]
        fn the_quick_reads_agree_with_lyrics(
            synced in proptest::option::of(crate::lrc::tests::lrc_like()),
            plain in proptest::option::of(prop_oneof![
                Just(" \n \r\n".to_string()),
                ".{0,12}( *\\r?\\n *.{0,12}){0,3}",
            ]),
            instrumental in proptest::option::of(any::<bool>()),
        ) {
            let r = Record {
                synced_lyrics: synced,
                plain_lyrics: plain,
                instrumental,
                ..Record::default()
            };
            let lyrics = r.lyrics();
            prop_assert_eq!(r.has_lyrics(), lyrics.is_some());
            prop_assert_eq!(r.synced(), matches!(lyrics, Some(Lyrics::Synced(_))));
            let first = lyrics.and_then(|l| match l {
                Lyrics::Synced(lines) => lines.into_iter().map(|l| l.text).find(|t| !t.is_empty()),
                Lyrics::Plain(text) => {
                    text.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_string)
                }
            });
            prop_assert_eq!(r.first_line(), first);
        }
    }
}
