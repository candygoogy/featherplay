//! A live clip reveals the sung colour without reflowing text.
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use featherplay_core::sync::LockExt;
use featherplay_lyrics::{Part, tap::Timing};
use rune::{Align, Color, Direction, El, Live, Span, Tx, WakeKey, col, el, text};

use crate::{State, state::Wake};

const SWEEP: WakeKey = WakeKey::new(u64::from_be_bytes(*b"lyr-word"));

#[derive(Default)]
pub(super) struct Sweep {
    rows: Mutex<Rows>,
}

#[derive(Default)]
struct Rows {
    revision: u64,
    masks: Vec<Mask>,
}

/// Carets in one shaped row, in the order the words are sung. Rune's primary
/// caret at a change of script belongs to the surrounding paragraph. For a
/// run going the other way, only its two outside carets exchange places.
pub(super) struct Carets<'a> {
    text: &'a str,
    style: rune::TextStyle,
    direction: Direction,
    opposite: Vec<Range<usize>>,
}

impl<'a> Carets<'a> {
    pub(super) fn new(text: &'a str, style: rune::TextStyle, direction: Direction) -> Self {
        let mut opposite = Vec::new();
        if direction.is_rtl() || !text.is_ascii() {
            let mut rest = text;
            let mut run: Option<Range<usize>> = None;
            while !rest.is_empty() {
                rest = rest.trim_start();
                let start = text.len() - rest.len();
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                let (word, more) = rest.split_at(end);
                rest = more;
                let other = match Direction::of(word) {
                    Some(dir) => dir != direction,
                    None => direction.is_rtl() && word.chars().any(char::is_numeric),
                };
                if other {
                    run.get_or_insert(start..start).end = start + end;
                } else if let Some(span) = run.take() {
                    opposite.push(span);
                }
            }
            opposite.extend(run);
        }
        Self {
            text,
            style,
            direction,
            opposite,
        }
    }

    pub(super) fn x(&self, byte: usize) -> f32 {
        let i = self.opposite.partition_point(|span| span.end < byte);
        let at = match self.opposite.get(i) {
            Some(span) if byte == span.start => span.end,
            Some(span) if byte == span.end => span.start,
            _ => byte,
        };
        let options = rune::text::RichLayoutOptions::default().direction(self.direction);
        rune::text::measure_byte_x_with(self.text, at, self.style, options)
    }
}

struct Edge {
    start: Duration,
    end: Duration,
    // The two carets in singing order. A word can run either way.
    from: f32,
    to: f32,
}

struct Piece {
    bytes: Range<usize>,
    start: Duration,
    end: Duration,
    remaining: Option<usize>,
}

impl Piece {
    // As a timed phrase wraps, divide its remaining time among the
    // remaining characters. Never rescan a long phrase for each row.
    fn through(&mut self, value: &str, until: usize) -> Duration {
        if until == self.bytes.end {
            return self.end;
        }
        let count = self
            .remaining
            .get_or_insert_with(|| value[self.bytes.clone()].chars().count());
        let done = value[self.bytes.start..until].chars().count();
        self.start += (self.end - self.start).mul_f64(done as f64 / *count as f64);
        self.bytes.start = until;
        *count -= done;
        self.start
    }
}

struct Mask {
    edges: Vec<Edge>,
    fill: Live<f32>,
    visible: Arc<AtomicBool>,
}

impl Mask {
    fn bounds(&self) -> (f32, f32) {
        (self.edges[0].from, self.edges.last().unwrap().to)
    }

    fn sample(&self, position: Duration) -> Option<Duration> {
        let n = self.edges.partition_point(|edge| edge.end <= position);
        let (from, to) = self.bounds();
        let x = if let Some(edge) = self.edges.get(n)
            && edge.start <= position
        {
            let fraction = (position - edge.start).div_duration_f32(edge.end - edge.start);
            edge.from + (edge.to - edge.from) * fraction
        } else if n > 0 {
            self.edges[n - 1].to
        } else {
            from
        };
        self.fill.set((x - from) / (to - from));
        self.edges
            .get(n)
            .map(|edge| edge.start.saturating_sub(position))
    }
}

impl Sweep {
    pub(super) fn clear(&self) {
        self.rows.lock_or_recover().masks.clear();
    }

    // A wrapped phrase may begin above the viewport. Sleep until its
    // first visible fragment is due, then continue at the display cadence.
    pub(super) fn sample(&self, position: Duration) -> Option<Duration> {
        self.rows
            .lock_or_recover()
            .masks
            .iter()
            .filter(|mask| mask.visible.load(Ordering::Relaxed))
            .filter_map(|mask| mask.sample(position))
            .min()
    }

