//! Shelf travel is measured in columns, so changing the tile width keeps the
//! same content in view. Only the live translation changes during a glide.

use std::time::Duration;

use rune::{El, Live, Tx, WakeKey, WheelEvent, row};

use crate::State;
use crate::ui::{Icon, motion, parts, target};

const EPS: f32 = 0.001;
const REST: WakeKey = WakeKey::new(u64::from_be_bytes(*b"railrest"));
const LANDS: WakeKey = WakeKey::new(u64::from_be_bytes(*b"raillans"));
/// How far the ring of what has the focus goes past it.
const RING: f32 = 4.;
/// So much of a page has to be pulled in for it to come whole.
const PULL: f32 = 0.1;
/// Wait for the last touchpad delta, even when the snap itself is instant.
const RELEASE: f64 = 0.12;

#[derive(Clone, Copy)]
pub(super) struct Rail {
    pub index: usize,
    pub generation: u64,
    pub columns: usize,
    pub per_page: usize,
    pub step: f32,
    /// Every column is a page of its own, and it never stops between two.
    pub pages: bool,
    /// How far a card's ground goes past it, which the first one needs too.
    pub reach: f32,
}

enum Travel {
    Page(motion::Sweep),
    Wheel(crate::wheel::Glide),
}

pub(super) struct Position {
    at: f32,
    goal: f32,
    step: f32,
    glide: Option<Travel>,
    /// The page that it was on when it was pulled, and when it goes on to a whole one.
    lands: Option<(f32, f64)>,
    shift: Live<[f32; 2]>,
}

impl Position {
    pub(super) fn moving(&self) -> bool {
        self.glide.is_some()
    }

    pub(super) fn page(&self) -> usize {
        self.goal.round() as usize
    }

    fn new(step: f32) -> Self {
        Self {
            at: 0.,
            goal: 0.,
            step,
            glide: None,
            lands: None,
            shift: Live::new([0., 0.]),
        }
    }

    fn place(&mut self, at: f32) {
        self.at = at;
        self.shift.set([-at * self.step, 0.]);
    }

    fn velocity(&self, now: f64) -> f32 {
        match &self.glide {
            Some(Travel::Page(sweep)) => sweep.sample(now).1,
            Some(Travel::Wheel(curve)) => curve.velocity(now) as f32,
            None => 0.,
        }
    }

    /// Goes to this column, or stands on it.
    fn turn(&mut self, to: f32, now: f64, still: bool) {
        let speed = self.velocity(now);
        self.lands = None;
        self.goal = to;
        self.glide = (!still && to != self.at).then(|| {
            Travel::Page(motion::Sweep::new(
                self.at,
                to,
                speed,
                now,
                motion::PAGE_TURN,
            ))
        });
        if self.glide.is_none() {
            self.place(to);
        }
    }

    /// Finish a pull relative to the whole page it started on.
    fn land(&mut self, page: f32, now: f64, still: bool) {
        let pulled = self.goal - page;
        let pages = (pulled.abs() - PULL).ceil().max(0.);
        self.turn(page + pages.copysign(pulled), now, still);
    }

    /// The pages hold another number of places. It stays with what was first on it.
    pub(super) fn regroup(&mut self, before: usize, now: usize) {
        let first = self.goal.round() as usize * before;
        self.turn((first / now.max(1)) as f32, 0., true);
    }

    fn tick(&mut self, now: f64, snap: bool) -> bool {
        let Some(g) = &mut self.glide else {
            return false;
        };
        if !snap {
            match g {
                Travel::Page(sweep) if !sweep.done(now) => {
                    let (at, _) = sweep.sample(now);
                    self.place(at);
                    return false;
                }
                Travel::Wheel(curve) => {
                    let (delta, done) = curve.advance(now);
                    if !done {
                        self.place(self.at + delta as f32);
                        return false;
                    }
                }
                _ => {}
            }
        }
        self.glide = None;
        self.place(self.goal);
        true
    }
}

