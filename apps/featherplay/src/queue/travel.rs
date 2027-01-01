//! Where Up next's list is: its scroll mark, the way back to the next song, and
//! the earlier songs above that.
use std::cell::Cell;

use rune::{Drag, El, Live, Phase, ScrollPos, ScrollSource, Tx, el, row};

use super::panel::{CURRENT, EARLIER, ROW};
use super::{Tab, drops, tab};
use crate::State;
use crate::ui::motion;
use crate::ui::parts::opening::Parts;
use crate::ui::parts::{self, Glyph, Say};
use crate::ui::tokens::{Type, floating};

pub(super) const UP_NEXT: &str = "queue-scroll";
pub(super) const RELATED: &str = "related-scroll";

pub(crate) fn is_list(key: &str) -> bool {
    key == UP_NEXT || key == RELATED || key == "comments-scroll"
}
/// As much as a hand takes hold of, and what is seen of it.
const HOLD: f32 = 14.;
const MARK: f32 = 3.;
const SHORTEST: f32 = 28.;
/// The height of the way back, and the room over and under it.
const BACK: f32 = 34.;
const GAP: f32 = 6.;

pub(super) struct Travel {
    at: ScrollPos,
    /// Where the song that plays and the list under it begin in the window.
    top: f32,
    /// The height of the mark's way, and where the mark is on it.
    rail: Cell<f32>,
    mark: Live<[f32; 4]>,
    /// How far the ends of the rows are from where they are laid out.
    ends: Live<[f32; 2]>,
    parts: Parts,
    /// The next song is out of sight, above (true) or below.
    away: Option<bool>,
    /// The height of the earlier songs above it, as last seen, and whether the
    /// list stays with the next song when that changes.
    home: f32,
    homing: bool,
    open: bool,
}

impl Default for Travel {
    fn default() -> Self {
        Self {
            at: ScrollPos::default(),
            top: 0.,
            rail: Cell::new(0.),
            mark: Live::new([0.; 4]),
            ends: Live::new([0.; 2]),
            parts: Parts::default(),
            away: None,
            home: 0.,
            homing: false,
            open: false,
        }
    }
}

impl Travel {
    /// The mark's place and length. None when everything is in sight.
    fn thumb(&self) -> Option<(f32, f32)> {
        let (max, view, rail) = (self.at.max[1], self.at.viewport[1], self.rail.get());
        if max < 1. || rail < SHORTEST {
            return None;
        }
        let long = (rail * view / (max + view)).max(SHORTEST);
        let k = (self.at.offset[1] / max).clamp(0., 1.);
        Some(((rail - long) * k, long))
    }

    fn draw(&self) {
        let (y, long) = self.thumb().unwrap_or_default();
        self.mark.set([HOLD - 4. - MARK, y, MARK, long]);
    }

    #[cfg(all(test, feature = "probe"))]
    pub(super) fn offset(&self) -> f32 {
        self.at.offset[1]
    }

    fn at_home(&self) -> bool {
        (self.at.offset[1] - self.home.min(self.at.max[1])).abs() < 1.
    }

    fn way(&self) -> Option<bool> {
        let off = self.at.offset[1] - self.home.min(self.at.max[1]);
        let far = (0.6 * self.at.viewport[1]).max(240.);
        (off.abs() > far).then_some(off > 0.)
    }
}

pub(crate) fn ends(s: &State) -> Live<[f32; 2]> {
    s.queue.travel.ends.clone()
}

/// How far the names and the ends of the rows are to be seen.
pub(crate) fn parts(s: &State) -> &Parts {
    &s.queue.travel.parts
}

/// The height of the earlier songs above the next one.
fn home(s: &State) -> f32 {
    let earlier = &s.queue.previous;
    if earlier.expanded {
        earlier.tracks.len() as f32 * ROW
    } else {
        0.
    }
}

/// How far the first row is below the top of the list as it is scrolled now.
fn first_row(s: &State) -> f32 {
    let none = s.queue.previous.tracks.is_empty();
    let line = if none { 0. } else { EARLIER };
    line + home(s) - s.queue.travel.at.offset[1]
}

/// The song that plays and the list under it, all that takes a drop.
pub(super) fn placed(list: El) -> El {
    list.on_layout_tx(|s: &mut State, [_, y, ..], tx| {
        s.queue.travel.top = y;
        tx.live_only();
    })
}

/// How far this height of the window is below the top of the first row, and of
/// the list. The height inside a row that Rune gives can be wrong when a move and
/// the release come in one frame.
pub(super) fn below(s: &State, y: f32) -> [f32; 2] {
    let current = if s.current().is_some() { CURRENT } else { 0. };
    let list = y - s.queue.travel.top - current;
    [list - first_row(s), list]
}

