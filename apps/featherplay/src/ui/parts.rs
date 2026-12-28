//! What the new screens are put together from. Each part exists once, is drawn
//! from `tokens`, `look` and `light`, and takes no part in what it is used for:
//! a screen adds the press, the drag or the text field's state. The probe shows
//! them all with `--page gallery`, and `probe::gallery` checks each of them.

pub(crate) mod button;
pub(crate) mod choice;
pub(crate) mod cover;
pub(crate) mod dialog;
pub(crate) mod float;
pub(crate) mod glide;
pub(crate) mod glyph;
pub(crate) mod keys;
pub(crate) mod list;
pub(crate) mod menu;
pub(crate) mod navigation;
pub(crate) mod opening;
pub(crate) mod pop;
pub(crate) mod quiet;
pub(crate) mod rows;
pub(crate) mod setting;
pub(crate) mod slide;
pub(crate) mod slots;
pub(crate) mod tabs;

use rune::{Color, El, col, el, row, text};

use super::look::Look;
use super::tokens::{Type, ring};
use super::{motion, tokens};
use crate::State;
pub(crate) use glyph::Glyph;

/// Remount this marker on a width change, leaving keyboard focus on its item.
/// Redrawing at the same width must leave a hand-scrolled row alone.
pub(crate) fn reveal_on_width(scope: impl Into<String>, span: f32, selected: Option<String>) -> El {
    let scope = scope.into();
    el().key(format!("{scope}-width-{span}"))
        .absolute(0., 0.)
        .size(0., 0.)
        .on_mount(move |_: &mut State, tx| {
            if tx.focus_visible()
                && tx.focus_within(&scope)
                && let Some(key) = tx.focused()
            {
                tx.scroll_into_view(key.to_owned());
            } else if let Some(key) = &selected {
                tx.scroll_into_view_in(&scope, key);
            }
            tx.live_only();
        })
}

/// Whether a control can be used now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Can<'a> {
    #[default]
    Yes,
    /// It is at work, and a second press would do nothing.
    Busy,
    /// Why not. The tip shows it, and assistive technology reads it.
    No(&'a str),
}

/// A button that only shows with the pointer over its row or card. After a press it has the
/// focus and stays until that goes. For the keyboard's focus Rune lights the row.
pub(crate) fn keeps(base: El, key: &str) -> El {
    let key = key.to_owned();
    base.on_focus_change(move |s: &mut State, on, tx| {
        let held = on && !tx.focus_visible();
        if held || s.holds(&key) {
            s.held_tool = held.then(|| key.clone());
        } else {
            tx.live_only();
        }
    })
}

/// The same, and shown by that rule. What else changes with the row asks `State::holds`.
pub(crate) fn revealed(s: &State, base: El, key: &str) -> El {
    let base = keeps(base, key);
    if s.holds(key) {
        base
    } else {
        base.group_opacity(0., 1.)
    }
}

/// What every control is told: its key, its name, and what it can do now.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Say<'a> {
    pub key: &'a str,
    pub name: &'a str,
    /// The keys that do the same, as the tip shows them.
    pub hint: &'a str,
    pub can: Can<'a>,
}

impl<'a> Say<'a> {
    pub(crate) fn new(key: &'a str, name: &'a str) -> Self {
        Self {
            key,
            name,
            hint: "",
            can: Can::Yes,
        }
    }

    pub(crate) fn hint(self, hint: &'a str) -> Self {
        Self { hint, ..self }
    }

    pub(crate) fn can(self, can: Can<'a>) -> Self {
        Self { can, ..self }
    }

    pub(crate) fn live(&self) -> bool {
        self.can == Can::Yes
    }
}

/// The inks for where a part stands: on a plain surface, or on the song's light.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Inks {
    pub ink: Color,
    pub ink2: Color,
    pub rail: Color,
}

impl Inks {
    pub(crate) fn plain(look: &Look) -> Self {
        Self {
            ink: look.ink,
            ink2: look.ink2,
            rail: look.rail,
        }
    }

    pub(crate) fn lit(look: &Look) -> Self {
        Self {
            ink: look.light.ink,
            ink2: look.light.ink2,
            rail: look.light.rail,
        }
    }
}

/// A control without its face. One that cannot be used keeps the focus and its
/// place, so that a keyboard and a reader can find out why.
pub(crate) fn target(look: &Look, say: Say<'_>, inside: bool) -> El {
    let base = row()
        .key(say.key)
        .role("button")
        .label(say.name)
        .focusable(true)
        .press_on_return()
        .hit()
        .center();
    let base = ring(look, base, inside);
    match say.can {
        Can::Yes => base,
        Can::Busy => base.aria_disabled(true).busy(true),
        Can::No(why) => base.aria_disabled(true).description(why),
    }
}

/// The name in a tip, with its keys or the reason it cannot be used.
fn told(base: El, say: Say<'_>) -> El {
    let base = base.help(say.name);
    match say.can {
        Can::No(why) => base.help_row(why),
        _ if say.hint.is_empty() => base,
        _ => keys::help(base, say.hint),
    }
}

/// Under the pointer, and pressed. Colour takes 0.1 s, the scale its spring.
pub(crate) fn felt(base: El, scale: f32) -> El {
    let response = motion::fade(motion::HOVER);
    motion::press(base, scale)
        .hover_group_pointer()
        .hover_motion(response, response)
}

pub(crate) fn say(value: &str, style: Type, colour: Color) -> El {
    text(value).font(style.style()).color(colour).truncate()
}

/// Text in several lines, for a sentence.
pub(crate) fn words(value: &str, style: Type, colour: Color) -> El {
    text(value)
        .font(style.style())
        .color(colour)
        .w_full()
        .wrap()
}
