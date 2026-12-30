//! Buttons: round ones with an icon, the one solid Play, pills and words.

use rune::shape::Op;
use rune::{LineCap, LiveShape, Path, Shape, canvas_live};

use super::*;

/// Where a round button stands. It decides the target, the ground inside it
/// and where the ring goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Spot {
    /// In the player bar, side by side with the next.
    Bar,
    /// The same as the foot of what opened out of it.
    Foot,
    /// Beside Play in it: Previous and Next, then Shuffle and Repeat.
    Skip,
    Order,
    /// Over the song and its lyrics.
    Tool,
    /// Under the song's title, with more room around it for a finger.
    Song,
    /// In a section's head and a panel's.
    Head,
    /// In the last line of a title.
    Info,
    /// At the end of a song's row.
    Row,
    /// Over a cover, on a ground of its own.
    Cover,
}

impl Spot {
    fn in_bar(self) -> bool {
        matches!(self, Self::Bar | Self::Foot | Self::Skip | Self::Order)
    }

    /// Width and height of the target, the ground's side, the icon's.
    fn size(self) -> (f32, f32, f32, f32) {
        match self {
            Self::Bar => (36., 40., 36., 19.),
            Self::Foot => (44., 44., 44., 19.),
            Self::Skip => (36., 40., 36., 22.),
            Self::Order => (36., 40., 36., 18.),
            Self::Tool => (36., 36., 36., 20.),
            Self::Song => (44., 44., 36., 20.),
            Self::Head => (30., 30., 30., 18.),
            Self::Info => (28., 28., 28., 18.),
            Self::Row => (32., 32., 32., 18.),
            Self::Cover => (32., 32., 32., 18.),
        }
    }
}

/// How a button that is on shows it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum On {
    /// Not a switch: it does something once.
    #[default]
    Never,
    Off,
    /// By a ground: shuffle, lyrics, an open menu.
    Tone,
    /// By its filled icon alone: Like, Not for me.
    Icon,
}

pub(crate) fn round(look: &Look, inks: Inks, spot: Spot, say: Say<'_>, glyph: Glyph, on: On) -> El {
    marked(look, inks, spot, say, on, |size, ink| glyph.el(size, ink))
}

/// The same with an icon that is drawn, in the size and the ink it is given.
pub(crate) fn marked(
    look: &Look,
    inks: Inks,
    spot: Spot,
    say: Say<'_>,
    on: On,
    mark: impl FnOnce(f32, Color) -> El,
) -> El {
    let (w, h, side, icon) = spot.size();
    let lit = matches!(on, On::Tone | On::Icon);
    let mut base = target(look, say, spot.in_bar() || spot == Spot::Row).size(w, h);
    base = base.radius(h * 0.5);
    if on != On::Never && spot != Spot::Info {
        base = base.checked(lit);
    }
    let mut ground = el()
        .absolute((w - side) * 0.5, (h - side) * 0.5)
        .size(side, side)
        .radius(side * 0.5);
    if spot.in_bar() {
        // The target is taller than its ground, and a ring round it is oval.
        base = base.no_focus_ring();
        // As a foot it stays as large as it was before that opened.
        let within = if spot == Spot::Foot { -6. } else { -2. };
        ground = ground.focus_ring_for(say.key, 2., within, look.ink);
    } else if spot == Spot::Song {
        base = base.no_focus_ring();
        ground = ground.focus_ring_for(say.key, 2., 0., look.ink);
    }
    let (rest, hover, mut ink, ink_hover) = match (spot, on) {
        (Spot::Cover, _) => {
            let (fill, ink) = look.over_cover;
            (fill, fill.alpha(1.), ink, ink)
        }
        (_, On::Tone) => (look.tone, look.tone_hover, inks.ink, inks.ink),
        (Spot::Skip, _) => (Color::TRANSPARENT, look.hover, inks.ink, inks.ink),
        (_, On::Icon) => (Color::TRANSPARENT, look.hover, inks.ink, inks.ink),
        _ => (Color::TRANSPARENT, look.hover, inks.ink2, inks.ink),
    };
    if on == On::Tone
        && let Some(edge) = look.edge
    {
        ground = ground.border(1., edge);
    }
    if say.live() {
        ground = ground.fill(rest).group_fill(hover);
        base = felt(base, 0.96);
    } else if spot == Spot::Cover {
        ground = ground.fill(rest);
    }
    if !say.live() {
        ink = ink.alpha(ink.a * 0.42);
    }
    let mut mark = mark(icon, ink);
    if say.live() {
        mark = mark.group_color(ink_hover);
    }
    told(base.child(ground).child(mark), say)
}

