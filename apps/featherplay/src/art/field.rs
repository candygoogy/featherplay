//! Home and Now playing share a blurred, tone-mapped sleeve. Its backing
//! pixels stay small and independent of window size and zoom.

use std::thread::{self, JoinHandle};

use image::{GenericImageView, Rgba, RgbaImage, imageops};
use rune::{Color, El, Pixels, el};

use crate::ui::light::{Cells, SIDE, monochrome};

pub(super) const BYTES: usize = SIDE * SIDE * 4 * 2;

pub(crate) struct Field {
    pub mean: Color,
    pub grey: bool,
    pub pixels: Pixels,
}

impl crate::State {
    /// A featured pick can become the playing sleeve without changing its light.
    pub(crate) fn prepare_pick_field(&mut self) -> bool {
        if self.theme.high_contrast || self.current().is_some() {
            return false;
        }
        let Some(url) = crate::home::pick_cover(self).and_then(crate::home::cover_url) else {
            return false;
        };
        let Some((key, entry)) = self.art.entries.get_key_value(url.as_ref()) else {
            return false;
        };
        if entry
            .ready
            .as_ref()
            .is_none_or(|cover| cover.fields.is_some())
        {
            return false;
        }
        let key = key.clone();
        super::prepare_field(self, &key);
        self.cover_field(&key).is_some()
    }

    pub(crate) fn cover_field(&self, url: &str) -> Option<&Field> {
        if self.theme.high_contrast {
            return None;
        }
        let cover = self.art.entries.get(url)?.ready.as_ref()?;
        Some(&cover.fields.as_ref()?[usize::from(!self.theme.dark)])
    }
}

impl Field {
    pub fn background(&self, width: f32, height: f32) -> El {
        self.slice(width, height, 0., 0.)
    }

    pub fn slice(&self, width: f32, height: f32, x: f32, y: f32) -> El {
        // Keep the centre 80% of the longer side, as in the original player.
        let side = width.max(height) / 0.8;
        el().absolute((width - side) / 2. - x, (height - side) / 2. - y)
            .size(side, side)
            .pixels(&self.pixels)
    }
}

/// Which picture a `Pixels` holds.
type Signature = (u64, u64);

/// The bar and the song page start with the same small copy of the playing
/// sleeve. Keep just that copy, even when the full picture leaves the cache.
#[derive(Default)]
pub(super) struct Sample {
    of: Option<Signature>,
    image: RgbaImage,
    /// The same of a sharper cover, on its way before anything asks for it.
    ahead: Option<(Signature, JoinHandle<Option<RgbaImage>>)>,
}

