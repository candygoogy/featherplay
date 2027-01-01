//! The song's light: a small field of colour. The record gives the hue and the
//! theme the lightness, so one set of inks can be read on every cover.

use rune::Color;

use super::theme::contrast;

pub(crate) const SIDE: usize = 24;
/// Below this chroma a patch casts no colour.
pub(super) const GREY: f32 = 0.008;

/// Fixed noise for rounding a smooth field to bytes. Both arguments of the
/// fractional parts are non-negative and well below 2^24.
pub(crate) fn noise(t: f32) -> f32 {
    let n = t - (t as i32) as f32;
    let u = 52.982_918 * n;
    u - (u as i32) as f32
}

/// OKLab, row by row. In a cover the first row is its top. In a light it is
/// the top of the room, and the last one lies on the player bar.
pub(crate) type Cells = [[f32; 3]; SIDE * SIDE];

/// Check every patch before blurring or averaging can hide a colour.
pub(crate) fn monochrome(cover: &Cells) -> bool {
    cover.iter().all(|&[_, a, b]| a.hypot(b) <= GREY)
}

/// How light and how colourful the light may be on one theme's ground.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Band {
    dark: bool,
    lo: f32,
    hi: f32,
    /// The most chroma, and how much of the cover's own is kept.
    cap: f32,
    gain: f32,
    /// How much darker full colour is than white paper.
    dip: f32,
    /// With no cover.
    none: f32,
    /// The theme's ground hue for a wholly achromatic sleeve.
    neutral: [f32; 2],
}

const DARK: Band = Band {
    dark: true,
    lo: 0.205,
    hi: 0.335,
    cap: 0.074,
    gain: 0.8,
    dip: 0.,
    none: 0.225,
    neutral: [0.; 2],
};

const LIGHT: Band = Band {
    dark: false,
    lo: 0.905,
    hi: 0.98,
    cap: 0.046,
    gain: 0.42,
    dip: 0.035,
    none: 0.945,
    neutral: [0.; 2],
};

/// How a new song's colours take over what is shown: one value from 0 to 1, at
/// `speed::LIGHT`, and each place takes its part later the farther it is from
/// the cover.
#[derive(Clone, Copy)]
pub(crate) struct Change {
    /// How long one place takes, as a share of the whole way.
    pub wide: f32,
}

impl Change {
    pub(crate) const BAR: Self = Self { wide: 1.6 };
    pub(crate) const PAGE: Self = Self { wide: 1.8 };

    /// Whether every place has the new colour.
    pub(crate) fn over(way: f32) -> bool {
        way * 1.03 >= 1.
    }

    /// How much of the new colour a place has: `away` is 0 at the cover and 1
    /// at the far end.
    pub(crate) fn at(&self, way: f32, away: f32) -> f32 {
        let way = (way * 1.03).min(1.) * (1. + self.wide);
        let part = ((way - away) / self.wide).clamp(0., 1.);
        part * (2. - part)
    }

    /// Stay on the line between the two patches in OKLab. Opposite hues
    /// lose colour briefly instead of turning in different directions.
    pub(crate) fn between(from: [f32; 3], to: [f32; 3], at: f32) -> [f32; 3] {
        std::array::from_fn(|i| from[i] + (to[i] - from[i]) * at)
    }
}

impl Band {
    /// Keep a monochrome sleeve's lightness on Home, using the same hue as the bar.
    pub(crate) fn tint_grey(self, ground: Color) -> Color {
        let [a, b] = self.neutral;
        if self.neutral == [0.; 2] {
            return ground;
        }
        Color::from_oklab_mapped([ground.to_oklab()[0], a, b, 1.])
    }

    pub(crate) fn dark(&self) -> bool {
        self.dark
    }

    /// The design's own band for the two default grounds.
    pub(crate) fn plain(dark: bool) -> Self {
        if dark { DARK } else { LIGHT }
    }

