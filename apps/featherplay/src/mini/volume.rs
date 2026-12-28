//! The volume grows out of its button, inside the window. The wheel over the
//! player and the keys on the button show it for a while.

use rune::{El, Key, KeyEvent, Mods, Tx, WakeKey, WheelEvent, canvas_live, el};

use super::moves::At;
use super::{Command, Frame, Target};
use crate::controls::Turned;
use crate::ui::look::Look;
use crate::ui::motion::{self, Followers, Swell, Trail, speed};
use crate::ui::parts::button::{self, On, Spot};
use crate::ui::parts::opening::{Follow, Opening};
use crate::ui::parts::slide::{Kind, Range, Shown, Slid, Slide, slide};
use crate::ui::parts::{Inks, Say};

const BUTTON: &str = "mini-volume";
const SLIDER: &str = "mini-level";
/// The buttons that it lies over while it is open.
const UNDER: [&str; 5] = [
    "mini-size",
    "mini-dislike",
    "mini-close",
    "mini-pin",
    "mini-open",
];
/// A pointer that rests on the button opens it.
const OPENS: f64 = 0.25;
/// It stays this long after the pointer has left,
const LEAVES: f64 = 0.4;
/// and this long after the last change by the wheel or a key.
const RESTS: f64 = 1.5;
/// One step of a wheel, in points.
const NOTCH: f32 = 60.;
const WAKE: WakeKey = WakeKey::new(u64::from_be_bytes(*b"mini-vol"));

#[derive(Default)]
pub(super) struct Volume {
    open: bool,
    /// The pointer is on the button, and on the slider.
    over: [bool; 2],
    /// The keyboard is on the slider.
    within: bool,
    /// The one of those under it that has the focus, and keeps it.
    keeps: Option<&'static str>,
    due: Option<f64>,
    until: f64,
    wake: Option<f64>,
    opening: Opening,
    pub slide: Slide,
    /// What is left of a wheel's turn, less than one step.
    turned: f32,
    level: Trail,
    off: Swell,
    taken: Swell,
    told: Option<(u8, bool)>,
}

impl Volume {
    pub(super) fn open(&self) -> bool {
        self.open
    }

    /// Whether it takes this button's presses and its place in the order of Tab.
    pub(super) fn covers(&self, key: &str) -> bool {
        self.open && self.keeps != Some(key)
    }

    pub(super) fn shown(&self) -> bool {
        self.open || self.opening.moving()
    }

    pub(super) fn moving(&self) -> bool {
        self.opening.moving() || self.level.moving() || self.off.moving() || self.taken.moving()
    }

    pub(super) fn at(&self) -> ([f32; 2], f32, f32) {
        (self.opening.at(), self.level.value(), self.off.value())
    }

    #[cfg(all(test, feature = "probe"))]
    pub(super) fn show(&mut self, now: f64) {
        self.changed(now + 100.);
    }

    /// Something changed it: it shows for a while.
    fn changed(&mut self, now: f64) {
        self.open = true;
        self.until = self.until.max(now + RESTS);
    }

    /// Escape: it closes first. Whether it was open, and in the hand.
    pub(super) fn dismiss(&mut self) -> [bool; 2] {
        let was = self.open;
        self.open = false;
        self.due = None;
        self.until = 0.;
        self.over = [false; 2];
        [was, self.slide.let_go()]
    }

