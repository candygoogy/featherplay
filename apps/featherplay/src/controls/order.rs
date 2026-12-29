//! Shuffle and Repeat, in the bar and in Mini. While one is on it has the
//! song's own colour, in its icon and in the ground under it.

use std::f32::consts::PI;

use featherplay_core::model::RepeatMode;
use rune::{Color, El, LineCap, Shape, Tx, canvas_live, el};

use crate::State;
use crate::ui::look::Look;
use crate::ui::motion::{self, Followers, Swell, Tick, speed};
use crate::ui::parts::button::{self, On, Spot};
use crate::ui::parts::{Glyph, Inks, Say};

/// Draws one of a button's layers.
type Draws = Box<dyn Fn(&Drawn, Shape) -> Shape>;

/// The ground's side.
const GROUND: f32 = 36.;

#[derive(Default)]
pub(crate) struct Order {
    shuffle: Lit,
    repeat: Lit,
    /// The 1 in Repeat.
    one: Swell,
    episode: Swell,
    /// The bar saw the state before, so that what changes now is news.
    known: bool,
}

#[derive(Default)]
struct Lit {
    on: bool,
    ink: Swell,
    /// The strands cross or the arrows go round, once each time it goes on.
    turn: Swell,
}

/// What is drawn of them: the colour and the turn of each, and the song's.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct Drawn {
    shuffle: [f32; 2],
    repeat: [f32; 2],
    one: f32,
    episode: f32,
    song: [f32; 2],
}

impl Lit {
    fn step(&mut self, on: bool, tick: Tick, seen: bool, still: bool) {
        let omega = if on { speed::MARK } else { speed::TOUCH };
        self.ink.step(on, omega, tick, seen);
        let starts = on && !self.on;
        if starts && !self.turn.moving() {
            self.turn = Swell::default();
        }
        // Going off takes the colour alone, and a turn ends as it began.
        if starts || self.turn.moving() {
            self.turn.step(true, speed::MOVE, tick, seen && !still);
        }
        self.on = on;
    }

    fn moving(&self) -> bool {
        self.ink.moving() || self.turn.moving()
    }

    fn at(&self) -> [f32; 2] {
        [self.ink.value(), self.turn.value()]
    }
}

impl Order {
    /// Whether Shuffle was just turned on. What was not `seen` is there at once.
    pub(crate) fn step(
        &mut self,
        (shuffle, repeat): (bool, RepeatMode),
        episode: bool,
        tick: Tick,
        seen: bool,
        still: bool,
    ) -> bool {
        self.episode
            .step(episode, speed::TOUCH, tick, seen && !still);
        let starts = seen && shuffle && !self.shuffle.on;
        self.shuffle.step(shuffle, tick, seen, still);
        self.repeat
            .step(repeat != RepeatMode::Off, tick, seen, still);
        let one = repeat == RepeatMode::One;
        let omega = if one { speed::MARK } else { speed::TOUCH };
        self.one.step(one, omega, tick, seen);
        starts
    }

    pub(crate) fn moving(&self) -> bool {
        self.shuffle.moving() || self.repeat.moving() || self.one.moving() || self.episode.moving()
    }

    pub(crate) fn drawn(&self, song: [f32; 2]) -> Drawn {
        let drawn = Drawn {
            shuffle: self.shuffle.at(),
            repeat: self.repeat.at(),
            one: self.one.value(),
            episode: self.episode.value(),
            song,
        };
        // Nobody shows the colour, so it moves nothing.
        if drawn.shuffle[0] + drawn.repeat[0] == 0. {
            return Drawn {
                song: [0.; 2],
                ..drawn
            };
        }
        drawn
    }
}

