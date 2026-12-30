//! Shared typography, controls and paint for the player windows.

pub(crate) mod figures;
mod icons;
pub(crate) mod light;
pub(crate) mod look;
pub mod motion;
pub(crate) mod parts;
pub(crate) mod size;
pub(crate) mod small;
mod theme;
pub(crate) mod times;
pub(crate) mod tint;
pub(crate) mod tokens;

pub use icons::{Icon, brand};
pub use theme::Theme;
#[cfg(any(test, feature = "probe"))]
pub(crate) use theme::use_text;
pub use theme::{ThemeFile, clip, open_folder, read_themes, theme_files, use_themes};

pub(crate) use theme::contrast;

use featherplay_core::text::plain;
use rune::{Color, El, Family, ScrollSpec, TextStyle, col, el, row, text};

pub const FONTS: &[&[u8]] = &[
    include_bytes!("../ui/fonts/manrope/Manrope-Variable.ttf"),
    #[cfg(not(windows))]
    include_bytes!("../ui/fonts/inter/Inter-Latin.ttf"),
];

pub(crate) const USE_INTER: bool = !cfg!(windows);

/// Windows 10 has no Segoe UI Variable, but Segoe UI with weights of its own.
pub const FAMILIES: (&str, &str) = if USE_INTER {
    ("Inter Variable", "ui-monospace")
} else {
    ("Segoe UI Variable Text, Segoe UI", "ui-monospace")
};

pub(super) const fn font(size: f32, weight: f32) -> rune::TextStyle {
    rune::TextStyle::new(size, weight).family(rune::Family::Named(FAMILIES.0))
}

pub(crate) fn meta(t: &Theme, value: &str) -> El {
    text(plain(value).as_ref())
        .font(font(12., 400.).lh(16.))
        .color(t.dim)
        .truncate()
}

pub(crate) fn line(value: &str, size: f32, weight: f32, color: Color) -> El {
    text(value)
        .font(font(size, weight).lh(size * 1.5))
        .color(color)
        .truncate()
}

pub fn body(t: &Theme, value: &str) -> El {
    line(&plain(value), 14., 400., t.text)
}

pub fn muted(t: &Theme, value: &str) -> El {
    line(&plain(value), 13., 400., t.dim)
}

pub fn track_duration(t: &Theme, duration: std::time::Duration) -> El {
    track_duration_at(t, duration, 12.)
}

pub(crate) fn track_duration_at(t: &Theme, duration: std::time::Duration, size: f32) -> El {
    text(times::length(duration))
        .font(figures::style(font(size, 400.).lh(size * 1.5)))
        .color(t.dim)
        .truncate()
}

pub fn title(t: &Theme, value: &str, size: f32) -> El {
    let value = plain(value);
    let value = value.as_ref();
    // Track names in compact rows use the label face.
    if size < 18. {
        return line(value, size, 600., t.text);
    }
    heading(t, value, size, size * 1.25)
}

pub(crate) fn heading_style(size: f32, leading: f32) -> TextStyle {
    TextStyle::new(size, 700.)
        .family(Family::Named("Manrope"))
        .lh(leading)
        .tracking(if size >= 24. { -0.015 * size } else { 0. })
}

pub(crate) fn heading(t: &Theme, value: &str, size: f32, leading: f32) -> El {
    text(value)
        .font(heading_style(size, leading))
        .color(t.text)
        .truncate()
        .role("heading")
        .label(value)
}

fn named_heading(t: &Theme, value: &str, kind: tokens::Type) -> El {
    let value = plain(value);
    parts::say(&value, kind, t.text)
        .role("heading")
        .label(value.as_ref())
}

pub(crate) fn page_title(t: &Theme, value: &str) -> El {
    named_heading(t, value, tokens::Type::PageTitle)
}

pub fn section(t: &Theme, value: &str) -> El {
    named_heading(t, value, tokens::Type::Section)
}

#[cfg(test)]
#[test]
fn legacy_targets_use_the_window_focus_ring() {
    let t = Theme::new(&featherplay_store::Settings::default(), false);
    let target = target(&t, "name", "Name");
    assert!(target.cold.get().unwrap().focus.ring.is_none());
}

pub(crate) const SPACE_PRESSES: &str = "SpacePress";

/// Keep Rune's activation keys on controls with a keyboard outline.
pub(crate) fn pressable(base: El) -> El {
    base.role("button")
        .press_on_return()
        .key_context(SPACE_PRESSES)
}

fn button_row(id: &str, label: &str) -> El {
    pressable(row().key(id).label(label).focusable(true)).hit()
}

// The shell sets the window's keyboard ring.
pub(crate) fn target(t: &Theme, id: &str, label: &str) -> El {
    let target = button_row(id, label).center_y();
    if t.hover_held {
        target.hover_passes_below()
    } else {
        target
    }
}

// Rune composites overlays on top of one another. Only add the difference
// when moving from one state to another with the same ink.
fn over(base: Color, state: Color) -> Color {
    state.alpha((state.a - base.a) / (1. - base.a))
}

/// Rows and links change colour without shrinking their contents.
pub fn hit(t: &Theme, id: &str, label: &str) -> El {
    let base = target(t, id, label).radius(8.);
    motion::row(if t.hover_held {
        base.press(t.pressed())
    } else {
        base.hover(t.hover).press(over(t.hover, t.pressed()))
    })
}

