//! A menu, or a small panel, that grows out of what was pressed. It is one
//! surface: a list that opens from a row of it takes its place, and it goes to
//! that one's size.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use rune::{BoolHandler, El, PointerButton, PointerEvent, Tx, el};

use super::opening::{LEAST, Opening, across, between, over, there, uncovered};
use super::rows::{self, Rows};
use crate::State;
use crate::ui::motion::{Followers, Swell, Tick, speed};

pub(crate) const CORNER: f32 = 16.;
/// The side of what it starts as.
const SEED: f32 = 36.;

/// What it grows out of, for a button or a cover at this place.
pub(crate) fn seed([x, y, w, h]: [f32; 4]) -> [f32; 4] {
    // A row begins with its cover.
    let middle = if w > 3. * h { h * 0.5 } else { w * 0.5 };
    [x + middle - SEED * 0.5, y + (h - SEED) * 0.5, SEED, SEED]
}

/// The left edge of a panel of this size and place. One that would cover what it came out of
/// goes beside that, where the window has the room.
pub(crate) fn beside(panel: [f32; 4], from: [f32; 4], window: f32) -> f32 {
    let ([left, top, wide, high], [x, y, w, h]) = (panel, from);
    let covers = left < x + w && left + wide > x && top < y + h && top + high > y;
    let fits = |left: &f32| *left >= 8. && left + wide + 8. <= window;
    let places = covers.then_some([x + w, x - wide]);
    let place = places.into_iter().flatten().find(fits);
    place.unwrap_or(left)
}

/// The most that lies between the presses of a double click, as Rune counts them: to
/// each side, and all round for a finger.
pub(crate) const APART: f32 = 4.;
const FINGERS: f32 = 40.;

/// The presses of the pointer in the main window, counted in runs: a double click is one.
#[derive(Default)]
pub(crate) struct Presses {
    /// Where and when the last one went down.
    last: Cell<Option<(PointerButton, PointerEvent, f64)>>,
    first: Cell<Option<Instant>>,
    run: Cell<u64>,
    /// The run that brought what a menu shows now. A key has none.
    brought: Cell<Option<u64>>,
    /// What the button was for that the last one went down on.
    aimed: Cell<Option<u64>>,
    /// Input waits for the news of this frame to be taken.
    waits: Cell<bool>,
    /// The buttons as that news found them. It is for the input of this frame only.
    before: RefCell<HashMap<Rc<str>, Before>>,
}

/// What a button is for, as a hash.
type What = dyn Fn(&State) -> u64;

/// A button that was on screen before the news of a frame.
struct Before {
    what: Rc<What>,
    was: u64,
    /// The news made it something else.
    changed: bool,
}

impl Before {
    /// What a press on it was made for: what was there, if the news has put something else
    /// there since. It changed what the button is for, or drew another one in its place. What
    /// a person did earlier in the same frame is no news.
    fn pressed(&self, s: &State, now: u64) -> u64 {
        if self.changed || (self.what)(s) != now {
            self.was
        } else {
            now
        }
    }
}

/// What the buttons of the last views are for, the latest view last.
#[derive(Default)]
struct Aims {
    all: Vec<(Rc<str>, Weak<What>)>,
    /// How many to hold before those of dropped views go.
    most: usize,
}

thread_local! {
    static AIMS: RefCell<Aims> = RefCell::default();
}

impl Presses {
    /// Before the news of a frame is taken.
    pub(crate) fn poll(&self, tx: &Tx) {
        self.waits.set(tx.input_waiting());
        self.before.borrow_mut().clear();
    }

    /// A keyboard opening has no press to consume.
    pub(crate) fn brought_by(&self, pointer: bool) {
        if pointer {
            self.opened();
        } else {
            self.closed();
        }
    }

    /// The rest of the double click that opened a dialog is not an answer.
    pub(crate) fn opened(&self) {
        self.brought.set(Some(self.run.get()));
    }

