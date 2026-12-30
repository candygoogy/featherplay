//! The line one drags along: the place in a song, the volume, a setting.

use std::cell::{Cell, OnceCell};

use rune::{
    Cursor, Drag, Easing, Live, LiveShape, LoopSpec, Orientation, Phase, Shape, Tx, canvas_live,
};

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// In a song. The line grows from 4 to 6 under the pointer.
    Seek,
    /// The same at the foot of a narrow bar, from 3 to 5.
    Edge,
    /// The volume in a menu. A mark on its level takes the place of a knob, and
    /// a hand that takes it there moves it from where it is.
    Volume,
    /// The volume in its capsule: upright, with the number in the knob.
    Level,
    /// On a settings page.
    Setting,
    /// The same, filled from its middle: more to the left, or to the right.
    Sides,
    /// An upright equalizer fader. The caller draws its scale and grip.
    Band,
    /// Along the colours, which are its line.
    Hue,
}

impl Kind {
    pub(crate) fn height(self) -> f32 {
        match self {
            Self::Seek => 24.,
            Self::Edge => 25.,
            Self::Volume => 40.,
            Self::Level | Self::Band => 44.,
            Self::Hue => 24.,
            _ => 32.,
        }
    }

    fn upright(self) -> bool {
        matches!(self, Self::Band | Self::Level)
    }

    /// Nothing is in the middle, and it goes as far to either side.
    fn centred(self) -> bool {
        matches!(self, Self::Sides | Self::Band)
    }

    /// The middle of the line, from the top of the target.
    pub(crate) fn axis(self) -> f32 {
        match self {
            Self::Seek => 12.,
            Self::Edge => 9.,
            Self::Volume => 20.,
            Self::Level => 22.,
            Self::Hue => 12.,
            _ => 16.,
        }
    }

    fn top(self, thick: f32) -> f32 {
        self.axis() - thick * 0.5
    }

    /// From the foot of its tip to the top of the target. The one over the
    /// song's line stands clear of the bar.
    fn tip(self) -> f32 {
        match self {
            Self::Seek => 69.,
            Self::Edge => 65.,
            _ => 0.,
        }
    }

    fn line(self, hot: bool) -> f32 {
        match (self, hot) {
            (Self::Seek, true) => 6.,
            (Self::Edge, false) => 3.,
            (Self::Edge, true) => 5.,
            _ => 4.,
        }
    }

    fn knob(self) -> (f32, f32) {
        match self {
            Self::Volume => (2., 10.),
            Self::Level => (28., 28.),
            _ if self.stays() => (16., 16.),
            _ => (12., 12.),
        }
    }

    /// Room at its low and its high end, so that a knob which always shows
    /// stays inside. A press there goes to that end.
    fn insets(self) -> [f32; 2] {
        match self {
            // Mute is right under it, and nothing over it.
            Self::Level => [10., 26.],
            Self::Band => [16.; 2],
            Self::Hue => [12.; 2],
            Self::Volume => [8.; 2],
            _ if self.stays() => [8.; 2],
            _ => [0.; 2],
        }
    }

    /// Where a pointer in the target is, from the low end of the line, and how
    /// long the line is.
    fn along(self, [x, y, w, h]: [f32; 4]) -> [f32; 2] {
        let [low, high] = self.insets();
        let (x, w) = if self.upright() { (h - y, h) } else { (x, w) };
        [x - low, (w - low - high).max(1.)]
    }

    /// How far from the middle of its knob a hand still takes it as it is.
    fn grip(self) -> f32 {
        match self {
            Self::Volume => 3.,
            Self::Level => 14.,
            Self::Band => 11.,
            _ => 0.,
        }
    }

    /// Its knob shows also when no hand is on it.
    fn stays(self) -> bool {
        !matches!(self, Self::Seek | Self::Edge | Self::Volume)
    }
}

#[derive(Clone, Copy)]
struct Paint {
    kind: Kind,
    width: f32,
    hot: bool,
    done: Color,
    rail: Color,
    /// The volume is off, and its line broken in this ink.
    muted: Option<Color>,
    /// In high contrast the rest of the volume's line is dotted.
    dots: bool,
    /// The number in a full knob, and in a hollow one.
    figures: [Color; 2],
}

