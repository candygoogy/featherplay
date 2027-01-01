//! The way back to the line that is sung, for someone who reads elsewhere. It
//! stands at the edge of the words behind which the line is. While the line can
//! be seen it says only what it does, else also what is sung there. It moves
//! without a new view: `poll` runs its springs, and the view holds their values.
use rune::{Color, El, Family, Live, TextStyle, Tx, el, text};

use super::layer::{Layer, Set};
use super::place::Kind;
use super::{Host, Inks, Stage, key, song};
use crate::scene::smooth;
use crate::ui;
use crate::ui::look::Look;
use crate::ui::motion::{Trail, speed};
use crate::ui::parts::{self, Glyph, Say};

pub(super) const HEIGHT: f32 = 44.;
const WIDE: f32 = 288.;
/// Before the words, and with their end.
const LEAD: f32 = 50.;
const TAIL: f32 = 18.;
/// The page stands this far from the line, or it is not worth a button.
const FAR: f64 = 48.;
/// How far it travels when it comes and goes.
const WAY: f32 = 12.;
/// Between it and the words, whose fade ends there.
const GAP: f32 = 6.;

/// Where the page is, for one poll.
pub(super) struct Reader<'a> {
    pub layer: &'a Layer,
    pub set: &'a Set,
    /// How far below the page's place the line is.
    pub off: f64,
    /// This much of the foot is taken.
    pub raised: f32,
}

pub(super) struct Back {
    seen: Trail,
    /// Its way from its place, and up over the strip.
    off: Trail,
    lift: Trail,
    /// 1 with the line in it.
    told: Trail,
    up: bool,
    /// The line went by to the other side: it leaves this one first.
    swaps: bool,
    /// The line is out of sight.
    out: bool,
    /// The line that is sung, its words, and whether they are read from the right.
    /// It keeps them on the way out, when the next song may be there already.
    line: Option<(usize, String, bool)>,
    alpha: Live<f32>,
    at: Live<[f32; 2]>,
    /// How much of the words' height is left under it, and above it.
    pub under: Live<f32>,
    pub above: Live<f32>,
    share: Live<f32>,
    name: Live<[f32; 2]>,
    ink: Live<Color>,
    says: Live<f32>,
}

impl Default for Back {
    fn default() -> Self {
        Self {
            seen: Trail::default(),
            off: Trail::default(),
            lift: Trail::default(),
            told: Trail::default(),
            up: false,
            swaps: false,
            out: false,
            line: None,
            alpha: Live::new(0.),
            at: Live::new([0.; 2]),
            under: Live::new(1.),
            above: Live::new(1.),
            share: Live::new(1.),
            name: Live::new([0.; 2]),
            ink: Live::new(Color::TRANSPARENT),
            says: Live::new(0.),
        }
    }
}

fn label() -> &'static str {
    featherplay_core::tr!("Back to the line")
}

fn named() -> f32 {
    let style = ui::font(13., 600.);
    LEAD + rune::text::measure(label(), &[], style, None).0.ceil() + TAIL
}

fn most(set: &Set) -> f32 {
    set.place.inner().min(WIDE)
}

impl Back {
    pub fn there(&self) -> bool {
        self.seen.value() > 0. || self.seen.moving()
    }

    pub fn moving(&self) -> bool {
        [&self.seen, &self.off, &self.lift, &self.told]
            .iter()
            .any(|g| g.moving())
    }

    pub fn hide(&mut self) {
        *self = Self {
            alpha: self.alpha.clone(),
            under: self.under.clone(),
            above: self.above.clone(),
            ..Self::default()
        };
        self.alpha.set(0.);
        self.under.set(1.);
        self.above.set(1.);
    }

    /// Its top in the words' own box, where it rests.
    fn top(&self, set: &Set) -> f32 {
        let [top, foot] = set.place.dock;
        let y = if self.up {
            top
        } else {
            foot + self.lift.value()
        };
        y - set.place.y
    }

    /// Whether the line has left the words that can be seen. It is in again
    /// only once it stands a line inside, so that nothing flickers at the edge.
    fn gone(&self, r: &Reader) -> bool {
        let line = Kind::Line(r.layer.lit.lead.unwrap_or(0));
        let Some(i) = r.set.layout.find(line) else {
            return false;
        };
        let block = &r.set.layout.blocks[i];
        let top = block.y - r.set.y as f32;
        let end = top + block.h;
        let y = self.top(r.set);
        let [from, to] = if self.up {
            [y + HEIGHT + GAP, r.set.place.h]
        } else {
            [0., y - GAP]
        };
        if self.out {
            let step = r.set.place.size * 2.;
            top < from + step || end > to - step
        } else {
            end < from || top > to
        }
    }

