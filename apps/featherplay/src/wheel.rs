//! Wheel motion for the main window. The list owns the gesture, the window
//! clock drives it, and only the scroll offset changes between input events.

pub(crate) mod anchor;

use std::{cell::Cell, rc::Rc};

use rune::{App, DragAutoScroll, El, Tx, WheelEvent, WindowPointerKind};

use crate::State;

pub(crate) const LINE: f32 = 60.;
const NOTCH: f64 = 0.180;
const FINE: f64 = 0.060;
const FINE_HOLD: f64 = 0.500;
/// A dragged row scrolls its list from this far above the player bar.
const EDGE: f32 = 48.;
/// The pointer is meant once it has moved this far.
const MOVED: f32 = 4.;
/// While a list still glides, the hand on the wheel moves the mouse too.
const DRIFT: f32 = 24.;

fn apart([ax, ay]: [f32; 2], [bx, by]: [f32; 2]) -> f32 {
    (ax - bx).hypot(ay - by)
}

pub(crate) fn configure(app: App<State>, state: State) -> App<State> {
    let middle = state.wheel.middle.pointer.clone();
    let pressed = state.wheel.pressed.clone();
    let anchor = state.wheel.anchor.clone();
    let gliding = state.wheel.gliding.clone();
    let scrolled = state.wheel.scrolled.clone();
    let button = state.rise.button.clone();
    let touched = state.scene.touched.clone();
    let wake = state.wake();
    let bar_top = state.wheel.bar_top.clone();
    let foot = state.wheel.foot.clone();
    let (at, still) = (state.wheel.at.clone(), state.wheel.still.clone());
    let blind = state.wheel.blind.clone();
    let waits = state.wheel.card_waits.clone();
    app.with_state(state)
        .wheel_line(LINE)
        .on_window_pointer(move |event| {
            // Keep passing rows quiet until a genuine pointer movement. A hand
            // spinning the wheel can move the mouse a few points in place.
            let pos = event.pos();
            // Windows sends moves without a movement now and then.
            if at.replace(pos) != pos && (still.replace(false) | waits.get()) {
                wake();
            }
            if middle.observe(event.kind(), pos) {
                wake();
            }
            if matches!(
                event.kind(),
                WindowPointerKind::Down | WindowPointerKind::Scroll
            ) {
                touched.set(true);
            }
            match event.kind() {
                WindowPointerKind::Down => {
                    button.set(true);
                    blind.set(still.get());
                }
                // A page that waited for this goes on rising.
                WindowPointerKind::Up if button.replace(false) => wake(),
                _ => {}
            }
            let low = button.get() && pos[1] > bar_top.get() * 0.5;
            if foot.replace(low) != low {
                wake();
            }
            let held = anchor.get();
            if event.kind() == WindowPointerKind::Scroll {
                scrolled.set(Some(pos));
            }
            match event.kind() {
                WindowPointerKind::Scroll if !pressed.get() && pos[1] < bar_top.get() => {
                    anchor.set(Some(pos))
                }
                WindowPointerKind::Down => {
                    pressed.set(true);
                    anchor.set(None);
                }
                // Each release and hold builds the whole view again, so a
                // drift waits until the list stands (`Wheel::stop`).
                WindowPointerKind::Move
                    if held.is_some_and(|from| {
                        apart(from, pos) >= if gliding.get() { DRIFT } else { MOVED }
                    }) =>
                {
                    anchor.set(None);
                }
                _ => return,
            }
            if held.is_some() != anchor.get().is_some() || event.kind() == WindowPointerKind::Down {
                wake();
            }
        })
}

pub(crate) fn listen(view: El, key: &str) -> El {
    let view = anchor::list(view, key);
    let key = key.to_owned();
    bounded(view, move |s, outside, e, tx| {
        turn(s, Some(&key), outside, e, tx)
    })
}

