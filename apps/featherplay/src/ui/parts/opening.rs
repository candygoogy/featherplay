//! What opens out of its own button and goes back into it. The surface is laid
//! out as it will be and a rounded box uncovers it. What it holds hangs on the
//! corner that leads, and each part shows as soon as there is room for it. So
//! nothing is laid out again, and between two views only live values move.

use rune::live::LiveValue;
use rune::{El, Live, el};

use crate::ui::motion::{Followers, Motion, Swell, Tick, speed};

/// There and back: of the box, and of what it holds.
const SIZE: [f32; 2] = [speed::REVEAL, speed::CLOSE];
const INK: [f32; 2] = [speed::MARK, speed::TOUCH];
/// Below this Rune gives an element no presses.
pub(crate) const LEAST: f32 = 0.002;

/// The movement of its size, and of what makes room for it.
pub(crate) fn pace() -> Motion {
    let [there, back] = SIZE;
    Motion::paced(there, back)
}

/// The room names take to come, and the share of its width at which a surface
/// shows what stands at its right end.
const NAMES: f32 = 40.;
const ENDS: [f32; 2] = [0.93, 0.99];

/// From 0 to 1 over a range, without a corner at either end.
pub(crate) fn over(value: f32, [from, to]: [f32; 2]) -> f32 {
    let k = ((value - from) / (to - from)).clamp(0., 1.);
    k * k * (3. - 2. * k)
}

/// How far what lies on a surface is to be seen, by the room there is: covers
/// and icons at once, names from a width on, and what ends a row last.
#[derive(Clone)]
pub(crate) struct Parts {
    names: Live<f32>,
    ends: Live<f32>,
}

impl Default for Parts {
    fn default() -> Self {
        Self {
            names: Live::new(1.),
            ends: Live::new(1.),
        }
    }
}

impl Parts {
    /// The surface is this wide now, will be `whole`, and has names from `from`.
    pub(crate) fn fit(&self, now: f32, whole: f32, from: f32) {
        let from = from.min(whole - NAMES);
        self.names.set(over(now, [from, from + NAMES]));
        self.ends.set(over(now, ENDS.map(|share| share * whole)));
    }

    pub(crate) fn name(&self, el: El) -> El {
        el.live_opacity(&self.names)
    }

    pub(crate) fn end(&self, el: El) -> El {
        el.live_opacity(&self.ends)
    }
}

/// How far one is open. Step it in every poll.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Opening {
    size: Motion,
    ink: Swell,
}

impl Default for Opening {
    fn default() -> Self {
        Self {
            size: pace(),
            ink: Swell::default(),
        }
    }
}

impl Opening {
    /// With reduced motion it is there at once, its words fade in, and it
    /// leaves at once.
    pub(crate) fn step(&mut self, open: bool, tick: Tick, reduced: bool) {
        self.size.follow(open, tick, !reduced);
        let end = usize::from(!open);
        self.ink.step(open, INK[end], tick, open || !reduced);
    }

    /// Without a button to grow out of only its ink comes and goes.
    pub(crate) fn fade(&mut self, open: bool, tick: Tick) {
        self.size.follow(open, tick, false);
        self.ink.step(open, INK[usize::from(!open)], tick, true);
    }

    /// It gives its place to a question, and gets it back. The page would show through both
    /// if it went faster than that comes, or came slower than that goes.
    pub(crate) fn aside(&mut self, open: bool, tick: Tick) {
        self.size.follow(open, tick, false);
        let speed = if open { speed::TOUCH } else { speed::REVEAL };
        self.ink.step(open, speed, tick, true);
    }

    /// Arrive without travel.
    pub(crate) fn jump(&mut self, open: bool) {
        self.size.jump(open);
        self.ink.step(open, 0., Tick::NONE, false);
    }

    pub(crate) fn open(&self) -> bool {
        self.size.open()
    }

    pub(crate) fn moving(&self) -> bool {
        self.size.moving() || self.ink.moving()
    }

    /// The size and the ink, each from 0 to 1.
    pub(crate) fn at(&self) -> [f32; 2] {
        [self.size.value(), self.ink.value()]
    }
}

/// Draws one from what moves in a view. `read` finds its `Opening::at` there.
pub(crate) struct Follow<'a, A> {
    followers: &'a Followers<A>,
    now: A,
    read: fn(&A) -> [f32; 2],
}

