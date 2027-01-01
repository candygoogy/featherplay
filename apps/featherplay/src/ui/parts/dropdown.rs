//! A value that opens into its choices. The surface grows out of the button and
//! everything on it is laid out once, in its last place. What moves is the edge,
//! the name on its way to its row, and the button's own ground, which becomes
//! the chosen row. Rows show as the edge passes them and go as it comes back.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use rune::{Align, Key, Live, ScrollFade, ScrollSpec, Side, Tx};

use super::opening::{LEAST, between, over};
use super::pop::Aimed as _;
use super::*;
use crate::ui::contrast;
use crate::ui::look::laid;
use crate::ui::motion::{Motion, Tick, speed};

const HEIGHT: f32 = 34.;
pub(crate) const MAX_WIDTH: f32 = 364.;
pub(crate) const INSET: f32 = 6.;
const LEAD: f32 = 15.;
const ARROW: f32 = 18.;
const SPACE: f32 = LEAD + 10. + ARROW + 12.;
const CHECK: f32 = 18.;
/// From the edge of a row to what is on it, which is one left edge for all.
pub(crate) const PAD: f32 = 12.;
const ROW_SPACE: f32 = 2. * (INSET + PAD) + 10. + CHECK;
const CORNER: f32 = 23.;
/// Below this share the surface lies on the button to within a point.
const LANDED: f32 = 0.008;
/// When the button gives its place to a different label.
const HANDOFF: f32 = 0.3;
/// How near its ground gets to a new answer before the surface closes.
const NEAR: f32 = 9.;
/// Not quite 1, so that what is on it is drawn as one before it goes on the page.
const ALONE: f32 = 0.999;
const BOUNDS: &str = "dropdown-space";
type Rect = [f32; 4];

fn ground(look: &Look) -> Color {
    if look.edge.is_some() {
        look.ground
    } else {
        let dark = look.light.band.is_some_and(|band| band.dark());
        let clay = if dark {
            look.tone.alpha(0.14)
        } else {
            look.tone
        };
        laid(look.raised, clay)
    }
}

/// The ground of the chosen one, in a menu as well.
pub(crate) fn badge(look: &Look) -> Color {
    if look.light.band.is_some_and(|band| !band.dark()) && look.edge.is_none() {
        look.solid.mix(look.raised, 0.035)
    } else {
        look.solid
    }
}

/// A little room for rounding on fractional displays.
pub(crate) fn width(name: &str) -> f32 {
    slots::wide(name, Type::RowTitle.style(), 0.) + 2. + SPACE
}

fn label(name: &str, room: f32, ink: Color) -> El {
    let wide = (width(name) - SPACE).min(room).max(1.);
    words(name, Type::RowTitle, ink).w(wide).shrink_by(0.)
}

pub(crate) fn face(s: &State, say: Say<'_>, name: &str, room: f32, open: bool) -> El {
    let look = &s.look;
    let live = say.live();
    let ink = if live { look.ink } else { look.ink2 };
    let fill = ground(look);
    let mut button = target(look, say, false)
        .expanded(open)
        .a11y_value(name)
        .min_h(HEIGHT)
        .max_w(room)
        .justify_between()
        .gap(10.)
        .pl(LEAD)
        .pr(12.)
        .py(7.)
        .radius(HEIGHT / 2.)
        .fill(fill)
        .child(label(name, room - SPACE, ink).key("dropdown-value"))
        .child(motion::Arrow::pill(ARROW).turn(ink, open, s.wheel.reduced.get(), motion::TURN));
    if let Some(edge) = look.edge {
        button = button.border(1., edge);
    }
    if live {
        button = felt(button, 0.967)
            .hover_fill(fill.mix(ink, 0.05))
            .press_fill(fill.mix(ink, 0.095));
    } else if let Can::No(why) = say.can {
        button = button.help(why);
    }
    button
}

/// Link the real control to its surface. Its place, focus and accessible
/// name stay in the page while its paint belongs to the popup.
pub(crate) fn trigger(s: &State, say: Say<'_>, name: &str, room: f32, open: bool) -> El {
    let button = face(s, say, name, room.min(MAX_WIDTH), open).role("combobox");
    link(s, button, Some(name), open)
}

/// The same as the title of a page. Its name is too large to become a row, so
/// the answers on its surface are not `named`.
pub(crate) fn title(s: &State, say: Say<'_>, name: &str, room: f32, open: bool) -> El {
    let mut button = face(s, say, name, room, open)
        .h(40.)
        .py(0.)
        .radius(20.)
        .role("combobox");
    button.children[0] = super::say(name, Type::PageTitle, s.look.ink)
        .shrink()
        .min_w(0.);
    link(s, button, Some(name), open)
}

/// The same for a surface with more on it than a list of answers.
pub(crate) fn dialog(s: &State, say: Say<'_>, name: &str, room: f32, open: bool) -> El {
    let button = face(s, say, name, room.min(MAX_WIDTH), open).has_popup(rune::HasPopup::Dialog);
    link(s, button, Some(name), open)
}

pub(crate) fn compact(s: &State, say: Say<'_>, glyph: Glyph, open: bool) -> El {
    let button = list::tool(&s.look, say, glyph, None, open)
        .role("combobox")
        .expanded(open);
    link(s, button, None, open)
}

fn link(s: &State, mut button: El, says: Option<&str>, open: bool) -> El {
    let key = button.key_ref().unwrap();
    let mut active = s.front.dropdown.borrow_mut();
    if open && active.as_ref().is_none_or(|f| f.key != key) {
        *active = Some(Box::new(Flight::new(key)));
    }
    if let Some(f) = active.as_mut().filter(|f| f.key == key) {
        f.here = true;
        f.caption = None;
        f.bare = says.is_none();
        f.says.clear();
        f.says.push_str(says.unwrap_or_default());
        // The value comes before the arrow.
        for (i, child) in button.children.iter_mut().enumerate() {
            if f.bare || i == 0 {
                f.caption = Some(child.clone());
                *child = std::mem::replace(child, el()).drawn_rect_into(&f.word);
            }
        }
        button = button
            .drawn_rect_into(&f.button)
            .live_opacity(&f.button_ink);
    }
    button
}