/// Something that lies over a list and leaves the wheel to it.
pub(crate) fn over(view: El, list: String) -> El {
    bounded(view, move |s, outside, e, tx| {
        turn(s, Some(&list), outside, e, tx)
    })
}

pub(crate) fn bounded(
    view: El,
    handle: impl Fn(&mut State, bool, WheelEvent, &mut Tx) -> bool + 'static,
) -> El {
    // Hover may still name the last keyboard or pointer target. Wheel
    // coordinates belong to this list even when the host latches it.
    let rect = rune::Live::new([0.; 4]);
    view.drawn_rect_into(&rect)
        .on_wheel(move |s: &mut State, e, tx| {
            let [_, _, w, h] = rect.get();
            // The input tree may be newer than the last paint. Until the
            // handler has a drawn box, local offsets can be from a previous
            // occupant of the slot. Trust the hit test for that first event.
            let outside = w > 0. && h > 0. && (e.x < 0. || e.y < 0. || e.x >= w || e.y >= h);
            handle(s, outside, e, tx)
        })
}

#[derive(Default)]
pub(crate) struct Wheel {
    middle: anchor::Middle,
    pub bar_top: Rc<Cell<f32>>,
    /// The pointer is held down in the lower half of the window.
    foot: Rc<Cell<bool>>,
    /// The last view was built for a row that is dragged there.
    low: Cell<bool>,
    /// Where the pointer was last, and whether it has yet to move.
    pub at: Rc<Cell<[f32; 2]>>,
    still: Rc<Cell<bool>>,
    /// Whether that was so when it was pressed.
    blind: Rc<Cell<bool>>,
    pressed: Rc<Cell<bool>>,
    press_frame: Option<u64>,
    /// Where the wheel turned last, until the pointer is meant again.
    anchor: Rc<Cell<Option<[f32; 2]>>>,
    /// Whether the wheel's glide runs, for what watches the pointer.
    gliding: Rc<Cell<bool>>,
    pub reduced: Cell<bool>,
    pub zoom: Cell<Option<f32>>,
    /// What had the focus when the last poll looked, and its list's top and height.
    focused: Option<String>,
    focused_in: Option<[f32; 2]>,
    /// Where the wheel turned since the last poll, even if the pointer stayed still.
    scrolled: Rc<Cell<Option<[f32; 2]>>>,
    /// How far down the page could be used then.
    page_end: f32,
    /// How far the top of a message's card is above the bar (`messages`).
    pub card_rise: f32,
    /// A card waits for the pointer to leave its place.
    pub card_waits: Rc<Cell<bool>>,
    /// What the end of the page has for it, so that its last row clears it too.
    pub card_room: f32,
    fine_until: f64,
    line_until: f64,
    glide: Option<(Destination, Glide)>,
    /// The list that the wheel scrolled last, and in which frame.
    turned: Option<(String, u64)>,
}

enum Destination {
    List(String),
    Volume,
}

impl Wheel {
    pub fn rested(&self) {
        self.anchor.set(None);
    }

    pub(crate) fn scrolling(&self) -> bool {
        self.middle.moving() || matches!(self.glide, Some((Destination::List(_), _)))
    }

    /// What a list does after it has changed is its own doing.
    pub(crate) fn forget_turn(&mut self) {
        self.turned = None;
    }

    fn turns(&mut self, list: &str, tx: &Tx) {
        let turned = self.turned.get_or_insert_default();
        if turned.0 != list {
            list.clone_into(&mut turned.0);
        }
        turned.1 = tx.frame_id();
    }

    /// Whether the list is where it is now by the user's hand. Rune calls that a
    /// scroll by the program, and tells of it a frame later at most.
    pub(crate) fn turned(&self, list: &str, tx: &Tx) -> bool {
        let turned = self.turned.as_ref().filter(|turned| turned.0 == list);
        turned.is_some_and(|turned| tx.frame_id() <= turned.1 + 1)
    }

    /// Whether the middle button scrolls.
    pub(crate) fn anchored(&self) -> bool {
        self.middle.active()
    }