impl Paint {
    /// The volume's line: thick up to its level, then a gap and a thin rest.
    fn level(self, shape: Shape, left: f32, long: f32, x: f32) -> Shape {
        let broken = |shape: Shape, [from, to]: [f32; 2], thick: f32, [on, off]: [f32; 2], ink| {
            let mut shape = shape;
            let mut at = from;
            while at < to {
                let y = self.kind.top(thick);
                shape = shape.rect([left + at, y, on.min(to - at), thick], ink);
                at += on + off;
            }
            shape
        };
        let whole = |shape: Shape, [from, to]: [f32; 2], thick: f32, ink| {
            let long = to - from;
            if long < 0.05 {
                return shape;
            }
            let rect = [left + from, self.kind.top(thick), long, thick];
            shape.rounded_rect(rect, (thick * 0.5).min(long * 0.5), ink)
        };
        let shape = match self.muted {
            Some(ink) => broken(shape, [0., x], 4., [4., 3.], ink),
            None => whole(shape, [0., x], 4., self.done),
        };
        let rest = [if x > 0. { x + 4. } else { 0. }, long];
        if self.dots {
            broken(shape, rest, 2., [2., 3.], self.rail)
        } else {
            whole(shape, rest, 2., self.rail)
        }
    }
}

/// What a slider remembers from one view to the next. `set` moves it without
/// a new view, so playback only repaints the line.
#[derive(Default)]
pub(crate) struct Slide {
    at: Cell<f32>,
    /// How far from there it is still drawn, on its way.
    lag: Cell<f32>,
    /// Where it is while it is held. What it stands for changes on release.
    held: Option<f32>,
    /// How far from the knob's middle a hand took it.
    grip: f32,
    pointer: Option<f32>,
    /// The keyboard is on it, and shows its ring.
    keys: bool,
    paint: Cell<Option<Paint>>,
    line: LiveShape,
    separate: Cell<bool>,
    /// How far it still has to rise into view, how far it is off, and how far
    /// it gives in the hand.
    pose: Cell<[f32; 3]>,
    knob: OnceCell<Knob>,
}

/// What moves a knob without a new view. Only `Kind::Level` has more than its
/// place: its size, the full disc, the hollow one, and the ink of the number.
struct Knob {
    at: Live<[f32; 2]>,
    size: Live<f32>,
    full: Live<f32>,
    hollow: Live<f32>,
    ink: Live<Color>,
}

/// What a hand or a key did to a slider.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Slid {
    Grab,
    To(f32),
    Release(f32),
    /// Let go outside, or taken away. It is back where it was.
    Cancel,
    Step(i32),
    /// Home and End.
    End(bool),
}

/// A step this close, in milliseconds, is taken with the one before it.
pub(crate) const NEAR: f64 = 4.;

/// How long until the line of a song that plays has moved enough to be drawn
/// again, in seconds. Its steps are equal parts of a second, so that the clock
/// beside it changes in the same frame. They are about a pixel of the screen
/// long, and at most 30 in a second. `ms` is the place, `pixels` the length.
pub(crate) fn next_step(ms: f64, end: f64, pixels: f32, speed: f64) -> f64 {
    let speed = speed.clamp(0.1, 4.);
    let a_second = f64::from(pixels) * 1_000. / end.max(1.);
    let steps = (a_second / 1.25).ceil().clamp(1., (30. / speed).floor());
    let step = 1_000. / steps;
    let next = (((ms + NEAR) / step).floor() + 1.) * step;
    // Just past it, as a timer can be early.
    (next - ms + NEAR / 2.) / 1_000. / speed
}

/// The place whose second a clock says, in milliseconds: `next_step` never comes
/// back for a second that is this close, so it is said now.
pub(crate) fn told(ms: f64) -> f64 {
    ms + NEAR
}

/// At least eight points of a silence show, and the same can be hit.
fn span((start, end): (f32, f32), width: f32) -> (f32, f32) {
    let (left, right) = ((start * width).round(), (end * width).round());
    let length = (right - left).max(8.).min(width);
    let from = ((left + right - length) * 0.5)
        .round()
        .clamp(0., width - length);
    (from, from + length)
}

/// The end of the silence at this place on the line.
pub(crate) fn silence(marks: &[(f32, f32)], width: f32, at: f32) -> Option<f32> {
    marks.iter().rev().find_map(|&mark| {
        let (from, to) = span(mark, width);
        (from..=to).contains(&(at * width)).then_some(mark.1)
    })
}

impl Slide {
    /// 0 to 1, as it is drawn.
    pub(crate) fn at(&self) -> f32 {
        self.held.unwrap_or(self.at.get())
    }

