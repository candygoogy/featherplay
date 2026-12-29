use featherplay_core::text::plain;
use featherplay_core::{tr, trn};
use featherplay_ytm::HomeItem;
use rune::{
    Align, Chord, ChordKey, ChordMod, Color, Cursor, Cx, Edge, El, Family, Key, KeyEvent,
    LiveRegion, SelectionStyle, Span, Spring, TextEdit, TextStyle, Transition, Tx, col, el, row,
    text_input,
};

use super::{current, dismiss, edited, pick, query, submit};
use crate::State;
use crate::ui::parts::{self, Glyph, Say, keys, say};
use crate::ui::tokens::{Type, radius, space};
use crate::ui::{Icon, Theme, body, face, hit, motion, muted, scroll, target, title};

const FIT: rune::WakeKey = rune::WakeKey::new(u64::from_be_bytes(*b"search  "));
const TELL: rune::WakeKey = rune::WakeKey::new(u64::from_be_bytes(*b"srchtell"));
/// The rest after the last letter before the suggestions are counted aloud.
const RESTS: f64 = 0.8;
const FIELD: f32 = 36.;
const RESULT: f32 = 52.;
const QUERY: f32 = 36.;
const HEADING: f32 = 34.;
const PAD: f32 = 8.;

#[derive(Default)]
pub(super) struct Surface {
    hints: std::cell::Cell<Option<Hints>>,
    scope: std::cell::Cell<Option<Scope>>,
    compact: std::cell::Cell<bool>,
    // At most the last visible height is held while a query is being edited.
    height: std::cell::Cell<f32>,
    fit_at: Option<f64>,
    reveal: motion::Swell,
    ink: motion::Followers<f32>,
}

impl Surface {
    pub(super) fn in_sheet(&self) -> bool {
        self.compact.get()
    }

    pub(super) fn reset(&mut self) {
        self.fit_at = None;
    }

    fn typed(&mut self, now: f64) {
        self.fit_at = Some(now + 0.4);
    }

    fn fit(&self, desired: f32, room: f32) -> f32 {
        let held = if self.fit_at.is_some() {
            self.height.get()
        } else {
            0.
        };
        let height = desired.max(held).min(room.max(0.));
        self.height.set(height);
        height
    }

    pub(super) fn poll(&mut self, tx: &mut Tx, desired: Option<f32>, reduced: bool) -> bool {
        let open = desired.is_some();
        let speed = if open {
            motion::speed::REVEAL
        } else {
            motion::speed::CLOSE
        };
        let before = self.reveal.value();
        self.reveal.step(open, speed, (&*tx).into(), !reduced);
        if self.reveal.value() != before {
            self.ink.at(&self.reveal.value());
        }
        if self.reveal.moving() {
            tx.wake_after(std::time::Duration::ZERO);
        }
        let Some(desired) = desired else {
            tx.cancel_wake(FIT);
            self.reset();
            if !self.reveal.moving() {
                return self.height.replace(0.) > 0.;
            }
            return false;
        };
        let Some(at) = self.fit_at else {
            tx.cancel_wake(FIT);
            return false;
        };
        if desired >= self.height.get() {
            // A later answer may still arrive before the typing pause ends.
            tx.cancel_wake(FIT);
        } else if at > tx.clock() {
            tx.wake_at_key(FIT, at);
        } else {
            self.fit_at = None;
            tx.cancel_wake(FIT);
            if !reduced {
                tx.animated();
            }
            return true;
        }
        false
    }
}

/// Say once, not at every letter, how many suggestions the words have. An
/// arrow says more than that, so it is not told after one.
pub(super) fn tell(s: &mut State, tx: &mut Tx) {
    let search = &mut s.search;
    let Some(at) = search.tell else {
        return;
    };
    let text = search.edit.text.trim();
    if text.is_empty() || !search.edit.focused || search.selected.is_some() {
        search.tell = None;
        tx.cancel_wake(TELL);
    } else if at > tx.clock() {
        tx.wake_at_key(TELL, at);
    } else if !search.pending && search.shown_for == text {
        search.tell = None;
        let line = match search.count() - 1 {
            _ if search.videos => tr!("Search all of YouTube for videos").to_owned(),
            _ if search.unavailable => tr!("Suggestions unavailable").to_owned(),
            0 => tr!("No suggestions found").to_owned(),
            n => trn!("{n} suggestion" | "{n} suggestions" % n),
        };
        tx.announce(line, LiveRegion::Polite);
    }
}

pub(crate) fn clear(s: &mut State, tx: &mut Tx) {
    dismiss(s);
    s.search.edit.clear();
    tx.focus("search", false);
}

pub(super) fn select_query(s: &mut State, tx: &mut Tx) {
    s.search.selected = None;
    reveal_selection(s, tx);
}

fn reveal_selection(s: &State, tx: &mut Tx) {
    if !visible(s) {
        return;
    }
    match s.search.selected {
        Some(i) => tx.scroll_into_view(row_key(s, i)),
        None if s.search.all().is_some() => tx.scroll_to_instant(list_key(s), 0., 0.),
        None => {}
    }
}

fn input_key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if s.search.edit.is_composing() {
        return false;
    }
    const PLAY: Chord = Chord::new(ChordKey::Enter).with(ChordMod::Primary);
    if PLAY.matches_tx(event, tx) {
        super::request_first(s, tx);
        return true;
    }
    if !event.mods.is_empty() {
        return false;
    }
    match event.key {
        Key::Down | Key::Up => {
            if s.search.count() == 0 {
                if event.key == Key::Down {
                    edited(s, tx);
                    s.search.tell = Some(tx.clock());
                }
            } else {
                s.search.step(event.key == Key::Down);
                reveal_selection(s, tx);
            }
        }
        Key::Delete if s.search.edit.text.is_empty() && s.search.selected.is_some() => {
            if let Some(i) = s.search.selected {
                s.search.forget(i);
            }
        }
        Key::Escape => {
            if dismiss(s) {
                tx.animated();
            } else if s.search.edit.text.is_empty() {
                tx.blur();
            } else {
                clear(s, tx);
            }
        }
        _ => return false,
    }
    true
}

/// The header's field, kept apart from the window.
pub(crate) fn kept_field(s: &State, width: f32, sheet_x: f32) -> El {
    let scope = Scope::measure(s);
    s.search.surface.compact.set(width < scope.minimum());
    s.search
        .field
        .view("search-kept", move |s: &State, _: &mut Cx<State>| {
            field(s, width, sheet_x)
        })
        .size(width, 36.)
}

/// The sheet starts behind the editor. It has its own retained region so
/// answers and changes in height never need to rebuild the whole window.
pub(crate) fn kept_overlay(s: &State, width: f32, room: f32) -> El {
    s.search
        .panel
        .view("search-room", move |s: &State, _: &mut Cx<State>| {
            overlay(s, width, room).unwrap_or_else(el)
        })
        .size(width, FIELD + room.max(0.))
}