/// Whether Shuffle was just turned on.
pub(super) fn poll(s: &mut State, tx: &Tx) -> bool {
    let modes = (s.player.as_deref()).map_or_else(Default::default, |p| (p.shuffle, p.repeat));
    let (tick, still) = (Tick::from(tx), s.wheel.reduced.get());
    let visible = super::visible(s);
    let episode = is_episode(s.current());
    let order = &mut s.controls.order;
    let seen = visible && std::mem::replace(&mut order.known, true);
    order.step(modes, episode, tick, seen, still)
}

pub(crate) fn is_episode(track: Option<&featherplay_core::model::Track>) -> bool {
    track.is_some_and(|t| t.video_type == featherplay_core::model::VideoType::Episode)
}

/// What the buttons say, and the icon of Repeat.
pub(crate) fn shuffles(on: bool) -> &'static str {
    if on {
        /* tr */
        "Shuffle on"
    } else {
        /* tr */
        "Shuffle off"
    }
}

pub(crate) fn repeats(mode: RepeatMode) -> (&'static str, Glyph) {
    match mode {
        RepeatMode::Off => (/* tr */ "Repeat off", Glyph::Repeat),
        RepeatMode::All => (/* tr */ "Repeat the list", Glyph::Repeat),
        RepeatMode::One => (/* tr */ "Repeat this song", Glyph::RepeatOne),
    }
}

pub(crate) const DISC: f32 = 0.24;

/// Both icon and disc use the same ink. Check the two together, including
/// the button's own hover fill behind the disc.
pub(crate) fn ink([a, b]: [f32; 2], dark: bool, ground: Option<Color>) -> Color {
    let light = if dark { 0.79 } else { 0.48 };
    let at = |l| Color::from_oklab_mapped([l, a, b, 1.]);
    let mut ink = at(light);
    if let Some(bg) = ground {
        let step = if dark { 0.02 } else { -0.02 };
        for i in 1..=24 {
            let disc = crate::ui::look::laid(bg, ink.alpha(DISC));
            if crate::ui::contrast(ink, disc) >= 3.08 {
                break;
            }
            ink = at((light + i as f32 * step).clamp(0., 1.));
        }
    }
    ink
}

fn line(shape: Shape, path: &str, ink: Color) -> Shape {
    shape.stroke_svg(path, 1.6, LineCap::Round, ink)
}

/// Halfway the two strands have changed places, and at the end they lie as
/// they did.
fn strands(shape: Shape, turn: f32, ink: Color) -> Shape {
    let away = 4. * (2. * PI * turn).cos();
    if away > 3.98 {
        let path = "M3 6h2.5c4 0 5 8 9 8H17M3 14h2.5c1.5 0 2.6-1.1 3.5-2.5M11 8.5C11.9 7.1 13 6 \
                    14.5 6H17M14.9 3.8 17.1 6l-2.2 2.2M14.9 11.8l2.2 2.2-2.2 2.2";
        return line(shape, path, ink);
    }
    let strand = |from: f32, to: f32| {
        let by = to - from;
        let tip = to - 2.2;
        format!("M3 {from}h2.5c4 0 5 {by} 9 {by}H17M14.9 {tip}L17.1 {to}l-2.2 2.2")
    };
    let path = strand(6., 10. + away) + &strand(14., 10. - away);
    line(shape, &path, ink)
}

/// One arrow, and the same turned half-way round.
fn arrows(shape: Shape, turn: f32, ink: Color) -> Shape {
    let half = |angle: f32| {
        let (sin, cos) = angle.sin_cos();
        let at = |x: f32, y: f32| {
            let (x, y) = (x - 10., y - 10.);
            format!("{} {}", 10. + x * cos - y * sin, 10. + x * sin + y * cos)
        };
        let (from, bend, over) = (at(4., 9.5), at(4., 8.3), at(6.8, 5.5));
        let (tip, a, b) = (at(15.5, 5.5), at(13.2, 3.2), at(13.2, 7.8));
        format!("M{from}L{bend}A2.8 2.8 0 0 1 {over}L{tip}M{a}L{tip}L{b}")
    };
    let path = half(PI * turn) + &half(PI * (turn + 1.));
    line(shape, &path, ink)
}

