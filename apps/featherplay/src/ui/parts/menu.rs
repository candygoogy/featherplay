//! Menus and the small panels beside a button. The rows are one group for the
//! keyboard: arrows, Home, End and the first letter go through them.

use std::{cell::Cell, rc::Rc};

use rune::{FocusGroupAxis, ScrollSource, a11y::Action};

use super::*;
use crate::ui::parts::choice::Turn;
use crate::ui::tokens::{height, radius};

pub(crate) const WIDTH: f32 = 240.;
pub(super) const INSET: f32 = 8.;
/// A panel with a head, such as the sleep timer.
pub(crate) const PANEL: f32 = 296.;

/// Rune lets page keys pass a short scroller. A card has to keep them
/// even when all of its text already fits.
pub(crate) fn page_key(list: &str, event: &rune::KeyEvent, tx: &mut rune::Tx) -> bool {
    if event.mods.cmd || event.mods.alt || event.mods.ctrl || event.mods.logo {
        return false;
    }
    match event.key {
        rune::Key::Home => tx.scroll_to_instant(list, 0., 0.),
        rune::Key::End => tx.scroll_to_bottom_instant(list),
        rune::Key::PageUp => tx.scroll_page(list, -1),
        rune::Key::PageDown => tx.scroll_page(list, 1),
        _ => return false,
    }
    true
}

/// The surface. The caller hangs it on its button, and `focus_return` there
/// gives the keyboard back to it.
pub(crate) fn menu(look: &Look, key: &str, label: &str, trigger: &str, wide: f32) -> El {
    on(
        float::surface(look, radius::SURFACE),
        key,
        label,
        trigger,
        wide,
    )
}

/// The same on a surface that has its own ground.
pub(crate) fn on(base: El, key: &str, label: &str, trigger: &str, wide: f32) -> El {
    base.key(key)
        .role("menu")
        .label(label)
        .w(wide)
        .padding(INSET)
        .focus_return(trigger)
        .focus_group()
        .focus_group_axis(FocusGroupAxis::Vertical)
        .focus_group_wrap(true)
}

// Reveal in the resize frame, before drawing. A layout report comes one frame later.
pub(crate) fn reveal_on_resize(scope: &'static str, high: f32) -> El {
    el().key(format!("{scope}-height-{high}"))
        .absolute(0., 0.)
        .size(0., 0.)
        .on_mount(move |_: &mut State, tx| reveal(scope, tx))
}

fn reveal(scope: &str, tx: &mut rune::Tx) {
    tx.live_only();
    if tx.focus_within(scope)
        && let Some(row) = tx.focused()
    {
        tx.scroll_center_unless_visible_in_instant(scope, row.to_owned());
    }
}

/// Keep the surface, modal and keyboard group on the anchor. Its contents
/// can scroll together when the anchor has less room than the rows need.
pub(crate) fn scrolling(mut panel: El) -> El {
    let rows = std::mem::take(&mut panel.children);
    let key = format!("{}-rows", panel.key_ref().unwrap());
    // The title bar takes presses above the page, including over a drawer.
    let panel = panel.anchored_in("page-body");
    let list = col()
        .key(&key)
        .children(rows)
        .w_full()
        .shrink()
        .min_h(0.)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .scroll_fade(rune::ScrollFade::strength(18.).linear().full_at(1.));
    panel.child(guarded(list).on_layout_tx(move |_: &mut State, _, tx| reveal(&key, tx)))
}

