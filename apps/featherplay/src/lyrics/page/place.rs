//! Where the words lie: the size of the letters for a window, and every row's
//! place at that size.
use std::ops::Range;

use rune::TextStyle;

use super::song::{self, Flow, Words};

/// The height of the three dots, in em.
const DOTS: f32 = 2.;
const NOTE: f32 = 20. + 20.;
const FOOT: f32 = 26. + 20. + 8.;

/// A place for the words, in points of the layer they lie in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Place {
    pub window: [f32; 2],
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Free space at the left and the right, inside `w`.
    pub pads: [f32; 2],
    pub size: f32,
    /// Where the middle of the line that is sung stands, as a share of the height.
    pub hold: f32,
    /// The middle of its first row stands there instead. Then the rows over it
    /// end at the same height every time, and none is cut where they fade.
    pub row: bool,
    /// Where the first line's text begins at the start of the song, and where
    /// the last one's ends at its end: level with the cover beside them.
    pub ends: [f32; 2],
    /// Where the way back to the line stands when the line is above, and when it
    /// is below, in the same points as `y`.
    pub dock: [f32; 2],
    /// How far lines are out of focus: those near the voice, and the others.
    pub blur: [f32; 2],
    /// Every row in the middle, as when the words are alone.
    pub middle: bool,
    /// Only the line that is sung and the next one are there, all of both above
    /// this height.
    pub pair: Option<f32>,
}

/// How small a long line is set, for the next one to have room, and then for
/// itself.
const SHARES: [f32; 8] = [1., 0.9, 0.8, 0.7, 0.6, 0.5, 0.4, 0.3];
const LEAST: f32 = 0.6;

impl Place {
    pub(super) fn inner(&self) -> f32 {
        (self.w - self.pads[0] - self.pads[1]).max(1.)
    }

    /// How far words fade in at the top and out at the foot. The first
    /// line and the last one are clear of it.
    pub(super) fn fades(&self) -> [f32; 2] {
        if self.row {
            return [6., 12.];
        }
        let [first, last] = self.ends;
        [
            (first - self.size * 0.4).clamp(10., 130.),
            (self.h - last - FOOT).clamp(if self.window[0] < 800. { 32. } else { 72. }, 110.),
        ]
    }

    /// The top and the foot of what is said where there are no words. The rows
    /// under a last line that is sung further up are free then too.
    pub(crate) fn said(&self) -> [f32; 2] {
        let [first, last] = self.ends;
        let foot = if self.row {
            // Leave room for all five loading bars or the retry message
            // in the smaller mini player too.
            (self.h - FOOT - self.fades()[1])
                .max(first + 108.)
                .min(self.h)
        } else {
            last
        };
        [first, foot]
    }

    /// The top and the foot of what two lines alone may take.
    pub(in crate::lyrics) fn room(&self) -> Option<[f32; 2]> {
        self.pair.map(|foot| [self.fades()[0], foot])
    }

    /// Whether the same rows fit both.
    pub(super) fn same_rows(&self, other: &Self) -> bool {
        self.w == other.w
            && self.pads == other.pads
            && self.size == other.size
            && self.middle == other.middle
            && self.room() == other.room()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    /// Above lyrics that are not timed.
    Note,
    Line(usize),
    Gap(usize),
    /// The break after the last line. Only a pair shows it, in that line's place.
    Outro,
    Credit,
}

/// Rows of one text, from `y` in the block down.
#[derive(Debug, Default)]
pub(super) struct Rows {
    pub y: f32,
    pub size: f32,
    pub height: f32,
    pub list: Vec<Range<usize>>,
    /// How long each of them is, with a hair for rounding.
    pub wide: Vec<f32>,
}

impl Rows {
    pub(super) fn additions(
        verse: &song::Verse,
        [reading, meaning]: [bool; 2],
        em: f32,
        width: f32,
        end: f32,
        compact: bool,
    ) -> [Option<Self>; 2] {
        let [ro, tr] = song::additions(em, compact);
        let inside = if compact { 0. } else { ro.size * 0.7 };
        let y = end + if compact { em * 0.045 } else { ro.size * 0.74 };
        let latin = verse
            .romanized
            .as_ref()
            .filter(|_| reading)
            .map(|flow| Self::new(flow, y, (width - inside * 2.).max(1.), ro, 1.4));
        let top = if compact {
            latin.as_ref().map_or(end, Self::end) + em * 0.09
        } else {
            latin.as_ref().map_or(end, |r| r.end() + ro.size * 0.35) + tr.size * 0.39
        };
        let other = verse
            .translated
            .as_ref()
            .filter(|_| meaning)
            .map(|flow| Self::new(flow, top, width, tr, if compact { 1.4 } else { 1.31 }));
        [latin, other]
    }

