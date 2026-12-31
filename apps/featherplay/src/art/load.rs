use std::cell::{OnceCell, RefCell};
use std::io::Cursor;
use std::sync::Arc;

use featherplay_controller::{catalog::Source, task::blocking};
use image::{
    DynamicImage, GenericImageView, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage,
    imageops,
};
use rune::{Color, Pixels};
use tokio::sync::{Semaphore, SemaphorePermit};

use super::Crop;

#[cfg(all(test, not(feature = "probe")))]
#[path = "load/live/flight.rs"]
mod flight;
#[cfg(any(all(test, feature = "probe"), not(any(test, feature = "probe"))))]
mod live;
#[cfg(not(any(test, feature = "probe")))]
pub(super) use live::{Disk, warm};
#[cfg(any(test, not(feature = "probe")))]
mod url;

const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_SIDE: u32 = 8192;
const MAX_PIXELS: u64 = 4096 * 4096;
const MAX_DECODED: u64 = 32 * 1024 * 1024;
pub(super) const AT_ONCE: usize = 4;
pub(super) static WORKERS: Semaphore = Semaphore::const_new(AT_ONCE);
/// Downloads have their own limit, so a slow one holds up neither the covers
/// on disk nor a decode slot.
#[cfg(any(test, not(feature = "probe")))]
pub(super) const DOWNLOAD_AT_ONCE: usize = 12;
#[cfg(not(any(test, feature = "probe")))]
pub(super) static DOWNLOADS: Semaphore = Semaphore::const_new(DOWNLOAD_AT_ONCE);

#[cfg(any(test, not(feature = "probe")))]
pub(super) enum DiskOutcome<T, R> {
    Hit(T),
    Miss(R),
}

