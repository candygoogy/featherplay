//! What the page looks like. Everything that moves is a `Live` value.
use rune::{El, Key, Live, PointerPress, ScrollSource, Tx, col, el, row, text};

use super::layer::{Layer, Set};
use super::place::{Block, Kind, Place, Rows};
use super::{Body, Host, Inks, Page, key, song, viewport, word};
use crate::lyrics::Act;
use crate::ui::look::Look;
use crate::ui::parts::{Say, button};

/// From the ring round a line to its letters, above them. No more than there is
/// beside them.
fn air(p: &Place, block: &Block) -> f32 {
    const CAPS: f32 = 0.72;
    let rows = &block.words;
    let above = if rows.list.is_empty() {
        p.size * 0.64
    } else {
        rows.y + (rows.height - rows.size * CAPS) * 0.5
    };
    above.min(p.pads[0].min(p.pads[1]) - 8.).max(0.).round()
}

/// Values that hold until the next view is built, or are followed. Rune draws
/// what follows a value, and all around it, again in every frame.
#[derive(Clone, Copy)]
struct Bind {
    fixed: bool,
}

impl Bind {
    fn opacity(self, el: El, live: &Live<f32>) -> El {
        if self.fixed {
            el.opacity(live.get())
        } else {
            el.live_opacity(live)
        }
    }

    fn color(self, el: El, live: &Live<rune::Color>) -> El {
        if self.fixed {
            el.color(live.get())
        } else {
            el.live_text_color(live)
        }
    }

    fn offset(self, el: El, live: &Live<[f32; 2]>) -> El {
        if self.fixed && live.get() == [0.; 2] {
            el
        } else {
            el.live_offset(live)
        }
    }
}

/// The note above plain lyrics, or what stands after the last line.
pub(crate) type More<'a> = dyn Fn(bool) -> El + 'a;

