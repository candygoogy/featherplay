//! Home and Now playing share a blurred, tone-mapped sleeve. Its backing
//! pixels stay small and independent of window size and zoom.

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

/// The bar and the song page start with the same small copy of the playing
/// sleeve. Keep just that copy, even when the full picture leaves the cache.
#[derive(Default)]
pub(super) struct Sample {
    of: Option<(u64, u64)>,
    image: RgbaImage,
}

impl Sample {
    pub(super) fn bytes(&self) -> usize {
        self.image.as_raw().len()
    }

    pub(super) fn light(&mut self, pixels: &Pixels, soft: bool) -> Option<Cells> {
        // A sharper cover may arrive in the same Pixels handle.
        let of = pixels.signature();
        if self.of != Some(of) {
            self.image = pixels.with_rgba(|w, h, bytes| {
                let image = image::ImageBuffer::<Rgba<u8>, _>::from_raw(w, h, bytes)?;
                Some(small(&image))
            })??;
            self.of = Some(of);
        }
        Some(patches(&self.image, soft))
    }
}

fn small(cover: &impl GenericImageView<Pixel = Rgba<u8>>) -> RgbaImage {
    let n = SIDE as u32;
    imageops::resize(cover, n, n, imageops::FilterType::Triangle)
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