pub(crate) fn opens(button: El, show: impl Fn(&mut State, &mut Tx) + Copy + 'static) -> El {
    let open = move |s: &mut State, tx: &mut Tx| {
        s.front.spent.set(None);
        s.presses.brought_by(tx.press_point().is_some());
        show(s, tx);
    };
    button
        .on_press(open)
        .on_key(move |s: &mut State, event, tx| {
            if matches!(event.key, Key::Down | Key::Up)
                && (event.mods.is_empty() || event.mods == rune::Mods::ALT)
            {
                open(s, tx);
                return true;
            }
            false
        })
}

/// How high the rows on this page are, where the surface lies above its
/// button. With fewer of them all that is over them would come down.
pub(crate) fn held(s: &State, page: &str) -> f32 {
    let active = s.front.dropdown.borrow();
    let tall = rune::memo::window_size().map_or(0., |(_, tall)| tall);
    let f = active.as_ref().filter(|f| f.page == page && f.tall == tall);
    let above = f.filter(|f| f.panel.get()[1] + 1. < f.button.get()[1]);
    above.map_or(0., |f| f.list.get()[3])
}

/// What holds the rows. It scrolls where there are more than fit.
pub(crate) fn rows(key: &str) -> El {
    col()
        .key(key)
        .w_full()
        .gap(3.)
        .min_h(0.)
        .shrink()
        .max_h(menu::LIST - 2. * INSET)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_fade(ScrollFade::strength(10.))
}

/// A row on the surface, whatever it is for.
pub(crate) fn row(look: &Look, say: Say<'_>) -> El {
    let response = motion::fade(motion::HOVER);
    let row = target(look, say, true)
        .w_full()
        .min_h(36.)
        .py(7.)
        .px(PAD)
        .gap(10.)
        .radius(18.)
        .focus_ring(2., -2., look.ink);
    if say.live() {
        row.hover(look.hover)
            .press(look.ink.alpha(0.16))
            .hover_motion(response, response)
    } else {
        row
    }
}

/// The row keeps the caller's role and activation. The chosen value and
/// check have separate ink while the selection travels between rows.
struct Line {
    name: String,
    rect: Live<Rect>,
    title: Live<Rect>,
    ink: Live<Color>,
    /// Of what stands under the name.
    quiet: Live<Color>,
    show: Live<f32>,
    check: Live<f32>,
    fill: Live<Color>,
    /// The words of the chosen one, and its check, stay on its ground.
    ride: Live<[f32; 2]>,
    end: Live<[f32; 2]>,
}

impl Default for Lines {
    fn default() -> Self {
        Self {
            all: Vec::new(),
            chosen: None,
            named: true,
            end: Live::new([0.; 2]),
            width: Live::new(1.),
            field: None,
        }
    }
}

pub(crate) struct List {
    rows: El,
    role: &'static str,
    lines: Lines,
    wide: f32,
    room: f32,
}

/// The answers on a surface. The button says the chosen one, unless `named` is off.
pub(crate) struct Lines {
    all: Vec<Line>,
    chosen: Option<usize>,
    named: bool,
    /// How far what ends a row is from its last place.
    end: Live<[f32; 2]>,
    width: Live<f32>,
    field: Option<Field>,
}

struct Field {
    rect: Live<Rect>,
    ink: Live<f32>,
}

impl Lines {
    pub(crate) fn fit(&self, el: El) -> El {
        el.origin(0., 0.5).live_w_frac(&self.width)
    }

    pub(crate) fn field(&mut self, el: El) -> El {
        let field = Field {
            rect: Live::new([0.; 4]),
            ink: Live::new(0.),
        };
        let el = el.live_rect(&field.rect).live_opacity(&field.ink);
        self.field = Some(field);
        el
    }

    fn resize(&self, [_, y, w, _]: Rect, [_, top, wide, high]: Rect) {
        let inner = (wide - 2. * INSET).max(0.);
        self.width.set(inner / (w - 2. * INSET).max(1.));
        if let Some(field) = &self.field {
            // Opening upwards, the field has only the space above the first
            // result. Fade it in as the gap between them opens.
            let down = top - y;
            let gap = INSET - down;
            let tall = (high - 2. * INSET).min(36. + gap.min(0.)).max(0.);
            field.rect.set([0., down, inner, tall]);
            field.ink.set(over(gap, [0., INSET]));
        }
        self.end.set([wide - w, 0.]);
    }
}

impl List {
    pub(crate) fn new(key: &str, room: f32, role: &'static str) -> Self {
        Self {
            role,
            rows: rows(key),
            lines: Lines::default(),
            wide: 166.,
            room: (room.min(MAX_WIDTH) - SPACE).max(1.),
        }
    }

    pub(crate) fn head(&mut self, look: &Look, name: &str) {
        self.rows.children.push(menu::sub(look, name).px(PAD));
    }

    /// What ends a row stays at the edge while the surface is narrower.
    pub(crate) fn end(&self, el: El) -> El {
        el.live_offset(&self.lines.end)
    }

    /// A row that is no answer.
    pub(crate) fn push(&mut self, row: El) {
        self.rows.children.push(row);
    }

    /// What it is for a surface with more on it. These answers are not what
    /// the button says if `named` is off.
    pub(crate) fn parts(mut self, named: bool) -> (El, Lines) {
        self.lines.named = named;
        (self.rows, self.lines)
    }

