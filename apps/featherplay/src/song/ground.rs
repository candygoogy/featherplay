//! The page's ground: the cover's own colours, blurred wide, in a narrow band
//! of lightness, so that one set of inks can be read on every cover. While a
//! light spreads over it, it is one small picture that is painted anew. At rest
//! it is a finer one, made once, with a little noise in place of steps.
use std::cell::RefCell;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use rune::{Color, Pixels};

use crate::controls::Way;
use crate::scene::smooth;
use crate::ui::Theme;
use crate::ui::light::{self, Cells, Change, SIDE, cast};
use crate::ui::look::Look;

/// The picture's cells. Rune smooths between them.
const WIDE: usize = 80;
const HIGH: usize = 50;

/// How light and how colourful one theme's page is.
struct Tone {
    lo: f32,
    hi: f32,
    cap: f32,
    gain: f32,
    none: f32,
    most: f32,
}

const DARK: Tone = Tone {
    lo: 0.15,
    hi: 0.322,
    cap: 0.1,
    gain: 1.15,
    none: 0.235,
    most: 0.33,
};

const LIGHT: Tone = Tone {
    lo: 0.88,
    hi: 0.962,
    cap: 0.068,
    gain: 0.9,
    none: 0.93,
    most: 0.972,
};

fn mix(from: f32, to: f32, k: f32) -> f32 {
    from + (to - from) * k
}

fn blurred(cells: &Cells, reach: isize, passes: usize) -> Cells {
    let mut cells = *cells;
    let last = SIDE as isize - 1;
    let count = (2 * reach + 1) as f32;
    for step in [1, SIDE].repeat(passes) {
        cells = std::array::from_fn(|i| {
            let at = (i / step % SIDE) as isize;
            let line = i - at as usize * step;
            (-reach..=reach).fold([0.; 3], |sum, d| {
                let c = cells[line + (at + d).clamp(0, last) as usize * step];
                std::array::from_fn(|k| sum[k] + c[k] / count)
            })
        });
    }
    cells
}

/// What a cover is made of.
struct Cover {
    /// Its patches, wide and soft.
    cells: Cells,
    /// Its main colour: each cell counts by how colourful it is.
    main: [f32; 2],
    /// 1 where all its colours are one hue, 0 where they pull apart.
    one: f32,
    /// The darkest and the lightest of it, without the last few cells.
    dim: f32,
    bright: f32,
}

impl Cover {
    fn new(cover: &Cells) -> Self {
        let (mut sum, mut weight, mut square) = ([0.; 2], 1e-6, 1e-6);
        for &[_, a, b] in cover {
            let c = a.hypot(b);
            sum = [sum[0] + a * c, sum[1] + b * c];
            weight += c;
            square += c * c;
        }
        let main = sum.map(|v| v / weight);
        let cells = blurred(cover, 3, 2);
        let mut light = cells.map(|c| c[0]);
        light.sort_by(f32::total_cmp);
        Self {
            main,
            one: (main[0].hypot(main[1]) / (square / weight)).clamp(0., 1.),
            dim: light[light.len() / 25],
            bright: light[light.len() * 24 / 25],
            cells,
        }
    }