// The face has its own press track. Its colour returns in 100 ms while
// the whole control, including its contents, springs back more slowly.
pub(crate) fn face(
    t: &Theme,
    base: El,
    radius: f32,
    scale: f32,
    (hover, pressed): (Color, Color),
) -> El {
    let response = motion::fade(motion::HOVER);
    let mut base = motion::press(base, scale)
        .center()
        .radius(radius)
        .press_group();
    let mut layer = el()
        .absolute(0., 0.)
        .w_full()
        .h_full()
        .radius(radius)
        .group_press()
        .press_fill(pressed)
        .press_motion(response, response);
    // Hover may still reach a group through its scrollable ancestor.
    if !t.hover_held {
        base = base.hover_group_pointer().hover_motion(response, response);
        layer = layer.group_fill(hover);
    }
    base.child(layer)
}

fn control(t: &Theme, id: &str, label: &str, active: bool) -> El {
    let base = target(t, id, label);
    if active {
        base.a11y_selected(true)
    } else if t.high_contrast {
        base.border(1., t.border)
    } else {
        base
    }
}

pub fn button(t: &Theme, id: &str, label: &str, active: bool) -> El {
    let ink = if active { t.on_solid } else { t.text };
    let base = control(t, id, label, active);
    let (fill, states) = if active {
        (t.solid, t.solid_states())
    } else {
        let selected = t.selected();
        let (hover, pressed) = t.tonal_states();
        (selected, (over(selected, hover), over(selected, pressed)))
    };
    face(t, base.fill(fill), 16., 0.96, states)
        .h(32.)
        .px(14.)
        .shrink()
        .child(line(label, 14., 600., ink).help_when_truncated(label))
}

pub fn icon_button(t: &Theme, id: &str, label: &str, glyph: Icon, active: bool) -> El {
    let base = control(t, id, label, active);
    face(t, base, 16., 0.96, (t.hover, t.pressed()))
        .size(32., 32.)
        .fill(if active {
            t.selected()
        } else {
            Color::TRANSPARENT
        })
        .help(t.tooltip(label))
        .child(glyph.element(21., t.text))
}

/// An outside wheel step dismisses the popup and stops there. Rune drops its
/// repost while the modal is mounted, then the same frame's poll runs close.
pub(crate) fn transient_popup(close: fn(&mut crate::State)) -> El {
    col()
        .modal(true, move |s: &mut crate::State| s.post().send(close))
        .modal_wheel_outside(true)
}

pub fn scroll(id: &str) -> El {
    listened(plain_scroll(id), id)
}

/// One that is as high as what is in it, and scrolls where there is less room.
pub(crate) fn low_scroll(id: &str) -> El {
    let list = col().key(id).shrink().min_h(0.).scroll(ScrollSpec {
        stick_bottom: false,
    });
    listened(list, id)
}

fn listened(list: El, id: &str) -> El {
    let name = id.to_owned();
    crate::wheel::listen(list, id).on_scroll_offset_state(
        move |s: &mut crate::State, position, tx| {
            crate::scene::scrolled(s, &name, position.offset[1]);
            crate::queue::scrolled(s, &name, position, tx);
        },
    )
}

/// Room under the last row of the page's own lists, which run on under the
/// player bar: the last row can be scrolled clear of it, and one that is asked
/// for or has the focus is. `more` is what stands above the bar as well. Under a
/// top row it begins `lead` below its edge.
pub(crate) fn past_bar(
    s: &crate::State,
    el: &mut El,
    list: &str,
    more: f32,
    lead: Option<f32>,
) -> bool {
    if el.key_ref() == Some(list) {
        let class = s.class();
        let room = class.foot() - class.page_end();
        let mut list = std::mem::replace(el, rune::el());
        if let Some(lead) = lead {
            list = from_edge(list, lead);
        }
        let list = crate::wheel::past_bar(s, list, room);
        // A little more, for the ring round the last row. It comes after the
        // list got its movement, so it is told to stay still itself.
        let end = rune::el()
            .key("list-end")
            .w_full()
            .h(room + 8. + s.wheel.card_room)
            .a11y_hidden();
        let end = motion::still(end);
        *el = list.child(end).scroll_margin(room + 24. + more);
        return true;
    }
    let mut children = el.children.iter_mut();
    children.any(|child| past_bar(s, child, list, more, lead))
}

/// Where a column of the page begins, and how what it scrolls away goes: out below
/// the page's upper edge, or below what stays there.
pub(crate) fn from_edge(column: El, lead: f32) -> El {
    let fade = rune::ScrollFade::strength(24.).below_sticky();
    column.pt(lead).scroll_fade(fade)
}

pub fn plain_scroll(id: &str) -> El {
    col()
        .key(id)
        .grow(1.)
        .shrink()
        .min_h(0.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
}

#[cfg(test)]
#[test]
fn color_emoji_rasterize_in_default_build() {
    use rune::text::{FontConfig, TextSystem};
    let mut ts = TextSystem::with_config(FontConfig::new().fonts(FONTS));
    let mut quads = Vec::new();
    ts.glyphs(
        "🔔 🎧 🔥",
        tokens::Type::Text.style(),
        1.,
        [0., 0.],
        &mut quads,
    );
    let color_quads = quads.iter().filter(|q| q.color != 0).count();
    assert!(
        color_quads >= 3,
        "expected colour emoji quads (CBDT/sbix/COLR), got {color_quads} of {} quads",
        quads.len()
    );
}
