//! How the volume looks: an upright capsule that opens out of its button, which
//! stays as its foot and mutes. The knob carries the number. A bar without room
//! for the button shows the number alone while the volume changes. What a hand
//! does with it is in `volume::hand`.

mod hand;
#[cfg(all(test, feature = "probe"))]
mod tests;

pub(super) use hand::{Popup, RESTS, button, escape, key, name, poll, pressed, said};
use hand::{SLIDER, elsewhere, keeps_open};
use rune::{Color, El, LineCap, Shape, canvas_live, col, el, row};

use super::bar::{Places, TOOL};
use super::sliders;
use crate::State;
use crate::ui::motion;
use crate::ui::parts::opening::Follow;
use crate::ui::parts::slide::Kind;
use crate::ui::parts::{self, Inks, float};
use crate::ui::tokens::Type;

/// The capsule. Its foot is as high as it is wide.
pub(super) const SIZE: (f32, f32) = (44., 220.);
/// What only shows a number starts this far above the bar.
const CLEAR: f32 = 8.;

/// The inks of the slider in More, which are plain in high contrast.
fn inks(s: &State) -> Inks {
    let look = &s.look;
    let inks = Inks::plain(look);
    if look.edge.is_some() {
        Inks {
            ink2: inks.ink,
            rail: inks.ink,
            ..inks
        }
    } else {
        Inks {
            rail: look.ink3,
            ..inks
        }
    }
}

/// The level that shows, without a sign. While it is muted, the one that
/// comes back.
pub(super) fn figure(s: &State) -> String {
    format!("{}", (sliders::shows(s).0 * 100.).round())
}

/// The capsule's ground, which lies under the button, and its slider, which
/// lies over it. The hand has all of the slider from the first frame, and only
/// what is drawn is uncovered.
pub(super) fn view(s: &State, p: &Places, at: [f32; 2], still: bool) -> Option<[El; 2]> {
    let popup = &s.controls.volume_popup;
    let Some([left, top]) = p.capsule() else {
        popup.stands(None);
        return None;
    };
    popup.stands(Some([at[0] + left, at[1] + top, SIZE.0, SIZE.1]));
    if !popup.shown() {
        return None;
    }
    let look = &s.look;
    let follow = Follow::new(&s.controls.followers, s.controls.moves(), |m| m.volume);
    // The ground of the button it comes out of.
    let side = TOOL.0;
    let inset = (SIZE.0 - side) * 0.5;
    let from = [inset, SIZE.1 - SIZE.0 + inset, side, side];
    let sheet = |ground, inside| follow.sheet(from, SIZE, SIZE.0 * 0.5, ground, inside);
    let ground = float::small(&look.tip(super::tone(s)), SIZE.0 * 0.5).key("volume-capsule");
    let ground = sheet(ground, el()).key("volume-ground").absolute(left, top);
    let cover = |drawn: El| {
        // The knob rises with the top edge, and shows once there is room.
        let ink = s.controls.followers.live(&s.controls.moves(), |m| {
            let [size, ink] = m.volume;
            ink * ((size - 0.12) / 0.3).clamp(0., 1.)
        });
        sheet(el(), el().live_opacity(&ink).child(drawn)).inert()
    };
    let inks = Inks {
        rail: if look.edge.is_some() {
            look.ink
        } else {
            look.light.rail
        },
        ..Inks::plain(look)
    };
    let long = SIZE.1 - SIZE.0;
    let slider = sliders::volume(s, inks, long, SLIDER, Some(&cover), still);
    let around = col()
        .key("volume-around")
        .role("group")
        .label(name(s))
        .absolute(left, top)
        .size(SIZE.0, long)
        .hit()
        .child(slider);
    // It is over the page, where the bar's own wheel does not reach.
    let around = crate::wheel::bounded(around, sliders::wheel);
    let around = if popup.open() {
        keeps_open(around)
    } else {
        around.inert()
    };
    Some([ground, around])
}