    pub fn held(&self) -> bool {
        self.anchor.get().is_some() || self.middle.active()
    }

    /// Something else lies under the pointer now. It is not meant until the
    /// pointer moves.
    pub fn keep_still(&self) {
        self.still.set(true);
    }

    pub fn still(&self) -> bool {
        self.still.get()
    }

    /// Whether a press is for what lies there now. A pointer that has not moved
    /// since something else came under it meant what was there.
    pub fn meant(&self, tx: &Tx) -> bool {
        tx.press_point().is_none() || !self.blind.get()
    }

    pub fn stop(&mut self) {
        self.glide = None;
        self.middle.stop();
        if self.gliding.replace(false)
            && let Some(from) = self.anchor.get()
            && apart(from, self.at.get()) >= MOVED
        {
            self.rested();
        }
    }

    pub(crate) fn interrupted(&self, tx: &Tx) -> bool {
        self.pressed.get() || self.press_frame == Some(tx.frame_id())
    }

    /// Map both axes to the same logical notch distance and timing. None
    /// leaves an already-paced pixel stream with its native scroller.
    pub(crate) fn step(
        &mut self,
        raw: f32,
        ticks: Option<f32>,
        event: WheelEvent,
        now: f64,
    ) -> Option<(f64, f64)> {
        // Pixel deltas already have a cadence. Leave them to Rune, including
        // their platform momentum. Rune may strip the ticks from a whole
        // notch immediately after a fractional one on the same wheel.
        // A new phased touchpad gesture cannot be a stripped wheel tick,
        // even when its first delta happens to be exactly one line.
        if ticks.is_none()
            && event.precise
            && (event.phase != rune::GesturePhase::Moved || event.momentum)
        {
            self.line_until = 0.;
            return None;
        }
        let lines = ticks.unwrap_or_else(|| raw * self.zoom.get().unwrap_or(1.) / LINE);
        if !lines.is_finite() {
            return None;
        }
        let whole = (lines - lines.round()).abs() < 0.001;
        let stripped = self.line_until > 0. && now <= self.line_until && whole;
        if ticks.is_none() && !event.notch && !stripped {
            return None;
        }
        // X11 can report both wheel axes in one event.
        let fine = !whole
            || [event.ticks, event.ticks_x]
                .into_iter()
                .flatten()
                .any(|v| (v - v.round()).abs() >= 0.001);
        if fine {
            self.fine_until = now + FINE_HOLD;
        } else if ticks.is_none() && stripped && now < self.fine_until {
            // Rune strips whole steps in a fine run. Keep their short glide
            // until it lands, so the half-second hold cannot expire mid-turn.
            self.fine_until = self.fine_until.max(now + FINE);
        }
        // Rune can keep stripping whole steps even after a glide lands.
        self.line_until = if fine || ticks.is_none() {
            now + FINE_HOLD
        } else {
            0.
        };
        let lines = if ticks.is_none() && stripped {
            lines.round()
        } else {
            lines
        };
        let distance = -f64::from(lines) * f64::from(LINE);
        Some((distance, if now < self.fine_until { FINE } else { NOTCH }))
    }

    /// A direct volume change takes over from the wheel, even without a pointer press.
    pub(crate) fn stop_volume(&mut self) {
        if matches!(self.glide, Some((Destination::Volume, _))) {
            self.glide = None;
            self.gliding.set(false);
        }
    }

    /// The notches of the volume that are still to come.
    pub(crate) fn volume_left(&self) -> f32 {
        match &self.glide {
            Some((Destination::Volume, glide)) => -(glide.distance - glide.done) as f32 / LINE,
            _ => 0.,
        }
    }