    /// The page's colour at one cell. The light stands behind the album and
    /// the first words, and falls off to the corners and to the bar.
    fn cast(&self, i: usize, dark: bool) -> [f32; 3] {
        let tone = if dark { &DARK } else { &LIGHT };
        let [u, v] = [i % SIDE, i / SIDE].map(|n| n as f32 / (SIDE - 1) as f32);
        let [l, a, b] = self.cells[i];
        let glow = glow(u, v);
        // Its own light, stretched over the band, so that a dark cover has
        // depth and a pale one is not one sheet.
        let range = self.bright - self.dim;
        let wide = (range / 0.12).clamp(0., 1.);
        let even = ((l - self.dim) / range.max(0.12)).clamp(0., 1.);
        let own = mix(l, even, 0.55 * wide).clamp(0., 1.);
        let lit = if dark {
            own * (0.45 + 0.8 * glow) + 0.16 * glow
        } else {
            1. - (1. - own) * (0.55 + 0.5 * (1. - glow)) - 0.1 * (1. - glow)
        };
        let mut light = mix(tone.lo, tone.hi, lit.clamp(0., 1.));
        // A cover of one tone has no light of its own. A neutral pool behind
        // the album sets it off.
        let pool = 1. - smooth(((u - 0.38) / 0.62).hypot((v - 0.46) / 0.7));
        let pool = match dark {
            true if l < 0.4 => Some(0.16 + 0.092 * pool),
            false if l > 0.75 => Some(0.958 - 0.042 * pool),
            _ => None,
        };
        light = pool.map_or(light, |pool| mix(light, pool, 1. - wide));

        // A pale or grey part takes the main colour, or it would be a patch.
        let main = self.main[0].hypot(self.main[1]) + 1e-6;
        let pale = (1. - a.hypot(b) / main).clamp(0., 1.);
        let own = 0.88 * (1. - (pale * (0.35 + (l - 0.45).max(0.) * 5.)).min(1.));
        let colour = [mix(self.main[0], a, own), mix(self.main[1], b, own)];
        // A cover of one hue turns a little across the page.
        let across = (u - 0.5) * 0.9 - (v - 0.5) * 0.7;
        let mut colour = turned(colour, self.one.powi(3) * 0.16 * across);
        if dark {
            // A dark orange is brown and a dark yellow is olive. A little to
            // the red they read as embers.
            let hue = colour[1].atan2(colour[0]).to_degrees();
            let warm = smooth((hue - 28.) / 26.) * (1. - smooth((hue - 96.) / 24.));
            colour = turned(colour, -0.19 * warm);
        }
        let full = colour[0].hypot(colour[1]);
        let share = if dark {
            0.72 + 0.4 * glow
        } else {
            0.8 + 0.3 * (1. - glow)
        };
        let seen = ((full - 0.006) / 0.02).clamp(0., 1.);
        let c = ((full * tone.gain).min(tone.cap) * seen * share).min(tone.cap);
        let mut k = if full > 1e-4 { c / full } else { 0. };
        let light = light.clamp(0., tone.most);
        // Never more colour than the screen has at this lightness: a clipped
        // channel turns navy into violet and red into brown.
        for _ in 0..4 {
            let shown = srgb([light, colour[0] * k, colour[1] * k]);
            if shown.iter().all(|v| (1. ..=254.5).contains(v)) {
                break;
            }
            k *= 0.92;
        }
        [light, colour[0] * k, colour[1] * k]
    }
}

fn glow(u: f32, v: f32) -> f32 {
    1. - smooth(((u - 0.4) / 0.72).hypot((v - 0.4) / 0.78))
}

fn turned([a, b]: [f32; 2], by: f32) -> [f32; 2] {
    let (sin, cos) = by.sin_cos();
    [a * cos - b * sin, a * sin + b * cos]
}

/// The colours of the page, and the hue its inks take a little of.
#[derive(Clone, PartialEq)]
pub(crate) struct Ground {
    cells: Cells,
    hue: [f32; 2],
}

impl Ground {
    pub(crate) fn new(cover: Option<&Cells>, t: &Theme, look: &Look) -> Self {
        let plain = |c: Color| {
            let [l, a, b, _] = c.to_oklab();
            Self {
                cells: [[l, a, b]; SIDE * SIDE],
                hue: [0.; 2],
            }
        };
        if t.high_contrast || t.system {
            return plain(t.bg);
        }
        if t.themed {
            // A theme's own ground decides how far a cover may go.
            let Some(band) = look.light.band else {
                return plain(t.bg);
            };
            let cells = if let Some(cover) = cover {
                let wide = blurred(cover, 3, 2);
                if light::monochrome(cover) {
                    light::bar(&wide, band)
                } else {
                    cast(Some(&wide), band)
                }
            } else {
                cast(None, band)
            };
            return Self {
                cells,
                hue: [0.; 2],
            };
        }
        let Some(cover) = cover.map(Cover::new) else {
            let (none, deep) = if t.dark {
                (DARK.none, 0.05)
            } else {
                (LIGHT.none, 0.02)
            };
            let at = |n: usize| n as f32 / (SIDE - 1) as f32;
            return Self {
                cells: std::array::from_fn(|i| {
                    let glow = glow(at(i % SIDE), at(i / SIDE));
                    [none + deep * (glow - 0.6), 0., 0.]
                }),
                hue: [0.; 2],
            };
        };
        let cells = std::array::from_fn(|i| cover.cast(i, t.dark));
        Self {
            cells: blurred(&cells, 1, 1),
            hue: cover.main,
        }
    }