/// The speaker on the icons' grid of 20. Its inner wave comes over the first
/// 30 of the level, the outer one from 35 to 75. `off` takes both away, the
/// outer one first, and then its cross grows.
pub(crate) fn speaker(shape: Shape, level: f32, off: f32, ink: Color) -> Shape {
    let left = |from: f32| 1. - ((off - from) / 0.35).clamp(0., 1.);
    let comes = |from: f32, over: f32| {
        let k = ((level - from) / over).clamp(0., 1.);
        k * k * (3. - 2. * k)
    };
    let line = |shape: Shape, path: &str, there: f32| {
        if there <= 0. {
            return shape;
        }
        shape.stroke_svg(path, 1.6, LineCap::Round, ink.alpha(ink.a * there))
    };
    let shape = shape.view_box(20., 20.);
    let shape = line(shape, "M3.5 8v4h2.7l3.6 3V5L6.2 8z", 1.);
    let shape = line(
        shape,
        "M12.7 7.5a3.6 3.6 0 0 1 0 5",
        left(0.15) * comes(0., 0.3),
    );
    let outer = left(0.) * comes(0.35, 0.4);
    let shape = line(shape, "M14.9 5.3a6.7 6.7 0 0 1 0 9.4", outer);
    let arm = 2. * ((off - 0.5) / 0.5).clamp(0., 1.);
    if arm < 0.05 {
        return shape;
    }
    let (l, r, t, b) = (15. - arm, 15. + arm, 10. - arm, 10. + arm);
    line(shape, &format!("M{l} {t}L{r} {b}M{r} {t}L{l} {b}"), 1.)
}

/// The same in the bar, in the ink at rest and in the pointer's over it.
pub(super) fn waves(s: &State, inks: [Color; 2], size: f32) -> El {
    let [rest, over] = inks.map(|ink| {
        let shape = s.controls.shape(move |m, shape| {
            let shape = speaker(shape, m.level, m.off, ink);
            parts::button::in_points(shape, size)
        });
        canvas_live(&shape).absolute(0., 0.).size(size, size)
    });
    let over = over
        .group_opacity(0., 1.)
        .group_motion(motion::HOVER, motion::HOVER);
    el().size(size, size)
        .inert()
        .a11y_hidden()
        .child(rest)
        .child(over)
}

/// The number alone, over More, while the volume changes in a narrow bar.
pub(super) fn number(s: &State, p: &Places) -> Option<El> {
    if p.volume().is_some() || !sliders::volume_changing(s) || s.controls.panel.is_some() {
        return None;
    }
    let said = said(s);
    let middle = p.more() + TOOL.0 * 0.5;
    let wide = float::stamp_width(&said, "").min(p.width);
    let x = (middle - wide * 0.5).clamp(0., p.width - wide);
    let stamp = float::stamp(&s.look.tip(super::tone(s)), &said, "")
        .key("bar-level")
        .w(wide)
        .absolute(x, -CLEAR - float::STAMP)
        .inert();
    Some(motion::pop(stamp, s.wheel.reduced.get()))
}

/// The same line in More, for a bar that has no room for it.
pub(super) fn in_more(s: &State, width: f32) -> El {
    let inks = inks(s);
    let (say, glyph) = sliders::mute_label(s);
    let say = parts::Say::new("more-mute", &say);
    let never = parts::button::On::Never;
    let mute = parts::button::round(&s.look, inks, parts::button::Spot::Bar, say, glyph, never)
        .on_press(|s: &mut State| sliders::mute(s));
    // A drag out of mute must keep the same length and origin under the hand.
    let room = 32.;
    let still = s.wheel.reduced.get();
    let line = sliders::volume(
        s,
        inks,
        width - TOOL.0 - room - 16.,
        "more-volume",
        None,
        still,
    );
    let line = row()
        .w_full()
        .h(Kind::Volume.height())
        .pl(4.)
        .pr(12.)
        .center_y()
        .child(mute)
        .child(line)
        .child(row().w(room).justify_end().a11y_hidden().child(parts::say(
            &figure(s),
            Type::Clock,
            inks.ink2,
        )));
    match elsewhere(s) {
        Some(name) => col()
            .w_full()
            .child(
                row()
                    .h(16.)
                    .pl(4. + TOOL.0 + 4.)
                    .pr(12.)
                    .a11y_hidden()
                    .child(parts::say(name, Type::Time, inks.ink2).truncate()),
            )
            .child(line),
        None => line,
    }
}
