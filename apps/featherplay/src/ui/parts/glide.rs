//! A list whose order changes. What was in sight goes from its old place to
//! its new one, and what is new comes in once the others have made room.
//! Nothing is laid out for it: each is drawn beside where it already is.
use std::collections::{HashMap, HashSet};

use rune::{El, Live};

use crate::ui::motion::{Swell, Tick, speed};

/// Where each of them stands in the window, by name.
pub(crate) type Places = HashMap<String, [f32; 2]>;

/// How far the others have come when what is new begins to show.
const ROOM: f32 = 0.75;

/// A second Delete must not restart a row that is already on its way out.
struct Fade {
    ink: Swell,
    opacity: Live<f32>,
    back: bool,
}

pub(crate) struct Glide {
    way: Swell,
    from: HashMap<String, (Live<[f32; 2]>, [f32; 2])>,
    ink: Swell,
    shows: Live<f32>,
    new: HashSet<String>,
    fades: HashMap<String, Fade>,
}

impl Default for Glide {
    fn default() -> Self {
        Self {
            way: Swell::default(),
            from: HashMap::new(),
            ink: Swell::default(),
            shows: Live::new(1.),
            new: HashSet::new(),
            fades: HashMap::new(),
        }
    }
}

impl Glide {
    fn left(&self, name: &str) -> [f32; 2] {
        let left = 1. - self.way.value();
        self.from
            .get(name)
            .map_or([0.; 2], |(_, d)| d.map(|d| d * left))
    }

    /// The same list in another order. One that is still on its way goes on
    /// from where it is.
    pub(crate) fn go(&mut self, old: &Places, new: &Places) {
        let mut from = HashMap::new();
        let mut fresh = HashSet::new();
        for (name, to) in new {
            let Some(at) = old.get(name) else {
                fresh.insert(name.clone());
                continue;
            };
            let left = self.left(name);
            let by = [at[0] - to[0] + left[0], at[1] - to[1] + left[1]];
            if by != [0.; 2] {
                from.insert(name.clone(), (Live::new(by), by));
            }
        }
        self.way.step(from.is_empty(), 0., Tick::NONE, false);
        self.ink.step(fresh.is_empty(), 0., Tick::NONE, false);
        self.shows.set(self.ink.value());
        (self.from, self.new) = (from, fresh);
    }

    /// These go out before the others take their places.
    pub(crate) fn leave(&mut self, names: impl IntoIterator<Item = String>) {
        for name in names {
            let fade = self.fades.entry(name).or_insert_with(|| Fade {
                ink: Swell::there(),
                opacity: Live::new(1.),
                back: false,
            });
            fade.back = false;
        }
    }

    pub(crate) fn leaves(&self, name: &str) -> bool {
        self.fades.get(name).is_some_and(|fade| !fade.back)
    }

    /// Undo can arrive while a row is still fading out in its old place.
    pub(crate) fn restore(&mut self, name: &str) {
        if let Some(fade) = self.fades.get_mut(name)
            && !fade.back
        {
            fade.ink = Swell::from(fade.ink.value());
            fade.back = true;
        }
    }

    pub(crate) fn moving(&self) -> bool {
        !(self.fades.is_empty() && self.from.is_empty() && self.new.is_empty())
    }

    pub(crate) fn on(&self, name: &str, el: El) -> El {
        let el = if let Some((offset, _)) = self.from.get(name) {
            el.live_offset(offset)
        } else {
            el
        };
        if let Some(fade) = self.fades.get(name) {
            el.live_opacity(&fade.opacity)
        } else if self.new.contains(name) {
            el.live_opacity(&self.shows)
        } else {
            el
        }
    }

    /// Whether something still moves, and what has gone out by now.
    pub(crate) fn step(&mut self, tick: Tick, still: bool, reduced: bool) -> (bool, Vec<String>) {
        let mut moving = false;
        let mut gone = Vec::new();
        self.fades.retain(|_, fade| {
            fade.ink.step(fade.back, speed::TOUCH, tick, !still);
            fade.opacity.set(fade.ink.value());
            moving |= fade.ink.moving();
            !fade.back || fade.ink.moving()
        });
        // Close the gaps together once all the departing rows have faded.
        if !moving && !self.fades.is_empty() {
            gone.extend(self.fades.drain().map(|(name, _)| name));
        }
        if self.from.is_empty() && self.new.is_empty() {
            return (moving, gone);
        }
        if !self.way.open() || self.way.moving() {
            self.way.step(true, speed::MOVE, tick, !still && !reduced);
            let left = 1. - self.way.value();
            for (offset, by) in self.from.values() {
                offset.set(by.map(|d| d * left));
            }
        }
        if self.way.value() >= ROOM {
            self.ink.step(true, speed::MARK, tick, !still);
            self.shows.set(self.ink.value());
        }
        let rests = |swell: Swell| swell.open() && !swell.moving();
        if rests(self.way) && rests(self.ink) {
            self.from.clear();
            self.new.clear();
        } else {
            moving = true;
        }
        (moving, gone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(names: &[&str]) -> Places {
        let at = |(i, name): (usize, &&str)| ((*name).to_owned(), [0., i as f32 * 40.]);
        names.iter().enumerate().map(at).collect()
    }

    #[test]
    fn quick_removals_and_undo_continue_from_the_current_opacity() {
        let mut glide = Glide::default();
        glide.leave(["a".into()]);
        let step = |glide: &mut Glide, frame| {
            let now = frame as f64 / 120.;
            glide.step(Tick { now, frame }, false, false)
        };
        for frame in 0..6 {
            step(&mut glide, frame);
        }
        let opacity = glide.fades["a"].ink.value();
        assert!(opacity > 0. && opacity < 1.);
        glide.leave(["b".into()]);
        step(&mut glide, 6);
        assert!(glide.fades["a"].ink.value() < opacity);
        assert_eq!(glide.fades["b"].ink.value(), 1.);
        step(&mut glide, 7);
        let mut last = glide.fades["b"].ink.value();
        assert!(last > 0. && last < 1.);
        glide.restore("b");
        assert_eq!(glide.fades["b"].ink.value(), last);
        let mut gone = Vec::new();
        for frame in 8..120 {
            gone.extend(step(&mut glide, frame).1);
            if let Some(fade) = glide.fades.get("b") {
                assert!(fade.ink.value() >= last);
                last = fade.ink.value();
            }
        }
        assert_eq!(gone, ["a"]);
        assert!(!glide.moving());
    }

    /// Where a row is drawn never jumps, also when the order changes again
    /// half-way, and everything rests where the list has it.
    #[test]
    fn a_row_goes_on_from_where_it_is_drawn() {
        let mut glide = Glide::default();
        let lists = [places(&["a", "b", "c"]), places(&["b", "c", "d"])];
        let drawn = |glide: &Glide, list: &Places, name: &str| list[name][1] + glide.left(name)[1];
        let mut now = 0.;
        let mut last = drawn(&glide, &lists[0], "c");
        glide.go(&lists[0], &lists[1]);
        for frame in 0..60 {
            let list = &lists[usize::from(frame < 6)];
            if frame == 6 {
                assert!(last > 40. && last < 80., "half-way: {last}");
                glide.go(&lists[1], &lists[0]);
            }
            now += 1. / 120.;
            glide.step(Tick { now, frame }, false, false);
            let at = drawn(&glide, list, "c");
            assert!(
                (at - last).abs() < 12.,
                "from {last} to {at} in frame {frame}"
            );
            last = at;
        }
        assert_eq!(last, 80.);
        assert!(glide.from.is_empty() && glide.new.is_empty());
    }
}