    /// An ink of this lightness with as much of the cover's hue.
    pub(super) fn ink(&self, l: f32, chroma: f32) -> Color {
        let full = self.hue[0].hypot(self.hue[1]);
        let k = ((full - 0.012) / 0.05).clamp(0., 1.) * chroma / full.max(1e-6);
        Color::from_oklab_mapped([l, self.hue[0] * k, self.hue[1] * k, 1.])
    }

    /// The brightest light on the page, for the sound in full screen.
    pub(super) fn shine(&self, dark: bool) -> Color {
        let bright = |c: &[f32; 3]| c[0] + c[1].hypot(c[2]);
        let most = self
            .cells
            .iter()
            .max_by(|a, b| bright(a).total_cmp(&bright(b)));
        let [l, a, b] = most.copied().unwrap_or_default();
        let (l, k, alpha) = if dark {
            ((l + 0.24).clamp(0.5, 0.66), 1.25, 0.5)
        } else {
            (0.985, 0.6, 0.8)
        };
        Color::from_oklab_mapped([l, a * k, b * k, 1.]).alpha(alpha)
    }

    /// What stands on the page's foot: its colour there, a little lighter.
    pub(super) fn raised(&self, dark: bool) -> Color {
        let foot = &self.cells[SIDE * SIDE / 2..];
        let [l, a, b] = foot.iter().fold([0.; 3], |sum, c| {
            std::array::from_fn(|k| sum[k] + c[k] / foot.len() as f32)
        });
        let (l, k) = if dark {
            ((l + 0.042).min(0.37), 1.)
        } else {
            ((l + 0.029).min(0.985), 0.55)
        };
        Color::from_oklab_mapped([l, a * k, b * k, 1.])
    }

    /// A smooth curve between the cells, sampled separably onto the `WIDE x HIGH`
    /// grid so straight lines do not show the `SIDE x SIDE` lattice.
    fn painted(&self) -> Arc<[[f32; 3]]> {
        let last = SIDE - 1;
        let place = |i: usize, n: usize| {
            let t = i as f32 / (n - 1) as f32 * last as f32;
            let base = (t as usize).min(last - 1);
            let t = t - base as f32;
            let (a, b) = (t * t, t * t * t);
            let shares = [
                1. - 3. * t + 3. * a - b,
                4. - 6. * a + 3. * b,
                1. + 3. * t + 3. * a - 3. * b,
                b,
            ]
            .map(|v| v / 6.);
            let near = std::array::from_fn(|k| (base + k).saturating_sub(1).min(last));
            (near, shares)
        };
        let across: [([usize; 4], [f32; 4]); WIDE] = std::array::from_fn(|x| place(x, WIDE));
        let mut out = Vec::with_capacity(WIDE * HIGH);
        let mut row = [[0.; 3]; SIDE];
        for y in 0..HIGH {
            let (ys, down) = place(y, HIGH);
            for (x, cell) in row.iter_mut().enumerate() {
                let mut sum = [0.; 3];
                for (&ry, &w) in ys.iter().zip(&down) {
                    let c = self.cells[ry * SIDE + x];
                    sum = [sum[0] + c[0] * w, sum[1] + c[1] * w, sum[2] + c[2] * w];
                }
                *cell = sum;
            }
            for &(xs, weights) in &across {
                let mut sum = [0.; 3];
                for (&rx, &w) in xs.iter().zip(&weights) {
                    let c = row[rx];
                    sum = [sum[0] + c[0] * w, sum[1] + c[1] * w, sum[2] + c[2] * w];
                }
                out.push(sum);
            }
        }
        out.into()
    }