impl Page {
    /// The words in every place they are seen in, over the layer `Place` counts in.
    /// `more` draws what stands above plain lyrics, and after the last line.
    pub(crate) fn view<S: 'static>(&self, look: &Look, host: Host<S>, more: &More) -> El {
        let mut root = el().key("lyrics-page").absolute(0., 0.).w_full().h_full();
        let Some(inks) = self.inks else { return root };
        if let Some(old) = &self.leaving {
            for set in &old.sets {
                root = root.child(self.set(look, host, more, old, set, &inks, false));
            }
        }
        let Some(layer) = &self.layer else {
            return root;
        };
        for (i, set) in layer.sets.iter().enumerate() {
            let current = i + 1 == layer.sets.len();
            root = root.child(self.set(look, host, more, layer, set, &inks, current));
        }
        if self.back.there()
            && let Some(set) = layer.sets.last()
        {
            root = root.child(self.back.view(look, host, set, &inks));
        }
        root
    }

    #[allow(clippy::too_many_arguments, reason = "one set of one song")]
    fn set<S: 'static>(
        &self,
        look: &Look,
        host: Host<S>,
        more: &More,
        layer: &Layer,
        set: &Set,
        inks: &Inks,
        current: bool,
    ) -> El {
        let p = set.place;
        let id = set.id;
        let frame = el()
            .key(format!("lyrics-page-set-{id}"))
            .absolute(p.x, p.y)
            .size(p.w, p.h)
            .live_offset(&set.slid)
            .live_opacity(&set.alpha);
        let frame = if current {
            frame
        } else {
            frame.inert().a11y_hidden()
        };
        let Some(words) = layer.body.words() else {
            return frame.child(self.notice(look, host, layer, &p, current));
        };
        let mut body = col().w(p.w).h(set.layout.total);
        let filled = |v: &&song::Verse| !v.words.text.is_empty();
        let count = words.verses.iter().filter(filled).count();
        for n in set.built.clone() {
            let block = &set.layout.blocks[n];
            let outro = block.kind == Kind::Outro;
            if outro && !self.pair.open() && !self.pair.moving() {
                continue;
            }
            let leaves = match layer.paired(block.kind) {
                _ if !self.paired => false,
                Some(leaves) => leaves,
                None => continue,
            };
            let content = match block.kind {
                Kind::Note => el().child(more(true).w(p.inner()).absolute(0., 0.)),
                Kind::Credit => {
                    let foot = more(false).w(p.inner()).absolute(0., 26.);
                    el().child(if p.middle { foot.center() } else { foot })
                }
                Kind::Gap(i) => self.gap(look, host, layer, &p, (block.kind, i), inks),
                Kind::Outro => {
                    let last = words.gaps.len() - 1;
                    self.gap(look, host, layer, &p, (block.kind, last), inks)
                }
                Kind::Line(i) if words.verses[i].words.text.is_empty() => continue,
                Kind::Line(i) => self
                    .line(look, host, layer, set, n, i, inks)
                    .position_in_set(words.verses[..=i].iter().filter(filled).count(), count),
            };
            // What can have the focus is wider than its words, for the ring to
            // have as much air beside them as above.
            let air = match block.kind {
                Kind::Line(_) | Kind::Gap(_) | Kind::Outro if words.timed => air(&p, block),
                _ => 0.,
            };
            let content = if leaves || outro && !self.paired {
                content.inert().a11y_hidden()
            } else {
                content
            };
            let content = content
                .key(key(id, block.kind))
                .absolute(p.pads[0] - air, block.y)
                .size(p.inner() + 2. * air, block.h)
                .px(air);
            let bind = Bind { fixed: self.still };
            let content = bind.opacity(content, &set.lives[n].seen);
            body = body.child(bind.offset(content, &set.lives[n].aside));
        }
        if let Some(language) = words.language {
            body = body.lang(language);
        }
        if self.pair.open() {
            // The page goes with the song, whatever the wheel does.
            body = body.on_wheel(|_: &mut S, _, _: &mut Tx| true);
        }
        let start = set.y as f32;
        let page = host.page;
        let points = move |s: &mut S, over: bool, tx: &mut Tx| {
            let now = over.then(|| tx.clock() * 1000.);
            if page(s).point(now) {
                tx.request_poll();
            }
            tx.live_only();
        };
        let list = (host.scroll)(&set.key)
            .on_pointer_move_local(move |s: &mut S, _, tx| points(s, true, tx))
            .on_hover_change(move |s: &mut S, over, tx| points(s, over, tx))
            .on_mount(move |_: &mut S, tx| {
                tx.scroll_to_instant(viewport(id), 0., start);
                tx.live_only();
            })
            .on_scroll_offset_state(move |s: &mut S, pos, tx| {
                let by_hand = matches!(pos.source, ScrollSource::Direct | ScrollSource::Momentum);
                if pos.source != ScrollSource::None {
                    page(s).scrolled(id, f64::from(pos.offset[1]), by_hand, tx);
                }
                tx.live_only();
            })
            .child(body);
        let list = col().size(p.w, p.h).child(list);
        // Two boxes fade the words at the top and at the foot, and give way to
        // the button that leads back to the line.
        let [top, foot] = p.fades();
        let within = |y: f32, live: &Live<f32>| {
            el().absolute(0., 0.)
                .size(p.w, p.h)
                .origin(0.5, y)
                .live_h_frac(live)
        };
        let mut above = within(0., &self.back.above).clip_fade(0., 0., 0., foot);
        let mut under = within(1., &self.back.under).clip_fade(0., top, 0., 0.);
        if self.act == Act::Tap {
            under = under.drawn_rect_into(&set.clips[0]);
            above = above.drawn_rect_into(&set.clips[1]);
        }
        frame.child(under.child(above.child(list)))
    }

    #[allow(clippy::too_many_arguments, reason = "one line of one set of one song")]
    fn line<S: 'static>(
        &self,
        look: &Look,
        host: Host<S>,
        layer: &Layer,
        set: &Set,
        n: usize,
        i: usize,
        inks: &Inks,
    ) -> El {
        let Some(words) = layer.body.words() else {
            return el();
        };
        let verse = &words.verses[i];
        let block = &set.layout.blocks[n];
        let lives = &set.lives[n];
        let width = set.place.inner();
        let right = verse.script == song::Script::Right;
        let on = layer.lit.lines.contains(&i);
        let sung = on || set.runs.iter().any(|run| run.line == i);
        let bind = Bind {
            fixed: self.still && !sung,
        };
        let middle = set.place.middle;
        let mut group = el()
            .size(width, block.h)
            .origin(
                if middle { 0.5 } else { f32::from(right) },
                block.pivot() / block.h,
            )
            .live_scale(&lives.scale);
        // One row in all its strengths: sharp, and twice out of focus.
        let left = |wide: f32, right: bool| match (middle, right) {
            (true, _) => (width - wide) / 2.,
            (_, true) => width - wide,
            _ => 0.,
        };
        let glows = words.timed && self.effects && !self.reduced;
        let blurs = glows && set.place.blur != [0.; 2];
        let unsharp = |mut line: El, letters: &El, alpha: f32| {
            if blurs {
                for (n, ink) in [inks.soft, inks.softer].into_iter().enumerate() {
                    let copy =
                        word::soft(letters.clone(), 2. * set.place.blur[n], ink.alpha(alpha));
                    let copy = copy.absolute(0., 0.);
                    line = line.child(bind.opacity(copy, &lives.focus[n + 1]));
                }
            }
            line
        };
        let rows = &block.words;
        let style = song::face(rows.size, words.timed, verse.script);
        for (r, range) in rows.list.iter().enumerate() {
            let value = &verse.words.text[range.clone()];
            let size = [rows.wide[r], rows.height];
            let letters = word::row(value, style, size, right).a11y_hidden();
            let own = bind.color(letters.clone().color(inks.softer), &lives.ink[r]);
            let own = bind.opacity(own, &lives.focus[0]);
            let own = if words.timed {
                own.group_color(inks.voice)
            } else {
                own
            };
            let mut line = el()
                .absolute(left(size[0], right), rows.y + rows.height * r as f32)
                .size(size[0], size[1]);
            if r == 0 && self.act == Act::Tap {
                line = line.drawn_rect_into(&lives.first);
            }
            let run = set.runs.iter().find(|x| x.line == i && x.row == r);
            if glows && let Some((run, halo)) = run.zip(inks.halo) {
                line = line.child(run.halo(letters.clone(), rows.height, halo));
            }
            line = unsharp(line, &letters, 1.);
            if let Some(run) = run {
                line = run.paint(line, own, letters, rows.height, [inks.voice, inks.ahead]);
            } else {
                line = line.child(word::own(
                    own,
                    rows.size,
                    size,
                    right,
                    (!bind.fixed).then_some(&lives.rest[r]),
                ));
                if on && words.timed && crate::ui::look::underline_lyrics(inks.voice, inks.ahead) {
                    line = line.child(word::under(size[0], size[1], inks.voice));
                }
            }
            // The outgoing row and its replacement must share the pivot
            // even when one wraps across more lines than the other.
            group = layer.wording.draw(group, line, (i, r), self.reduced);
        }
        let leaving = self
            .removing
            .as_ref()
            .and_then(|out| out.from.get(i))
            .copied()
            .unwrap_or_default();
        let added =
            |rows: &Option<Rows>,
             flow: &Option<song::Flow>,
             face: fn(f32) -> rune::TextStyle,
             alpha: f32,
             (live, there, going): (&Live<rune::Color>, &Live<f32>, bool)| {
                let (Some(rows), Some(flow)) = (rows, flow) else {
                    return Vec::new();
                };
                let rtl = song::Script::of(&flow.text) == song::Script::Right;
                let row = |(r, range): (usize, &std::ops::Range<usize>)| {
                    let size = [rows.wide[r], rows.height];
                    let letters = word::row(&flow.text[range.clone()], face(rows.size), size, rtl);
                    let letters = letters.a11y_hidden();
                    let line = el()
                        .absolute(left(size[0], right), rows.y + rows.height * r as f32)
                        .size(size[0], size[1]);
                    let own = bind.color(letters.clone().color(inks.softer), live);
                    let line =
                        unsharp(line, &letters, alpha).child(bind.opacity(own, &lives.focus[0]));
                    if going || there.get() < 1. {
                        line.live_opacity(there)
                    } else {
                        line
                    }
                };
                rows.list.iter().enumerate().map(row).collect()
            };
        let ([first, second], [latin, other]) = (&lives.second, &lives.added);
        let latin = (first, latin, leaving[0].is_some());
        let other = (second, other, leaving[1].is_some());
        let latin = added(
            &block.romanized,
            &verse.romanized,
            song::romanized,
            1.,
            latin,
        );
        let other = added(
            &block.translated,
            &verse.translated,
            song::translated,
            0.86,
            other,
        );
        group = group.children(latin);
        for row in other {
            group = group.child(match &lives.meaning {
                Some((_, at)) => bind.offset(row, at),
                None => row,
            });
        }
        let mut shown = super::layer::added(&layer.body, block);
        for (row, going) in shown.iter_mut().zip(leaving) {
            if going.is_some() {
                *row = None;
            }
        }
        let label = super::line_name(&verse.words.text, shown);
        if !words.timed {
            return el().role("text").label(label).child(group);
        }
        // Tab reaches one line, the arrows the others.
        let stop = self.stop.or(layer.lit.lead).unwrap_or(0);
        let shown = |i| {
            set.layout
                .find(Kind::Line(i))
                .is_some_and(|n| set.built.contains(&n))
        };
        let first = set.layout.blocks[set.built.clone()]
            .iter()
            .find_map(|b| match b.kind {
                Kind::Line(i) => Some(i),
                _ => None,
            });
        let stop = if shown(stop) { Some(stop) } else { first };
        let line = self
            .target(look, host, Kind::Line(i), &label)
            .tab_index(if stop == Some(i) { 0 } else { -1 })
            .hover_group()
            .on_secondary_press(move |s: &mut S, at: PointerPress, _: &mut Tx| {
                if let Some(asked) = (host.page)(s).asked(i, [at.x, at.y]) {
                    (host.menu)(s, asked);
                }
            });
        let line = line.child(group);
        if on {
            line.current(rune::Current::True)
        } else {
            line
        }
    }

    /// What a press on it does. A break is no line to tap.
    fn does(&self, kind: Kind) -> Option<&'static str> {
        use featherplay_core::tr;
        match (self.act, kind) {
            (Act::Seek, Kind::Line(_) | Kind::Gap(_)) => Some(tr!("Plays from this line")),
            (Act::Tap, Kind::Line(_)) => Some(tr!("Marks this line as starting now")),
            _ => None,
        }
    }

    /// A line or a gap that goes to its place in the song.
    fn target<S: 'static>(&self, look: &Look, host: Host<S>, kind: Kind, label: &str) -> El {
        let does = self.does(kind);
        let base = el()
            .label(label)
            .focusable(true)
            .radius(10.)
            .focus_ring(2., 2., look.ink);
        let base = match does {
            Some(does) => crate::ui::pressable(base).description(does).on_press(
                move |s: &mut S, tx: &mut Tx| {
                    if let Some((goal, ms)) = (host.page)(s).goal(kind) {
                        (host.press)(s, goal, ms, tx);
                        tx.request_poll();
                    }
                },
            ),
            None => base.role("text"),
        };
        base.on_pressing_change(host.hold)
            .on_key(move |s: &mut S, e, tx| {
                if (host.key)(s, e, tx) {
                    return true;
                }
                if let Kind::Line(i) = kind
                    && matches!(&e.key, Key::Text(k) if k.eq_ignore_ascii_case("c"))
                    && e.mods.ctrl
                    && let Some(asked) = (host.page)(s).asked(i, [0.; 2])
                {
                    (host.copy)(s, &asked.text);
                    return true;
                }
                (host.page)(s).walk(kind, e, tx)
            })
    }

    fn gap<S: 'static>(
        &self,
        look: &Look,
        host: Host<S>,
        layer: &Layer,
        p: &Place,
        (kind, i): (Kind, usize),
        inks: &Inks,
    ) -> El {
        let label = if self.does(kind).is_some() {
            featherplay_core::tr!("Instrumental. Go to the next line")
        } else {
            featherplay_core::tr!("Instrumental")
        };
        let on = layer.lit.gap == Some(i);
        let em = p.size;
        let mut dots = row().center_y().gap(em * 0.4);
        for live in &layer.dots {
            let dot = el()
                .size(em * 0.3, em * 0.3)
                .radius(em * 0.15)
                .fill(inks.voice);
            dots = dots.child(if on {
                dot.live_opacity(live)
            } else {
                dot.opacity(0.26)
            });
        }
        let mut place = col().w_full().h_full().justify_center();
        if p.middle {
            place = place.items_center();
        }
        place = place.child(dots);
        if self.paired {
            // Nothing else around it says that there is nothing to sing.
            place = place.gap(em * 0.3).child(
                text(featherplay_core::tr!("Instrumental"))
                    .font(crate::ui::font((em * 0.26).clamp(14., 20.), 600.))
                    .color(inks.quiet)
                    .a11y_hidden(),
            );
        }
        self.target(look, host, kind, label)
            .tab_index(-1)
            .child(place)
    }

    /// What stands where there are no words.
    fn notice<S: 'static>(
        &self,
        look: &Look,
        host: Host<S>,
        layer: &Layer,
        p: &Place,
        current: bool,
    ) -> El {
        use featherplay_core::tr;
        let width = p.inner();
        // Level with the cover beside it.
        let [top, end] = p.said();
        let place = col()
            .key("lyrics-page-said")
            .absolute(p.pads[0], top)
            .size(width, end - top)
            .justify_center()
            .items_start();
        let (title, more) = match &layer.body {
            Body::Failed(_) => (
                tr!("Couldn't load lyrics"),
                Some(tr!(
                    "The song plays on. Your connection may have dropped for a moment."
                )),
            ),
            Body::Down(_) => (
                tr!("Lyrics are unavailable right now"),
                Some(tr!("LRCLIB isn't answering. Try again later.")),
            ),
            Body::Missing(_, message) => (featherplay_core::i18n::text("", message), None),
            Body::Looking(_) | Body::Words(_) => {
                let bars = [0.72, 0.88, 0.54, 0.8, 0.63]
                    .map(|share| el().size(width * share, 15.).radius(5.).fill(look.tone));
                // They stay inside a low window.
                let gap = ((end - top - 75.) / 4.).clamp(8., 24.);
                return bars
                    .into_iter()
                    .fold(place.gap(gap), El::child)
                    .role("status")
                    .label(tr!("Finding lyrics…"))
                    .live_opacity(&layer.bars.1);
            }
        };
        let mut notice = place.gap(5.).child(
            text(title)
                .font(
                    rune::TextStyle::new(20., 700.)
                        .family(rune::Family::Named("Manrope"))
                        .lh(26.),
                )
                .color(look.light.ink),
        );
        if let Some(more) = more {
            // The outgoing notice retains its ink, including the pill. Only
            // the new one can take a retry or the focus waiting for it.
            let retry = button::pill(
                look,
                Say::new("lyrics-page-retry", tr!("Try again")),
                false,
                None,
            );
            let retry = if current {
                retry.on_press(move |s: &mut S, tx: &mut Tx| {
                    (host.retry)(s, tx);
                    tx.focus_when_shown("lyrics-page-retry", tx.focus_visible());
                })
            } else {
                retry.key("lyrics-page-past-retry")
            };
            notice = notice
                .child(
                    text(more)
                        .font(crate::ui::font(14., 400.).lh(20.))
                        .color(look.light.ink2)
                        .wrap()
                        .max_w(290.),
                )
                .child(retry.mt(9.));
        }
        notice
    }
}
