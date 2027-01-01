//! Motion shared by the player windows. Rune measures durations in seconds.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use rune::live::{Bound, LiveValue};
use rune::{
    Anim, AnimExt, Color, Curve, Easing, El, LineCap, Live, LiveShape, Shape, Spring, Transition,
    Velocity, canvas, col, el,
};

use crate::frosted::blurs;

pub const EASE_OUT: Easing = Easing::cubic(0.23, 1., 0.32, 1.);
pub const DRAWER: Easing = Easing::cubic(0.32, 0.72, 0., 1.);
pub const HOVER: Curve = Curve::linear(0.1);
/// Short reads finish before a loading line or a row of places appears.
pub(crate) const PATIENCE: f64 = 0.15;
pub const FAST: Curve = Curve::tween(0.14, EASE_OUT);
pub const REDUCED_FAST: Curve = Curve::tween(0.1, EASE_OUT);
/// How long a shelf takes to turn a page.
pub(crate) const PAGE_TURN: f64 = 0.28;
pub const MORPH: Spring = Spring::new(0.24, 0.25);
/// The knob of a switch and its ground.
pub(crate) const TURN: Spring = Spring::from_omega_zeta(speed::MARK, 1.);
/// The edge of a switch's knob that goes first, and the one that follows it.
const KNOB: (Spring, Spring) = (
    Spring::from_omega_zeta(60., 1.),
    Spring::from_omega_zeta(speed::MOVE, 1.),
);
/// How long the knob takes from one ink to the other.
const INKS: f32 = 0.04;
/// What makes room for itself under a row.
pub(crate) const OPEN: Spring = Spring::from_omega_zeta(speed::MOVE, 1.);
/// Until it has made three quarters of that room.
const ROOM: f32 = 2.7 / speed::MOVE;
const ROW: Curve = Curve::tween(0.1, Easing::cubic(0.25, 0.1, 0.25, 1.));
/// How a press goes in and comes back: it is at its smallest after 80 ms.
const PUSH: (f32, Spring) = (12.5, Spring::from_omega_zeta(12.5, 1.));
const RELEASE: Spring = Spring::new(0.32, 0.2);

/// Rune fades whatever a commit adds or removes and springs whatever it moves,
/// unless an ancestor says otherwise. Every window's view ends here, so nothing
/// it holds does either, popups included, and `checks` fails on a window that
/// forgets. The transitions below are the only exceptions, and
/// `probe::switches` fails on an element outside both.
pub(crate) fn still(root: El) -> El {
    root.instant_changes().transition(Transition::none())
}

/// Let one element out of `still`, under a name the checks can read. What it
/// holds stays still, so call this once its children are in place.
fn named(name: &'static str, mut el: El) -> El {
    for child in &mut el.children {
        if child.cold.trace_name.is_none() {
            let held = std::mem::replace(child, rune::el());
            *child = still(held);
        }
    }
    el.animated_changes()
        .trace_name(name)
        .transition(Transition::none())
}

fn shown(
    name: &'static str,
    el: El,
    transition: Transition,
    enter: impl Into<Anim>,
    exit: impl Into<Anim>,
) -> El {
    named(name, el)
        .frame_motion(Anim::INSTANT)
        .transition(transition)
        .transition_motion(enter, exit)
}

/// How a surface moves that `frosted::soft` brings and takes away. A blur has to
/// come out of nothing with what it is on, which Rune can not do.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Glides {
    #[default]
    Dialog,
    /// Out of what it hangs on.
    Opens,
    /// A short explanation just under its title.
    Info,
    /// To its place from below.
    Rises,
}

impl Glides {
    const ALL: [Self; 4] = [Self::Dialog, Self::Opens, Self::Info, Self::Rises];

    const fn name(self) -> &'static str {
        match self {
            Self::Dialog => "glass",
            Self::Opens => "opens",
            Self::Info => "info",
            Self::Rises => "glass-rises",
        }
    }

    /// How far below its place it starts.
    pub(crate) const fn from(self) -> f32 {
        match self {
            Self::Info => -4.,
            Self::Rises => RISE,
            Self::Dialog => 4.,
            Self::Opens => 0.,
        }
    }
}

/// The way of the bar for picked songs, and the size at which a tip starts.
pub(crate) const RISE: f32 = 8.;
const SMALL: f32 = 0.97;

fn glass(el: El, glides: Glides) -> El {
    named(glides.name(), el).frame_motion(Anim::INSTANT)
}

/// How this one moves, if it is glass that comes and goes.
pub(crate) fn glides(el: &El) -> Option<Glides> {
    let name = el.cold.get()?.trace_name?;
    Glides::ALL.into_iter().find(|way| way.name() == name)
}

/// An element that is always there and changes opacity, scale, corners or
/// offset on its own curves. Its place in the layout still changes at once.
pub(crate) fn moves(name: &'static str, el: El) -> El {
    named(name, el).frame_motion(Anim::INSTANT)
}

/// The ground of the chosen one of a row goes from the last one to the next,
/// its left edge and its width together, and on from where it is when that
/// changes again.
pub(crate) fn mark(ground: El, reduced: bool) -> El {
    let ground = named("mark", ground);
    if reduced {
        return ground.frame_motion(Anim::INSTANT);
    }
    ground.frame_motion(TURN)
}

/// The same for a knob that lies under the chosen one: the edge in front goes first and the
/// back one follows, as in a switch. In somebody's hand it is where that is.
pub(crate) fn knob_under(ground: El, at_once: bool) -> El {
    edges(ground, KNOB, at_once)
}

/// What is drawn on that knob and stands still while it goes. It goes the other way, so its
/// left edge needs the springs the other way round to make up for that of the knob.
pub(crate) fn stands_on_knob(names: El, at_once: bool) -> El {
    edges(names, (KNOB.1, KNOB.0), at_once)
}

fn edges(el: El, (front, back): (Spring, Spring), at_once: bool) -> El {
    let el = named("mark", el);
    if at_once {
        return el.frame_motion(Anim::INSTANT);
    }
    el.motion(TURN).lead(front, back)
}

/// The two faces of a switch's knob, off and on, one over the other. The edge in front goes
/// first and the back one follows, each on from where it is when that turns round. The
/// faces change long before it arrives, so that it never sinks into a grey.
pub(crate) fn knob(faces: [El; 2], on: bool, reduced: bool) -> [El; 2] {
    let [off, over] = faces;
    // The one below goes once it is covered, so that no edge is drawn twice.
    let gone = if on {
        Curve::linear(0.02).delay(INKS)
    } else {
        Anim::INSTANT
    };
    let turn = |el: El, shown: bool, ink: Anim| {
        let el = named("knob", el).opacity(f32::from(shown));
        if reduced {
            return el.frame_motion(Anim::INSTANT).opacity_motion(Anim::INSTANT);
        }
        el.motion(TURN).lead(KNOB.0, KNOB.1).opacity_motion(ink)
    };
    [
        turn(off, !on, gone),
        turn(over, on, Curve::linear(INKS).into()),
    ]
}