    pub(crate) fn held(&self) -> bool {
        self.held.is_some()
    }

    /// Where it shows, which is not there yet while it runs.
    pub(crate) fn drawn(&self) -> f32 {
        self.held
            .unwrap_or_else(|| (self.at.get() + self.lag.get()).clamp(0., 1.))
    }

    pub(crate) fn lags(&self, by: f32) {
        self.lag.set(by);
    }

    /// Where a press would go: the tip belongs there.
    pub(crate) fn pointer(&self) -> Option<f32> {
        self.held
            .or(self.pointer)
            .or_else(|| self.keys.then(|| self.at.get()))
    }

    /// As it was last drawn, 0 before that.
    pub(crate) fn width(&self) -> f32 {
        self.paint.get().map_or(0., |p| p.width)
    }

    /// Takes it out of the hand. The rest of that drag does nothing.
    pub(crate) fn let_go(&mut self) -> bool {
        self.held.take().is_some()
    }

    pub(crate) fn by_key(&self) -> bool {
        self.keys
    }

    pub(crate) fn hot(&self) -> bool {
        self.pointer().is_some()
    }

    fn knob(&self) -> &Knob {
        self.knob.get_or_init(|| Knob {
            at: Live::new([0.; 2]),
            size: Live::new(1.),
            full: Live::new(1.),
            hollow: Live::new(0.),
            ink: Live::new(Color::TRANSPARENT),
        })
    }

    /// For `Kind::Level`: how far it has risen into view, how far it is off
    /// and how far it is taken, each from 0 to 1. `set` draws it.
    pub(crate) fn pose(&self, risen: f32, off: f32, taken: f32) -> bool {
        let pose = [1. - risen, off, taken];
        self.pose.replace(pose) != pose
    }

    /// Leave the bar visible between two shades too close to tell apart.
    pub(crate) fn set_seek(&self, at: f32, marks: &[(f32, f32)], gap: impl FnOnce(f32) -> bool) {
        self.at.set(at.clamp(0., 1.));
        self.separate.set(gap(self.drawn()));
        self.draw(marks);
    }

    pub(crate) fn set(&self, at: f32, marks: &[(f32, f32)]) {
        self.set_seek(at, marks, |_| false);
    }

    fn draw(&self, marks: &[(f32, f32)]) {
        let Some(p) = self.paint.get() else {
            return;
        };
        let thick = p.kind.line(p.hot);
        let y = p.kind.top(thick);
        let corner = thick * 0.5;
        let [left, right] = p.kind.insets();
        let long = p.width - left - right;
        let x = self.drawn() * long;
        if p.kind.upright() {
            // The hand has it where it is.
            let down = self.pose.get()[0] * f32::from(!self.held());
            self.knob().at.set([0., right + long - x * (1. - down)]);
        } else {
            self.knob().at.set([left + x, 0.]);
        }
        if matches!(p.kind, Kind::Hue | Kind::Band) {
            return;
        }
        if p.kind == Kind::Volume {
            self.line.update(|shape| {
                let shape = shape.view_box(p.width, p.kind.height());
                p.level(shape, left, long, x)
            });
            return;
        }
        if p.kind == Kind::Level {
            let [_, off, taken] = self.pose.get();
            let knob = self.knob();
            knob.size.set(1. - 0.06 * taken);
            knob.full.set(1. - off);
            knob.hollow.set(off);
            knob.ink.set(p.figures[usize::from(off > 0.5)]);
            let y = knob.at.get()[1];
            self.line.update(|shape| {
                let (top, foot) = (right, right + long);
                let bar = |shape: Shape, from: f32, to: f32, thick: f32, ink| {
                    let rect = [p.kind.top(thick), from, thick, to - from];
                    shape.rounded_rect(rect, (thick * 0.5).min(rect[3] * 0.5), ink)
                };
                let shape = shape.view_box(p.kind.height(), p.width);
                // A hollow knob shows no line in it.
                let hollow = off > 0.;
                let clear = f32::from(hollow) * (p.kind.knob().0 * 0.5 - 0.5);
                let at = y;
                let rest = if p.dots { 2. } else { thick };
                let end = if hollow { at - clear } else { foot };
                let shape = if end > top {
                    bar(shape, top, end, rest, p.rail)
                } else {
                    shape
                };
                if foot - at > clear {
                    let dim = if p.dots { 0. } else { 0.5 * off };
                    let shape = if hollow && !p.dots {
                        // The rest of the line shows through what is dimmed.
                        bar(shape, at + clear, foot, thick, p.rail)
                    } else {
                        shape
                    };
                    let ink = p.done.alpha(p.done.a * (1. - dim));
                    bar(shape, at + clear, foot, thick, ink)
                } else {
                    shape
                }
            });
            return;
        }
        if p.kind.centred() {
            let (from, length) = (x.min(long * 0.5), (x - long * 0.5).abs());
            self.line.update(|shape| {
                let bar = |from: f32, length: f32| [left + from, y, length, thick];
                shape
                    .view_box(p.width, p.kind.height())
                    .rounded_rect(bar(0., long), corner, p.rail)
                    .rounded_rect(bar(from, length), corner.min(length * 0.5), p.done)
            });
            return;
        }
        let rest = if self.separate.get() && x > 0. && x + 2. < long {
            x + 2.
        } else {
            x
        };
        // What lies between two places, in the ink of the side it is on.
        let run = |mut shape: Shape, from: f32, to: f32, round: [bool; 2]| {
            for (a, b, colour, ends) in [
                (from, to.min(x), p.done, [round[0], round[1] && to <= x]),
                (
                    from.max(rest),
                    to,
                    p.rail,
                    [round[0] && from >= x, round[1]],
                ),
            ] {
                if b - a > 0.05 {
                    let r = ends.map(|on| if on { corner.min((b - a) * 0.5) } else { 0. });
                    let corners = [r[0], r[1], r[1], r[0]];
                    let rect = [left + a, y, b - a, thick];
                    shape = shape.rounded_rect_corners(rect, corners, colour);
                }
            }
            shape
        };
        self.line.update(|shape| {
            let mut shape = shape.view_box(p.width, p.kind.height());
            let mut from = 0.;
            let mut cuts: Vec<_> = marks.iter().map(|&mark| span(mark, long)).collect();
            cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (a, b) in cuts {
                if a > from {
                    shape = run(shape, from, a, [from == 0., false]);
                }
                let mut dash = a.max(from) + 2.;
                while dash < b - 1. {
                    shape = run(shape, dash, (dash + 3.).min(b), [false; 2]);
                    dash += 6.;
                }
                from = from.max(b);
            }
            if from < long {
                shape = run(shape, from, long, [from == 0., true]);
            }
            shape
        });
    }
}