    /// The platform motion preference first becomes visible to the view,
    /// after the frame's initial poll. Finish a running glide before paint.
    pub fn finish_on_mount(&self) -> Option<El> {
        (self.reduced.get() && self.glide.is_some()).then(|| {
            rune::el()
                .absolute(0., 0.)
                .size(0., 0.)
                .key("finish-wheel")
                .on_mount(|s: &mut State, tx| {
                    if !poll(s, tx) {
                        tx.live_only();
                    }
                })
        })
    }

    pub fn poll(&mut self, tx: &mut Tx) -> f32 {
        if self.pressed.replace(false) {
            self.press_frame = Some(tx.frame_id());
            self.stop();
        }
        if self.press_frame == Some(tx.frame_id()) {
            self.rested();
        }
        let Some((target, g)) = &mut self.glide else {
            return 0.;
        };
        let (delta, finished) = g.advance(if self.reduced.get() {
            g.start + g.duration
        } else {
            tx.clock()
        });
        let mut volume = 0.;
        if delta != 0. {
            match target {
                Destination::List(key) => {
                    let key = key.clone();
                    tx.scroll_by_f64(key.as_str(), None, Some(delta));
                    self.turns(&key, tx);
                }
                Destination::Volume => volume = -delta as f32 / LINE,
            }
        }
        if finished {
            self.stop();
        } else {
            self.gliding.set(true);
            tx.wake_after(std::time::Duration::ZERO);
        }
        volume
    }
}

/// A notch stays with the list or volume control where travel began, even if
/// the host's gesture timeout expires before the glide does.
fn turn(s: &mut State, list: Option<&str>, outside: bool, e: WheelEvent, tx: &mut Tx) -> bool {
    if e.mods.shift || e.dx.abs() > e.dy.abs() {
        if crate::home::continue_wheel(s, e, tx) {
            return true;
        }
        tx.release_wheel_owner();
        return false;
    }
    if e.cancelled
        || e.touch
        || e.page
        || e.dy == 0.
        || !e.dy.is_finite()
        || e.mods.ctrl
        || e.mods.cmd
    {
        return false;
    }
    let now = e.time.unwrap_or_else(|| tx.clock());
    // A handler can still own the next wheel event after an instant
    // step or a short glide. Hand it back when the pointer has crossed
    // into a sibling, but keep the owner while travel is outstanding.
    if s.wheel.glide.is_none() && outside {
        tx.release_wheel_owner();
        return false;
    }
    // Down is synchronous, but Rune delivers pending wheel actions
    // between the initial poll and the follow-up poll of the same frame.
    if s.wheel.interrupted(tx) {
        tx.request_poll();
        tx.live_only();
        return true;
    }
    // Notify only the list that actually receives this step. A wheel
    // over a sibling must not pause lyric following or a Settings jump.
    if let Some(key) = list
        && s.wheel.glide.as_ref().is_none_or(
            |(target, _)| matches!(target, Destination::List(current) if current == key),
        )
    {
        manual_scroll(s, key, tx);
    }
    let wheel = &mut s.wheel;
    if let Some((distance, time)) = wheel.step(e.dy, e.ticks, e, now) {
        let (_, glide) = wheel.glide.get_or_insert_with(|| {
            let target = list.map_or(Destination::Volume, |key| Destination::List(key.to_owned()));
            (target, Glide::default())
        });
        glide.turn(distance, now, time);
        tx.request_poll();
        tx.live_only();
        true
    } else {
        wheel.stop();
        if list.is_some() {
            return false;
        }
        crate::controls::wheel_step(s, e.dy / LINE);
        tx.animated();
        true
    }
}

fn manual_scroll(s: &mut State, key: &str, tx: &mut Tx) {
    crate::preferences::wheel(s, key);
    crate::lyrics::wheel(s, key, tx);
}

pub(crate) fn volume(s: &mut State, outside: bool, e: WheelEvent, tx: &mut Tx) -> bool {
    turn(s, None, outside, e, tx)
}

/// The list that a dragged row scrolls when it is held over the player bar.
pub(crate) fn dragged(s: &State) -> String {
    s.wheel.low.set(low(s));
    if crate::queue::dragging(s) {
        return "queue-scroll".to_owned();
    }
    crate::scene::list(s)
}