/// The ground of a switch that is on. It is there at once behind the knob, and grows with it.
pub(crate) fn fills(el: El, on: bool, reduced: bool) -> El {
    let el = named("fill", el).opacity(f32::from(on));
    if reduced {
        return el.frame_motion(Anim::INSTANT).opacity_motion(Anim::INSTANT);
    }
    el.frame_motion(KNOB.0).opacity_motion(Curve::linear(0.024))
}

/// The name under that ground, which has the same name on it. This one goes once
/// the ground has come to rest over it, so that no edge is drawn twice, and it is
/// back at once as the ground leaves.
pub(crate) fn covered(name: El, covered: bool, reduced: bool) -> El {
    let way = if covered && !reduced {
        // By then a spring of this speed has less than a point left of any way.
        Curve::tween(0.03, Easing::Linear).delay(9. / speed::MARK)
    } else {
        Anim::INSTANT
    };
    let ink = f32::from(!covered);
    moves("covered", name.opacity(ink).opacity_motion(way))
}

thread_local! {
    static HIGHS: RefCell<HashMap<String, Live<f32>>> = RefCell::default();
    static ROOMS: RefCell<HashMap<String, Room>> = RefCell::default();
}

/// Rune loses a height that a view only declares when another view follows in the
/// same frame. So both of these keep theirs, by the element's key and while it is there.
fn key_of(el: &El) -> String {
    let key = el.key.as_deref().unwrap_or_default().to_owned();
    debug_assert!(!key.is_empty(), "its height is kept by its key");
    key
}

/// The room for what [`opens`]. At rest it is as high as that by itself.
struct Room {
    open: bool,
    /// Since it last set off, until it is seen to be open.
    moves: bool,
    to: Live<f32>,
    /// How high it is drawn. Writing it down asks for no view.
    laid: Rc<Cell<f32>>,
}

/// What opens under a row pushes the rows below it down, and lets them back up.
/// It has to be there, empty, while it is closed, and it has to have a key.
pub(crate) fn opens(el: El, open: bool, reduced: bool) -> El {
    let key = key_of(&el);
    let name = format!("{key}-room");
    let el = col().key(name.as_str()).w_full().child(el);
    let el = ROOMS.with_borrow_mut(|all| {
        if !all.contains_key(&name) {
            all.retain(|_, one| Rc::strong_count(&one.laid) > 1);
        }
        let one = all.entry(name.clone()).or_insert_with(|| Room {
            open,
            moves: false,
            to: Live::new(0.),
            laid: Rc::default(),
        });
        let from = one.laid.get();
        let laid = one.laid.clone();
        let sets_off = one.open != open;
        let (el, mounted) = if sets_off || one.moves {
            let there = rune::memo::layout_with(&name, move |r| laid.set(r[3]));
            (el, there.is_some())
        } else {
            // At rest only the next change needs this height. Reading it in
            // the view would build the whole page twice on first appearance.
            let el = el.on_layout_any_exact(move |[_, _, _, h], tx| {
                laid.set(h);
                tx.live_only();
            });
            (el, true)
        };
        if !mounted || sets_off && reduced {
            // It comes, or changes, without a way.
            (one.open, one.moves, one.to) = (open, false, Live::new(0.));
        } else if sets_off {
            if !open && !one.moves {
                one.to = Live::new(from);
                one.to.pulse(from, 0., Duration::ZERO);
            } else if !open {
                one.to.set(0.);
            }
            (one.open, one.moves) = (open, true);
        }
        if open && one.moves {
            // Rune builds the view again in the same commit once it knows this height.
            let own = rune::memo::layout_with(&key, |r| r[3]);
            let own = own.unwrap_or(one.to.get());
            let arrived = move |r: [f32; 4]| (r[3] - own).abs() < 0.1;
            let arrived = rune::memo::layout_with(&name, arrived) == Some(true);
            // The view that sets it off has the height from before.
            let changed = one.to.set(own);
            one.moves = sets_off || changed || !arrived;
        }
        match (open, one.moves) {
            (true, false) => el,
            (true, true) | (false, false) => el.clip_y().live_height(one.to.smooth(OPEN)),
            (false, true) => {
                let way = one.to.smooth_with(Anim::INSTANT).rest(OPEN);
                let mut el = el.clip_y().live_height(way);
                // From rest there was none before, and Rune would start at the end.
                el.cold.live.iter_mut().for_each(Bound::mark_pending_set);
                el
            }
        }
    });
    moves("group", el)
}

/// A list gets as high as what is on it now. It has to have a key.
pub(crate) fn fits(el: El, high: f32, reduced: bool) -> El {
    let to = kept_high(&el, high);
    if !reduced {
        to.set(high);
    } else if to.get() != high {
        to.snap(high);
    }
    moves("fits", el.live_height(to.smooth(OPEN)))
}

/// The same for what is as high as its content, but no higher than `most`. The
/// height comes from the drawing and asks for no view.
pub(crate) fn fits_most(el: El, content: El, most: f32) -> El {
    let to = kept_high(&el, most);
    let drawn = to.clone();
    let content = content.on_layout_any_exact(move |[_, _, _, high], tx| {
        drawn.set(high.min(most));
        tx.live_only();
    });
    moves("fits", el.child(content).live_height(to.smooth(OPEN)))
}

/// The height kept by this key, or a new one.
fn kept_high(el: &El, high: f32) -> Live<f32> {
    HIGHS.with_borrow_mut(|all| {
        all.retain(|_, to| Arc::strong_count(&to.source) > 1);
        let to = all.entry(key_of(el)).or_insert_with(|| Live::new(high));
        to.clone()
    })
}

/// How long a row is that [`spans`], kept for the same reason.
pub(crate) struct Long(Live<f32>);

impl Default for Long {
    fn default() -> Self {
        Self(Live::new(0.))
    }
}

/// The same for a row that gets as long as what is in it. While `with` moves, it
/// goes the way that does.
pub(crate) fn spans(el: El, kept: &Long, long: f32, with: Option<Motion>, reduced: bool) -> El {
    if reduced {
        kept.0.snap(long);
        return moves("spans", el.live_width(&kept.0));
    }
    kept.0.set(long);
    let with = with.filter(|with| with.moving());
    let way = with.map_or(OPEN, Motion::spring);
    moves("spans", el.live_width(kept.0.smooth(way)))
}

/// How much of one thing in a row of what [`opens`] shows, with this much of all
/// the rows open: it comes, and goes, between two shares of its own row. `row`
/// says which one that is, and of how many.
pub(crate) fn seen(open: f32, row: (usize, usize), share: [f32; 2]) -> f32 {
    let [from, to] = share;
    let own = open * row.1 as f32 - row.0 as f32;
    ((own - from) / (to - from)).clamp(0., 1.)
}