    /// The lightest patch on a dark page, or the darkest on a light one.
    pub(super) fn hardest(&self, dark: bool) -> Color {
        self.cells
            .iter()
            .map(|&[l, a, b]| Color::from_oklab_mapped([l, a, b, 1.]))
            .reduce(|worst, c| {
                if (c.luminance() > worst.luminance()) == dark {
                    c
                } else {
                    worst
                }
            })
            .unwrap()
    }

    /// The lowest contrast an ink has anywhere on it.
    #[cfg(test)]
    pub(super) fn least(&self, ink: Color) -> f32 {
        let on = |&[l, a, b]: &[f32; 3]| {
            let ground = Color::from_oklab_mapped([l, a, b, 1.]).luminance() + 0.05;
            let ink = ink.luminance() + 0.05;
            ink.max(ground) / ink.min(ground)
        };
        self.cells.iter().map(on).fold(f32::INFINITY, f32::min)
    }

    /// Contrast on the finished picture, including its grain and the text's opacity.
    #[cfg(test)]
    pub(super) fn printed(&self, ink: Color) -> f32 {
        let rgba = grained(&self.painted(), [256, 384]);
        rgba.as_chunks::<4>()
            .0
            .iter()
            .map(|&[r, g, b, _]| {
                let ground = Color::srgb_u8(r, g, b);
                crate::ui::contrast(ground, crate::ui::look::laid(ground, ink))
            })
            .fold(f32::INFINITY, f32::min)
    }
}

/// Straight sRGB, from 0 to 255 where the screen has the colour.
fn srgb([l, a, b]: [f32; 3]) -> [f32; 3] {
    let x = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let y = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let z = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    [
        4.076_741_7 * x - 3.307_711_6 * y + 0.230_969_94 * z,
        -1.268_438 * x + 2.609_757_4 * y - 0.341_319_4 * z,
        -0.004_196_086 * x - 0.703_418_6 * y + 1.707_614_7 * z,
    ]
    .map(|v| {
        let v = if v <= 0.003_130_8 {
            12.92 * v
        } else {
            1.055 * v.powf(1. / 2.4) - 0.055
        };
        v * 255.
    })
}

fn bytes(cell: [f32; 3]) -> [u8; 3] {
    srgb(cell).map(|v| (v + 0.5) as u8)
}

/// The page at rest, a point for every two of the window. A dark ground has few
/// steps of 8 bits for its whole width. A fixed noise before the rounding turns
/// their edges into a grain that is too fine to see.
fn grained(cells: &[[f32; 3]], [w, h]: [usize; 2]) -> Vec<u8> {
    let cells: Vec<_> = cells.iter().map(|&cell| srgb(cell)).collect();
    let place = |i: usize, n: usize, count: usize| {
        let at = i as f32 / (n - 1) as f32 * (count - 1) as f32;
        let from = (at as usize).min(count - 2);
        (from, at - from as f32)
    };
    let across: Vec<_> = (0..w)
        .map(|x| {
            let (from, k) = place(x, w, WIDE);
            (from, k, 0.067_110_56 * x as f32)
        })
        .collect();
    let mut line = [[0.; 3]; WIDE];
    let mut out = vec![0u8; w * h * 4];
    for (y, row) in out.chunks_exact_mut(w * 4).enumerate() {
        let (from, ky) = place(y, h, HIGH);
        let row_a = &cells[from * WIDE..(from + 1) * WIDE];
        let row_b = &cells[(from + 1) * WIDE..(from + 2) * WIDE];
        for x in 0..WIDE {
            let (a, b) = (row_a[x], row_b[x]);
            line[x] = [
                mix(a[0], b[0], ky),
                mix(a[1], b[1], ky),
                mix(a[2], b[2], ky),
            ];
        }
        let y_term = 0.005_837_15 * y as f32;
        let (pixels, _) = row.as_chunks_mut::<4>();
        for (&(from, kx, x_term), px) in across.iter().zip(pixels) {
            let (a, b) = (line[from], line[from + 1]);
            let noise = crate::ui::light::noise(x_term + y_term);
            *px = [
                (mix(a[0], b[0], kx) + noise) as u8,
                (mix(a[1], b[1], kx) + noise) as u8,
                (mix(a[2], b[2], kx) + noise) as u8,
                255,
            ];
        }
    }
    out
}

