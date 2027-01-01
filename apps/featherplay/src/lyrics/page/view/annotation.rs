//! The pronunciation sits on a soft plate. Only the text inside travels.
use super::{Bind, El, Inks, Set, el, song, word};
use crate::lyrics::page::place::Rows;

pub(super) struct RowsUnder<'a> {
    pub set: &'a Set,
    pub n: usize,
    pub i: usize,
    pub verse: &'a song::Verse,
    pub bind: Bind,
    pub inks: &'a Inks,
    pub timed: bool,
    pub right: bool,
}

impl RowsUnder<'_> {
    pub fn draw(&self, mut group: El, leaving: [bool; 2]) -> El {
        let block = &self.set.layout.blocks[self.n];
        let lives = &self.set.lives[self.n];
        let add = |row: El, k: usize| {
            let there = &lives.added[k];
            if leaving[k] || there.get() < 1. {
                row.live_opacity(there)
            } else {
                row
            }
        };
        if block.showing[0]
            && let Some((ro, flow)) = block.romanized.as_ref().zip(self.verse.romanized.as_ref())
        {
            group = group.child(add(self.plate(ro, flow), 0));
        }
        if block.showing[1]
            && let Some((tr, flow)) = block
                .translated
                .as_ref()
                .zip(self.verse.translated.as_ref())
        {
            let rtl = song::Script::of(&flow.text) == song::Script::Right;
            let style = song::translated(tr.size);
            for (r, span) in tr.list.iter().enumerate() {
                let w = tr.wide[r];
                let row = word::row(&flow.text[span.clone()], style, [w, tr.height], rtl)
                    .absolute(self.left(w), tr.y + tr.height * r as f32 - block.shift())
                    .a11y_hidden();
                let row = add(self.bind.color(row, &lives.second[1]), 1);
                group = group.child(match &lives.meaning {
                    Some((_, at)) => self.bind.offset(row, at),
                    None => row,
                });
            }
        }
        group
    }

    fn left(&self, w: f32) -> f32 {
        let room = self.set.place.inner() - w;
        if self.set.place.middle && !self.verse.answer {
            room / 2.
        } else if self.right {
            room
        } else {
            0.
        }
    }

    fn plate(&self, ro: &Rows, flow: &song::Flow) -> El {
        let lives = &self.set.lives[self.n];
        let block = &self.set.layout.blocks[self.n];
        let em = if self.set.place.row { 0. } else { ro.size };
        let w = ro.wide.iter().copied().fold(0., f32::max);
        let width = w + em * 1.4;
        let h = if block.rolling {
            ro.height
        } else {
            ro.end() - ro.y
        };
        let y = ro.y
            - if block.rolling {
                block.words.height
            } else {
                0.
            };
        let mut plate = el()
            .absolute(self.left(width), y - em * 0.3)
            .size(width, h + em * 0.65);
        if em > 0. {
            plate = plate.radius(em * 0.67).fill(self.inks.voice.alpha(0.095));
        }
        let mut track = el().absolute(0., 0.).size(w, ro.end() - ro.y);
        for (r, span) in ro.list.iter().enumerate() {
            let size = [ro.wide[r], ro.height];
            let x = self.left(size[0]) - self.left(w);
            let line = el()
                .absolute(x, r as f32 * ro.height)
                .size(size[0], size[1]);
            let ink = if self.timed && em > 0. {
                &lives.reading[r]
            } else {
                &lives.second[0]
            };
            let letters = word::row(
                &flow.text[span.clone()],
                song::romanized(ro.size),
                size,
                false,
            )
            .a11y_hidden();
            let own = self.bind.color(letters.clone(), ink);
            let run = self
                .set
                .readings
                .iter()
                .find(|x| x.line == self.i && x.row == r);
            let row = if let Some(run) = run {
                run.paint(
                    line,
                    own,
                    letters,
                    ro.height,
                    [self.inks.voice, self.inks.ahead],
                )
            } else {
                line.child(own)
            };
            track = track.child(row);
        }
        let mut window = el().absolute(em * 0.7, em * 0.30).size(w, h);
        if block.rolling {
            track = track.live_offset(&lives.roll[1]);
            window = window.clip_y();
        }
        plate.child(window.child(track))
    }
}