    pub(crate) fn add(
        &mut self,
        look: &Look,
        say: Say<'_>,
        identity: &str,
        small: &str,
        chosen: bool,
        act: impl Fn(&mut State, &mut Tx) + 'static,
    ) {
        let role = self.role;
        let i = self.lines.all.len();
        if chosen {
            self.lines.chosen = Some(i);
        }
        let line = Line {
            name: say.name.to_owned(),
            rect: Live::new([0.; 4]),
            title: Live::new([0.; 4]),
            ink: Live::new(if chosen { look.on_solid } else { look.ink }),
            quiet: Live::new(look.ink2),
            show: Live::new(1.),
            check: Live::new(f32::from(chosen)),
            ride: Live::new([0.; 2]),
            end: Live::new([0.; 2]),
            fill: Live::new(if chosen {
                badge(look)
            } else {
                Color::TRANSPARENT
            }),
        };
        let row = row(look, say);
        let row = if chosen {
            let ring = look.on_solid;
            row.hover(ring.alpha(0.10))
                .press(ring.alpha(0.16))
                .focus_ring(2., -2., ring)
        } else {
            row
        };
        let row = row
            .role(role)
            .fill(line.fill.get())
            .live_fill(&line.fill)
            .drawn_rect_into(&line.rect);
        let row = self.content(row, look, say, &line, small, chosen);
        let row = if role == "menuitemradio" {
            row.checked(chosen)
        } else {
            row.a11y_selected(chosen)
        };
        self.lines.all.push(line);
        if !say.live() {
            self.rows.children.push(row);
            return;
        }
        let identity = Rc::<str>::from(identity);
        let row = row.on_aimed_press(
            move |_| identity.clone(),
            move |s, tx| {
                if again(s, tx) {
                    return;
                }
                if let Some(f) = s.front.dropdown.borrow_mut().as_mut() {
                    f.picked = Some(i);
                }
                act(s, tx);
            },
        );
        self.rows.children.push(row);
    }

    fn content(
        &mut self,
        row: El,
        look: &Look,
        say: Say<'_>,
        line: &Line,
        small: &str,
        chosen: bool,
    ) -> El {
        let name = say.name;
        let wide = (width(name) - SPACE).min(self.room) + ROW_SPACE + 10.;
        let ink = if say.live() { look.ink } else { look.ink3 };
        let mut title = label(name, self.room, ink)
            .font(if chosen { Type::RowTitle } else { Type::Text }.style())
            .live_opacity(&line.show)
            .live_offset(&line.ride);
        if say.live() {
            title = title.live_text_color(&line.ink);
        }
        let check = Glyph::Check
            .el(CHECK, look.on_solid)
            .live_opacity(&line.check);
        let hint = match say.can {
            Can::No(why) => why,
            _ => say.hint,
        };
        if !hint.is_empty() {
            let style = Type::SecondLine;
            let size = slots::wide(hint, style.style(), 0.) + 2.;
            self.wide = self.wide.max((wide + size + 22.).min(MAX_WIDTH));
            let end = super::words(hint, style, look.ink2)
                .w(size)
                .shrink()
                .min_w(0.)
                .live_text_color(&line.quiet)
                .live_offset(&line.end);
            return row
                .description(hint)
                .child(col().drawn_rect_into(&line.title).child(title))
                .child(check.live_offset(&line.ride))
                .child(rune::row().grow(1.).min_w(0.).justify_end().child(end));
        }
        self.wide = self.wide.max(wide);
        let mut words = col()
            .grow(1.)
            .min_w(0.)
            .child(col().w_full().drawn_rect_into(&line.title).child(title));
        if !small.is_empty() {
            words = words.child(
                super::words(small, Type::SecondLine, look.ink2)
                    .live_text_color(&line.quiet)
                    .live_offset(&line.ride),
            );
        }
        let row = row.child(words).child(check.live_offset(&line.end));
        if small.is_empty() {
            row
        } else {
            row.description(small)
        }
    }

    #[cfg(feature = "probe")]
    pub(crate) fn sample(self, look: &Look, key: &str) -> El {
        look.pop().paint(
            col()
                .key(key)
                .w(self.wide)
                .radius(CORNER)
                .fill(ground(look))
                .padding(INSET)
                .child(self.rows),
        )
    }

    pub(crate) fn show(
        self,
        s: &State,
        key: &str,
        name: &str,
        side: Align,
        role: &'static str,
        close: fn(&mut State),
    ) -> El {
        Sheet {
            key,
            label: name,
            role,
            side,
            wide: self.wide,
            page: "",
            close,
            inside: vec![menu::guarded(self.rows)],
            lines: self.lines,
        }
        .show(s, true)
    }
}

/// The second press of a double click must not take what came into view
/// underneath the pointer. On the button it closes the surface again, and on a
/// row that turned to another page it does nothing.
pub(crate) fn again(s: &mut State, tx: &mut Tx) -> bool {
    let at = tx.press_point();
    if let (Some(at), Some(spent)) = (at, s.front.spent.get())
        && tx.clock() < spent.until
        && (at.window_x - spent.at[0]).abs() <= spent.reach
        && (at.window_y - spent.at[1]).abs() <= spent.reach
    {
        return true;
    }
    let close = s.front.dropdown.borrow().as_ref().map(|f| f.close);
    if let Some(close) = close.filter(|_| !pop::meant(s, tx)) {
        close(s);
        return true;
    }
    if let Some(at) = at {
        let until = tx.clock() + tx.double_click_interval();
        s.front.spent.set(Some(Spent {
            at: [at.window_x, at.window_y],
            // A finger comes down less exactly than a mouse.
            reach: if at.touch() { 16. } else { pop::APART },
            until,
        }));
        tx.wake_at_key(SPENT, until);
    }
    false
}

/// Where and until when the second press of a double click on a row could come.
/// It is not for what the closed surface leaves there.
#[derive(Clone, Copy)]
pub(crate) struct Spent {
    at: [f32; 2],
    reach: f32,
    until: f64,
}
const SPENT: rune::WakeKey = rune::WakeKey::new(u64::from_be_bytes(*b"drop-two"));