/// A light that spreads from the middle of a cover: how far it is there, seen
/// from any place of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spread {
    pub from: [f32; 2],
    /// The farthest corner is this far away.
    pub far: f32,
    /// 0 nowhere, 1 everywhere.
    pub way: f32,
}

impl Spread {
    pub(super) fn new(from: [f32; 2], [w, h]: [f32; 2]) -> Self {
        let corners = [[0., 0.], [w, 0.], [0., h], [w, h]];
        let far = corners.map(|[x, y]: [f32; 2]| (x - from[0]).hypot(y - from[1]));
        Self {
            from,
            far: far.into_iter().fold(0., f32::max),
            way: 0.,
        }
    }

    pub(super) fn at_way(self, way: f32) -> Self {
        Self { way, ..self }
    }

    pub(crate) fn at(&self, x: f32, y: f32) -> f32 {
        if self.way >= 1. {
            return 1.;
        }
        let band = self.far * 0.34;
        let away = (x - self.from[0]).hypot(y - self.from[1]);
        smooth((self.way * (self.far + band) - away) / band)
    }
}

/// This song's colours on their way over what was shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Turn {
    /// The middle of the cover they leave from.
    pub from: [f32; 2],
    pub way: Way,
}

impl Turn {
    /// How much of the new colour each place of a window has.
    pub(super) fn over(self, window: [f32; 2]) -> impl Fn(f32, f32) -> f32 {
        let Spread { from, far, .. } = Spread::new(self.from, window);
        move |x, y| {
            let away = (x - from[0]).hypot(y - from[1]) / far;
            self.way.share(Change::PAGE, away)
        }
    }
}

/// The resting picture, kept across openings while song, theme and size stay the same.
struct Rest {
    rev: u64,
    size: [usize; 2],
    pixels: Pixels,
}

/// Resting picture being painted off the window's thread.
struct Pending {
    rev: u64,
    size: [usize; 2],
    handle: JoinHandle<Vec<u8>>,
    /// The resized view can take this handle before the worker finishes.
    bound: Option<Pixels>,
}

/// The ground as it is drawn.
#[derive(Default)]
pub(crate) struct Light(RefCell<Drawn>);

#[derive(Default)]
struct Drawn {
    rev: u64,
    now: Option<(Ground, Arc<[[f32; 3]]>)>,
    /// What the present song's light spreads over.
    before: Vec<[f32; 3]>,
    /// The two as they were last drawn together.
    mixed: Vec<[f32; 3]>,
    /// The small picture painted from frame to frame while moving.
    moving: Option<Pixels>,
    spare: Vec<u8>,
    /// The finer resting picture, separate so closing does not overwrite it.
    rest: Option<Rest>,
    pending: Option<Pending>,
    showing_rest: bool,
    drawn: Option<(Option<Spread>, Option<Turn>, [usize; 2])>,
}

// Quantize the resting picture so most window sizes share one.
fn rest_size(window: [f32; 2]) -> [usize; 2] {
    window.map(|v| (v / 256.).ceil().max(1.) as usize * 128)
}

impl Drawn {
    fn has_rest(&self, size: [usize; 2]) -> bool {
        self.rest
            .as_ref()
            .is_some_and(|r| r.rev == self.rev && r.size == size && !r.pixels.needs_reload())
    }

    fn store_rest(
        &mut self,
        rev: u64,
        size: [usize; 2],
        rgba: Vec<u8>,
        bound: Option<Pixels>,
        wake: Option<crate::Wake>,
    ) {
        // Release the CPU RGBA buffer once uploaded to the GPU atlas; reload on
        // demand if Rune evicts the slot or rebuilds the device.
        let [w, h] = size.map(|v| v as u32);
        let pixels = if let Some(pixels) = bound {
            pixels.set_gpu_only(w, h, rgba);
            pixels
        } else {
            Pixels::from_rgba_gpu_only(w, h, rgba)
        };
        if let Some(wake) = wake {
            pixels.on_reload(move |_| wake());
        }
        self.rest = Some(Rest { rev, size, pixels });
    }

