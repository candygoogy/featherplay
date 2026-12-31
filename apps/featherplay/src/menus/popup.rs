//! Anchored menus share motion, scrolling, focus and placement above the player.
use std::sync::Arc;

use featherplay_controller::catalog::Source;
use featherplay_core::model::Track;
use rune::{El, KeyEvent, PointerPress, Tx, col, el, row};

use super::{Upcoming, card::Card};
use crate::ui::parts::{menu, pop};
use crate::ui::{Icon, body, hit, meta, muted, scroll, title};
use crate::{State, chrome, frosted};

#[derive(Clone)]
pub(super) enum Anchor {
    Button {
        key: String,
        /// What gets the focus once the menu is closed.
        back: String,
    },
    Point(PointerPress),
}

/// A song or a card with its menu open, or on its way out.
#[derive(Clone, Default)]
pub(super) struct Shown {
    pub song: Option<(Track, Arc<Source>)>,
    pub card: Option<Arc<Card>>,
    pub comment: Option<(u64, String)>,
    pub question: Option<Box<super::Question>>,
    pub anchor: Option<Anchor>,
    pub upcoming: Option<Upcoming>,
}

impl Shown {
    pub(super) fn present(&self) -> bool {
        self.song.is_some()
            || self.card.is_some()
            || self.comment.is_some()
            || self.question.is_some()
    }
}

pub(super) fn divider(s: &State) -> El {
    col()
        .h(9.)
        .w_full()
        .px(8.)
        .center_y()
        .child(el().w_full().h(1.).fill(s.theme.border))
}

pub(super) fn heading(s: &State, cover: El, name: &str, subtitle: &str) -> El {
    row()
        .h(56.)
        .w_full()
        .px(8.)
        .gap(12.)
        .center_y()
        .child(cover)
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(1.)
                .child(
                    title(&s.theme, name, 14.)
                        .w_full()
                        .help_when_truncated(name),
                )
                .children((!subtitle.is_empty()).then(|| {
                    meta(&s.theme, subtitle)
                        .w_full()
                        .help_when_truncated(subtitle)
                })),
        )
}

pub(super) fn action(s: &State, key: &str, label: &str, icon: Icon) -> El {
    let mut t = s.theme;
    // The pointer is on its way to what is beside this menu, and only crosses the row.
    t.hover_held |= s.menus.aside.aimed_at();
    let t = &t;
    hit(t, key, label)
        .w_full()
        .px(10.)
        .gap(12.)
        .focus_ring(2., -2., s.look.ink)
        .child(icon.element(18., t.dim))
        .child(body(t, label).min_w(0.).grow(1.).help_when_truncated(label))
}

// A modal keeps Tab inside. Use the same step for arrows and Tab so a
// pointer opening with no selected row starts at the appropriate end.
fn step(s: &mut State, event: &KeyEvent, tx: &mut Tx, keys: &[String]) -> bool {
    // The modal keeps the window's normal shortcut dispatcher out.
    if crate::appearance::zoom_key(s, event, tx) {
        return true;
    }
    if super::aside::key(s, event, tx) {
        return true;
    }
    let at = keys
        .iter()
        .position(|key| Some(key.as_str()) == tx.focused());
    let Some(next) = super::menu_step(event, at, keys.len()) else {
        return false;
    };
    s.wheel.stop();
    tx.focus(&keys[next], true);
    tx.scroll_into_view_in("song-actions", &keys[next]);
    super::aside::passed(s, tx, &keys[next]);
    true
}

/// What a menu holds, and where that is in the window.
pub(crate) struct Panel {
    pub inside: El,
    pub label: String,
    /// What gets the focus once it is closed.
    pub back: Option<String>,
    pub rect: [f32; 4],
    pub from: Option<[f32; 4]>,
}

pub(super) fn panel(
    s: &State,
    width: f32,
    max_width: f32,
    label: &str,
    heading: El,
    items: Vec<Option<El>>,
    notes: Vec<String>,
) -> Panel {
    let anchor = &s.menus.shown().anchor;
    let keys: Vec<_> = items
        .iter()
        .flatten()
        .filter_map(El::key_ref)
        .map(str::to_owned)
        .collect();
    let count = keys.len();
    // At high zoom or with many artists, scroll instead of shrinking the
    // controls past a usable size. The cover and title stay in view.
    let available = (s.wheel.bar_top.get() - chrome::BELOW - 8.).max(112.);
    let fixed = 16. + 56. + 9. + (items.len() - count) as f32 * 9. + notes.len() as f32 * 37.;
    let row_height = ((available - fixed) / count as f32).floor().clamp(30., 36.);
    let height = (fixed + row_height * count as f32).min(available);
    let mut list =
        scroll("song-actions")
            .w_full()
            .on_scroll_offset_state(|s: &mut State, position, tx| {
                super::aside::scrolled(s, position.offset[1], tx)
            });
    for item in items {
        list = list.child(match item {
            Some(button) => menu::keep_row(button.h(row_height), "actions-panel"),
            None => divider(s),
        });
    }
    for note in notes {
        list = list.child(divider(s)).child(
            row()
                .w_full()
                .h(28.)
                .px(8.)
                .center_y()
                .child(muted(&s.theme, &note).w_full().help_when_truncated(&note)),
        );
    }
    // Flip above the trigger as soon as the menu would cross the player,
    // even when neither side has room for the whole list.
    let panel_width = width.min(max_width);
    let window = rune::memo::window_size().map_or(width, |(w, _)| w);
    let top = chrome::BELOW;
    let bottom = top + available;
    let rect = match anchor {
        Some(Anchor::Button { key, .. }) if super::popup_open(s) => rune::memo::window_layout(key),
        Some(Anchor::Point(at)) => Some([at.x, at.y, 0., 0.]),
        _ => None,
    };
    let rect = s.menus.pop.opener(rect);
    let [x, y, w, h] = rect.unwrap_or([
        (window - panel_width) / 2.,
        top + (available - height) / 2.,
        0.,
        0.,
    ]);
    let up = y + h + height > bottom;
    let left = if x + panel_width + 8. > window {
        x - panel_width
    } else {
        x
    };
    let left = left.clamp(8., (window - panel_width - 8.).max(8.));
    let at = if up { y - height } else { y + h };
    let at = at.clamp(top, (bottom - height).max(top)).floor();
    let left = pop::beside([left, at, panel_width, height], [x, y, w, h], window);
    // The bar's song opens its menu out of its cover.
    let from = match (anchor, rune::memo::window_size()) {
        (Some(Anchor::Point(at)), Some(window)) if at.y >= s.wheel.bar_top.get() => {
            let (x, y) = crate::controls::cover_middle(window);
            Some([x, y, 0., 0.])
        }
        _ => rect,
    };
    let left = left.floor();
    let inside = col()
        .focusable(true)
        .tab_index(-1)
        .no_focus_ring()
        .role("group")
        .label(label)
        .w(panel_width)
        .h(height)
        .padding(8.)
        .child(heading)
        .child(divider(s))
        .child(menu::guarded(list))
        .on_key_preview(move |s: &mut State, event, tx| step(s, event, tx, &keys));
    let back = if let Some(Anchor::Button { back, .. }) = anchor {
        // A coming song can be in another row by now.
        let row = s.menus.shown().upcoming;
        let row = row.and_then(|row| crate::queue::focus_key(s, row.id));
        Some(row.unwrap_or_else(|| back.clone()))
    } else {
        None
    };
    Panel {
        inside,
        label: label.to_owned(),
        back,
        rect: [left, at, panel_width, height],
        from: from.map(pop::seed),
    }
}

