//! How the Library's lists come: another kind from the side its tab lies on,
//! and what is waited for only once that has taken a while.
use std::time::Duration;

use rune::{El, Live, Tx, WakeKey};

use super::super::Fill;
use super::{Page, State, empty_groups};
use crate::ui::motion::{PATIENCE, Swell, Tick, speed};

const REACH: f32 = 12.;
/// A refresh already has something to show. Only mention a long wait.
const SLOW: f64 = 3.;
const HINT: WakeKey = WakeKey::new(u64::from_be_bytes(*b"listHint"));

pub(super) struct Ink {
    swell: Swell,
    live: Live<f32>,
}

impl Default for Ink {
    fn default() -> Self {
        Self::at(false)
    }
}

impl Ink {
    fn at(value: bool) -> Self {
        let mut swell = Swell::default();
        swell.step(value, 0., Tick::NONE, false);
        Self {
            swell,
            live: Live::new(swell.value()),
        }
    }

    pub(super) fn jump(&mut self, value: bool) {
        self.swell.step(value, 0., Tick::NONE, false);
        self.live.set(self.swell.value());
    }

    fn arrive(&mut self, tick: Tick) -> bool {
        self.go(true, speed::MARK, tick)
    }

    pub(super) fn go(&mut self, open: bool, omega: f32, tick: Tick) -> bool {
        self.swell.step(open, omega, tick, true);
        self.live.set(self.swell.value());
        self.swell.moving()
    }

    pub(super) fn value(&self) -> f32 {
        self.swell.value()
    }

    pub(super) fn moving(&self) -> bool {
        self.swell.moving()
    }

    pub(super) fn on(&self, el: El) -> El {
        if self.swell.value() < 1. {
            self.out(el)
        } else {
            el
        }
    }

    /// The same for what is about to go: it follows from the start.
    pub(super) fn out(&self, el: El) -> El {
        el.live_opacity(&self.live)
    }
}

/// One list: since when it is waited for, what keeps its place, and itself.
struct List {
    since: Option<f64>,
    place: Ink,
    ink: Ink,
}

pub(crate) struct Coming {
    lists: [List; 4],
    waiting_for: Option<(Page, u64)>,
    side: f32,
    way: Swell,
    offset: Live<[f32; 2]>,
    ink: Ink,
    /// What stands beside the lists, after a failure.
    aside: Ink,
}

impl Default for Coming {
    fn default() -> Self {
        let mut way = Swell::default();
        way.step(true, 0., Tick::NONE, false);
        Self {
            waiting_for: None,
            lists: std::array::from_fn(|_| List {
                since: None,
                place: Ink::at(false),
                ink: Ink::at(true),
            }),
            side: 0.,
            way,
            offset: Live::new([0.; 2]),
            ink: Ink::at(true),
            aside: Ink::at(true),
        }
    }
}

impl Coming {
    /// Another kind, whose tab is `side` of the last one.
    pub(in crate::browse) fn turn(&mut self, side: f32) {
        self.side = side;
        self.way.step(false, 0., Tick::NONE, false);
        self.offset.set([REACH * side, 0.]);
        self.ink.jump(false);
        for list in &mut self.lists {
            list.since = None;
            list.place.jump(false);
            list.ink.jump(true);
        }
    }

    /// The first rows of a list are here. They come in where its place was
    /// seen, or the words of a failure, and are there at once where not.
    pub(in crate::browse) fn here(&mut self, group: usize, failed: bool) {
        if let Some(list) = self.lists.get_mut(group)
            && (failed || list.place.swell.value() > 0.)
        {
            list.ink.jump(false);
        }
        if failed {
            self.aside.jump(false);
        }
    }

    pub(super) fn body(&self, el: El) -> El {
        let el = if self.way.moving() || self.way.value() < 1. {
            el.live_offset(&self.offset)
        } else {
            el
        };
        self.ink.on(el)
    }

    /// What changes with the list and stays where it is.
    pub(super) fn fresh(&self, el: El) -> El {
        self.ink.on(el)
    }

    pub(crate) fn place(&self, group: usize, el: El) -> El {
        // The waiting shape can already be fully visible when the answer
        // arrives. Keep its outgoing opacity live until the list takes over.
        el.live_opacity(&self.lists[group.min(3)].place.live)
    }