    fn new(flow: &Flow, y: f32, width: f32, style: TextStyle, leading: f32) -> Self {
        let size = style.size;
        let list = flow.rows(width, size);
        let long = |row: &Range<usize>| rune::text::advance(&flow.text[row.clone()], style);
        Self {
            y,
            size,
            height: size * leading,
            wide: list.iter().map(|row| long(row).ceil() + 1.).collect(),
            list,
        }
    }

    pub fn end(&self) -> f32 {
        self.y + self.height * self.list.len() as f32
    }
}

/// The height of a line with its rows, and what is added to them.
type Set = (f32, Rows, [Option<Rows>; 2]);

#[derive(Debug)]
pub(super) struct Block {
    pub kind: Kind,
    pub y: f32,
    pub h: f32,
    pub words: Rows,
    pub romanized: Option<Rows>,
    pub translated: Option<Rows>,
    pub cut: Option<f64>,
    pub showing: [bool; 2],
    pub rolling: bool,
}

impl Block {
    pub fn voice_end(&self) -> f32 {
        if self.rolling {
            self.words.y + self.words.height
        } else {
            self.words.end()
        }
    }

    pub fn shift(&self) -> f32 {
        if self.rolling {
            self.words.height + self.romanized.as_ref().map_or(0., |r| r.height)
        } else {
            0.
        }
    }

    // Scale around the original text. Adding a translation below it must
    // not change the point the text grows from.
    pub fn pivot(&self) -> f32 {
        if self.words.list.is_empty() {
            self.h * 0.5
        } else {
            self.words.y + (self.voice_end() - self.words.y) * 0.5
        }
    }
}

/// Every row of a song in one place.
#[derive(Debug)]
pub(super) struct Layout {
    pub blocks: Vec<Block>,
    pub total: f32,
    pub focus: Option<usize>,
    /// A verse can change height when the voice moves to another line.
    pub opens: bool,
}

impl Layout {
    fn line(
        song: &Words,
        place: &Place,
        [romanized, translated]: [bool; 2],
        airy: bool,
        i: usize,
        share: f32,
    ) -> Set {
        let width = place.inner();

        let verse = &song.verses[i];
        let mut em = place.size * if song.timed { share } else { 0.9 };
        if airy && place.pair.is_some() {
            em = em.max(17.);
        }
        if verse.words.text.is_empty() {
            return (em * 0.8, Rows::default(), [None, None]);
        }
        let pad = em
            * match (song.timed, airy) {
                (false, true) => 0.32,
                (false, false) => 0.1,
                _ if place.middle => 0.3,
                (true, true) if place.row => 0.42,
                (true, _) => 0.4,
            };
        let (scale, leading) = verse.script.size(song.timed);
        let words = {
            let style = song::face(em * scale, song.timed, verse.script);
            Rows::new(&verse.words, pad, width, style, leading)
        };
        let added = Rows::additions(
            verse,
            [romanized, translated],
            em,
            width,
            words.end(),
            place.row,
        );
        let end = added.iter().flatten().next_back().unwrap_or(&words).end();
        (end + pad, words, added)
    }

    pub fn new(song: &Words, place: &Place, romanized: bool, translated: bool) -> Self {
        let airy = song.verses.iter().any(|v| {
            (romanized && v.romanized.is_some()) || (translated && v.translated.is_some())
        });
        let mut y = 0.;
        let mut blocks: Vec<Block> = Vec::with_capacity(song.verses.len() + 2);
        let mut add = |kind, h, words, romanized, translated| {
            blocks.push(Block {
                kind,
                y,
                h,
                words,
                romanized,
                translated,
                cut: None,
                showing: [true; 2],
                rolling: false,
            });
            y += h;
        };
        if !song.timed {
            add(Kind::Note, NOTE, Rows::default(), None, None);
        }
        let line = |i, share| Self::line(song, place, [romanized, translated], airy, i, share);
        let gap = |i: usize| song.gap_before(i).filter(|_| song.timed);
        let mut lines: Vec<Set> = (0..song.verses.len()).map(|i| line(i, 1.)).collect();
        if let Some([top, foot]) = place.room() {
            let tall: Vec<f32> = lines.iter().map(|line| line.0).collect();
            for i in 0..lines.len() {
                // What a line beside it leaves, and half of the room at the least.
                let leaves = |other: usize, below: usize| {
                    let dots = gap(below).map_or(0., |_| place.size * DOTS);
                    let room = foot - top - dots;
                    tall.get(other)
                        .map_or(f32::INFINITY, |h| (room - h).max(room / 2.))
                };
                let above = i.checked_sub(1).map_or(f32::INFINITY, |a| leaves(a, i));
                let below = if i + 1 < tall.len() {
                    leaves(i + 1, i + 1)
                } else {
                    f32::INFINITY
                };
                let most = above.min(below).min(foot - top);
                if tall[i] > most {
                    let set = |least: f32, most: f32| {
                        let shares = SHARES.into_iter().filter(|&share| share >= least);
                        shares.map(|share| line(i, share)).find(|l| l.0 <= most)
                    };
                    lines[i] = set(LEAST, most)
                        .or_else(|| set(0., foot - top))
                        .unwrap_or_else(|| {
                            // Even alone at the smallest size, the line and its additions
                            // don't fit. Keep the whole voice and follow its rows.
                            let (_, words, _) = line(i, SHARES[SHARES.len() - 1]);
                            (words.end() + words.y, words, [None, None])
                        });
                }
            }
        }
        for (i, (h, words, [ro, tr])) in lines.into_iter().enumerate() {
            if let Some(gap) = gap(i) {
                let mut h = place.size * DOTS;
                if i == 0 && !place.row && !place.middle {
                    h = h.min((place.ends[0] - words.y).max(place.size));
                }
                add(Kind::Gap(gap), h, Rows::default(), None, None);
            }
            add(Kind::Line(i), h, words, ro, tr);
        }
        if song.foot {
            add(Kind::Credit, FOOT, Rows::default(), None, None);
        }
        if song.outro().is_some()
            && let Some(last) = blocks.iter().rposition(|b| matches!(b.kind, Kind::Line(_)))
        {
            let block = Block {
                kind: Kind::Outro,
                y: blocks[last].y,
                h: blocks[last].h,
                words: Rows::default(),
                romanized: None,
                translated: None,
                cut: None,
                showing: [true; 2],
                rolling: false,
            };
            blocks.insert(last + 1, block);
        }
        Self::position(blocks, place, song, y)
    }