#[cfg(any(test, not(feature = "probe")))]
pub(super) async fn fetch_pipeline<T, R, B, D, DFut, N, NFut, Dec, DecFut>(
    workers: &'static Semaphore,
    downloads: &'static Semaphore,
    read_disk: D,
    download: N,
    decode: Dec,
) -> Result<T, Failure>
where
    D: FnOnce(SemaphorePermit<'static>) -> DFut,
    DFut: Future<Output = Result<DiskOutcome<T, (SemaphorePermit<'static>, R)>, Failure>>,
    N: FnOnce(R) -> NFut,
    NFut: Future<Output = Result<B, Failure>>,
    Dec: FnOnce(B, SemaphorePermit<'static>) -> DecFut,
    DecFut: Future<Output = Result<T, Failure>>,
{
    let permit = workers.acquire().await.map_err(|_| Failure::Refused)?;
    let miss = match read_disk(permit).await? {
        DiskOutcome::Hit(done) => return Ok(done),
        DiskOutcome::Miss((permit, miss)) => {
            // Covers on disk can use the slot while this one downloads.
            drop(permit);
            miss
        }
    };
    // Kept until a decoder is free, so finished downloads can't pile up.
    let net = downloads.acquire().await.map_err(|_| Failure::Refused)?;
    let bytes = download(miss).await?;
    let permit = workers.acquire().await.map_err(|_| Failure::Refused)?;
    drop(net);
    decode(bytes, permit).await
}

/// Keep covers from landing until the guard is dropped.
#[cfg(all(test, feature = "probe"))]
pub(super) fn hold() -> SemaphorePermit<'static> {
    let all = WORKERS.try_acquire_many(AT_ONCE as u32);
    all.expect("covers already loading")
}

pub(super) struct Decoded {
    pub cover: super::Cover,
    permit: Option<SemaphorePermit<'static>>,
}

impl Decoded {
    fn new(
        image: RgbaImage,
        file: &[u8],
        physical: u32,
        crop: Crop,
        permit: SemaphorePermit<'static>,
    ) -> Self {
        Self {
            cover: cover(image, file, physical, crop),
            permit: Some(permit),
        }
    }

    /// The next cover may be decoded before this one is taken.
    pub fn let_next(&mut self) {
        self.permit = None;
    }
}

/// The full size of a row's cover, from its file.
pub(super) fn unpack(file: &[u8], edge: u32) -> Option<Pixels> {
    decode_crop(file, edge, Crop::Square).map(whole)
}

fn whole(image: RgbaImage) -> Pixels {
    Pixels::from_rgba(image.width(), image.height(), image.into_raw())
}

/// Whether `file` can stand for the full size of `image`: much smaller, and no
/// larger than what a row asks for, so that a screen of them is unpacked in
/// about a millisecond.
fn stands_for(file: &[u8], image: &RgbaImage) -> bool {
    let reader = ImageReader::new(Cursor::new(file)).with_guessed_format();
    let size = reader.ok().and_then(|reader| reader.into_dimensions().ok());
    file.len() * 2 <= image.len() && size.is_some_and(|(w, h)| w.max(h) <= super::edge_for(0))
}

/// `physical` is how wide the tile that asked draws it.
fn cover(image: RgbaImage, file: &[u8], physical: u32, crop: Crop) -> super::Cover {
    let edge = super::edge_for(physical);
    if crop == Crop::Video {
        // Only shelves use wide art. Square rows, accents and fields always
        // come from the independent sleeve for this URL.
        return super::Cover {
            edge,
            bytes: image.len(),
            pixels: whole(image).into(),
            file: RefCell::default(),
            smaller: Vec::new(),
            accent: None,
            dominant: Color::BLACK,
            fields: None,
        };
    }
    let thumb = super::field::triangle(&image, 48);
    let fields = (image.width() > 120).then(|| super::field::fields(&thumb));
    let mut bytes = image.len()
        + if fields.is_some() {
            super::field::BYTES
        } else {
            0
        };
    // Raw Rune pixels have no mip chain. Prefilter the common small squares
    // here so a sleeve shared with Now playing still reads well in a row.
    let smaller: Vec<_> = super::LEVELS
        .into_iter()
        .take_while(|side| side * 3 <= image.width() * 2)
        .map(|side| {
            let source = if side == 24 && image.width() >= 48 {
                &thumb
            } else {
                &image
            };
            // Box averages are cheap and exact for integer reductions.
            let scaled = if source.width().is_multiple_of(side) {
                imageops::thumbnail(source, side, side)
            } else {
                super::field::triangle(source, side)
            };
            bytes += scaled.len();
            (side, Pixels::from_rgba(side, side, scaled.into_raw()))
        })
        .collect();
    let packed = smaller.iter().any(|&(side, _)| side >= physical) && stands_for(file, &image);
    super::Cover {
        edge,
        file: RefCell::new(packed.then(|| file.into())),
        accent: accent(&image),
        dominant: dominant(&thumb),
        fields,
        bytes,
        smaller,
        pixels: match packed {
            true => OnceCell::new(),
            false => whole(image).into(),
        },
    }
}

/// Keep the dominant hue separate from the average accent. In particular,
/// a small orange sun on a purple sleeve should leave the banner purple.
fn dominant(thumb: &RgbaImage) -> Color {
    use std::f32::consts::TAU;
    const BINS: usize = 36;
    let mut weights = [0.; BINS];
    let mut sums = [[0.; 4]; BINS];
    let mut light = 0.;
    for pixel in thumb.pixels() {
        let [r, g, b, _] = pixel.0;
        let [l, a, b, _] = Color::srgb_u8(r, g, b).to_oklab();
        light += l;
        let c = a.hypot(b);
        if c > 0.03 {
            let i = (b.atan2(a).rem_euclid(TAU) / TAU * BINS as f32) as usize % BINS;
            if l > 0.18 && l < 0.95 {
                weights[i] += c;
            }
            for (sum, component) in sums[i].iter_mut().zip([l, a, b, 1.]) {
                *sum += c * component;
            }
        }
    }
    if weights.iter().sum::<f32>() < 0.0015 * 48. * 48. {
        return Color::from_oklab_mapped([light / (48. * 48.), 0., 0., 1.]);
    }
    // Include neighbouring bins so a hue straddling a boundary still wins.
    let smooth = |i: usize| weights[i] + weights[(i + 1) % BINS] + weights[(i + 2) % BINS];
    let best = (0..BINS)
        .max_by(|&a, &b| smooth(a).total_cmp(&smooth(b)))
        .unwrap_or_default();
    let [l, a, b, w] = std::array::from_fn(|j| {
        sums[best][j] + sums[(best + 1) % BINS][j] + sums[(best + 2) % BINS][j]
    });
    Color::from_oklab_mapped([l / w, a / w, b / w, 1.])
}

pub(super) fn slug_ok(slug: &str) -> bool {
    !slug.is_empty() && slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Failure {
    Retry,
    Refused,
}

pub(super) async fn read(
    source: Arc<Source>,
    url: Arc<str>,
    crop: Crop,
    physical: u32,
    #[cfg(not(any(test, feature = "probe")))] disk: Arc<Disk>,
) -> Result<Decoded, Failure> {
    match source.as_ref() {
        Source::Fixtures(f) => {
            let permit = WORKERS.acquire().await.map_err(|_| Failure::Refused)?;
            if f.is_demo() && !url.strip_prefix("demo://").is_some_and(slug_ok) {
                return Err(Failure::Refused);
            }
            let f = f.clone();
            blocking(move || {
                let path = f.cover_file(&url)?;
                let bytes = featherplay_store::read_cache(&path, MAX_BYTES).ok()?;
                decode(&bytes, physical, crop, permit)
            })
            .await
            .ok()
            .flatten()
            .ok_or(Failure::Retry)
        }
        #[cfg(not(any(test, feature = "probe")))]
        Source::Live(_) | Source::SignedOut(_) | Source::Unreachable => {
            let online = !matches!(source.as_ref(), Source::Unreachable);
            live::fetch(disk, &url, physical, crop, online).await
        }
        #[cfg(any(test, feature = "probe"))]
        Source::Live(_) | Source::SignedOut(_) | Source::Unreachable => Err(Failure::Refused),
    }
}

/// Whether a cover that failed to load may do so later. A recording has the
/// picture or never will, and some addresses are not asked at all.
pub(super) fn may_come(source: &Source, url: &str) -> bool {
    match source {
        Source::Fixtures(f) => f.cover_file(url).is_some(),
        #[cfg(not(any(test, feature = "probe")))]
        _ => url::request_url(url, 1, Crop::Square).is_some(),
        #[cfg(any(test, feature = "probe"))]
        _ => false,
    }
}

fn decode(
    bytes: &[u8],
    physical: u32,
    crop: Crop,
    permit: SemaphorePermit<'static>,
) -> Option<Decoded> {
    Some(Decoded::new(
        decode_crop(bytes, super::edge_for(physical), crop)?,
        bytes,
        physical,
        crop,
        permit,
    ))
}

impl Crop {
    fn height(self, width: u32) -> u32 {
        match self {
            Self::Square => width,
            Self::Video => ((width * 9 + 8) / 16).max(1),
        }
    }
}

/// A video thumbnail may have no resize parameters. Bound its source before
/// decoding, independently of the size and shape of the tile that requested it.
fn source_image(bytes: &[u8]) -> Option<DynamicImage> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let format = reader.format()?;
    // Check container lengths where available. A JPEG scan can contain every
    // row without an end marker. Let the decoder read it under the same limits.
    match format {
        ImageFormat::Jpeg => {}
        ImageFormat::Png if bytes.ends_with(b"IEND\xaeB\x60\x82") => {}
        ImageFormat::WebP => {
            let size = u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?);
            if size as usize > bytes.len() - 8 {
                return None;
            }
        }
        _ => return None,
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODED);
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
        return None;
    }
    if format == ImageFormat::WebP && bytes.get(12..16)? == b"VP8X" {
        check_webp_frames(&bytes[12..], (w, h), true)?;
    }
    // As in ImageReader::decode, charge the full output before the codec
    // gets the rest. A 16-bit PNG can otherwise exceed the byte budget.
    limits.reserve(decoder.total_bytes()).ok()?;
    decoder.set_limits(limits).ok()?;
    DynamicImage::from_decoder(decoder).ok()
}

