//! What comes over the page for a moment, and goes again. A menu or a list
//! lies in its place from the start, and its ground grows under it out of what it
//! hangs on, and goes back into that (`Rows`). A dialog rises and fades away. One value
//! moves the blur, the colour, the edge, the shadow and what is on it, so none
//! of them can stay behind. In what has left a view glass finds nothing to
//! blur, so a picture of what was closed stays in the view until it has gone.
use rune::{Anim, El, Live, Transition};

use super::{Place, each};
use crate::State;
use crate::ui::motion::{self, Arrival, Glides, Swell, Tick, speed};
use crate::ui::parts::opening::{there, uncovered};
use crate::ui::parts::rows::{self, ALONE, Rows};

/// Where a picture goes that did not lie in the window itself.
const LAYER: &str = "home-popup";
/// There and back, of what comes out of its button. Smaller than Up next, it
/// has less far to go.
const OPENS: [f32; 2] = [speed::MARK, speed::TOUCH];

/// The edge of a surface that lies at what it hangs on, as wide as that is:
/// a point for the pointer.
fn out_of(el: &El, [x, y, w, h]: [f32; 4]) -> Option<[f32; 4]> {
    let above = el.cold.get()?.above.as_ref()?;
    let at = above.rect.or_else(|| rune::memo::window_layout(&above.key));
    let [ax, ay, aw, ah] = at?;
    let [left, right] = [ax, ax + aw].map(|at| at.clamp(x, x + w));
    let under = ay + ah * 0.5 < y + h * 0.5;
    Some([left, if under { y } else { y + h }, right - left, 0.])
}

/// One surface on its way in or out, or open.
pub(super) struct Soft {
    /// What came into the view, which may be a layer with the surface in it.
    key: String,
    surface: String,
    glides: Glides,
    /// How far it is there, and how far on its way to its place.
    there: Swell,
    way: Swell,
    open: bool,
    /// How often it set off.
    turns: u32,
    /// As it was built last, and where: at this place in the window, or in
    /// this layer.
    last: El,
    top: Option<usize>,
    layer: Option<String>,
    /// The surface in the window, at its full size.
    rect: Option<[f32; 4]>,
    /// What it comes out of.
    from: Option<[f32; 4]>,
    ink: Live<f32>,
    words: Option<Live<f32>>,
    offset: Live<[f32; 2]>,
    /// As much of it as has a ground, seen from the surface.
    ground: Live<[f32; 4]>,
    /// What lies on a growing one, and whether its edge still cuts that.
    inside: Live<f32>,
    cut: Live<f32>,
    rows: Rows,
}

impl Soft {
    fn new(key: &str, surface: &str, glides: Glides) -> Self {
        Self {
            key: key.to_owned(),
            surface: surface.to_owned(),
            glides,
            there: Swell::default(),
            way: Swell::default(),
            open: false,
            turns: 0,
            last: rune::el(),
            top: None,
            layer: None,
            rect: None,
            from: None,
            ink: Live::new(Arrival::LEAST),
            words: (glides == Glides::Info).then(|| Live::new(0.)),
            offset: Live::new([0.; 2]),
            ground: Live::new([0.; 4]),
            inside: Live::new(Arrival::LEAST),
            cut: Live::new(0.),
            rows: Rows::default(),
        }
    }

    fn moving(&self) -> bool {
        self.there.moving() || self.way.moving()
    }

    pub(super) fn leaves(&self) -> bool {
        // A hidden window keeps its last picture. Once the actual paint is
        // at its floor, the window need not wait for the spring to settle.
        !self.open && self.ink.get() > Arrival::LEAST
    }

    fn gone(&self) -> bool {
        !self.open && self.there.value() == 0.
    }

    /// Go on, or arrive at once in a window that nobody sees. A menu that a key
    /// opens is there at once too. True when it has come to rest, which takes a view.
    fn step(&mut self, tick: Tick, seen: bool, by_keys: bool) -> bool {
        if self.at_rest() {
            return false;
        }
        let new = self.open && self.there.value() == 0.;
        let opening = self.open && !self.there.open();
        let seen = seen && !(opening && by_keys && self.glides == Glides::Opens);
        let end = usize::from(!self.open);
        let [there, way] = if self.from.is_some() {
            [OPENS[end]; 2]
        } else if self.glides == Glides::Info {
            [[speed::REVEAL, speed::CLOSE][end]; 2]
        } else if self.glides == Glides::Dialog {
            [speed::TOUCH, [speed::MARK, speed::CLOSE][end]]
        } else {
            [speed::TOUCH, [speed::REVEAL, speed::CLOSE][end]]
        };
        let fade = !(self.glides == Glides::Dialog && new);
        self.there.step(self.open, there, tick, seen && fade);
        self.way.step(self.open, way, tick, seen);
        self.draw();
        self.gone() || self.at_rest()
    }

    fn at_rest(&self) -> bool {
        self.open && self.there.open() && !self.moving()
    }