    /// A key closed what they had opened, so the next one is for itself.
    pub(crate) fn closed(&self) {
        self.brought.set(None);
    }

    /// When a press was made, in seconds. The clock is that of the frame that takes it, so two
    /// presses can seem a frame further apart than they were. Without a window there is no other.
    fn time(&self, arrived: Option<Instant>, clock: f64) -> f64 {
        let Some(at) = arrived else { return clock };
        let first = self.first.get().unwrap_or(at);
        self.first.set(Some(first));
        at.saturating_duration_since(first).as_secs_f64()
    }

    fn down(&self, button: PointerButton, at: PointerEvent, now: f64, interval: f64) {
        let last = self.last.replace(Some((button, at, now)));
        let goes_on = last.is_some_and(|(before, was, then)| {
            let (x, y) = (at.window_x - was.window_x, at.window_y - was.window_y);
            let near = if at.touch() {
                x.hypot(y) <= FINGERS
            } else {
                x.abs().max(y.abs()) <= APART
            };
            near && before == button && was.touch() == at.touch() && now - then <= interval
        });
        if !goes_on {
            self.run.set(self.run.get() + 1);
        }
    }
}

/// Counts the presses for all of the window, also while a menu keeps them from the rest.
pub(crate) fn watch() -> El {
    el().key("presses")
        .absolute(0., 0.)
        .size(0., 0.)
        .modal_exempt(true)
        .on_any_press(|s: &mut State, button, at, tx| {
            crate::preferences::announcement::input(s, tx);
            let now = s.presses.time(tx.input_time(), tx.clock());
            s.presses.down(button, at, now, tx.double_click_interval());
            // The rest of the double click that opened a list closes it, also on a heading, a
            // field or an answer that can't be chosen.
            let list = s.front.dropdown.borrow().as_ref().and_then(|f| f.open());
            if let Some(close) = list.filter(|_| !fresh_press(s)) {
                close(s);
            } else {
                tx.live_only();
            }
            s.held.pressed();
        })
}