pub(crate) const PLAY: f32 = 44.;

/// Play at 0 and Pause at 1, on the icons' grid of 20. In between, the two
/// halves of the triangle are on their way to the two bars. They are one shape
/// until they have gone two thirds of it.
fn play_mark(shape: Shape, at: f32, ink: Color) -> Shape {
    let shape = shape.view_box(20., 20.);
    if at <= 0. {
        let whole = [[6.95, 3.75], [16., 10.], [6.95, 16.25]];
        return shape.fill(rounded(&whole, 0.75), ink);
    }
    let mix = |a: f32, b: f32, k: f32| a + (b - a) * k;
    // The outer edge is one line over both halves the whole time.
    let (x, y) = (mix(6.95, 5.5, at), mix(3.75, 3.8, at));
    let slope = (mix(6.27, 3.8, at) - y) / (mix(10.6, 8.7, at) - x);
    let edge = |to: f32| (y + slope * (to - x)).min(10.);
    let apart = 1. - ((1. - at) / 0.35).min(1.);
    let sides = [
        (x, mix(10.6, 8.7, apart)),
        (mix(10.6, 11.3, apart), mix(16., 14.5, at)),
    ];
    sides.into_iter().fold(shape, |shape, (left, right)| {
        let (a, b) = (edge(left), edge(right));
        let points = [[left, a], [right, b], [right, 20. - b], [left, 20. - a]];
        shape.fill(rounded(&points, 0.75 * (1. - at)), ink)
    })
}

/// A drawn icon of this size, from its view to points. In a view it goes by the
/// pixels of its box and lets go of them while it is pressed. In points Rune
/// treats it as any other icon.
pub(crate) fn in_points(mut shape: Shape, size: f32) -> Shape {
    let Some([wide, _]) = shape.view_box.take() else {
        return shape;
    };
    let k = size / wide;
    let by = |points: &mut Vec<[f32; 2]>| {
        for point in points {
            *point = point.map(|v| v * k);
        }
    };
    for op in &mut shape.ops {
        match op {
            Op::Stroke { points, .. } | Op::Fill { points, .. } => by(points),
            Op::StrokeStyled(stroke) => by(&mut stroke.points),
            Op::FillCompound { contours, .. } => contours.iter_mut().for_each(by),
            Op::Segment { a, b, .. } => {
                *a = a.map(|v| v * k);
                *b = b.map(|v| v * k);
            }
            // No icon is drawn with the rest.
            _ => debug_assert!(false, "{op:?} stays in its view"),
        }
    }
    shape
}

/// The filled heart, this large round the middle of an icon of `size`.
pub(crate) fn heart(shape: Shape, size: f32, large: f32, ink: Color) -> Shape {
    let k = size / 20. * large;
    let at = |[x, y]: [f32; 2]| [size * 0.5 + (x - 10.) * k, size * 0.5 + (y - 10.) * k];
    // The one of `Glyph::Liked`.
    let sides = [
        [[10., 16.3], [3.3, 12.5], [3.3, 7.9]],
        [[3.314, 6.2829], [4.404, 4.873], [5.966, 4.453]],
        [[7.528, 4.034], [9.178, 4.707], [10., 6.1]],
        [[10.822, 4.707], [12.472, 4.034], [14.034, 4.453]],
        [[15.596, 4.873], [16.686, 6.2829], [16.7, 7.9]],
        [[16.7, 12.5], [10., 16.3], [10., 16.3]],
    ];
    let path = Path::new().move_to(at([10., 16.3]));
    let path = sides.iter().fold(path, |path, side| {
        let [a, b, c] = side.map(at);
        path.cubic_to(a, b, c)
    });
    let path = path.close();
    shape
        .fill_path(&path, ink)
        .stroke_path(&path, 1.6 * k, LineCap::Round, ink)
}