/// A control or a short notice that comes and goes in place. Its children
/// take the same opacity and stop receiving input together on the way out.
pub(crate) fn ink(el: El) -> El {
    shown(
        "ink",
        el,
        Transition::opacity(),
        TURN,
        Spring::from_omega_zeta(speed::TOUCH, 1.),
    )
    .enter_in_instant()
}

/// Only a correction brings a line in. Virtualized rows are already in place.
/// The replacement asks the outgoing words to leave, so a change of song
/// never fades a previous correction over the new song.
pub(crate) fn phrase(parent: El, words: El, corrected: bool, reduced: bool) -> El {
    let words = named("phrase", words).frame_motion(Anim::INSTANT);
    if !corrected {
        return parent.child(words);
    }
    // At four time constants the old strokes are down to 9% opacity.
    // The correction can start here without a double image or a blank beat.
    let words = words
        .transition(Transition::opacity())
        .transition_motion(TURN, Anim::INSTANT)
        .enter_in_instant()
        .enter_delay(4. / speed::TOUCH);
    // Rune reduces springs to a 180 ms fade that would still be legible
    // over the new words. A shorter tween keeps its length.
    let exit: Anim = if reduced {
        REDUCED_FAST.into()
    } else {
        Spring::from_omega_zeta(speed::TOUCH, 1.).into()
    };
    parent
        .child_exit(Transition::opacity())
        .child_exit_motion(exit)
        .child(words)
}

/// An answer in the place of the last one: that one is gone, and the ink of
/// this one arrives.
pub(crate) fn answers(el: El, reduced: bool) -> El {
    if reduced {
        return el;
    }
    let ink = Transition::opacity();
    shown("answer", el, ink, TURN, Anim::INSTANT).enter_in_instant()
}

/// A single status line, without the list's crossing of places and rows.
/// Rune keeps the delay when motion is reduced.
pub(crate) fn waiting(el: El) -> El {
    answers(el, false).enter_delay(PATIENCE as f32)
}

/// Keep the same grace period as a status line. Leave from the opacity
/// already reached so a fast answer never brings an unseen shape to life.
pub(crate) fn placeholder(el: El, reduced: bool) -> El {
    let place = waiting(el);
    if reduced {
        place
    } else {
        place.transition_motion(TURN, Spring::from_omega_zeta(speed::TOUCH, 1.))
    }
}

/// One of several that stand together, told apart by its key. The others go to their
/// new places as in a list, on from where they are. A new one comes once there is
/// room for it, and one that goes fades where it was. `resized` is a new width,
/// which moves nobody.
pub(crate) fn seat(el: El, resized: bool, reduced: bool) -> El {
    if reduced {
        return el;
    }
    let way = if resized { Anim::INSTANT } else { OPEN.into() };
    named("seat", el)
        .frame_motion(way)
        .transition(Transition::opacity())
        .transition_motion(TURN, Spring::from_omega_zeta(speed::TOUCH, 1.))
        .enter_in_instant()
        .enter_delay(ROOM)
}

/// The arrow of what opens a list or a part of the page: down, and up while that is
/// open. Its two arms go through a flat line, so that it never points to a side, and
/// they are there as soon as the list is, or gone with it.
#[derive(Clone, Copy)]
pub(crate) struct Arrow {
    side: f32,
    /// From its point to either end, and how thick it is.
    reach: f32,
    line: f32,
}

impl Arrow {
    /// Like `Glyph::Down`.
    pub(crate) const fn new(side: f32) -> Self {
        Self {
            side,
            reach: side * 5.2 / 20.,
            line: side * 1.6 / 20.,
        }
    }

    /// The shorter, heavier chevron of a choice pill.
    pub(crate) const fn pill(side: f32) -> Self {
        Self {
            side,
            reach: side * 5.4 / 20.,
            line: side * 2. / 20.,
        }
    }

    /// Beside something else in one picture.
    pub(crate) const fn small(side: f32) -> Self {
        Self {
            side,
            reach: side * 2.4 / 20.,
            line: side * 1.6 / 20.,
        }
    }

    pub(crate) fn el(self, ink: rune::Color, up: bool, reduced: bool) -> El {
        self.turn(ink, up, reduced, Spring::from_omega_zeta(speed::TOUCH, 1.))
    }

    pub(crate) fn turn(self, ink: rune::Color, up: bool, reduced: bool, way: Spring) -> El {
        let Self { side, reach, line } = self;
        let half = reach * std::f32::consts::FRAC_1_SQRT_2;
        let arm = |right: bool| {
            let mid = side * 0.5;
            let ends = [[mid - half, mid], [mid + half, mid]];
            let shape = Shape::new().line(ends[0], ends[1], line, LineCap::Round, ink);
            let turn = if up == right { 1. } else { -1. };
            let arm = canvas(shape)
                .absolute(if right { reach } else { -reach } * 0.5, 0.)
                .size(side, side)
                .rotate(turn * std::f32::consts::FRAC_PI_4)
                .key(if right { "arrow" } else { "arrow-left" })
                .inert()
                .a11y_hidden();
            if reduced {
                return arm;
            }
            moves("arrow", arm.rotate_motion(way))
        };
        el().size(side, side).child(arm(false)).child(arm(true))
    }
}

/// A ring or a mark whose ink comes and goes. It is always there.
pub(crate) fn lit(el: El, on: bool, reduced: bool) -> El {
    let ink = if reduced { Anim::INSTANT } else { TURN.into() };
    moves("lit", el.opacity(f32::from(on)).opacity_motion(ink))
}

/// A button that has nothing to do for now. It dims once that has taken `patience` seconds,
/// so that a short wait doesn't make it blink, and is back without one.
pub(crate) fn rests(el: El, rests: bool, patience: f32, reduced: bool) -> El {
    let way = if reduced {
        Anim::INSTANT
    } else if rests {
        Curve::linear(INKS).delay(patience)
    } else {
        Curve::linear(INKS).into()
    };
    let ink = if rests { 0.42 } else { 1. };
    moves("rests", el.opacity(ink).opacity_motion(way))
}

/// Let the last picture leave even if the title disappears.
pub(crate) fn info(el: El, reduced: bool) -> El {
    if reduced { el } else { glass(el, Glides::Info) }
}

/// A menu, a list or a small panel. It comes out of what it hangs on and goes
/// back into that. What hangs on nothing only grows a little.
pub(crate) fn pop(el: El, reduced: bool) -> El {
    let el = crate::ui::parts::menu::at_chosen(el);
    if reduced {
        return el;
    }
    if blurs(&el) || el.cold.get().is_some_and(|c| c.above.is_some()) {
        return glass(el, Glides::Opens);
    }
    let grow = Transition::opacity().combined(Transition::scale(SMALL));
    let (enter, exit) = (Curve::tween(0.15, EASE_OUT), Curve::tween(0.12, EASE_OUT));
    shown("pop", el, grow, enter, exit).enter_in_instant()
}

