//! The song's light on the bar. It is painted once for each cover. A new song's
//! colour flows out of its cover, and Shuffle sends one wave through the bar.
//! Only the bytes of one small picture change for that, and the view stays.

use std::sync::Arc;

use featherplay_core::model::TrackId;
use rune::{Color, El, Pixels, Tx, el};

use super::flow::{Way, evenly};
use crate::ui::light::{self, Band, Cells, Change};
use crate::ui::motion::{Swell, Tick, speed};
use crate::ui::parts::cover;
use crate::{State, art};

/// The picture's own size. It is stretched over the bar.
const ACROSS: usize = 128;
const DOWN: usize = 8;

/// Shuffle adds its own lift at the crest in `Wave::lit`.
const WAVE: Change = Change { wide: 0.9 };

type Field = Vec<[f32; 3]>;
/// The bar's ground along its width, in OKLab.
pub(crate) type Tones = [[f32; 3]; ACROSS];
/// The cover's three most different colours for the wave, laid along the bar,
/// and its own colour for Shuffle's button.
type Hues = [[f32; 2]; 4];

/// What the light is painted for.
#[derive(Clone, PartialEq)]
struct Goal {
    sleeve: Option<Arc<str>>,
    band: Band,
    ground: Color,
}

#[derive(Default)]
pub(super) struct Light {
    pixels: Pixels,
    /// The same card in the tones it has on the song's page, and those tones.
    page: Pixels,
    tone: Option<Tones>,
    goal: Option<Goal>,
    from: Field,
    to: Field,
    /// As it is now, without the wave.
    shown: Field,
    /// The song's colours are on their way from one to the other.
    flows: bool,
    /// Before and after, and as they are now.
    hues: [Hues; 3],
    wave: Wave,
    track: Option<TrackId>,
}

#[derive(Default)]
struct Wave {
    on: bool,
    run: Swell,
    /// It fades when Shuffle goes off meanwhile, or another song comes.
    fade: Swell,
}

impl Light {
    pub(super) fn moving(&self) -> bool {
        self.flows || self.wave.on
    }

    /// The song's colour at Shuffle's place.
    pub(super) fn song(&self) -> [f32; 2] {
        self.hues[2][3]
    }

    /// The colour behind the join between the two parts of the seek line.
    pub(super) fn under_seek(&self, u: f32) -> Option<Color> {
        let x = (u.clamp(0., 1.) * (ACROSS - 1) as f32).round() as usize;
        let [l, a, b] = *self.shown.get((DOWN - 2) * ACROSS + x)?;
        Some(Color::from_oklab_mapped([l, a, b, 1.]))
    }

    /// One wave out of Shuffle's button, unless one still runs.
    fn wave(&mut self, tick: Tick) {
        if self.wave.on {
            return;
        }
        self.wave = Wave {
            on: true,
            ..Wave::default()
        };
        self.wave.run.step(true, speed::LIGHT, tick, true);
        self.wave.fade.step(true, speed::TOUCH, tick, false);
    }
}

