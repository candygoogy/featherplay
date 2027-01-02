//! What a menu holds on its way in and out. It lies where it will be from the first frame,
//! so a movement finds each row in its place, and the ground that grows under it cuts it off
//! along its edge.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use rune::{Color, El, Live, el};

/// Just below 1 so the mask has a layer of its own and leaves the page alone.
pub(crate) const ALONE: f32 = 0.999;

pub(crate) fn cut(ground: &Live<[f32; 4]>, active: &Live<f32>, corner: f32) -> El {
    el().key("menu-cut")
        .pin(Some(0.), Some(0.), Some(0.), Some(0.))
        .blend_mode(rune::BlendMode::DstIn)
        .live_opacity(active)
        .inert()
        .a11y_hidden()
        .child(
            el().key("menu-seen")
                .absolute(0., 0.)
                .size(1., 1.)
                .radius(corner)
                .fill(Color::BLACK)
                .live_rect(ground),
        )
}

#[derive(Default)]
struct All {
    /// How far what is in each list lies from its top.
    lists: RefCell<Vec<Live<[f32; 2]>>>,
    /// It was on its way out.
    left: Cell<bool>,
}

/// The lists of one menu, in the order they are written. Its closing picture starts where
/// each was scrolled to.
#[derive(Clone, Default)]
pub(crate) struct Rows(Rc<All>);

impl Rows {
    pub(crate) fn show(&self, on: &mut El, open: bool) {
        let back = self.0.left.replace(!open) && open;
        self.walk(on, (open, back), &mut 0);
    }

    fn walk(&self, on: &mut El, how: (bool, bool), n: &mut usize) {
        if on.cold.get().is_some_and(|cold| cold.scroll.is_some()) {
            self.list(on, *n, how);
            *n += 1;
        }
        for child in &mut on.children {
            self.walk(child, how, n);
        }
    }

    fn list(&self, list: &mut El, i: usize, (open, back): (bool, bool)) {
        let mut all = self.0.lists.borrow_mut();
        if all.len() == i {
            all.push(Live::new([0.; 2]));
        }
        let at = all[i].clone();
        if !open {
            // The picture starts at its top.
            for child in &mut list.children {
                let held = std::mem::replace(child, el());
                *child = held.live_offset(&at);
            }
            return;
        }
        if back {
            // It starts where the focus does, not where somebody had scrolled it.
            at.set([0.; 2]);
        }
        let held = std::mem::replace(list, el());
        *list = held.chain_scroll_offset(move |pos| {
            at.set([0., -pos.offset[1]]);
        });
    }
}

/// How much of a row lies on the ground, from side to side or from its top to its foot.
pub(super) fn covered(on: [f32; 4], at: [f32; 4], i: usize) -> f32 {
    let end = (on[i] + on[i + 2]).min(at[i] + at[i + 2]);
    (end - on[i].max(at[i])).max(0.)
}

#[cfg(all(test, feature = "probe"))]
mod tests;