/// Draws one of its layers, from 0 for Play to 1 for Pause.
pub(crate) type Turns = Box<dyn Fn(f32, Shape) -> Shape>;

/// For `play`, where nothing moves it.
#[cfg(feature = "probe")]
pub(crate) fn still(playing: bool) -> impl Fn(Turns) -> LiveShape {
    move |draw| LiveShape::new(draw(f32::from(playing), Shape::new()))
}

/// A convex shape, clockwise, this much larger all round and round at its
/// corners. One that is too small to be seen as round is a plain corner, or
/// its points would leave a spur.
fn rounded(points: &[[f32; 2]], by: f32) -> Vec<[f32; 2]> {
    const STEPS: usize = 6;
    let n = points.len();
    let away = |i: usize| {
        let ([ax, ay], [bx, by]) = (points[i % n], points[(i + 1) % n]);
        (ax - bx).atan2(by - ay)
    };
    let mut out = Vec::with_capacity(n * (STEPS + 1));
    for (i, [x, y]) in points.iter().enumerate() {
        let from = away(i + n - 1);
        let turn = (away(i) - from).rem_euclid(std::f32::consts::TAU);
        if by < 0.3 {
            let far = by / (turn * 0.5).cos();
            let (sin, cos) = (from + turn * 0.5).sin_cos();
            out.push([x + far * cos, y + far * sin]);
            continue;
        }
        for step in 0..=STEPS {
            let (sin, cos) = (from + turn * step as f32 / STEPS as f32).sin_cos();
            out.push([x + by * cos, y + by * sin]);
        }
    }
    out
}

/// The one solid button of a view. Its icon and its corners follow what plays
/// on one value, and a second press turns both round halfway.
///
/// `turns` keeps each layer at how far Play has turned into Pause.
pub(crate) fn play(
    look: &Look,
    say: Say<'_>,
    side: f32,
    playing: bool,
    turns: impl Fn(Turns) -> LiveShape,
) -> El {
    let live = say.live();
    let ink = if live {
        look.on_solid
    } else {
        look.ink2.alpha(0.42)
    };
    let size = (side * 0.48).round();
    let at = (side - size) * 0.5;
    let icon = turns(Box::new(move |k, shape| {
        in_points(play_mark(shape, k, ink), size)
    }));
    let icon = canvas_live(&icon)
        .absolute(at, at)
        .size(size, size)
        .inert()
        .a11y_hidden();
    let corner = (side * 0.32).round();
    let ground = |ink: Color| {
        let shape = turns(Box::new(move |k, shape| {
            let round = side * 0.5 + (corner - side * 0.5) * k;
            shape.rounded_rect([0., 0., side, side], round, ink)
        }));
        canvas_live(&shape)
            .absolute(0., 0.)
            .size(side, side)
            .inert()
            .a11y_hidden()
    };
    let grounds = if live {
        let hover = look.solid.mix(look.on_solid, 0.1);
        let hover = ground(hover)
            .group_opacity(0., 1.)
            .group_motion(motion::HOVER, motion::HOVER);
        vec![ground(look.solid), hover]
    } else {
        let round = el().absolute(0., 0.).size(side, side).radius(side * 0.5);
        vec![round.fill(look.tone)]
    };
    let mut base = target(look, say, false)
        .size(side, side)
        .radius(if live && playing { corner } else { side * 0.5 });
    if live {
        base = felt(base, 0.96);
    } else if let Some(edge) = look.edge {
        base = base.border(1., edge);
    }
    told(base.children(grounds).child(icon), say)
}