/// What an entry does. An entry can come to lie where a menu was opened, or where
/// another list was. The rest of the double click that brought it is not for it. Any
/// other press is, however soon.
pub(crate) trait Entry {
    fn on_entry(self, act: impl Fn(&mut State, &mut Tx) + 'static) -> El;
}

impl Entry for El {
    fn on_entry(self, act: impl Fn(&mut State, &mut Tx) + 'static) -> El {
        self.on_press(move |s: &mut State, tx: &mut Tx| {
            if meant(s, tx) {
                act(s, tx);
            }
        })
    }
}

/// Rune draws the news of a frame before it gives out that frame's input. A press that
/// waited was made on what was on screen until now, so that is kept for it.
pub(crate) fn before_news(s: &State) {
    if !s.presses.waits.take() {
        return;
    }
    let all: Vec<_> = AIMS.with_borrow(|aims| {
        let held = aims.all.iter();
        held.filter_map(|(key, what)| Some((key.clone(), what.upgrade()?)))
            .collect()
    });
    let as_it_was = |(key, what): (Rc<str>, Rc<What>)| {
        let (was, changed) = (what(s), false);
        (key, Before { what, was, changed })
    };
    *s.presses.before.borrow_mut() = all.into_iter().map(as_it_was).collect();
}

/// All of the news is taken, and no input has been given out yet.
pub(crate) fn after_news(s: &State) {
    for button in s.presses.before.borrow_mut().values_mut() {
        button.changed = (button.what)(s) != button.was;
    }
}

/// A button or a row that can come to be for something else while the pointer is down on it,
/// such as the place of the next song. The press is for what it was for when it began, or for
/// nothing. A key acts at once, and the focus stays on the place.
pub(crate) trait Aimed {
    fn on_aimed_press<T: Hash>(
        self,
        what: impl Fn(&State) -> T + 'static,
        act: impl Fn(&mut State, &mut Tx) + 'static,
    ) -> El;
}

impl Aimed for El {
    fn on_aimed_press<T: Hash>(
        self,
        what: impl Fn(&State) -> T + 'static,
        act: impl Fn(&mut State, &mut Tx) + 'static,
    ) -> El {
        let what: Rc<What> = Rc::new(move |s| {
            let mut hash = DefaultHasher::new();
            what(s).hash(&mut hash);
            hash.finish()
        });
        let key = self.key_ref().map(Rc::<str>::from);
        if let Some(key) = &key {
            AIMS.with_borrow_mut(|aims| {
                if aims.all.len() >= aims.most {
                    aims.all.retain(|(_, what)| what.strong_count() > 0);
                    aims.most = aims.all.len() * 2 + 64;
                }
                aims.all.push((key.clone(), Rc::downgrade(&what)));
            });
        }
        let begins = what.clone();
        // Others may want to know of the same press, such as what reads a page ahead.
        self.chain_on_pressing_change_handler(BoolHandler::new(
            move |s: &mut State, pressed, tx: &mut Tx| {
                tx.live_only();
                if pressed {
                    let now = begins(s);
                    let before = s.presses.before.borrow();
                    let before = key.as_ref().and_then(|key| before.get(key));
                    let aimed = before.map_or(now, |button| button.pressed(s, now));
                    s.presses.aimed.set(Some(aimed));
                }
            },
        ))
        .on_press(move |s: &mut State, tx: &mut Tx| {
            if tx.press_point().is_none() || s.presses.aimed.get() == Some(what(s)) {
                act(s, tx);
            }
        })
    }
}

pub(crate) fn meant(s: &State, tx: &Tx) -> bool {
    tx.press_point().is_none() || fresh_press(s)
}

pub(crate) fn fresh_press(s: &State) -> bool {
    s.presses.brought.get() != Some(s.presses.run.get())
}

/// The rectangles it goes between.
#[derive(Clone, Copy, Default)]
struct Places {
    from: [f32; 4],
    /// The one it had before it took another list's size.
    was: [f32; 4],
    to: [f32; 4],
}

impl Places {
    /// The ground in window coordinates.
    fn at(self, at: &At) -> [f32; 4] {
        let to = between(self.was, self.to, at.turn);
        uncovered(self.from, to, at.open[0])
    }
}

#[derive(Clone, Copy, PartialEq)]
struct At {
    open: [f32; 2],
    turn: f32,
}

#[derive(Default)]
pub(crate) struct Pop {
    opening: Opening,
    /// From one list's size to the next one's.
    turn: Swell,
    places: Rc<Cell<Places>>,
    opener: Cell<Option<[f32; 4]>>,
    followers: Followers<At>,
    rows: Rows,
    /// It shows something else since its last view, and whether by the pointer.
    news: Cell<Option<bool>>,
    /// The one that was still leaving when this one was asked for.
    left: Option<Box<Self>>,
}

impl Pop {
    fn at(&self) -> At {
        At {
            open: self.opening.at(),
            turn: self.turn.value(),
        }
    }

    /// Where the control is that it hangs on, or was before that went.
    pub(crate) fn opener(&self, now: Option<[f32; 4]>) -> Option<[f32; 4]> {
        let at = now.or(self.opener.get());
        self.opener.set(at);
        at
    }

    /// Whether any of it can be seen.
    pub(crate) fn shown(&self) -> bool {
        self.opening.open() || self.opening.moving()
    }

    /// Another one takes its place, out of something else.
    pub(crate) fn restart(&mut self, reduced: bool) {
        let left = std::mem::take(self);
        self.left = left.shown().then(|| Box::new(left));
        self.open(false, reduced);
    }

    /// It is the one that was leaving, so it turns round where it is.
    pub(crate) fn resume(&mut self, reduced: bool) {
        if let Some(left) = self.left.take() {
            *self = *left;
            self.open(false, reduced);
        }
    }