fn cover(
    Spent {
        at: [x, y], reach, ..
    }: Spent,
) -> El {
    el().key("dropdown-spent")
        .absolute(x - reach, y - reach)
        .size(2. * reach, 2. * reach)
        .hit()
        .on_press(|_: &mut State, _: &mut Tx| {})
        .focusable(false)
        .preserve_focus_on_press(true)
        .wheel_passes_below()
        .a11y_hidden()
}

/// What the button grows into.
pub(crate) struct Sheet<'a> {
    pub key: &'a str,
    pub label: &'a str,
    pub role: &'static str,
    pub side: Align,
    /// It is never narrower than the button.
    pub wide: f32,
    /// Which of several this is. They take turns in the same place.
    pub page: &'static str,
    pub close: fn(&mut State),
    pub inside: Vec<El>,
    pub lines: Lines,
}

impl Sheet<'_> {
    /// `whole` makes one group for the arrow keys of all that is on it and
    /// starts at the chosen row.
    pub(crate) fn show(self, s: &State, whole: bool) -> El {
        let mut active = s.front.dropdown.borrow_mut();
        let Some(f) = active.as_mut() else {
            return el();
        };
        let (look, key, reduced) = (&s.look, self.key, s.wheel.reduced.get());
        // The button springs back under the surface. Anchor to its layout so
        // its changing paint bounds cannot move a list that is already open.
        let button @ [_, _, width, height] =
            rune::memo::window_layout(&f.key).unwrap_or([0., 0., 0., HEIGHT]);
        let same = f.page == self.page;
        // In another window there can be more room on the other side.
        let tall = rune::memo::window_size().map_or(0., |(_, tall)| tall);
        if f.tall != tall {
            f.tall = tall;
            f.side = None;
        }
        if !same {
            if f.last.is_some() {
                f.was = f.now.get();
                f.mark_was = f.mark_now.get();
                f.turn.jump(reduced);
                // Another page has less or more on it, but stays on this side.
                let down = (f.panel.get()[1] - f.button.get()[1]).abs() < 1.;
                f.side = Some(if down { Side::Bottom } else { Side::Top });
            }
            f.page = self.page;
            f.seats.clear();
            f.scroll.set([0.; 2]);
        }
        // Escape can build an open view and its closing picture in the
        // same frame. Keep the last measured positions until the new rows
        // have had a chance to report their own.
        for (next, last) in self.lines.all.iter().zip(&f.lines.all).filter(|_| same) {
            next.rect.set(last.rect.get());
            next.title.set(last.title.get());
        }
        let layer = |name: &str| {
            let el = el()
                .key(format!("{key}-{name}"))
                .radius(CORNER)
                .pin(Some(0.), Some(0.), Some(0.), Some(0.))
                .paint_order(-2);
            if reduced { el } else { el.live_rect(&f.ground) }
        };
        let skin = layer("ground")
            .fill(ground(look))
            .live_opacity(&f.surface_ink)
            .a11y_hidden();
        let skin = crate::frosted::Surface::Menu.apply(s, skin);
        // Apart from the fill, so that it can be gone by the time the
        // surface is the button again, which has neither.
        let rim = look
            .pop()
            .paint(layer("rim"))
            .shadow_outside()
            .live_opacity(&f.rim_ink)
            .inert()
            .a11y_hidden();
        let mark = el()
            .key("dropdown-seat")
            .absolute(0., 0.)
            .size(1., 1.)
            .radius(18.)
            .live_fill(&f.seat_fill)
            .live_rect(&f.seat)
            .live_opacity(&f.seat_ink)
            .inert()
            .a11y_hidden();
        // The edge uncovers only the paint. A clip would also keep the pointer
        // from what is still to come, and some are faster than the edge.
        let cut = el()
            .key("dropdown-cut")
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .blend_mode(rune::BlendMode::DstIn)
            .live_opacity(&f.cut)
            .inert()
            .a11y_hidden()
            .child(
                el().key("dropdown-seen")
                    .absolute(0., 0.)
                    .size(1., 1.)
                    .radius(CORNER)
                    .fill(Color::BLACK)
                    .live_rect(&f.ground),
            );
        f.lines = self.lines;
        let across = || col().w_full().min_h(0.).shrink();
        let mut held = across().padding(INSET);
        let mut n = 0;
        for mut part in self.inside {
            if part.cold.get().is_some_and(|cold| cold.scroll.is_some()) {
                for row in &mut part.children {
                    *row = f.sit(std::mem::replace(row, el()), n);
                    n += 1;
                }
                let scroll = f.scroll.clone();
                let [ride, slid] = [f.ride.clone(), f.slid.clone()];
                part = part
                    .drawn_rect_into(&f.list)
                    .chain_scroll_offset(move |at| {
                        scroll.set([0., -at.offset[1]]);
                        slid.set([ride.get()[0], -at.offset[1]]);
                    });
            } else {
                part = f.sit(part, n);
                n += 1;
            }
            held = held.child(part);
        }
        f.seats.truncate(n);
        let mut inside = across().key("dropdown-inside").clip_rounded(CORNER);
        if !reduced {
            inside = inside.live_opacity(&f.whole).child(mark);
        }
        inside = inside.child(held);
        if !reduced {
            inside = inside.child(cut);
        }
        let mut panel = crate::ui::transient_popup(self.close)
            .key(key)
            .role(self.role)
            .label(self.label)
            .hit()
            .w(self.wide.max(width))
            .focus_return(&f.key)
            .anchored_rect_fit(button, f.side.unwrap_or(Side::Bottom), self.side, -height)
            .anchored_scope(&f.key)
            .anchored_flip(f.side.is_none())
            .anchored_in(BOUNDS)
            .anchored_flip_align(false)
            .drawn_rect_into(&f.panel)
            .on_drawn_layout_tx(|s: &mut State, _, tx| {
                if let Some(f) = s.front.dropdown.borrow().as_ref() {
                    f.paint(&s.look, s.wheel.reduced.get());
                }
                tx.live_only();
            })
            .child(skin)
            .child(rim)
            .child(inside);
        if whole {
            panel = menu::at_chosen(
                panel
                    .focus_group()
                    .focus_group_axis(rune::FocusGroupAxis::Vertical)
                    .focus_group_wrap(true),
            );
        }
        f.present = true;
        f.picked = None;
        f.takes = None;
        f.said.clone_from(&f.says);
        f.close = self.close;
        f.last = Some(panel.clone());
        let panel = f.with_name(panel, look);
        if reduced {
            panel
        } else {
            motion::moves("bloom", panel)
        }
    }
}

