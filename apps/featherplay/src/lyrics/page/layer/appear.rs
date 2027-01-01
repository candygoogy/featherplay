//! How the line currently being sung opens and passes to the next phrase.
use super::{Kind, Layer, Set, Stage, song, word};
use crate::lyrics::Act;
use crate::scene::smooth;

impl Layer {
    pub fn compose(&mut self, stage: &Stage, clock: f64, follow: bool, jump: bool) -> bool {
        if self.body.words().is_none_or(|w| !w.timed) {
            return false;
        }
        let left = self.settles.value();
        let animate = !(jump || stage.reduced);
        let mut changed = false;
        for set in &mut self.sets {
            let focus = (follow && stage.act != Act::Tap && !set.place.row && !set.place.middle)
                .then_some(self.lit.lead.unwrap_or(0));
            if !set.layout.opens {
                // A late reading will need this anchor even before its first frame.
                set.layout.focus = focus;
                continue;
            }
            if set.layout.focus == focus {
                continue;
            }
            let anchor = set.reading().and_then(|kind| set.layout.find(kind));
            for (b, l) in set.layout.blocks.iter().zip(&mut set.lives) {
                l.shift = b.y + l.shift * left;
            }
            set.layout.compose(focus);
            let by = anchor.map_or(0., |i| set.layout.blocks[i].y - set.lives[i].shift);
            let before = set.y;
            set.push(by);
            let moved = (set.y - before) as f32;
            for (b, l) in set.layout.blocks.iter().zip(&mut set.lives) {
                l.shift = if animate { l.shift - b.y + moved } else { 0. };
                l.from = l.added.each_ref().map(|opacity| opacity.get());
                if let Some((by, at)) = &mut l.meaning {
                    *by = at.get()[1];
                }
            }
            set.sent = None;
            self.whole = false;
            changed = true;
        }
        if changed && animate {
            self.settles.jump(1.);
            self.settles
                .go(0., super::super::addition_pace(false), clock / 1000.);
        }
        changed
    }
}

impl Set {
    pub(super) fn pronunciation(&mut self, words: &song::Words, i: usize, n: usize) {
        if self.place.row {
            return;
        }
        let verse = &words.verses[i];
        let (Some(ro), Some(reading)) = (&self.layout.blocks[n].romanized, &verse.romanized) else {
            return;
        };
        let end = verse
            .end
            .or_else(|| words.verses.get(i + 1).map(|v| v.start))
            .unwrap_or(verse.start + song::SUNG);
        let whole = [song::Piece {
            bytes: 0..reading.text.len(),
            start: verse.start,
            end,
        }];
        let segments = if verse.reading.is_empty() {
            &whole[..]
        } else {
            &verse.reading
        };
        let rest = &self.lives[n].plate;
        self.readings.extend(word::light(
            i,
            (&reading.text, segments),
            ro,
            song::romanized(ro.size),
            rest,
            false,
        ));
    }

    pub(super) fn roll(&self, stage: &Stage) -> f64 {
        let Some(i) = self.layout.focus.filter(|_| self.layout.opens) else {
            return f64::INFINITY;
        };
        let Some(n) = self.layout.find(Kind::Line(i)) else {
            return f64::INFINITY;
        };
        let b = &self.layout.blocks[n];
        let Some(at) = b.cut else {
            return f64::INFINITY;
        };
        let remaining = (at - stage.position_ms) / stage.speed;
        let progress = if stage.reduced {
            f32::from(remaining <= 0.)
        } else {
            smooth((1. - remaining as f32 / 190.).clamp(0., 1.))
        };
        let lives = &self.lives[n];
        lives.roll[0].set([0., -progress * b.words.height]);
        if let Some(ro) = &b.romanized {
            lives.roll[1].set([0., -progress * ro.height]);
        }
        if remaining <= 0. {
            f64::INFINITY
        } else if stage.reduced {
            remaining + 0.5
        } else {
            (remaining - 190.).max(super::super::LIGHT)
        }
    }
}