    /// Whoever opens it by the keyboard has it at once. With reduced motion
    /// only its words come in.
    pub(crate) fn open(&mut self, at_once: bool, reduced: bool) {
        if !self.shown() {
            self.rows = Rows::default();
        }
        self.news.set(Some(!at_once));
        if at_once {
            self.opening.jump(true);
        } else if reduced {
            self.opening.step(true, Tick::NONE, true);
        }
        if at_once || reduced {
            self.turn.step(true, 0., Tick::NONE, false);
        }
    }

    /// Another list takes its place, from the size that it has now.
    pub(crate) fn turn(&mut self, reduced: bool) -> (Rows, f32) {
        let seen = self.turn.value();
        self.news.set(Some(true));
        let mut places = self.places.get();
        places.was = between(places.was, places.to, self.turn.value());
        self.places.set(places);
        self.turn = Swell::default();
        if reduced {
            self.opening.jump(true);
            self.turn = Swell::there();
        }
        (std::mem::take(&mut self.rows), seen)
    }

    pub(crate) fn turning(&self) -> bool {
        self.turn.value() < 1.
    }

    /// Keep a picture of the old list clipped to their common ground.
    /// Its own scroll stays put. No old command or focus target survives.
    pub(crate) fn leaving(&self, window: (f32, f32), rows: &Rows, mut old: El) -> El {
        let now = self.at();
        let places = self.places.clone();
        let shape = self.followers.live(&now, move |at| places.get().at(at));
        let places = self.places.clone();
        let back = self.followers.live(&now, move |at| {
            let [x, y, ..] = places.get().at(at);
            [-x, -y]
        });
        let ink = self
            .followers
            .live(&now, |at| (1. - at.turn) * there(at.open[0]));
        rows.show(&mut old, false, true);
        crate::frosted::plain(&mut old);
        el().size(window.0, window.1)
            .absolute(0., 0.)
            .clip_rounded(CORNER)
            .live_rect(&shape)
            .live_opacity(&ink)
            .inert()
            .a11y_hidden()
            .child(old.live_offset(&back))
    }

    /// What it holds is this large. Until that is known it is not to be seen.
    pub(crate) fn fits(&self, to: [f32; 4]) {
        let mut places = self.places.get();
        if places.to != to {
            places.to = to;
            self.places.set(places);
            self.followers.at(&self.at());
        }
    }

    /// On the first frame the ground still has the size of the button or
    /// the previous list. Its new size matters from the next step on.
    pub(crate) fn can_measure_on_layout(&self) -> bool {
        self.opening.at()[0] == 0. || self.turn.value() == 0.
    }

    /// A new list that appears at full size needs its bounds before the first paint.
    pub(crate) fn measure_on_mount(&self) -> bool {
        self.news.get().is_some() && !self.can_measure_on_layout()
    }

    /// Follow what is asked for. True once it has gone, and its view can go too.
    pub(crate) fn poll(&mut self, open: bool, tx: &mut Tx, reduced: bool, unseen: bool) -> bool {
        self.left = None;
        let (was, shown) = (self.at(), self.shown());
        let tick: Tick = (&*tx).into();
        if open && !self.opening.open() {
            self.turn.step(true, 0., tick, false);
        }
        if unseen {
            self.opening.jump(open);
        } else {
            self.opening.step(open, tick, reduced);
        }
        let travel = !reduced && !unseen;
        if shown || open {
            self.turn.step(true, speed::REVEAL, tick, travel);
        }
        let at = self.at();
        if at != was {
            self.followers.at(&at);
        }
        if self.opening.moving() || self.turn.moving() && self.shown() {
            tx.wake_after(Duration::ZERO);
        }
        shown && !self.shown()
    }

    fn brought(&self, presses: &Presses) {
        if let Some(by_pointer) = self.news.take() {
            presses.brought_by(by_pointer);
        }
    }