    /// Round the last shade of a fade without landing the spring. A dialog
    /// stays mounted alongside its scrim, and a growing menu keeps its own ink.
    fn fade(&self, k: f32) {
        let ink = if self.open {
            // A new dialog starts solid. A reversal keeps its opacity.
            if (self.glides == Glides::Dialog && k == 0.) || k > 1. - 1. / 255. {
                1.
            } else {
                k.max(Arrival::LEAST)
            }
        } else if k <= Arrival::LEAST {
            // The outgoing picture is inert and needs no hit target.
            0.
        } else {
            k
        };
        // On the same spring in both directions, including a reversal,
        // keep the card solid for as long as its words are visible.
        if let Some(words) = &self.words {
            const SOLID: f32 = 0.25;
            words.set(((ink - SOLID) / (1. - SOLID)).max(0.));
            self.ink.set((ink / SOLID).min(1.));
        } else {
            self.ink.set(ink);
        }
    }

    fn draw(&self) {
        let k = self.there.value();
        let grows = if let (Some(from), Some(full)) = (self.from, self.rect) {
            let at = uncovered(from, full, k);
            self.ink.set(there(k));
            self.ground
                .set([at[0] - full[0], at[1] - full[1], at[2], at[3]]);
            !self.at_rest()
        } else {
            self.fade(k);
            let left = 1. - self.way.value();
            self.offset.set([0., self.glides.from() * left]);
            false
        };
        self.cut.set(f32::from(grows));
        let ink = self.ink.get();
        self.inside.set(if grows { ink.min(ALONE) } else { ink });
    }

    /// Draw it as far as it is there.
    fn dress(&self, unit: &mut El) {
        let slot = if motion::glides(unit).is_some() {
            unit
        } else if let Some(i) = surface(unit) {
            &mut unit.children[i]
        } else {
            return;
        };
        let mut el = std::mem::replace(slot, rune::el());
        *slot = match self.glides {
            Glides::Opens => self.grow(el),
            _ if self.at_rest() => el,
            Glides::Rises | Glides::Dialog | Glides::Info => {
                if let Some(words) = &self.words {
                    for child in &mut el.children {
                        *child = std::mem::replace(child, rune::el()).live_opacity(words);
                    }
                }
                el.live_opacity(&self.ink).live_offset(&self.offset)
            }
        };
    }

    /// Its look is on a ground of its own under it, which grows and shrinks. What it holds
    /// has a layer of its own too: the ground's edge cuts that, and not the shadow.
    fn grow(&self, mut el: El) -> El {
        self.rows.show(&mut el, self.open);
        let corner = el.vis.radius;
        let mut inside = rune::col()
            .key("menu-inside")
            .w_full()
            .min_h(0.)
            .shrink()
            .instant_changes()
            .transition(Transition::none())
            .live_opacity(&self.inside)
            .children(std::mem::take(&mut el.children));
        inside.style.set_gap_size(el.style.gap());
        let pad = el.style.padding();
        inside.style.set_pad_left(pad.left.value());
        inside.style.set_pad_right(pad.right.value());
        inside.style.set_pad_top(pad.top.value());
        inside.style.set_pad_bottom(pad.bottom.value());
        el.style.set_padding_all(0.);
        let end = if self.open { "" } else { "-leaves" };
        let mut ground = rune::el().key(format!("{}-ground{end}", self.surface)).pin(
            Some(0.),
            Some(0.),
            Some(0.),
            Some(0.),
        );
        ground.vis = std::mem::take(&mut el.vis);
        ground.vis_flags = el.vis_flags;
        // Its colour can be on its way too.
        let live = &mut el.cold_mut().live;
        let (colours, rest) = std::mem::take(live)
            .into_iter()
            .partition(|bound| bound.property.is_color());
        *live = rest;
        ground.cold_mut().live = colours;
        ground = ground
            .paint_order(-1)
            .instant_changes()
            .transition(Transition::none())
            .live_opacity(&self.ink);
        if let (Some(_), Some([x, y, w, h])) = (self.from, self.rect) {
            if !self.at_rest() {
                ground = ground.live_rect(&self.ground);
            }
            if !self.open {
                // What it hung on may have gone with it.
                el.cold_mut().above = None;
                el = el.absolute(x, y).size(w, h);
            }
        }
        el.frame_motion(Anim::INSTANT)
            .child(ground.inert().a11y_hidden())
            .child(inside.child(rows::cut(&self.ground, &self.cut, corner)))
    }

    /// What is left in the view once it is closed: nobody can press it, and
    /// nobody is told of it.
    fn picture(&self) -> Option<El> {
        let [x, y, w, h] = self.rect?;
        let mut el = self.last.clone();
        plain(&mut el);
        self.dress(&mut el);
        let alone = self.key == self.surface;
        let el = el.key(if alone {
            format!("{}-leaves", self.key)
        } else {
            format!("{}-{}-leaves", self.key, self.surface)
        });
        let el = el.inert().a11y_hidden();
        if alone {
            // What it hung on may have gone with it.
            let mut el = el;
            el.cold_mut().above = None;
            return Some(el.absolute(x, y).size(w, h));
        }
        Some(el)
    }
}