/// Extended WebP has a canvas and separate frame headers. The lossy codec
/// allocates its planes from the latter before comparing the two sizes.
fn check_webp_frames(mut chunks: &[u8], size: (u32, u32), canvas: bool) -> Option<()> {
    while !chunks.is_empty() {
        let tag = chunks.get(..4)?;
        let len = u32::from_le_bytes(chunks.get(4..8)?.try_into().ok()?) as usize;
        let body = &chunks[8..];
        let data = body.get(..len)?;
        chunks = body.get(len + (len & 1)..)?;
        match tag {
            b"VP8 " => {
                let [a, b, c, d]: [u8; 4] = data.get(6..10)?.try_into().ok()?;
                let side = |lo, hi| u32::from(u16::from_le_bytes([lo, hi]) & 0x3fff);
                if (side(a, b), side(c, d)) != size {
                    return None;
                }
            }
            b"ANMF" => {
                let [a, b, c, d, e, f]: [u8; 6] = data.get(6..12)?.try_into().ok()?;
                let side = |lo, mid, hi| u32::from_le_bytes([lo, mid, hi, 0]) + 1;
                let frame = (side(a, b, c), side(d, e, f));
                if !canvas || frame.0 > size.0 || frame.1 > size.1 {
                    return None;
                }
                check_webp_frames(data.get(16..)?, frame, false)?;
            }
            b"ALPH" if !chunks.starts_with(b"VP8 ") => return None,
            _ => {}
        }
    }
    Some(())
}

fn decode_crop(bytes: &[u8], edge: u32, crop: Crop) -> Option<RgbaImage> {
    let image = source_image(bytes)?;
    let (w, h) = image.dimensions();
    let (cw, ch) = if crop == Crop::Video {
        // The middle 16:9 strip of a 4:3 thumbnail excludes both bands.
        if w * 9 > h * 16 {
            ((h * 16 + 4) / 9, h)
        } else {
            (w, crop.height(w))
        }
    } else {
        // Square sleeves must also discard bands before cropping the sides.
        let band = h / 8;
        let letterboxed = w * 3 == h * 4
            && band > 0
            && (0..band).chain(h - band..h).step_by(2).all(|y| {
                (0..w)
                    .step_by(4)
                    .all(|x| image.get_pixel(x, y).0[..3].iter().all(|&b| b < 24))
            });
        let side = w.min(if letterboxed { h - 2 * band } else { h });
        (side, side)
    };
    let height = crop.height(edge);
    let (x, y) = ((w - cw) / 2, (h - ch) / 2);
    if cw > edge {
        // Downsample from a borrowed rectangle without copying it first, keeping the
        // native channel type for RGB/RGBA and avoiding DynamicImage::thumbnail_exact's
        // ten-format monomorphisation.
        return Some(match image {
            DynamicImage::ImageRgb8(rgb) => {
                let area = rgb.view(x, y, cw, ch);
                DynamicImage::ImageRgb8(imageops::thumbnail(&*area, edge, height)).into_rgba8()
            }
            DynamicImage::ImageRgba8(rgba) => {
                let area = rgba.view(x, y, cw, ch);
                imageops::thumbnail(&*area, edge, height)
            }
            other => {
                let rgba = other.into_rgba8();
                let area = rgba.view(x, y, cw, ch);
                imageops::thumbnail(&*area, edge, height)
            }
        });
    }
    if (cw, ch) != (w, h) {
        return Some(image.crop_imm(x, y, cw, ch).into_rgba8());
    }
    Some(image.into_rgba8())
}