    /// Short menus beside text move as one, so even the first frame with
    /// a visible ground has words on it. Fade the glass separately.
    pub(crate) fn nearby(
        &self,
        presses: &Presses,
        [x, y, w, h]: [f32; 4],
        ground: El,
        inside: El,
    ) -> El {
        self.brought(presses);
        self.followers.clear();
        let at = self.at();
        let offset = self.followers.live(&at, |a| [0., 4. * (1. - a.open[0])]);
        let ink = self
            .followers
            .live(&at, |a| a.open[1].max(super::opening::LEAST));
        el().absolute(x, y)
            .size(w, h)
            .live_offset(&offset)
            .child(
                ground
                    .absolute(0., 0.)
                    .size(w, h)
                    .radius(CORNER)
                    .live_opacity(&ink),
            )
            .child(inside.live_opacity(&ink))
    }

    /// `ground` has its colour, edge and shadow, and takes no presses. `inside` lies as it will be at
    /// `rest`, in a layer as large as the window. It is `open` until it was asked to go.
    ///
    /// Only the ground moves, and each row shows while that is under it. A press takes the
    /// entry that comes to lie there, and beside what the menu will be it is for what is there.
    /// On its way out it is nobody's.
    pub(crate) fn view(
        &self,
        presses: &Presses,
        open: bool,
        window: (f32, f32),
        (from, rest): (Option<[f32; 4]>, [f32; 2]),
        ground: El,
        mut inside: El,
    ) -> El {
        self.brought(presses);
        let mut places = self.places.get();
        // What it came out of may have gone before it has.
        places.from = from.unwrap_or(places.from);
        self.places.set(places);
        self.followers.clear();
        self.rows.show(&mut inside, open, true);
        let (now, held) = (self.at(), self.places.clone());
        let shape = self.followers.live(&now, move |at| held.get().at(at));
        // The button may lie outside the menu, even behind the player bar. The words come
        // with their share of the ground, and the ground comes whole with the first of
        // them: half of it would let the page be read through the menu.
        const SEEN: f32 = 0.1;
        let held = self.places.clone();
        let words = move |at: &At| {
            let places = held.get();
            let room = rows::covered(places.at(at), places.to, 1);
            across(at.open[0]) * over(room, [super::menu::INSET, places.to[3] * 0.75])
        };
        let share = words.clone();
        let there = self
            .followers
            .live(&now, move |at| f32::from(share(at) > SEEN));
        let moving = |at: &At| at.open[0] < 1. || at.turn < 1.;
        let cut = self.followers.live(&now, move |at| f32::from(moving(at)));
        let ink = self.followers.live(&now, move |at| {
            // Reduced motion is at full size at once and still brings the words in
            // with a short fade.
            if !moving(at) {
                return at.open[1].max(LEAST);
            }
            let words = words(at);
            let words = if words > SEEN { words } else { words * 0.5 };
            (words * at.turn).clamp(LEAST, rows::ALONE)
        });
        let all = |el: El| el.absolute(0., 0.).size(window.0, window.1);
        let ground = all(ground).radius(CORNER).live_rect(&shape);
        let layer = all(el()).child(ground.live_opacity(&there)).child(
            all(el())
                .key("menu-inside")
                .live_opacity(&ink)
                .child(inside.absolute(rest[0], rest[1]))
                .child(rows::cut(&shape, &cut, CORNER)),
        );
        if open {
            layer
        } else {
            layer.inert().a11y_hidden()
        }
    }
}

/// The time that counts is that of the press. The frames that take these two are 507 ms apart.
#[cfg(test)]
#[test]
fn a_double_click_is_timed_by_its_presses_and_not_by_their_frames() {
    let start = Instant::now();
    for (second, frame, goes_on) in [(507, 0.52, true), (622, 0.6267, false)] {
        let presses = Presses::default();
        let runs = [(12, 0.0133), (second, frame)].map(|(ms, clock)| {
            let arrived = start + Duration::from_millis(ms);
            let now = presses.time(Some(arrived), clock);
            presses.down(PointerButton::Primary, PointerEvent::default(), now, 0.5);
            presses.run.get()
        });
        assert_eq!(runs[0] == runs[1], goes_on, "the second at {second} ms");
    }
}