    /// Come, go, or change sides. Whether the view has to change.
    /// On its way out the words come back over its place in `set`.
    pub fn poll(
        &mut self,
        set: Option<&Set>,
        reader: Option<Reader>,
        now: f64,
        travel: bool,
        inks: &Inks,
    ) -> bool {
        let before = (self.there(), self.up, self.out);
        let mut other = false;
        let side = |up: bool| if up { -WAY } else { WAY };
        if self.swaps && self.seen.value() < 0.02 {
            // It has left the one side. It comes to the other as if for the first time.
            self.swaps = false;
            self.seen.jump(0.);
        }
        let mut most_wide = 1.;
        let mut middle = false;
        if let Some(r) = &reader {
            let (far, up) = (r.off.abs() > FAR, r.off < 0.);
            let fresh = self.seen.value() < 0.02;
            if fresh && far {
                self.up = up;
                self.out = false;
                self.off.jump(side(up));
            }
            if far && up != self.up {
                self.swaps = true;
                self.seen.go(0., speed::TOUCH, now);
                self.off.go(side(self.up), speed::TOUCH, now);
            } else if far || !fresh {
                self.swaps = false;
                self.seen.go(1., speed::REVEAL, now);
                self.off.go(0., speed::REVEAL, now);
            }
            let raised = -r.raised;
            if fresh || !travel {
                self.lift.jump(raised);
            } else {
                self.lift.go(raised, speed::MOVE, now);
            }
            if !self.swaps {
                self.out = self.gone(r);
                let i = r.layer.lit.lead.unwrap_or(0);
                let verse = r.layer.body.words().and_then(|w| w.verses.get(i));
                let now = verse.map(|v| (i, &*v.words.text, v.script == song::Script::Right));
                let had = self.line.as_ref();
                other = now != had.map(|(i, text, right)| (*i, text.as_str(), *right));
                if other {
                    self.line = now.map(|(i, text, right)| (i, text.to_owned(), right));
                }
            }
            let told = f32::from(self.out);
            if fresh || !travel {
                self.told.jump(told);
            } else {
                self.told.go(told, speed::MOVE, now);
            }
            most_wide = most(r.set);
            middle = r.set.place.middle;
        } else {
            self.swaps = false;
            self.seen.go(0., speed::CLOSE, now);
            self.off.go(-side(self.up), speed::CLOSE, now);
        }
        for glide in [
            &mut self.seen,
            &mut self.off,
            &mut self.lift,
            &mut self.told,
        ] {
            glide.step(now);
        }

        let seen = self.seen.value();
        let off = if travel { self.off.value() } else { 0. };
        let lift = if self.up { 0. } else { self.lift.value() };
        self.at.set([0., off + lift]);
        if reader.is_some() {
            let told = self.told.value();
            let named = named().min(most_wide);
            self.share.set(if middle {
                1.
            } else {
                (named + (most_wide - named) * told) / most_wide
            });
            self.name.set([0., -9. * told]);
            self.ink.set(inks.voice.mix(inks.quiet, told));
            self.says.set(((told - 0.4) / 0.6).clamp(0., 1.));
        }
        if let Some(set) = set {
            self.make_room(set, seen);
        }
        other || before != (self.there(), self.up, self.out)
    }

    /// Follow the page at the height of the button, including on the way out.
    pub fn fade(&self, layer: &Layer, stage: &Stage) {
        if self.there()
            && let Some(set) = layer.sets.last()
        {
            let y = self.top(set) + HEIGHT * 0.5;
            // Not the lines' own share: with the next song it goes at its own pace.
            let page = Layer::opened(stage, &set.place, y);
            self.alpha
                .set(page * smooth((self.seen.value() - 0.4) / 0.6));
        }
    }

    /// The words go first and come back last, so that it never lies on one that
    /// is being read.
    fn make_room(&self, set: &Set, seen: f32) {
        let k = (seen / 0.4).min(1.) / set.place.h;
        let y = self.top(set);
        let [under, above] = if self.up {
            [y + HEIGHT + GAP, 0.]
        } else {
            [0., set.place.h - y + GAP]
        };
        self.under.set(1. - under * k);
        self.above.set(1. - above * k);
    }

