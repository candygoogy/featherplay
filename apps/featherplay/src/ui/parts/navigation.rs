//! Pages, saved music and the sections of Settings. The mark stays under its
//! own row. A fast change never lights a page on the way to another one.
use rune::{Anim, Color, El, Live, Spring, el};

use super::{Look, Say, Type, motion, say, target};

/// From the left of the row to the name beside a cover. As wide is a rail.
pub(crate) const NAME: f32 = 48.;
/// To the name beside an icon. An icon is smaller than a cover: it starts under
/// the covers' left edge and has the same space after it.
pub(crate) const WORD: f32 = 35.;
/// The left of an icon, and of its middle in a rail.
pub(crate) const ICON: f32 = 8.;
pub(crate) const RAIL_ICON: f32 = (NAME - 20.) / 2.;
pub(crate) const HIGH: f32 = 40.;
/// The left of a button at the end of a row, 32 wide. What else ends a row has its middle there.
pub(crate) const END: f32 = 174.;

pub(crate) fn ink(look: &Look, selected: bool) -> Color {
    if selected { lit(look) } else { look.ink2 }
}

/// In high contrast the whole chosen row is reversed, even under the pointer.
pub(crate) fn lit(look: &Look) -> Color {
    if look.edge.is_some() {
        look.ground
    } else {
        look.ink
    }
}

/// Centre the visible letters beside the sidebar pictures. Move the
/// whole label by a point, rounded to a whole screen pixel.
pub(crate) fn level(s: &crate::State, words: El) -> El {
    let scale = s.art.scale.get();
    words.offset(0., -scale.round() / scale)
}

pub(crate) fn title(look: &Look, name: &str, selected: bool) -> El {
    say(name, Type::RowTitle, ink(look, selected))
        .group_color(if selected { lit(look) } else { look.ink })
        .help_when_truncated(name)
        .a11y_hidden()
}

/// Only the grounds follow the edge during a fold. The pictures and words
/// stay where they were laid out. One live width serves every row.
pub(crate) fn row(
    look: &Look,
    of: Say<'_>,
    selected: bool,
    menu: bool,
    reduced: bool,
    width: Option<&Live<f32>>,
) -> El {
    let ground = |color| {
        let panel = el()
            .pin(Some(0.), Some(2.), Some(0.), Some(2.))
            .radius(10.)
            .fill(color)
            .a11y_hidden();
        match width {
            Some(width) => panel.origin(0., 0.5).live_w_frac(width),
            None => panel,
        }
    };
    let reverse = look.edge.is_some();
    let fill = if reverse && selected {
        look.ink
    } else {
        look.tone
    };
    let mark = ground(fill).opacity(f32::from(selected));
    let mark = if reduced || reverse {
        mark
    } else {
        motion::moves("mark", mark).opacity_motion(motion::REDUCED_FAST)
    };
    let amount = match (reverse, selected) {
        (true, true) => 0.,
        (true, false) => 1.,
        (false, true) => 0.5,
        (false, false) => 0.4,
    };
    let hover = ground(look.hover.alpha(look.hover.a * amount))
        .group_opacity(f32::from(menu), 1.)
        .group_press()
        .press_fill(look.hover);
    target(look, of, true)
        .h(HIGH)
        .radius(12.)
        .justify_start()
        // Change the icon and label together on selection. A colour spring
        // here would dim both again as the pointer leaves the chosen row.
        .motion(Spring::NONE)
        .hover_group_pointer()
        .hover_motion(motion::fade(motion::HOVER), Anim::INSTANT)
        .press_group()
        .press_motion(Anim::INSTANT, Anim::INSTANT)
        .child(hover)
        .child(mark)
}