#[cfg(test)]
thread_local! {
    /// How many of them this thread made itself.
    static MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn made() -> usize {
    MADE.get()
}

impl Sample {
    pub(super) fn bytes(&self) -> usize {
        self.image.as_raw().len()
    }

    pub(super) fn light(&mut self, pixels: &Pixels, soft: bool) -> Option<Cells> {
        // A sharper cover may arrive in the same Pixels handle.
        let of = pixels.signature();
        if self.of != Some(of) {
            let ahead = self.ahead.take().filter(|(ahead, _)| *ahead == of);
            let ahead = ahead.and_then(|(_, made)| made.join().ok().flatten());
            self.image = match ahead {
                Some(image) => image,
                None => pixels.with_rgba(|w, h, bytes| {
                    #[cfg(test)]
                    MADE.set(MADE.get() + 1);
                    let image = image::ImageBuffer::<Rgba<u8>, _>::from_raw(w, h, bytes)?;
                    Some(triangle(&image, SIDE as u32))
                })??,
            };
            self.of = Some(of);
        }
        Some(patches(&self.image, soft))
    }

    /// Make it on another thread, so that a page that opens later only takes it.
    pub(super) fn prepare(&mut self, pixels: &Pixels) {
        let of = pixels.signature();
        if self.of == Some(of) || self.ahead.as_ref().is_some_and(|(ahead, _)| *ahead == of) {
            return;
        }
        let pixels = pixels.clone();
        let made = thread::spawn(move || {
            // The window may draw the picture meanwhile, so give it back at once.
            let copy = pixels.with_rgba(|w, h, bytes| RgbaImage::from_raw(w, h, bytes.to_vec()));
            Some(triangle(&copy??, SIDE as u32))
        });
        self.ahead = Some((of, made));
    }
}

fn small(cover: &impl GenericImageView<Pixel = Rgba<u8>>) -> RgbaImage {
    let n = SIDE as u32;
    imageops::resize(cover, n, n, imageops::FilterType::Triangle)
}

/// For both the playing light and the worker's smaller covers. Use the
/// same triangle weights on both axes and keep only one filtered row.
/// Preserve the vertical-first order and round only after the second pass.
pub(super) fn triangle(
    image: &image::ImageBuffer<Rgba<u8>, impl std::ops::Deref<Target = [u8]>>,
    n: u32,
) -> RgbaImage {
    let side = image.width() as usize;
    if image.width() <= n || image.height() != image.width() {
        return imageops::resize(image, n, n, imageops::FilterType::Triangle);
    }
    let scale = side as f32 / n as f32;
    let mut weights = Vec::with_capacity(2 * (side + n as usize));
    let mut spans = Vec::with_capacity(n as usize);
    for i in 0..n {
        let centre = (i as f32 + 0.5) * scale;
        let start = (centre - scale).floor() as usize;
        let end = side.min((centre + scale).ceil() as usize);
        let at = weights.len();
        weights.extend((start..end).map(|p| {
            let distance = (p as f32 - (centre - 0.5)) / scale;
            (1. - distance.abs()).max(0.)
        }));
        let sum = weights[at..].iter().sum::<f32>();
        for weight in &mut weights[at..] {
            *weight /= sum;
        }
        spans.push((start, at..weights.len()));
    }
    let taps = || spans.iter().map(|(i, r)| (*i, &weights[r.clone()]));
    let mut out = RgbaImage::new(n, n);
    let mut row = vec![[0.; 4]; side];
    for (dest, (y, vertical)) in out.rows_mut().zip(taps()) {
        row.fill([0.; 4]);
        let lines = image.as_raw()[y * side * 4..].chunks_exact(side * 4);
        for (src, &weight) in lines.zip(vertical) {
            for (sum, &value) in row.as_flattened_mut().iter_mut().zip(src) {
                *sum += f32::from(value) * weight;
            }
        }
        for (pixel, (x, horizontal)) in dest.zip(taps()) {
            let mut sum = [0.; 4];
            for (src, &weight) in row[x..].iter().zip(horizontal) {
                for c in 0..4 {
                    sum[c] += src[c] * weight;
                }
            }
            *pixel = Rgba(sum.map(byte));
        }
    }
    out
}

fn lab(px: &[[f32; 3]]) -> Cells {
    std::array::from_fn(|i| {
        let [l, a, b, _] = rgb(px[i]).to_oklab();
        [l, a, b]
    })
}

/// The cover as a few soft patches of colour. `light::cast` makes the song's
/// light from them.
pub(crate) fn cells(cover: &impl GenericImageView<Pixel = Rgba<u8>>) -> Cells {
    patches(&small(cover), true)
}

fn patches(image: &RgbaImage, soft: bool) -> Cells {
    let mut px: Vec<_> = image
        .pixels()
        .map(|p| [p[0], p[1], p[2]].map(f32::from))
        .collect();
    if !soft {
        return lab(&px);
    }
    // Three 7-tap box passes match the original radius. Repeat the edge
    // texel so the sides never pick up a dark border.
    for _ in 0..3 {
        for along in [true, false] {
            for k in 0..SIDE {
                let at = |i| if along { k * SIDE + i } else { i * SIDE + k };
                let row: [_; SIDE + 6] =
                    std::array::from_fn(|i| px[at(i.saturating_sub(3).min(SIDE - 1))]);
                for (i, window) in row.windows(7).enumerate() {
                    px[at(i)] =
                        std::array::from_fn(|c| window.iter().map(|v| v[c]).sum::<f32>() / 7.);
                }
            }
        }
    }
    lab(&px)
}

fn byte(v: f32) -> u8 {
    v.round().clamp(0., 255.) as u8
}

fn rgb([r, g, b]: [f32; 3]) -> Color {
    Color::srgb_u8(byte(r), byte(g), byte(b))
}

pub(super) fn fields(cover: &impl GenericImageView<Pixel = Rgba<u8>>) -> [Field; 2] {
    fields_from(&cells(cover))
}

pub(super) fn fields_from(lab: &Cells) -> [Field; 2] {
    let n = SIDE as u32;
    let grey = monochrome(lab);
    let (main, _) = crate::ui::light::colour(lab);
    let (cos, sin) = crate::ui::light::paper(main);
    [true, false].map(|dark| {
        let mut bytes = Vec::with_capacity(SIDE * SIDE * 4);
        let mut sum = [0.; 3];
        for (i, &[l, a, b]) in lab.iter().enumerate() {
            let c = a.hypot(b).max(f32::EPSILON);
            let (light, k) = if dark {
                (0.17 + 0.19 * l, c.min(0.10) / c)
            } else {
                (0.87 + 0.08 * l, (c * 0.6).min(0.055) / c)
            };
            let toned = Color::from_oklab_mapped([
                light,
                (a * cos - b * sin) * k,
                (b * cos + a * sin) * k,
                1.,
            ])
            .premul_srgb(1.);
            if (4..20).contains(&(i / SIDE)) && (2..22).contains(&(i % SIDE)) {
                for j in 0..3 {
                    sum[j] += toned[j];
                }
            }
            bytes.extend(toned.map(|v| byte(v * 255.)));
        }
        Field {
            grey,
            mean: rgb(sum.map(|v| v * 255. / (16. * 20.))),
            pixels: Pixels::from_rgba(n, n, bytes),
        }
    })
}

#[test]
fn the_playing_sleeve_matches_a_triangle_resize_byte_for_byte() {
    let mut sample = Sample::default();
    let pixels = Pixels::default();
    for (w, h) in [(25, 25), (120, 120), (226, 226), (448, 448), (44, 37)] {
        let image = RgbaImage::from_fn(w, h, |x, y| {
            Rgba([x as u8, y as u8, (x * y) as u8, (x ^ y) as u8])
        });
        let expected = small(&image);
        pixels.set(w, h, image.into_raw());
        sample.light(&pixels, true).unwrap();
        assert_eq!(sample.image, expected, "{w} by {h}");
    }
}

#[test]
fn a_large_sleeve_keeps_the_same_colours_and_row_pixels() {
    let image = RgbaImage::from_fn(800, 800, |x, y| {
        Rgba([x as u8, y as u8, (x * y) as u8, (x ^ y) as u8])
    });
    for n in [48, 64, 104, 224] {
        let expected = imageops::resize(&image, n, n, imageops::FilterType::Triangle);
        assert!(triangle(&image, n) == expected, "at {n} px");
    }
}

#[test]
fn a_sample_made_ahead_is_the_same_and_only_for_its_picture() {
    let pixels = Pixels::default();
    let mut ahead = Sample::default();
    for (side, prepared) in [(448, false), (600, true)] {
        let image = RgbaImage::from_fn(side, side, |x, y| {
            Rgba([x as u8, y as u8, (x * y) as u8, side as u8])
        });
        if !prepared {
            ahead.prepare(&pixels);
        }
        pixels.set(side, side, image.into_raw());
        if prepared {
            ahead.prepare(&pixels);
        }
        let before = made();
        let light = ahead.light(&pixels, false).unwrap();
        assert_eq!(made() - before, usize::from(!prepared), "{side}");
        let mut plain = Sample::default();
        assert!(light == plain.light(&pixels, false).unwrap());
        assert_eq!(ahead.image, plain.image, "{side}");
        // It is here now, so there is nothing to prepare.
        ahead.prepare(&pixels);
        assert!(ahead.ahead.is_none());
    }
}

#[test]
fn a_new_picture_in_the_same_handle_changes_both_lights() {
    let mut sample = Sample::default();
    let pixels = Pixels::default();
    let side = SIDE as u32;
    for red in [0, 255] {
        let mut image = RgbaImage::from_pixel(side, side, Rgba([128, 128, 128, 255]));
        image.put_pixel(0, 0, Rgba([red, 0, 0, 255]));
        pixels.set(side, side, image.as_raw().clone());
        let soft = sample.light(&pixels, true).unwrap();
        let plain = sample.light(&pixels, false).unwrap();
        assert_eq!(sample.bytes(), SIDE * SIDE * 4);
        let [l, a, b, _] = Color::srgb_u8(red, 0, 0).to_oklab();
        assert_eq!(plain[0], [l, a, b]);
        assert_ne!(plain[0], soft[0]);
        assert!(soft == cells(&image));
    }
}

#[test]
fn a_coloured_corner_counts_even_on_a_grey_sleeve() {
    let mut image = image::RgbaImage::from_pixel(24, 24, Rgba([128, 128, 128, 255]));
    assert!(fields(&image).iter().all(|field| field.grey));
    for y in 0..4 {
        for x in 0..4 {
            image.put_pixel(x, y, Rgba([255, 0, 0, 255]));
        }
    }
    assert!(fields(&image).iter().all(|field| !field.grey));
}