/// Where a window keeps what it draws of them now: its followers, where all of
/// it is, and these two in that.
pub(crate) type Place<'a, A> = (&'a Followers<A>, &'a A, fn(&A) -> &Drawn);

/// One of them, off at rest and in the song's colour while it is on. High
/// contrast keeps its own way to show that.
pub(crate) fn button<A: 'static>(
    (look, inks, dark): (&Look, Inks, bool),
    (followers, now, order): Place<'_, A>,
    say: Say<'_>,
    on: bool,
    glyph: Glyph,
) -> El {
    let jump = matches!(glyph, Glyph::Back15 | Glyph::Forward30);
    if look.edge.is_some() {
        let on = if jump {
            On::Never
        } else if on {
            On::Tone
        } else {
            On::Off
        };
        return button::round(look, inks, Spot::Order, say, glyph, on);
    }
    let ground = look.light.order;
    let shuffles = matches!(glyph, Glyph::Shuffle | Glyph::Back15);
    let dim = if say.live() { 1. } else { 0.42 };
    let hover = if say.live() { inks.ink } else { inks.ink2 };
    let draw = move |m: &Drawn, shape: Shape, ink: Color| {
        if m.episode >= 1. {
            return shape;
        }
        let ink = ink.alpha(1. - m.episode);
        if shuffles {
            strands(shape, m.shuffle[1], ink)
        } else {
            arrows(shape, m.repeat[1], ink)
        }
    };
    let part = move |m: &Drawn| {
        if shuffles { m.shuffle[0] } else { m.repeat[0] }
    };
    let base = button::marked(look, inks, Spot::Order, say, On::Never, |size, rest| {
        let layer = |draw: Draws| {
            let shape = followers.shape(now, move |at, shape| {
                button::in_points(draw(order(at), shape.view_box(20., 20.)), size)
            });
            canvas_live(&shape).absolute(0., 0.).size(size, size)
        };
        // The ink of the pointer lies over the one at rest, and the song's
        // over both, so that nothing shines through while one takes over.
        let plain = |ink: Color| {
            layer(Box::new(move |m, shape| {
                use crate::ui::parts::glyph::jump;
                let shape = if m.episode > 0. {
                    let (ring, digits) = if shuffles {
                        (jump!(back), jump!(15))
                    } else {
                        (jump!(forward), jump!(30))
                    };
                    let colour = ink.alpha(m.episode);
                    line(shape, ring, colour).stroke_svg(digits, 1.25, LineCap::Round, colour)
                } else {
                    shape
                };
                if part(m) < 1. {
                    draw(m, shape, ink)
                } else {
                    shape
                }
            }))
        };
        let song = layer(Box::new(move |m, shape| {
            let there = part(m) * dim;
            if there <= 0. {
                return shape;
            }
            let ink = ink(m.song, dark, ground);
            let shape = draw(m, shape, ink.alpha(there));
            if shuffles || m.one <= 0. {
                return shape;
            }
            line(
                shape,
                "M8.9 8.9l1.3-1v4.3",
                ink.alpha(there * m.one * (1. - m.episode)),
            )
        }));
        let ground = followers.live(now, move |at| {
            let m = order(at);
            ink(m.song, dark, ground).alpha(DISC * part(m) * dim * (1. - m.episode))
        });
        let out = (size - GROUND) * 0.5;
        let round = el()
            .absolute(out, out)
            .size(GROUND, GROUND)
            .radius(GROUND * 0.5);
        let ground = motion::filled(round, &ground);
        let over = plain(hover)
            .group_opacity(0., 1.)
            .group_motion(motion::HOVER, motion::HOVER);
        el().size(size, size)
            .inert()
            .a11y_hidden()
            .child(ground)
            .child(plain(rest))
            .child(over)
            .child(song)
    });
    if jump { base } else { base.checked(on) }
}