fn low(s: &State) -> bool {
    s.wheel.foot.get() && (crate::queue::dragging(s) || crate::playlists::dragging(s))
}

/// Rune scrolls a list whose row is held near either end. This one runs on
/// under the player bar for `room`, so on its way down the row has to be near
/// the bar. Rune only looks where the row is when it moves, so this is set
/// before it gets there.
pub(crate) fn past_bar(s: &State, list: El, room: f32) -> El {
    if low(s) && list.key_ref() == Some(&dragged(s)) {
        let edge = DragAutoScroll::new(EDGE + room, 2400.);
        return list.scroll_drag_auto_scroll(edge.max_zone_fraction(0.5));
    }
    list
}

/// Rune keeps what gets the focus as far from the top of its list as from the
/// end, so in a short list `past_bar` cannot keep it clear of the player bar.
/// Put it right above the bar there, in place of Rune's own step, and in every
/// page whose window gets lower, or gets a card over the bar, while it has the focus.
/// Whether the page needs another end.
fn clear_of_bar(s: &mut State, tx: &mut Tx) -> bool {
    /// The most that stays at the top of a list, over what scrolls.
    const STUCK: f32 = 80.;
    let bar = s.wheel.bar_top.get() - 8.;
    // What stands above the bar while songs are picked.
    let picks: f32 = if crate::playlists::has_picks(s) {
        64.
    } else {
        0.
    };
    let rise = s.wheel.card_rise;
    let was = std::mem::replace(&mut s.wheel.page_end, bar - picks.max(rise));
    let path = tx.focused_path();
    let scrolled = s.wheel.scrolled.take();
    let stays = path == s.wheel.focused.as_deref();
    if stays && s.wheel.page_end >= was {
        return false;
    }
    s.wheel.focused = path.map(str::to_owned);
    // The room for the last card goes once the focus moves on.
    let had = s.wheel.card_room;
    if !stays {
        s.wheel.card_room = 0.;
    }
    // A page that comes back is scrolled to where it was left.
    if !tx.focus_visible()
        || s.scene.returns()
        || tx.has_key_context(crate::ui::parts::float::POPUP)
    {
        return s.wheel.card_room != had;
    }
    // Rune finds it by its keys alone, without the places between them.
    let path = path.unwrap_or_default().split('/');
    let keys = path.filter(|k| !k.starts_with('#')).collect::<Vec<_>>();
    let page = crate::scene::list(s);
    let lists = [
        &*page,
        "preferences-index",
        "queue-scroll",
        "related-scroll",
    ];
    let Some(list) = lists.into_iter().find(|list| keys.contains(list)) else {
        if !stays && keys.contains(&crate::home::RECENT_ROWS) {
            // With a view built in the frame of the key, Rune leaves the row
            // under the heading.
            tx.scroll_into_view(keys.join("/"));
        }
        return s.wheel.card_room != had;
    };
    if stays && list != page && rise == 0. {
        return false;
    }
    if list == page && rise > 0. {
        s.wheel.card_room = rise;
    }
    let end = bar - if list == page { picks.max(rise) } else { rise };
    let grows = s.wheel.card_room != had;
    let row = keys.join("/");
    tx.read_layout(list, move |s: &mut State, rect, tx| {
        // Focus is observed a poll late. If the person has already scrolled
        // this list, don't undo the turn to reveal the previous target.
        s.wheel.focused_in = rect.and_then(|[x, y, w, h]| {
            let turned = scrolled
                .is_some_and(|[px, py]| (x..x + w).contains(&px) && (y..y + h).contains(&py));
            (!turned).then_some([y, h])
        });
        tx.live_only();
    });
    tx.read_layout(row.clone(), move |s: &mut State, rect, tx| {
        // With another end of the page it goes where that lets it.
        if !grows {
            tx.live_only();
        }
        let Some([top, tall]) = s.wheel.focused_in else {
            return;
        };
        let under = top + tall - end;
        let Some([_, y, _, h]) = rect else { return };
        if !stays && (y < top || y >= top + tall) {
            // Accessibility focus can land outside the viewport without
            // the scroll that accompanies Tab.
            tx.scroll_into_view(row);
        } else if under > 0.
            && if stays {
                // What was scrolled away before stays there.
                y < was && y + h > end
            } else {
                tall - h < under * 2. + STUCK || y + h > end
            }
        {
            tx.scroll_key_to(row, (end - top - h).max(0.));
        }
    });
    grows
}