pub(crate) fn poll_rail(s: &mut State, tx: &mut Tx) -> bool {
    let away = s.hidden || s.page != s.home.tab.page();
    if let Some(deadline) = s.home.rail_rest {
        if away || !s.wheel.held() {
            s.home.rail_rest = None;
            tx.cancel_wake(REST);
        } else if deadline <= tx.clock() {
            s.home.rail_rest = None;
            s.wheel.rested();
        } else {
            tx.wake_at_key(REST, deadline);
        }
    }
    let snap = away || s.wheel.reduced.get();
    let mut dirty = !away && s.prepare_pick_field();
    let interrupted = s.wheel.interrupted(tx);
    let pulls = !away && s.wheel.anchored();
    let mut next_land = f64::INFINITY;
    for pos in s.home.offsets().borrow_mut().values_mut() {
        if interrupted && matches!(pos.glide, Some(Travel::Wheel(_))) {
            pos.glide = None;
            pos.goal = pos.at;
            dirty = true;
        }
        dirty |= pos.tick(tx.clock(), snap);
        if let Some((page, mut at)) = pos.lands {
            if pulls {
                at = tx.clock() + RELEASE;
                pos.lands = Some((page, at));
            }
            if pos.glide.is_none() && (away || tx.clock() >= at) {
                pos.land(page, tx.clock(), snap);
                dirty = true;
            } else {
                next_land = next_land.min(at);
            }
        }
        if pos.glide.is_some() {
            tx.wake_after(Duration::ZERO);
        }
    }
    // The shelves share a wake key. A later pull must not delay an earlier one.
    if next_land.is_finite() {
        tx.wake_at_key(LANDS, next_land);
    }
    // Drop the outgoing columns and enable keyboard targets at rest.
    dirty
}

fn same_column(a: f32, b: f32) -> bool {
    let interior = |at: f32| at.fract() > EPS && at.fract() < 1. - EPS;
    a.floor() == b.floor() && interior(a) && interior(b)
}

enum Move {
    Page(bool),
    To(usize),
    Wheel(f32),
    Notch(f32),
}

// The native latch lasts 100 ms. Keep sending turns to the same shelf
// for the full glide, including over a list or the player bar.
fn active_rail(s: &mut State) -> Option<Rail> {
    let rail = s.home.wheel_rail?;
    if rail.generation != s.home.generation || s.page != s.home.tab.page() {
        return None;
    }
    let offsets = s.home.offsets().borrow();
    let position = offsets.get(&rail.index)?;
    matches!(position.glide, Some(Travel::Wheel(_))).then_some(rail)
}

pub(crate) fn continue_wheel(s: &mut State, e: WheelEvent, tx: &mut Tx) -> bool {
    active_rail(s).is_some_and(|rail| rail.wheel(s, false, e, tx))
}

impl Rail {
    fn last(self) -> f32 {
        self.columns.saturating_sub(self.per_page) as f32
    }

    fn goal(self, previous: f32, action: &Move) -> f32 {
        let page = self.per_page as f32;
        let goal = match action {
            Move::Page(true) => (previous + EPS).floor() + page,
            Move::Page(false) => (previous - EPS).ceil() - page,
            Move::To(column) => *column as f32,
            Move::Wheel(dx) | Move::Notch(dx) => previous - dx / self.step,
        };
        goal.clamp(0., self.last())
    }

    fn slide(self, s: &mut State, action: Move, duration: f64, now: f64, tx: &mut Tx) {
        if self.generation != s.home.generation || s.page != s.home.tab.page() {
            return;
        }
        let duration = if s.wheel.reduced.get() { 0. } else { duration };
        let wheel = matches!(action, Move::Wheel(_) | Move::Notch(_));
        if wheel {
            s.home.rail_rest = Some(now + duration + 0.060);
        }
        let mut offsets = s.home.offsets().borrow_mut();
        let previous = offsets.get(&self.index).map_or(0., |p| p.goal);
        let goal = self.goal(previous, &action);
        if goal == previous {
            tx.live_only();
            tx.request_poll();
            return;
        }
        let pos = offsets
            .entry(self.index)
            .or_insert_with(|| Position::new(self.step));
        if !wheel {
            pos.turn(goal, now, duration == 0.);
            return;
        }
        let page = pos.lands.map_or(previous, |(page, _)| page);
        // A whole notch with reduced motion is already a complete gesture.
        let instant = matches!(action, Move::Notch(_)) && duration == 0.;
        let at = if instant {
            now
        } else {
            now + duration + RELEASE
        };
        pos.lands = Some((page, at));
        pos.goal = goal;
        if duration == 0. || goal == pos.at {
            // Inside a column, successive touchpad deltas change neither
            // keyboard targets, arrow state nor the set of mounted cards.
            if pos.glide.is_none() && same_column(previous, goal) {
                tx.live_only();
                tx.request_poll();
            }
            pos.glide = None;
            pos.place(goal);
        } else {
            // Carry the current velocity only between wheel steps.
            // Taking over a page slide starts at its displayed edge.
            let (mut curve, from) = match pos.glide.take() {
                Some(Travel::Wheel(curve)) => (curve, previous),
                _ => (crate::wheel::Glide::default(), pos.at),
            };
            curve.turn(f64::from(goal - from), now, duration);
            pos.glide = Some(Travel::Wheel(curve));
        }
    }

