//! Group two phrases only when both the words and their reading can turn together.
use super::place::{Block, Kind, Layout, Rows};
use super::song::{self, Verse, Words};
use rune::TextStyle;

impl Layout {
    pub fn phrases(&mut self, song: &Words, width: f32) {
        let mut delta = 0.;
        let mut previous = (0., 0.);
        for block in &mut self.blocks {
            if block.kind == Kind::Outro {
                (block.y, block.h) = previous;
                continue;
            }
            block.y += delta;
            if let Kind::Line(i) = block.kind
                && block.words.list.len() == 2
            {
                let verse = &song.verses[i];
                if verse.script != song::Script::Latin && verse.parts.len() > 1 {
                    block.cut = block.phrase(verse, width);
                    if block.cut.is_some() {
                        let end = block
                            .translated
                            .as_ref()
                            .map(Rows::end)
                            .or_else(|| block.romanized.as_ref().map(|r| r.end() + r.size * 0.35))
                            .unwrap_or_else(|| block.words.end());
                        let h = end + block.words.y;
                        delta += h - block.h;
                        block.h = h;
                    }
                }
            }
            self.opens |=
                block.cut.is_some() || block.romanized.is_some() || block.translated.is_some();
            previous = (block.y, block.h);
        }
        self.total += delta;
    }

    /// Keep the measured rows for free scrolling. Only their visible extent
    /// changes when the next voice takes over.
    pub fn compose(&mut self, focus: Option<usize>) {
        if self.focus == focus {
            return;
        }
        self.focus = focus;
        if !self.opens {
            return;
        }
        let mut delta = 0.;
        let mut previous = (0., 0.);
        for b in &mut self.blocks {
            if b.kind == Kind::Outro {
                (b.y, b.h) = previous;
                continue;
            }
            b.y += delta;
            let Kind::Line(i) = b.kind else { continue };
            if b.words.list.is_empty() {
                continue;
            }
            b.showing = match focus {
                None => [true, true],
                Some(n) => [i == n || i == n + 1, i == n],
            };
            b.rolling = b.cut.is_some() && focus == Some(i);
            let mut end = b.words.end();
            if b.showing[0]
                && let Some(ro) = &b.romanized
            {
                end = ro.end() + ro.size * 0.35;
            }
            if b.showing[1]
                && let Some(tr) = &b.translated
            {
                end = tr.end();
            }
            let h = end + b.words.y - b.shift();
            delta += h - b.h;
            b.h = h;
            previous = (b.y, h);
        }
        self.total += delta;
    }
}

impl Block {
    fn phrase(&mut self, verse: &Verse, width: f32) -> Option<f64> {
        if self.romanized.is_some() && verse.reading.is_empty() {
            return None;
        }
        let style = song::face(self.words.size, true, verse.script);
        let text = &verse.words.text;
        let end = verse.parts.last()?.end;
        let mut best = f32::INFINITY;
        let mut split = None;
        for (i, pair) in verse.parts.windows(2).enumerate() {
            let at = pair[1].start;
            if at - verse.start < 1300. || end - at < 1300. {
                continue;
            }
            let gap = (at - pair[0].end).clamp(0., 350.) as f32;
            let byte = pair[1].bytes.start;
            let edge = |s: &str, i: usize| {
                s[..i].ends_with(char::is_whitespace) || s[i..].starts_with(char::is_whitespace)
            };
            let boundary = edge(text, byte)
                || text[..byte].ends_with(['、', '。', '！', '？', ',', ';', '!', '?']);
            let reading = if let Some(ro) = &self.romanized {
                let latin = &verse.romanized.as_ref()?.text;
                let cut = verse.reading[i + 1].bytes.start;
                if !boundary && gap < 120. && !edge(latin, cut) {
                    continue;
                }
                let Some(rows) =
                    measure(latin, cut, song::romanized(ro.size), width - 1.4 * ro.size)
                else {
                    continue;
                };
                Some(rows)
            } else {
                None
            };
            let Some(rows) = measure(text, byte, style, width) else {
                continue;
            };
            let score =
                (rows[0] - rows[1]).abs() * 0.5 - style.size * (gap * 0.003 + f32::from(boundary));
            if score < best {
                split = Some((at, byte, rows, i + 1, reading));
                best = score;
            }
        }
        let (at, byte, rows, i, reading) = split?;
        divide(&mut self.words, text, byte, rows);
        if let Some((ro, wide)) = self.romanized.as_mut().zip(reading) {
            divide(
                ro,
                &verse.romanized.as_ref()?.text,
                verse.reading[i].bytes.start,
                wide,
            );
            let by = ro.end() + ro.size * 0.35;
            if let Some(tr) = &mut self.translated {
                tr.y = by + tr.size * 0.39;
            }
        }
        Some(at)
    }
}

fn measure(text: &str, at: usize, style: TextStyle, room: f32) -> Option<[f32; 2]> {
    let widths =
        [&text[..at], &text[at..]].map(|s| rune::text::advance(s.trim(), style).ceil() + 1.);
    widths
        .iter()
        .all(|w| *w > 1. && *w <= room)
        .then_some(widths)
}

fn divide(rows: &mut Rows, text: &str, at: usize, wide: [f32; 2]) {
    rows.list = vec![
        0..text[..at].trim_end().len(),
        text.len() - text[at..].trim_start().len()..text.len(),
    ];
    rows.wide = wide.to_vec();
}