    /// The same distance from another ground as from `home`, the default one.
    /// It moves closer where the light would leave too little for the text.
    pub(crate) fn on(ground: Color, home: Color, dark: bool) -> Self {
        let plain = Self::plain(dark);
        let [base, a, b, _] = ground.to_oklab();
        let chroma = a.hypot(b).max(f32::EPSILON);
        let home = home.to_oklab()[0];
        let ink = if dark { Color::WHITE } else { Color::BLACK };
        let at = |k: f32| {
            let from = |l: f32| (base + (l - home) * k).clamp(0., 1.);
            Self {
                lo: from(plain.lo),
                hi: from(plain.hi),
                cap: plain.cap * k,
                dip: plain.dip * k,
                none: from(plain.none),
                neutral: if chroma < 1e-4 {
                    [0.; 2]
                } else {
                    [a, b].map(|v| v * (plain.cap * k / chroma).min(1.))
                },
                ..plain
            }
        };
        (1..=8)
            .rev()
            .map(|k| at(k as f32 / 8.))
            .find(|band| contrast(ink, band.hardest()) >= 7.)
            .unwrap_or_else(|| {
                // A plain grey. It can be brighter than a coloured ground of
                // the same lightness, so it steps back until the text is clear.
                let step = if dark { -0.01 } else { 0.01 };
                (0..100)
                    .map(|i| {
                        let l = (base + i as f32 * step).clamp(0., 1.);
                        Self {
                            lo: l,
                            hi: l,
                            none: l,
                            ..at(0.)
                        }
                    })
                    .find(|band| contrast(ink, band.hardest()) >= 5.)
                    .unwrap_or_else(|| at(0.))
            })
    }

