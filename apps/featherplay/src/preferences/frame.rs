//! What stands round the open section and stays where it is as another one
//! opens. The search stays on the frame and the name starts the page.
//! Where the section list has no room, the name opens it.

use std::{cell::Cell, rc::Rc};

use featherplay_core::tr;
use rune::{
    Align, El, FocusGroupAxis, HasPopup, Key, KeyEvent, ScrollSpec, Side, Tx, col, el, row,
};

use super::State;
use super::page::{arrows, enter_form, found_enough, jump, searched, tab_key};
use super::table::{COUNT, SECTIONS, Section, section};
use crate::Page;
use crate::ui::motion;
use crate::ui::parts::button::{On, Spot, round};
use crate::ui::parts::menu::{self, Row as Item};
use crate::ui::parts::navigation as nav;
use crate::ui::parts::{self, Glyph, Inks, Say, felt, target};
use crate::ui::tint::{self, Tint};
use crate::ui::tokens::Type;
use crate::{chrome, search};

const SEARCH: &str = "preferences-search";
const CLEAR: &str = "preferences-clear";
pub(super) const PICKER: &str = "preferences-picker";
/// The list the picker opens.
const PICK: &str = "preferences-picks";

/// The least a page has to have for the list to stand beside it.
pub(crate) const LISTED: f32 = 800.;
pub(super) const TITLE_HEIGHT: f32 = crate::ui::tokens::height::PAGE_TITLE;

/// What the window leaves for Settings, as the shell laid it out last.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct Room {
    /// The width of the list, and none where the page's name opens it.
    list: f32,
    free: f32,
    height: f32,
}

impl Room {
    pub(crate) fn new(list: f32, free: f32, height: f32) -> Self {
        Self { list, free, height }
    }
}

/// Whether the sections stand beside the page.
pub(crate) fn beside(s: &State) -> bool {
    s.library() == Page::Settings && s.preferences.room.get().list > 0.
}

/// The colours here, worked out once for a theme and a cover.
pub(super) fn tint(s: &State) -> Tint {
    let (look, theme) = (&s.look, &s.theme);
    let own = s.settings.accent != featherplay_store::Accent::Cover
        || theme.themed && s.settings.theme_accent;
    let sleeve = crate::art::sleeve(s).filter(|_| !own && look.edge.is_none());
    let side = theme.sidebar();
    let of = (
        [side, look.ground, look.ink, look.ink2, look.tone],
        theme.playback,
        sleeve,
    );
    let mut last = s.preferences.tint.borrow_mut();
    if let Some((was, tint)) = &*last
        && *was == of
    {
        return *tint;
    }
    let accent = if own {
        theme.playback
    } else {
        let cells = crate::art::playing_cells(s);
        tint::of_cover(cells.as_ref(), theme.dark)
    };
    let tint = Tint::new(look, side, accent);
    *last = Some((of, tint));
    tint
}

/// The frame's search and the spans of the window where a press goes to a
/// control. Where the list is absent, leave room for Back beside the field.
pub(crate) fn head(
    s: &State,
    (left, width): (f32, f32),
    from: f32,
    end: f32,
) -> (El, Vec<(f32, f32)>) {
    let mut base = el()
        .key("preferences-head")
        .absolute(0., 0.)
        .size(width, chrome::HEIGHT);
    // At 200% zoom the whole window can be 240 points across. Give up
    // the inset before letting Back reach the window's own buttons.
    let listed = beside(s);
    let before = if listed { 0. } else { 44. };
    let available = end - left - before;
    let from = from.min((available - 68.).max(4.));
    let mut spans = Vec::with_capacity(2);
    if !listed {
        let label = s.tr("Back to music");
        let back = round(
            &s.look,
            Inks::plain(&s.look),
            Spot::Tool,
            Say::new("back", &label).hint("Alt ←"),
            Glyph::Back,
            On::Never,
        )
        .absolute(from, search::TOP)
        .on_press(State::back);
        base = base.child(back);
        spans.push((left + from, 36.));
    }
    let field = (available - from).clamp(48., search::MAX_WIDTH);
    let x = from + before;
    base = base.child(search(s, field).absolute(x, search::TOP));
    spans.push((left + x, field));
    (base, spans)
}

fn heading(s: &State) -> String {
    if s.preferences.counts.get().is_some() {
        s.tr("Search results")
    } else {
        s.tr(section(s.preferences.tab).name)
    }
}