    fn start_rest(&mut self, size: [usize; 2]) {
        let Some((_, cells)) = &self.now else { return };
        let cells = Arc::clone(cells);
        self.pending = Some(Pending {
            rev: self.rev,
            size,
            handle: thread::spawn(move || grained(&cells, size)),
            bound: None,
        });
    }

    fn harvest_pending(&mut self, size: [usize; 2], wake: Option<&crate::Wake>) {
        if self
            .pending
            .as_ref()
            .is_some_and(|p| p.handle.is_finished())
        {
            let p = self.pending.take().unwrap();
            if p.rev == self.rev
                && p.size == size
                && let Ok(rgba) = p.handle.join()
            {
                self.store_rest(p.rev, p.size, rgba, p.bound, wake.cloned());
            }
        }
    }
}

impl Light {
    /// The page has these colours from now on. Whether they are new.
    pub(super) fn set(&self, ground: Ground) -> bool {
        let mut d = self.0.borrow_mut();
        if d.now.as_ref().is_some_and(|(g, _)| *g == ground) {
            return false;
        }
        let cells = ground.painted();
        let old = d.now.replace((ground, cells));
        d.rev = d.rev.wrapping_add(1);
        d.rest = None;
        d.pending = None;
        // A song that is skipped on its way leaves what was seen of it.
        d.before = match std::mem::take(&mut d.mixed) {
            mixed if !mixed.is_empty() => mixed,
            _ => old.map_or_else(Vec::new, |(_, cells)| cells.to_vec()),
        };
        d.drawn = None;
        true
    }

    /// Release cached resting and transition buffers when the window is hidden.
    pub(super) fn trim(&self) {
        let mut d = self.0.borrow_mut();
        d.rest = None;
        d.pending = None;
        d.moving = None;
        d.spare = Vec::new();
        d.before = Vec::new();
        d.mixed = Vec::new();
        d.drawn = None;
    }

    /// On resize, let the worker paint while the window lays out. Keep the
    /// previous picture until paint joins the worker before presentation.
    pub(super) fn resize(&self, window: [f32; 2]) {
        let size = rest_size(window);
        let mut d = self.0.borrow_mut();
        if d.showing_rest
            && d.pending.is_none()
            && d.rest
                .as_ref()
                .is_some_and(|r| r.rev == d.rev && r.size != size)
        {
            d.start_rest(size);
        }
    }