/// A notice of the new design, coming up over the bar.
pub(crate) fn rise(el: El, reduced: bool) -> El {
    if reduced {
        return el;
    }
    let rise = Transition::opacity().combined(Transition::offset(0., 6.));
    let (enter, exit) = (Curve::tween(0.2, EASE_OUT), Curve::tween(0.16, EASE_OUT));
    shown("rise", el, rise, enter, exit).enter_in_instant()
}

/// The layer that holds a dialog or a song's menu, with its scrim.
pub(crate) fn dialog(el: El, reduced: bool) -> El {
    if reduced {
        return el;
    }
    dialog_motion(el, Transition::opacity())
}

fn dialog_motion(el: El, way: Transition) -> El {
    let enter = Spring::from_omega_zeta(speed::MARK, 1.);
    let exit = Spring::from_omega_zeta(speed::TOUCH, 1.);
    shown("dialog", el, way, enter, exit)
}

/// Only the scrim fades in. Rune can move a solid panel itself, but a
/// blur has to leave with the picture kept by `frosted`.
pub(crate) fn over(layer: El, reduced: bool) -> Vec<El> {
    if reduced {
        return vec![layer];
    }
    let key = format!("{}-scrim", layer.key_ref().unwrap_or_default());
    let scrim = rune::el()
        .key(key)
        .absolute(0., 0.)
        .w_full()
        .h_full()
        .fill(layer.vis.fill)
        .inert()
        .a11y_hidden();
    let mut layer = layer.fill(rune::Color::TRANSPARENT);
    let layer = if let Some(panel) = layer.children.iter_mut().find(|el| blurs(el)) {
        let held = std::mem::replace(panel, rune::el());
        *panel = glass(held, Glides::Dialog);
        layer.transition(Transition::none())
    } else {
        dialog_motion(layer, Transition::offset(0., Glides::Dialog.from()))
    };
    vec![dialog(scrim, false), layer]
}

/// A menu that opens from an edge. Its layout and hit targets are at full size
/// from the first frame.
pub(crate) fn unfold(el: El, effect: Transition, reduced: bool) -> El {
    if reduced {
        return el;
    }
    let (enter, exit) = (Curve::tween(0.16, EASE_OUT), Curve::tween(0.14, DRAWER));
    shown("unfold", el, effect.fade_last(0.01), enter, exit).enter_in_instant()
}

/// What comes up over the bar: the commands for picked songs, the way back to the next one.
pub(crate) fn selection(mut el: El, reduced: bool) -> El {
    if reduced {
        return el;
    }
    if let Some(bar) = el.children.iter_mut().find(|el| blurs(el)) {
        let held = std::mem::replace(bar, rune::el());
        *bar = glass(held, Glides::Rises);
        return el;
    }
    let rise = Transition::opacity().combined(Transition::offset(0., RISE));
    let enter = Curve::tween(0.22, EASE_OUT);
    shown("selection", el, rise, enter, FAST).enter_in_instant()
}

/// A quick pass over a field should not flash its keys. Taking focus
/// ends the hover and uses the same fade as leaving the field.
pub(crate) fn shortcut(el: El, reduced: bool) -> El {
    let keys = el.group_opacity(0., 1.);
    if reduced {
        keys.group_motion(Anim::INSTANT, Anim::INSTANT)
    } else {
        keys.group_motion(TURN.delay(INKS), Spring::from_omega_zeta(speed::TOUCH, 1.))
    }
}

/// The button that empties a search field.
pub(crate) fn clear(el: El) -> El {
    let grow = Transition::scale(0.88).allow_small_scale();
    shown("clear", el, grow, REDUCED_FAST, REDUCED_FAST).enter_in_instant()
}

/// A confirmation can take over the menu's place before it has closed.
/// Let the last image leave without keeping any of the old commands live.
pub(crate) fn replaced_menu(el: El) -> El {
    shown(
        "replaced-menu",
        el,
        Transition::opacity(),
        Anim::INSTANT,
        Spring::from_omega_zeta(speed::TOUCH, 1.),
    )
}

/// Growth draws each row just below the visible part of its predecessor.
/// A separate frame spring here would move the row a second time.
pub(crate) fn discussion_row(el: El, replacing: bool, reduced: bool) -> El {
    if reduced {
        return el;
    }
    let row = el.fold_glide(OPEN).fold_feather(4.);
    if replacing {
        return row;
    }
    shown(
        "discussion-row",
        row,
        Transition::opacity(),
        TURN,
        Spring::from_omega_zeta(speed::TOUCH, 1.),
    )
    .enter_in_instant()
}

/// A complete reorder keeps both lists in place as their ink crosses.
pub(crate) fn swap(el: El) -> El {
    shown(
        "discussion",
        el,
        Transition::opacity(),
        TURN.merge(),
        Spring::from_omega_zeta(speed::TOUCH, 1.).merge(),
    )
    .enter_delay(1. / speed::TOUCH)
}

/// One tab of the queue panel taking over from another.
pub(crate) fn pane(el: El, reduced: bool) -> El {
    let fade = Transition::opacity();
    if reduced {
        let curve = REDUCED_FAST.merge().preserve_reduced_easing();
        shown("pane", el, fade, curve, curve)
    } else {
        let rise = fade.combined(Transition::offset(0., 4.));
        shown("pane", el, rise, FAST.merge(), FAST.merge())
    }
}

/// Rune lands updates from an idle window immediately. A change to the
/// displayed palette is a visual event even if it came from the OS or a
/// cover worker. Remember the target so clock polls never restart the fade.
#[derive(Default)]
pub(crate) struct Palette {
    background: Option<rune::Color>,
    sleeve: Option<std::sync::Arc<str>>,
    until: f64,
}

impl Palette {
    pub fn sync(
        &mut self,
        tx: &mut rune::Tx,
        t: &super::Theme,
        reduced: bool,
        sleeve: Option<std::sync::Arc<str>>,
    ) {
        // A higher resolution of the same sleeve can yield a slightly
        // different tint. Only a new sleeve should start a transition.
        let previous = std::mem::replace(&mut self.sleeve, sleeve);
        let Some(bg) = self.background.replace(t.bg) else {
            return;
        };
        let duration = if t.high_contrast {
            0.
        } else if bg != t.bg {
            if reduced { 0. } else { 0.2 }
        } else if self.sleeve != previous {
            if self.sleeve.is_some() && previous.is_some() {
                0.3
            } else {
                0.
            }
        } else {
            // A second unprompted commit can land an existing paint
            // track. Keep that track moving without scheduling a wake.
            if tx.clock() < self.until {
                tx.animated();
            }
            return;
        };
        self.until = tx.clock() + duration;
        if duration > 0. {
            tx.animated();
            tx.color_motion(Spring::new(duration as f32, 0.));
        }
    }
}