pub(crate) fn when_visible(
    tx: &mut rune::Tx,
    scope: String,
    name: String,
    opening: bool,
    press: impl FnOnce(rune::StateAccess<'_>, &mut rune::Tx) + 'static,
) {
    guard(tx, scope, name, None, opening, move |s, tx, _| press(s, tx));
}

/// A row acts once it has been drawn in view: focus can move and rebuild the
/// view before the scroll it requested has been drawn. Rune looks up what was
/// drawn by the place in the tree, which is another element's when the page
/// changed earlier in this turn, so the row has to be in view in the layout
/// too. If either the list or player bar has moved since layout, only that counts.
fn guard(
    tx: &mut rune::Tx,
    scope: String,
    name: String,
    slot: Option<String>,
    opening: bool,
    press: impl FnOnce(rune::StateAccess<'_>, &mut rune::Tx, Option<[f32; 4]>) + 'static,
) {
    type Rect = [f32; 4];
    let laid = Rc::new(Cell::new([None::<Rect>; 3]));
    let drawn = Rc::new(Cell::new([None::<Rect>; 2]));
    for (i, key) in [scope.as_str(), "player-bar", &name]
        .into_iter()
        .enumerate()
    {
        let (found, list) = (laid.clone(), scope.clone());
        tx.read_layout(key, move |s: &mut State, rect, tx| {
            let mut places = found.get();
            // A page's list and Up next run under the player. Popups open over it,
            // also those that belong to the page.
            let under = i != 1 || list == crate::scene::list(s) || crate::queue::is_list(&list);
            places[i] = rect.filter(|_| under);
            found.set(places);
            tx.live_only();
        });
        if i < 2 {
            let found = drawn.clone();
            tx.read_presented(key, move |_: &mut State, rect, tx| {
                let mut both = found.get();
                both[i] = rect.map(|(rect, _)| rect);
                found.set(both);
                tx.live_only();
            });
        }
    }
    tx.read_presented_erased(name.clone(), move |s, row, tx| {
        let ([at, bar, laid], [was, drawn_bar]) = (laid.get(), drawn.get());
        let drawn_bar = drawn_bar.filter(|_| bar.is_some());
        let changed = |a: Option<Rect>, b: Option<Rect>| match (a, b) {
            (Some(a), Some(b)) => a.iter().zip(b).any(|(a, b)| (a - b).abs() >= 1.),
            (Some(_), None) => true,
            _ => false,
        };
        // Whether the row is in view, and the middle of a list that the bar covers.
        let look = |mut list: Option<Rect>, bar: Option<Rect>, row: Option<Rect>| {
            let mut centre = None;
            if let Some([x, top, width, high]) = &mut list
                && let Some([left, edge, wide, tall]) = bar
                && left < *x + *width
                && *x < left + wide
                && edge < *top + *high
                && edge + tall > *top
            {
                *high = (edge - *top).max(0.);
                centre = Some(*high / 2.);
            }
            let visible = match (list, row) {
                (Some([_, top, _, high]), Some([_, y, _, h])) => {
                    // A row taller than the viewport can only fill it.
                    let shown = (y + h).min(top + high) - y.max(top);
                    shown > 0. && shown + 0.5 >= h.min(high)
                }
                (None, _) => opening,
                _ => false,
            };
            (visible, centre)
        };
        let (mut visible, centre) = look(at, bar, laid);
        let mut row = row.map(|(rect, _)| rect);
        if changed(at, was) || changed(bar, drawn_bar) {
            row = laid;
        } else {
            visible &= look(was, drawn_bar, row).0;
        }
        if visible {
            press(s, tx, row);
        } else {
            // A virtual row can be gone while its button still has the focus.
            // Only the slot belongs to the list's index of unmounted rows.
            let target = slot.as_ref().unwrap_or(&name);
            if let Some(centre) = centre {
                tx.scroll_key_center_at(target, centre);
            } else {
                tx.scroll_center_in_instant(&scope, target);
            }
            if slot.is_some() {
                tx.focus_when_shown_in(scope, name, true);
            }
            tx.live_only();
        }
    });
    tx.live_only();
}

/// A scrolling list in a popup or sheet. Let the opening selection answer
/// immediately, then reveal a row scrolled out of sight before taking it.
pub(crate) fn guarded(mut list: El) -> El {
    let key = list.key_ref().unwrap().to_owned();
    let opening = Rc::new(Cell::new(false));
    let mut commands = Vec::new();
    buttons(&mut list, &mut |item, press| {
        let Some(name) = item.key_ref().map(str::to_owned) else {
            return;
        };
        commands.push((name.clone(), press.clone()));
        item.handlers.on_press = Some(checked(&key, Some((name, opening.clone())), None, press));
        let row = std::mem::replace(item, el()).a11y_actions(&[Action::Focus, Action::Click]);
        let list = key.clone();
        let initial = opening.clone();
        *item = row.chain_on_focus_change(move |_: &mut State, focused, tx| {
            if !focused {
                initial.set(false);
            }
            // Under a pointer the row must stay where it was pressed.
            if focused && tx.focus_visible() {
                reveal(&list, tx);
            } else {
                tx.live_only();
            }
        });
    });
    if commands.is_empty() {
        return list;
    }
    // Rune sends no focus change when a screen reader asks again for the
    // focused row after a scroll. Handle that request and keep named clicks.
    let scope = key.clone();
    list.handlers.on_a11y_action = Some(Rc::new(move |s, name, action, tx| {
        let Some((_, press)) = commands.iter().find(|(key, _)| key == name) else {
            return false;
        };
        match action {
            Action::Focus => {
                tx.focus_in(&*scope, name, true);
                tx.scroll_center_unless_visible_in_instant(&*scope, name);
                tx.live_only();
            }
            Action::Click => press(s, tx),
            _ => return false,
        }
        true
    }));
    let mount = list.handlers.on_mount.take();
    list.handlers.on_mount = Some(Rc::new(move |s, tx| {
        opening.set(true);
        if let Some(mount) = &mount {
            mount(s, tx);
        } else {
            tx.live_only();
        }
    }));
    list
}

/// Virtual rows are built after the list. Rune gives each its final key
/// when it mounts it, so use the key that received the press.
pub(crate) fn virtual_row(mut row: El, scope: &str, slot: Option<String>) -> El {
    buttons(&mut row, &mut |item, press| {
        item.handlers.on_press = Some(checked(scope, None, slot.clone(), press));
    });
    row
}

/// Rune's secondary press needs a mounted target. Handle the same keys in
/// preview so that a virtual row can come back before opening its menu.
pub(crate) fn menu_key(event: &rune::KeyEvent) -> bool {
    matches!(event.mods, rune::Mods::NONE | rune::Mods::SHIFT)
        && (event.key == rune::Key::ContextMenu
            || event.mods.shift && event.key == rune::Key::Function(10))
}

/// A keyboard command on the focused row. The menu opens just below it.
pub(crate) fn focused(
    tx: &mut rune::Tx,
    scope: &str,
    slot: Option<String>,
    press: impl FnOnce(&mut State, &mut rune::Tx, rune::PointerPress) + 'static,
) {
    if let Some(name) = tx.focused().map(str::to_owned) {
        guard(
            tx,
            scope.to_owned(),
            name,
            slot,
            false,
            move |s, tx, rect| {
                if let (Some(s), Some([x, y, _, h])) = (s.cast::<State>(), rect) {
                    press(s, tx, rune::PointerPress { x, y: y + h });
                }
            },
        );
    }
}

/// Include nested buttons, such as the pictures in the lyrics menu.
fn buttons(item: &mut El, visit: &mut impl FnMut(&mut El, rune::el::PressFn)) {
    for child in &mut item.children {
        buttons(child, visit);
    }
    if let Some(press) = item.handlers.on_press.clone() {
        visit(item, press);
    }
}

fn checked(
    scope: &str,
    fixed: Option<(String, Rc<Cell<bool>>)>,
    slot: Option<String>,
    press: rune::el::PressFn,
) -> rune::el::PressFn {
    let scope = scope.to_owned();
    Rc::new(move |s, tx| {
        if !tx.by_keys() {
            return press(s, tx);
        }
        let press = press.clone();
        let (name, first) = match &fixed {
            Some((name, opening)) => (name.clone(), opening.get()),
            None => match tx.focused() {
                Some(name) => (name.to_owned(), false),
                None => return,
            },
        };
        guard(
            tx,
            scope.clone(),
            name,
            slot.clone(),
            first,
            move |s, tx, _| press(s.into_inner(), tx),
        );
    })
}

/// Whether somebody went elsewhere in the list that is open. Until then its chosen entry
/// stays in view, however many more come before it.
#[derive(Default)]
pub(crate) struct Held {
    /// Or a press went down, which must find what it was aimed at.
    scrolled: Cell<bool>,
    /// By a key, which takes the focus along.
    keyed: Cell<bool>,
}

impl Held {
    pub(crate) fn pressed(&self) {
        self.scrolled.set(true);
    }
}

/// If the focused control disappears, return to the menu. Otherwise Rune
/// gives Enter to the first remaining command. Include nested controls,
/// such as the volume slider in More.
fn return_to_menu(item: &mut El, menu: &str) {
    for child in &mut item.children {
        return_to_menu(child, menu);
    }
    if item.cold.focus.enabled && item.cold.focus.return_to.is_none() {
        *item = keep_row(std::mem::replace(item, el()), menu);
    }
}

/// Moving a menu to another anchor removes every row at its old path.
/// If the same key is still in this menu, keep the focus there. A command
/// that moved out to the toolbar must leave the focus on the menu.
pub(crate) fn keep_row(item: El, menu: &str) -> El {
    let item = item.focus_return(menu);
    let Some(key) = item.key_ref().map(str::to_owned) else {
        return item;
    };
    let menu = menu.to_owned();
    item.chain_on_focus_change(move |_: &mut State, focused, tx| {
        if !focused && tx.focused() == Some(&*menu) {
            tx.focus_in(&*menu, &*key, tx.focus_visible());
        }
        tx.live_only();
    })
}

/// It opens with its chosen entry in view, in the middle if it has to scroll for that, and
/// that one has the focus. So what Enter takes is what can be seen, by whichever way it opens.
pub(crate) fn at_chosen(mut list: El) -> El {
    if list.cold.focus.group
        && let Some(name) = list.key_ref().map(str::to_owned)
    {
        for item in &mut list.children {
            return_to_menu(item, &name);
        }
        // Prefer the menu over a selected descendant on return. Keep it
        // out of the Tab order and any enclosing arrow group.
        list = list
            .focusable(true)
            .tab_index(-1)
            .focus_group_item(false)
            .focus_selected(true);
    }
    let mut place = 0;
    let row = chosen(&mut list, &mut place).and_then(|row| row.key_ref().map(str::to_owned));
    let Some((name, row)) = list.key_ref().map(str::to_owned).zip(row) else {
        return list;
    };
    if let Some(all) = scroller(&mut list) {
        debug_assert!(all.handlers.on_scroll_offset_tx.is_none(), "{row} hears it");
        let held = std::mem::replace(all, el());
        *all = held.on_scroll_offset_state(|s: &mut State, at, tx| {
            tx.live_only();
            if matches!(at.source, ScrollSource::Direct | ScrollSource::Momentum) {
                s.held.scrolled.set(true);
            }
        });
    }
    // Mounted anew wherever that entry comes to lie, and in a window of another height.
    let high = rune::memo::window_size().map_or(0., |(_, high)| high);
    let here = el().key(format!("{row}-{place}-{high}"));
    let to = row.clone();
    let here = here
        .absolute(0., 0.)
        .size(0., 0.)
        .on_mount(move |s: &mut State, tx| {
            tx.live_only();
            // Moving the menu to a new anchor can mount it again on a resize.
            if s.held.keyed.get() || tx.focused() == Some(&*name) {
                return;
            }
            if !s.held.scrolled.get() {
                tx.scroll_center_unless_visible_in_instant(&*name, &*to);
            }
            tx.focus(&*to, tx.focus_visible());
        });
    list.focus_group_active(row)
        .on_mount(|s: &mut State, tx| {
            s.held = Held::default();
            tx.live_only();
        })
        .chain_on_key_preview(|s: &mut State, _, tx| {
            s.held.keyed.set(true);
            tx.live_only();
            false
        })
        .child(here)
}

pub(super) fn scroller(el: &mut El) -> Option<&mut El> {
    if el.cold.get().is_some_and(|cold| cold.scroll.is_some()) {
        return Some(el);
    }
    el.children.iter_mut().find_map(scroller)
}

/// How many come before it is added to `place`.
fn chosen<'a>(el: &'a mut El, place: &mut usize) -> Option<&'a mut El> {
    *place += 1;
    // Not a switch that is on, nor one of a few answers side by side.
    let one = el.key_ref().is_some()
        && el.cold.get().is_some_and(|cold| match el.role_name() {
            "menuitem" | "option" => {
                let more = cold.a11y.more.as_ref();
                more.is_some_and(|more| more.proxy.selected == Some(true))
            }
            "menuitemradio" => cold.a11y.checked == Some(rune::el::Checked::True),
            _ => false,
        });
    if one {
        return Some(el);
    }
    el.children.iter_mut().find_map(|el| chosen(el, place))
}