    /// Paint it: how far the page itself is open, and how far this song's
    /// colours have spread over those of the one before.
    pub(super) fn paint(
        &self,
        open: Option<Spread>,
        turn: Option<Turn>,
        [w, h]: [f32; 2],
        wake: Option<crate::Wake>,
    ) {
        let mut d = self.0.borrow_mut();
        let turn = turn.filter(|_| !d.before.is_empty());
        let rests = open.is_none() && turn.is_none();
        let rsize = rest_size([w, h]);
        d.harvest_pending(rsize, wake.as_ref());
        if rests {
            d.showing_rest = true;
            d.before = Vec::new();
            d.mixed = Vec::new();
            d.drawn = Some((open, turn, rsize));
            if let Some(r) = d.rest.as_ref()
                && r.rev == d.rev
                && r.size == rsize
            {
                if !r.pixels.take_reload_requested() {
                    return;
                }
                if let Some((_, cells)) = &d.now {
                    let rgba = grained(cells, rsize);
                    r.pixels
                        .set_gpu_only(rsize[0] as u32, rsize[1] as u32, rgba);
                }
                return;
            }
            if let Some(p) = d.pending.take()
                && p.rev == d.rev
                && p.size == rsize
                && let Ok(rgba) = p.handle.join()
            {
                d.store_rest(p.rev, p.size, rgba, p.bound, wake);
                return;
            }
            // Drop any stale size before allocating the new one.
            d.rest = None;
            let Some((_, cells)) = &d.now else {
                return;
            };
            let rgba = grained(cells, rsize);
            let rev = d.rev;
            d.store_rest(rev, rsize, rgba, None, wake);
            return;
        }

        // Start building the resting picture off the UI thread after the first
        // opening frame, so frame 0 pays no spawn cost and rest is ready well
        // before the movement finishes.
        if d.drawn.is_some()
            && !d.has_rest(rsize)
            && !d
                .pending
                .as_ref()
                .is_some_and(|p| p.rev == d.rev && p.size == rsize)
        {
            d.rest = None;
            d.start_rest(rsize);
        }

        d.showing_rest = false;
        let drawn = Some((open, turn, [WIDE, HIGH]));
        if d.drawn == drawn {
            return;
        }
        d.drawn = drawn;
        let Drawn {
            now: Some((_, cells)),
            before,
            mixed,
            moving,
            spare,
            ..
        } = &mut *d
        else {
            return;
        };
        let mut out = std::mem::take(spare);
        out.clear();
        if out.capacity() < WIDE * HIGH * 4 {
            out.reserve_exact(WIDE * HIGH * 4);
        }
        mixed.clear();
        let turn = turn.map(|turn| turn.over([w, h]));
        for (i, &cell) in cells.iter().enumerate() {
            let x = (i % WIDE) as f32 / (WIDE - 1) as f32 * w;
            let y = (i / WIDE) as f32 / (HIGH - 1) as f32 * h;
            let (mut cell, mut alpha) = (cell, 1.);
            // The edge of a light is a little brighter than what it leaves.
            let up = if cell[0] < 0.5 { 0.1 } else { -0.02 };
            if let Some(share) = &turn {
                cell = Change::between(before[i], cell, share(x, y));
                mixed.push(cell);
            }
            if let Some(open) = open {
                alpha = open.at(x, y);
                cell[0] += 4. * alpha * (1. - alpha) * (1. - open.way) * up;
            }
            out.extend(bytes(cell));
            out.push((alpha * 255. + 0.5) as u8);
        }
        match moving {
            Some(pixels) => *spare = pixels.replace(WIDE as u32, HIGH as u32, out),
            None => *moving = Some(Pixels::from_rgba(WIDE as u32, HIGH as u32, out)),
        }
    }

    /// At a resting size the view can already bind the right handle.
    /// The worker's handle starts empty. Paint fills it before presentation.
    pub(super) fn for_resize(&self, window: [f32; 2]) -> Option<Pixels> {
        let mut d = self.0.borrow_mut();
        if !d.showing_rest {
            return None;
        }
        let size = rest_size(window);
        if d.has_rest(size) {
            return d.rest.as_ref().map(|r| r.pixels.clone());
        }
        let rev = d.rev;
        let work = d
            .pending
            .as_mut()
            .filter(|p| p.rev == rev && p.size == size)?;
        Some(work.bound.get_or_insert_with(Pixels::new).clone())
    }