/// The speeds of the design, one for each kind of movement: a critically damped
/// spring, this many a second. 99 % of the way takes 6.6 divided by it, so 83 ms
/// at 80 and 600 at 11. Lines of lyrics have their own time.
pub(crate) mod speed {
    /// A press, a pointer over something, ink that leaves.
    pub(crate) const TOUCH: f32 = 80.;
    /// A shape that turns, a heart, a switch, ink that arrives, a note.
    pub(crate) const MARK: f32 = 48.;
    /// A menu, a list or the volume going away.
    pub(crate) const CLOSE: f32 = 42.;
    /// A cover or the words of the next song, rows that close a gap.
    pub(crate) const MOVE: f32 = 36.;
    /// A menu, a list or the volume coming, and the song's page going back.
    pub(crate) const REVEAL: f32 = 30.;
    /// The song's page opening, and Up next becoming a card on it.
    pub(crate) const EXPAND: f32 = 16.;
    /// Every colour that comes from a cover. `ui::light::Change` is its law.
    pub(crate) const LIGHT: f32 = 11.;

    /// The most of its way that a movement of this speed covers in a time. It is
    /// never faster than this, from rest or turned round.
    #[cfg(all(test, feature = "probe"))]
    pub(crate) fn most(omega: f32, seconds: f64) -> f32 {
        omega / std::f32::consts::E * seconds as f32
    }
}

/// How fast a movement goes that names no speed.
const PACE: f32 = 20.;
/// When a movement ends, whatever is left of it: this divided by its speed.
/// From rest that is 0.07 %.
const REST: f64 = 9.7;
/// The share of the way that no longer shows.
const NEAR: f32 = 0.0006;
/// The most the first frame of a movement may take of it.
const FIRST: f64 = 1. / 60.;

/// What the frame clock reads, and which frame it is read for. One frame can
/// poll more than once. A window that is covered or hidden polls without one,
/// which is 0: nothing is drawn, so nothing waits for its first frame.
#[derive(Clone, Copy)]
pub(crate) struct Tick {
    pub now: f64,
    pub frame: u64,
}

impl Tick {
    /// For the view, which has no clock and may only jump.
    pub const NONE: Self = Self { now: 0., frame: 0 };
}

impl From<&rune::Tx> for Tick {
    fn from(tx: &rune::Tx) -> Self {
        Self {
            now: tx.clock(),
            frame: tx.frame_id(),
        }
    }
}

/// One movement between 0 and 1, on the window's frame clock.
///
/// Several things move by one value, each in its own way, and the scene asks
/// where it is. So it lives in the state and is stepped from `poll`, on Rune's
/// spring and by the rule its window host has for tracks: a frame that is late
/// because of what it started delays that start, and a movement already on its
/// way keeps time. What is drawn from it goes through `Followers`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Motion {
    value: f32,
    speed: f32,
    target: f32,
    /// Time spent on the way to this target.
    spent: f64,
    /// The clock at the last step.
    last: f64,
    /// The frame that set off, then the first one that took any time.
    first: [u64; 2],
    /// Its speed towards the open end and back, from `speed`.
    pace: Option<[f32; 2]>,
}

impl Motion {
    pub fn paced(there: f32, back: f32) -> Self {
        Self {
            pace: Some([there, back]),
            ..Self::default()
        }
    }

    fn pace(self, open: bool) -> f32 {
        self.pace.map_or(PACE, |p| p[usize::from(!open)])
    }

    fn spring(self) -> Spring {
        Spring::from_omega_zeta(self.pace(self.open()), 1.)
    }

    pub fn value(self) -> f32 {
        self.value
    }

    /// Whether it is at the open end or on its way there.
    pub fn open(self) -> bool {
        self.target == 1.
    }

    pub fn moving(self) -> bool {
        self.value != self.target
    }

    /// Arrive without travel.
    pub fn jump(&mut self, open: bool) {
        let at = f32::from(open);
        *self = Self {
            value: at,
            target: at,
            pace: self.pace,
            ..Self::default()
        };
    }

    /// Go towards an end. A new one is taken up from the value and the speed
    /// that were last drawn, and this frame draws them again.
    pub fn step(&mut self, open: bool, tick: Tick) {
        self.after(open, tick, 0., self.pace(open));
    }

    /// Keep heading for the old end during the delay, then turn at the
    /// given pace. A frame can spend part of its time on each spring.
    pub fn after(&mut self, open: bool, tick: Tick, delay: f64, pace: f32) {
        let Tick { now, frame } = tick;
        if self.open() != open {
            self.target = f32::from(open);
            self.spent = 0.;
            self.last = now;
            self.first = [frame; 2];
            return;
        }
        if !self.moving() {
            return;
        }
        let mut dt = (now - self.last).max(0.);
        self.last = now;
        let [start, next] = self.first;
        // A poll at the time it set off shows nothing yet and is not the first
        // frame either.
        if frame != 0 {
            if frame == start || next == start && dt == 0. {
                return;
            }
            if next == start {
                self.first[1] = frame;
            }
            if frame == self.first[1] {
                dt = dt.min((FIRST - self.spent).max(0.));
            }
        }
        if self.spent < delay && self.value != f32::from(!open) {
            let before = Spring::from_omega_zeta(self.pace(!open), 1.);
            let dt = dt.min(delay - self.spent);
            (self.value, self.speed) =
                before.sample(self.value, self.speed, f32::from(!open), dt as f32);
        }
        self.spent += dt;
        let spent = self.spent - delay;
        if spent <= 0. {
            return;
        }
        let dt = dt.min(spent);
        let spring = Spring::from_omega_zeta(pace, 1.);
        (self.value, self.speed) = spring.sample(self.value, self.speed, self.target, dt as f32);
        let near =
            (self.value - self.target).abs() < NEAR && self.speed.abs() < NEAR * spring.omega();
        if near || spent >= REST / f64::from(spring.omega()) {
            self.jump(open);
        }
    }

    /// Exchange two labels at zero opacity. The sign names the visible label.
    /// Two Touch springs in series leave the first one readable a little
    /// longer, still ending at Touch's rest time. Mark brings the other in.
    pub fn exchange(self, from: f32) -> f32 {
        let goal = if self.open() { 1. } else { -1. };
        if !self.moving() {
            return goal;
        }
        let mut seconds = self.spent as f32;
        let mut start = from;
        if start * goal < 0. {
            let z = seconds * speed::TOUCH;
            if z < REST as f32 {
                let left = |u: f32| (1. + u + u * u * (0.5 + u / 6.)) * (-u).exp();
                let rest = left(REST as f32);
                return start * (left(z) - rest) / (1. - rest);
            }
            seconds -= REST as f32 / speed::TOUCH;
            start = 0.;
        }
        TURN.sample(start, 0., goal, seconds).0
    }