/// The name of a panel, with a way back to the menu it came from.
pub(crate) fn head(look: &Look, title: &str, back: Option<El>) -> El {
    let mut base = row().w_full().h(36.).pl(10.).pr(6.).gap(6.).center_y();
    if let Some(back) = back {
        base = base.pl(4.).child(back);
    }
    let name = say(title, Type::PanelHead, look.ink).shrink();
    base.child(name.role("heading").label(title))
}

/// The name of a group of rows.
pub(crate) fn sub(look: &Look, title: &str) -> El {
    row()
        .w_full()
        .pt(10.)
        .pb(4.)
        .px(10.)
        .child(say(title, Type::Label, look.ink2))
}

pub(crate) fn line(look: &Look) -> El {
    row()
        .w_full()
        .py(6.)
        .px(10.)
        .role("separator")
        .child(el().w_full().h(1.).fill(look.hair))
}

/// What a menu is about, over its rows: a picture, a name and a line under that.
pub(crate) fn about(s: &State, picture: El, name: &str, by: &str) -> El {
    let t = &s.theme;
    let mut words = col()
        .min_w(0.)
        .grow(1.)
        .child(crate::ui::title(t, name, 14.).help_when_truncated(name));
    if !by.is_empty() {
        let by = featherplay_core::text::plain(by);
        words =
            words.child(crate::ui::line(&by, 12., 400., t.dim).help_when_truncated(by.as_ref()));
    }
    row()
        .w_full()
        .h(56.)
        .shrink_by(0.)
        .gap(12.)
        .px(8.)
        .center_y()
        .child(picture)
        .child(words)
}