/// In the sheet the section's name is its page title. Without the list it
/// also opens the menu of sections.
pub(super) fn section_name(s: &State, width: f32) -> El {
    let name = heading(s);
    let title = parts::say(&name, Type::PageTitle, s.look.ink)
        .key("preferences-title")
        .role("heading")
        .label(&name)
        .shrink()
        .min_w(0.);
    if beside(s) {
        return row().w(width).h(TITLE_HEIGHT).center_y().child(title);
    }
    let open = s.preferences.dropdown == Some(PICK);
    let label = tr!("{}, choose a section", name);
    let mut button = target(&s.look, Say::new(PICKER, &label), false)
        .has_popup(HasPopup::Menu)
        .expanded(open)
        .h(40.)
        .max_w(width)
        .px(8.)
        .gap(8.)
        .radius(10.)
        .hover_fill(s.look.hover)
        .child(title)
        .child(motion::Arrow::new(20.).el(s.look.ink2, open, s.wheel.reduced.get()))
        .on_key(|s: &mut State, event, tx| {
            if !event.mods.is_empty() {
                return false;
            }
            match event.key {
                Key::Down => super::open_dropdown(s, PICK, tx),
                Key::Right => enter_form(s, tx),
                _ => return false,
            }
            true
        })
        .on_press(|s: &mut State, tx: &mut Tx| super::open_dropdown(s, PICK, tx));
    if open {
        button = button.fill(s.look.hover).portal("home-popup", picks(s));
    }
    row()
        .key("preferences-pick")
        .h(TITLE_HEIGHT)
        .center_y()
        .ml(-8.)
        .child(button)
}