/// A single popup owns the animation, even when it is dismissed and opened
/// again before getting back to the button. All coordinates are window points.
pub(crate) type Active = RefCell<Option<Box<Flight>>>;

pub(crate) struct Flight {
    key: String,
    here: bool,
    present: bool,
    last: Option<El>,
    caption: Option<El>,
    /// The button is a glyph without a ground, and says no answer.
    bare: bool,
    /// What it says now, and said while the surface was open.
    says: String,
    said: String,
    /// Whether it takes the name along as it closes, once that is known.
    takes: Option<bool>,
    close: fn(&mut State),
    lines: Lines,
    picked: Option<usize>,
    size: Motion,
    select: Motion,
    /// From the place and size that another page left it with.
    turn: Motion,
    page: &'static str,
    /// Where it opened to, once it had to stay there, in a window this high.
    side: Option<Side>,
    tall: f32,
    was: Rect,
    /// The surface as it was drawn last, in the window.
    now: Cell<Rect>,
    /// The ground of the chosen row there, and as it was drawn last.
    mark_was: Option<Rect>,
    mark_now: Cell<Option<Rect>>,
    seats: Vec<Seat>,
    button: Live<Rect>,
    word: Live<Rect>,
    panel: Live<Rect>,
    list: Live<Rect>,
    scroll: Live<[f32; 2]>,
    ground: Live<Rect>,
    /// What is on it is drawn as one while its edge cuts it. At rest it is
    /// drawn straight on the page, which must not be cut.
    whole: Live<f32>,
    cut: Live<f32>,
    /// The rows go with its left edge, in the closing picture as far down as
    /// they were scrolled.
    ride: Live<[f32; 2]>,
    slid: Live<[f32; 2]>,
    /// The chosen row's ground on its way, under the rows or cutting
    /// through them.
    seat: Live<Rect>,
    seat_ink: Live<f32>,
    seat_fill: Live<Color>,
    mark: Live<Rect>,
    mark_ink: Live<f32>,
    mark_fill: Live<Color>,
    position: Live<[f32; 2]>,
    arrow: Live<[f32; 2]>,
    arrow_ink: Live<f32>,
    name: Live<Color>,
    name_ink: Live<f32>,
    button_ink: Live<f32>,
    surface_ink: Live<f32>,
    rim_ink: Live<f32>,
}

/// Something on the surface, with how far it is to be seen.
struct Seat {
    rect: Live<Rect>,
    ink: Live<f32>,
}

/// How much of `row` lies within these edges, from its top to its foot.
fn covered([_, y, _, h]: Rect, [_, top, _, high]: Rect) -> f32 {
    ((y + h).min(top + high) - y.max(top)).max(0.) / high.max(f32::EPSILON)
}

impl Flight {
    fn new(key: &str) -> Self {
        let mut turn = Motion::paced(speed::MARK, speed::MARK);
        turn.jump(true);
        Self {
            key: key.into(),
            here: false,
            present: false,
            last: None,
            caption: None,
            bare: false,
            says: String::new(),
            said: String::new(),
            takes: None,
            close: |_| {},
            lines: Lines::default(),
            picked: None,
            size: opening::pace(),
            select: Motion::paced(speed::MARK, speed::MARK),
            turn,
            page: "",
            side: None,
            tall: 0.,
            was: [0.; 4],
            now: Cell::new([0.; 4]),
            mark_was: None,
            mark_now: Cell::new(None),
            seats: Vec::new(),
            button: Live::new([0.; 4]),
            word: Live::new([0.; 4]),
            panel: Live::new([0.; 4]),
            list: Live::new([0.; 4]),
            scroll: Live::new([0.; 2]),
            ground: Live::new([0.; 4]),
            whole: Live::new(ALONE),
            cut: Live::new(1.),
            ride: Live::new([0.; 2]),
            slid: Live::new([0.; 2]),
            seat: Live::new([0.; 4]),
            seat_ink: Live::new(0.),
            seat_fill: Live::new(Color::TRANSPARENT),
            mark: Live::new([0.; 4]),
            mark_ink: Live::new(0.),
            mark_fill: Live::new(Color::TRANSPARENT),
            position: Live::new([0.; 2]),
            arrow: Live::new([0.; 2]),
            arrow_ink: Live::new(0.),
            name: Live::new(Color::TRANSPARENT),
            name_ink: Live::new(0.),
            button_ink: Live::new(1.),
            surface_ink: Live::new(LEAST),
            rim_ink: Live::new(LEAST),
        }
    }

    /// The button may say something else by now, or not yet what was picked.
    /// Then the name of the row stays there.
    fn leave(&mut self) {
        let row = self.picked.filter(|_| self.picked != self.lines.chosen);
        let row = row.and_then(|i| self.lines.all.get(i));
        let says = row.map_or(&self.said, |line| &line.name);
        self.takes.get_or_insert(self.says == *says);
    }