/// The head of a menu and its groups, a line before each one that has rows.
pub(crate) fn grouped(
    look: &Look,
    panel: El,
    head: El,
    groups: impl IntoIterator<Item = Vec<El>>,
) -> El {
    let groups = groups.into_iter().filter(|rows| !rows.is_empty());
    groups.fold(panel.child(head), |panel, rows| {
        panel.child(line(look)).children(rows)
    })
}

/// What a row is, besides its name.
#[derive(Clone, Copy, Default)]
pub(crate) struct Row<'a> {
    pub glyph: Option<Glyph>,
    /// Alternate wording for a narrow row. Keep the full accessible name.
    pub short: Option<&'a str>,
    /// Whose row it is, before the name.
    pub face: Option<&'a dyn Fn() -> El>,
    /// The state it is in, or its keys, at the right.
    pub end: &'a str,
    /// Under the name.
    pub small: &'a str,
    /// One of a set, and whether it is the one that is chosen, which looks as
    /// in a dropdown.
    pub chosen: Option<bool>,
    /// Something that is on or off, which a switch at its right shows. The row is pressed.
    pub turn: Option<Turn>,
}

pub(crate) fn item(look: &Look, say: Say<'_>, of: Row<'_>) -> El {
    let live = say.live();
    let small = match say.can {
        Can::No(why) => why,
        _ => of.small,
    };
    let on = live && of.chosen == Some(true);
    let [ink, quiet] = match (live, on) {
        (true, true) if look.edge.is_some() => [look.on_solid; 2],
        (true, true) => [look.on_solid, look.on_solid.alpha(0.74)],
        (true, false) => [look.ink, look.ink2],
        _ => [look.ink3, look.ink2],
    };
    let mut base = target(look, say, true)
        .w_full()
        .min_h(if small.is_empty() { height::MENU } else { 46. })
        .pl(10.)
        .pr(12.)
        .gap(12.)
        .radius(radius::FIELD)
        .role(match (of.chosen, of.turn) {
            (Some(_), _) => "menuitemradio",
            (_, Some(_)) => "menuitemcheckbox",
            _ => "menuitem",
        });
    if let Some(on) = of.chosen.or(of.turn.map(|turn| turn.on)) {
        base = base.checked(on);
    }
    if live && of.turn.is_some() {
        base = Turn::feels(base, say.key);
    }
    if live {
        let response = motion::fade(motion::HOVER);
        base = if on {
            base.fill(dropdown::badge(look))
                .hover(ink.alpha(0.10))
                .press(ink.alpha(0.16))
                .focus_ring(2., -2., ink)
        } else {
            base.hover(look.hover).press(look.hover)
        }
        .hover_motion(response, response);
    }
    if let Some(glyph) = of.glyph {
        let ink = if live { quiet } else { look.ink2.alpha(0.42) };
        base = base.child(el().size(20., 20.).child(glyph.el(20., ink)));
    }
    base = base.children(of.face.map(|face| face()));
    let style = if on { Type::RowTitle } else { Type::Text };
    // The narrow menu has 8 points on each side, then the row
    // insets, the gap before the keys and an optional icon.
    let front = if of.glyph.is_some() || on { 32. } else { 0. };
    let room = WIDTH - 16. - 22. - 12. - front;
    let label = of
        .short
        .filter(|_| {
            let end = slots::wide(of.end, Type::SecondLine.style(), 0.).min(118.);
            slots::wide(say.name, style.style(), 0.) > room - end
        })
        .unwrap_or(say.name);
    let mut name = col()
        .grow(1.)
        .min_w(0.)
        .child(super::say(label, style, ink).help_when_truncated(say.name));
    if of.face.is_some() && of.chosen.is_some() && live && !small.is_empty() {
        base = base.description(small);
        name = name.child(super::say(small, Type::Time, quiet).help_when_truncated(small));
    } else if !small.is_empty() {
        // A reason is read to the end, however many lines that takes.
        name = name.py(5.).child(super::words(small, Type::Time, quiet));
    }
    base = base.child(name);
    if on {
        base = base.child(Glyph::Check.el(18., ink));
    }
    let end = match of.turn {
        Some(turn) => Some(choice::drawn(look, turn, live)),
        None if !of.end.is_empty() => {
            Some(super::say(of.end, Type::SecondLine, look.ink2).max_w(118.))
        }
        None if !say.hint.is_empty() => {
            base = base.a11y_value(say.hint);
            let text = slots::wide(say.name, style.style(), 0.);
            let room = (room - text).min(118.);
            keys::end(look, say.hint, room).map(|el| el.a11y_hidden())
        }
        None => None,
    };
    base.children(end)
}

/// The most a list of values shows at once.
pub(crate) const LIST: f32 = 336.;