    fn position(mut blocks: Vec<Block>, place: &Place, song: &Words, y: f32) -> Self {
        let width = place.inner();
        let mut texts = blocks.iter().filter(|b| !b.words.list.is_empty());
        let (mut start, mut total) = (0., y);
        if let Some(first) = texts.next() {
            // The scroll stops at both ends, so the light walks down to where
            // it is read, and only then do the words move. The dots before the
            // first line and the credit after the last do not count.
            let last = texts.next_back().unwrap_or(first);
            // What stands above lyrics that are not timed does.
            let above = if song.timed {
                first.y + first.words.y
            } else {
                0.
            };
            let text = [above, last.y + last.h - last.words.y];
            start = (place.ends[0] - text[0]).max(0.);
            total = start + (text[1] + place.h - place.ends[1]).max(y);
        }
        for block in &mut blocks {
            block.y += start;
        }
        let mut layout = Self {
            total,
            blocks,
            focus: None,
            opens: false,
        };
        if song.timed && !place.row && !place.middle {
            layout.phrases(song, width);
        }
        layout
    }

    pub fn find(&self, kind: Kind) -> Option<usize> {
        self.blocks.iter().position(|b| b.kind == kind)
    }

    /// The scroll offset that centres a block on the usual anchor.
    pub fn centered(&self, block: usize, place: &Place) -> f32 {
        // The break after the last line stands in that one's place.
        let line = block - usize::from(self.blocks[block].kind == Kind::Outro);
        let block = &self.blocks[line];
        let middle = match &block.words {
            rows if place.row && !rows.list.is_empty() => rows.y + rows.height / 2.,
            _ if self.focus.is_some() => block.pivot(),
            _ => block.h / 2.,
        };
        (block.y + middle - place.h * place.hold)
            .round()
            .clamp(0., self.end(place.h))
    }

    pub fn offset(&self, block: usize, place: &Place) -> f64 {
        self.readable(block, place, self.centered(block, place), 0)
    }

    /// Keep the voice between the fades. The reading and translation may run
    /// below them. A pair has its own bounds for both lines together.
    pub fn readable(&self, n: usize, place: &Place, mut to: f32, row: usize) -> f64 {
        let block = &self.blocks[n];
        let words = &block.words;
        if !words.list.is_empty() {
            let [top, bottom] = place.fades();
            let foot = place.pair.unwrap_or(place.h - bottom);
            let first = block.y + words.y;
            let last = block.y + block.voice_end();
            // If the original itself is taller, show its beginning until the
            // voice reaches another row, keeping the last rows together.
            let fits = ((foot - top) / words.height).floor().max(1.) as usize;
            let skip = row
                .saturating_sub(fits / 2)
                .min(words.list.len().saturating_sub(fits));
            let start = first + skip as f32 * words.height;
            to = to.max((last - foot).ceil()).min((start - top).floor());
        }
        f64::from(to.clamp(0., self.end(place.h)))
    }

    pub fn end(&self, height: f32) -> f32 {
        (self.total - height).max(0.)
    }

    /// The blocks between two heights.
    pub fn between(&self, top: f32, bottom: f32) -> Range<usize> {
        let from = self.blocks.partition_point(|b| b.y + b.h <= top);
        let to = self.blocks.partition_point(|b| b.y < bottom);
        from..to.max(from)
    }
}
