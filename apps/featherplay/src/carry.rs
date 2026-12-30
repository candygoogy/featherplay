//! What a hand holds. It is taken once, as the press goes down, for a card, a
//! song, a pin and a button alike. Each place that takes a drag asks for the
//! part it can use.
use std::sync::{Arc, OnceLock};

use featherplay_controller::catalog::Source;
use featherplay_core::model::{PlaylistId, Track};
use featherplay_ytm::HomeItem;
use rune::{
    AppDragId, DragPayload, El, PayloadHover, PointerEvent, PointerKind, PointerPress, Tx, el,
};

use crate::State;
use crate::browse::card_id;

#[derive(Clone)]
pub(crate) struct Carry {
    pub items: Vec<HomeItem>,
    pub source: Arc<Source>,
    pub from: Lifted,
    /// Where they stand in an own playlist, which can move them.
    pub row: Option<Row>,
    /// Where this drag left Up next if the drop is still to come.
    pub(crate) left: OnceLock<crate::queue::Over>,
    /// What it was taken from: a row with what stands in it, a card, a button.
    of: String,
    _payload: Option<Arc<()>>,
}

impl Carry {
    pub(crate) fn new(items: Vec<HomeItem>, source: Arc<Source>, from: Lifted) -> Self {
        Self {
            items,
            source,
            from,
            row: None,
            left: OnceLock::new(),
            of: String::new(),
            _payload: None,
        }
    }

    pub(crate) fn is_of(&self, id: &str) -> bool {
        self.of == id
    }

    fn same(&self, now: &Self) -> bool {
        self.of == now.of
            && self.from == now.from
            && self.row == now.row
            && Arc::ptr_eq(&self.source, &now.source)
            && self
                .items
                .iter()
                .map(card_id)
                .eq(now.items.iter().map(card_id))
    }
}

/// What it was lifted from.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Lifted {
    /// The shelf, which it may leave before it is let go.
    Shelf,
    Folder(featherplay_store::folders::FolderId),
    /// The songs of this playlist, which has them already.
    Playlist(PlaylistId),
    Elsewhere,
}

/// Rows in one state of the list that is shown.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub version: (u64, u64),
    /// The one under the hand.
    pub from: usize,
    /// All that go with it, in their order.
    pub places: Vec<usize>,
}

/// The songs among these, not what is behind a card.
pub(crate) fn songs(items: &[HomeItem]) -> Vec<Track> {
    let songs = items.iter().filter_map(|item| match item {
        HomeItem::Track(track) => Some(track.clone()),
        _ => None,
    });
    songs.collect()
}

/// So far a finger can stray while it rests.
const REST: f32 = 8.;

/// The press that is under way, or the last one, and the drag that comes of it.
#[derive(Default)]
pub(crate) struct Press {
    down: bool,
    held: Option<Carry>,
    drag: Option<AppDragId>,
    touch: bool,
    from: (f32, f32),
    moved: bool,
    /// Only a drag payload holds a copy. The queued drop keeps it after
    /// the pointer comes up and Rune stops reporting an active drag.
    pub(crate) payload: Arc<()>,
    after_input: bool,
}

impl Press {
    /// The queued drop owns its payload even after the pointer went up.
    pub(crate) fn drop_waiting(&self, tx: &Tx) -> bool {
        !self.after_input && tx.input_waiting() && Arc::strong_count(&self.payload) > 1
    }

    /// Rune tests drops against the last paint using the current tree's
    /// indices. A cover landing can move a row to another index. Apply the
    /// news now, but rebuild after input in the same frame.
    pub(crate) fn redraw(&mut self, changed: bool, tx: &mut Tx) -> bool {
        if std::mem::take(&mut self.after_input) {
            return true;
        }
        if changed && self.drop_waiting(tx) {
            self.after_input = true;
            tx.request_poll();
            return false;
        }
        changed
    }

    /// A release can still dispatch a click or drop in the same frame.
    /// Once the input handlers are through the preview needs no more songs.
    pub(crate) fn release(&mut self, tx: &Tx) {
        if self.held.is_some() && !self.down && !tx.is_app_dragging() {
            self.held = None;
        }
    }

    #[cfg(all(test, feature = "probe"))]
    pub(crate) fn holding(&self) -> bool {
        self.held.is_some()
    }

    /// What a drag lifts now: what was there when the press went down, or
    /// nothing. Before the first frame after that nothing has changed.
    fn lift(&self, mut now: Carry) -> Option<Carry> {
        now._payload = Some(self.payload.clone());
        (!self.down || self.holds(&now)).then_some(now)
    }

    fn holds(&self, now: &Carry) -> bool {
        self.held.as_ref().is_some_and(|held| held.same(now))
    }

    /// The drag is over what it was lifted from.
    fn home(&mut self, at: &PayloadHover) {
        let Some(point) = at.point() else {
            self.moved = true;
            return;
        };
        if self.drag != Some(at.drag_id()) {
            // Once a finger is up it counts as a mouse.
            self.touch = point.pointer_kind() == PointerKind::Touch;
            self.from = (point.window_x, point.window_y);
            (self.drag, self.moved) = (Some(at.drag_id()), false);
        }
        self.moved |= self.far(&point);
    }