    /// Where the ground of the chosen row starts from and goes to when another
    /// is picked. One that is out of view comes in from the edge.
    fn way(&self) -> Option<[f32; 2]> {
        let line = |i: Option<usize>| Some(self.lines.all.get(i?)?.rect.get());
        let [_, to, _, high] = line(self.picked)?;
        let [_, from, ..] = line(self.lines.chosen)?;
        let [_, top, _, h] = self.list.get();
        Some([from.clamp(top - high - INSET, top + h.max(0.)), to])
    }

    /// Its ground is not near enough yet to take a new answer home.
    fn slides(&self) -> bool {
        self.picked.is_some()
            && self.picked != self.lines.chosen
            && self
                .way()
                .is_some_and(|[from, to]| (to - from).abs() * (1. - self.select.value()) > NEAR)
    }

    fn sit(&mut self, row: El, i: usize) -> El {
        if self.seats.len() == i {
            self.seats.push(Seat {
                rect: Live::new([0.; 4]),
                ink: Live::new(LEAST),
            });
        }
        let seat = &mut self.seats[i];
        if let Some(rect) = &row.handlers.drawn_rect {
            seat.rect = rect.clone();
        }
        self.lines
            .fit(row)
            .drawn_rect_into(&seat.rect)
            .live_opacity(&seat.ink)
            .live_offset(&self.ride)
    }

    fn moving(&self) -> bool {
        self.size.moving() || self.select.moving() || self.turn.moving()
    }

    fn step(&mut self, s: &State, tx: &mut Tx, keys: bool) {
        let tick = Tick::from(&*tx);
        let reduced = s.wheel.reduced.get();
        let travel = !reduced && !s.art.unseen;
        let change = !self.present && self.picked.is_some() && self.picked != self.lines.chosen;
        if change
            && !self.select.open()
            && let Some([from, to]) = self.way()
        {
            // Further away it goes faster, and is there in the same time.
            self.select = if (to - from).abs() > 60. {
                Motion::paced(speed::TOUCH, speed::TOUCH)
            } else {
                Motion::paced(speed::MARK, speed::MARK)
            };
        }
        self.select.follow(change, tick, travel);
        self.turn.follow(true, tick, travel);
        // Give the check time to reach the new answer before taking it home.
        let hold = change && self.slides();
        if reduced && !self.size.moving() {
            let was = self.size.open();
            self.size = Motion::paced(speed::TOUCH, speed::TOUCH);
            self.size.jump(was);
        }
        self.size.follow(
            self.present || hold,
            tick,
            !(s.art.unseen || keys && self.present && !reduced),
        );
        // Once the last fraction of a point belongs to the button, retire
        // the picture instead of keeping a second surface over it.
        if !self.present && !hold && self.size.value() <= LEAST {
            self.size.jump(false);
        }
        self.paint(&s.look, reduced);
        if self.moving() || hold {
            tx.wake_after(std::time::Duration::ZERO);
        }
    }