/// A button with a word. A view has at most one that is solid. It keeps its
/// width unless the caller lets it shrink.
pub(crate) fn pill(look: &Look, say: Say<'_>, solid: bool, glyph: Option<Glyph>) -> El {
    let height = tokens::height::TAB;
    let live = say.live();
    let ink = match (live, solid) {
        (true, true) => look.on_solid,
        (true, false) => look.ink,
        _ => look.ink2,
    };
    let mut base = target(look, say, false)
        .h(height)
        .px(14.)
        .gap(8.)
        .radius(tokens::radius::control(height));
    base = match (live, solid) {
        (true, true) => felt(base.fill(look.solid), 0.97).hover(look.on_solid.alpha(0.1)),
        (true, false) => felt(base.fill(look.tone), 0.97).hover_fill(look.tone_hover),
        _ => base.fill(look.tone),
    };
    if !(live && solid)
        && let Some(edge) = look.edge
    {
        base = base.border(1., edge);
    }
    if let Some(glyph) = glyph {
        base = base.child(glyph.el(18., ink));
    }
    let word = super::say(say.name, Type::Button, ink).help_when_truncated(say.name);
    let base = base.child(word);
    match say.can {
        Can::No(why) => base.help(why),
        _ => base,
    }
}

/// The target may already include a portrait. Only the name gets a line,
/// even if the portrait or the keyboard is what lights it.
pub(crate) fn name(s: &State, target: El, text: El, ink: Color) -> El {
    let target = target.radius(4.);
    if s.theme.hover_held {
        return target.child(text);
    }
    let line = el()
        .pin(Some(0.), None, Some(0.), Some(0.))
        .h(1.)
        .fill(ink)
        .group_opacity(0., 1.)
        .a11y_hidden();
    let word = col()
        .min_w(0.)
        .shrink()
        .child(text.group_color(ink))
        .child(line);
    motion::touch(target.hover_group(), s.wheel.reduced.get())
        .press_color(ink.alpha(ink.a * 0.68))
        .child(word)
}

/// A trailing 16 point arrow has three points of clear space of its own.
pub(crate) const ARROW_END: f32 = tokens::space::ROW_REACH - 3.;

/// A small action in a line of text. On a shared edge, hang the button
/// out by ROW_REACH.
pub(crate) fn quiet(look: &Look, say: Say<'_>) -> El {
    let base = target(look, say, false)
        .min_h(28.)
        .px(tokens::space::ROW_REACH)
        .radius(tokens::radius::ROW)
        .gap(4.);
    match say.can {
        Can::Yes => felt(base, 0.97).hover_fill(look.hover),
        Can::No(why) => base.help(why),
        Can::Busy => base,
    }
}

/// A word that does something. The line under it comes with the pointer, and
/// stays when it stands among other text.
pub(crate) fn words(inks: Inks, look: &Look, say: Say<'_>, lined: bool) -> El {
    worded(inks, look, say, (Type::Button, 19.), lined)
}

/// The same in the type of the text it stands with. The text is at the top of
/// a target that reaches 4 below it.
pub(crate) fn word(inks: Inks, look: &Look, say: Say<'_>, style: Type, lined: bool) -> El {
    worded(inks, look, say, (style, 17.), lined).pb(4.)
}

/// `low` is where the line under it is.
fn worded(inks: Inks, look: &Look, say: Say<'_>, (style, low): (Type, f32), lined: bool) -> El {
    let live = say.live();
    let ink = if lined && live { inks.ink } else { inks.ink2 };
    let rest = f32::from(lined);
    let mut line = el()
        .absolute(0., low)
        .w_full()
        .h(1.)
        .fill(ink)
        .opacity(1.)
        .a11y_hidden();
    line = if live {
        line.group_opacity(rest, 1.).group_fill(inks.ink)
    } else {
        line.opacity(0.)
    };
    let word = super::say(say.name, style, ink).group_color(if live { inks.ink } else { ink });
    let mut base = target(look, say, false).h(24.).radius(4.).shrink();
    if live {
        base = felt(base, 1.);
    }
    let base = base.child(word).child(line);
    match say.can {
        Can::No(why) => base.help(why),
        _ => base,
    }
}