pub(crate) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let end = clear_of_bar(s, tx);
    let ticks = s.wheel.poll(tx);
    let dirty = end | anchor::poll(s, tx) | (low(s) != s.wheel.low.get());
    if ticks == 0. {
        return dirty;
    }
    crate::controls::wheel_step(s, ticks);
    true
}

#[derive(Default)]
pub(crate) struct Glide {
    start: f64,
    duration: f64,
    distance: f64,
    speed: f64,
    done: f64,
}

impl Glide {
    pub(crate) fn velocity(&self, now: f64) -> f64 {
        self.sample(now).1
    }

    pub(crate) fn advance(&mut self, now: f64) -> (f64, bool) {
        let (at, _) = self.sample(now);
        let delta = at - self.done;
        self.done = at;
        (delta, at == self.distance)
    }

    pub(crate) fn turn(&mut self, by: f64, now: f64, duration: f64) {
        // Retarget at the input timestamp, preserving travel owed since
        // the last paint. Several notches can arrive in one frame.
        let (at, speed) = self.sample(now);
        self.done -= at;
        self.distance += by - at;
        self.start = now;
        self.duration = duration;
        let rate = self.distance / duration;
        self.speed = if speed * rate > 0. {
            // Limit the initial slope so the cubic cannot overshoot.
            speed.abs().min(3. * rate.abs()).copysign(rate)
        } else {
            2. * rate
        };
    }

    /// Position and velocity of the cubic ending at rest. From a standing
    /// start it reduces to d * (1 - (1 - t)^2).
    fn sample(&self, now: f64) -> (f64, f64) {
        if now >= self.start + self.duration {
            return (self.distance, 0.);
        }
        let t = ((now - self.start) / self.duration).max(0.);
        let u = 1. - t;
        let lead = self.speed * self.duration;
        (
            t * (lead * u * u + self.distance * t * (3. - 2. * t)),
            u * (lead * (1. - 3. * t) + 6. * self.distance * t) / self.duration,
        )
    }
}

/// The panel's list runs on under the player bar, and the card's ends above it.
/// Both set off before the row is covered.
#[cfg(feature = "probe")]
#[test]
fn a_song_of_up_next_scrolls_its_list_from_above_the_bar() {
    use rune::{Env, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    for width in [1600., 900.] {
        let s = crate::probe::start("queue", true).unwrap();
        let mut rt = crate::shell::app(s).headless_runtime((width, 520.), Env::new(true, 1.));
        rt.frame(0.);
        rt.frame(0.5);
        let at = |rt: &rune::Runtime<State>| rt.scroll_offset_f64("queue-scroll").unwrap().1;
        let (x, y) = rt.find("upcoming-1").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_move(x, y + 8.);
        rt.frame(1. / 60.);
        assert!(crate::queue::dragging(&rt.state));
        let bar = rt.presented("player-bar").unwrap().0[1];
        for (y, scrolls) in [(bar - EDGE - 24., false), (bar - 20., true)] {
            let before = at(&rt);
            for _ in 0..20 {
                rt.pointer_move(x, y);
                rt.frame(1. / 60.);
            }
            let above = bar - y;
            assert_eq!(at(&rt) > before, scrolls, "{width}: {above} above the bar");
        }
    }
}