    pub(super) fn pixels(&self) -> Option<Pixels> {
        let d = self.0.borrow();
        if d.showing_rest {
            if let Some(pixels) = d.pending.as_ref().and_then(|p| p.bound.as_ref()) {
                return Some(pixels.clone());
            }
            d.rest.as_ref().map(|r| r.pixels.clone())
        } else {
            d.moving.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_monochrome_page_keeps_the_bars_hue_and_its_own_lightness() {
        use featherplay_store::{ColourTheme, Settings};

        for colour_theme in [ColourTheme::CatppuccinMocha, ColourTheme::CatppuccinLatte] {
            let t = Theme::new(
                &Settings {
                    colour_theme,
                    ..Settings::default()
                },
                true,
            );
            let look = Look::new(&t);
            let band = look.light.band.unwrap();
            let mut cover: Cells =
                std::array::from_fn(|i| [if i % SIDE < 12 { 0.1 } else { 0.9 }, 0., 0.]);
            let page = Ground::new(Some(&cover), &t, &look);
            let wide = blurred(&cover, 3, 2);
            let lit = light::bar(&wide, band);
            let grey = cast(Some(&wide), band);
            assert!(page.cells == lit);
            assert!(page.cells.iter().zip(grey).all(|(c, old)| c[0] == old[0]));
            // A small mark can disappear in the blur. It still belongs to the cover.
            cover[SIDE * SIDE / 2 + SIDE / 2][1] = 0.12;
            let page = Ground::new(Some(&cover), &t, &look);
            let wide = blurred(&cover, 3, 2);
            assert!(light::monochrome(&wide));
            assert!(page.cells == cast(Some(&wide), band));
        }
    }

    #[test]
    fn reopening_keeps_the_resting_picture_and_updates_on_song_or_size_change() {
        let t = Theme::new(&Default::default(), true);
        let look = Look::new(&t);
        let a = Ground::new(Some(&[[0.3, 0.05, -0.04]; SIDE * SIDE]), &t, &look);
        let b = Ground::new(Some(&[[0.6, -0.04, 0.06]; SIDE * SIDE]), &t, &look);
        let light = Light::default();
        assert!(light.set(a.clone()));
        let window = [2560., 1440.];
        let spread = Spread::new([100., 1400.], window);

        // Open (frames 0, 1, rest) -> close -> reopen -> rest: same resting Pixels reused.
        light.paint(Some(spread.at_way(0.05)), None, window, None);
        light.paint(Some(spread.at_way(0.1)), None, window, None);
        light.paint(None, None, window, None);
        let rest_a = light.pixels().unwrap();
        assert_eq!(rest_a.size(), (1280, 768));
        assert_eq!(
            (
                light.0.borrow().before.capacity(),
                light.0.borrow().mixed.capacity()
            ),
            (0, 0)
        );
        light.paint(Some(spread.at_way(1.)), None, window, None);
        assert_eq!(light.pixels().unwrap().size(), (WIDE as u32, HIGH as u32));
        light.paint(Some(spread.at_way(0.5)), None, window, None);
        assert_eq!(light.pixels().unwrap().size(), (WIDE as u32, HIGH as u32));
        assert!(!light.set(a));
        light.paint(None, None, window, None);
        assert_eq!(light.pixels().unwrap().signature(), rest_a.signature());

        // Layout can start the replacement, but only paint can show it.
        light.resize(window);
        assert!(light.0.borrow().pending.is_none());
        light.resize([1100., 760.]);
        assert_eq!(light.0.borrow().pending.as_ref().unwrap().size, [640, 384]);
        assert_eq!(light.pixels().unwrap().signature(), rest_a.signature());
        let next = light.for_resize([1100., 760.]).unwrap();
        assert_eq!(next.size(), (0, 0));
        assert_eq!(light.pixels().unwrap().signature(), next.signature());
        light.paint(None, None, [1100., 760.], None);
        assert_eq!(light.pixels().unwrap().signature(), next.signature());
        let small = light.pixels().unwrap();
        assert_eq!(small.size(), (640, 384));
        assert_ne!(small.signature(), rest_a.signature());

        // Song change builds a new resting picture and never leaves the old one.
        assert!(light.set(b));
        light.paint(None, None, [1100., 760.], None);
        let rest_b = light.pixels().unwrap();
        assert_eq!(rest_b.size(), (640, 384));
        assert_ne!(rest_b.signature(), small.signature());
    }

    #[test]
    fn trim_releases_buffers_and_next_paint_rebuilds_rest() {
        let t = Theme::new(&Default::default(), true);
        let look = Look::new(&t);
        let a = Ground::new(Some(&[[0.3, 0.05, -0.04]; SIDE * SIDE]), &t, &look);
        let light = Light::default();
        assert!(light.set(a));
        let window = [1280., 800.];
        let spread = Spread::new([100., 760.], window);

        light.paint(Some(spread.at_way(0.5)), None, window, None);
        light.paint(None, None, window, None);
        let first = light.pixels().unwrap();
        assert_eq!(first.size(), (640, 512));

        light.trim();
        assert!(light.pixels().is_none());
        {
            let d = light.0.borrow();
            assert_eq!(
                (d.spare.capacity(), d.before.capacity(), d.mixed.capacity()),
                (0, 0, 0)
            );
        }

        light.paint(None, None, window, None);
        let rebuilt = light.pixels().unwrap();
        assert_eq!(rebuilt.size(), (640, 512));
        assert_ne!(rebuilt.signature(), first.signature());
    }
}