    /// Move everything on. Whether the view changed.
    pub(super) fn poll(&mut self, frame: &Frame, jump: bool, reduced: bool, tx: &mut Tx) -> bool {
        let now = tx.clock();
        let (level, off) = frame.volume;
        let was = (self.shown(), self.open, self.told, self.keeps);
        self.keeps = UNDER.into_iter().find(|key| tx.focused() == Some(key));
        self.told = Some(((level * 100.).round() as u8, off));
        if self.due.is_some_and(|at| now >= at) {
            self.due = None;
            self.open = true;
        }
        let held = self.slide.held();
        if held {
            self.until = self.until.max(now + LEAVES);
        }
        let stays = held || self.within || self.over != [false; 2];
        if !stays && now >= self.until {
            self.open = false;
        }
        let leaves = (self.open && !stays).then_some(self.until);
        let wake = self.due.or(leaves);
        if self.wake != wake {
            self.wake = wake;
            match wake {
                Some(at) => tx.wake_at_key(WAKE, at),
                None => tx.cancel_wake(WAKE),
            }
        }
        self.opening.step(self.open, (&*tx).into(), reduced);
        let shown = was.0 && !jump;
        if shown && !held && !reduced {
            self.level.go(level, speed::TOUCH, now);
        } else {
            self.level.jump(level);
        }
        self.level.step(now);
        self.off.step(off, speed::MARK, (&*tx).into(), !jump);
        self.taken.step(held, speed::TOUCH, (&*tx).into(), !reduced);
        let [risen, _] = self.opening.at();
        self.slide.pose(risen, self.off.value(), self.taken.value());
        self.slide.set(self.level.value(), &[]);
        (self.shown(), self.open, self.told, self.keeps) != was
    }
}

fn hover<T: Target>(part: usize) -> impl Fn(&mut T, bool, &mut Tx) {
    move |m, inside, tx| {
        let now = tx.clock();
        let v = &mut m.moves().volume;
        v.over[part] = inside;
        if inside && !v.open {
            v.due = Some(now + OPENS);
        } else if v.over == [false; 2] {
            v.due = None;
            v.until = v.until.max(now + LEAVES);
        }
        tx.request_poll();
    }
}

fn change<T: Target>(m: &mut T, turned: Turned, tx: &mut Tx) {
    m.moves().volume.changed(tx.clock());
    m.issue(Command::Volume(turned));
    tx.request_poll();
}

/// The arrows take the listener's own step, and with Shift the smallest.
fn key<T: Target>(m: &mut T, event: &KeyEvent, tx: &mut Tx) -> bool {
    let turned = match (&event.key, event.mods) {
        (Key::Up | Key::Right, Mods::NONE) => Turned::Step(1),
        (Key::Down | Key::Left, Mods::NONE) => Turned::Step(-1),
        (Key::Up | Key::Right, Mods::SHIFT) => Turned::By(1),
        (Key::Down | Key::Left, Mods::SHIFT) => Turned::By(-1),
        (Key::PageUp, Mods::NONE) => Turned::By(10),
        (Key::PageDown, Mods::NONE) => Turned::By(-10),
        _ => return false,
    };
    if !m.moves().volume.slide.held() {
        change(m, turned, tx);
    }
    true
}

/// The wheel over the player.
pub(super) fn wheel<T: Target>(m: &mut T, e: WheelEvent, tx: &mut Tx) -> bool {
    if e.cancelled || e.momentum || e.touch || !e.dy.is_finite() || e.dy == 0. {
        return false;
    }
    let v = &mut m.moves().volume;
    if v.slide.held() {
        return true;
    }
    v.turned += e.ticks.unwrap_or(e.dy / NOTCH);
    let steps = v.turned.trunc();
    v.turned -= steps;
    if steps == 0. {
        tx.live_only();
        return true;
    }
    change(m, Turned::Step(steps as i32), tx);
    true
}

fn slid<T: Target>(m: &mut T, slid: Slid, tx: &mut Tx) {
    m.issue(Command::Volume(match slid {
        Slid::Grab => Turned::Grab,
        Slid::To(at) => Turned::To(at),
        Slid::Release(at) => Turned::Set(at),
        Slid::Cancel => Turned::Cancel,
        Slid::Step(steps) => Turned::Step(steps),
        Slid::End(end) => Turned::Set(f32::from(end)),
    }));
    tx.request_poll();
}

