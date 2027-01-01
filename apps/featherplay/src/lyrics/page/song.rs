//! The words of one song as the page needs them: times on the song's clock in
//! milliseconds, and the width of every piece in em, measured once.
use std::ops::Range;
use std::time::Duration;

use featherplay_lyrics::{Line, Part, tap::Timing};
use rune::{Family, TextStyle};

use super::breaks::{self, Atom};
use super::plan::{Item, Stop, What, plan};

/// Silence this long gets three dots, and a line's end this much time first.
const GAP: f64 = 10_000.;
const AFTER: f64 = 800.;
/// How long a line is sung when the lyrics don't tell.
pub(super) const SUNG: f64 = 6000.;

/// Widths are measured at this size and scaled.
const MEASURE: f32 = 100.;
const TRACKING: f32 = -0.014;

pub(super) struct Piece {
    pub bytes: Range<usize>,
    pub start: f64,
    pub end: f64,
}

/// Text that may break into rows, with its widths.
pub(super) struct Flow {
    pub text: String,
    atoms: Vec<Atom>,
    space: f32,
}

impl Flow {
    fn new(
        text: String,
        parts: impl Iterator<Item = Range<usize>>,
        style: impl Fn(f32) -> TextStyle,
    ) -> Self {
        let width = |s: &str| rune::text::advance(s, style(MEASURE)) / MEASURE;
        let atoms = breaks::atoms(&text, parts, width);
        Self {
            text,
            atoms,
            space: width("n n") - width("nn"),
        }
    }