    fn paint(&self, look: &Look, reduced: bool) {
        let k = self.size.value().clamp(0., 1.);
        let turn = self.turn.value().clamp(0., 1.);
        let panel @ [x, y, w, h] = self.panel.get();
        let seed @ [left, top, wide, high] = self.button.get();
        let ready = w > 0. && wide > 0.;
        let full = between(self.was, panel, turn);
        // It is wide a little before it is high. All that travels with it goes
        // by the same two shares, and so never leaves it.
        let [across, down] = if reduced {
            [1.; 2]
        } else {
            // Near the button it slows down, to come to rest on it unseen.
            let soft = 1.02 * k / (k + 0.02);
            [3, 2].map(|power| soft * (1. - (1. - k).powi(power)))
        };
        let reach = |from: Rect, to: Rect| {
            let [x, _, w, _] = between(from, to, across);
            let [_, y, _, h] = between(from, to, down);
            [x, y, w, h]
        };
        let now = reach(seed, full);
        self.now.set(now);
        self.ground.set([now[0] - x, now[1] - y, now[2], now[3]]);
        // The rows keep their distance to the edge that the names start at.
        self.lines.resize(panel, now);
        let from = now[0].max(x);
        let ride = if reduced { 0. } else { from - x };
        self.ride.set([ride, 0.]);
        self.slid.set([ride, self.scroll.get()[1]]);

        // The button is ready under the surface before that lets go of it.
        // One without a ground lets it fade before that.
        let landing = over(k, [0., if self.bare { 0.1 } else { LANDED }]);
        let shown = if reduced {
            k
        } else {
            landing * f32::from(ready)
        };
        self.surface_ink.set(shown.max(LEAST));
        let rim = if reduced || look.edge.is_some() {
            shown
        } else {
            over(k, [0.01, 0.3])
        };
        self.rim_ink.set(rim.max(LEAST));
        self.button_ink.set(if reduced {
            (1. - over(k, [0., 0.38])).max(LEAST)
        } else if k < LANDED || !ready {
            1.
        } else {
            LEAST
        });

        let rest = k > 0.998 && turn == 1.;
        self.whole.set(if rest { 1. } else { ALONE });
        self.cut.set(f32::from(!rest));
        // Another page is there at once and gets its full ink as it is reached.
        let page = if reduced {
            1.
        } else {
            0.3 + 0.7 * over(turn, [0., 0.7])
        };
        let line = |index: Option<usize>| index.and_then(|i| self.lines.all.get(i));
        let current = line(self.lines.chosen);
        let picked = line(self.picked);
        let selected = picked.or(current);
        let seen = |line: &&Line| {
            let [_, top, _, high] = line.title.get();
            top >= y && top + high <= y + h
        };
        // Only one that can be seen gets the ground of the button.
        let to = selected.filter(seen).filter(|_| !reduced);
        let row = |line: &Line| {
            let [_, y, _, h] = line.rect.get();
            [full[0] + INSET, y, full[2] - 2. * INSET, h]
        };
        let change = self.select.value();
        let sliding =
            self.picked.is_some() && self.picked != self.lines.chosen && change < 1. && !reduced;
        // From page to page it goes to the row that is chosen there.
        let was = self.mark_was.filter(|_| !reduced && turn < 1.);
        let named = self.lines.named && !self.bare && self.takes.unwrap_or(true);
        let lit = over(k, if named { [0.12, 0.62] } else { [0.06, 0.4] })
            * if was.is_some() { 1. } else { page };
        let under = laid(ground(look), badge(look).alpha(lit));
        let place = to.map(|to| {
            let mut old = current.map_or_else(|| row(to), row);
            if let Some([from, _]) = self.way() {
                old[1] = from;
            }
            let at = between(old, row(to), change);
            was.map_or(at, |was| between(was, at, turn))
        });
        let measured =
            self.lines.chosen.is_none() || selected.is_some_and(|l| l.rect.get()[3] > 0.);
        let place = place.or(was.filter(|_| !measured));
        // Without the name there is nothing to take along, and it stays.
        let mark = place.map(|at| {
            if named {
                reach(seed, at)
            } else {
                [now[0] + INSET, at[1], now[2] - 2. * INSET, at[3]]
            }
        });
        self.mark_now.set(mark);
        if let Some(at) = mark {
            self.seat.set([at[0] - x, at[1] - y, at[2], at[3]]);
            let list = self.list.get();
            let end = (at[1] + at[3]).min(list[1] + list[3]);
            let start = at[1].max(list[1].min(now[1]));
            self.mark.set([
                at[0] - x - INSET,
                start - list[1],
                at[2],
                (end - start).max(0.),
            ]);
        }
        let there = f32::from(mark.is_some());
        self.seat_ink.set(there);
        self.mark_ink.set(if sliding { there } else { 0. });
        let fill = if sliding {
            under
        } else {
            badge(look).alpha(lit)
        };
        self.mark_fill.set(fill);
        // At rest the row has a ground of its own.
        let seat = if sliding || rest {
            Color::TRANSPARENT
        } else {
            fill
        };
        self.seat_fill.set(seat);

        // The name goes to its row, or gives its place to what comes there.
        let [bx, by, _, _] = self.word.get();
        let said = to.filter(|_| named);
        // The new one is read in its row until its ground is nearly there.
        let holds = sliding && self.slides();
        let ride = self.caption.is_some() && !reduced && ready && k > 0. && !rest && !holds;
        let goal = said.map_or([bx, by], |line| {
            // On its ground, also while that comes from another page.
            let on = place
                .filter(|_| was.is_some())
                .map_or(0., |at| at[1] - line.rect.get()[1]);
            [full[0] + INSET + PAD, line.title.get()[1] + on]
        });
        self.position.set([
            bx - x + (goal[0] - bx) * across,
            by - y + (goal[1] - by) * down,
        ]);
        let name = if !ride || self.bare && k < LANDED {
            0.
        } else if said.is_some() {
            1.
        } else {
            1. - over(k, [0.04, HANDOFF])
        };
        self.name_ink.set(name);
        self.arrow.set([
            left - x + wide - 12. - ARROW,
            top - y + (high - ARROW) * 0.5,
        ]);
        self.arrow_ink.set(if ride && !self.bare {
            1. - over(k, [0.06, 0.2])
        } else {
            0.
        });
        let ink = if mark.is_some() && contrast(look.on_solid, under) > contrast(look.ink, under) {
            look.on_solid
        } else {
            look.ink
        };
        self.name.set(if said.is_some() { ink } else { look.ink });

        let at_mark = mark.unwrap_or([0.; 4]);
        let own = to.map(|to| to.rect.get());
        for seat in &self.seats {
            let at = seat.rect.get();
            let ink = if reduced {
                over(k, [0.38, 1.])
            } else if rest {
                1.
            } else if own == Some(at) && named {
                over(lit, [0.35, 1.])
            } else if own == Some(at) && was.is_some() {
                over(covered(at_mark, at), [0.4, 0.85])
            } else {
                let whole = covered(full, at);
                let share = if whole > 0. {
                    covered(now, at) / whole
                } else {
                    1.
                };
                // Nothing shows through the name and its ground.
                let hidden = covered(at_mark, at) * f32::from(own != Some(at) && !holds);
                let reveal = if said.is_none() && !self.bare && covered(seed, at) > 0. {
                    [HANDOFF, 0.5]
                } else {
                    [0.06, 0.4]
                };
                over(share, [0.25, 1.]) * over(k, reveal) * page * (1. - over(hidden, [0., 0.4]))
            };
            seat.ink.set(ink.max(LEAST));
        }
        for (i, line) in self.lines.all.iter().enumerate() {
            let [_, top, _, h] = line.rect.get();
            let middle = top + h / 2.;
            let chosen = self.picked.or(self.lines.chosen) == Some(i);
            let on = if sliding {
                middle >= at_mark[1] && middle <= at_mark[1] + at_mark[3]
            } else {
                chosen
            };
            line.fill
                .set(if !sliding && on && h > 0. && (rest || to.is_none()) {
                    badge(look)
                } else {
                    Color::TRANSPARENT
                });
            line.show
                .set(f32::from(!(ride && said.is_some() && chosen)));
            let [name, quiet] = if !on || sliding {
                [look.ink, look.ink2]
            } else {
                let ink = if to.is_none() { look.on_solid } else { ink };
                let quiet = if look.edge.is_some() {
                    ink
                } else {
                    ink.alpha(0.74)
                };
                [ink, quiet]
            };
            // Its words go with its top, like the name, and the check with its
            // middle.
            let [ride, aside] = match mark {
                Some(at) if chosen && named && !sliding && !rest => {
                    [at[1] - top, at[1] + at[3] / 2. - middle]
                }
                _ => [0.; 2],
            };
            line.ride.set([0., ride]);
            line.end.set([now[2] - full[2], aside]);
            line.ink.set(name);
            line.quiet.set(quiet);
            line.check
                .set(f32::from(on && (chosen || self.lines.chosen == Some(i))));
        }
    }