// Sample a small grid. Weight colourful pixels so neutral borders and titles
// don't wash out the colour used by the follow-cover theme.
fn accent(image: &RgbaImage) -> Option<u32> {
    let mut rgb = [0u64; 3];
    let mut total = 0u64;
    let step = (image.width() / 32).max(1) as usize;
    for row in image.rows().step_by(step) {
        for pixel in row.step_by(step) {
            let [r, g, b, a] = pixel.0;
            let chroma = r.max(g).max(b) - r.min(g).min(b);
            let weight = u64::from(a) * (1 + u64::from(chroma));
            for (sum, byte) in rgb.iter_mut().zip([r, g, b]) {
                *sum += weight * u64::from(byte);
            }
            total += weight;
        }
    }
    (total != 0).then(|| {
        rgb.into_iter()
            .fold(0, |v, sum| (v << 8) | (sum / total) as u32)
    })
}

#[cfg(test)]
mod contrast;

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;
    use proptest::prelude::*;

    #[test]
    fn large_grid_keeps_a_filtered_sleeve_under_pressure() {
        use crate::art::{Artwork, Entry, PIXEL_BUDGET};
        let mut art = Artwork::default();
        // One view draws them all: what it drew is on screen.
        art.begin_poll();
        art.begin_view();
        // Nine columns, six mounted rows at 150%. The textures have
        // distinct URLs. Reuse the same source to avoid 54 decodes.
        let tile = cover(RgbaImage::new(384, 384), &[], 384, Crop::Square);
        for i in 0..54 {
            let mut entry = Entry::default();
            entry.used.set(art.tick());
            entry.ready = Some(crate::art::Cover {
                edge: tile.edge,
                bytes: tile.bytes - crate::art::field::BYTES,
                pixels: tile.pixels.clone(),
                file: RefCell::default(),
                smaller: tile.smaller.clone(),
                accent: tile.accent,
                dominant: tile.dominant,
                fields: None,
            });
            art.entries.insert(i.to_string().into(), entry);
            art.prune();
        }
        let kept = |art: &Artwork| -> usize {
            let covers = art.entries.values().filter_map(|e| e.ready.as_ref());
            covers.map(|cover| cover.bytes).sum()
        };
        assert!(kept(&art) > PIXEL_BUDGET, "no pressure");
        let covers = art.entries.values().filter_map(|e| e.ready.as_ref());
        let sharp = covers.filter(|cover| cover.edge == 384).count();
        assert_eq!(sharp, 54, "a visible tile lost its cover");
        let sleeve = art.entries["0"].ready.as_ref().unwrap();
        assert_eq!(sleeve.for_size(231., 1.5).size().0, 384);

        // A playback tick rebuilds the same nine columns each second.
        let mut requests = 0;
        for _ in 0..30 {
            art.begin_poll();
            art.begin_view();
            for i in 0..54 {
                let key = i.to_string();
                art.entries[key.as_str()].used.set(art.tick());
                if !art.join(&key, Crop::Square, 384, false) {
                    requests += 1;
                }
            }
            art.settle();
        }
        assert_eq!(
            requests, 0,
            "stationary grid kept requesting full-size covers"
        );
        assert!(
            art.entries["0"].needs(640, false),
            "a larger surface can still upgrade"
        );

        // The first tile alone stays in the next view.
        art.begin_poll();
        art.begin_view();
        art.entries["0"].used.set(art.tick());
        art.settle();
        assert!(kept(&art) <= PIXEL_BUDGET);
        assert!(art.entries["0"].ready.is_some());
        assert!(
            !art.join("1", Crop::Square, 384, false),
            "a new visit asks for it at once"
        );

        #[cfg(feature = "probe")]
        {
            use crate::State;
            use rune::{App, AppSpec, Env, tooling::HeadlessScopeGuard};
            let _scope = HeadlessScopeGuard::enter();
            let mut s = crate::probe::start("still-queue", true).unwrap();
            s.art = art;
            s.art.scale.set(1.5);
            let size = (231., 231.);
            let spec = AppSpec::without_init("test", size, |s: &State, _| s.image(Some("0"), 231.));
            let mut rt = App::new(spec)
                .with_state(s)
                .headless_runtime(size, Env::new(true, 1.5));
            rt.frame(0.);
            rt.update(|s, _| s.position_ms += 1_000);
            rt.frame(1.);
            assert!(crate::art::perf_ready(&rt.state));
        }
    }

    #[cfg(feature = "probe")]
    #[test]
    fn a_cover_that_lands_during_a_drag_colours_the_paused_player() {
        use crate::State;
        use crate::art::{self, Loading};
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let show = |drag: bool| {
            let mut s = crate::probe::start("still-now-playing", true).unwrap();
            s.player.as_mut().unwrap().playing = false;
            s.settings.accent = featherplay_store::Accent::Cover;
            let key: Arc<str> = art::track_url(s.current().unwrap()).unwrap().into();
            let mut app = crate::shell::app(s);
            app.spec.view = |_, _| rune::el();
            let mut rt = app.headless_runtime((1280., 800.), rune::Env::new(true, 1.));
            rt.frame(0.);
            rt.frame(1.);
            let s = &mut rt.state;
            let ticket = s.art.tick();
            let task = s.transport.runtime.spawn(std::future::pending::<()>());
            s.art.entries.entry(key.clone()).or_default().loading = Some(Loading {
                ticket,
                tiles: 1,
                handoff: false,
                task: task.abort_handle(),
            });
            let held = drag.then(|| s.press.payload.clone());
            let image = RgbaImage::from_pixel(226, 226, Rgba([255, 0, 0, 255]));
            let result = Decoded::new(
                image,
                &[],
                226,
                Crop::Square,
                WORKERS.try_acquire().unwrap(),
            );
            s.post()
                .send(move |s: &mut State| art::land(s, &key, Crop::Square, ticket, Ok(result)));
            rt.frame(1. / 60.);
            drop(held);
            rt.frame(1. / 60.);
            rt.frame(2.);
            assert_eq!(art::accent(&rt.state), Some(0xff0000));
            rt.state.theme.accent
        };
        assert_eq!(show(false), show(true));
    }

    #[cfg(feature = "probe")]
    #[test]
    fn a_small_sleeve_is_promoted_on_the_first_themed_frame() {
        use crate::art::{Entry, current_field, track_url};
        use featherplay_store::ColourTheme;
        let mut s = crate::probe::start("still-queue", true).unwrap();
        s.settings.colour_theme = ColourTheme::CatppuccinMocha;
        let key = track_url(s.current().unwrap()).unwrap().into_owned();
        let image = RgbaImage::from_pixel(96, 96, Rgba([36, 144, 230, 255]));
        let tile = cover(image, &[], 120, Crop::Square);
        assert!(tile.fields.is_none());
        s.art.entries.insert(
            key.into(),
            Entry {
                ready: Some(tile),
                ..Entry::default()
            },
        );
        s.update_theme();
        assert!(
            current_field(&s).is_some(),
            "theme order changed the backdrop"
        );
    }

    #[test]
    fn home_art_keeps_video_edges_and_centres_the_square_for_the_same_thumbnail() {
        let red = Rgba([255, 0, 0, 255]);
        let green = Rgba([0, 255, 0, 255]);
        let blue = Rgba([0, 0, 255, 255]);
        let original = RgbaImage::from_fn(640, 480, |x, y| match (x, y) {
            (_, 0..60 | 420..) => Rgba([0, 0, 0, 255]),
            (0..100, _) => red,
            (540.., _) => blue,
            _ => green,
        });
        let mut png = Cursor::new(Vec::new());
        original.write_to(&mut png, ImageFormat::Png).unwrap();
        let wide = decode_crop(png.get_ref(), 320, Crop::Video).unwrap();
        assert_eq!(wide.dimensions(), (320, 180));
        assert_eq!(*wide.get_pixel(0, 0), red);
        assert_eq!(*wide.get_pixel(319, 179), blue);
        let square = decode_crop(png.get_ref(), 224, Crop::Square).unwrap();
        assert_eq!(square.dimensions(), (224, 224));
        assert!(square.pixels().all(|p| *p == green));
    }

    #[test]
    fn shared_sleeve_filters_row_detail_and_selects_by_device_size() {
        // A bilinear sample at every third pixel misses both outer stripes.
        let stripes = RgbaImage::from_fn(120, 120, |x, _| {
            Rgba([if x % 3 == 1 { 255 } else { 0 }, 0, 0, 255])
        });
        let sleeve = cover(stripes, &[], 120, Crop::Square);
        assert_eq!(sleeve.for_size(24., 1.).size(), (24, 24));
        let row = sleeve.for_size(40., 1.);
        assert_eq!(row.size(), (40, 40));
        row.with_rgba(|_, _, bytes| {
            assert!(
                bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|p| *p == [85, 0, 0, 255])
            );
        })
        .unwrap();
        assert_eq!(sleeve.for_size(40., 1.5).size(), (64, 64));
        assert_eq!(sleeve.for_size(40., 2.).size(), (120, 120));
        assert_eq!(sleeve.bytes, (120 * 120 + 24 * 24 + 40 * 40 + 64 * 64) * 4);

        let tiny = cover(RgbaImage::new(16, 16), &[], 120, Crop::Square);
        assert_eq!(tiny.for_size(24., 1.).size(), (16, 16));
        assert_eq!(tiny.bytes, 16 * 16 * 4);
    }

    #[test]
    fn waiting_tiles_keep_their_pixels_when_two_widths_share_a_size() {
        let image = RgbaImage::from_fn(120, 120, |x, y| Rgba([x as u8, y as u8, 50, 180]));
        let buffer = |p: &Pixels| p.with_rgba(|_, _, rgba| rgba.as_ptr()).unwrap();
        for widths in [&[96][..], &[40], &[96, 40, 120, 36, 64]] {
            let mut sleeve = cover(image.clone(), &[], 120, Crop::Square);
            let mut waiting = crate::art::Waiting::default();
            let mut tiles = Vec::new();
            for &width in widths {
                let tile = Pixels::from_rgba(1, 1, vec![0; 4]);
                waiting.pixels.push((width, tile.clone()));
                let level = sleeve.for_pixels(width);
                tiles.push((width, tile, level.to_rgba().unwrap(), buffer(level)));
            }
            waiting.land(&mut sleeve);
            for (width, tile, expected, original) in &tiles {
                assert!(tile.to_rgba().as_ref() == Some(expected), "tile {width}");
                let cached = sleeve.for_pixels(*width);
                assert!(cached.to_rgba().as_ref() == Some(expected), "cache {width}");
                assert_eq!(buffer(cached), *original, "copied the level for {width}");
                let first = tiles.iter().find(|t| t.3 == *original).unwrap();
                assert_eq!(cached.signature(), first.1.signature());
            }
        }
    }

    /// Everything but the full size of a row's cover is made before it lands.
    #[test]
    fn only_a_row_leaves_the_full_size_in_a_small_file() {
        let image = RgbaImage::from_fn(120, 120, |x, y| Rgba([x as u8 / 8 * 8, y as u8, 9, 255]));
        let file = |side| {
            let mut out = Cursor::new(Vec::new());
            let image = imageops::resize(&image, side, side, imageops::FilterType::Nearest);
            image.write_to(&mut out, ImageFormat::Png).unwrap();
            out.into_inner()
        };
        let read = |file: &[u8], physical| {
            let edge = crate::art::edge_for(physical);
            let image = decode_crop(file, edge, Crop::Square).unwrap();
            cover(image, file, physical, Crop::Square)
        };
        let small = file(120);
        let row = read(&small, 40);
        let large = read(&small, 96);
        let packed = |cover: &crate::art::Cover| {
            let [full, file] = [cover.pixels.get().is_some(), cover.file.borrow().is_some()];
            assert_ne!(full, file, "one of them, never both");
            file
        };
        assert!(packed(&row));
        assert_eq!(row.bytes, large.bytes, "it takes no more room in the limit");
        for physical in [24, 40, 64, 120] {
            let [a, b] = [&row, &large].map(|c| c.for_pixels(physical).to_rgba());
            assert!(a == b, "another picture at {physical}");
        }
        assert!(!packed(&row), "drawn larger, it is like any other");
        for (cover, why) in [
            (large, "a tile that draws it"),
            (read(&file(256), 40), "a file that takes long"),
            (read(&file(1200), 960), "a large one"),
        ] {
            assert!(!packed(&cover), "{why}");
        }

        let broken = read(&small, 40);
        broken.file.replace(Some([].into()));
        assert_eq!(broken.for_pixels(120).size(), (64, 64), "not an empty one");
    }

    #[test]
    fn dominant_hue_keeps_the_sleeve_and_ignores_neutral_pixels() {
        let cover = RgbaImage::from_fn(48, 48, |x, _| {
            if x < 42 {
                Rgba([60, 36, 47, 255])
            } else {
                Rgba([235, 138, 69, 255])
            }
        });
        let [_, a, b, _] = dominant(&cover).to_oklab();
        assert!(a > 0.03 && b < 0.);
        let grey = RgbaImage::from_pixel(48, 48, Rgba([80, 80, 80, 255]));
        let [_, a, b, _] = dominant(&grey).to_oklab();
        assert!(a.hypot(b) < 0.001);
    }

    #[test]
    fn jpeg_without_an_end_marker_keeps_every_row() {
        let mut file = Cursor::new(Vec::new());
        image::RgbImage::from_fn(96, 48, |x, y| image::Rgb([x as u8, y as u8, 200]))
            .write_to(&mut file, ImageFormat::Jpeg)
            .unwrap();
        let jpeg = file.into_inner();
        let complete = source_image(&jpeg).unwrap();
        let rows = jpeg.strip_suffix(&[0xff, 0xd9]).unwrap();
        assert_eq!(source_image(rows).expect("complete scan"), complete);
    }

    #[test]
    fn a_wide_jpeg_supplies_both_crops_without_accepting_truncated_headers() {
        let mut jpeg = Cursor::new(Vec::new());
        image::RgbImage::new(2560, 1440)
            .write_to(&mut jpeg, ImageFormat::Jpeg)
            .unwrap();
        let jpeg = jpeg.into_inner();
        assert!(jpeg.len() < MAX_BYTES);
        for (crop, height) in [(Crop::Square, 320), (Crop::Video, 180)] {
            let image = decode_crop(&jpeg, 320, crop).expect("wide JPEG");
            assert_eq!(image.dimensions(), (320, height));
            assert!(decode_crop(&jpeg[..32], 320, crop).is_none());
            for format in [ImageFormat::Png, ImageFormat::WebP] {
                let mut file = Cursor::new(Vec::new());
                image.write_to(&mut file, format).unwrap();
                let bytes = file.into_inner();
                assert!(decode_crop(&bytes[..16], 320, crop).is_none());
                assert!(decode_crop(&bytes[..bytes.len() - 2], 320, crop).is_none());
            }
        }
        let mut too_long = jpeg;
        too_long.resize(MAX_BYTES + 1, 0);
        assert!(source_image(&too_long).is_none());
    }

    #[test]
    fn cover_and_banner_limits_apply_before_the_crop() {
        for (w, h) in [(8192, 8), (8, 8192), (8193, 8), (8, 8193)] {
            let mut file = Cursor::new(Vec::new());
            RgbaImage::new(w, h)
                .write_to(&mut file, ImageFormat::Png)
                .unwrap();
            for crop in [Crop::Square, Crop::Video] {
                assert_eq!(
                    decode_crop(file.get_ref(), 120, crop).is_some(),
                    w.max(h) == 8192,
                    "{w} by {h}"
                );
            }
        }
        // A single channel fits the byte budget even when there are too many pixels.
        let mut file = Cursor::new(Vec::new());
        image::GrayImage::new(4097, 4096)
            .write_to(&mut file, ImageFormat::Png)
            .unwrap();
        assert!(decode_crop(file.get_ref(), 120, Crop::Video).is_none());
    }

    #[test]
    fn demo_webp_decodes_but_invalid_and_oversized_images_are_rejected() {
        let demo = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../crates/controller/fixtures/demo/covers/origami.webp"
        ));
        let cover = decode_crop(demo, 120, Crop::Square).unwrap();
        assert_eq!(cover.dimensions(), (120, 120));
        assert!(accent(&cover).is_some());
        assert!(decode_crop(b"invalid", 120, Crop::Square).is_none());
        for (w, h) in [(8193, 1), (1, 8193)] {
            let mut png = Cursor::new(Vec::new());
            RgbaImage::new(w, h)
                .write_to(&mut png, ImageFormat::Png)
                .unwrap();
            assert!(decode_crop(png.get_ref(), 120, Crop::Square).is_none());
        }
    }

    proptest! {
        #[test]
        fn a_webp_frame_must_fit_the_canvas(
            w in 1u16..=8192, h in 1u16..=8192, cut in 1usize..18,
        ) {
            let mut chunk = b"VP8 \x0a\0\0\0\0\0\0\x9d\x01\x2a".to_vec();
            chunk.extend_from_slice(&w.to_le_bytes());
            chunk.extend_from_slice(&h.to_le_bytes());
            let size = (u32::from(w), u32::from(h));
            prop_assert!(check_webp_frames(&chunk, size, true).is_some());
            prop_assert!(check_webp_frames(&chunk, (size.0 - 1, size.1), true).is_none());
            prop_assert!(check_webp_frames(&chunk[..cut], size, true).is_none());
        }

        #[test]
        fn cropped_thumbnails_match_the_owned_crop(
            side in 2u32..40, padding in 1u32..16, vertical in any::<bool>(),
            alpha in any::<bool>(), wide in any::<bool>(),
        ) {
            let (crop, cw, ch) = if wide {
                let unit = side.div_ceil(8);
                (Crop::Video, 16 * unit, 9 * unit)
            } else {
                (Crop::Square, side, side)
            };
            let extra = 2 * padding + 1;
            let (w, h) = if vertical { (cw, ch + extra) } else { (cw + extra, ch) };
            let pixels = RgbaImage::from_fn(w, h, |x, y| {
                Rgba([50 + x as u8, y as u8, (x * y) as u8, (x ^ y) as u8])
            });
            let mut original = DynamicImage::ImageRgba8(pixels);
            if !alpha {
                original = DynamicImage::ImageRgb8(original.into_rgb8());
            }
            let mut png = Cursor::new(Vec::new());
            original.write_to(&mut png, ImageFormat::Png).unwrap();
            let edge = cw / 2;
            let expected = original
                .crop_imm((w - cw) / 2, (h - ch) / 2, cw, ch)
                .thumbnail_exact(edge, if wide { ch.div_ceil(2) } else { edge })
                .into_rgba8();
            prop_assert_eq!(decode_crop(png.get_ref(), edge, crop).unwrap(), expected);
        }

        #[test]
        fn square_crop_keeps_the_centre_and_rgba_order(
            side in 1u32..40, padding in 0u32..16, portrait in any::<bool>(), edge in 1u32..40,
        ) {
            let long = side + 2 * padding;
            let (w,h) = if portrait { (side,long) } else { (long,side) };
            let color = Rgba([225, 64, 15, 255]);
            let original = RgbaImage::from_fn(w,h, |x,y| {
                let i = if portrait {y} else {x};
                if (padding..padding + side).contains(&i) { color } else { Rgba([30,31,32,255]) }
            });
            let mut png = Cursor::new(Vec::new());
            original.write_to(&mut png, ImageFormat::Png).unwrap();
            let cover = decode_crop(png.get_ref(), edge, Crop::Square).unwrap();
            prop_assert_eq!(cover.dimensions(), (edge.min(side),edge.min(side)));
            prop_assert!(cover.pixels().all(|p| *p == color));
            prop_assert_eq!(accent(&cover), Some(0xe1400f));
        }
    }

    #[tokio::test]
    async fn disk_cached_covers_do_not_wait_behind_network_downloads() {
        use std::time::Duration;
        use tokio::sync::watch;
        use tokio::time::timeout;

        const LIMIT: Duration = Duration::from_secs(3);
        static TEST_WORKERS: Semaphore = Semaphore::const_new(AT_ONCE);
        static TEST_DOWNLOADS: Semaphore = Semaphore::const_new(DOWNLOAD_AT_ONCE);

        let (in_dl_tx, mut in_dl_rx) = watch::channel(0usize);
        let (release_tx, release_rx) = watch::channel(false);

        let mut net_tasks = Vec::new();
        for _ in 0..AT_ONCE {
            let in_dl_tx = in_dl_tx.clone();
            let mut release_rx = release_rx.clone();
            net_tasks.push(tokio::spawn(async move {
                fetch_pipeline(
                    &TEST_WORKERS,
                    &TEST_DOWNLOADS,
                    |permit| async move { Ok(DiskOutcome::Miss((permit, ()))) },
                    |()| async move {
                        in_dl_tx.send_modify(|n| *n += 1);
                        timeout(LIMIT, release_rx.wait_for(|&done| done))
                            .await
                            .expect("download release within 3 s")
                            .map_err(|_| Failure::Refused)?;
                        Ok(vec![1u8])
                    },
                    |bytes, permit| async move {
                        drop(permit);
                        Ok(bytes.len())
                    },
                )
                .await
            }));
        }

        timeout(LIMIT, in_dl_rx.wait_for(|&n| n == AT_ONCE))
            .await
            .expect("network covers should enter download while holding no decode slot")
            .unwrap();

        let disk_hit = timeout(
            LIMIT,
            fetch_pipeline(
                &TEST_WORKERS,
                &TEST_DOWNLOADS,
                |permit| async move {
                    drop(permit);
                    Ok(DiskOutcome::<usize, (SemaphorePermit<'static>, ())>::Hit(1))
                },
                |()| async move { unreachable!("disk hit should not download") },
                |_: Vec<u8>, _| async move { unreachable!("disk hit already decoded") },
            ),
        )
        .await;

        let _ = release_tx.send(true);
        for t in net_tasks {
            assert_eq!(timeout(LIMIT, t).await.unwrap().unwrap().unwrap(), 1);
        }
        assert_eq!(
            disk_hit.expect("disk hit waited behind network").unwrap(),
            1
        );
    }

    #[tokio::test]
    async fn slow_decoders_hold_back_further_downloads() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::sync::watch;

        static TEST_WORKERS: Semaphore = Semaphore::const_new(AT_ONCE);
        static TEST_DOWNLOADS: Semaphore = Semaphore::const_new(DOWNLOAD_AT_ONCE);
        static DOWNLOADED: AtomicUsize = AtomicUsize::new(0);
        static DECODING: AtomicUsize = AtomicUsize::new(0);

        async fn settle() {
            for _ in 0..500 {
                tokio::task::yield_now().await;
            }
        }
        // First every cover misses the disk, then the downloads finish,
        // and last the decoders.
        let (step, at) = watch::channel(0);
        let tasks: Vec<_> = (0..3 * DOWNLOAD_AT_ONCE)
            .map(|_| {
                let (mut sent, mut held) = (at.clone(), at.clone());
                tokio::spawn(fetch_pipeline(
                    &TEST_WORKERS,
                    &TEST_DOWNLOADS,
                    |permit| async move { Ok(DiskOutcome::Miss((permit, ()))) },
                    |()| async move {
                        let _ = sent.wait_for(|&step| step > 0).await;
                        DOWNLOADED.fetch_add(1, Ordering::Relaxed);
                        Ok(())
                    },
                    |(), permit| async move {
                        let _permit = permit;
                        DECODING.fetch_add(1, Ordering::Relaxed);
                        let _ = held.wait_for(|&step| step > 1).await;
                        Ok(())
                    },
                ))
            })
            .collect();
        settle().await;
        step.send(1).unwrap();
        settle().await;
        assert_eq!(DECODING.load(Ordering::Relaxed), AT_ONCE);
        assert_eq!(
            DOWNLOADED.load(Ordering::Relaxed),
            AT_ONCE + DOWNLOAD_AT_ONCE
        );
        step.send(2).unwrap();
        for t in tasks {
            assert!(
                tokio::time::timeout(std::time::Duration::from_secs(3), t)
                    .await
                    .expect("cover task finished within 3 s")
                    .unwrap()
                    .is_ok()
            );
        }
    }
}