    /// The colour in this band that is hardest to read on, whatever the cover.
    pub(crate) fn hardest(&self) -> Color {
        let l = if self.dark { self.hi } else { self.lo };
        let grey = Color::from_oklab_mapped([l, 0., 0., 1.]);
        (0..24)
            .map(|i| {
                let (b, a) = (i as f32 * std::f32::consts::TAU / 24.).sin_cos();
                Color::from_oklab_mapped([l, a * self.cap, b * self.cap, 1.])
            })
            .fold(grey, |worst, c| {
                if (c.luminance() > worst.luminance()) == self.dark {
                    c
                } else {
                    worst
                }
            })
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

/// Only a strong yellow needs warmth. Fade out before lime, which keeps
/// its hue. Both colours can spare some chroma on large surfaces.
fn yellow(hue: f32) -> f32 {
    smooth((hue - 68.) / 14.) * (1. - smooth((hue - 129.) / 14.))
}

fn warmth(hue: f32) -> f32 {
    yellow(hue) * (1. - smooth((hue - 111.) / 12.))
}

pub(crate) fn colour(cover: &Cells) -> ([f32; 2], f32) {
    // The record's own colour counts each cell by how colourful it is. Pale
    // cells lean towards it, or a mixed cover would turn to mud.
    let (mut sum, mut weight, mut most) = ([0.; 2], 0., 0_f32);
    for &[_, a, b] in cover {
        let c = a.hypot(b);
        sum[0] += a * c;
        sum[1] += b * c;
        weight += c;
        most = most.max(c);
    }
    let main = sum.map(|v| if weight > 0. { v / weight } else { 0. });

    (main, most)
}

/// One turn for the whole field, so adjacent patches stay the same distance
/// apart in hue. A mixture of yellow and green needs little or no turn.
pub(crate) fn paper([a, b]: [f32; 2]) -> (f32, f32) {
    let hue = b.atan2(a).to_degrees();
    let strength = smooth((a.hypot(b) - 0.1) / 0.06);
    let angle = -(hue - 82.).clamp(0., 30.) * strength * warmth(hue);
    let k = 1. - 0.20 * strength * yellow(hue);
    let (sin, cos) = angle.to_radians().sin_cos();
    (k * cos, k * sin)
}

pub(super) fn title_warmth(a: f32, b: f32) -> f32 {
    smooth((a.hypot(b) - 0.1) / 0.06) * warmth(b.atan2(a).to_degrees())
}

impl Band {
    /// Up next takes the bar's current colour. Soften it a little further
    /// on the larger panel. Leave faint colours and the theme's grey alone.
    pub(super) fn panel_chroma(&self, a: f32, b: f32) -> f32 {
        let c = a.hypot(b) / self.cap.max(f32::EPSILON);
        let [x, y] = self.neutral;
        let gain = if self.dark { 1. } else { 1.05 };
        let tinted = smooth(((a - x * gain).hypot(b - y * gain) - 0.002) / 0.01);
        1. - 0.30 * tinted * smooth((c - 0.35) / 0.32) * yellow(b.atan2(a).to_degrees())
    }
}

/// The light a cover throws, or the neutral one when there is no cover.
pub(crate) fn cast(cover: Option<&Cells>, band: Band) -> Cells {
    field(cover, band, [0.; 2])
}

/// The same with the theme's hue when the entire cover falls below the
/// threshold for colour.
pub(crate) fn bar(cover: &Cells, band: Band) -> Cells {
    field(Some(cover), band, band.neutral)
}

fn field(cover: Option<&Cells>, band: Band, grey: [f32; 2]) -> Cells {
    let mut out = [[band.none, 0., 0.]; SIDE * SIDE];
    let Some(cover) = cover else {
        return out;
    };
    let (main, most) = colour(cover);
    let (cos, sin) = paper(main);
    let last = (SIDE - 1) as f32;
    for (i, (cell, &[l, a, b])) in out.iter_mut().zip(cover).enumerate() {
        let (x, y) = ((i % SIDE) as f32 / last, (i / SIDE) as f32 / last);
        let lean = if most > 0. {
            0.8 * (1. - a.hypot(b) / most)
        } else {
            0.
        };
        let (a, b) = (a + (main[0] - a) * lean, b + (main[1] - b) * lean);
        let chroma = a.hypot(b);
        // Strongest at the bar, where it comes from, and in the middle.
        let near = 0.42 + 0.58 * smooth(y * 1.05) * (0.78 + 0.22 * ((x - 0.5) * 2.6).cos());
        // Under this much colour a cell is grey and stays grey.
        let colour = (chroma * band.gain).min(band.cap) * smooth((chroma - GREY) / 0.022);
        let (light, colour) = if band.dark {
            let glow = (0.16 + 0.84 * l.clamp(0., 1.).sqrt()) * near;
            (band.lo + (band.hi - band.lo) * glow, colour * near)
        } else {
            let colour = colour * (0.3 + 0.7 * smooth(y * 1.1));
            let tint = (0.1 + 0.9 * (1. - l.clamp(0., 1.))) * (0.35 + 0.65 * smooth(y));
            let dip = band.dip * colour / band.cap.max(f32::EPSILON);
            (
                (band.hi - (band.hi - band.lo) * tint).min(band.hi - dip),
                colour,
            )
        };
        let k = if chroma > 1e-4 { colour / chroma } else { 0. };
        let [a, b] = if most <= GREY { grey } else { [a * k, b * k] };
        *cell = [light, a * cos - b * sin, b * cos + a * sin];
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn distant_colours_do_not_turn_aside_or_split_between_neighbours() {
        // A small variation across the cover puts neighbouring cells on
        // opposite sides of the complementary hue.
        for law in [Change::BAR, Change::PAGE] {
            for hue in [0_f32, 25., 105., 285., 340.] {
                let (y, x) = hue.to_radians().sin_cos();
                let from = [0.28, 0.07 * x, 0.07 * y];
                let mut worst = 0_f32;
                let mut jump = 0_f32;
                for n in 0..=60 {
                    let mut previous: Option<[f32; 2]> = None;
                    for i in 0..SIDE {
                        let u = i as f32 / (SIDE - 1) as f32;
                        let offset = 0.01 * (u - 0.5);
                        let to = [0.32, -from[1] - offset * y, -from[2] + offset * x];
                        let at = law.at(n as f32 / 60., u);
                        let [_, a, b] = Change::between(from, to, at);
                        worst = worst.max((a * y - b * x).abs());
                        if let Some([p, q]) = previous {
                            jump = jump.max(f32::hypot(a - p, b - q));
                        }
                        previous = Some([a, b]);
                    }
                }
                assert!(
                    worst < 0.006 && jump < 0.009,
                    "{hue}: off axis {worst}, jump {jump}"
                );
            }
        }
    }

    #[test]
    fn a_new_songs_colour_leaves_the_cover_and_reaches_every_place() {
        let laws = [Change::BAR, Change::PAGE];
        let pairs = [
            ([0.25, -0.02, -0.09], [0.3, 0.06, 0.07]),
            ([0.3, 0.06, 0.], [0.3, -0.06, 0.]),
        ];
        for (law, (blue, orange)) in laws.into_iter().flat_map(|law| pairs.map(|p| (law, p))) {
            for away in [0., 1.] {
                for (way, end) in [(0., blue), (1., orange)] {
                    let shown = Change::between(blue, orange, law.at(way, away));
                    let far = (0..3).map(|i| (shown[i] - end[i]).abs());
                    assert!(far.fold(0., f32::max) < 1e-5, "{way}: {shown:?}");
                }
            }
            for n in 1..20 {
                let way = n as f32 / 20.;
                let [near, far] = [0., 1.].map(|away| law.at(way, away));
                assert!(near > far, "{way}: {near} {far}");
                let [l, ..] = Change::between(blue, orange, near);
                assert!((blue[0]..=orange[0]).contains(&l));
            }
        }
    }

    use super::super::{Theme, look::Look};
    use super::*;
    use featherplay_store::{ColourTheme, Settings};

    fn cells(at: impl Fn(usize, usize) -> u32) -> Cells {
        std::array::from_fn(|i| {
            let [l, a, b, _] = Color::srgb(at(i % SIDE, i / SIDE)).to_oklab();
            [l, a, b]
        })
    }

    /// The covers that are hardest on a light, and two that mix badly.
    fn covers() -> [(&'static str, Cells); 9] {
        [
            ("white", cells(|_, _| 0xffffff)),
            ("black", cells(|_, _| 0x000000)),
            ("grey", cells(|_, _| 0x8a8a8a)),
            ("neon red", cells(|_, _| 0xff1744)),
            ("neon green", cells(|_, _| 0x00ff00)),
            ("pale yellow", cells(|_, _| 0xfff3b0)),
            ("deep blue", cells(|_, _| 0x0b1f5c)),
            (
                "green and pink",
                cells(|x, _| if x < 12 { 0x0f7b6c } else { 0xf2c6d0 }),
            ),
            (
                "black over white",
                cells(|_, y| if y < 12 { 0x000000 } else { 0xffffff }),
            ),
        ]
    }

    fn painted(cells: &Cells) -> impl Iterator<Item = Color> {
        cells
            .iter()
            .map(|&[l, a, b]| Color::from_oklab_mapped([l, a, b, 1.]))
    }

    #[test]
    fn a_monochrome_sleeve_keeps_the_colour_of_the_theme() {
        let settings = Settings {
            colour_theme: ColourTheme::CatppuccinMocha,
            ..Settings::default()
        };
        let look = Look::new(&Theme::new(&settings, true));
        let band = look.light.band.unwrap();
        let cover = cells(|x, _| if x < 12 { 0 } else { 0xffffff });
        let [_, a, b, _] = look.ground.to_oklab();
        assert!(
            bar(&cover, band)
                .iter()
                .all(|[_, x, y]| a * x + b * y > 0.0001)
        );
        let colour = cells(|x, _| if x < 12 { 0x0055ff } else { 0xffffff });
        assert_eq!(bar(&colour, band), cast(Some(&colour), band));
        let neutral = Band::on(Color::srgb(0x303030), Color::srgb(0x181818), true);
        for plain in [DARK, LIGHT, neutral] {
            assert_eq!(bar(&cover, plain), cast(Some(&cover), plain));
        }
    }

    #[test]
    fn the_inks_can_be_read_on_every_cover_in_every_theme() {
        for colour_theme in ColourTheme::ALL {
            for dark in [true, false] {
                let settings = Settings {
                    colour_theme,
                    ..Settings::default()
                };
                let look = Look::new(&Theme::new(&settings, dark));
                let Some(band) = look.light.band else {
                    assert!(colour_theme.high_contrast(), "{colour_theme:?}");
                    continue;
                };
                let lights = covers()
                    .into_iter()
                    .flat_map(|(name, cover)| {
                        [(name, cast(Some(&cover), band)), (name, bar(&cover, band))]
                    })
                    .chain([("none", cast(None, band))]);
                for (name, light) in lights {
                    for ground in painted(&light) {
                        for (ink, floor) in [
                            (look.light.ink, 4.5),
                            (look.light.ink2, 4.5),
                            (look.light.ink3, 3.),
                            (look.accent, 3.),
                            (look.red, 3.),
                        ] {
                            let found = contrast(ink, ground);
                            assert!(
                                found >= floor,
                                "{colour_theme:?}, dark {dark}, {name}: {found} for {ink:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_light_stays_in_the_band_of_the_design() {
        for (dark, lo, hi, cap) in [(true, 0.205, 0.335, 0.074), (false, 0.905, 0.98, 0.046)] {
            for (name, cover) in covers() {
                for [l, a, b] in cast(Some(&cover), Band::plain(dark)) {
                    assert!((lo - 1e-5..=hi + 1e-5).contains(&l), "{name}: {l}");
                    assert!(a.hypot(b) <= cap + 1e-5, "{name}: {}", a.hypot(b));
                }
            }
        }
    }

    #[test]
    fn grey_stays_grey_and_a_colour_keeps_its_hue() {
        for dark in [true, false] {
            for (name, cover) in covers() {
                let light = cast(Some(&cover), Band::plain(dark));
                let [_, a, b] = light[SIDE * SIDE - SIDE / 2];
                let [_, was_a, was_b] = cover[SIDE * SIDE - SIDE / 2];
                match name {
                    "white" | "black" | "grey" | "black over white" => {
                        assert!(a.hypot(b) < 0.002, "{name} is tinted: {a} {b}");
                    }
                    "green and pink" => {}
                    _ => {
                        assert!(a.hypot(b) > 0.01, "{name} has no colour: {a} {b}");
                        let turned = (a * was_b - b * was_a).atan2(a * was_a + b * was_b);
                        assert!(turned.abs() < 0.02, "{name} turned by {turned}");
                    }
                }
            }
            assert!(
                cast(None, Band::plain(dark))
                    .iter()
                    .all(|c| c[1..] == [0., 0.])
            );
        }
    }

    #[test]
    fn it_glows_at_the_bar_in_the_dark_and_tints_the_paper_there_in_the_light() {
        let cover = cells(|_, _| 0xd13a2b);
        let row = |light: &Cells, y: usize| light[y * SIDE + SIDE / 2];
        let dark = cast(Some(&cover), DARK);
        assert!(row(&dark, SIDE - 1)[0] > row(&dark, 0)[0] + 0.03);
        let light = cast(Some(&cover), LIGHT);
        assert!(row(&light, SIDE - 1)[0] < row(&light, 0)[0] - 0.01);
        for light in [dark, light] {
            let chroma = |y| row(&light, y)[1].hypot(row(&light, y)[2]);
            assert!(chroma(SIDE - 1) > chroma(0) * 1.5);
        }
    }

    /// Spot values from the study's own code, so the two cannot drift apart.
    #[test]
    fn it_gives_the_numbers_of_the_study() {
        let cover = cells(|x, y| ((x * 10) << 16 | (y * 10) << 8 | 120) as u32);
        for (dark, spots) in [(true, STUDY_DARK), (false, STUDY_LIGHT)] {
            let light = cast(Some(&cover), Band::plain(dark));
            for (i, want) in spots {
                for (got, want) in light[i].into_iter().zip(want) {
                    assert!((got - want).abs() < 2e-4, "{dark} {i}: {:?}", light[i]);
                }
            }
        }
    }

    type Spots = [(usize, [f32; 3]); 6];
    const STUDY_DARK: Spots = [
        (0, [0.23707, -0.00228, -0.03100]),
        (23, [0.24922, 0.03108, 0.00037]),
        (300, [0.28272, 0.00338, -0.00038]),
        (400, [0.30378, 0.00246, 0.00741]),
        (564, [0.32552, -0.05899, 0.04465]),
        (575, [0.31790, -0.01450, 0.05784]),
    ];
    const STUDY_LIGHT: Spots = [
        (0, [0.95987, -0.00101, -0.01376]),
        (23, [0.96789, 0.01380, 0.00016]),
        (300, [0.95470, 0.00172, -0.00019]),
        (400, [0.95598, 0.00132, 0.00398]),
        (564, [0.94500, -0.03668, 0.02776]),
        (575, [0.95372, -0.00840, 0.03350]),
    ];
}