    /// Stay where it was last drawn. The next step goes on from there, at the
    /// same speed, however long that takes.
    pub fn hold(&mut self) {
        self.last = f64::INFINITY;
    }

    /// Travel, or arrive at once when nothing may move.
    pub fn follow(&mut self, open: bool, tick: Tick, travel: bool) {
        if travel {
            self.step(open, tick);
        } else {
            self.jump(open);
        }
    }
}

/// One movement between 0 and 1 on a spring of its own speed, for a part that
/// opens and closes by itself. Turned round, it goes on from where it is.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Swell {
    value: f32,
    speed: f32,
    open: bool,
    last: f64,
    /// The first frame's share that is used up, and as in `Motion` the frame
    /// that set off, then the first one that took any time.
    spent: f64,
    first: [u64; 2],
}

impl Swell {
    /// Open and at rest.
    pub fn there() -> Self {
        Self {
            value: 1.,
            open: true,
            ..Self::default()
        }
    }

    /// Closed, and on its way from the next step on.
    fn opening() -> Self {
        Self::from(0.)
    }

    /// This far open, and on its way from the next step on.
    pub fn from(value: f32) -> Self {
        Self {
            value,
            open: true,
            last: f64::NEG_INFINITY,
            ..Self::default()
        }
    }

    pub fn value(self) -> f32 {
        self.value
    }

    /// Whether it is at the open end or on its way there.
    pub fn open(self) -> bool {
        self.open
    }

    pub fn moving(self) -> bool {
        self.value != f32::from(self.open)
    }

    /// Go towards an end on a critically damped spring, this many a second, or
    /// arrive at once.
    pub fn step(&mut self, open: bool, omega: f32, tick: Tick, travel: bool) {
        let Tick { now, frame } = tick;
        let to = f32::from(open);
        if !travel {
            *self = Self {
                value: to,
                open,
                ..Self::default()
            };
            return;
        }
        if self.open != open || self.last.is_infinite() {
            self.open = open;
            self.last = now;
            self.spent = 0.;
            self.first = [frame; 2];
            return;
        }
        let mut dt = (now - self.last).max(0.);
        self.last = now;
        if !self.moving() || dt == 0. {
            return;
        }
        // The frame that started it may have been a long one.
        let [start, next] = self.first;
        if frame != 0 {
            if next == start && frame != start {
                self.first[1] = frame;
            }
            if frame == start || frame == self.first[1] {
                dt = dt.min(FIRST - self.spent);
                self.spent += dt;
            }
        }
        let spring = Spring::from_omega_zeta(omega, 1.);
        (self.value, self.speed) = spring.sample(self.value, self.speed, to, dt as f32);
        if (self.value - to).abs() < NEAR && self.speed.abs() < NEAR * omega {
            (self.value, self.speed) = (to, 0.);
        }
    }
}

/// A place that was just opened: it comes the last few points to where it is,
/// and its ink arrives. It is one step from `poll` a frame, without another
/// view, and nothing at rest.
pub(crate) struct Arrival {
    offset: Live<[f32; 2]>,
    ink: Live<f32>,
    from: [f32; 2],
    omega: f32,
    way: Swell,
    seen: Swell,
}

impl Default for Arrival {
    fn default() -> Self {
        Self {
            offset: Live::new([0.; 2]),
            ink: Live::new(1.),
            from: [0.; 2],
            omega: speed::MOVE,
            way: Swell::there(),
            seen: Swell::there(),
        }
    }
}

impl Arrival {
    /// Below this ink Rune gives an element no presses.
    pub const LEAST: f32 = 0.002;

    /// It comes from here, this fast. The next frame draws it there. Another one
    /// before this one is there goes on from where it is, as clear as it is by now,
    /// however little is left.
    pub fn start(&mut self, from: [f32; 2], omega: f32) {
        let left = 1. - self.way.value();
        if self.way.moving() && left > 0. {
            self.from = self.left();
            self.way = Swell {
                speed: self.way.speed / left,
                last: self.way.last,
                // The next step counts from the last one, whatever that was for.
                spent: self.way.spent,
                first: self.way.first,
                ..Swell::opening()
            };
        } else if !self.moving() {
            self.from = from;
            (self.way, self.seen) = (Swell::opening(), Swell::opening());
        }
        self.omega = omega;
        self.draw();
    }

    pub fn land(&mut self) {
        if self.moving() {
            (self.way, self.seen) = (Swell::there(), Swell::there());
            self.draw();
        }
    }

    pub fn moving(&self) -> bool {
        self.way.moving() || self.seen.moving()
    }

    /// Whether another frame has to follow.
    pub fn step(&mut self, tick: Tick) -> bool {
        if !self.moving() {
            return false;
        }
        self.way.step(true, self.omega, tick, true);
        self.seen.step(true, speed::MARK, tick, true);
        self.draw();
        self.moving()
    }

    fn draw(&self) {
        self.offset.set(self.left());
        self.ink.set(self.seen.value().clamp(Self::LEAST, 1.));
    }

    /// How far it still is from its place.
    pub fn left(&self) -> [f32; 2] {
        self.from.map(|v| v * (1. - self.way.value()))
    }

    pub fn inks(&self, el: El) -> El {
        el.live_opacity(&self.ink)
    }

    pub fn on(&self, el: El) -> El {
        self.inks(el).live_offset(&self.offset)
    }
}

/// One value on its way to any place, on a critically damped spring. A new
/// place or speed is taken up from where it is and how fast it goes.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Trail {
    value: f32,
    speed: f32,
    to: f32,
    omega: f32,
    last: f64,
    /// No frame has moved it yet.
    fresh: bool,
}

impl Trail {
    /// At rest there.
    pub fn at(value: f32) -> Self {
        Self {
            value,
            to: value,
            ..Self::default()
        }
    }

    pub fn value(self) -> f32 {
        self.value
    }

    pub fn goal(self) -> f32 {
        self.to
    }

    pub fn moving(self) -> bool {
        self.value != self.to
    }

    pub fn jump(&mut self, to: f32) {
        *self = Self::at(to);
    }

    /// Be this much further from where it goes, and come from there.
    pub fn push(&mut self, by: f32, now: f64) {
        self.value += by;
        (self.last, self.fresh) = (now, true);
    }

    /// Set off, or turn round.
    pub fn go(&mut self, to: f32, omega: f32, now: f64) {
        if !self.moving() && to != self.to {
            self.last = now;
            self.fresh = true;
        }
        (self.to, self.omega) = (to, omega);
    }

    /// Anchor a pending start at this clock so the first frame after mount
    /// advances by one frame interval rather than jumping from `0.0`.
    pub fn anchor(&mut self, now: f64) {
        self.last = now;
        self.fresh = true;
    }