    // Keep the name above the surface even when the opener lives in another
    // portal. The outgoing picture uses the new value measured in the page.
    fn with_name(&self, panel: El, look: &Look) -> El {
        let Some(name) = self.caption.clone() else {
            return panel;
        };
        let text = name
            .key("dropdown-caption")
            .absolute(0., 0.)
            .live_offset(&self.position)
            .live_opacity(&self.name_ink);
        let text = if self.bare {
            text
        } else {
            text.live_text_color(&self.name)
        };
        let arrow = motion::Arrow::pill(ARROW)
            .el(look.ink, false, true)
            .key("dropdown-chevron")
            .absolute(0., 0.)
            .live_offset(&self.arrow)
            .live_opacity(&self.arrow_ink);
        panel
            .child(text.inert().a11y_hidden())
            .child(arrow.inert().a11y_hidden())
    }

    fn picture(&self) -> Option<El> {
        let [x, y, w, h] = self.panel.get();
        if w == 0. || h == 0. {
            return None;
        }
        let mut panel = self.last.clone()?;
        crate::frosted::plain(&mut panel);
        panel.cold_mut().above = None;
        // A picture has no scroll state of its own.
        if let Some(list) = menu::scroller(&mut panel) {
            for row in &mut list.children {
                *row = std::mem::replace(row, el()).live_offset(&self.slid);
            }
            if self.picked.is_some() && self.picked != self.lines.chosen {
                // Let the ink cut through the sliding fill wherever it crosses
                // a letter. Keep this blend confined to the rows so the
                // surface shows through the cut, even on a wrapped name.
                let mark = el()
                    .key("dropdown-mark")
                    .absolute(0., 0.)
                    .w_full()
                    .h(36.)
                    .radius(18.)
                    .live_fill(&self.mark_fill)
                    .live_rect(&self.mark)
                    .live_opacity(&self.mark_ink)
                    .blend_mode(rune::BlendMode::Xor);
                let [.., wide, high] = self.list.get();
                let rows = std::mem::replace(list, el());
                *list = col()
                    .size(wide, high)
                    .opacity(ALONE)
                    .child(rows)
                    .child(mark);
            }
        }
        Some(panel.absolute(x, y).size(w, h).inert().a11y_hidden())
    }
}

pub(crate) fn begin(s: &State) {
    if let Some(f) = s.front.dropdown.borrow_mut().as_mut() {
        f.here = false;
        f.present = false;
    }
}

pub(crate) fn keep(s: &State, mut root: El) -> El {
    let mut active = s.front.dropdown.borrow_mut();
    if let Some(spent) = s.front.spent.get()
        && active.as_ref().is_none_or(|f| !f.present)
    {
        root = root.child(cover(spent));
    }
    let Some(f) = active.as_mut() else {
        return root;
    };
    if !f.here || (!f.present && f.size.value() == 0.) {
        f.button_ink.set(1.);
        *active = None;
        return root;
    }
    let size = rune::memo::window_size().unwrap_or_default();
    let floor = crate::controls::outer(size)[1];
    let top = crate::chrome::HEIGHT;
    let bounds = el()
        .key(BOUNDS)
        .absolute(0., top)
        .size(size.0, (floor - top).max(0.))
        .inert()
        .a11y_hidden();
    root = root.child(bounds);
    if !f.present {
        f.leave();
    }
    f.paint(&s.look, s.wheel.reduced.get());
    if !f.present
        && let Some(leaving) = f.picture()
    {
        root = root.portal("home-popup", f.with_name(leaving, &s.look));
    }
    let turn = if f.present { "opens" } else { "closes" };
    root.child(
        el().key(format!("dropdown-{turn}-{}", f.page))
            .absolute(0., 0.)
            .size(0., 0.)
            .on_mount(|s: &mut State, tx| {
                if let Some(f) = s.front.dropdown.borrow_mut().as_mut() {
                    let keys = tx.focus_visible();
                    f.step(s, tx, keys);
                }
                tx.live_only();
            }),
    )
}

pub(crate) fn poll(s: &State, tx: &mut Tx) -> bool {
    let spent = s.front.spent.get();
    let over = spent.is_some_and(|spent| tx.clock() >= spent.until);
    if over {
        s.front.spent.set(None);
    }
    let mut active = s.front.dropdown.borrow_mut();
    let Some(f) = active.as_mut().filter(|f| f.moving()) else {
        return over;
    };
    f.step(s, tx, false);
    over || !f.present && !f.moving()
}

pub(crate) fn leaves(s: &State) -> bool {
    s.front
        .dropdown
        .borrow()
        .as_ref()
        .is_some_and(|f| !f.present && f.size.value() > 0.)
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn the_name_can_be_read_on_its_ground_all_the_way() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for dark in [true, false] {
        let mut s = crate::probe::start("still-settings/general", dark).unwrap();
        s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
        let mut rt = crate::browse::tests::window(s, (1100., 760.));
        rt.click("pref-Language");
        let mut seen = 0;
        for n in 0..90 {
            if n == 45 {
                rt.key(Key::Escape.into());
                rt.key_up(Key::Escape.into());
            }
            rt.frame(1. / 120.);
            let active = rt.state.front.dropdown.borrow();
            let Some(f) = active.as_ref().filter(|f| f.name_ink.get() > 0.) else {
                continue;
            };
            seen += 1;
            let under = laid(ground(&rt.state.look), f.mark_fill.get());
            let ratio = contrast(f.name.get(), under);
            // The most there is halfway between the two inks.
            let look = &rt.state.look;
            let least = contrast(look.ink, look.on_solid).sqrt() - 0.1;
            assert!(ratio >= least, "{ratio} on frame {n}, dark {dark}");
        }
        assert!(seen > 12, "the name was only seen on {seen} frames");
    }
}