/// How a slider is told to assistive technology.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Range<'a> {
    pub now: f64,
    pub end: f64,
    pub step: f64,
    /// In words: "2:41", "70 %".
    pub said: &'a str,
}

/// What a slider shows besides its place.
#[derive(Clone, Copy, Default)]
pub(crate) struct Shown<'a> {
    pub silences: &'a [(f32, f32)],
    /// Over the pointer: what is there, and more about it in a second ink.
    pub tip: Option<(&'a str, &'a str)>,
    /// The volume's own: it is off, and the line shows what comes back.
    pub muted: bool,
    /// What `Kind::Level` has in its knob.
    pub number: &'a str,
    /// Goes round what is drawn. The hand has the whole slider meanwhile.
    pub cover: Option<&'a dyn Fn(El) -> El>,
    pub still: bool,
}

/// `get` finds the slider in the app's state, `act` says what a hand did.
#[allow(
    clippy::too_many_arguments,
    reason = "a call reads like the part's parts"
)]
pub(crate) fn slide<S: 'static>(
    look: &Look,
    inks: Inks,
    kind: Kind,
    say: Say<'_>,
    width: f32,
    range: Range<'_>,
    slide: &Slide,
    shown: Shown<'_>,
    get: fn(&mut S) -> &mut Slide,
    act: fn(&mut S, Slid, &mut Tx),
) -> El {
    // While its song is on the way a slider can still be used.
    let hot = !matches!(say.can, Can::No(_)) && slide.hot();
    slide.paint.set(Some(Paint {
        kind,
        width,
        hot,
        done: inks.ink,
        rail: inks.rail,
        muted: shown.muted.then_some(inks.ink2),
        dots: look.edge.is_some(),
        figures: [look.on_ink, inks.ink2],
    }));
    slide.draw(shown.silences);
    let height = kind.height();
    let (across, down) = if kind.upright() {
        (height, width)
    } else {
        (width, height)
    };
    let least = if kind.centred() { -range.end } else { 0. };
    let all = |base: El| base.absolute(0., 0.).size(across, down);
    let mut base = el()
        .key(say.key)
        .size(across, down)
        .role("slider")
        .label(say.name)
        .focusable(true)
        .no_focus_ring()
        .range_value(range.now, least, range.end)
        .range_step(range.step)
        .a11y_value(range.said)
        .hit();
    let line = all(canvas_live(&slide.line)).a11y_hidden();
    // A pointer on the number would hide it from the one who drags it.
    if kind.upright() && slide.held() {
        base = base.cursor(Cursor::Hidden);
    }
    if kind == Kind::Level {
        let knob = numbered(look, inks, say.key, shown.number, slide.knob())
            .live_offset(&slide.knob().at)
            .absolute(kind.axis() - 14., -14.);
        let drawn = all(el()).inert().a11y_hidden().child(line).child(knob);
        base = base.child(match shown.cover {
            Some(cover) => cover(drawn),
            None => drawn,
        });
    } else if kind != Kind::Band {
        base = base.child(line);
    }
    if kind.upright() {
        base = base.orientation(Orientation::Vertical);
    }
    if kind == Kind::Hue {
        base = base.radius(height * 0.5).linear_gradient(
            std::f32::consts::FRAC_PI_2,
            HUES.map(|(at, colour)| (at, Color::srgb(colour))),
        );
    }
    if say.can == Can::Busy {
        let light = sheen(kind, inks, width, shown.still);
        base = base
            .busy(true)
            .child(light.key(format!("{}-sheen", say.key)));
    }
    let (side, tall) = kind.knob();
    let axis = kind.axis() - tall * 0.5;
    let (x, y) = if kind.upright() {
        (axis, -side * 0.5)
    } else {
        (-side * 0.5, axis)
    };
    // It has a name, or it would go on from the light that comes and goes before it.
    let mut knob = el()
        .key(format!("{}-knob", say.key))
        .absolute(x, y)
        .live_offset(&slide.knob().at)
        .size(side, tall)
        .radius(side * 0.5)
        .fill(inks.ink)
        .opacity(f32::from(hot || kind.stays()))
        .inert()
        .a11y_hidden();
    if kind == Kind::Hue {
        // It has to be seen on every colour.
        knob = knob.fill(Color::WHITE).border(1., Color::BLACK.alpha(0.4));
    }
    // The volume's mark is too small for a ring, which goes round the line.
    let ringed = |base: El, away: f32| base.focus_ring_for(say.key, 2., away, look.ink);
    if kind != Kind::Volume {
        knob = ringed(knob, 3.);
    }
    let knob = if shown.still {
        knob
    } else {
        motion::moves("slider", knob.opacity_motion(motion::fade(motion::HOVER)))
    };
    base = match kind {
        Kind::Level | Kind::Band => base,
        Kind::Volume => {
            let round = ringed(all(el()).radius(6.), -2.);
            base.child(knob).child(round.inert().a11y_hidden())
        }
        _ => base.child(knob),
    };
    if let Can::No(why) = say.can {
        // Its ring goes round the knob, where it has one.
        base = if kind.stays() {
            base.opacity(0.42)
        } else {
            ring(look, base.radius(6.), false)
        };
        return base.aria_disabled(true).description(why).help(why);
    }
    if let (Some((what, more)), Some(at)) = (shown.tip, slide.pointer()) {
        let tip = float::stamp(look, what, more);
        let wide = float::stamp_width(what, more);
        let x = (at * width - wide * 0.5).clamp(0., (width - wide).max(0.));
        let y = -kind.tip() - float::STAMP;
        base = base.child(tip.w(wide).absolute(x, y).inert());
    }
    let place = move |at: [f32; 4], grip: f32| {
        let [x, long] = kind.along(at);
        ((x - grip) / long).clamp(0., 1.)
    };
    let muted = shown.muted;
    base.on_pointer_move_local(move |s: &mut S, e, tx| {
        let at = place([e.x, e.y, e.w, e.h], 0.);
        let slide = get(s);
        // The one with a number looks the same under a pointer.
        if e.pressing || slide.pointer == Some(at) || kind == Kind::Level {
            tx.live_only();
        } else {
            slide.pointer = Some(at);
        }
    })
    .on_hover_change(move |s: &mut S, inside, _| {
        if !inside {
            get(s).pointer = None;
        }
    })
    .on_focus_change(move |s: &mut S, on, tx| get(s).keys = on && tx.focus_visible())
    .on_drag(move |s: &mut S, drag: &mut Drag, tx| {
        let hand = [drag.x, drag.y, drag.w, drag.h];
        let slide = get(s);
        if drag.phase == Phase::Down {
            let was = slide.at();
            let [x, long] = kind.along(hand);
            let off = x - was * long;
            let there = kind != Kind::Volume || !muted && was > 0. && was < 1.;
            let taken = there && off.abs() < kind.grip();
            slide.grip = if taken { off } else { 0. };
        }
        let at = place(hand, slide.grip);
        let at = if matches!(kind, Kind::Volume | Kind::Level) {
            (at * 100.).round() / 100.
        } else {
            at
        };
        let slid = match drag.phase {
            // Twice in one place is back to the middle.
            Phase::Down if kind.centred() && drag.clicks == 2 => {
                slide.held = None;
                Slid::Release(0.5)
            }
            Phase::Down => {
                slide.keys = false;
                slide.held = Some(at);
                act(s, Slid::Grab, tx);
                Slid::To(at)
            }
            Phase::Move if slide.held.is_none() => return,
            Phase::Move => {
                slide.held = Some(at);
                Slid::To(at)
            }
            Phase::Up if slide.held.take().is_none() => return,
            Phase::Up if drag.cancelled() => Slid::Cancel,
            Phase::Up => Slid::Release(at),
        };
        act(s, slid, tx);
    })
    .on_step(move |s: &mut S, steps, tx| {
        get(s).keys = true;
        act(s, Slid::Step(steps), tx);
    })
    .on_step_limit(move |s: &mut S, end, tx| {
        get(s).keys = true;
        act(s, Slid::End(end), tx);
    })
    .on_set_value(move |s: &mut S, value, tx| {
        let at = ((value - least) / (range.end - least).max(f64::EPSILON)) as f32;
        act(s, Slid::Release(at.clamp(0., 1.)), tx);
    })
}