fn picks(s: &State) -> El {
    let look = &s.look;
    let label = s.tr("Settings");
    let mut list = menu::menu(look, PICK, &label, PICKER, 236.)
        .modal(true, |s: &mut State| s.post().send(super::close_dropdown))
        .modal_wheel_outside(true)
        .anchored_fit(PICKER, Side::Bottom, Align::Start, 4.);
    let mut rows = col()
        .key("preferences-picks-rows")
        .w_full()
        .shrink()
        .min_h(0.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    for section in &SECTIONS {
        if section.starts {
            rows = rows.child(menu::line(look));
        }
        let (tab, name) = (section.tab, s.tr(section.name));
        let key = format!("preferences-pick-{}", tab as usize);
        let chosen = s.preferences.tab == tab;
        if chosen {
            list = list.focus_group_active(&key);
        }
        let of = Item {
            glyph: Some(section.glyph),
            chosen: Some(chosen),
            ..Item::default()
        };
        rows = rows.child(menu::item(look, Say::new(&key, &name), of).on_press(
            move |s: &mut State| {
                super::close_dropdown(s);
                jump(s, tab);
            },
        ));
    }
    let still = s.wheel.reduced.get() || s.preferences.by_keys;
    let list = list.child(menu::guarded(rows));
    motion::pop(crate::frosted::Surface::Menu.apply(s, list), still)
}

/// The field for a search in the settings.
fn search(s: &State, width: f32) -> El {
    let edit = &s.preferences.search;
    let label = tr!("Search settings");
    let field = search::SearchBox {
        bar: "preferences-field",
        input: SEARCH,
        clear: CLEAR,
        shortcut: Some(if cfg!(target_os = "macos") {
            "⌘ F"
        } else {
            "Ctrl+F"
        }),
        hint: label,
        open: false,
    };
    let clear = |s: &mut State, tx: &mut Tx| {
        found_enough(s);
        tx.focus(SEARCH, false);
    };
    search::search_box(s, width, edit, field, clear, |input| {
        input
            .label(label)
            .on_edit(|s: &mut State| &mut s.preferences.search)
            .on_input_change(|s: &mut State, _| searched(s))
            .on_input_key(typed)
            .on_focus_change(|s: &mut State, on, _| {
                let p = &mut s.preferences;
                if on && !p.finding && p.search.text.is_empty() {
                    p.before.clone_from(&p.last);
                }
                p.finding = on;
            })
    })
}

fn typed(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if s.preferences.search.is_composing() || !event.mods.is_empty() {
        return false;
    }
    match event.key {
        Key::Escape => give_back(s, tx),
        Key::Down | Key::Enter => match s.preferences.first.get() {
            Some(name) if !s.preferences.search.text.is_empty() => {
                tx.focus(format!("pref-show-{name}"), true);
            }
            _ if event.key == Key::Down => to_ways(s, tx, true),
            _ => {}
        },
        _ => return false,
    }
    true
}

/// To the search from anywhere in Settings. It remembers where one was.
pub(crate) fn seek(s: &mut State, tx: &mut Tx) {
    let p = &mut s.preferences;
    p.dropdown = None;
    if !p.search.is_composing() {
        let all = p.search.text.len();
        p.search.set_selection(0, all);
    }
    tx.focus_when_shown(SEARCH, false);
}

/// Out of the search: the section, its place and the focus as they were.
fn give_back(s: &mut State, tx: &mut Tx) {
    if !s.preferences.search.text.is_empty() {
        found_enough(s);
    }
    match s.preferences.before.take() {
        Some(was) if !at_ways(&was) => tx.focus_when_shown(was, tx.focus_visible()),
        _ => to_ways(s, tx, tx.focus_visible()),
    }
}

/// At a section in the list, or at what opens the menu of them.
fn at_ways(key: &str) -> bool {
    key == PICKER || key.starts_with("preferences-tab-")
}

/// Remembers what has the focus, for the way back from the search. In a window of
/// another size that stays in sight. When the list of sections comes or goes, a
/// focus in it goes along to the title and back, and one at the search stays there.
pub(super) fn follow(s: &mut State, tx: &mut Tx) {
    let stands = (beside(s), s.preferences.room.get());
    let p = &mut s.preferences;
    let was = p.stood.replace(stands).unwrap_or(stands);
    if stands.0 && p.dropdown == Some(PICK) {
        // The title and its popup have just given way to the section list.
        p.dropdown = None;
        let ring = p.by_keys;
        return to_ways(s, tx, ring);
    }
    let now = tx.focused();
    // When the focused row disappears Rune can move to the search before
    // this poll. Transfer the focus that existed before the change.
    if was.0 != stands.0 {
        match p.last.as_deref() {
            Some(last) if at_ways(last) => return to_ways(s, tx, tx.focus_visible()),
            Some(CLEAR) => return tx.focus_when_shown(CLEAR, true),
            // Back moves between the list and the top row.
            Some("back") => return tx.focus_when_shown("back", true),
            _ => {}
        }
    }
    if now != p.last.as_deref() {
        p.last = now.map(str::to_owned);
    }
    // Opening Settings changes the available space too. A search jump
    // checks the focus itself once the row is in place.
    if was != stands
        && !matches!(p.aim, Some((super::page::Aim::Row(_), _)))
        && (tx.focus_visible() || tx.text_focused())
    {
        clear_of_bar(super::page::list_key(s), tx);
    }
}

/// Measure the fields and actions together, before the enclosing row has
/// finished unfolding. In a short window keep the first field at the top.
pub(super) fn show_fields(s: &mut State, tx: &mut Tx) {
    if !std::mem::take(&mut s.preferences.opening_fields) {
        return;
    }
    tx.read_layout("pref-fields", |s: &mut State, rect, tx| {
        tx.live_only();
        let Some([_, y, _, h]) = rect else { return };
        let top = chrome::HEIGHT;
        let end = s.wheel.bar_top.get() - 12.;
        if y < top || y + h > end {
            let at = (end - top - h).max(0.);
            tx.scroll_key_to("pref-fields", if y < top { 0. } else { at });
        }
    });
}

/// Keep the focus between the pinned section title and the player. When
/// the focused row is too tall for the space, show its beginning.
pub(super) fn clear_of_bar(list: &'static str, tx: &mut Tx) {
    if !tx.focus_within(list) || tx.has_key_context(parts::float::POPUP) {
        return;
    }
    if let Some(at) = tx.focused() {
        reveal(list, at.to_owned(), None, tx);
    }
}

/// Show the control and, when there is room, the correction below it.
pub(super) fn reveal(list: &'static str, at: String, through: Option<&str>, tx: &mut Tx) {
    let top = Rc::new(Cell::new(None));
    let found = top.clone();
    tx.read_layout(list, move |_: &mut State, rect, tx| {
        found.set(rect.map(|[_, y, ..]| y));
        tx.live_only();
    });
    let bottom = through.map(|key| {
        let edge = Rc::new(Cell::new(None));
        let found = edge.clone();
        tx.read_layout(key, move |_: &mut State, rect, tx| {
            found.set(rect.map(|[_, y, _, h]| y + h));
            tx.live_only();
        });
        edge
    });
    tx.read_layout(at.clone(), move |s: &mut State, rect, tx| {
        tx.live_only();
        let end = s.wheel.bar_top.get() - 8.;
        let (Some(top), Some([_, y, _, h])) = (top.get(), rect) else {
            return;
        };
        let h = bottom
            .and_then(|b| b.get())
            .map_or(h, |edge| h.max(edge - y));
        // The scroll fade in ui::from_edge begins below the pinned title.
        const FADE: f32 = 24.;
        let inset = if at == PICKER {
            0.
        } else if beside(s) {
            FADE
        } else {
            TITLE_HEIGHT + crate::ui::tokens::space::PAGE_GAP + FADE
        };
        if y < top + inset {
            tx.scroll_key_to(at, inset);
        } else if y + h > end {
            tx.scroll_key_to(at, (end - top - h).max(inset));
        }
    });
}

/// The keyboard goes to the open section in the list, or to what opens it.
pub(super) fn to_ways(s: &State, tx: &mut Tx, ring: bool) {
    let to = if beside(s) {
        tab_key(s.preferences.tab)
    } else {
        PICKER.to_owned()
    };
    tx.focus_when_shown(to, ring);
}

/// Escape in Settings goes back one step at a time: out of a question or the
/// fields under a row, out of the search, out of the form, and then out of the page.
pub(crate) fn escape(s: &mut State, tx: &mut Tx) -> bool {
    if s.page != Page::Settings || !s.library_live() {
        return false;
    }
    let within = |open: super::Open| tx.focus_within(&super::page::row_key(open.of()));
    if let Some(open) = s.preferences.open
        && (open.asks() || (!open.fields().is_empty() && within(open)))
    {
        super::editor::shut(s, tx);
        return true;
    }
    if s.preferences.counts.get().is_some() {
        give_back(s, tx);
        return true;
    }
    // The narrow picker lives in the scroll view now, above the form.
    let inside = tx.focused() != Some(PICKER) && tx.focus_within(super::page::LIST);
    if inside {
        to_ways(s, tx, true);
    }
    inside
}

/// Alt with a figure opens the section at that place, 0 the tenth one and the
/// key after it the last.
pub(crate) fn numbered(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let mods = event.mods;
    let other = !mods.alt || mods.cmd || mods.shift || mods.ctrl || mods.logo;
    if s.page != Page::Settings || !s.library_live() || other {
        return false;
    }
    let Key::Text(typed) = &event.key else {
        return false;
    };
    // On AZERTY the number row types symbols, including '-' on the 6 key.
    // Also accept a separate minus key and numbers typed on the keypad.
    use rune::PhysicalKeyCode as Code;
    let row = [
        Code::Digit1,
        Code::Digit2,
        Code::Digit3,
        Code::Digit4,
        Code::Digit5,
        Code::Digit6,
        Code::Digit7,
        Code::Digit8,
        Code::Digit9,
        Code::Digit0,
        Code::Minus,
    ];
    let by_position = tx
        .physical_key()
        .and_then(|key| row.iter().position(|&k| k == key));
    let by_name = || {
        "1234567890-"
            .find(typed.as_str())
            .filter(|_| typed.len() == 1)
    };
    let Some(at) = by_position.or_else(by_name) else {
        return false;
    };
    super::close_dropdown(s);
    jump(s, SECTIONS[at].tab);
    to_ways(s, tx, true);
    true
}

/// The sections, one stop for Tab. During a search each says how much was
/// found in it. `above` is what the window's own buttons take
/// at the left, `foot` what the player bar takes.
pub(crate) fn sections(s: &State, height: f32, above: f32, foot: f32, width: f32) -> El {
    let tint = tint(s);
    let look = &tint.list(s.look);
    let room = Room {
        list: width,
        ..s.preferences.room.get()
    };
    let still = s.wheel.reduced.get();
    let top = chrome::HEIGHT;
    let list_top = above + top;
    let label = s.tr("Back to music");
    let back = felt(
        target(
            look,
            Say::new(if beside(s) { "back" } else { "leaving-back" }, &label).hint("Alt ←"),
            true,
        ),
        1.,
    )
    .absolute(12., above + (top - 44.) * 0.5)
    .size(room.list - 24., 44.)
    .justify_start()
    .radius(11.)
    .pl(nav::ICON)
    .gap(nav::WORD - nav::ICON - 20.)
    .hover_fill(look.hover)
    .help(&label)
    .child(Glyph::Back.el(20., tint.name))
    .child(parts::say(&s.tr("Settings"), Type::Section, tint.name))
    .on_press(State::back);

    let ways = Ways::new(s, room);
    let counts = s.preferences.counts.get();
    let one = |i: usize| {
        let (section, label) = (&SECTIONS[i], s.tr(SECTIONS[i].name));
        let (tab, key) = (section.tab, tab_key(section.tab));
        let chosen = counts.is_none() && s.preferences.tab == tab;
        let count = counts.map(|counts| counts[tab as usize]);
        let of = Say::new(&key, &label);
        let base = nav::row(look, of, chosen, false, still, None)
            .role("tab")
            .a11y_selected(chosen);
        let face = ways.link(s, look, i, &label, chosen, count);
        let one = ways
            .put(i, base)
            .child(face)
            .focus_selected(chosen)
            .on_press(move |s: &mut State| jump(s, tab));
        match count {
            Some(0) => one.label(tr!("{0}, {1} found", label, 0)),
            Some(n) => {
                let count = parts::say(&n.to_string(), Type::RowTitle, tint.name);
                let count = row()
                    .pin(None, Some(0.), Some(12.), Some(0.))
                    .center_y()
                    .child(count);
                one.child(count).label(tr!("{0}, {1} found", label, n))
            }
            None => one,
        }
    };
    let active = match counts {
        Some(_) => s
            .preferences
            .first
            .get()
            .and_then(super::table::find)
            .map_or(0, |(tab, _)| tab as usize),
        None => s.preferences.tab as usize,
    };
    let under = crate::shell::under(s);
    // On the window's material it is as strong as on a ground.
    let rule = if under.a < 1. {
        look.ink.alpha(0.08)
    } else {
        tint.rule
    };
    let rules = ways.rules.iter().map(|y| {
        el().absolute(12., *y)
            .size(ways.wide - 24., 1.)
            .fill(rule)
            .a11y_hidden()
    });
    let list = el()
        .size(ways.wide, ways.high)
        .shrink_by(0.)
        .children(rules)
        .children((0..COUNT).map(one));
    let list = crate::ui::plain_scroll("preferences-sections")
        .role("tablist")
        .label(s.tr("Settings"))
        .absolute(0., list_top)
        .size(room.list, (height - list_top - foot).max(0.))
        .items_start()
        .px(12.)
        .pt(5.)
        .pb(10.)
        .focus_group()
        .focus_group_axis(FocusGroupAxis::Vertical)
        .focus_group_active(tab_key(SECTIONS[active].tab))
        .on_key_preview(move |s: &mut State, event, tx| arrows(s, event, counts, tx))
        .child(list);
    let mut side = el()
        .key("preferences-side")
        .absolute(0., 0.)
        .size(room.list, height)
        .child(back)
        .child(list);
    if let Some(edge) = look.edge {
        side = side.child(
            el().pin(None, Some(0.), Some(0.), Some(0.))
                .w(1.)
                .fill(edge)
                .a11y_hidden(),
        );
    }
    side
}

/// Where each section and the dividers stand in the list.
struct Ways {
    /// The top and the height of each.
    at: [[f32; 2]; COUNT],
    /// The lines between the groups.
    rules: Vec<f32>,
    wide: f32,
    high: f32,
    /// Whether each says under its name what is in it.
    hints: bool,
}

impl Ways {
    fn new(s: &State, room: Room) -> Self {
        let wide = room.list - 24.;
        let fits = |section: &Section| {
            let hint = s.tr(section.hint);
            crate::controls::measured(&hint, 13., 400.) <= wide - nav::WORD - 12.
        };
        // All or none of them: a list with gaps would look broken.
        let hints = room.list >= 292. && room.height >= 957. && SECTIONS.iter().all(fits);
        let each = if hints { 56. } else { nav::HIGH };
        let gap = 8.;
        let (mut y, mut rules) = (0., Vec::new());
        let at = std::array::from_fn(|i| {
            if SECTIONS[i].starts {
                rules.push(y + gap);
                y += 2. * gap + 1.;
            }
            let top = y;
            y += each;
            [top, each]
        });
        Self {
            at,
            rules,
            wide,
            high: y,
            hints,
        }
    }

    fn put(&self, i: usize, one: El) -> El {
        let [y, high] = self.at[i];
        one.absolute(0., y).size(self.wide, high)
    }

    fn link(
        &self,
        s: &State,
        look: &crate::ui::look::Look,
        i: usize,
        label: &str,
        chosen: bool,
        count: Option<usize>,
    ) -> El {
        let section = &SECTIONS[i];
        let ink = nav::ink(look, chosen);
        let glyph = section
            .glyph
            .el(20., ink)
            .group_color(if chosen { ink } else { look.ink });
        let end = match count {
            Some(n) if n > 0 => 20. + crate::controls::measured(&n.to_string(), 14., 600.),
            _ => 12.,
        };
        let mut words = col()
            .w(self.wide - nav::WORD - end)
            .justify_center()
            .gap(2.)
            .child(nav::title(look, label, chosen));
        if self.hints {
            words = words.child(parts::say(&s.tr(section.hint), Type::SecondLine, ink));
        }
        row()
            .size(self.wide, self.at[i][1])
            .center_y()
            .a11y_hidden()
            .child(row().w(nav::WORD).pl(nav::ICON).child(glyph))
            .child(words)
    }
}