    /// Whether what was let go at home was only held there by a finger. That
    /// asks for its menu.
    fn rested(&self, at: &PointerEvent) -> bool {
        self.touch && !self.moved && !self.far(at)
    }

    fn far(&self, at: &PointerEvent) -> bool {
        (at.window_x - self.from.0).hypot(at.window_y - self.from.1) > REST
    }
}

/// Nothing is to be drawn anew for this. The one that a drag leaves and the
/// one it comes to are told in one go, and neither can speak for the other.
pub(crate) fn unchanged(at: &PayloadHover, tx: &mut Tx) {
    if at.over() && !at.entered() {
        tx.live_only();
    }
}

/// Takes `what` as a press goes down on this. `id` names the element with what
/// stands in it now, and `also` is what else is to know of the press.
pub(crate) fn pressed(
    el: El,
    id: &str,
    what: impl Fn(&State) -> Option<Carry> + 'static,
    also: impl Fn(&mut State, bool, &mut Tx) + 'static,
) -> El {
    let id = id.to_owned();
    el.on_pressing_change(move |s: &mut State, on, tx| {
        tx.live_only();
        s.press.down = on;
        if on {
            let of = id.clone();
            s.press.held = what(s).map(|held| Carry { of, ..held });
        }
        also(s, on, tx);
    })
}

/// Whether a click on a button is still for what was there as it went down.
/// The keyboard acts at once.
pub(crate) fn meant(s: &State, id: &str, now: &Carry, tx: &Tx) -> bool {
    let of = id.to_owned();
    tx.press_clicks() == 0 || s.press.holds(&Carry { of, ..now.clone() })
}

/// The same for one that a drag lifts `what` from.
pub(crate) fn lifts(
    el: El,
    id: &str,
    what: impl Fn(&State) -> Option<Carry> + Clone + 'static,
    also: impl Fn(&mut State, bool, &mut Tx) + 'static,
) -> El {
    let el = pressed(el, id, what.clone(), also).drag_threshold(4.);
    let id = id.to_owned();
    el.on_drag_payload(move |s: &State| {
        let of = id.clone();
        let now = what(s).map(|now| Carry { of, ..now })?;
        s.press.lift(now).map(DragPayload::new)
    })
}

/// A single cover or song row outside Library. Look it up again at the drag threshold
/// so a replaced page or account cannot supply different songs.
pub(crate) fn cover(
    tile: El,
    item: &HomeItem,
    current: impl Fn(&State) -> Option<(Arc<Source>, &HomeItem)> + Clone + 'static,
    menu: impl Fn(&mut State) + Clone + 'static,
) -> El {
    if matches!(item, HomeItem::Artist(_)) {
        return tile;
    }
    let id = format!("{} {}", tile.key_ref().unwrap_or_default(), card_id(item));
    let what = move |s: &State| {
        let (source, item) = current(s)?;
        Some(Carry::new(vec![item.clone()], source, Lifted::Elsewhere))
    };
    let tile = lifts(tile, &id, what, |_, _, _| ());
    rests(shows(tile), &id, crate::menus::opener::secondary(menu))
}

/// What is held follows the pointer, in the place of the element itself.
pub(crate) fn shows(base: El) -> El {
    base.drag_preview(|s: &State| {
        let held = s.press.held.as_ref();
        held.map_or_else(el, |held| crate::browse::carried(s, held))
    })
}

/// Lets a drag be let go on an element. A finger that has only rested on what
/// it lifted there opens its menu, as it does where nothing can be dragged.
pub(crate) fn takes(
    el: El,
    id: &str,
    accepts: impl Fn(&State, &Carry) -> bool + 'static,
    over: impl Fn(&mut State, &Carry, &PayloadHover, &mut Tx) + 'static,
    drop: impl Fn(&mut State, &Carry, &PointerEvent) + 'static,
    menu: impl Fn(&mut State, PointerPress, &mut Tx) + 'static,
) -> El {
    let [id, home, back] = std::array::from_fn(|_| id.to_owned());
    el.accepts_payload(move |s: &State, held: &DragPayload| {
        let held = held.downcast_ref::<Carry>();
        held.is_some_and(|held| held.is_of(&id) || accepts(s, held))
    })
    .on_payload_hover(move |s: &mut State, at: &PayloadHover, tx: &mut Tx| {
        if let Some(held) = at.payload().downcast_ref::<Carry>() {
            if held.is_of(&home) {
                s.press.home(at);
            }
            over(s, held, at, tx);
        }
    })
    .on_payload_drop_as(
        move |s: &mut State, held: &Carry, at: PointerEvent, tx: &mut Tx| {
            drop(s, held, &at);
            if held.is_of(&back) && s.press.rested(&at) {
                menu(s, at.window(), tx);
            }
        },
    )
}

/// The same for one that takes nothing but its own finger.
pub(crate) fn rests(
    el: El,
    id: &str,
    menu: impl Fn(&mut State, PointerPress, &mut Tx) + 'static,
) -> El {
    let over = |_: &mut State, _: &Carry, at: &PayloadHover, tx: &mut Tx| unchanged(at, tx);
    takes(el, id, |_, _| false, over, |_, _, _| (), menu)
}