/// The menu of a song or a card in its layer. It grows out of what was pressed,
/// and once it is closed it goes back there.
pub(crate) fn view(s: &State, window: (f32, f32)) -> Option<El> {
    let open = super::popup_open(s);
    if !open && (super::visible(s) || !s.menus.pop.shown()) {
        return None;
    }
    let panel = {
        let (shown, width) = (s.menus.shown(), window.0 - 40.);
        if let Some((track, source)) = &shown.song {
            super::current(s, source).then(|| super::song(s, width, track))
        } else if let Some(question) = &shown.question {
            question.panel(s, &s.menus.pop)
        } else if let Some((generation, id)) = &shown.comment {
            let (author, text, items) = crate::queue::comments::options(s, *generation, id)?;
            let heading = heading(s, Icon::Person.element(24., s.theme.dim), &author, &text);
            Some(panel(s, width, 288., &author, heading, items, vec![]))
        } else {
            let card = shown.card.as_ref()?;
            super::card::panel(s, width, card)
        }
    }?;
    let Panel {
        inside, rect, from, ..
    } = panel;
    let ground = s.look.menu(el().key("actions-ground"));
    let ground = frosted::Surface::Menu.apply(s, ground);
    let inside = if open {
        inside
            .key("actions-panel")
            .hit()
            .on_pointer_move_local(super::aside::moved)
            .on_hover_change(super::aside::left)
    } else {
        inside.key("actions-gone")
    };
    s.menus.pop.fits(rect);
    let [x, y, ..] = rect;
    let pop = &s.menus.pop;
    let shown = s.menus.shown();
    let surface = if shown.comment.is_some() || shown.question.is_some() {
        pop.nearby(&s.presses, rect, ground, inside)
    } else {
        pop.view(&s.presses, open, window, (from, [x, y]), ground, inside)
    };
    let low = s.wheel.bar_top.get() - 8.;
    let aside = (s.menus.shown().song.is_some())
        .then(|| super::aside::view(s, window, rect, low))
        .flatten();
    // What is beside it lies under its shadow. Both are one dialog, which has no size of its
    // own, so that everything but the two is outside of it.
    let mut both = el()
        .key(if shown.comment.is_some() {
            "comment-options"
        } else if !open {
            "actions-left"
        } else if s.menus.open.question.is_some() {
            "comment-question"
        } else {
            "actions-both"
        })
        .absolute(0., 0.)
        .size(0., 0.)
        .children(aside)
        .child(surface.key("actions-surface"));
    if open {
        if shown.comment.is_some() && !s.wheel.reduced.get() {
            both = crate::ui::motion::replaced_menu(both);
        }
        both = both
            .role("dialog")
            .label(panel.label)
            // Keep the modal mounted until Rune has finished routing this wheel
            // turn, including any repost.
            .modal(true, |s: &mut State| s.post().send(dismiss))
            .modal_wheel_outside(true);
        if let Some(back) = panel.back {
            both = both.focus_return(back);
        }
    }
    let layer = el()
        .key("dialog-layer")
        .absolute(0., 0.)
        .size(window.0, window.1);
    Some(if open {
        layer.hit().on_press(dismiss).child(both)
    } else {
        layer.inert().a11y_hidden().child(both)
    })
}

fn dismiss(s: &mut State) {
    super::close(s);
}

/// True once a closed menu has gone, and its view can go too.
pub(crate) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    if super::comment_question(s).is_some_and(|q| !q.current(s)) {
        super::leave(s);
    }
    if let Some((generation, id)) = &s.menus.open.comment
        && !crate::queue::comments::has_row(s, *generation, id)
    {
        super::leave(s);
    }
    let (open, reduced) = (super::popup_open(s), s.wheel.reduced.get());
    let gone = s.menus.pop.poll(open, tx, reduced, s.art.unseen);
    if gone {
        s.menus.last = Shown::default();
    }
    super::aside::poll(s, tx) || gone
}