impl<'a, A: 'static> Follow<'a, A> {
    pub(crate) fn new(followers: &'a Followers<A>, now: A, read: fn(&A) -> [f32; 2]) -> Self {
        Self {
            followers,
            now,
            read,
        }
    }

    fn live<T: LiveValue>(&self, value: impl Fn([f32; 2]) -> T + 'static) -> Live<T> {
        let read = self.read;
        self.followers.live(&self.now, move |at| value(read(at)))
    }

    /// `from` is the button, seen from the top left of the surface, which is
    /// `size` large in the end. `ground` has its colour, edge and shadow, and
    /// `inside` everything on it, in its last place.
    pub(crate) fn sheet(
        &self,
        from: [f32; 4],
        size: (f32, f32),
        corner: f32,
        ground: El,
        inside: El,
    ) -> El {
        let rect = move |k: f32| between(from, [0., 0., size.0, size.1], k);
        let all = |el: El| el.absolute(0., 0.).size(size.0, size.1);
        let shape = self.live(move |[size, _]| rect(size));
        let back = self.live(move |[size, _]| {
            let [x, y, ..] = rect(size);
            [-x, -y]
        });
        let there = self.live(|[size, _]| there(size));
        all(el())
            .live_opacity(&there)
            // Its shadow lies outside what cuts the rest.
            .child(all(ground).radius(corner).live_rect(&shape))
            .child(
                all(el())
                    .clip_rounded(corner)
                    .live_rect(&shape)
                    .child(all(inside).live_offset(&back)),
            )
    }
}

/// Its opacity while it is this far open: the circle it starts from does not
/// pop, and takes presses from the first frame.
pub(crate) fn there(size: f32) -> f32 {
    (20. * size).clamp(LEAST, 1.)
}

/// From one rectangle to another, each its left, its top and its size.
pub(crate) fn between(from: [f32; 4], to: [f32; 4], k: f32) -> [f32; 4] {
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * k)
}

pub(super) fn across(k: f32) -> f32 {
    1. - (1. - k).powi(4)
}

/// The box of a menu on its way. It is wide before it is high, so that its first row
/// is there almost at once.
pub(crate) fn uncovered(from: [f32; 4], to: [f32; 4], k: f32) -> [f32; 4] {
    let [_, y, _, h] = between(from, to, k);
    let [x, _, w, _] = between(from, to, across(k));
    [x, y, w, h]
}

/// A surface that grows out of a button and may take other shapes later. It
/// lies in a layer as large as the window.
pub(crate) struct Surface<'a, A, R, P> {
    pub followers: &'a Followers<A>,
    pub now: A,
    pub window: (f32, f32),
    /// Its corners, in every shape. In a small one they are half its side.
    pub corner: f32,
    /// How far it is open.
    pub size: fn(&A) -> f32,
    /// How far what it holds is to be seen.
    pub ink: fn(&A) -> f32,
    /// The rectangle that is uncovered.
    pub rect: R,
    /// Where what it holds is, and where that is laid out.
    pub place: P,
    pub rest: [f32; 2],
    /// What it holds comes out of nothing over this much below its upper edge
    /// and above its lower one, until it is open.
    pub soft: [f32; 2],
}

impl<A, R, P> Surface<'_, A, R, P>
where
    A: 'static,
    R: Fn(&A) -> [f32; 4] + Clone + 'static,
    P: Fn(&A) -> [f32; 2] + 'static,
{
    /// `ground` has its colour, edge and shadow and takes the presses. `inside`
    /// is everything on it, as large as it is laid out.
    pub(crate) fn view(self, ground: El, inside: El) -> El {
        let Self {
            size,
            ink,
            rect,
            place,
            ..
        } = self;
        let all = |el: El| el.absolute(0., 0.).size(self.window.0, self.window.1);
        let shape = self.followers.live(&self.now, rect.clone());
        // Each fades by itself: a blur inside a faded layer would find nothing
        // behind it.
        let seen = self.followers.live(&self.now, move |at| {
            (there(size(at)) * ink(at)).clamp(LEAST, 1.)
        });
        let there = self.followers.live(&self.now, move |at| there(size(at)));
        let (rest, soft) = (self.rest, self.soft);
        // By then the soft edges lie outside.
        let gone = move |at: &A| over(size(at), [0.8, 1.]);
        let within = {
            let rect = rect.clone();
            self.followers.live(&self.now, move |at| {
                let ([.., w, h], gone) = (rect(at), gone(at));
                [0., -soft[0] * gone, w, h + (soft[0] + soft[1]) * gone]
            })
        };
        let ride = self.followers.live(&self.now, move |at| {
            let ([x, y, ..], place) = (rect(at), place(at));
            let up = soft[0] * gone(at);
            [place[0] - rest[0] - x, place[1] - rest[1] - y + up]
        });
        let mut inside = inside.absolute(rest[0], rest[1]).live_offset(&ride);
        if soft != [0.; 2] {
            inside = all(el())
                .clip_fade(0., soft[0], 0., soft[1])
                .live_rect(&within)
                .child(inside);
        }
        all(el())
            // Its shadow lies outside what cuts the rest.
            .child(
                all(ground)
                    .radius(self.corner)
                    .live_rect(&shape)
                    .live_opacity(&there),
            )
            .child(
                all(el())
                    .clip_rounded(self.corner)
                    .live_rect(&shape)
                    .live_opacity(&seen)
                    .child(inside),
            )
    }
}