    /// Brings this column to the front.
    pub(super) fn show(self, s: &mut State, column: usize, tx: &mut Tx) {
        self.slide(s, Move::To(column), motion::PAGE_TURN, tx.clock(), tx);
    }

    fn autoscroll(self, s: &mut State, dx: f32) -> (bool, bool) {
        if self.generation != s.home.generation || s.page != s.home.tab.page() {
            return (false, false);
        }
        let mut offsets = s.home.offsets().borrow_mut();
        let pos = offsets
            .entry(self.index)
            .or_insert_with(|| Position::new(self.step));
        let next = self.goal(pos.at, &Move::Wheel(-dx));
        let needs_layout = pos.glide.take().is_some() || !same_column(pos.at, next);
        let moved = next != pos.at;
        if moved {
            // `poll_rail` moves this on for as long as it is pulled.
            let page = pos.lands.map_or(pos.goal, |(page, _)| page);
            pos.lands = Some((page, 0.));
        }
        pos.goal = next;
        pos.place(next);
        (moved, moved && needs_layout)
    }

    fn wheel(self, s: &mut State, outside: bool, e: WheelEvent, tx: &mut Tx) -> bool {
        // A trackpad can send a zero-delta end marker. Leave the last step's
        // hover deadline armed until an actual vertical move takes over.
        if e.cancelled || e.mods.ctrl || e.mods.cmd || (e.dx == 0. && e.dy == 0.) {
            return false;
        }
        if !e.mods.shift && e.dx.abs() <= e.dy.abs() {
            if s.home.rail_rest.take().is_some() {
                tx.cancel_wake(REST);
            }
            tx.release_wheel_owner();
            return false;
        }
        let rail = match active_rail(s) {
            Some(moving) => moving,
            None if outside => {
                tx.release_wheel_owner();
                return false;
            }
            None => self,
        };
        if s.wheel.interrupted(tx) {
            tx.request_poll();
            tx.live_only();
            return true;
        }
        let dx = if e.dx != 0. { e.dx } else { e.dy };
        if !dx.is_finite() || dx == 0. {
            return false;
        }
        let now = e.time.unwrap_or_else(|| tx.clock());
        // Shift reroutes the host delta to X but keeps its vertical tick count.
        let ticks = e
            .ticks_x
            .filter(|&t| t != 0.)
            .or(e.ticks.filter(|&t| t != 0.));
        let notch = ticks.is_some_and(|t| t.abs() >= 1.);
        if rail.pages && notch {
            rail.slide(s, Move::Page(dx < 0.), motion::PAGE_TURN, now, tx);
            return true;
        }
        let (distance, duration) = s
            .wheel
            .step(dx, ticks, e, now)
            .unwrap_or((-f64::from(dx), 0.));
        s.home.wheel_rail = Some(rail);
        let turn = if notch { Move::Notch } else { Move::Wheel };
        rail.slide(s, turn(-distance as f32), duration, now, tx);
        true
    }

    fn arrow(self, s: &State, forward: bool, enabled: bool) -> El {
        let (id, label, icon) = if forward {
            ("next", "Scroll right", Icon::Forward)
        } else {
            ("prev", /* tr */ "Scroll left", Icon::Back)
        };
        let t = &s.theme;
        let key = format!("shelf-{id}-{}", self.index);
        let button = parts::keeps(target(t, &key, &s.tr(label)), &key)
            .size(40., 40.)
            .center()
            .radius(20.)
            .disabled(!enabled)
            .focusable(enabled);
        let icon = icon.element(18., t.text);
        // Keep the circle in place while its fill fades at the end of a turn.
        let face = row().size(32., 32.).radius(16.).center();
        if !enabled {
            return button.child(face.child(icon.opacity(0.42)));
        }
        // Only the inner circle lights up. Keep all 40 points clickable.
        let face = face
            .fill(t.hover)
            .group_press()
            .press_fill(t.pressed())
            .child(icon);
        let button = button
            .press_group()
            .on_press(move |s: &mut State, tx: &mut Tx| {
                self.slide(s, Move::Page(forward), motion::PAGE_TURN, tx.clock(), tx)
            });
        if t.hover_held {
            return motion::press(button.child(face), 0.96);
        }
        parts::felt(button.child(face.group_fill(t.selected())), 0.96)
    }