/// A list in the panel moved, or has another length or height.
pub(crate) fn scrolled(s: &mut State, id: &str, at: ScrollPos, tx: &mut Tx) {
    if !is_list(id) {
        return tx.live_only();
    }
    let up_next = id == UP_NEXT;
    let travel = &mut s.queue.travel;
    let before = (travel.at.offset[1] - travel.home).abs();
    travel.at = at;
    if travel.at_home() {
        travel.homing = true;
    } else if (at.offset[1] - travel.home).abs() > before {
        // Someone goes somewhere else.
        travel.homing = false;
    }
    travel.draw();
    let away = if up_next { travel.way() } else { None };
    let same = std::mem::replace(&mut travel.away, away) == away;
    // The list also scrolls by itself, to stay with a song or at its end.
    let hand = matches!(at.source, ScrollSource::Direct | ScrollSource::Momentum);
    let moved = up_next && (hand || s.wheel.turned(id, tx)) && drops::scrolled(s);
    // The word for the way back comes and goes with a build of its own.
    if same && !moved {
        tx.live_only();
    } else if !same && !s.wheel.reduced.get() {
        // Rune shows at once what a list moving by itself changes.
        tx.animated();
    }
}

/// Stay with the next song when there are more songs above it.
pub(super) fn poll(s: &mut State, tx: &mut Tx, visible: bool) {
    if visible && !s.queue.travel.open {
        // It opens on what comes next.
        s.queue.previous.fold();
        tx.scroll_to_instant(UP_NEXT, 0., 0.);
        s.queue.travel.homing = true;
        s.queue.travel.away = None;
    }
    let home = home(s);
    let travel = &mut s.queue.travel;
    travel.open = visible;
    if travel.home == home {
        return;
    }
    travel.home = home;
    if visible && travel.homing {
        tx.scroll_to_instant(UP_NEXT, 0., home);
    }
}

/// Back to the next song.
pub(super) fn return_home(s: &mut State, tx: &mut Tx) {
    s.wheel.stop();
    s.queue.travel.homing = true;
    tx.scroll_to(UP_NEXT, 0., home(s));
}

/// Show the earlier songs and go up to the newest, or put them away again.
/// What is in sight stays where it is.
pub(super) fn earlier(s: &mut State, revision: u64, tx: &mut Tx) {
    let before = home(s);
    s.queue.previous.toggle(revision);
    let after = home(s);
    if before == after {
        return;
    }
    s.wheel.stop();
    let travel = &mut s.queue.travel;
    travel.home = after;
    let at = (travel.at.offset[1] + after - before).max(0.);
    tx.scroll_to_instant(UP_NEXT, 0., at);
    if after > 0. {
        travel.homing = false;
        let shown = (0.4 * travel.at.viewport[1] / ROW).floor().max(1.) * ROW;
        tx.scroll_to_y(UP_NEXT, (after - shown).max(0.));
    }
}

/// The scroll mark, in the panel's own margin. It ends above the player bar.
pub(super) fn mark(s: &State, list: &'static str, width: f32, margin: f32, rail: f32) -> El {
    let travel = &s.queue.travel;
    let look = &s.look;
    if travel.rail.replace(rail) != rail {
        travel.draw();
    }
    let drag = move |s: &mut State, drag: &mut Drag, tx: &mut Tx| {
        tx.live_only();
        let travel = &s.queue.travel;
        let Some((y, long)) = travel.thumb() else {
            return;
        };
        if drag.phase == Phase::Down {
            let on = (y..y + long).contains(&drag.y);
            drag.data = if on { drag.y - y } else { long * 0.5 };
        }
        let way = (travel.rail.get() - long).max(1.);
        let k = ((drag.y - drag.data) / way).clamp(0., 1.);
        let to = k * travel.at.max[1];
        s.wheel.stop();
        tx.scroll_to_instant(list, 0., to);
    };
    let response = motion::fade(motion::HOVER);
    el().key("queue-mark")
        .absolute(width + margin - HOLD, 0.)
        .size(HOLD, rail)
        .hit()
        .hover_group()
        .hover_motion(response, response)
        .a11y_hidden()
        .on_drag(drag)
        .child(
            el().absolute(0., 0.)
                .size(MARK, SHORTEST)
                .radius(MARK * 0.5)
                .live_rect(&travel.mark)
                .fill(look.light.rail)
                .group_fill(look.light.ink2),
        )
}

fn away(s: &State) -> Option<bool> {
    s.queue.travel.away.filter(|_| tab(s) == Tab::UpNext)
}

/// The room under the last row, so that the way back never lies on it.
pub(super) fn under(s: &State) -> f32 {
    away(s).map_or(0., |_| BACK + 2. * GAP)
}

/// The way back, when the next song is far out of sight.
pub(super) fn back(s: &State, end: f32) -> Option<El> {
    let above = away(s)?;
    let look = &s.look;
    let label = s.tr(/* tr */ "Back to Up next");
    let glyph = if above { Glyph::Rise } else { Glyph::Fall };
    let button = parts::target(look, Say::new("queue-back", &label), false)
        .h(BACK)
        .px(14.)
        .gap(8.)
        .radius(17.)
        .fill(look.solid)
        .child(glyph.el(16., look.on_solid))
        .child(parts::say(&label, Type::Button, look.on_solid))
        .on_press(return_home);
    let button = parts::felt(floating(look, button), 0.97);
    let line = row()
        .key("queue-back-line")
        .absolute(0., 0.)
        .w_full()
        .h_full()
        .pb(end + GAP)
        .justify_center()
        .items_end()
        .child(button);
    Some(if s.wheel.reduced.get() {
        motion::pane(line, true)
    } else {
        motion::selection(line, false)
    })
}