fn mix(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

/// One colour all along the bar.
pub(crate) fn even(c: Color) -> Tones {
    let [l, a, b, _] = c.to_oklab();
    [[l, a, b]; ACROSS]
}

/// `u` along the bar from a place on it, 1 at the end that is further away.
fn away(u: f32, from: f32) -> f32 {
    (u - from).abs() / from.max(1. - from)
}

impl Wave {
    fn lit(&self, c: [f32; 3], u: f32, from: f32, tones: &Hues, dark: bool) -> [f32; 3] {
        let part = evenly(WAVE, self.run.value(), away(u, from));
        let crest = smooth(4. * part * (1. - part)) * self.fade.value();
        if crest < 0.003 {
            return c;
        }
        let place = u.clamp(0., 1.) * 2.;
        let i = (place as usize).min(1);
        let k = smooth(place - i as f32);
        let to: [f32; 2] = std::array::from_fn(|n| mix(tones[i][n], tones[i + 1][n], k));
        let lift = if dark { 0.04 } else { -0.016 };
        let [_, x, y] = Change::between([0., c[1], c[2]], [0., to[0], to[1]], 0.65 * crest);
        [c[0] + lift * crest, x, y]
    }
}

/// The three colours of a cover that differ most, as strong as the bar can
/// take them, and the hue of all of it for an icon.
fn hues(cells: &Cells, dark: bool) -> Hues {
    let mut all = cells.map(|[_, a, b]| ([a, b], a.hypot(b)));
    all.sort_by(|a, b| b.1.total_cmp(&a.1));
    // One odd cell does not speak for the cover.
    let first = all[6].0;
    let least = (all[0].1 * 0.3).max(0.02);
    let mut picked = [first; 3];
    for i in 1..picked.len() {
        let apart = |c: &[f32; 2]| {
            let far = |p: &[f32; 2]| (c[0] - p[0]).hypot(c[1] - p[1]);
            picked[..i].iter().map(far).fold(f32::MAX, f32::min)
        };
        let next = all
            .iter()
            .filter(|(_, strength)| *strength > least)
            .map(|(c, _)| (*c, apart(c)))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        picked[i] = next.map_or(first, |(c, _)| c);
    }
    let (cap, gain) = if dark { (0.1, 0.85) } else { (0.065, 0.5) };
    let fit = |c: [f32; 2]| {
        let own = c[0].hypot(c[1]);
        let k = if own > 0.012 {
            (own * gain).min(cap) / own
        } else {
            0.
        };
        c.map(|v| v * k)
    };
    let [a, b, c] = picked.map(fit);
    [a, b, c, own(cells, dark)]
}

#[test]
fn colours_of_equal_strength_keep_their_order_on_the_sleeve() {
    let colours = [[0.125, 0.], [0., 0.125], [-0.125, 0.], [0., -0.125]];
    let cells = std::array::from_fn(|i| {
        let [a, b] = colours[i % colours.len()];
        [0.5, a, b]
    });
    // The seventh cell, its opposite, then the last of the two equally far away.
    let [a, b, c, _] = hues(&cells, true);
    assert_eq!([a, b, c], [[-0.1, 0.], [0.1, 0.], [0., -0.1]]);
}

/// The hue of a whole cover, for Shuffle and Repeat.
pub(crate) fn own(cells: &Cells, dark: bool) -> [f32; 2] {
    let all = cells.iter().map(|&[_, a, b]| [a, b]);
    // Each cell counts by how colourful it is, and grey stays grey.
    let (mut sum, mut weight) = ([0.; 2], f32::EPSILON);
    for [a, b] in all {
        let much = a.hypot(b);
        (sum, weight) = ([sum[0] + a * much, sum[1] + b * much], weight + much);
    }
    let main = sum.map(|v| v / weight);
    let strong = main[0].hypot(main[1]);
    let ink = if dark { 0.135 } else { 0.15 } * ((strong - 0.008) / 0.02).clamp(0., 1.);
    main.map(|v| v * ink / strong.max(f32::EPSILON))
}

/// `cover` and `shuffle` are the middles of both along the bar, 0 to 1.
/// `shuffled` says that Shuffle was just turned on.
pub(super) fn poll(s: &mut State, tx: &mut Tx, [cover, shuffle]: [f32; 2], shuffled: bool) {
    let Some(band) = s.look.light.band else {
        s.controls.light = Light::default();
        return;
    };
    let tick: Tick = (&*tx).into();
    let waved = s.controls.light.wave.on;
    let sleeve = s.controls.flow.sleeve().cloned();
    let way = s.controls.flow.way();
    let track = s.current().map(|t| &t.id);
    let reduced = s.wheel.reduced.get();
    // With another song its colour is the answer, also while that is on its way.
    let waves = shuffled
        && !reduced
        && s.controls.light.track.as_ref() == track
        && way.is_none()
        && art::next_turn(s).is_none();
    s.controls.light.track = track.cloned();
    let seen = super::visible(s);
    let goal = &s.controls.light.goal;
    let ground = s.look.bar;
    let same = goal
        .as_ref()
        .is_some_and(|goal| goal.sleeve == sleeve && goal.band == band && goal.ground == ground);
    if !same {
        // The same theme, so that the colour comes from another song.
        let flows = seen
            && way.is_some()
            && goal
                .as_ref()
                .is_some_and(|goal| goal.band == band && goal.ground == ground);
        let cells = sleeve
            .as_deref()
            .and_then(|url| art::light_cells(s, url, true));
        let light = &mut s.controls.light;
        light.to = match &cells {
            Some(cells) => cover::bar_field(&light::bar(cells, band), band.dark(), (ACROSS, DOWN)),
            None => {
                let [l, a, b, _] = ground.to_oklab();
                vec![[l, a, b]; ACROSS * DOWN]
            }
        };
        light.hues[0] = light.hues[2];
        light.hues[1] = cells.map_or_else(Default::default, |c| hues(&c, band.dark()));
        light.goal = Some(Goal {
            sleeve,
            band,
            ground,
        });
        light.flows = flows;
        if flows {
            light.from.clone_from(&light.shown);
        } else {
            light.wave.on = false;
            light.shown.clone_from(&light.to);
            light.hues[2] = light.hues[1];
            light.paint(band.dark(), shuffle);
        }
    }
    let on = s.player.as_deref().is_some_and(|p| p.shuffle);
    let light = &mut s.controls.light;
    if waves {
        light.wave(tick);
    }
    if light.moving() {
        light.step(
            tick,
            way.filter(|_| seen),
            [on, seen],
            (cover, shuffle),
            band.dark(),
        );
    }
    // Nobody sees it but on the song's page.
    let tone = s.song.bar().filter(|_| s.scene.song_there());
    if let Some(tone) = tone
        && (waved || light.wave.on || light.tone.as_ref() != Some(tone))
    {
        // The page and the shuffle wave both vary only along the bar.
        let row = light.lit(tone, band.dark(), shuffle);
        light.page.set(ACROSS as u32, DOWN as u32, row.repeat(DOWN));
    }
    light.tone = tone.copied();
}

impl Light {
    fn step(
        &mut self,
        tick: Tick,
        way: Option<Way>,
        [on, seen]: [bool; 2],
        places: (f32, f32),
        dark: bool,
    ) {
        if self.wave.on {
            self.wave.run.step(true, speed::LIGHT, tick, seen);
            let stays = on && !self.flows;
            self.wave.fade.step(stays, speed::TOUCH, tick, true);
            self.wave.on = !Change::over(self.wave.run.value()) && self.wave.fade.value() > 0.;
        }
        match way.filter(|_| self.flows) {
            Some(way) => {
                let part = |u: f32| way.share(Change::BAR, away(u, places.0));
                for x in 0..ACROSS {
                    let k = part(x as f32 / (ACROSS - 1) as f32);
                    for i in (x..ACROSS * DOWN).step_by(ACROSS) {
                        self.shown[i] = Change::between(self.from[i], self.to[i], k);
                    }
                }
                // Each at its place along the bar, with the ground under it.
                let at = [0., 0.5, 1., places.1].map(part);
                let [from, to, _] = self.hues;
                self.hues[2] = std::array::from_fn(|n| {
                    std::array::from_fn(|i| mix(from[n][i], to[n][i], at[n]))
                });
            }
            None if self.flows => {
                self.flows = false;
                self.shown.clone_from(&self.to);
                self.hues[2] = self.hues[1];
            }
            None => {}
        }
        self.paint(dark, places.1);
    }

    fn paint(&self, dark: bool, shuffle: f32) {
        let field = self.lit(&self.shown, dark, shuffle);
        self.pixels.set(ACROSS as u32, DOWN as u32, field);
    }

    /// A ground with the wave over it.
    fn lit(&self, ground: &[[f32; 3]], dark: bool, shuffle: f32) -> Vec<u8> {
        cover::bytes(ground.iter().enumerate().map(|(i, &cell)| {
            if !self.wave.on {
                return cell;
            }
            let u = (i % ACROSS) as f32 / (ACROSS - 1) as f32;
            self.wave.lit(cell, u, shuffle, &self.hues[2], dark)
        }))
    }
}

/// The card in the tones it has on the song's page.
pub(super) fn page(s: &State, size: (f32, f32), corner: f32) -> El {
    cover::lay(&s.controls.light.page, size, (0., 0.))
        .radius(corner)
        .absolute(0., 0.)
        .inert()
}

/// The bar's one colour as it is now, for what opens out of it: the song's own,
/// and over that the page's as far as that is out.
pub(crate) fn tone(s: &State) -> Color {
    let mean = |tones: &[[f32; 3]]| {
        let of = |i: usize| tones.iter().map(|c| c[i]).sum::<f32>() / tones.len() as f32;
        Color::from_oklab_mapped([of(0), of(1), of(2), 1.])
    };
    let shown = &s.controls.light.shown;
    let own = if shown.is_empty() {
        s.look.bar
    } else {
        mean(shown)
    };
    let page = s.song.bar().map(|page| mean(page));
    page.map_or(own, |page| own.mix(page, s.scene.out()))
}

/// It covers the whole card. There is none in high contrast.
pub(super) fn view(s: &State, size: (f32, f32), corner: f32) -> El {
    let base = el()
        .key("bar-light")
        .absolute(0., 0.)
        .size(size.0, size.1)
        .inert()
        .a11y_hidden();
    if s.look.light.band.is_none() {
        return base;
    }
    base.child(
        cover::lay(&s.controls.light.pixels, size, (0., 0.))
            .radius(corner)
            .absolute(0., 0.)
            .live_opacity(&crate::frosted::light(s)),
    )
}

/// The colours of the card on the song's page.
#[cfg(all(test, feature = "probe"))]
pub(crate) fn on_page(s: &State) -> Vec<Color> {
    let bytes = s.controls.light.page.rgba();
    let (cells, _) = bytes.as_chunks::<4>();
    let colour = |&[r, g, b, _]: &[u8; 4]| Color::srgb_u8(r, g, b);
    cells.iter().map(colour).collect()
}