    /// Whether a place shows, or did until now.
    pub(crate) fn seen(&self) -> bool {
        self.lists[0].place.value() > 0.
    }

    pub(super) fn replacing(&self) -> bool {
        let list = &self.lists[0];
        list.place.value() > 0. && list.ink.value() < 1.
    }

    /// Whether they come where a failure stood, under a head that was there.
    pub(super) fn headed(&self) -> bool {
        self.aside.value() < 1.
    }

    pub(super) fn aside(&self, el: El) -> El {
        self.aside.on(el)
    }

    pub(super) fn cards(&self, group: usize, el: El) -> El {
        self.lists[group.min(3)].ink.on(el)
    }
}

pub(in crate::browse) fn poll(s: &mut State, tx: &mut Tx) {
    let page = s.library();
    let library = matches!(page, Page::Library | Page::List | Page::Search);
    let waiting_for = match page {
        Page::Home | Page::Explore | Page::History if s.home.waiting() => {
            Some((page, s.home.prepare_generation()))
        }
        Page::Stats if s.stats.waiting() => Some((page, 0)),
        Page::List | Page::Search => Some((page, s.browse.visit)),
        _ => None,
    };
    let b = &s.browse;
    let empty = b.task.is_some()
        && empty_groups(s)
        && (page != Page::Library || b.content.groups.is_empty());
    let waits: [Option<f64>; 4] = std::array::from_fn(|i| {
        if !library {
            return (i == 0 && waiting_for.is_some()).then_some(PATIENCE);
        }
        if b.content.all {
            let g = b.content.groups.get(i)?;
            if g.rows.len() == 0 {
                (g.fill == Fill::Waiting).then_some(PATIENCE)
            } else {
                g.fill.pending().then_some(SLOW)
            }
        } else {
            (i == 0 && empty).then_some(PATIENCE)
        }
    });
    let still = s.hidden || (!library && waiting_for.is_none());
    let reduced = s.wheel.reduced.get();
    let tick: Tick = (&*tx).into();
    let coming = &mut s.browse.shelf.coming;
    if waiting_for != coming.waiting_for {
        coming.waiting_for = waiting_for;
        coming.lists[0].since = None;
        coming.lists[0].place.jump(false);
    }
    let mut moving = false;
    let mut next: Option<f64> = None;
    for (list, waits) in coming.lists.iter_mut().zip(waits) {
        if let Some(delay) = waits {
            let since = *list.since.get_or_insert(tick.now);
            let due = since + delay;
            if tick.now < due && !still {
                if delay == SLOW && list.place.value() > 0. {
                    list.place.jump(false);
                }
                next = Some(next.map_or(due, |at| at.min(due)));
            } else if reduced || still {
                list.place.jump(true);
            } else {
                moving |= list.place.arrive(tick);
            }
        } else {
            list.since = None;
            if list.place.swell.value() > 0. {
                list.place.swell.step(
                    false,
                    speed::TOUCH,
                    tick,
                    !still && !reduced && list.ink.swell.value() < 1.,
                );
                list.place.live.set(list.place.swell.value());
                moving |= list.place.swell.moving();
            }
        }
        if list.ink.swell.value() < 1. {
            if still || reduced {
                list.ink.jump(true);
            }
            moving |= list.ink.arrive(tick);
        }
    }
    // One deadline for all lists. A reply can remove the earliest hint or all of them.
    match next {
        Some(at) => tx.wake_at_key(HINT, at),
        None => tx.cancel_wake(HINT),
    }
    if coming.aside.value() < 1. {
        if still {
            coming.aside.jump(true);
        }
        moving |= coming.aside.arrive(tick);
    }
    if coming.way.value() < 1. || coming.ink.swell.value() < 1. {
        coming.way.step(true, speed::MOVE, tick, !still && !reduced);
        let left = 1. - coming.way.value();
        coming.offset.set([REACH * coming.side * left, 0.]);
        if still {
            coming.ink.jump(true);
        }
        moving |= coming.ink.arrive(tick) | coming.way.moving();
    }
    if moving && !still {
        tx.wake_after(Duration::ZERO);
    }
}