    /// `width` in points at `size`. A hair is kept free for rounding.
    pub fn rows(&self, width: f32, size: f32) -> Vec<Range<usize>> {
        breaks::rows(&self.text, &self.atoms, self.space, (width - 0.5) / size)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Script {
    Latin,
    Cjk,
    /// Arabic and Hebrew, from the right.
    Right,
}

impl Script {
    pub fn of(text: &str) -> Self {
        if text
            .chars()
            .any(|c| matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{feff}'))
        {
            Self::Right
        } else if text.chars().any(|c| {
            breaks::is_cjk(c) || matches!(c, '\u{1100}'..='\u{11ff}' | '\u{ac00}'..='\u{d7af}')
        }) {
            Self::Cjk
        } else {
            Self::Latin
        }
    }

    /// The size beside Latin letters, and the line height of that size.
    pub fn size(self, timed: bool) -> (f32, f32) {
        match self {
            Self::Cjk => (0.94, if timed { 1.34 } else { 1.4 }),
            Self::Right => (1., 1.42),
            Self::Latin => (1., if timed { 1.2 } else { 1.4 }),
        }
    }
}

pub(super) fn face(size: f32, timed: bool, script: Script) -> TextStyle {
    TextStyle::new(size, if timed { 650. } else { 600. })
        // The kana of Windows' other Japanese face are set too wide for a title.
        .family(Family::Named(if script == Script::Cjk && cfg!(windows) {
            "Manrope, Yu Gothic UI, Malgun Gothic"
        } else {
            "Manrope"
        }))
        .tracking(if script == Script::Cjk {
            0.
        } else {
            TRACKING * size
        })
}

pub(super) fn romanized(size: f32) -> TextStyle {
    TextStyle::new(size, 600.).family(Family::Named("Manrope"))
}

pub(super) fn translated(size: f32) -> TextStyle {
    crate::ui::font(size, 600.).tracking(-0.012 * size)
}

pub(crate) fn additions(em: f32, compact: bool) -> [TextStyle; 2] {
    if compact {
        // Up next, the mini player and the desktop strip use a tighter stack.
        let reading = (em * 0.58).max(14.).min(em * 0.85).max(13.);
        let meaning = (em * 0.48).max(13.).min(reading - 1.);
        return [romanized(reading), translated(meaning)];
    }
    [
        romanized((em * 0.42).max(14.)),
        translated((em * 0.56).max(16.)),
    ]
}

pub(super) struct Verse {
    /// Which of the lyrics' lines it is, the blank ones counted.
    pub line: usize,
    /// Empty between verses of plain lyrics.
    pub words: Flow,
    pub script: Script,
    pub answer: bool,
    pub start: f64,
    /// When the voice ends, if the lyrics tell.
    pub end: Option<f64>,
    pub parts: Vec<Piece>,
    pub reading: Vec<Piece>,
    pub romanized: Option<Flow>,
    pub translated: Option<Flow>,
}

pub(super) struct Pause {
    pub start: f64,
    pub end: f64,
    /// The line after it. The last one ends with the song.
    pub before: Option<usize>,
}

impl Pause {
    /// When its last dot is full.
    pub fn full(&self) -> f64 {
        self.end - 300.
    }
}

/// A line on the song clock. Measuring and wrapping belong to each view.
struct Cue {
    line: usize,
    start: f64,
    end: Option<f64>,
    parts: Vec<Piece>,
}

struct Timed {
    verses: Vec<Cue>,
    gaps: Vec<Pause>,
    out: f64,
}

impl Timed {
    fn new(lines: &[Line], parts: &[Vec<Part>], timing: Timing, length: Option<Duration>) -> Self {
        // Timing rounds to whole milliseconds. Keep an exact ten-second
        // gap on the threshold, including after an offset.
        let ms = |t| timing.to_song(t).as_millis() as f64;
        let mut verses: Vec<Cue> = Vec::with_capacity(lines.len());
        for (i, line) in lines.iter().enumerate() {
            let text = line.text.trim();
            let start = ms(line.start);
            if text.is_empty() {
                // A stamped blank line tells when the voice ends.
                if let Some(last) = verses.last_mut() {
                    last.end.get_or_insert(start);
                }
                continue;
            }
            let mut from = 0;
            let pieces: Vec<_> = parts
                .get(i)
                .into_iter()
                .flatten()
                .filter_map(|part| {
                    let word = part.text.trim();
                    let at = from + text[from..].find(word).filter(|_| !word.is_empty())?;
                    from = at + word.len();
                    Some(Piece {
                        bytes: at..from,
                        start: ms(part.start),
                        end: ms(part.end),
                    })
                })
                .collect();
            let end = voiced(start, &pieces, lines.get(i + 1).map(|next| ms(next.start)));
            verses.push(Cue {
                line: i,
                start,
                end,
                parts: pieces,
            });
        }
        let mut gaps = Vec::new();
        let mut out = f64::INFINITY;
        let gap = |from: f64, end: f64, before| {
            (end - from >= GAP).then_some(Pause {
                start: if from > 0. { from + AFTER } else { 0. },
                end,
                before,
            })
        };
        let mut free = 0_f64;
        for (i, verse) in verses.iter().enumerate() {
            gaps.extend(gap(free, verse.start, Some(i)));
            // A guess never reaches past the next line. Only words may, if their
            // ends are known.
            let next = verses.get(i + 1).map_or(f64::INFINITY, |v| v.start);
            let guess = (verse.start + SUNG).min(next);
            free = free.max(verse.end.unwrap_or(guess));
        }
        if !verses.is_empty() {
            let length = length.map(|length| length.as_secs_f64() * 1000.);
            gaps.extend(length.and_then(|end| gap(free, end, None)));
            out = free + AFTER;
        }
        Self { verses, gaps, out }
    }
}

/// A blank stamp already ends a line. Where there is none, the song's
/// breaks and final release are also cues for Discord and the side panel.
/// Use the stamp so a reading on the same beat shares the original's end.
pub(in crate::lyrics) fn endings(
    lines: &[Line],
    parts: &[Vec<Part>],
    timing: Timing,
) -> Vec<(Duration, u64)> {
    let timed = Timed::new(lines, parts, timing, None);
    let at = |before: usize, end: f64| {
        let verse = timed.verses.get(before.checked_sub(1)?)?;
        Some((lines[verse.line].start, end.round() as u64))
    };
    timed
        .gaps
        .iter()
        .filter_map(|gap| at(gap.before?, gap.start))
        .chain(at(timed.verses.len(), timed.out))
        .collect()
}

/// The side list includes blanks and addresses lines by their source index.
/// The page drops blanks and counts only the verses it laid out.
pub(in crate::lyrics) fn side_plan(
    lines: &[Line],
    parts: &[Vec<Part>],
    timing: Timing,
    length: Option<Duration>,
    speed: f64,
    voice: impl FnMut(usize) -> bool,
) -> Vec<Stop> {
    let timed = Timed::new(lines, parts, timing, length);
    let cues = timed
        .verses
        .iter()
        .map(|v| (v.line, v.start, v.end.filter(|_| !v.parts.is_empty())));
    schedule(cues, &timed.gaps, timed.out, speed, voice)
}

/// One song's words. Give a new one with the same `key` when only the timing or
/// the added lines change: the page then stays where it is.
pub(crate) struct Words {
    pub(super) key: String,
    pub(super) verses: Vec<Verse>,
    pub(super) gaps: Vec<Pause>,
    /// When the last line goes out, if no break does it.
    out: f64,
    pub(super) timed: bool,
    pub(super) language: Option<&'static str>,
    pub(super) foot: bool,
}

impl Words {
    /// `length` is the song's own.
    pub(crate) fn new(
        key: &str,
        lines: &[Line],
        parts: &[Vec<Part>],
        timing: Timing,
        length: Option<Duration>,
    ) -> Self {
        let timed = Timed::new(lines, parts, timing, length);
        let verses = timed
            .verses
            .into_iter()
            .map(|v| {
                Verse::new(
                    v.line,
                    lines[v.line].text.trim(),
                    v.start,
                    v.end,
                    v.parts,
                    true,
                )
            })
            .collect();
        let mut words = Self::of(key, verses);
        words.timed = true;
        words.gaps = timed.gaps;
        words.out = timed.out;
        words
    }

    /// Lyrics without times.
    pub(crate) fn plain(key: &str, lines: &[String]) -> Self {
        let verse =
            |(i, line): (usize, &String)| Verse::new(i, line.trim(), 0., None, Vec::new(), false);
        Self::of(key, lines.iter().enumerate().map(verse).collect())
    }

    fn of(key: &str, verses: Vec<Verse>) -> Self {
        let has = |range: std::ops::RangeInclusive<char>| {
            verses
                .iter()
                .any(|v| v.words.text.chars().any(|c| range.contains(&c)))
        };
        let language = if has('\u{3040}'..='\u{30ff}') {
            Some("ja")
        } else if has('\u{ac00}'..='\u{d7af}') {
            Some("ko")
        } else {
            None
        };
        Self {
            key: key.to_owned(),
            verses,
            gaps: Vec::new(),
            out: f64::INFINITY,
            timed: false,
            language,
            foot: false,
        }
    }

    pub(crate) fn with_answers(mut self, answers: &[bool]) -> Self {
        for verse in &mut self.verses {
            verse.answer = answers.get(verse.line).copied().unwrap_or_default();
        }
        self
    }

    /// What stands under the lines, by the lyrics' own count of them.
    pub(crate) fn with_added(mut self, latin: &[Option<String>], other: &[Option<String>]) -> Self {
        let of = |rows: &[Option<String>], i: usize| rows.get(i).cloned().flatten();
        for verse in &mut self.verses {
            // A syllable at the end of a row must not lose its hyphen's other half.
            let line = of(latin, verse.line).map(|l| l.replace('-', "\u{2011}"));
            verse.reading = line
                .as_deref()
                .map_or_else(Vec::new, |text| verse.match_reading(text));
            verse.romanized = line.map(|l| Flow::new(l, std::iter::empty(), romanized));
            let line = of(other, verse.line);
            verse.translated = line.map(|l| Flow::new(l, std::iter::empty(), translated));
        }
        self
    }

    /// Whether something stands after the last line.
    pub(crate) fn with_foot(mut self, foot: bool) -> Self {
        self.foot = foot;
        self
    }

    /// Whether only what stands under the lines can differ, or their times.
    pub(super) fn same_lines(&self, other: &Self) -> bool {
        let mut pairs = self.verses.iter().zip(&other.verses);
        self.verses.len() == other.verses.len() && pairs.all(|(a, b)| a.words.text == b.words.text)
    }

    /// The gap before a line, if there is one.
    pub(super) fn gap_before(&self, i: usize) -> Option<usize> {
        self.gaps.iter().position(|gap| gap.before == Some(i))
    }

    /// The break after the last line, if there is one.
    pub(super) fn outro(&self) -> Option<usize> {
        self.gaps.iter().position(|gap| gap.before.is_none())
    }

    /// In milliseconds of listening at `speed`.
    pub(super) fn plan(&self, speed: f64) -> Vec<Stop> {
        if !self.timed {
            return Vec::new();
        }
        let cues = self
            .verses
            .iter()
            .enumerate()
            .map(|(i, v)| (i, v.start, v.end.filter(|_| !v.parts.is_empty())));
        schedule(cues, &self.gaps, self.out, speed, |_| true)
    }
}

fn schedule(
    cues: impl ExactSizeIterator<Item = (usize, f64, Option<f64>)>,
    gaps: &[Pause],
    out: f64,
    speed: f64,
    mut voice: impl FnMut(usize) -> bool,
) -> Vec<Stop> {
    let mut items = Vec::with_capacity(cues.len() + gaps.len());
    let mut pauses = gaps.iter().enumerate().peekable();
    let gap = |(i, pause): (usize, &Pause)| Item {
        what: What::Gap(i),
        start: pause.start / speed,
        end: None,
    };
    for (i, (line, start, end)) in cues.enumerate() {
        items.extend(pauses.next_if(|(_, p)| p.before == Some(i)).map(gap));
        if !voice(line) {
            continue;
        }
        items.push(Item {
            what: What::Line(line),
            start: start / speed,
            end: end.map(|end| end / speed),
        });
    }
    items.extend(pauses.map(gap));
    let by_word = items.iter().any(|item| item.end.is_some());
    let mut stops = plan(&items, by_word);
    if let Some(last) = stops.last_mut()
        && matches!(last.what, What::Line(_))
    {
        last.leave = last.leave.min(out / speed);
    }
    stops
}

/// When the voice ends by the words' own times. A last word that is held through
/// a whole break, up to the `next` stamp, only lacks an end: that is a guess.
fn voiced(start: f64, parts: &[Piece], next: Option<f64>) -> Option<f64> {
    let last =
        (parts.iter()).max_by(|a, b| a.end.total_cmp(&b.end).then(a.start.total_cmp(&b.start)))?;
    Some(if next == Some(last.end) && last.end - last.start >= GAP {
        (last.start + 1000.).max(start + SUNG).min(last.end)
    } else {
        last.end.max(start)
    })
}

impl Verse {
    fn match_reading(&self, text: &str) -> Vec<Piece> {
        if self.parts.len() < 2 {
            return Vec::new();
        }
        let parts: Vec<_> = self
            .parts
            .iter()
            .map(|p| &self.words.text[p.bytes.clone()])
            .collect();
        let Some(spans) = featherplay_lyrics::parallel::pronunciation(&parts, text) else {
            return Vec::new();
        };
        spans
            .into_iter()
            .zip(&self.parts)
            .map(|(bytes, p)| Piece {
                bytes,
                start: p.start,
                end: p.end,
            })
            .collect()
    }

    fn new(
        line: usize,
        text: &str,
        start: f64,
        end: Option<f64>,
        parts: Vec<Piece>,
        timed: bool,
    ) -> Self {
        let script = Script::of(text);
        let words = Flow::new(
            text.to_owned(),
            parts.iter().map(|p| p.bytes.clone()),
            |size| face(size, timed, script),
        );
        Self {
            line,
            words,
            script,
            answer: false,
            start,
            end,
            parts,
            reading: Vec::new(),
            romanized: None,
            translated: None,
        }
    }
}