/// The knob of `Kind::Level`: a round one that carries the number and gives a
/// little in the hand. Off, it is hollow and keeps the number that comes back.
fn numbered(look: &Look, inks: Inks, key: &str, number: &str, knob: &Knob) -> El {
    let (side, _) = Kind::Level.knob();
    let all = |el: El| el.absolute(0., 0.).size(side, side);
    let round = || all(el()).radius(side * 0.5);
    let full = look
        .low()
        .cast(round().fill(inks.ink).live_opacity(&knob.full));
    let hollow = round().border(1.5, inks.ink2).live_opacity(&knob.hollow);
    let disc = round()
        .focus_ring_for(key, 2., 3., look.ink)
        .live_scale(&knob.size)
        .child(full)
        .child(hollow);
    let figures = text(number)
        .font(crate::ui::figures::style(Type::Label.style()))
        .live_text_color(&knob.ink);
    el().size(side, side)
        .child(disc)
        // Figures have no descenders, so the middle of their line is too low.
        .child(all(row()).center().pb(1.2).child(figures))
}

/// Once round the colours, at the lightness of `Kind::Hue`'s own picks.
const HUES: [(f32, u32); 7] = [
    (0., 0xda3c3c),
    (1. / 6., 0xdada3c),
    (2. / 6., 0x3cda3c),
    (3. / 6., 0x3cdada),
    (4. / 6., 0x3c3cda),
    (5. / 6., 0xda3cda),
    (1., 0xda3c3c),
];

/// The same loading line without a slider or thumb.
pub(crate) fn loading(inks: Inks, width: f32, still: bool) -> El {
    let light = sheen(Kind::Seek, inks, width, still);
    el().size(width, Kind::Seek.height())
        .child(if still { light } else { light.fill(inks.rail) })
}

/// While the song is on its way, a light runs along the line. With reduced
/// motion the line is a little lighter instead.
fn sheen(kind: Kind, inks: Inks, width: f32, still: bool) -> El {
    let thick = kind.line(false);
    let track = el()
        .absolute(0., kind.top(thick))
        .size(width, thick)
        .radius(thick * 0.5)
        .inert()
        .a11y_hidden();
    if still {
        return track.fill(inks.ink.alpha(0.28));
    }
    let clear = inks.ink.alpha(0.);
    let light = el()
        .size(0.3 * width, thick)
        .linear_gradient(
            std::f32::consts::FRAC_PI_2,
            [(0., clear), (0.5, inks.ink.alpha(0.7)), (1., clear)],
        )
        .looping(
            LoopSpec::slide(1.4, [-1., 0.], [3.4, 0.])
                .easing(Easing::LINEAR)
                .fps(30.),
        );
    track.clip_rounded(thick * 0.5).child(light)
}