/// Makes a picture of it, without anything that would be called, and without a
/// way of its own to come. Nobody who looks for a button finds the one in it.
pub(crate) fn plain(el: &mut El) {
    el.handlers = Default::default();
    if let Some(key) = el.key_ref().map(|key| format!("{key}-leaves")) {
        el.set_key(key);
    }
    let held = std::mem::replace(el, rune::el());
    *el = held.instant_changes().transition(Transition::none());
    el.children.iter_mut().for_each(plain);
}

/// Which child of a layer is the surface that it holds.
fn surface(holder: &El) -> Option<usize> {
    let mut held = holder.children.iter();
    held.position(|el| motion::glides(el).is_some())
}

/// Take note of what this view opened, draw each as far as it is there, and
/// put back a picture of what it closed.
pub(super) fn keep(all: &mut Vec<Soft>, root: &mut El) {
    let tops: Vec<_> = root
        .children
        .iter()
        .map(|el| el.key_ref().unwrap_or_default().to_owned())
        .collect();
    let mut seen: Vec<String> = Vec::new();
    each(root, Place::default(), &mut |el, place| {
        let key = el.key_ref().unwrap_or_default().to_owned();
        let (name, glides) = match (motion::glides(el), surface(el)) {
            (Some(glides), _) => (key.clone(), glides),
            (None, Some(i)) => {
                let held = &el.children[i];
                let name = held.key_ref().unwrap_or_default().to_owned();
                (name, motion::glides(held).unwrap_or_default())
            }
            (None, None) => return,
        };
        // Its layer was here first.
        if seen.contains(&name) {
            return;
        }
        // Two dialogs share a layer. Each goes and comes by itself there.
        let at = all
            .iter()
            .position(|soft| soft.key == key && soft.surface == name);
        let at = at.unwrap_or_else(|| {
            all.push(Soft::new(&key, &name, glides));
            all.len() - 1
        });
        let soft = &mut all[at];
        if !std::mem::replace(&mut soft.open, true) {
            let turns = soft.turns + 1;
            let hangs = |el: &El| el.cold.get().and_then(|cold| cold.above.clone());
            if hangs(&soft.last) != hangs(el) {
                // Another one of this name, which does not go on where that was.
                *soft = Soft::new(&key, &name, glides);
                soft.open = true;
            }
            soft.turns = turns;
        }
        // Also while it is open: the window can get another size, and what is
        // on it can change.
        soft.rect = rune::memo::window_layout(&name).or(soft.rect);
        // A rectangle counts from what holds it, which is the window for a layer.
        if let Some(rect) = soft.rect
            && glides == Glides::Opens
            && place.layer.is_some()
        {
            soft.from = out_of(el, rect);
        }
        soft.top = tops.iter().position(|top| *top == key);
        soft.layer = place.layer.map(str::to_owned);
        soft.last = el.clone();
        soft.draw();
        soft.dress(el);
        seen.push(name);
    });
    for soft in all.iter_mut().filter(|s| !seen.contains(&s.surface)) {
        if std::mem::replace(&mut soft.open, false) {
            soft.turns += 1;
        }
        soft.draw();
    }
    all.retain(|soft| !soft.gone());
    for soft in all.iter().filter(|soft| !soft.open) {
        let Some(picture) = soft.picture() else {
            continue;
        };
        if let Some(top) = soft.top {
            let at = top.min(root.children.len());
            root.children.insert(at, picture);
        } else {
            let layer = soft.layer.clone().unwrap_or_else(|| LAYER.to_owned());
            let held = std::mem::replace(root, rune::el());
            *root = held.portal(layer, picture);
        }
    }
    if all.iter().any(|soft| !soft.at_rest()) {
        // A view can not ask for a frame, and the first of these is one that
        // nothing else may need.
        let turns = all.iter().map(|soft| soft.turns).sum::<u32>();
        let held = std::mem::replace(root, rune::el());
        *root = held.child(
            rune::el()
                .key(format!("glass-moves-{turns}"))
                .absolute(0., 0.)
                .size(0., 0.)
                .on_mount(|s: &mut State, tx| {
                    let tick: Tick = (&*tx).into();
                    let mut softs = s.front.softs.borrow_mut();
                    prime(&mut softs, tick, !s.art.unseen, tx.focus_visible());
                    tx.wake_after(std::time::Duration::ZERO);
                    tx.live_only();
                }),
        );
    }
}

/// Anchor newly turned surfaces on their mount frame so the very next frame advances.
fn prime(all: &mut [Soft], tick: Tick, seen: bool, by_keys: bool) {
    for soft in all {
        if soft.there.open() != soft.open || soft.way.open() != soft.open {
            soft.step(tick, seen, by_keys);
        }
    }
}

/// Go on with all of them: whether that takes a view, and another frame.
pub(super) fn step(all: &mut [Soft], tick: Tick, seen: bool, by_keys: bool) -> [bool; 2] {
    let mut on = [false; 2];
    for soft in all {
        on[0] |= soft.step(tick, seen, by_keys);
        on[1] |= soft.moving();
    }
    on
}