    /// Mount the path to the destination on input. A partial column at
    /// rest can take keyboard focus and ask to come fully into view.
    pub(super) fn view(
        self,
        s: &State,
        (width, height, gap): (f32, f32, f32),
        edges: &parts::list::ShelfEdges,
        heading: El,
        column: impl Fn(usize, bool, Option<usize>) -> El,
    ) -> El {
        let last = self.last();
        // The cards of a page go to its ends, and have a ring round them.
        let ring = if self.pages { RING } else { 0. };
        let left = edges.left + ring;
        let mut strip = row().h(height).w(self.step * self.columns as f32);
        let mut at = 0.;
        let mut goal = 0.;
        let mut moving = false;
        let mut turn = None;
        if let Some(pos) = s.home.offsets().borrow_mut().get_mut(&self.index) {
            if pos.step != self.step || pos.goal > last || pos.at > last {
                pos.step = self.step;
                pos.goal = pos.goal.min(last).round();
                pos.lands = None;
                pos.glide = None;
                pos.place(pos.goal);
            }
            at = pos.at;
            goal = pos.goal;
            moving = pos.glide.is_some();
            if let Some(Travel::Page(sweep)) = &pos.glide {
                turn = sweep.turning_point();
            }
            strip = strip.live_offset(&pos.shift);
        }
        // On reversal the shelf coasts past its current position before
        // heading to the goal. Include partial columns at both extremes.
        let edge = turn.unwrap_or(at);
        let first = edge.min(goal).floor() as usize;
        // The previous card can end exactly at the clip on a narrow page.
        let before = (edges.left + self.reach - gap).max(0.);
        let start = first.saturating_sub((before / self.step).ceil() as usize);
        let across =
            ((width + edges.right + edges.extra + self.reach) / self.step - EPS).ceil() as usize;
        let end = (edge.max(goal).ceil() as usize + across).min(self.columns);
        for i in start..end {
            let whole = if self.pages {
                i as f32 == goal
            } else {
                !moving && i as f32 >= at - EPS && (i + 1) as f32 <= at + self.per_page as f32 + EPS
            };
            let x = left + i as f32 * self.step;
            let start = (i as f32 - at) * self.step;
            let reveal = if !self.pages
                && !whole
                && !moving
                && at.fract() == 0.
                && start < width + edges.right
                && start + self.step - gap > -edges.left
            {
                Some(if i < first {
                    i
                } else {
                    (i + 1).saturating_sub(self.per_page)
                })
            } else {
                None
            };
            strip = strip.child(column(i, whole, reveal).absolute(x, 0.));
        }
        let window = row()
            .size(edges.span(width) + 2. * ring, height + 2. * ring)
            .pt(ring)
            .ml(-left)
            .my(-ring)
            .child(strip);
        let window = if self.pages {
            window.clip_soft(0.)
        } else {
            edges.window(
                window.key("shelf-window"),
                self.reach,
                end - start > self.per_page,
            )
        };
        let mut block = rune::col()
            .key(format!("home-rail-{}", self.index))
            .w(edges.span(width))
            .ml(-edges.left)
            .pl(edges.left)
            .pr(edges.right + edges.extra)
            .child(heading)
            .child(window);
        if last > 0. {
            let arrows = row()
                .key("shelf-arrows")
                .absolute(edges.left + width - 76., -4.);
            let arrows = arrows
                .child(self.arrow(s, false, goal > EPS))
                .child(self.arrow(s, true, goal < last - EPS));
            // Descendants inherit the nearest group. Hold the shelf itself
            // as well as its cards, keeping keyboard focus on the arrows.
            if !s.theme.hover_held {
                block = motion::row(block.hover_group());
            }
            block = crate::wheel::bounded(block.child(arrows), move |s, outside, e, tx| {
                self.wheel(s, outside, e, tx)
            });
            block = crate::wheel::anchor::rail(block, move |s, dx| self.autoscroll(s, dx));
        }
        block
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractional_pages_step_to_whole_columns_and_stop_at_the_last_full_page() {
        let rail = Rail {
            index: 0,
            generation: 1,
            columns: 13,
            per_page: 4,
            step: 188.,
            pages: false,
            reach: 0.,
        };
        assert_eq!(rail.goal(0., &Move::Wheel(-47.)), 0.25);
        assert_eq!(rail.goal(0.25, &Move::Page(true)), 4.);
        assert_eq!(rail.goal(4.25, &Move::Page(false)), 1.);
        assert_eq!(rail.goal(8., &Move::Page(true)), 9.);
        assert_eq!(rail.goal(9., &Move::Wheel(-120.)), 9.);
        assert_eq!(rail.goal(0.25, &Move::Wheel(120.)), 0.);
    }

    #[cfg(feature = "probe")]
    fn playlist_shelves(mut state: State) -> rune::Runtime<State> {
        let mut shelf = state.home.feed.shelves[0].clone();
        let playlist = state
            .home
            .feed
            .shelves
            .iter()
            .flat_map(|s| &s.items)
            .find(|it| matches!(it, featherplay_ytm::HomeItem::Playlist(_)))
            .unwrap();
        shelf.items = vec![playlist.clone(); 17];
        state.home.feed.shelves = vec![shelf; 6];
        state.home.feed.more = None;
        // Four 168-point covers, three gaps, the rail and the page insets.
        crate::browse::tests::window(state, (4. * 168. + 3. * 20. + 72. + 48., 1080.))
    }

    #[cfg(feature = "probe")]
    #[test]
    fn home_wheel_and_arrows_move_the_cards_without_taking_vertical_scroll() {
        use rune::{Mods, tooling::HeadlessScopeGuard};
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = playlist_shelves(crate::probe::start("home", true).unwrap());
        let (x, y) = rt.find("home-card-0-0").unwrap();
        let first = |rt: &rune::Runtime<State>| rt.find("home-card-0-0").unwrap().0;
        let focusable = |rt: &rune::Runtime<State>, key: &str| {
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some(key) && e.focusable)
        };
        assert!(focusable(&rt, "home-card-0-0"));
        // The next cover peeks through the padding. Only the card itself
        // enters the tab order until its own controls are in full view.
        assert!(focusable(&rt, "home-card-0-4"));
        assert!(!focusable(&rt, "home-play-0-4"));
        assert!(!focusable(&rt, "shelf-prev-0"));
        assert!(focusable(&rt, "shelf-next-0"));
        let keys = rt.elements().into_iter().filter_map(|e| e.key);
        assert_eq!(keys.filter(|k| k.starts_with("home-card-0-")).count(), 5);
        rt.update(|_, tx| tx.focus("home-card-0-4", true));
        rt.frame(0.);
        rt.frame(0.5);
        assert_eq!(rt.find("home-card-0-1").unwrap().0, x);
        assert_eq!(rt.presented_focus_key(), Some("home-card-0-4"));
        rt.click("shelf-prev-0");
        rt.frame(0.5);
        rt.pointer_move(x, y);
        rt.wheel_event(
            WheelEvent::new(-60., 0.)
                .at(x, y)
                .mods(Mods::SHIFT)
                .notch(true)
                .ticks(Some(-1.))
                .ticks_x(Some(0.)),
        );
        rt.frame(0.09);
        let halfway = x - first(&rt);
        assert!((halfway - 45.).abs() < 0.01, "{halfway}");
        rt.frame(0.1);
        assert!((x - first(&rt) - 60.).abs() < 0.1);
        assert!(!focusable(&rt, "home-card-0-0"));
        assert!(focusable(&rt, "home-card-0-1"));
        rt.wheel_event(WheelEvent::new(-7.5, 0.).at(x, y).ticks_x(Some(-0.125)));
        rt.frame(0.03);
        assert!(
            (x - first(&rt) - 65.625).abs() < 0.01,
            "offset={}",
            x - first(&rt)
        );
        rt.frame(0.04);
        rt.wheel_event(WheelEvent::new(-7., 2.).at(x, y).precise(true));
        rt.frame(0.);
        assert!((x - first(&rt) - 74.5).abs() < 0.1);
        assert_eq!(rt.scroll_offset_f64("home-feed").unwrap().1, 0.);
        rt.wheel_event(
            WheelEvent::new(0., -60.)
                .at(x, y)
                .notch(true)
                .ticks(Some(-1.)),
        );
        // Check the two axes before the horizontal release delay expires.
        rt.frame(0.06);
        assert!((x - first(&rt) - 74.5).abs() < 0.1);
        rt.frame(0.14);
        assert!(rt.scroll_offset_f64("home-feed").unwrap().1 > 0.);

        // Once the touchpad rests, finish on a whole column.
        rt.frame(0.5);
        rt.frame(0.5);
        assert_eq!(rt.find("home-card-0-1").unwrap().0, x);
        rt.click("shelf-prev-0");
        rt.frame(0.5);
        assert_eq!(first(&rt), x);
        // A primary press stops physical-wheel motion even off the shelf.
        rt.wheel_event(
            WheelEvent::new(-60., 0.)
                .at(x, y)
                .ticks_x(Some(-1.))
                .notch(true),
        );
        for _ in 0..3 {
            rt.frame(0.015);
        }
        let frozen = first(&rt);
        assert!((x - frozen - 26.25).abs() < 0.1);
        rt.pointer_down(1., 1.);
        rt.frame(0.);
        rt.pointer_up(1., 1.);
        rt.frame(0.2);
        assert_eq!(first(&rt), frozen);
        rt.frame(0.5);
        rt.frame(0.5);
        assert_eq!(rt.find("home-card-0-1").unwrap().0, x);
        rt.click("shelf-prev-0");
        rt.frame(0.5);

        // The pointer can cross into another shelf after Rune's 100 ms
        // lock expires but before the original 180 ms wheel glide lands.
        // Another turn over the player bar still belongs to the first shelf.
        let (x2, y2) = rt.find("home-card-1-0").unwrap();
        assert!(y2 < rt.state.wheel.bar_top.get());
        let bar = rt.find("player-bar").unwrap();
        let column = rt.find("home-card-0-1").unwrap().0;
        let turn = |rt: &mut rune::Runtime<State>, x, y| {
            let turn = WheelEvent::new(-60., 0.).at(x, y);
            rt.pointer_move(x, y);
            rt.frame(0.);
            rt.wheel_event(turn.ticks_x(Some(-1.)).notch(true));
        };
        for (x, y) in [(x, y), (x2, y2), bar] {
            turn(&mut rt, x, y);
            rt.frame(0.);
            rt.frame(0.12);
        }
        rt.frame(0.1);
        assert!((column - rt.find("home-card-0-1").unwrap().0 - 180.).abs() < 0.1);
        assert_eq!(rt.find("home-card-1-0").unwrap().0, x2);
        // Return to the column used for the paging check.
        rt.pointer_move(x, y);
        rt.frame(0.);
        rt.wheel_event(
            WheelEvent::new(180., 0.)
                .at(x, y)
                .ticks_x(Some(3.))
                .notch(true),
        );
        rt.frame(0.09);
        assert!(
            first(&rt) > x - 180.,
            "the reverse gesture did not move the shelf"
        );
        rt.frame(0.25);
        rt.frame(0.5);
        assert!(
            (first(&rt) - x).abs() < 0.1,
            "returned to {}, expected {x}",
            first(&rt)
        );

        // Four whole cards fit. Click again while the first page is in flight.
        rt.click("shelf-next-0");
        rt.frame(0.14);
        let incoming = rt.find("home-card-0-4").unwrap().0;
        assert!(incoming > x && incoming < x + 3. * 188.);
        let (next_x, next_y) = rt.find("shelf-next-0").unwrap();
        rt.pointer_down(next_x, next_y);
        rt.pointer_up(next_x, next_y);
        rt.frame(0.);
        assert!((rt.find("home-card-0-4").unwrap().0 - incoming).abs() < 0.1);
        rt.frame(0.29);
        assert!((rt.find("home-card-0-8").unwrap().0 - x).abs() < 0.1);
        rt.set_system_reduced_motion(true);
        rt.frame(0.);
        rt.click("shelf-prev-0");
        rt.frame(0.);
        assert!((rt.find("home-card-0-4").unwrap().0 - x).abs() < 0.1);
        assert!(focusable(&rt, "home-card-0-4"));
        // With no glide, moving to another shelf within the native wheel
        // timeout must give that shelf the very next turn.
        for (x, y) in [(x, y), (x2, y2)] {
            turn(&mut rt, x, y);
            rt.frame(0.02);
        }
        assert_eq!(rt.find("home-card-1-1").unwrap().0, x2);
        assert_eq!(rt.find("home-card-0-5").unwrap().0, x);
        rt.click("home-card-0-5");
        rt.frame(0.);
        assert_eq!(rt.state.page, crate::Page::List);
        assert!(rt.panic_report().is_none());

        // The small part of the preceding cover still belongs to it.
        let mut rt = playlist_shelves(crate::probe::start("still-home", true).unwrap());
        rt.click("shelf-next-0");
        rt.frame(0.5);
        let previous = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("home-card-0-3"))
            .unwrap();
        let [left, top, shown, _] = previous.visible;
        assert!(shown > 0. && shown < previous.rect[2]);
        let at = left + shown * 0.75;
        rt.pointer_down(at, top + 32.);
        rt.pointer_up(at, top + 32.);
        rt.frame(0.);
        assert_eq!(rt.state.page, crate::Page::List);
        assert!(rt.panic_report().is_none());
    }

    #[cfg(feature = "probe")]
    #[test]
    fn trackpad_deltas_accumulate_with_reduced_motion() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        for reduced in [false, true] {
            let mut state = crate::probe::start("still-home", true).unwrap();
            state.settings.reduce_motion = if reduced {
                featherplay_store::ReduceMotion::On
            } else {
                featherplay_store::ReduceMotion::Off
            };
            let mut rt = playlist_shelves(state);
            let (x, y) = rt.find("home-card-0-0").unwrap();
            rt.pointer_move(x, y);
            assert_eq!(rt.state.wheel.reduced.get(), reduced);
            for _ in 0..30 {
                rt.wheel_event(WheelEvent::new(-8., 0.).at(x, y).precise(true));
                rt.frame(1. / 60.);
            }
            let at = rt.state.home.offsets().borrow()[&0].at;
            assert!(
                (at * 188. - 240.).abs() < 0.01,
                "reduced {reduced}, at {at}"
            );
            rt.frame(0.13);
            if reduced {
                let offsets = rt.state.home.offsets().borrow();
                assert_eq!(offsets[&0].at, 2.);
                assert!(!offsets[&0].moving());
            }
            rt.frame(0.5);
            rt.frame(0.5);
            let at = rt.state.home.offsets().borrow()[&0].at;
            assert_eq!(at, 2., "reduced {reduced}, landed at {at} after 240pt");

            // Pull back to the start in small steps and keep going past it.
            for _ in 0..50 {
                rt.wheel_event(WheelEvent::new(8., 0.).at(x, y).precise(true));
                rt.frame(1. / 60.);
            }
            rt.frame(0.5);
            rt.frame(0.5);
            assert_eq!(rt.state.home.offsets().borrow()[&0].at, 0.);
        }
    }

    #[cfg(feature = "probe")]
    #[test]
    fn reversing_keeps_visible_cards_mounted() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut state = crate::probe::start("still-home", true).unwrap();
        state.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
        let mut rt = playlist_shelves(state);
        let click = |rt: &mut rune::Runtime<State>, key: &str| {
            let (x, y) = rt.find(key).unwrap();
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.);
        };
        let edge = |rt: &rune::Runtime<State>, key: &str| {
            let [x, _, w, _] = rt.presented(key).unwrap().0;
            x + w
        };
        let mounted = |rt: &rune::Runtime<State>| {
            rt.elements()
                .into_iter()
                .filter_map(|e| e.key)
                .filter(|key| key.starts_with("home-card-0-"))
                .count()
        };
        let left = rt.presented("home-card-0-0").unwrap().0[0];
        let right = edge(&rt, "home-card-0-3");
        click(&mut rt, "shelf-next-0");
        for _ in 0..33 {
            rt.frame(1. / 240.);
        }
        let before = rt.state.home.offsets().borrow()[&0].at;
        click(&mut rt, "shelf-prev-0");
        for _ in 0..11 {
            rt.frame(1. / 240.);
        }
        let after = rt.state.home.offsets().borrow()[&0].at;
        let gap = right - edge(&rt, "home-card-0-5");
        assert!(
            gap <= 20. || rt.presented("home-card-0-6").is_some(),
            "reversed at {before}, now {after}, gap {gap} including the 20pt gutter"
        );
        // One neighbour beyond the old window, even while turning.
        assert_eq!(mounted(&rt), 8);

        // Turn again before landing, then mirror the reversal from column four.
        click(&mut rt, "shelf-next-0");
        rt.frame(0.3);
        assert_eq!(mounted(&rt), 6);
        click(&mut rt, "shelf-prev-0");
        for _ in 0..33 {
            rt.frame(1. / 240.);
        }
        click(&mut rt, "shelf-next-0");
        for _ in 0..11 {
            rt.frame(1. / 240.);
        }
        assert!(edge(&rt, "home-card-0-1") > left);
        assert_eq!(mounted(&rt), 9);

        // The window can change how many cards fit while the shelf is moving.
        rt.set_viewport((1568., 1080.), 1.);
        rt.frame(0.);
        rt.frame(0.5);
        assert_eq!(rt.state.home.offsets().borrow()[&0].at, 4.);
        assert!(rt.presented("home-card-0-4").is_some());
    }

    #[cfg(feature = "probe")]
    #[test]
    fn shelf_page_turn_preserves_velocity_on_mid_glide_reversal_and_double_click() {
        use rune::tooling::HeadlessScopeGuard;

        const FRAME: f64 = 1. / 240.;
        let _scope = HeadlessScopeGuard::enter();
        let mut state = crate::probe::start("still-home", true).unwrap();
        state.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
        crate::home::lengthen(&mut state);
        let mut rt = crate::browse::tests::window(state, (1280., 1080.));
        let click = |rt: &mut rune::Runtime<State>, key: &str| {
            let (x, y) = rt.find(key).unwrap();
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        };
        let card_x = |rt: &rune::Runtime<State>, key: &str| rt.presented(key).unwrap().0[0];

        let visible = rt
            .elements()
            .into_iter()
            .filter_map(|e| e.key)
            .filter(|k| k.starts_with("home-card-0-"))
            .count();
        assert!(visible >= 3, "expected at least 3 visible cards: {visible}");
        // Track the rightmost card on page 1 so it remains unclipped across
        // 0 -> page -> 0 reversal and 0 -> page -> 2*page double-click.
        let tracked = format!("home-card-0-{}", visible - 1);

        let start = card_x(&rt, &tracked);
        click(&mut rt, "shelf-next-0");
        rt.frame(0.);
        let mut prev = start;
        let mut last_step = 0.;
        for _ in 0..30 {
            rt.frame(FRAME);
            let now = card_x(&rt, &tracked);
            last_step = now - prev;
            prev = now;
        }
        assert!(last_step < -5., "expected fast forward glide: {last_step}");

        // Reverse mid-glide: velocity must carry smoothly rather than halting.
        click(&mut rt, "shelf-prev-0");
        rt.frame(0.);
        rt.frame(FRAME);
        let after_reverse = card_x(&rt, &tracked) - prev;
        assert!(
            (after_reverse - last_step).abs() < last_step.abs() * 0.25,
            "reversal slammed velocity from {last_step:.3} to {after_reverse:.3} pt/frame"
        );
        for _ in 0..80 {
            rt.frame(FRAME);
        }
        assert!(
            (card_x(&rt, &tracked) - start).abs() < 0.1,
            "did not return to start: {} vs {start}",
            card_x(&rt, &tracked)
        );

        // Double-click forward mid-glide: velocity must continue smoothly without stalling.
        click(&mut rt, "shelf-next-0");
        rt.frame(0.);
        prev = card_x(&rt, &tracked);
        for _ in 0..30 {
            rt.frame(FRAME);
            let now = card_x(&rt, &tracked);
            last_step = now - prev;
            prev = now;
        }
        click(&mut rt, "shelf-next-0");
        rt.frame(0.);
        rt.frame(FRAME);
        let after_second = card_x(&rt, &tracked) - prev;
        assert!(
            (after_second - last_step).abs() < last_step.abs() * 0.25,
            "second click stalled velocity from {last_step:.3} to {after_second:.3} pt/frame"
        );
        for _ in 0..80 {
            rt.frame(FRAME);
        }
        let pos = rt.state.home.offsets().borrow().get(&0).unwrap().at;
        assert!(
            (pos - pos.round()).abs() < 0.001,
            "shelf did not settle on a whole column: {pos}"
        );
    }
}