    pub fn view<S: 'static>(&self, look: &Look, host: Host<S>, set: &Set, inks: &Inks) -> El {
        let p = set.place;
        let right = self.line.as_ref().is_some_and(|l| l.2) && !p.middle;
        let most = most(set);
        let wide = if self.out || p.middle {
            most
        } else {
            named().min(most)
        };
        let left = p.x + p.pads[0];
        let edge = match (p.middle, right) {
            (true, _) => (p.inner() - most) / 2.,
            (_, true) => p.inner() - most,
            _ => 0.,
        };
        // Everything in it counts from the side the words are read from.
        let from = move |x: f32, w: f32| if right { most - x - w } else { x };
        let side = if p.middle { 0.5 } else { f32::from(right) };

        let (fill, over) = if look.edge.is_some() {
            (look.ground, look.tone_hover)
        } else {
            let [rest, over] = if inks.pale { [0.55, 0.77] } else { [0.1, 0.17] };
            (Color::WHITE.alpha(rest), Color::WHITE.alpha(over))
        };
        let ground = el()
            .absolute(0., 0.)
            .size(most, HEIGHT)
            .radius(HEIGHT * 0.5)
            .origin(side, 0.5)
            .live_w_frac(&self.share)
            .fill(fill)
            .group_fill(over)
            .border(1., look.edge.unwrap_or(look.rim))
            .focus_ring_for("lyrics-page-back", 2., 2., look.ink);
        let glyph = if self.up {
            Glyph::ArrowUp
        } else {
            Glyph::ArrowDown
        };
        let disc = el()
            .absolute(from(6., 32.), (HEIGHT - 32.) / 2.)
            .size(32., 32.)
            .radius(16.)
            .fill(look.tone_hover)
            .center()
            .child(glyph.el(18., inks.voice));
        let room = most - LEAD - TAIL;
        let align = |line: El| {
            if right {
                line.dir(rune::Direction::Rtl)
            } else {
                line
            }
        };
        let name = align(
            text(label())
                .font(ui::font(13., 600.).lh(18.))
                .live_text_color(&self.ink)
                .nowrap(),
        );
        let name = name
            .absolute(from(LEAD, room), (HEIGHT - 18.) / 2.)
            .size(room, 18.)
            .live_offset(&self.name);
        let line = self.line.as_ref().map(|(_, words, _)| {
            let style = TextStyle::new(14., 650.)
                .family(Family::Named("Manrope"))
                .lh(20.);
            align(text(words).font(style).color(inks.voice).truncate())
                .absolute(from(LEAD, room), 21.)
                .size(room, 20.)
                .live_opacity(&self.says)
        });
        let inside = el()
            .absolute(0., 0.)
            .size(most, HEIGHT)
            .clip_x()
            .origin(side, 0.5)
            .live_w_frac(&self.share)
            .inert()
            .a11y_hidden()
            .child(disc)
            .child(name)
            .children(line);

        let mut target = parts::target(look, Say::new("lyrics-page-back", label()), false)
            .no_focus_ring()
            .absolute(from(0., wide), 0.)
            .size(wide, HEIGHT);
        // The faces are as wide as it can get, and lie where they always do.
        let shift = -from(0., wide);
        target = target
            .child(ground.absolute(shift, 0.))
            .child(inside.absolute(shift, 0.));
        if let Some((i, words, _)) = &self.line {
            let (i, id) = (*i, set.id);
            target = target
                .description(words.as_str())
                .on_press(move |s: &mut S, tx: &mut Tx| {
                    (host.page)(s).follow();
                    if tx.focus_visible() {
                        tx.focus_when_shown(key(id, Kind::Line(i)), true);
                    }
                    tx.request_poll();
                });
        }
        let [top, foot] = p.dock;
        let place = el()
            .key("lyrics-page-back-place")
            .absolute(left + edge, if self.up { top } else { foot })
            .size(most, HEIGHT)
            .live_offset(&self.at)
            .live_opacity(&self.alpha)
            .child(parts::felt(target, 0.98));
        if self.seen.goal() == 0. {
            place.inert().a11y_hidden()
        } else {
            place
        }
    }
}