    pub(super) fn highlight(
        &self,
        line: El,
        [ink, ahead]: [Color; 2],
        parts: &[Part],
        timing: Timing,
        position: Duration,
        wake: Option<Wake>,
    ) -> El {
        let mut rows = self.rows.lock_or_recover();
        rows.masks.clear();
        let line = line.color(ahead);
        let underline = crate::ui::look::underline_lyrics(ink, ahead);
        let Some(spec) = &line.text else { return line };
        let value = spec.content.as_str();
        let style = spec.style;
        let mut from = 0;
        let ranges = parts.iter().filter_map(|part| {
            let start = from + value[from..].find(&part.text)?;
            from = start + part.text.len();
            Some(Piece {
                bytes: start..from,
                start: timing.to_song(part.start),
                end: timing.to_song(part.end),
                remaining: None,
            })
        });
        let Some(wake) = wake else {
            let spans = ranges
                .filter(|part| part.start <= position)
                .map(|p| {
                    let span = Span::new(p.bytes.start, p.bytes.end).color(ink);
                    if underline { span.underline(ink) } else { span }
                })
                .collect::<Vec<_>>();
            return line.spans(spans);
        };
        // Keep the original text as the only layout and accessibility source.
        let key = "lyrics-sweep";
        let mut layer = col().key(key).child(line.clone().w_full());
        let Some([width, _]) = rune::memo::layout_size(key) else {
            return layer;
        };
        // A replaced observer needs a fresh visibility report even if the
        // incoming song puts its line at exactly the old coordinates.
        rows.revision = rows.revision.wrapping_add(1);
        let revision = rows.revision;
        let masks = &mut rows.masks;
        let mut ranges = ranges.peekable();
        let direction = Direction::of(value).unwrap_or_default();
        for row in rune::text::measure_line_metrics(value, style, Some(width)) {
            let bytes = row.range;
            let source = &value[bytes.clone()];
            // The caret is relative to the shaped row. Its ink is aligned in
            // the entire panel, at the right edge for an Arabic paragraph.
            let origin = if spec.align == Align::Center {
                (width - rune::text::advance(source.trim_end(), style)) * 0.5
            } else if direction.is_rtl() {
                width - rune::text::advance(source, style)
            } else {
                0.
            };
            let carets = Carets::new(source, style, direction);
            let x = |byte: usize| origin + carets.x(byte - bytes.start);
            let first = masks.len();
            let visible = Arc::new(AtomicBool::new(false));
            while let Some(piece) = ranges.peek_mut() {
                if piece.bytes.start >= bytes.end {
                    break;
                }
                let a = piece.bytes.start.max(bytes.start);
                let b = piece.bytes.end.min(bytes.end);
                if a < b {
                    let edge = Edge {
                        start: piece.start,
                        end: piece.through(value, b),
                        from: x(a),
                        to: x(b),
                    };
                    // Simultaneous words and changes of direction need their
                    // own clips. Spaces between consecutive words do not.
                    if masks.len() > first
                        && let Some(mask) = masks.last_mut()
                        && let Some(prev) = mask.edges.last()
                        && prev.end <= edge.start
                        && (prev.from < prev.to && prev.to <= edge.from && edge.from < edge.to
                            || prev.from > prev.to && prev.to >= edge.from && edge.from > edge.to)
                    {
                        mask.edges.push(edge);
                    } else if edge.from != edge.to {
                        masks.push(Mask {
                            fill: Live::new(0.),
                            edges: vec![edge],
                            visible: visible.clone(),
                        });
                    }
                }
                if piece.bytes.end > bytes.end {
                    break;
                }
                ranges.next();
            }
            if masks.len() == first {
                continue;
            }
            let wake = wake.clone();
            let mut overlay = el()
                .key(format!("lyrics-ink-{revision}-{}", bytes.start))
                .absolute(0., row.block_min)
                .size(width, row.line_height)
                .inert()
                .a11y_hidden()
                .on_visible_any(move |on, tx| {
                    visible.store(on, Ordering::Relaxed);
                    wake();
                    tx.live_only();
                });
            // Share the whole shaped line to preserve kerning and joins.
            let mut letters = text(source)
                .font(style)
                .color(ink)
                .dir(direction)
                .align(spec.align)
                .w(width);
            if underline {
                letters = letters.spans(vec![Span::new(0, source.len()).underline(ink)]);
            }
            for mask in &masks[first..] {
                mask.sample(position);
                let (from, to) = mask.bounds();
                let left = from.min(to);
                overlay = overlay.child(
                    el().absolute(left, 0.)
                        .size((to - from).abs(), row.line_height)
                        .clip_x()
                        .origin(f32::from(from > to), 0.5)
                        .live_w_frac(&mask.fill)
                        .child(letters.clone().absolute(-left, 0.)),
                );
            }
            layer = layer.child(overlay);
        }
        layer
    }
}

pub(crate) fn poll_sweep(s: &mut State, tx: &mut Tx) {
    let side = super::on_side(s);
    move_words(s, side, tx);
}

/// `side` says whether the panel beside the page shows them.
pub(super) fn move_words(s: &mut State, side: bool, tx: &mut Tx) {
    let l = &s.lyrics;
    let position = Duration::from_millis(s.position_ms);
    let timed = side
        && l.active(s.position_ms)
            .and_then(|i| l.sheet.as_ref()?.words.get(i))
            .is_some_and(|parts| !parts.is_empty());
    let next = timed.then(|| l.sweep.sample(position)).flatten();
    if let Some(wait) = next
        && let Some(p) = &s.player
        && p.audible
        && p.playing
        && !p.loading
        && p.current
            .as_ref()
            .and_then(|t| t.duration)
            .is_none_or(|end| position < end)
    {
        let delay = wait.as_secs_f64() / f64::from(p.speed.clamp(0.1, 4.0));
        tx.wake_at_key(SWEEP, tx.clock() + delay);
        s.lyrics.sweeping = true;
    } else if std::mem::take(&mut s.lyrics.sweeping) {
        tx.cancel_wake(SWEEP);
    }
}
