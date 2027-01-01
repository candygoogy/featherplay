//! Covers, the plate where one is missing, and the light they throw.

use rune::Pixels;

use super::*;
use crate::ui::light::{Cells, SIDE};
use crate::ui::tokens::radius;

/// A square cover. It is decoration: what it belongs to says its name.
pub(crate) fn cover(look: &Look, side: f32, picture: Option<&Pixels>) -> El {
    cut(look, (side, side), radius::cover(side), picture)
}

/// An artist's, which is round.
pub(crate) fn portrait(look: &Look, side: f32, picture: Option<&Pixels>) -> El {
    cut(look, (side, side), side * 0.5, picture)
}

fn cut(look: &Look, (w, h): (f32, f32), corner: f32, picture: Option<&Pixels>) -> El {
    let base = el().size(w, h).radius(corner).a11y_hidden();
    let Some(picture) = picture else {
        let note = (h * 0.34).max(14.).round();
        return base
            .fill(look.no_cover)
            .center()
            .child(Glyph::Note.el(note, look.ink3));
    };
    base.fill(look.no_cover)
        .pixels(picture)
        .border(1., look.edge.unwrap_or(look.rim))
}

/// The light edge keeps the dark face distinct even on a black picture.
pub(crate) fn disc(base: El, side: f32) -> El {
    base.size(side, side)
        .radius(side * 0.5)
        .center()
        .fill(Color::BLACK.alpha(0.65))
        .border(1., Color::WHITE.alpha(0.36))
}

/// A picture that shrinks shows a frame around it. Darken it in place instead.
fn shade((w, h): (f32, f32), corner: f32, down: f32) -> El {
    let response = motion::fade(motion::HOVER);
    el().absolute(0., 0.)
        .size(w, h)
        .radius(corner)
        .group_press()
        .press_fill(Color::BLACK.alpha(down))
        .press_motion(response, response)
}

pub(crate) fn pressed(look: &Look, size: (f32, f32), corner: f32) -> El {
    let dark = look.ink.luminance() > look.ground.luminance();
    shade(size, corner, if dark { 0.34 } else { 0.30 })
}

/// Follow the buttons' hover group, including keyboard focus. A clicked
/// button can stay on the cover after the pointer has left.
pub(crate) fn veil(size: (f32, f32), corner: f32, kept: bool) -> El {
    let ink = Color::BLACK.alpha(0.35);
    // Keep the group fill while focus changes, or the cover flashes on press.
    let base = shade(size, corner, 0.48).group_fill(ink);
    if kept { base.fill(ink) } else { base }
}

/// The cover of the song that is open: it stands clear of the page.
#[cfg(feature = "probe")]
pub(crate) fn sleeve(look: &Look, side: f32, picture: Option<&Pixels>) -> El {
    tokens::lifted(look, cover(look, side, picture))
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

/// Between the cells, so that no edge of one shows.
fn sample(light: &Cells, u: f32, v: f32) -> [f32; 3] {
    let last = (SIDE - 1) as f32;
    let place = |t: f32| {
        let t = t.clamp(0., 1.) * last;
        let i = (t as usize).min(SIDE - 2);
        (i, smooth(t - i as f32))
    };
    let ((x, fx), (y, fy)) = (place(u), place(v));
    std::array::from_fn(|c| {
        let at = |dx: usize, dy: usize| light[(y + dy) * SIDE + x + dx][c];
        let top = at(0, 0) + (at(1, 0) - at(0, 0)) * fx;
        let low = at(0, 1) + (at(1, 1) - at(0, 1)) * fx;
        top + (low - top) * fy
    })
}

/// Each place of a picture this large, row by row.
fn places((w, h): (usize, usize)) -> impl Iterator<Item = (f32, f32)> {
    let along = |i: usize, of: usize| i as f32 / (of - 1) as f32;
    (0..w * h).map(move |i| (along(i % w, w), along(i / w, h)))
}

/// Colours in OKLab as the bytes of a picture.
pub(crate) fn bytes(field: impl ExactSizeIterator<Item = [f32; 3]>) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(field.len() * 4);
    for [l, a, b] in field {
        let c = Color::from_oklab_mapped([l, a, b, 1.]).premul_srgb(1.);
        bytes.extend(c.map(|v| (v * 255.).round().clamp(0., 255.) as u8));
    }
    bytes
}

/// The song's light over its whole room, to be laid behind it with `fade`.
pub(crate) fn room(light: &Cells) -> Pixels {
    let field: Vec<_> = places((96, 96))
        .map(|(u, v)| sample(light, u, v * 0.94))
        .collect();
    Pixels::from_rgba(96, 96, bytes(field.into_iter()))
}

/// What the player bar is made of: the mean of the light at its foot, with the
/// light itself over it at half strength, so that the card belongs to the room
/// it floats in and still stands off from it.
pub(crate) fn bar_field(light: &Cells, dark: bool, size: (usize, usize)) -> Vec<[f32; 3]> {
    let (lift, chroma) = if dark { (-0.025, 1.) } else { (0.012, 1.05) };
    let near = |[l, a, b]: [f32; 3]| [(l + lift).min(0.99), a * chroma, b * chroma];
    let foot = &light[SIDE * (SIDE - 3)..];
    let tone = near(std::array::from_fn(|c| {
        foot.iter().map(|cell| cell[c]).sum::<f32>() / foot.len() as f32
    }));
    places(size)
        .map(|(x, y)| {
            let lit = near(sample(light, x, 0.9 + 0.1 * y));
            std::array::from_fn(|c| (tone[c] + lit[c]) * 0.5)
        })
        .collect()
}

/// The same as a picture.
#[cfg(feature = "probe")]
pub(crate) fn bar(light: &Cells, dark: bool) -> Pixels {
    let field = bar_field(light, dark, (256, 16));
    Pixels::from_rgba(256, 16, bytes(field.into_iter()))
}

/// A light laid over what is below, soft at its left edge and its top.
pub(crate) fn lay(light: &Pixels, (w, h): (f32, f32), (left, top): (f32, f32)) -> El {
    let base = el().size(w, h).pixels(light).a11y_hidden();
    if left > 0. || top > 0. {
        base.clip_fade(left, top, 0., 0.)
    } else {
        base
    }
}