fn field(s: &State, width: f32, sheet_x: f32) -> El {
    // The focus stays in the field. A screen reader follows the arrows by this.
    // It names a row of the suggestions, so the two are always redrawn together.
    let chosen = s.search.selected.filter(|_| visible(s));
    let chosen = chosen.map_or_else(String::new, |i| row_key(s, i));
    let t = &s.theme;
    let label = s.tr("Search");
    let field = SearchBox {
        bar: "search-focus",
        input: "search",
        clear: "search-clear",
        shortcut: tr!("Ctrl K"),
        scope: Some(sheet_x),
        hint: if s.search.videos {
            tr!("Search all of YouTube")
        } else {
            tr!("Search songs, albums, artists")
        },
        open: visible(s) || s.search.surface.reveal.moving(),
    };
    search_box(s, width, &s.search.edit, field, clear, |input| {
        input
            .label(&label)
            .help(t.tooltip(&s.tr("Ctrl+K")))
            .active_descendant(chosen)
            .on_edit(|s: &mut State| &mut s.search.edit)
            .on_input_paste(|s: &mut State, paste, _| {
                let text = paste.text();
                if !text.contains(|c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
                {
                    return false;
                }
                // Rune's plain single-line paste drops breaks between words.
                let line = query::single_line(text);
                if !line.is_empty() {
                    s.search.edit.paste(&line);
                }
                true
            })
            .on_input_change(|s: &mut State, tx| {
                let open = visible(s);
                s.search.surface.typed(tx.clock());
                edited(s, tx);
                s.search.tell = Some(tx.clock() + RESTS);
                // Only the field and its suggestions show what is typed. While
                // the suggestions neither open nor close, redraw just those.
                // A composition takes the whole view, as before.
                if visible(s) == open && !s.search.edit.is_composing() {
                    tx.retained_only(s.search.field.token());
                    tx.invalidate_region(s.search.panel.token());
                }
            })
            .on_input_key(input_key)
            .on_input_press(|s: &mut State, _, _| {
                super::show_history(s);
                false
            })
            .on_submit(submit)
    })
    .on_focus_within_change(|s: &mut State, within, _| {
        if !within {
            dismiss(s);
        }
    })
    .on_press(|s: &mut State, tx: &mut Tx| {
        super::show_history(s);
        tx.focus("search", false);
    })
}

pub(crate) fn quiet(t: &Theme) -> Color {
    if t.themed {
        t.dim
    } else {
        Color::srgb(if t.dark { 0x909090 } else { 0x6B6B6B })
    }
}

/// What the fields for words in the top row and in a playlist share.
pub(crate) fn text_field(t: &Theme, edit: &TextEdit, weight: f32, hint: &str) -> El {
    let style = TextStyle::new(14., weight)
        .family(Family::Named(crate::ui::FAMILIES.0))
        .lh(21.);
    text_input(edit, style)
        .single_line()
        .grow(1.)
        .min_w(0.)
        .h(36.)
        .align_y(Align::Center)
        .color(t.text)
        .no_focus_ring()
        .selection_style(
            SelectionStyle::new(t.solid)
                .ink(t.on_solid)
                .inactive(t.solid, Some(t.on_solid)),
        )
        // Leave the first letter just clear of the caret.
        .placeholder(format!(" {hint}"), quiet(t))
}

/// Custom themes can put a pale text colour on a pale field. Use the
/// surface and inks that Look has already adjusted for those themes.
pub(crate) fn field_colors(t: &Theme, look: &crate::ui::look::Look, open: bool) -> (Theme, Color) {
    let mut colors = *t;
    if open {
        colors.text = look.ink;
        colors.dim = look.ink2;
        return (colors, Color::TRANSPARENT);
    }
    let fill = if let Some(own) = t.field() {
        own
    } else if t.dark || t.high_contrast {
        t.raised
    } else {
        // It stands on the frame, which is as grey as a raised field.
        t.bg
    };
    if t.themed
        && !t.system
        && (crate::ui::contrast(t.text, fill) < 4.5 || crate::ui::contrast(t.dim, fill) < 4.5)
    {
        colors.text = look.ink;
        colors.dim = look.ink2;
        return (colors, look.field);
    }
    (colors, fill)
}

/// The two editors in the top row keep their own focus and clear actions.
pub(crate) struct SearchBox {
    /// Offset to the wider sheet for the main search. Settings has no switch.
    pub scope: Option<f32>,
    pub bar: &'static str,
    pub input: &'static str,
    pub clear: &'static str,
    pub shortcut: &'static str,
    pub hint: &'static str,
    pub open: bool,
}

const LEADING: f32 = 10.;
const ICON: f32 = 20.;
const ICON_GAP: f32 = 8.;
const TRAILING: f32 = 12.;
const KEY_GAP: f32 = 6.;

#[derive(Clone, Copy)]
struct Scope {
    words: [&'static str; 2],
    width: f32,
    short: f32,
}

impl Scope {
    fn measure(s: &State) -> Self {
        let words = [tr!("All videos"), tr!("Music")];
        let cache = &s.search.surface.scope;
        if let Some(scope) = cache.get().filter(|v| v.words == words) {
            return scope;
        }
        let measure = |word| crate::controls::measured(word, 14., 500.);
        let scope = Self {
            words,
            width: crate::controls::measured(words[0], 12., 600.).ceil() + 38.,
            short: measure(words[0]).max(measure(words[1])) + 6.,
        };
        cache.set(Some(scope));
        scope
    }

    fn minimum(self) -> f32 {
        LEADING + ICON + ICON_GAP + self.short + self.width + 12.
    }

    fn button(self, s: &State, sheet: bool) -> El {
        let label = s.tr("Search all of YouTube for videos");
        let look = &s.look;
        let on = s.search.videos;
        let still = s.wheel.reduced.get();
        let width = if sheet {
            (crate::controls::measured(&label, 12., 600.) + 42.)
                .max(self.width)
                .min(290.)
        } else {
            self.width
        };
        let face = |active, ink, fill| {
            let text = if sheet { &label } else { self.words[0] };
            let face = row()
                .size(width, 26.)
                .absolute(0., 3.)
                .center()
                .gap(4.)
                .radius(8.)
                .fill(fill)
                .border(1., Color::TRANSPARENT)
                .group_border(look.ink3)
                .child(Glyph::Globe.el(if sheet { 18. } else { 16. }, ink))
                .child(say(text, Type::Label, ink).min_w(0.))
                .a11y_hidden()
                .opacity(f32::from(active));
            if still {
                face
            } else {
                motion::moves("mark", face).opacity_motion(motion::TURN)
            }
        };
        let mut button = parts::target(look, Say::new("search-scope", &label), true)
            .size(width, 32.)
            .radius(9.)
            .role("switch")
            .checked(on)
            .help(s.theme.tooltip(&label))
            .hover_group_pointer()
            .keyboard_focus_only()
            .preserve_focus_on_press(true)
            .on_focus_change(|s: &mut State, focused, _| s.search.switch_focused = focused)
            .on_key_preview(|s: &mut State, event, tx| {
                // Space belongs to the switch here, before the playback shortcut.
                if !event.mods.is_empty() || !matches!(&event.key, Key::Text(k) if k == " ") {
                    return false;
                }
                if !tx.key_repeat() {
                    super::toggle(s, tx);
                }
                true
            })
            .on_press(super::toggle)
            .child(face(!on, look.ink2, look.tone))
            .child(face(on, look.on_solid, look.solid));
        if !still {
            let hover = motion::fade(motion::HOVER);
            button = button.hover_motion(hover, hover);
        }
        button
    }
}

/// Measure the translated hints only when the field or language changes.
/// Include the space the editor puts before the first letter.
#[derive(Clone, Copy)]
struct Hints {
    words: [&'static str; 3],
    long: f32,
    short: f32,
    caps: f32,
}

impl SearchBox {
    fn hints(&self, s: &State, width: f32, compact: bool) -> (&'static str, Option<f32>) {
        let short = if compact && s.search.videos {
            tr!("Videos")
        } else if compact || self.scope.is_none() {
            tr!("Search")
        } else if s.search.videos {
            tr!("All videos")
        } else {
            tr!("Music")
        };
        let words = [self.hint, short, self.shortcut];
        let cache = &s.search.surface.hints;
        let sizes = cache.get().filter(|h| h.words == words).unwrap_or_else(|| {
            let measure = |text| crate::controls::measured(&format!(" {text}"), 14., 500.);
            let sizes = Hints {
                words,
                long: measure(self.hint),
                short: measure(short),
                caps: keys::width(self.shortcut, Type::Label).max(50.),
            };
            cache.set(Some(sizes));
            sizes
        });
        let room = width - (LEADING + ICON + ICON_GAP + TRAILING);
        if compact {
            return (if room >= sizes.short { short } else { "" }, None);
        }
        let needed = if self.scope.is_some() {
            sizes.long
        } else {
            sizes.short
        };
        let cap = (room >= needed + KEY_GAP + sizes.caps).then_some(sizes.caps);
        let room = room - cap.map_or(0., |c| c + KEY_GAP);
        let hint = if room >= sizes.long {
            self.hint
        } else if room >= sizes.short {
            short
        } else {
            ""
        };
        (hint, cap)
    }
}

pub(crate) fn search_box(
    s: &State,
    width: f32,
    edit: &TextEdit,
    keys: SearchBox,
    clear: fn(&mut State, &mut Tx),
    configure: impl FnOnce(El) -> El,
) -> El {
    let open = keys.open;
    let (colors, fill) = field_colors(&s.theme, &s.look, open);
    let t = &colors;
    let scope = keys.scope.map(|_| Scope::measure(s));
    let compact = scope.is_some_and(|v| width < v.minimum());
    let reserve = scope.filter(|_| !compact).map_or(0., |v| v.width + 6.);
    let (hint, cap) = keys.hints(s, width - reserve, compact);
    let input = text_field(t, edit, 500., hint)
        .key(keys.input)
        .max_len(2048);
    let edge = if t.high_contrast {
        t.border
    } else {
        t.overlay(0.122, 0.102)
    };
    let hover = if t.high_contrast {
        t.text
    } else {
        t.overlay(0.251, 0.22)
    };
    let response = motion::fade(motion::HOVER);
    let corners = if open { [14., 14., 0., 0.] } else { [11.; 4] };
    let mut rim = el()
        .absolute(0., 0.)
        .size(width, 36.)
        .corners(corners)
        .border(1., edge);
    let mut icon = Icon::Search.element(ICON, quiet(t));
    if edit.focused {
        if t.high_contrast {
            rim = rim.border(1.5, t.accent);
        } else if !open {
            rim = rim.border(1., t.dim);
        }
        icon = icon.color(t.text);
    } else if !t.hover_held {
        rim = rim.group_border(hover);
        icon = icon.group_color(t.dim);
    }
    if compact && s.search.videos {
        icon = row()
            .size(ICON, ICON)
            .center()
            .radius(6.)
            .fill(s.look.solid)
            .child(Glyph::Globe.el(16., s.look.on_solid))
            .a11y_hidden()
            .inert();
    }
    // Keep the hint in place on focus. In a narrow field only the typed
    // text and Clear need the icon's space.
    let small = width < 100.;
    let show_icon = !small || edit.text.is_empty();
    // Only the resting query fades. Keep the same input mounted for
    // focusing, selection, and Rune's own horizontal caret scrolling.
    let mut field = row().grow(1.).min_w(0.).child(configure(input));
    let trailing = if scope.is_some() && !compact {
        reserve + 38.
    } else if small {
        34.
    } else {
        44.
    };
    if !edit.focused && !edit.text.is_empty() {
        let start = LEADING + if show_icon { ICON + ICON_GAP } else { 0. };
        let room = (width - start - trailing).max(0.);
        if crate::controls::measured(&edit.text, 14., 500.) > room {
            field = field.clip_fade(0., 0., 12_f32.min(room * 0.5), 0.);
        }
    }
    let mut bar = row()
        .key(keys.bar)
        .size(width, 36.)
        .min_w(0.)
        .pl(LEADING)
        .gap(ICON_GAP)
        .corners(corners)
        .center_y()
        .fill(fill)
        .hover_group_pointer()
        .hover_motion(response, response)
        .cursor(Cursor::Text)
        .preserve_focus_on_press(true)
        .on_press(move |_: &mut State, tx: &mut Tx| tx.focus(keys.input, false))
        .role("group")
        .focusable(false)
        .children((!open).then_some(rim))
        .children(show_icon.then_some(icon))
        .child(field);
    if t.high_contrast && !open {
        bar = bar.focus_visible_within_ring(2., 0., s.look.ink);
    }
    if let Some(scope) = scope
        && (!compact || visible(s))
    {
        let (x, y) = if compact {
            (keys.scope.unwrap_or_default() + PAD, FIELD + PAD)
        } else {
            let after = if !edit.text.is_empty() {
                40.
            } else if !edit.focused {
                cap.map_or(6., |w| w + TRAILING + KEY_GAP)
            } else {
                6.
            };
            (width - scope.width - after, 2.)
        };
        bar = bar.child(scope.button(s, compact).absolute(x, y));
    }
    // When the switch moves into this space, a departing shortcut or
    // Clear button must not be painted over its new label.
    let end = |item| {
        if scope.is_some() {
            motion::still(item)
        } else {
            motion::clear(item)
        }
    };
    if !edit.text.is_empty() {
        let label = s.tr("Clear search");
        let base = target(t, keys.clear, &label);
        let button = face(t, base, 16., 0.96, (t.hover, t.pressed()))
            .absolute(width - 36., 2.)
            .size(32., 32.)
            .keyboard_focus_only()
            .preserve_focus_on_press(true)
            .on_press(clear)
            .help(t.tooltip(&label))
            .child(Icon::Close.element(18., t.dim).group_color(t.text));
        bar = bar.child(end(button));
    } else if !edit.focused
        && let Some(cap) = cap
    {
        let version = (keys.shortcut, t.dim, s.look.tone, s.look.hair, s.look.edge);
        let caps = rune::memo("search-caps", version, || {
            keys::caps(&s.look, keys.shortcut, Type::Label, t.dim)
                .a11y_hidden()
                .w(cap)
        });
        let hint = el()
            .key("search-shortcut")
            .absolute(width - cap - TRAILING, 7.)
            .w(cap)
            .child(caps);
        return bar.pr(reserve + cap + TRAILING + KEY_GAP).child(end(hint));
    }
    if !edit.text.is_empty() {
        bar.pr(trailing)
    } else if scope.is_some() && !compact {
        bar.pr(reserve + 6.)
    } else if small {
        bar.pr(4.)
    } else if cap.is_none() {
        bar.pr(TRAILING)
    } else {
        bar.pr(44.)
    }
}

pub(crate) fn visible(s: &State) -> bool {
    let search = &s.search;
    (search.edit.focused || search.switch_focused)
        && ((search.count() > 0 && current(s)) || search.sheet_open && search.surface.in_sheet())
}

fn list_key(s: &State) -> String {
    format!("suggestions-{}", s.search.revision)
}

fn row_key(s: &State, index: usize) -> String {
    format!("suggestion-{}-{index}", s.search.revision)
}

/// Enter comes from the field, even when it takes a row of the list.
pub(super) fn submit_choice(s: &mut State, index: usize, tx: &mut Tx) {
    if list_height(&s.search) <= s.search.surface.height.get() {
        return pick(s, index, tx);
    }
    let list = list_key(s);
    crate::ui::parts::menu::when_visible(tx, list, row_key(s, index), false, move |s, tx| {
        if let Some(s) = s.cast::<State>() {
            pick(s, index, tx);
        }
    });
}

fn option(s: &State, index: usize, label: &str, height: f32) -> El {
    let t = &s.theme;
    let revision = s.search.revision;
    target(t, &row_key(s, index), label)
        .w_full()
        .h(height)
        .px(space::ROW_REACH)
        .gap(12.)
        .radius(radius::ROW)
        .press_fill(t.pressed())
        .hover_group()
        .role("option")
        .a11y_selected(s.search.active() == Some(index))
        .tab_index(-1)
        .keyboard_focus_only()
        .preserve_focus_on_press(true)
        // Merely replacing rows under a stationary pointer must not steal Enter.
        .on_pointer_move_local(move |s: &mut State, _, tx| {
            if revision == s.search.revision && !s.wheel.held() && s.search.selected != Some(index)
            {
                s.search.selected = Some(index);
            } else {
                tx.live_only();
            }
        })
        .on_hover_change(move |s: &mut State, inside, _| {
            if !inside && revision == s.search.revision && s.search.selected == Some(index) {
                s.search.selected = None;
            }
        })
        .on_press(move |s: &mut State, tx: &mut Tx| {
            if revision == s.search.revision {
                pick(s, index, tx);
            }
        })
}

fn icon(s: &State, glyph: Icon) -> El {
    row()
        .size(40., QUERY)
        .center()
        .child(glyph.element(18., s.look.ink3))
}

fn result_title(s: &State, name: &str) -> El {
    title(&s.theme, name, 14.)
        .font(
            TextStyle::new(14., 600.)
                .family(Family::Named("Manrope"))
                .lh(20.),
        )
        .color(s.look.ink)
        .help_when_truncated(name)
}

fn result(s: &State, index: usize, slot: usize) -> El {
    let t = &s.theme;
    let r = &s.search.shown.results[slot];
    let (name, image) = match &r.item {
        HomeItem::Track(track) => (track.display_title(), s.cover(track, 40.)),
        HomeItem::Album(a) => (
            a.title.as_str().into(),
            s.image(a.thumbnail.as_deref(), 40.),
        ),
        HomeItem::Artist(a) => (
            a.name.as_str().into(),
            s.artist(a.thumbnail.as_deref(), 40.),
        ),
        HomeItem::Playlist(p) => (
            crate::browse::list_name(&p.id, &p.title),
            s.image(p.thumbnail.as_deref(), 40.),
        ),
    };
    let subtitle = super::result_subtitle(r);
    let label = if subtitle.is_empty() {
        name.to_string()
    } else {
        format!("{name}, {subtitle}")
    };
    let mut details = col()
        .grow(1.)
        .min_w(0.)
        .child(result_title(s, &name).w_full());
    if !subtitle.is_empty() {
        details = details.child(
            say(&plain(&subtitle), Type::SecondLine, s.look.ink2)
                .w_full()
                .help_when_truncated(subtitle),
        );
    }
    let revision = s.search.revision;
    let key = format!("suggestion-play-{revision}-{slot}");
    let play = s.tr("Play {}").replace("{}", &name);
    let corner = if matches!(r.item, HomeItem::Artist(_)) {
        20.
    } else {
        radius::cover(40.)
    };
    let mut button = target(t, &key, &play)
        .size(40., 40.)
        .radius(corner)
        .preserve_focus_on_press(true)
        .keyboard_focus_only()
        .on_press(move |s: &mut State, tx: &mut Tx| {
            if s.search.revision == revision {
                super::play(s, slot, tx);
            }
        });
    if slot == 0 {
        button = button.help(t.tooltip(&s.tr("Ctrl+Enter")));
    }
    let over = el()
        .absolute(0., 0.)
        .size(40., 40.)
        .radius(corner)
        .fill(Color::BLACK.alpha(0.55))
        .center()
        .child(Icon::Play.element(18., Color::WHITE))
        .group_opacity(f32::from(s.search.active() == Some(index)), 1.);
    option(s, index, &label, RESULT)
        .child(button.child(image).child(over))
        .child(details)
}

fn completion(s: &State, i: usize, index: usize) -> El {
    let t = &s.theme;
    let q = &s.search.shown.queries[i];
    let glyph = if q.history {
        Icon::History
    } else {
        Icon::Search
    };
    let mut text = body(t, &q.text)
        .color(s.look.ink)
        .min_w(0.)
        .grow(1.)
        .help_when_truncated(&q.text);
    if q.typed > 0
        && q.typed < q.text.len()
        && q.text.is_char_boundary(q.typed)
        && plain(&q.text) == q.text
    {
        text = text.color(s.look.ink3).spans(vec![
            Span::new(q.typed, q.text.len()).bold().color(s.look.ink),
        ]);
    }
    let mut item = option(s, index, &q.text, QUERY)
        .child(icon(s, glyph))
        .child(text);
    if s.search.edit.text.is_empty() {
        let revision = s.search.revision;
        let label = s.tr("Remove {} from searches").replace("{}", &q.text);
        item = item.child(
            hit(t, &format!("forget-{revision}-{i}"), &label)
                .size(28., 28.)
                .group_opacity(f32::from(s.search.active() == Some(index)), 1.)
                .center()
                .keyboard_focus_only()
                .preserve_focus_on_press(true)
                .on_press(move |s: &mut State| {
                    if s.search.revision == revision {
                        s.search.forget(i);
                    }
                })
                .child(Icon::Close.element(16., s.look.ink)),
        );
    }
    item
}

fn status(search: &super::Search) -> bool {
    !search.videos && (search.unavailable || search.count() == 1 && search.all().is_some())
}

pub(super) fn list_height(search: &super::Search) -> f32 {
    let results = search.shown.results.len() + search.settings.len();
    let headings = usize::from(results > 0) + usize::from(!search.shown.queries.is_empty());
    PAD * 2.
        + if search.surface.in_sheet() { QUERY } else { 0. }
        + HEADING * headings as f32
        + RESULT * results as f32
        + QUERY * (search.count() - results + usize::from(status(search))) as f32
}

fn heading(s: &State, label: &str) -> El {
    row().h(HEADING).px(space::ROW_REACH).center_y().child(
        say(label, Type::Label, s.look.ink3)
            .grow(1.)
            .role("heading")
            .label(label),
    )
}

fn entries(s: &State, width: f32, panel_height: f32) -> El {
    let t = &s.theme;
    let search = &s.search;
    let music = &search.shown;
    let surface = &search.surface;
    let recent = search.shown_for.is_empty();
    let reduced = s.wheel.reduced.get();
    let items = scroll(&list_key(s))
        .role("listbox")
        .label(s.tr("Search suggestions"))
        .preserve_focus_on_press(true);
    let first = usize::from(!recent);
    let settings = first + music.results.len();
    let queries = settings + search.settings.len();
    let mut rows = Vec::with_capacity(search.count() + 2);
    let mut height = 0.;
    let mut mark = None;
    for i in 0..search.count() {
        if i == first && i < queries {
            rows.push(heading(s, &s.tr("Top results")));
            height += HEADING;
        }
        if i == queries {
            let group = if recent {
                let revision = search.revision;
                heading(s, &s.tr("Recent searches")).child(
                    hit(t, "search-clear-history", &s.tr("Clear"))
                        .preserve_focus_on_press(true)
                        .keyboard_focus_only()
                        .px(8.)
                        .h(30.)
                        .child(say(&s.tr("Clear"), Type::Label, s.look.ink2))
                        .on_press(move |s: &mut State| {
                            if revision == s.search.revision {
                                s.search.recents().clear();
                                dismiss(s);
                            }
                        }),
                )
            } else {
                heading(
                    s,
                    &if search.videos {
                        s.tr("Recent searches")
                    } else {
                        s.tr("Suggestions")
                    },
                )
            };
            rows.push(group);
            height += HEADING;
        }
        let h = if (first..queries).contains(&i) {
            RESULT
        } else {
            QUERY
        };
        let mut item = if i < first {
            let query = plain(search.edit.text.trim());
            let label = if search.videos {
                s.tr("Search for “{}” on YouTube")
            } else {
                s.tr("Search for “{}”")
            }
            .replace("{}", &query);
            let mut line = body(t, &label)
                .color(s.look.ink)
                .grow(1.)
                .min_w(0.)
                .help_when_truncated(&label);
            if let Some(at) = label.rfind(query.as_ref()) {
                line = line.spans(vec![Span::new(at, at + query.len()).bold()]);
            }
            option(s, i, &label, h)
                .child(icon(s, Icon::Search))
                .child(line)
        } else if i < settings {
            result(s, i, i - first)
        } else if i < queries {
            let name = &search.settings[i - settings];
            option(s, i, name, h)
                .child(icon(s, Icon::Settings))
                .child(result_title(s, name).grow(1.).min_w(0.))
        } else {
            completion(s, i - queries, i)
        };
        if search.active() == Some(i) {
            let mut ground = el()
                .key("search-selection")
                .absolute(0., 0.)
                .w_full()
                .h(h)
                .offset(0., height)
                .radius(9.)
                .fill(t.overlay(0.085, 0.055));
            if let Some(edge) = s.look.edge {
                ground = ground.border(1., edge);
            }
            mark = Some(if reduced {
                ground
            } else {
                motion::moves(
                    "search-selection",
                    ground.offset_motion(Spring::from_omega_zeta(motion::speed::MARK, 1.)),
                )
            });
            if !recent {
                let action = if i < first || width < 360. {
                    s.tr("Enter")
                } else if i >= queries {
                    s.tr("Search")
                } else if i < settings
                    && matches!(music.results[i - first].item, HomeItem::Track(_))
                {
                    s.tr("Play")
                } else {
                    s.tr("Open")
                };
                item = item.child(
                    keys::enter(&s.look, say(&action, Type::Label, s.look.ink2), false)
                        .a11y_hidden(),
                );
            }
        }
        if !reduced {
            let start = height + PAD;
            let ink = surface.ink.live(&surface.reveal.value(), move |&p| {
                if p >= 1. {
                    1.
                } else {
                    ((p * panel_height - start) / 14.).clamp(0.002, 1.)
                }
            });
            item = item.live_opacity(&ink);
        }
        rows.push(item);
        height += h;
    }
    if status(search) {
        let status = if search.unavailable {
            s.tr("Suggestions unavailable")
        } else if search.pending {
            s.tr("Searching…")
        } else {
            s.tr("No suggestions found")
        };
        let line = muted(t, &status).color(s.look.ink2);
        let line = if search.pending {
            motion::waiting(line.key("suggestions-wait"))
        } else {
            line
        };
        rows.push(row().h(QUERY).center_y().px(space::ROW_REACH).child(line));
    }
    crate::ui::parts::menu::guarded(items.children(mark).children(rows))
}

fn overlay(s: &State, width: f32, room: f32) -> Option<El> {
    let open = visible(s);
    let surface = &s.search.surface;
    if !open && !surface.reveal.moving() {
        return None;
    }
    surface.ink.clear();
    let height = surface.fit(
        if open {
            list_height(&s.search)
        } else {
            surface.height.get()
        },
        room,
    );
    let panel = col()
        .key("search-panel")
        .size(width, FIELD + height)
        .radius(radius::SURFACE)
        .clip_rounded(radius::SURFACE);
    let fill = if s.theme.themed || !s.theme.dark {
        s.look.float
    } else {
        s.look.field
    };
    let panel = s.look.pop().paint(panel.fill(fill));
    let panel = crate::frosted::Surface::Menu.apply(s, panel);
    let mut panel = crate::frosted::late(s, panel);
    let reduced = s.wheel.reduced.get();
    if !reduced {
        // Only the part under the field grows. Even the first and last frame
        // draw the entire editor on the very same sheet as the answers.
        let tall = surface.ink.live(&surface.reveal.value(), move |&p| {
            (FIELD + height * p) / (FIELD + height)
        });
        panel = motion::moves("search-panel", panel.origin(0.5, 0.).live_h_frac(&tall))
            .frame_motion(Spring::from_omega_zeta(motion::speed::MOVE, 1.));
    }
    if !open {
        return Some(panel.inert().a11y_hidden());
    }
    // Keep a stable child under the transition. A new scroll key on each
    // reply must not leave the old list animating out of the retained view.
    let rows = col()
        .key("search-answers")
        .absolute(0., FIELD)
        .size(width, height)
        .preserve_focus_on_press(true)
        .hit()
        .on_wheel(|_: &mut State, _, _| true)
        .child(
            col()
                .w_full()
                .h_full()
                .padding(PAD)
                .children(surface.in_sheet().then(|| el().h(QUERY)))
                .child(entries(s, width, height)),
        );
    let rows = if reduced {
        rows
    } else {
        motion::unfold(rows, Transition::reveal(Edge::Top), false).transition_motion(
            Spring::from_omega_zeta(motion::speed::REVEAL, 1.),
            Spring::from_omega_zeta(motion::speed::CLOSE, 1.),
        )
    };
    Some(panel.child(rows))
}

#[cfg(all(test, feature = "probe", any(windows, target_os = "linux")))]
#[test]
fn alt_arrows_move_by_word_in_page_fields() {
    use crate::Page;
    use crate::browse::tests::{still, type_key};
    use rune::Mods;
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (page, field) in [
        ("home", "search"),
        ("settings/playback", "preferences-search"),
        ("playlist", "browse-find"),
    ] {
        let mut s = crate::probe::start(page, true).unwrap();
        if field == "search" {
            s.navigate(Page::Explore);
        }
        let before = s.page;
        let mut rt = still(s, (1280., 800.));
        if field == "browse-find" {
            type_key(&mut rt, Key::Command('f'), crate::probe::PRIMARY);
        } else {
            rt.click(field);
        }
        rt.frame(0.1);
        assert_eq!(rt.presented_focus_key(), Some(field));
        type_key(&mut rt, Key::Left, Mods::ALT);
        assert_eq!(rt.state.page, before);
        type_key(&mut rt, Key::Text("one two".into()), Mods::NONE);
        type_key(&mut rt, Key::Left, Mods::ALT);
        type_key(&mut rt, Key::Right, Mods::ALT);
        type_key(&mut rt, Key::Text(" three".into()), Mods::NONE);
        type_key(&mut rt, Key::Left, Mods::ALT);
        type_key(&mut rt, Key::Text("X".into()), Mods::NONE);
        let input = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(field) && !e.exiting)
            .unwrap();
        assert_eq!(input.text.as_deref(), Some("one two Xthree"), "{field}");
        assert_eq!(rt.state.page, before);
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn opening_a_page_and_moving_focus_do_not_open_recent_searches() {
    use crate::browse::tests::{still, wait_for};
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let results = [480., 1280.].map(|width| {
        [("explore", "tab-moods"), ("search", "search-albums")].map(|(page, tab)| {
            let mut s = crate::probe::start(page, true).unwrap();
            assert!(super::bind(&mut s));
            s.search.remember("Rock");
            let mut rt = still(s, (width, 700.));
            rt.click(tab);
            let card = if page == "search" {
                format!("{}-0-0", rt.state.browse.prepare_version().0)
            } else {
                "mood-0-0".to_owned()
            };
            wait_for(&mut rt, &card, |rt| rt.find(&card).is_some());
            rt.frame(0.1);
            let (x, y) = rt.find(&card).unwrap();
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.1);
            rt.frame(0.1);
            assert!(
                matches!(rt.state.home.tab, crate::home::Tab::Mood(_))
                    || rt.state.page == crate::Page::List
            );
            let opened = visible(&rt.state);
            rt.update(|_, tx| tx.focus("search", false));
            rt.frame(0.1);
            assert_eq!(rt.presented_focus_key(), Some("search"));
            let focused = visible(&rt.state);
            rt.click("search");
            rt.frame(0.1);
            assert!(visible(&rt.state), "pressing the field opens history");
            rt.update(|s, _| s.navigate(crate::Page::Home));
            rt.frame(0.1);
            assert!(!visible(&rt.state));
            (opened, focused)
        })
    });
    assert_eq!(results, [[(false, false); 2]; 2]);
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn pointer_and_arrows_share_one_suggestion_without_taking_text_focus() {
    use rune::tooling::HeadlessScopeGuard;
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("home", true).unwrap();
    assert!(super::bind(&mut s));
    s.search.remember("old");
    s.search.remember("first");
    s.search.remember("second");
    let mut rt = crate::browse::tests::window(s, (1100., 760.));
    let [x, y, ..] = rt.presented("search-focus").unwrap().0;
    rt.pointer_down(x + 26., y + 18.);
    rt.pointer_up(x + 26., y + 18.);
    for _ in 0..15 {
        rt.frame(1. / 60.);
    }
    assert_eq!(rt.presented_focus_key(), Some("search"));
    rt.key(Key::Up.into());
    rt.key_up(Key::Up.into());
    rt.key(Key::Delete.into());
    rt.key_up(Key::Delete.into());
    rt.frame(0.);
    assert_eq!(rt.state.search.recent, ["second", "first"]);
    let (x, y) = rt.find(&row_key(&rt.state, 0)).unwrap();
    rt.pointer_move(x, y);
    rt.frame(0.);
    assert_eq!(rt.state.search.selected, Some(0));
    rt.key(Key::Down.into());
    rt.key_up(Key::Down.into());
    rt.frame(0.);
    rt.pointer_leave();
    rt.frame(0.);
    assert_eq!(rt.state.search.selected, Some(1));
    assert_eq!(rt.presented_focus_key(), Some("search"));
    // A reply from a playlist edit can arrive while a choice is highlighted.
    rt.update(|s, _| {
        s.browse.saves.edit("elsewhere", Some("Changed"));
        super::playlists_changed(s);
    });
    rt.frame(0.);
    rt.key(Key::Enter.into());
    rt.key_up(Key::Enter.into());
    rt.frame(0.);
    assert_eq!(crate::browse::query(&rt.state), Some("first"));
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn enter_reveals_a_suggestion_scrolled_away_from_the_field() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-home", true).unwrap();
    assert!(super::bind(&mut s));
    let mut rt = crate::browse::tests::still(s, (1045., 419.));
    rt.click("search");
    rt.key(Key::Text("song".into()).into());
    rt.frame(0.);
    rt.update(|s, _| {
        s.search.cancel();
        let queries = (0..10)
            .map(|i| featherplay_ytm::QuerySuggestion {
                text: format!("song {i}"),
                typed: 4,
                history: false,
            })
            .collect();
        s.search.show(
            featherplay_ytm::SearchSuggestions {
                queries,
                results: vec![],
            },
            vec![],
            true,
        );
    });
    rt.frame(0.);
    crate::probe::press(&mut rt, Key::Down);
    let list = format!("suggestions-{}", rt.state.search.revision);
    let [x, y, w, h] = rt.presented(&list).unwrap().0;
    let first = row_key(&rt.state, 1);
    rt.wheel(x + w * 0.5, y + h * 0.5, -800.);
    for _ in 0..30 {
        rt.frame(0.02);
    }
    let row = rt.presented(&first).unwrap().0;
    assert!(row[1] + row[3] <= y, "first {row:?} in {y} + {h}");
    assert_eq!(rt.state.search.selected, Some(1));
    crate::probe::press(&mut rt, Key::Enter);
    assert_eq!(rt.presented_focus_key(), Some("search"));
    assert!(rt.presented(&first).unwrap().0[1] >= y);
    crate::probe::press(&mut rt, Key::Enter);
    assert_eq!(crate::browse::query(&rt.state), Some("song 0"));
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_setting_that_the_search_offers_opens_at_its_row() {
    use crate::Page;
    use featherplay_store::ReduceMotion;
    use featherplay_ytm::SearchSuggestions;
    use rune::tooling::HeadlessScopeGuard;
    let _scope = HeadlessScopeGuard::enter();
    for reduce_motion in [ReduceMotion::On, ReduceMotion::Off] {
        for (typed, name, by_key) in [
            ("text size", "Text size", true),
            ("romanize", "Romanize", false),
            ("discord links", "Links", true),
            ("draw with", "Draw with", false),
        ] {
            let mut s = crate::probe::start("home", true).unwrap();
            s.settings.reduce_motion = reduce_motion;
            assert!(super::bind(&mut s));
            let mut rt = crate::browse::tests::window(s, (1100., 760.));
            rt.click("search");
            rt.key(Key::Text(typed.into()).into());
            rt.frame(0.);
            rt.update(|s, _| {
                // The answer to the typing itself comes at its own time, and would
                // change the rows between a look at them and the click.
                s.search.generation = s.search.generation.wrapping_add(1);
                super::show(s, SearchSuggestions::default());
            });
            rt.frame(0.);
            assert_eq!(rt.state.search.settings.first().unwrap(), name, "{typed}");
            if by_key {
                for key in [Key::Down, Key::Enter] {
                    rt.key(key.clone().into());
                    rt.key_up(key.into());
                    rt.frame(0.);
                }
            } else {
                // The opening sheet clips pointer hits until it reaches this row.
                for _ in 0..8 {
                    rt.frame(1. / 60.);
                }
                rt.click(&row_key(&rt.state, 1));
            }
            for _ in 0..60 {
                rt.frame(1. / 60.);
            }
            assert_eq!(rt.state.page, Page::Settings);
            assert_eq!(crate::preferences::marked(&rt.state), Some(name));
            let at = rt.presented_focus_key().unwrap_or_default().to_owned();
            // With Discord's status off, its row says why Links has no switch to use.
            let control = match name {
                "Links" => "pref-row-Links".to_owned(),
                _ => format!("pref-{name}"),
            };
            assert!(at.starts_with(&control), "{name}: {at}");
            let [_, y, _, h] = rt.presented(&format!("pref-row-{name}")).unwrap().0;
            assert!(y > 100. && y + h < 660., "{name} is at {y}");
        }
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn the_suggestion_and_its_spoken_name_use_the_same_language() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-home", true).unwrap();
    assert!(featherplay_core::i18n::select("pt-BR"));
    assert!(super::bind(&mut s));
    let mut rt = crate::probe::reduced(s, (800., 640.));
    rt.click("search");
    rt.key(Key::Text("josh".into()).into());
    rt.frame(0.);
    rt.update(|s, _| {
        s.search.cancel();
        let rows = s
            .transport
            .catalog
            .fixtures()
            .unwrap()
            .search_suggestions("josh")
            .unwrap();
        super::show(s, rows);
    });
    rt.step_headless(0.1);
    assert!(visible(&rt.state));
    for line in ["Artista", "Música • Josh Woodward"] {
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some(line)),
            "{line}"
        );
        let spoken = format!(", {line}");
        assert!(
            rt.accessibility_tree()
                .nodes
                .iter()
                .any(|(_, node)| node.label().is_some_and(|label| label.ends_with(&spoken))),
            "{line} in the accessibility tree"
        );
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn typing_resets_enter_and_the_shortcut_plays_the_top_result() {
    use rune::{Mods, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("home", true).unwrap();
    assert!(super::bind(&mut s));
    let set = s.transport.catalog.fixtures().unwrap();
    let answer = set.search_suggestions("josh").unwrap();
    let super::Next::Fetch { ask, .. } = s.search.suggester.edited("josh") else {
        unreachable!()
    };
    s.search.suggester.answered(ask, "josh", answer);
    s.search.suggester.close();
    let mut rt = crate::browse::tests::window(s, (480., 600.));
    rt.update(super::focus);
    rt.frame(0.);
    rt.key(Key::Text("josh".into()).into());
    rt.frame(0.);
    assert!(rt.state.search.all().is_some());
    rt.key(Key::Up.into());
    rt.frame(0.);
    assert_ne!(rt.state.search.active(), rt.state.search.all());
    rt.key(Key::Text(" ".into()).into());
    rt.frame(0.);
    assert_eq!(rt.state.search.active(), rt.state.search.all());
    // A longer query has no answer yet. Never play the previous top hit.
    // Hold the request gate closed until the cached query is restored.
    rt.update(|s, _| {
        let _ = s.search.suggester.edited("josh p");
    });
    rt.key(Key::Text("z".into()).into());
    rt.frame(0.);
    assert!(!rt.state.search.shown.results.is_empty());
    let pending = rt.state.transport.catalog.request_play();
    let chord = KeyEvent {
        key: Key::Enter,
        mods: Mods::CMD,
    };
    rt.key(chord.clone());
    rt.key_up(chord.clone());
    rt.frame(0.);
    assert!(rt.state.transport.catalog.still_wanted(pending));
    assert!(rt.state.search.wants_play && rt.state.search.pending);
    rt.key(Key::Backspace.into());
    rt.frame(0.);
    assert!(!rt.state.search.wants_play);
    let before = rt.state.transport.catalog.request_play();
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: crate::probe::PRIMARY,
    });
    rt.frame(0.);
    assert!(!rt.state.transport.catalog.still_wanted(before));
    assert!(!visible(&rt.state));

    // The cover plays an artist without opening the artist page.
    rt.update(|s, tx| {
        super::focus(s, tx);
        let rows = s
            .transport
            .catalog
            .fixtures()
            .unwrap()
            .search_suggestions("josh")
            .unwrap();
        super::show(s, rows);
    });
    for _ in 0..8 {
        rt.frame(1. / 60.);
    }
    let before = rt.state.transport.catalog.request_play();
    rt.click_by_role("button", "Play Josh Woodward");
    assert!(!rt.state.transport.catalog.still_wanted(before));
    assert!(!visible(&rt.state));
    assert_eq!(rt.state.page, crate::Page::Home);

    // Hold each reply until after the shortcut, including the first key
    // without any prefix rows. Escape and loss of focus cancel the press.
    let early = |rt: &mut rune::Runtime<State>, query: &str| {
        rt.update(|s, tx| {
            s.search.edit.clear();
            super::focus(s, tx);
            let _ = s.search.suggester.edited("hold");
        });
        rt.frame(0.);
        rt.key(Key::Text(query.into()).into());
        rt.key(chord.clone());
        rt.key_up(chord.clone());
        rt.frame(0.);
        assert!(rt.state.search.wants_play);
    };
    early(&mut rt, "jo");
    rt.key(Key::Escape.into());
    rt.frame(0.);
    assert!(!rt.state.search.wants_play);
    early(&mut rt, "jo");
    rt.update(|_, tx| tx.blur());
    rt.frame(0.);
    assert!(!rt.state.search.wants_play);
    early(&mut rt, "jo");
    let before = rt.state.transport.catalog.request_play();
    rt.update(|s, _| {
        let rows = s
            .transport
            .catalog
            .fixtures()
            .unwrap()
            .search_suggestions("jo")
            .unwrap();
        super::show(s, rows);
    });
    rt.frame(0.);
    assert!(!rt.state.transport.catalog.still_wanted(before));
    early(&mut rt, "joshp");
    rt.update(|s, _| super::show(s, Default::default()));
    rt.frame(0.);
    assert_eq!(crate::browse::query(&rt.state), Some("joshp"));
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_shorter_answer_waits_for_typing_to_stop_then_rests() {
    use rune::{Env, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("home", true).unwrap();
    assert!(super::bind(&mut s));
    for q in ["one", "two", "three", "four", "five"] {
        s.search.remember(q);
    }
    let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), Env::new(true, 1.));
    rt.check_live_only(false);
    rt.set_paint_keep_copies(true);
    rt.frame(0.);
    rt.update(super::focus);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    loop {
        let moving = rt.frame(1. / 60.);
        if crate::art::perf_ready(&rt.state) && !moving && rt.wake_deadline().is_none() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "moving {moving} wake {:?}",
            rt.next_wake()
        );
        std::thread::park_timeout(std::time::Duration::from_millis(2));
    }
    assert!(rt.find("search-panel").is_some());
    let height = |rt: &rune::Runtime<State>| rt.presented("search-panel").unwrap().0[3];
    let tall = height(&rt);
    rt.update(|s, tx| {
        s.search.edit.text = "no matches".into();
        s.search.surface.typed(tx.clock());
        super::show(s, Default::default());
    });
    rt.frame(0.);
    let start = rt.stats.commits;
    for _ in 0..22 {
        rt.frame(1. / 60.);
    }
    assert_eq!(height(&rt), tall);
    assert_eq!(rt.stats.commits, start);
    for _ in 0..42 {
        rt.frame(1. / 60.);
    }
    assert!(height(&rt) < tall);
    assert_eq!(rt.stats.commits, start + 1);
    let count = (rt.stats.commits, rt.paint_count());
    for _ in 0..60 {
        assert!(!rt.frame(1. / 60.));
        assert_eq!(rt.frame_cache_counts().paint_misses, 0);
        assert_eq!((rt.stats.commits, rt.paint_count()), count);
        assert!(rt.wake_deadline().is_none());
    }
}

/// Answers known before, so each key shows its rows at once and nothing lands later.
/// Completions only: no covers on their way either.
#[cfg(all(test, feature = "probe"))]
fn answered() -> State {
    let mut s = crate::probe::start("home", true).unwrap();
    assert!(super::bind(&mut s));
    let set = s.transport.catalog.fixtures().unwrap();
    for query in ["j", "jo", "jos", "josh"] {
        let mut answer = set.search_suggestions("josh").unwrap();
        answer.results.clear();
        s.search.suggester.answered(0, query, answer);
    }
    s
}

/// Until the covers are there and nothing moves.
#[cfg(all(test, feature = "probe"))]
fn settle(rt: &mut rune::Runtime<State>) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    while !crate::art::perf_ready(&rt.state) || rt.animating() {
        assert!(std::time::Instant::now() < deadline, "covers never settled");
        std::thread::sleep(std::time::Duration::from_millis(2));
        rt.frame(1. / 60.);
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn video_search_switch_preserves_selection_and_local_suggestions() {
    use crate::browse::tests::{still, type_key, wait_for};
    use crate::probe::{PRIMARY, press};
    use featherplay_ytm::SearchFilter;
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    // The room for the field depends on the title bar: the Linux probe leaves the most,
    // macOS less, Windows the least.
    for (width, zoom, sheet) in [
        (1280., 100, false),
        (760., 100, false),
        (760., 150, cfg!(windows)),
        (480., 100, !cfg!(target_os = "linux")),
        (480., 150, true),
    ] {
        let mut s = crate::probe::start("home", true).unwrap();
        s.settings.zoom = zoom;
        let mut rt = still(s, (width, 600.));
        assert_eq!(
            rt.presented("search-scope").is_none(),
            sheet,
            "{width} at {zoom}%"
        );
        let check = |rt: &mut rune::Runtime<State>, on| {
            let tree = rt.accessibility_tree();
            let node = tree
                .nodes
                .iter()
                .find(|(_, n)| n.author_id() == Some("search-scope"))
                .unwrap();
            assert_eq!(
                format!("{:?}", node.1.toggled()),
                if on { "Some(True)" } else { "Some(False)" }
            );
            assert!(
                rt.find_by_role("switch", "Search all of YouTube for videos")
                    .is_ok()
            );
        };
        type_key(&mut rt, Key::Command('k'), PRIMARY);
        check(&mut rt, false);
        let container = if sheet {
            "search-answers"
        } else {
            "search-focus"
        };
        let [left, top, w, h] = rt.presented(container).unwrap().0;
        let [x, y, sw, sh] = rt.presented("search-scope").unwrap().0;
        assert!(
            x >= left && x + sw <= left + w && y >= top && y + sh <= top + h,
            "{width} at {zoom}%: switch at {x},{y} ({sw} by {sh}) outside {container} at {left},{top} ({w} by {h})"
        );
        press(&mut rt, Key::Tab);
        assert_eq!(
            rt.presented_focus_key(),
            Some("search-scope"),
            "width {width}, zoom {zoom}"
        );
        press(&mut rt, Key::Text(" ".into()));
        assert!(rt.state.search.videos);
        assert!(
            rt.take_announcements()
                .iter()
                .any(|(line, _)| line == "Search all of YouTube for videos")
        );
        assert_eq!(rt.state.page, crate::Page::Home);
        assert_eq!(rt.presented_focus_key(), Some("search"));
        press(&mut rt, Key::Text("clay".into()));
        check(&mut rt, true);
        let search = &rt.state.search;
        assert_eq!(search.count(), 1);
        assert!(search.requests.is_empty() && search.timer.is_none());
        let before = rt.state.transport.catalog.play_id();
        type_key(&mut rt, Key::Enter, PRIMARY);
        wait_for(&mut rt, "videos", |rt| !rt.state.browse.loading());
        rt.frame(0.);
        let lines = rt.take_announcements();
        assert!(
            lines.iter().any(|(line, _)| line == "3 videos found"),
            "{width} at {zoom}% announced {lines:?}"
        );
        assert_eq!(before, rt.state.transport.catalog.play_id());
        assert_eq!(
            crate::browse::search_filter(&rt.state),
            Some(SearchFilter::AllVideos)
        );
        assert!(rt.find("search-songs").is_none());
        type_key(&mut rt, Key::Command('k'), PRIMARY);
        press(&mut rt, Key::Text("la".into()));
        assert_eq!(rt.state.search.shown.queries[0].text, "clay");
        press(&mut rt, Key::Down);
        let picked = rt.state.search.selected.unwrap();
        rt.update(|s, _| super::playlists_changed(s));
        assert_eq!(rt.state.search.selected, Some(picked));
        press(&mut rt, Key::Escape);
        assert!(!visible(&rt.state));
        assert_eq!(rt.state.search.edit.text, "la");
        type_key(&mut rt, Key::Command('k'), PRIMARY);
        press(&mut rt, Key::Tab);
        press(&mut rt, Key::Enter);
        assert_eq!(
            crate::browse::search_filter(&rt.state),
            Some(SearchFilter::All)
        );
        let edit = &rt.state.search.edit;
        assert_eq!((edit.anchor, edit.focus), (0, 2));
        assert_eq!(rt.presented_focus_key(), Some("search"));
        press(&mut rt, Key::Escape);
        assert!(rt.state.search.edit.text.is_empty());
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn both_searches_fit_their_hints_without_moving_the_editor() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (page, bar, input, hint) in [
        (
            "still-home",
            "search-focus",
            "search",
            "Search songs, albums, artists",
        ),
        (
            "still-settings",
            "preferences-field",
            "preferences-search",
            "Search settings",
        ),
    ] {
        let s = crate::probe::start(page, true).unwrap();
        let mut rt = crate::browse::tests::still(s, (808., 720.));
        let mut previous: Option<f32> = None;
        for width in [808., 480., 640., 697., 698., 940., 1100., 1568., 807.] {
            rt.set_viewport((width, 720.), 1.);
            rt.step_headless(0.25);
            let [left, _, field, _] = rt.presented(bar).unwrap().0;
            let [x, _, _, _] = rt.presented(input).unwrap().0;
            if width == 698. {
                assert!((x - previous.unwrap()).abs() <= 1.);
            }
            previous = Some(x);
            let caps = rt.presented("search-shortcut").map(|(r, _)| r);
            let shortcut = if input == "search" {
                rt.state.tr("Ctrl K")
            } else {
                "Ctrl F".into()
            };
            let cap = keys::width(&shortcut, Type::Label).max(50.);
            let main = input == "search";
            let inline = main && field >= Scope::measure(&rt.state).minimum();
            let short = format!(" {}", rt.state.tr(if inline { "Music" } else { "Search" }));
            let long = format!(" {}", rt.state.tr(hint));
            let scope = rt.presented("search-scope").map(|(r, _)| r);
            assert_eq!(scope.is_some(), inline, "{page} at {width}");
            let reserve = scope.map_or(0., |[at, _, w, h]| {
                assert!(w >= 32. && h >= 32. && at >= left && at + w <= left + field);
                w + 6.
            });
            let needed = if main { &long } else { &short };
            let fits =
                field >= 38. + reserve + crate::controls::measured(needed, 14., 500.) + cap + 18.;
            assert_eq!(caps.is_some(), fits, "{page} at {width}, field {field}");
            let inset = 38.;
            assert_eq!(x - left, inset, "{page} at {width}");
            if let Some([at, _, w, _]) = caps {
                assert_eq!(left + field - at - w, 12.);
            }
            if input == "search"
                && width == 808.
                && let Some((caption, _)) = rt.presented("caption")
            {
                let [room, _, w, _] = rt.presented("room").unwrap().0;
                assert_eq!(left - room - w, caption[0] - left - field);
            }
            let room = field - inset - reserve - if fits { cap + 18. } else { 12. };
            let expected = if crate::controls::measured(&long, 14., 500.) <= room {
                long
            } else {
                short
            };
            let tree = rt.accessibility_tree();
            let editor = tree
                .nodes
                .iter()
                .find(|(_, n)| n.author_id() == Some(input))
                .unwrap();
            assert_eq!(
                editor.1.placeholder(),
                Some(expected.as_str()),
                "{page} at {width}"
            );
        }
        let focus = |rt: &mut rune::Runtime<State>| {
            let at = rt.presented(input).unwrap().0[0];
            rt.click(input);
            rt.frame(0.);
            assert_eq!(rt.presented_focus_key(), Some(input));
            assert_eq!(rt.presented(input).unwrap().0[0], at);
            at
        };
        let at = focus(&mut rt);
        crate::probe::press(&mut rt, Key::Text("x".into()));
        assert_eq!(rt.presented(input).unwrap().0[0], at);
        assert_eq!(rt.presented_focus_key(), Some(input));

        // Even when the switch moves to the sheet the editor must stay put.
        for width in [690., 480.] {
            let mut s = crate::probe::start(page, true).unwrap();
            s.settings.zoom = 150;
            focus(&mut crate::browse::tests::still(s, (width, 720.)));
        }
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn the_idle_search_shows_the_whole_translated_shortcut() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-home", true).unwrap();
    featherplay_core::i18n::select("qps-ploc");
    let shortcut = s.tr("Ctrl K");
    // Release builds omit the pseudolocale and exercise the English fallback.
    #[cfg(debug_assertions)]
    assert_eq!(shortcut, "[Ctrl K]");
    let rt = crate::browse::tests::still(s, (1100., 600.));
    let [left, _, field, _] = rt.presented("search-focus").unwrap().0;
    let [x, _, width, _] = rt.presented("search-shortcut").unwrap().0;
    assert!(
        width >= 14. + crate::controls::measured(&shortcut, 12., 600.),
        "{width}"
    );
    assert_eq!(x + width, left + field - 12.);
}

/// While the suggestions stay open, a key redraws the field and the
/// suggestions without a new view of the window, and both still follow it:
/// the text, the clear button, the first row and what a screen reader hears.
/// Emptying the field closes them through a whole view, as before.
#[cfg(all(test, feature = "probe"))]
#[test]
fn a_key_redraws_only_the_field_and_its_open_suggestions() {
    use rune::tooling::HeadlessScopeGuard;
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = crate::browse::tests::window(answered(), (1100., 760.));
    // A cover that lands later would build a view of its own.
    settle(&mut rt);
    rt.update(super::focus);
    rt.frame(0.);
    let press = |rt: &mut rune::Runtime<State>, key: Key| {
        rt.key(key.clone().into());
        rt.key_up(key.into());
        rt.frame(0.);
    };
    let follows = |rt: &rune::Runtime<State>, typed: &str| {
        assert!(visible(&rt.state), "{typed}");
        assert_eq!(rt.state.search.edit.text, typed);
        assert!(rt.find("search-clear").is_some(), "{typed}");
        let all = rt.state.tr("Search for “{}”").replace("{}", typed);
        assert!(rt.find_by_role("option", &all).is_ok(), "{typed}");
        let tree = rt.accessibility_tree();
        let heard = tree
            .nodes
            .iter()
            .find(|(_, node)| node.author_id() == Some("search"))
            .and_then(|(_, node)| node.value());
        assert_eq!(heard, Some(typed));
    };
    // In debug builds Rune checks a key that skipped the view against a whole
    // view, once a quarter second has passed since the last one, and warns if
    // the two differ.
    for (i, key) in ["j", "o", "s"].into_iter().enumerate() {
        std::thread::sleep(std::time::Duration::from_millis(300));
        press(&mut rt, Key::Text(key.into()));
        follows(&rt, &"jos"[..=i]);
    }
    assert_eq!(rt.live_only_warnings(), [] as [String; 0]);
    // Then count without that check.
    rt.check_live_only(false);
    for _ in 0..3 {
        press(&mut rt, Key::Backspace);
    }
    press(&mut rt, Key::Text("j".into()));
    follows(&rt, "j");
    for (key, typed) in [
        (Key::Text("o".into()), "jo"),
        (Key::Text("s".into()), "jos"),
        (Key::Text("h".into()), "josh"),
        (Key::Backspace, "jos"),
    ] {
        let (views, kept) = (rt.stats.rebuilds, rt.retained_stats());
        press(&mut rt, key);
        follows(&rt, typed);
        let now = rt.retained_stats();
        assert_eq!(rt.stats.rebuilds, views, "{typed} built a new view");
        assert_eq!(now.splices, kept.splices + 1, "{typed}");
        assert_eq!(
            now.fallbacks, kept.fallbacks,
            "{typed}: {:?}",
            now.last_fallback
        );
    }
    // A key after an arrow takes the choice from the field and the row alike,
    // and the suggestions are counted aloud once the typing rests.
    let chosen = |rt: &rune::Runtime<State>| {
        let tree = rt.accessibility_tree();
        let field = tree.nodes.iter();
        let mut field = field.filter(|(_, node)| node.author_id() == Some("search"));
        field.next().unwrap().1.active_descendant().is_some()
    };
    press(&mut rt, Key::Down);
    assert!(chosen(&rt));
    rt.take_announcements();
    let views = rt.stats.rebuilds;
    press(&mut rt, Key::Text("h".into()));
    follows(&rt, "josh");
    assert!(!chosen(&rt));
    assert_eq!(rt.stats.rebuilds, views, "a key after an arrow");
    for _ in 0..60 {
        rt.frame(1. / 60.);
    }
    assert_eq!(rt.take_announcements().len(), 1);
    press(&mut rt, Key::Backspace);
    follows(&rt, "jos");
    // A whole view now builds exactly what the kept parts show.
    let shown = |rt: &rune::Runtime<State>| {
        let mut all: Vec<_> = rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting)
            .map(|e| (e.path, e.role, e.label, e.text, e.rect.map(f32::to_bits)))
            .collect();
        all.sort();
        all
    };
    let kept = shown(&rt);
    let views = rt.stats.rebuilds;
    rt.update(|_, _| {});
    rt.frame(0.);
    assert_eq!(rt.stats.rebuilds, views + 1);
    assert_eq!(shown(&rt), kept);
    // A composition takes whole views, and its text arrives in the end.
    rt.ime(rune::Ime::Preedit("h".into(), Some((1, 1)), Vec::new()));
    rt.frame(0.);
    assert!(rt.state.search.edit.is_composing());
    assert!(rt.stats.rebuilds > views + 1);
    rt.ime(rune::Ime::Commit("h".into()));
    rt.frame(0.);
    assert!(!rt.state.search.edit.is_composing());
    follows(&rt, "josh");
    press(&mut rt, Key::Backspace);
    follows(&rt, "jos");
    for _ in 0..3 {
        press(&mut rt, Key::Backspace);
    }
    for _ in 0..60 {
        rt.frame(1. / 60.);
    }
    assert!(rt.state.search.edit.text.is_empty());
    assert!(!visible(&rt.state));
    assert!(rt.find("search-panel").is_none());
    assert!(rt.find("search-clear").is_none());
    assert_eq!(rt.presented_focus_key(), Some("search"));
}

/// Fast typing while the suggestions open draws every frame as a whole view
/// per key would: the same places, fades and colours, at the same frames.
/// Answers are ready before each key, so nothing depends on the wall clock.
#[cfg(all(test, feature = "probe"))]
#[test]
fn kept_keys_draw_the_same_frames_as_whole_views() {
    use rune::{Env, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    let open = || {
        let mut rt =
            crate::shell::app(answered()).headless_runtime((1100., 760.), Env::new(true, 1.));
        rt.check_live_only(false);
        rt.frame(0.);
        rt.update(super::focus);
        // Covers load on the wall clock: let them all land, and every fade
        // they start finish, so both windows start from the same frame.
        settle(&mut rt);
        for _ in 0..30 {
            rt.frame(1. / 60.);
        }
        rt
    };
    let drawn = |rt: &rune::Runtime<State>| {
        let mut all: Vec<_> = rt
            .elements()
            .into_iter()
            .map(|e| {
                format!(
                    "{} {} {:?} {:?} {:?} {:?} {} {} {} {} {:?} {:?} {:?} {}",
                    e.path,
                    e.role,
                    e.label,
                    e.text,
                    e.rect,
                    e.target,
                    e.opacity,
                    e.layer_opacity,
                    e.scale,
                    e.radius,
                    e.fill,
                    e.border_color,
                    e.text_color,
                    e.exiting,
                )
            })
            .collect();
        all.sort();
        all
    };
    let same = |kept: &rune::Runtime<State>, whole: &rune::Runtime<State>, frame: usize| {
        let (a, b) = (drawn(kept), drawn(whole));
        if a != b {
            let only = |x: &[String], y: &[String]| -> Vec<String> {
                x.iter()
                    .filter(|e| !y.contains(e))
                    .take(8)
                    .cloned()
                    .collect()
            };
            panic!(
                "frame {frame}\nkept only:\n{}\nwhole only:\n{}",
                only(&a, &b).join("\n"),
                only(&b, &a).join("\n")
            );
        }
    };
    let (mut kept, mut whole) = (open(), open());
    same(&kept, &whole, 0);
    let views = (kept.stats.rebuilds, whole.stats.rebuilds);
    let splices = kept.retained_stats().splices;
    let keys = ["j", "o", "s", "h"].map(|k| Key::Text(k.into()));
    let keys = keys.into_iter().chain([Key::Backspace, Key::Backspace]);
    let mut frame = 0;
    for key in keys {
        for rt in [&mut kept, &mut whole] {
            rt.key(key.clone().into());
            rt.key_up(key.clone().into());
        }
        // The old way: every key builds the window again.
        whole.update(|_, _| {});
        for _ in 0..2 {
            frame += 1;
            kept.frame(1. / 60.);
            whole.frame(1. / 60.);
            same(&kept, &whole, frame);
        }
    }
    for _ in 0..60 {
        frame += 1;
        kept.frame(1. / 60.);
        whole.frame(1. / 60.);
        same(&kept, &whole, frame);
    }
    assert_eq!(kept.state.search.edit.text, "jo");
    assert!(visible(&kept.state));
    // The keys after the first really skipped the view.
    assert!(kept.retained_stats().splices >= splices + 4);
    assert!(kept.stats.rebuilds - views.0 + 4 <= whole.stats.rebuilds - views.1);
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn async_suggestion_timers_and_replies_stay_in_retained_regions() {
    use rune::{Env, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("home", true).unwrap();
    assert!(super::bind(&mut s));
    let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), Env::new(true, 1.));
    rt.check_live_only(false);
    rt.frame(0.);
    settle(&mut rt);
    rt.update(super::focus);
    rt.frame(0.);

    // Type the first letter and wait for its suggestion reply to open the panel.
    rt.key(Key::Text("j".into()).into());
    rt.key_up(Key::Text("j".into()).into());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while !visible(&rt.state) {
        assert!(
            std::time::Instant::now() < deadline,
            "suggestions never opened"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
        rt.frame(1. / 60.);
    }
    for _ in 0..30 {
        rt.frame(1. / 60.);
    }

    // Subsequent keys, debounce timers, async replies, and panel height shrinks
    // must stay inside the retained search regions with zero full-window rebuilds.
    let (rebuilds_before, splices_before) = (rt.stats.rebuilds, rt.retained_stats().splices);
    for ch in ["o", "s", "h"] {
        rt.key(Key::Text(ch.into()).into());
        rt.key_up(Key::Text(ch.into()).into());
        rt.frame(1. / 60.);
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while rt.state.search.shown_for != "josh" || rt.state.search.pending {
        assert!(
            std::time::Instant::now() < deadline,
            "reply for josh never landed"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
        rt.frame(1. / 60.);
    }
    // Let fit_at (0.4 s) expire as well.
    for _ in 0..35 {
        rt.frame(1. / 60.);
    }
    assert_eq!(rt.state.search.shown_for, "josh");
    assert_eq!(
        rt.stats.rebuilds, rebuilds_before,
        "async suggestion timer/reply or fit shrink triggered a full-window rebuild"
    );
    assert!(rt.retained_stats().splices > splices_before);
}