    /// Move on to this time.
    pub fn step(&mut self, now: f64) {
        let mut dt = (now - self.last).max(0.);
        self.last = now;
        if !self.moving() || dt == 0. {
            return;
        }
        if std::mem::take(&mut self.fresh) {
            // The frame that started it may have been a long one.
            dt = dt.min(FIRST);
        }
        let spring = Spring::from_omega_zeta(self.omega, 1.);
        (self.value, self.speed) = spring.sample(self.value, self.speed, self.to, dt as f32);
        if (self.value - self.to).abs() < 0.001 && self.speed.abs() < 0.001 * self.omega {
            (self.value, self.speed) = (self.to, 0.);
        }
    }
}

/// A fixed-duration cubic Hermite glide ending at rest that preserves velocity
/// across mid-flight retargets and reversals.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sweep {
    start: f64,
    duration: f64,
    from: f32,
    to: f32,
    speed: f32,
}

impl Sweep {
    pub fn new(from: f32, to: f32, speed: f32, now: f64, duration: f64) -> Self {
        let distance = to - from;
        // Cap same-direction carry so the cubic cannot overshoot `to`. On
        // reversal (`speed * distance < 0`), any incoming velocity turns back
        // monotonically without overshooting `to`.
        let speed = if speed * distance > 0. {
            let limit = 3. * distance.abs() / duration as f32;
            speed.abs().min(limit).copysign(distance)
        } else {
            speed
        };
        Self {
            start: now,
            duration,
            from,
            to,
            speed,
        }
    }

    /// Position and velocity (units/s) at `now`.
    pub fn sample(&self, now: f64) -> (f32, f32) {
        if now >= self.start + self.duration {
            return (self.to, 0.);
        }
        let t = ((now - self.start) / self.duration).clamp(0., 1.) as f32;
        let u = 1. - t;
        let h = self.to - self.from;
        let lead = self.speed * self.duration as f32;
        let pos = self.from + t * (lead * u * u + h * t * (3. - 2. * t));
        let vel = u * (lead * (1. - 3. * t) + 6. * h * t) / self.duration as f32;
        (pos, vel)
    }

    /// The furthest position reached before reversing, if the initial
    /// velocity points away from the destination.
    pub fn turning_point(&self) -> Option<f32> {
        let h = self.to - self.from;
        if self.speed * h >= 0. {
            return None;
        }
        // The non-terminal zero of the velocity in sample().
        let lead = self.speed * self.duration as f32;
        let t = lead / (3. * lead - 6. * h);
        Some(self.sample(self.start + f64::from(t) * self.duration).0)
    }

    pub fn done(&self, now: f64) -> bool {
        now >= self.start + self.duration
    }
}

/// What moves in the last view without another one: each value was handed to an
/// element with the formula it follows, and `at` runs them all for a new
/// position. A view is built from the same formulas, so it draws what the last
/// frame did.
pub(crate) struct Followers<A>(RefCell<Vec<Follower<A>>>);

type Follower<A> = Box<dyn Fn(&A)>;

impl<A> Default for Followers<A> {
    fn default() -> Self {
        Self(RefCell::default())
    }
}

impl<A> Followers<A> {
    pub fn live<T: LiveValue>(&self, now: &A, value: impl Fn(&A) -> T + 'static) -> Live<T> {
        let live = Live::new(value(now));
        let held = live.clone();
        self.0.borrow_mut().push(Box::new(move |at| {
            held.set(value(at));
        }));
        live
    }

    pub fn shape(&self, now: &A, draw: impl Fn(&A, Shape) -> Shape + 'static) -> LiveShape {
        let live = LiveShape::new(draw(now, Shape::new()));
        let held = live.clone();
        self.0.borrow_mut().push(Box::new(move |at| {
            held.update(|shape| draw(at, shape));
        }));
        live
    }

    pub fn at(&self, at: &A) {
        for follow in &*self.0.borrow() {
            follow(at);
        }
    }

    /// The elements that followed are replaced.
    pub fn clear(&self) {
        self.0.borrow_mut().clear();
    }
}

/// A fill that follows. One that is at its end before its first frame never changes again, and
/// Rune would not paint it without the value it starts with.
pub(crate) fn filled(el: El, fill: &Live<Color>) -> El {
    el.fill(fill.get()).live_fill(fill)
}

// Reverse from the displayed value when the pointer leaves partway through
// a fade. Keep the same short colour response with Reduce Motion on.
pub(crate) fn fade(curve: Curve) -> Anim {
    curve
        .merge()
        .velocity(Velocity::Zero)
        .preserve_reduced_easing()
}

/// Names and the small rows beside a collection. The same response on
/// the way in and out, even when the pointer turns round part way.
pub(crate) fn touch(el: El, reduced: bool) -> El {
    let way = if reduced {
        Anim::INSTANT
    } else {
        Spring::from_omega_zeta(speed::TOUCH, 1.).into()
    };
    el.hover_motion(way, way).press_motion(way, way)
}

pub(crate) fn row(el: El) -> El {
    let response = fade(ROW);
    el.hover_motion(response, response)
        .press_motion(response, response)
}

/// Paint-only press. Rune keeps layout and hit bounds fixed, retargets the
/// spring on interruption and leaves scale at rest under Reduce Motion.
///
/// It is a push that the control comes back from by itself, held or not. At
/// rest Rune puts icons, words and shapes on whole pixels, up to half of one
/// from where they belong. It only carries that along while a scale goes to 1
/// and lets go of it in one step on the way to anywhere else, so a press that
/// aims at a smaller size makes them jump off the middle.
pub fn press(el: El, scale: f32) -> El {
    // Exactly 1 is no press to Rune, and this is still 1 to it.
    const HOME: f32 = 1. - 5e-6;
    // The speed that makes `scale` the smallest it gets.
    let speed = (scale - 1.) * std::f32::consts::E * PUSH.0;
    el.press_scale(HOME)
        .press_motion(PUSH.1.velocity(Velocity::Uniform(speed)), RELEASE)
}

#[cfg(test)]
mod checks;

#[cfg(all(test, feature = "probe"))]
mod tests {
    use crate::ui::{Icon, Theme, icon_button};
    use rune::{Cx, El, Env, Runtime, col, tooling::HeadlessScopeGuard};

    #[test]
    fn a_closed_group_measures_without_building_the_page_again() {
        use std::cell::Cell;

        let _scope = HeadlessScopeGuard::enter();
        let size = (480., 640.);
        let mut rt = Runtime::new(
            Cell::new(0),
            |calls: &Cell<u32>, _| {
                calls.set(calls.get() + 1);
                col().child(super::opens(col().key("details"), false, false))
            },
            size,
            Env::new(true, 1.),
        );
        rt.frame(0.);
        assert_eq!(rt.state.get(), 1, "views for a closed group");
    }