/// A row action follows focus. A paging arrow stays visible even without it.
#[cfg(all(test, feature = "probe"))]
#[test]
fn a_button_that_only_shows_with_the_pointer_stays_while_it_has_the_focus() {
    use rune::tooling::HeadlessScopeGuard;
    let _scope = HeadlessScopeGuard::enter();
    for (page, of) in [
        ("still-home", "shelf-next-"),
        ("still-playlist", "browse-like-0-0"),
    ] {
        let mut s = crate::probe::start(page, true).unwrap();
        // Clicking an unfilled heart would pin it to the row even without focus.
        let _ratings = if page == "still-playlist" {
            let id = crate::browse::playlist(&s).unwrap().tracks[0].id.clone();
            crate::menus::confirm_rating(&mut s, &id, featherplay_core::model::LikeStatus::Like);
            // Hold the answer so the offline service can't undo the press.
            Some(s.transport.capture_actions())
        } else {
            None
        };
        let mut rt = crate::browse::tests::window(s, (1100., 1400.));
        rt.frame(0.25);
        let mut keys = rt.elements().into_iter().filter_map(|e| e.key);
        let key = keys.find(|key| key.starts_with(of)).expect(of);
        let key = key.as_str();
        let (x, y) = rt.find(key).unwrap();
        rt.pointer_move(x, y);
        rt.frame(0.3);
        rt.click(key);
        let shown = |rt: &mut rune::Runtime<State>| {
            rt.pointer_move(4., 1396.);
            for _ in 0..40 {
                rt.frame(0.02);
            }
            rt.presented(key).map_or(0., |(_, ink)| ink)
        };
        assert_eq!(shown(&mut rt), 1., "{key}");
        // At the end of the shelf the other arrow has it.
        let focus = rt.presented_focus_key().unwrap();
        assert_eq!(focus.split('-').next(), key.split('-').next());
        rt.update(|_, tx| tx.focus("settings", false));
        let opacity = shown(&mut rt);
        assert_eq!(rt.presented_focus_key(), Some("settings"));
        assert!(!rt.state.holds(key));
        if page == "still-playlist" {
            let track = &crate::browse::playlist(&rt.state).unwrap().tracks[0];
            assert_eq!(
                crate::menus::rating(&rt.state, track),
                featherplay_core::model::LikeStatus::Indifferent
            );
        }
        assert_eq!(opacity, f32::from(page == "still-home"), "{key} without it");
    }
}