impl Frame {
    /// The button, and what opens out of it: the first lies under the second.
    /// Both are drawn from the top left of the capsule.
    pub(super) fn volume<T: Target>(
        &self,
        look: &Look,
        v: &Volume,
        followers: &Followers<At>,
        at: &At,
    ) -> El {
        let size = (36., self.layout.volume);
        let (level, off) = self.volume;
        let percent = format!("{} %", (level * 100.).round());
        let mut all = el().size(size.0, size.1);
        let from = [0., size.1 - size.0, size.0, size.0];
        let follow = Follow::new(followers, *at, |at: &At| at.volume);
        if v.shown() {
            let ground = look.low().paint(el().fill(look.float).hit());
            all = all.child(follow.sheet(from, size, size.0 * 0.5, ground, el()));
        }
        let name = super::view::tr(if off { "Unmute" } else { "Mute" });
        let speaker = |size: f32, ink| {
            let draw = |ink| {
                let shape = followers.shape(at, move |at, shape| {
                    let shape = crate::controls::speaker(shape, at.level, at.off, ink);
                    button::in_points(shape, size)
                });
                canvas_live(&shape).absolute(0., 0.).size(size, size)
            };
            let over = draw(look.ink)
                .group_opacity(0., 1.)
                .group_motion(motion::HOVER, motion::HOVER);
            el().size(size, size)
                .inert()
                .a11y_hidden()
                .child(draw(ink))
                .child(over)
        };
        let inks = Inks::plain(look);
        let button = button::marked(
            look,
            inks,
            Spot::Tool,
            Say::new(BUTTON, name),
            On::Never,
            speaker,
        );
        // The capsule says more than a tip would.
        let button = button
            .help("")
            .description(format!("{}, {percent}", super::view::tr("Volume")))
            .expanded(v.open)
            .absolute(0., size.1 - size.0)
            .on_hover_change(hover::<T>(0))
            .on_key(key::<T>)
            .on_press(|m: &mut T, tx: &mut Tx| {
                if !tx.key_repeat() {
                    let now = tx.clock();
                    let v = &mut m.moves().volume;
                    if v.open {
                        v.until = v.until.max(now + RESTS);
                    }
                    m.issue(Command::Volume(Turned::Mute));
                    tx.request_poll();
                }
            });
        if !v.shown() {
            return all.child(button);
        }
        // The slider's own box is wider than the capsule.
        let wide = Kind::Level.height();
        let long = size.1 - size.0;
        let side = (wide - size.0) * 0.5;
        let cover = |drawn: El| {
            // The knob rises with the top edge, and shows once there is room.
            let ink = followers.live(at, |at: &At| {
                let [size, ink] = at.volume;
                ink * ((size - 0.12) / 0.3).clamp(0., 1.)
            });
            let drawn = el().absolute(-side, 0.).size(wide, long).child(drawn);
            let sheet = follow.sheet(
                from,
                size,
                size.0 * 0.5,
                el(),
                el().live_opacity(&ink).child(drawn),
            );
            el().absolute(side, 0.)
                .size(size.0, size.1)
                .inert()
                .child(sheet)
        };
        let number = format!("{}", (level * 100.).round());
        let line = slide::<T>(
            look,
            inks,
            Kind::Level,
            Say::new(SLIDER, super::view::tr("Volume")),
            long,
            Range {
                now: f64::from(level * 100.),
                end: 100.,
                step: 1.,
                said: &percent,
            },
            &v.slide,
            Shown {
                muted: off,
                number: &number,
                cover: Some(&cover),
                still: self.reduced,
                ..Shown::default()
            },
            |m| &mut m.moves().volume.slide,
            slid::<T>,
        );
        let around = el().absolute(-side, 0.).size(wide, long).hit().child(line);
        let around = if v.open {
            around
                .on_hover_change(hover::<T>(1))
                .on_focus_within_change(|m: &mut T, within, tx| {
                    let on = within && tx.focus_visible();
                    let now = tx.clock();
                    let v = &mut m.moves().volume;
                    if v.within && !on {
                        v.until = now;
                    }
                    v.within = on;
                    tx.request_poll();
                })
        } else {
            around.inert()
        };
        all.child(button).child(around)
    }
}