    #[test]
    fn a_place_opened_while_another_comes_never_jumps() {
        use super::{Arrival, Tick, speed};

        let tick = |n: u32| Tick {
            now: f64::from(n) / 60.,
            frame: u64::from(n) + 1,
        };

        for frames in 1..40 {
            let mut place = Arrival::default();
            place.start([0., 12.], speed::MOVE);
            for n in 0..frames {
                place.step(tick(n));
            }
            if !place.moving() {
                return assert!(frames > 10);
            }
            let was = (place.left()[1], place.seen.value());
            place.start([0., -12.], speed::MOVE);
            place.step(tick(frames));
            let now = (place.left()[1], place.seen.value());
            assert!(
                (was.0 - now.0).abs() < 4. && now.1 >= was.1,
                "{was:?} to {now:?} after {frames}"
            );
        }
        panic!("it never rests");
    }

    #[test]
    fn background_theme_changes_fade_between_polls_and_then_rest() {
        use crate::State;
        use featherplay_store::ThemeMode;
        use rune::{App, AppSpec, el};
        use std::time::{Duration, Instant};

        let _scope = HeadlessScopeGuard::enter();
        let size = (64., 64.);
        let mut s = crate::probe::start("still-queue", true).unwrap();
        s.settings.theme = ThemeMode::System;
        let mut spec = AppSpec::without_init("theme", size, |s: &State, _| {
            el().size(64., 64.).fill(s.theme.bg)
        });
        spec.poll = Some(|s, _, tx| s.poll(tx));
        let mut rt = App::new(spec)
            .with_state(s)
            .headless_runtime(size, Env::new(true, 1.));
        let fill = |rt: &Runtime<State>| {
            rt.elements()
                .into_iter()
                .find_map(|e| e.effective_fill)
                .unwrap()
                .r
        };
        // The first poll asks for the album and artist photo. Those
        // replies and the sidebar's playlists each commit a new view.
        rt.frame(0.);
        let deadline = Instant::now() + Duration::from_secs(3);
        while !crate::home::settled(&rt.state) || !crate::controls::metadata_ready(&rt.state) {
            assert!(
                Instant::now() < deadline,
                "waiting for the sidebar and song details"
            );
            std::thread::park_timeout(Duration::from_millis(5));
            rt.frame(0.);
        }
        let dark = fill(&rt);
        rt.state.post().send(|s| s.system_dark = false);
        rt.frame(0.);
        assert!(!rt.state.theme.dark);
        let commits = rt.stats.commits;
        rt.frame(0.06);
        let during = fill(&rt);
        assert_eq!(rt.stats.commits, commits);
        // An unrelated worker completion must not land the paint track.
        rt.state.post().send(|_| {});
        rt.frame(0.03);
        let later = fill(&rt);
        let commits = rt.stats.commits;
        rt.frame(0.4);
        let light = fill(&rt);
        assert!(
            dark < during && during < later && later < light,
            "background snapped {dark} → {during} → {later} → {light}"
        );
        assert_eq!(rt.stats.commits, commits);
        assert!(!rt.frame(0.1));

        rt.state.wheel.reduced.set(true);
        rt.state.post().send(|s| s.system_dark = true);
        rt.frame(0.);
        assert_eq!(fill(&rt), dark);
    }

    #[test]
    fn held_hover_keeps_press_and_stays_in_the_main_window() {
        let _scope = HeadlessScopeGuard::enter();
        fn view(_: &bool, _: &mut Cx<bool>) -> El {
            let mut t = Theme::new(&Default::default(), true);
            t.hover_held = true;
            assert!(!t.for_overlay().hover_held);
            col().padding(8.).child(
                icon_button(&t, "next", "Next", Icon::Next, false)
                    .on_press(|clicked: &mut bool| *clicked = true),
            )
        }
        let mut rt = Runtime::new(false, view, (64., 64.), Env::new(true, 1.));
        rt.frame(0.);
        let (x, y) = rt.find("next").unwrap();
        rt.pointer_move(x, y);
        rt.frame(0.);
        rt.frame(0.12);
        assert!(rt.elements().iter().all(|e| e.effective_fill.is_none()));
        rt.click("next");
        rt.frame(0.);
        assert!(rt.state);
    }

    #[test]
    fn icon_colour_and_press_use_separate_tracks() {
        let _scope = HeadlessScopeGuard::enter();
        fn view(reduced: &bool, cx: &mut Cx<bool>) -> El {
            cx.reduced_motion(*reduced);
            let t = Theme::new(&Default::default(), true);
            col().padding(8.).child(
                icon_button(&t, "next", "Next", Icon::Next, false).on_press(|_: &mut bool| {}),
            )
        }
        for reduced in [false, true] {
            let mut rt = Runtime::new(reduced, view, (64., 64.), Env::new(true, 1.));
            rt.frame(0.);
            let (x, y) = rt.find("next").unwrap();
            let scale = |rt: &Runtime<bool>| rt.presented_pose("next").unwrap().scale();
            let alpha = |rt: &Runtime<bool>| {
                rt.elements()
                    .into_iter()
                    .find_map(|e| e.effective_fill)
                    .map_or(0., |c| c.a)
            };
            let commits = rt.stats.commits;
            rt.pointer_move(x, y);
            rt.frame(0.);
            rt.frame(0.05);
            assert!(
                (alpha(&rt) - 0.045).abs() < 0.005,
                "half-hover alpha {}",
                alpha(&rt)
            );
            rt.frame(0.06);
            assert_eq!(rt.stats.commits, commits);
            rt.pointer_down(x, y);
            rt.frame(0.);
            // Pressing changes focus. Measure the animation after that commit.
            let commits = rt.stats.commits;
            rt.frame(0.11);
            assert!(
                (alpha(&rt) - 0.2).abs() < 0.005,
                "pressed alpha {}",
                alpha(&rt)
            );
            let pushed = if reduced { 1. } else { 0.96 };
            assert!(
                (scale(&rt) - pushed).abs() < 0.003,
                "pressed scale {}",
                scale(&rt)
            );
            assert_eq!(rt.stats.commits, commits);
            rt.pointer_up(x, y);
            rt.frame(0.);
            let commits = rt.stats.commits;
            rt.frame(0.11);
            assert_eq!(rt.stats.commits, commits);
            assert!(
                (alpha(&rt) - 0.09).abs() < 0.005,
                "release alpha {}",
                alpha(&rt)
            );
            assert_eq!(scale(&rt) < 1., !reduced);
            rt.pointer_leave();
            for _ in 0..60 {
                rt.frame(1. / 60.);
            }
            assert!(!rt.frame(1. / 60.));
            assert_eq!(scale(&rt), 1.);
            assert_eq!(alpha(&rt), 0.);
        }
    }
}
