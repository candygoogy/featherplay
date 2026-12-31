//! Start at mount so virtual lists can prefetch their overscan. Unmounting
//! the last tile for a pending URL cancels its request.

#[cfg(not(any(test, feature = "probe")))]
mod ahead;
mod detail;
pub(crate) use detail::detail;
mod field;
#[cfg(feature = "probe")]
pub(crate) use field::cells;
mod load;
/// Comments never enter the cover cache or its disk loader.
pub(crate) fn comment_picture(bytes: &[u8]) -> Option<rune::Pixels> {
    let (w, h) = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    if w > 512 || h > 512 {
        return None;
    }
    load::unpack(bytes, 64)
}
mod turn;
pub(crate) use turn::{advance_turn, begin_turn, end_turn, next_turn, turning};
#[cfg(test)]
pub(crate) mod tests;

use featherplay_controller::task;
use std::borrow::Cow;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant};

use featherplay_core::model::Track;
use featherplay_integrations::together::is_video_id;
use rune::{El, Pixels, el};
use tokio::task::AbortHandle;

use crate::State;

const CAPACITY: usize = 256;
const PIXEL_BUDGET: usize = 40 * 1024 * 1024;
/// When a cover that failed is asked for again, by how often it did in a row: soon enough
/// that someone who looks at it sees it come, then ever less.
const RETRY: [Duration; 5] = [
    Duration::from_secs(3),
    Duration::from_secs(30),
    Duration::from_secs(60),
    Duration::from_secs(120),
    Duration::from_secs(240),
];
/// The least time between two views that ask again.
const GAP: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Crop {
    Square,
    Video,
}

/// Prefiltered square sizes. A smaller source only provides a prefix of these.
const LEVELS: [u32; 5] = [24, 40, 64, 104, 224];

fn physical_width(size: f32, scale: f32) -> u32 {
    (size * if scale > 0. { scale } else { 1. }).round() as u32
}

fn request_edge(size: f32, scale: f32) -> u32 {
    edge_for(physical_width(size, scale))
}

fn edge_for(pixels: u32) -> u32 {
    // Keep the common CDN sizes. Intermediate steps avoid spending a
    // 544-square allocation on every 168-point grid tile at 150%.
    [120, 226, 256, 320, 384, 448, 544, 640, 800, 960, 1200]
        .into_iter()
        .find(|&edge| edge >= pixels)
        .unwrap_or(1200)
}

type Entries = HashMap<Arc<str>, Entry>;

#[derive(Default)]
pub(crate) struct Artwork {
    pub(crate) scale: Cell<f32>,
    entries: Entries,
    videos: Entries,
    turn: Option<turn::Turn>,
    soft: Option<detail::Soft>,
    enlarged: bool,
    #[cfg(not(any(test, feature = "probe")))]
    ahead: Option<ahead::Ahead>,
    sample: RefCell<field::Sample>,
    #[cfg(not(feature = "probe"))]
    mini: Overlay,
    generation: u64,
    clock: Cell<u64>,
    /// Tiles drawn while their cover loads, square and wide, by URL.
    waiting: [RefCell<HashMap<Arc<str>, Waiting>>; 2],
    /// Covers whose colour a view asked for before they loaded.
    coloured: RefCell<HashSet<Box<str>>>,
    /// The last task put its change on screen itself, and needs no new view.
    quiet: bool,
    /// The last cover filled its tile while a list scrolled. A view is owed that
    /// draws the filled tiles as plain covers, which looks the same (`tidy`).
    untidy: Cell<bool>,
    /// When a list last scrolled, on the window's clock.
    scrolled: Option<f64>,
    /// Covers that arrived while Rune still has a drop to dispatch.
    after_drop: Vec<Arrival>,
    /// When the last poll began, on the clock of `Entry::used`.
    poll: Cell<u64>,
    /// The poll the last view was built after. What that view drew, or what
    /// another window asked for in that poll or since, is newer: it is on
    /// screen, or just was.
    view: Cell<u64>,
    /// The view since which the covers on screen alone go over the limits. The
    /// next one, or a list that comes to rest, may leave fewer of them.
    pub(crate) full: Option<u64>,
    /// Nobody can see the window, so no view is built.
    pub(crate) unseen: bool,
    /// The window is out of sight and its graphics went. Here is what it showed,
    /// and what the tiles of a view that is built there want, until `wake`.
    asleep: Option<Box<Asleep>>,
    /// When the covers that failed were last asked for again.
    asked_again: Option<Instant>,
    #[cfg(not(any(test, feature = "probe")))]
    disk: Arc<load::Disk>,
}

#[derive(Default)]
struct Asleep {
    /// With how wide a tile draws it.
    wanted: Vec<(Crop, Arc<str>, u32)>,
}

#[derive(Default)]
struct Entry {
    used: Cell<u64>,
    /// When something other than a tile last asked for it or took its colours.
    /// That holds none of its pictures, or not yet.
    lent: Cell<u64>,
    /// How wide the last view drew it at most, or what asked for it since.
    drawn: Cell<u32>,
    /// A tile that needs no upgrade uses the full picture. When a larger
    /// one arrives, this tile may switch to a newly available smaller level.
    whole_in_use: Cell<bool>,
    ready: Option<Cover>,
    /// What the library and the player bar had before the song opened.
    before: Option<Box<Cover>>,
    /// The station has no larger file. Keep this when restoring the bar's cover.
    station_missing: bool,
    loading: Option<Loading>,
    /// Tiles whose request for it is still mounted. One that it filled in place
    /// does not ask again, so it stays until a view has drawn them as they are.
    asking: usize,
    retry_at: Option<Instant>,
    /// How often in a row it failed to load, none for one that never will. A
    /// tile whose last request is still mounted can only ask again under a new
    /// key.
    failures: u32,
}

struct Cover {
    edge: u32,
    /// The full size, unless that waits in `file`.
    pixels: OnceCell<Pixels>,
    /// What a row's cover was read from, until the full size is made of it.
    file: RefCell<Option<Box<[u8]>>>,
    smaller: Vec<(u32, Pixels)>,
    /// With the full size, whether it is here or not: the limit then holds
    /// whatever is drawn next. The file is smaller and never here beside it.
    bytes: usize,
    accent: Option<u32>,
    dominant: rune::Color,
    fields: Option<[field::Field; 2]>,
}

impl Cover {
    /// Whether both were read from one picture, at whatever size. An address can have a
    /// placeholder first and its artwork later.
    fn shows_what(&self, other: &Self) -> bool {
        /// How far their bytes are apart at most: scaled and packed again, one picture
        /// stays within 3.
        const APART: usize = 8;
        let (Some((_, a)), Some((_, b))) = (self.smaller.first(), other.smaller.first()) else {
            return true;
        };
        let near = a.with_rgba(|_, _, a| {
            b.with_rgba(|_, _, b| {
                let apart = a.iter().zip(b).map(|(a, b)| usize::from(a.abs_diff(*b)));
                a.len() == b.len() && apart.sum::<usize>() <= APART * a.len()
            })
        });
        near.flatten().unwrap_or(true)
    }

    /// Whether anything but the cache has one of its pictures.
    fn held(&self) -> bool {
        let levels = || self.smaller.iter().map(|(_, p)| p).chain(self.pixels.get());
        levels().any(|p| {
            // The full size can be the largest small one once more.
            let own = levels().filter(|other| Arc::ptr_eq(&p.source, &other.source));
            Arc::strong_count(&p.source) > own.count()
        })
    }

    fn for_size(&self, size: f32, scale: f32) -> &Pixels {
        self.for_pixels(physical_width(size, scale))
    }

    /// The smallest level that still fills `physical` pixels.
    fn for_pixels(&self, physical: u32) -> &Pixels {
        self.smaller
            .iter()
            .find(|(side, _)| *side >= physical)
            .map_or_else(|| self.whole(), |(_, pixels)| pixels)
    }

    /// The full size. Only that of a row's cover is ever made here, once, which
    /// takes a fraction of a millisecond.
    fn whole(&self) -> &Pixels {
        self.pixels.get_or_init(|| {
            let file = self.file.take().unwrap_or_default();
            let largest = || self.smaller.last().map(|(_, pixels)| pixels.clone());
            load::unpack(&file, self.edge)
                .or_else(largest)
                .unwrap_or_default()
        })
    }

    fn for_pixels_mut(&mut self, physical: u32) -> &mut Pixels {
        let small = self.smaller.iter().position(|(side, _)| *side >= physical);
        if let Some(at) = small {
            return &mut self.smaller[at].1;
        }
        self.whole();
        self.pixels.get_mut().expect("made above")
    }
}

/// The pictures of tiles whose cover is on its way, which the cover fills in
/// without a new view.
#[derive(Default)]
struct Waiting {
    /// One picture per requested level, including the full image.
    pixels: Vec<(u32, Pixels)>,
    /// The largest edge a tile asked for.
    edge: u32,
    /// Two widths sharing a thumbnail may need different levels once it arrives.
    split: bool,
}

impl Waiting {
    /// Keep the pictures that a new view would replace, including smaller
    /// copies of the same cover in the sidebar and queue.
    fn upgrade(&mut self, thumbnail: &Cover, physical: u32) {
        if let Some((width, _)) = self.pixels.first() {
            self.split |= *width != physical;
            return;
        }
        self.edge = edge_for(physical);
        self.pixels.push((physical, thumbnail.whole().clone()));
        self.pixels.extend_from_slice(&thumbnail.smaller);
    }

    /// Show `cover` in every tile, as a view built now would.
    fn land(self, cover: &mut Cover) {
        // A freshly decoded level has no readers yet. A cover kept in its
        // file may instead share its largest small picture if unpacking fails.
        let decoded = cover.pixels.get().is_some();
        let mut taken = Vec::new();
        for (physical, pixels) in self.pixels {
            let level = cover.for_pixels_mut(physical);
            let at = std::ptr::from_ref(level);
            let first = !taken.contains(&at);
            if decoded && first {
                let (w, h) = level.size();
                pixels.set(w, h, level.replace(0, 0, Vec::new()));
            } else {
                level.with_rgba(|w, h, rgba| pixels.set(w, h, rgba.to_vec()));
            }
            // The cache keeps the picture the tile shows, so a later view
            // uploads nothing new.
            if first {
                taken.push(at);
                *level = pixels;
            }
        }
    }
}

struct Loading {
    ticket: u64,
    tiles: usize,
    handoff: bool,
    task: AbortHandle,
}

impl Drop for Loading {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Entry {
    /// A view that began at `view` draws it so wide.
    fn draw(&self, tick: u64, view: u64, physical: u32) {
        let first = self.used.replace(tick) < view;
        if first {
            self.whole_in_use.set(false);
        }
        let before = if first { 0 } else { self.drawn.get() };
        self.drawn.set(before.max(physical));
    }

    /// Something other than a tile uses it.
    fn lend(&self, tick: u64) {
        self.used.set(tick);
        self.lent.set(tick);
    }

    /// Whether it may be on screen: the view that began at `view`, or a list
    /// that scrolled since, drew it, and the tile is still there.
    fn shown(&self, view: u64) -> bool {
        let covers = [self.ready.as_ref(), self.before.as_deref()];
        self.used.get() >= view
            && (self.lent.get() >= view || covers.into_iter().flatten().any(Cover::held))
    }

    fn needs(&self, edge: u32, station: bool) -> bool {
        self.ready.as_ref().is_none_or(|image| {
            // Search can ask for the very same edge as Now playing, but
            // only get a small square from its fixed-size thumbnail.
            image.edge < edge || (station && image.whole().size().0 <= STATION_THUMBNAIL)
        }) && self
            .retry_at
            .is_none_or(|at| self.failures > 0 && Instant::now() >= at)
    }

    /// When a cover that did not load may be asked for again.
    fn failed(&self) -> Option<Instant> {
        self.retry_at
            .filter(|_| self.failures > 0 && self.ready.is_none() && self.loading.is_none())
    }
}

impl Artwork {
    fn for_crop(&self, crop: Crop) -> &Entries {
        match crop {
            Crop::Square => &self.entries,
            Crop::Video => &self.videos,
        }
    }

    fn for_crop_mut(&mut self, crop: Crop) -> &mut Entries {
        match crop {
            Crop::Square => &mut self.entries,
            Crop::Video => &mut self.videos,
        }
    }

    fn len(&self) -> usize {
        self.entries.len() + self.videos.len()
    }

    // Both shapes compete for one budget and share the same recency clock.
    fn iter(&self) -> impl Iterator<Item = (Crop, &Arc<str>, &Entry)> {
        [Crop::Square, Crop::Video].into_iter().flat_map(|crop| {
            self.for_crop(crop)
                .iter()
                .map(move |(key, entry)| (crop, key, entry))
        })
    }

    fn tick(&self) -> u64 {
        let next = self.clock.get().wrapping_add(1);
        self.clock.set(next);
        next
    }

    /// A poll begins, in which other windows ask for what they show.
    pub(crate) fn begin_poll(&self) {
        self.poll.set(self.tick());
    }

    /// A view begins: what it draws counts as used, and what its poll asked for.
    pub(crate) fn begin_view(&self) {
        self.view.set(self.poll.get());
        self.untidy.set(false);
    }

    /// Keep to the limits without what may be on screen, however much that
    /// is. Out of sight no view tells what is, and playing on would keep every
    /// song's cover, so there the limits come first: the view the window comes
    /// back with asks for its tiles anew.
    fn prune(&mut self) {
        let view = self.view.get();
        self.full = (!self.drop_before(view)).then_some(view);
        if self.unseen && self.full.take().is_some() {
            for entry in self.entries.values_mut().chain(self.videos.values_mut()) {
                entry.asking = 0;
            }
            self.drop_before(u64::MAX);
            self.generation = self.generation.wrapping_add(1);
        }
    }

    /// Drop what a new view no longer draws, if the last one left too much.
    pub(crate) fn settle(&mut self) {
        if !self.unseen && self.full.is_some_and(|view| view != self.view.get()) {
            self.prune();
        }
    }

    /// Drop covers that nothing shows since the view that began at `tick`, oldest
    /// first, until the rest keeps to the limits. Whether it does.
    fn drop_before(&mut self, tick: u64) -> bool {
        let mut bytes: usize = self
            .iter()
            .filter_map(|(_, _, e)| e.ready.as_ref())
            .map(|r| r.bytes)
            .sum();
        bytes += self.sample.get_mut().bytes();
        if self.len() <= CAPACITY && bytes <= PIXEL_BUDGET {
            return true;
        }
        while self.len() > CAPACITY || bytes > PIXEL_BUDGET {
            let Some((crop, url, _)) = self
                .iter()
                .filter(|(_, url, entry)| {
                    !entry.shown(tick)
                        && entry.asking == 0
                        && !self.turn.as_ref().is_some_and(|turn| turn.uses(url))
                        && entry.loading.is_none()
                        && (bytes <= PIXEL_BUDGET || entry.ready.is_some())
                })
                .min_by_key(|(_, _, entry)| entry.used.get())
            else {
                return false;
            };
            let url = url.clone();
            self.waiting[crop as usize].get_mut().remove(&url);
            if let Some(cover) = self
                .for_crop_mut(crop)
                .remove(&url)
                .and_then(|entry| entry.ready)
            {
                bytes -= cover.bytes;
            }
        }
        true
    }

    fn join(&mut self, url: &str, crop: Crop, edge: u32, station: bool) -> bool {
        let Some(entry) = self.for_crop_mut(crop).get_mut(url) else {
            return false;
        };
        if let Some(loading) = &mut entry.loading {
            if !std::mem::take(&mut loading.handoff) {
                loading.tiles += 1;
            }
            return true;
        }
        !entry.needs(edge, station)
    }

    /// A tile's request mounts or unmounts.
    fn asks(&mut self, url: &str, crop: Crop, mounts: bool) {
        if let Some(entry) = self.for_crop_mut(crop).get_mut(url) {
            entry.asking = if mounts {
                entry.asking + 1
            } else {
                entry.asking.saturating_sub(1)
            };
        }
    }

    fn unmount(&mut self, url: &str, crop: Crop) {
        let entries = self.for_crop_mut(crop);
        let Some(entry) = entries.get_mut(url) else {
            return;
        };
        let Some(loading) = entry.loading.as_mut() else {
            return;
        };
        loading.tiles -= 1;
        if loading.tiles == 0 {
            entry.loading = None;
            if entry.ready.is_none() {
                entries.remove(url);
            }
            self.waiting[crop as usize].get_mut().remove(url);
            self.coloured.get_mut().remove(url);
        }
    }

    /// On success, the cover this one replaced.
    fn finish(
        &mut self,
        url: &str,
        crop: Crop,
        ticket: u64,
        result: Result<load::Decoded, load::Failure>,
    ) -> Result<Option<Cover>, ()> {
        let entry = self.for_crop_mut(crop).get_mut(url).ok_or(())?;
        // Reset or eviction can be followed by a request for the very same URL.
        if entry
            .loading
            .as_ref()
            .is_none_or(|job| job.ticket != ticket)
        {
            return Err(());
        }
        entry.loading = None;
        let mut cover = match result {
            Ok(loaded) => loaded.cover,
            Err(why) => {
                let wait = RETRY[(entry.failures as usize).min(RETRY.len() - 1)];
                entry.retry_at = Some(Instant::now() + wait);
                entry.failures = match why {
                    load::Failure::Retry => entry.failures.saturating_add(1),
                    load::Failure::Refused => 0,
                };
                self.coloured.get_mut().remove(url);
                return Err(());
            }
        };
        // The same picture larger: its colours would come out a shade away, and
        // everything that shows them would change once more.
        let mut previous = entry.ready.take().filter(|last| last.shows_what(&cover));
        if let Some(last) = &mut previous {
            (cover.accent, cover.dominant) = (last.accent, last.dominant);
            if last.fields.is_some() {
                if cover.fields.is_none() {
                    cover.bytes += field::BYTES;
                }
                cover.fields = last.fields.take();
                last.bytes -= field::BYTES;
            }
        }
        if let Some(before) = &entry.before {
            cover.bytes += before.bytes;
        }
        entry.ready = Some(cover);
        if std::mem::take(&mut entry.failures) > 0 {
            // It can be reached again, so the others need not wait longer
            // than after a first failure.
            let soon = Instant::now() + RETRY[0];
            for entry in self.entries.values_mut().chain(self.videos.values_mut()) {
                if let Some(at) = entry.failed() {
                    entry.retry_at = Some(at.min(soon));
                }
            }
        }
        self.prune();
        Ok(previous)
    }

    /// Whether the last task put its change on screen without a new view.
    pub(crate) fn landed_in_place(&mut self) -> bool {
        std::mem::take(&mut self.quiet)
    }
}

struct Arrival {
    key: Arc<str>,
    crop: Crop,
    ticket: u64,
    result: Result<load::Decoded, load::Failure>,
}

fn land(
    s: &mut State,
    key: &Arc<str>,
    crop: Crop,
    ticket: u64,
    result: Result<load::Decoded, load::Failure>,
) {
    // A key can rebuild the view even when Press has deferred the poll's
    // redraw. Keep placeholders in that tree until Rune resolves the drop.
    if Arc::strong_count(&s.press.payload) > 1 {
        s.art.after_drop.push(Arrival {
            key: key.clone(),
            crop,
            ticket,
            result,
        });
        return;
    }
    show(s, key, crop, ticket, result);
}

/// Once input is through, these are news for the accent and other windows
/// too. A paused player may get no other reply.
pub(crate) fn after_drop(s: &mut State, tx: &rune::Tx) -> bool {
    if s.art.after_drop.is_empty() || s.press.drop_waiting(tx) {
        return false;
    }
    for a in std::mem::take(&mut s.art.after_drop) {
        show(s, &a.key, a.crop, a.ticket, a.result);
    }
    s.art.quiet = false;
    true
}

fn show(
    s: &mut State,
    key: &Arc<str>,
    crop: Crop,
    ticket: u64,
    result: Result<load::Decoded, load::Failure>,
) {
    // A cover that failed before, and that no view has drawn since it was asked
    // for again: when it fails once more, its tiles show what they should.
    let again = s.art.for_crop(crop).get(key).is_some_and(|entry| {
        let job = entry.loading.as_ref();
        entry.failures > 0
            && entry.ready.is_none()
            && job.is_some_and(|job| job.ticket == ticket && ticket > s.art.view.get())
    });
    let result = s.art.finish(key, crop, ticket, result);
    // The last cover to land builds the view once, which draws every filled
    // tile as a plain cover again. That looks the same, so it can wait until a
    // list that scrolls has come to rest (`tidy`).
    let more = s.art.iter().any(|(_, _, entry)| entry.loading.is_some());
    s.art.quiet = if let Ok(previous) = result {
        if crop == Crop::Square {
            detail::upgrade(s, key, previous);
        }
        let filled = fill_in(s, key, crop);
        let later = filled && !more && scrolls(s);
        if later {
            s.art.untidy.set(true);
        }
        filled && (more || later)
    } else {
        s.art.waiting[crop as usize].get_mut().remove(key);
        let source = s.source();
        if let Some(entry) = s.art.for_crop_mut(crop).get_mut(key)
            && entry.failed().is_some()
            && !load::may_come(&source, key)
        {
            // Nothing wakes for a cover that never loads, or asks for it again.
            entry.failures = 0;
        }
        again
    };
}

/// How long a list stands before `tidy` takes it to be at rest. A hand on the
/// wheel pauses for less than this between two strokes.
const STANDS: f64 = 0.4;

fn scrolls(s: &State) -> bool {
    s.art.scrolled.is_some_and(|at| s.clock < at + STANDS)
}

/// Once a list has come to rest, let the covers go that left the screen. Whether
/// the view is due that waited for it.
pub(crate) fn tidy(s: &mut State, tx: &mut rune::Tx) -> bool {
    const WAKE: rune::WakeKey = rune::WakeKey::new(u64::from_be_bytes(*b"art-tidy"));
    if s.wheel.scrolling() {
        s.art.scrolled = Some(s.clock);
        return false;
    }
    let Some(at) = s.art.scrolled.filter(|_| !s.art.unseen) else {
        return false;
    };
    let full = s.art.full.is_some();
    if scrolls(s) {
        if full || s.art.untidy.get() {
            tx.wake_at_key(WAKE, at + STANDS);
        }
        return false;
    }
    s.art.scrolled = None;
    if full {
        s.art.prune();
    }
    s.art.untidy.take()
}

/// Ask again for the covers on screen that failed, with one view for all of
/// them and at most one each `GAP`, while a window that shows them can be
/// seen. Whether that view is due.
pub(crate) fn poll(s: &mut State, tx: &mut rune::Tx) -> bool {
    #[cfg(not(any(test, feature = "probe")))]
    ahead::poll(s, tx);
    const WAKE: rune::WakeKey = rune::WakeKey::new(u64::from_be_bytes(*b"art-fail"));
    let main = !s.hidden && tx.window_visible();
    // The small window asks by itself, but only when something wakes it.
    let mini = crate::mini::is_open(s)
        .then(|| s.current().and_then(track_url))
        .flatten();
    let view = s.art.view.get();
    let failed: Vec<(Crop, Arc<str>, Instant)> = s
        .art
        .iter()
        .filter_map(|(crop, url, entry)| {
            let at = entry.failed()?;
            let small = crop == Crop::Square && mini.as_deref() == Some(url.as_ref());
            (small || main && entry.used.get() >= view).then(|| (crop, url.clone(), at))
        })
        .collect();
    let Some(first) = failed.iter().map(|&(_, _, at)| at).min() else {
        tx.cancel_wake(WAKE);
        return false;
    };
    let now = Instant::now();
    let at = (s.art.asked_again).map_or(first, |last| first.max(last + GAP));
    if now < at {
        tx.wake_after_key(WAKE, at - now);
        return false;
    }
    s.art.asked_again = Some(now);
    for (crop, url, at) in failed {
        if at <= now + GAP
            && let Some(entry) = s.art.for_crop_mut(crop).get_mut(&url)
        {
            entry.retry_at = Some(now);
        }
    }
    true
}

/// A page opens, or the connection is back: ask for what failed as if new.
pub(crate) fn forget_failed(s: &mut State) {
    s.art.entries.retain(|_, entry| entry.failed().is_none());
    s.art.videos.retain(|_, entry| entry.failed().is_none());
}

/// Fill in the tiles that waited for this cover. Anything else that shows it,
/// such as the playing song or a colour taken from it, builds a new view.
fn fill_in(s: &mut State, url: &str, crop: Crop) -> bool {
    let asked = s.art.coloured.get_mut().remove(url);
    let Some(waiting) = s.art.waiting[crop as usize].get_mut().remove(url) else {
        return false;
    };
    let shown = |key: Option<&str>| key == Some(url);
    if asked
        || crate::browse::head_cover(s, url)
        || shown(s.current().and_then(track_url).as_deref())
        || shown(crate::controls::pending_cover(s))
    {
        return false;
    }
    let Some(cover) = s
        .art
        .for_crop_mut(crop)
        .get_mut(url)
        .filter(|e| !e.whole_in_use.get())
        .and_then(|e| e.ready.as_mut())
    else {
        return false;
    };
    // A larger tile joined this request and asks for more.
    if waiting.edge > cover.edge || waiting.split {
        return false;
    }
    waiting.land(cover);
    true
}

/// `physical` is how wide the tile that asks draws it.
fn request(s: &mut State, url: &Arc<str>, crop: Crop, physical: u32) {
    ask(s, url, crop, physical, false);
}

// Music search supplies a fixed 400 x 225 picture. Only the open station
// needs more than the square cut from it.
const STATION_THUMBNAIL: u32 = 225;

fn station_id<'a>(s: &State, url: &'a str, crop: Crop, physical: u32) -> Option<&'a str> {
    if crop != Crop::Square || physical <= STATION_THUMBNAIL || !s.scene.song_there() {
        return None;
    }
    let track = s.current()?;
    if !track.is_live()
        || track_url(track).as_deref() != Some(url)
        || s.art.entries.get(url).is_some_and(|e| e.station_missing)
    {
        return None;
    }
    let (id, file) = url
        .strip_prefix("https://i.ytimg.com/vi/")?
        .split_once('/')?;
    (id == track.id.0 && is_video_id(id) && file != "maxresdefault.jpg").then_some(id)
}

/// `ahead` for a page's covers before the page: the UI is busy with the window
/// and takes none, which would stop them after the first few.
fn ask(s: &mut State, url: &Arc<str>, crop: Crop, physical: u32, ahead: bool) {
    let station = station_id(s, url, crop, physical);
    if s.art.join(url, crop, edge_for(physical), station.is_some()) {
        return;
    }
    if s.art.len() >= CAPACITY && s.art.iter().all(|(_, _, e)| e.loading.is_some()) {
        return;
    }
    let ticket = s.art.tick();
    let post = s.post();
    let source = s.source();
    let key = url.clone();
    let station = station
        .map(|id| Arc::<str>::from(format!("https://i.ytimg.com/vi/{id}/maxresdefault.jpg")));
    #[cfg(not(any(test, feature = "probe")))]
    let disk = s.art.disk.clone();
    let work = task::boxed_on(&s.transport.runtime, async move {
        let read = |url| {
            load::read(
                source.clone(),
                url,
                crop,
                physical,
                #[cfg(not(any(test, feature = "probe")))]
                disk.clone(),
            )
        };
        // Keep one cache entry and one arrival. A missing high-resolution
        // thumbnail can itself be a decodable, tiny grey picture.
        let large = if let Some(url) = &station {
            read(url.clone())
                .await
                .ok()
                .filter(|image| image.cover.whole().size().0 > STATION_THUMBNAIL)
        } else {
            None
        };
        let missing = station.is_some() && large.is_none();
        let mut result = match large {
            Some(image) => Ok(image),
            None => read(key.clone()).await,
        };
        if ahead && let Ok(decoded) = &mut result {
            decoded.let_next();
        }
        post.send(move |s: &mut State| {
            // Hold the permit until the UI takes ownership, bounding queued frames too.
            if !s.transport.catalog.accepts_write(&source) {
                result = Err(load::Failure::Retry);
            } else if missing
                && let Some(entry) = s.art.entries.get_mut(&key)
                && entry
                    .loading
                    .as_ref()
                    .is_some_and(|job| job.ticket == ticket)
            {
                entry.station_missing = true;
            }
            land(s, &key, crop, ticket, result);
        });
    });
    let entry = s.art.for_crop_mut(crop).entry(url.clone()).or_default();
    entry.used.set(ticket);
    if ahead {
        entry.lend(ticket);
    }
    entry.drawn.set(entry.drawn.get().max(physical));
    entry.loading = Some(Loading {
        ticket,
        tiles: 1,
        handoff: false,
        task: work.abort_handle(),
    });
    entry.retry_at = None;
    if s.art.len() > CAPACITY {
        s.art.prune();
    }
}

#[cfg(any(feature = "perf-harness", feature = "probe"))]
pub(crate) fn perf_ready(s: &State) -> bool {
    s.art.iter().all(|(_, _, entry)| entry.loading.is_none())
}

pub(crate) fn reset(s: &mut State) {
    s.art.turn = None;
    s.art.soft = None;
    s.art.enlarged = false;
    #[cfg(not(any(test, feature = "probe")))]
    {
        s.art.ahead = None;
    }
    *s.art.sample.get_mut() = field::Sample::default();
    #[cfg(not(feature = "probe"))]
    {
        s.art.mini = Overlay::default();
    }
    s.art.generation = s.art.generation.wrapping_add(1);
    s.art.entries.clear();
    s.art.videos.clear();
    s.art.after_drop.clear();
    for waiting in &mut s.art.waiting {
        waiting.get_mut().clear();
    }
    s.art.coloured.get_mut().clear();
    if let Some(asleep) = &mut s.art.asleep {
        asleep.wanted.clear();
    }
    s.art.full = None;
}

/// Secondary windows and incoming songs share the main cache. Each subscribes
/// once and only releases the request it joined, even after a size upgrade.
#[derive(Default)]
pub(crate) struct Overlay {
    pending: Option<(Arc<str>, u64)>,
}

impl Overlay {
    pub(crate) fn pixels(&mut self, s: &mut State, url: Option<&str>, edge: u32) -> Option<Pixels> {
        let url = url.filter(|url| !url.is_empty() && url.len() <= 2048);
        if let Some((old, ticket)) = self.pending.take()
            && let Some(entry) = s.art.entries.get(&old)
            && entry
                .loading
                .as_ref()
                .is_some_and(|job| job.ticket == ticket)
        {
            if Some(old.as_ref()) == url {
                entry.lend(s.art.tick());
                self.pending = Some((old, ticket));
                return entry.ready.as_ref().map(|cover| cover.whole().clone());
            }
            s.art.unmount(&old, Crop::Square);
        }

        let url = url?;
        let key = if let Some((key, entry)) = s.art.entries.get_key_value(url) {
            entry.lend(s.art.tick());
            if !entry.needs(edge, false) {
                return entry.ready.as_ref().map(|cover| cover.whole().clone());
            }
            key.clone()
        } else {
            Arc::from(url)
        };
        request(s, &key, Crop::Square, edge);
        let entry = s.art.entries.get(&key)?;
        entry.lend(s.art.tick());
        if let Some(job) = &entry.loading {
            self.pending = Some((key, job.ticket));
        }
        entry.ready.as_ref().map(|cover| cover.whole().clone())
    }
}

#[cfg(not(feature = "probe"))]
pub(crate) fn mini_pending(s: &State) -> bool {
    s.art.mini.pending.is_some()
}

/// How large the cover is asked for that Mini shows, with so many pixels to a
/// point there. A smaller one than this has no colours for the window.
pub(crate) fn mini_edge(scale: f32) -> u32 {
    request_edge(crate::mini::COVER, scale).max(256)
}

/// For a window that is open on a screen of this scale, its own zoom included.
#[cfg(not(feature = "probe"))]
pub(crate) fn mini_pixels(s: &mut State, scale: Option<f32>) -> Option<Pixels> {
    let url = if scale.is_some() {
        s.current()
            .and_then(track_url)
            .filter(|url| url.len() <= 2048)
            .map(|url| {
                s.art
                    .entries
                    .get_key_value(url.as_ref())
                    .map_or_else(|| Arc::from(url.as_ref()), |(key, _)| key.clone())
            })
    } else {
        None
    };
    let mut image = std::mem::take(&mut s.art.mini);
    let scale = scale.unwrap_or(1.);
    let pixels = image.pixels(s, url.as_deref(), mini_edge(scale));
    s.art.mini = image;
    // What fills it, not the largest one that Now playing keeps.
    let cover = url
        .as_deref()
        .and_then(|url| s.art.entries.get(url)?.ready.as_ref());
    pixels.and(cover.map(|cover| cover.for_size(crate::mini::COVER, scale).clone()))
}

/// So many covers are read while the window gets its graphics back. A page that
/// shows more, on a very large window, keeps them.
const READ_IN_TIME: usize = 128;

/// The covers go with the graphics of a window out of sight, not before: it
/// comes back at once until then, sooner than covers are read.
pub(crate) fn sleep(s: &mut State) {
    // Without graphics no view may be built, so the last one says what is there.
    let view = s.art.view.get();
    let drawn = s.art.iter().filter(|(_, _, e)| e.used.get() >= view);
    let wanted: Vec<_> = drawn
        .filter_map(|(crop, url, e)| {
            // From the same file, but a row's without the full size.
            let edge = e.ready.as_ref()?.edge;
            let drawn = Some(e.drawn.get()).filter(|&drawn| edge_for(drawn) == edge);
            Some((crop, url.clone(), drawn.unwrap_or(edge)))
        })
        .collect();
    if wanted.len() > READ_IN_TIME {
        return;
    }
    reset(s);
    s.art.entries.shrink_to_fit();
    s.art.videos.shrink_to_fit();
    s.art.asleep = Some(Box::new(Asleep { wanted }));
}

/// The window is about to show. Its covers come from the disk while it gets
/// its graphics back, so that the first picture has them.
pub(crate) fn wake(s: &mut State) {
    let Some(asleep) = s.art.asleep.take() else {
        return;
    };
    s.art.generation = s.art.generation.wrapping_add(1);
    let mut wanted = asleep.wanted;
    // Once each, as large as any tile needs it.
    wanted.sort_by_key(|&(_, _, physical)| std::cmp::Reverse(physical));
    for (crop, url, physical) in wanted {
        // A small window may have it, but only as large as that needs it.
        let there = s.art.for_crop(crop).get(&url);
        if there.is_some_and(|e| e.loading.is_some() || !e.needs(edge_for(physical), false)) {
            continue;
        }
        ask(s, &url, crop, physical, true);
        if let Some(entry) = s.art.for_crop_mut(crop).get_mut(&url)
            && let Some(job) = &mut entry.loading
        {
            job.handoff = true;
        }
    }
}

/// Whether the mini player or the desktop lyrics take their colours from it.
fn other_window(s: &State, url: &str) -> bool {
    s.secondary_visible() && s.current().and_then(track_url).as_deref() == Some(url)
}

pub(crate) fn sleeve(s: &State) -> Option<Arc<str>> {
    Some(playing_entry(s)?.0.clone())
}

/// Only the smallest cover, as requested by a queue row, is ready.
pub(crate) fn playing_thumbnail_only(s: &State) -> bool {
    playing_entry(s).is_some_and(|(_, cover)| cover.edge == edge_for(1))
}

/// The cover that plays, at whatever size it is here already.
pub(crate) fn playing_pixels(s: &State) -> Option<&Pixels> {
    Some(playing_entry(s)?.1.whole())
}

/// This many covers of those that are here already, small, for a sample.
/// Nothing is fetched, and they come round again when there are fewer.
pub(crate) fn some_covers(s: &State, count: usize, size: f32) -> Vec<Option<&Pixels>> {
    let mut ready: Vec<_> = s
        .art
        .entries
        .iter()
        .filter_map(|(url, entry)| Some((url, entry.ready.as_ref()?)))
        .collect();
    ready.sort_unstable_by_key(|(url, _)| *url);
    let scale = s.art.scale.get();
    (0..count)
        .map(|i| Some(ready.get(i % ready.len().max(1))?.1.for_size(size, scale)))
        .collect()
}

/// A cover that is here already, for a card that is drawn as it is.
pub(crate) fn held(s: &State, url: &str, size: f32) -> Option<Pixels> {
    let entry = s.art.entries.get(url)?;
    let cover = entry.ready.as_ref()?;
    Some(cover.for_size(size, s.art.scale.get()).clone())
}

/// How many covers are decoded, and the bytes of what is here: not those of a
/// full size that waits in its file.
#[cfg(not(feature = "probe"))]
pub(crate) fn holds(s: &State) -> (usize, usize) {
    let ready = s.art.iter().filter_map(|(_, _, e)| e.ready.as_ref());
    ready.fold((0, s.art.sample.borrow().bytes()), |(n, sum), cover| {
        let sizes = cover.smaller.iter().map(|(_, pixels)| pixels);
        let pixels = sizes.chain(cover.pixels.get()).map(Pixels::size);
        let pixels: usize = pixels.map(|(w, h)| w as usize * h as usize * 4).sum();
        let file = cover.file.borrow().as_ref().map_or(0, |file| file.len());
        let fields = cover.fields.as_ref().map_or(0, |_| field::BYTES);
        (n + 1, sum + pixels + file + fields)
    })
}

/// Whether the playing song's own cover is still on its way.
pub(crate) fn awaited(s: &State) -> bool {
    s.current().and_then(track_url).is_some_and(|url| {
        let entry = s.art.entries.get(url.as_ref());
        entry.is_none_or(|e| e.ready.is_none() && e.retry_at.is_none())
    })
}

/// The light of the cover that plays, as the player bar has it.
pub(crate) fn playing_cells(s: &State) -> Option<crate::ui::light::Cells> {
    light_cells(s, playing_entry(s)?.0, true)
}

/// Whether this cover can be drawn now, at any size.
pub(crate) fn here(s: &State, url: &str) -> bool {
    s.art.entries.get(url).is_some_and(|e| e.ready.is_some())
}

/// A cover as the patches of colour its light is made of: softened for the
/// player bar, or as they are for the song's page.
pub(crate) fn light_cells(s: &State, url: &str, soft: bool) -> Option<crate::ui::light::Cells> {
    let entry = s.art.entries.get(url)?;
    entry.lent.set(s.art.tick());
    let pixels = entry.ready.as_ref()?.whole();
    s.art.sample.borrow_mut().light(pixels, soft)
}

/// Have what `light_cells` reads from this cover ready before it is asked for.
pub(crate) fn prepare_light(s: &State, url: &str) {
    let cover = s.art.entries.get(url).and_then(|e| e.ready.as_ref());
    if let Some(pixels) = cover.and_then(|cover| cover.pixels.get()) {
        s.art.sample.borrow_mut().prepare(pixels);
    }
}

pub(crate) fn playing_colours(s: &State) -> Option<(rune::Color, u32)> {
    if let Some(frame) = turn::frame(s) {
        return Some((frame.dominant, frame.accent));
    }
    let cover = playing_entry(s)?.1;
    Some((cover.dominant, cover.accent?))
}

pub(crate) fn accent(s: &State) -> Option<u32> {
    playing_colours(s).map(|(_, accent)| accent)
}

/// What all covers kept here take, at every size.
#[cfg(all(test, feature = "probe"))]
pub(crate) fn kept_bytes(s: &State) -> usize {
    let covers = s.art.iter().filter_map(|(_, _, e)| e.ready.as_ref());
    covers.map(|cover| cover.bytes).sum()
}

#[cfg(all(test, feature = "probe"))]
pub(crate) fn accent_for(s: &State, url: &str) -> Option<u32> {
    s.art.entries.get(url)?.ready.as_ref()?.accent
}

pub(crate) fn failed(s: &State, url: &str) -> bool {
    s.art
        .entries
        .get(url)
        .is_some_and(|e| e.ready.is_none() && e.retry_at.is_some())
}

pub(crate) fn dominant_for(s: &State, url: &str) -> Option<rune::Color> {
    let colour = s
        .art
        .entries
        .get(url)
        .inspect(|e| e.lent.set(s.art.tick()))
        .and_then(|e| e.ready.as_ref())
        .map(|c| c.dominant);
    if colour.is_none() {
        // A cover that is never requested would stay here. Forgetting them
        // all costs at most one landing without the view it needed, and the
        // last cover of a burst builds one anyway.
        let mut asked = s.art.coloured.borrow_mut();
        if asked.len() >= 256 {
            asked.clear();
        }
        asked.insert(url.into());
    }
    colour
}

fn playing_entry(s: &State) -> Option<(&Arc<str>, &Cover)> {
    let url = track_url(s.current()?)?;
    let cache = &s.art.entries;
    let (key, entry) = cache
        .get_key_value(url.as_ref())
        .filter(|(_, entry)| entry.ready.is_some() || entry.retry_at.is_some())
        .or_else(|| cache.get_key_value(crate::controls::pending_cover(s)?))?;
    entry.lent.set(s.art.tick());
    Some((key, entry.ready.as_ref()?))
}

/// A list thumbnail can become the current sleeve without another request.
/// Only then build its small field, once, from the cached decoded pixels.
pub(crate) fn current_colour(s: &mut State) -> Option<rune::Color> {
    s.current()?;
    if let Some(frame) = turn::frame(s) {
        return Some(if s.theme.themed {
            rune::Color::srgb(frame.accent)
        } else {
            frame.dominant
        });
    }
    // The logo colour is for an idle player. Missing artwork uses the
    // same neutral ink as a monochrome sleeve.
    let Some((url, cover)) = playing_entry(s) else {
        return Some(rune::Color::srgb(0x808080));
    };
    let colour = if s.theme.themed {
        rune::Color::srgb(cover.accent?)
    } else {
        cover.dominant
    };
    if cover.fields.is_none() && !s.theme.high_contrast {
        let url = url.clone();
        prepare_field(s, &url);
    }
    Some(colour)
}

fn prepare_field(s: &mut State, url: &str) {
    if let Some(entry) = s.art.entries.get(url)
        && let Some(cover) = &entry.ready
        && cover.fields.is_none()
    {
        entry.lend(s.art.tick());
        let fields = s
            .art
            .sample
            .get_mut()
            .light(cover.whole(), true)
            .as_ref()
            .map(field::fields_from);
        if let Some(fields) = fields
            && let Some(cover) = s.art.entries.get_mut(url).and_then(|e| e.ready.as_mut())
        {
            cover.fields = Some(fields);
            cover.bytes += field::BYTES;
            s.art.prune();
        }
    }
}

pub(crate) fn current_field(s: &State) -> Option<&field::Field> {
    // Cached artwork must not recolour the bar or the Now playing caption
    // when the OS turns on high contrast after the image has loaded.
    if s.theme.high_contrast {
        return None;
    }
    if let Some(frame) = turn::frame(s) {
        return Some(&frame.field);
    }
    let cover = playing_entry(s)?.1;
    Some(&cover.fields.as_ref()?[usize::from(!s.theme.dark)])
}

/// Covers wait here until a test says which frame they land in.
#[cfg(all(test, feature = "probe"))]
pub(crate) struct Held(tokio::sync::SemaphorePermit<'static>);

#[cfg(all(test, feature = "probe"))]
impl Held {
    pub(crate) fn new() -> Self {
        Self(load::hold())
    }

    /// Finish every request at the start of the next frame, where the
    /// loader's own results arrive.
    pub(crate) fn land(self, s: &State) {
        self.land_at(s, 640);
    }

    /// The same as wide as a tile of so many pixels has it.
    pub(crate) fn land_at(self, s: &State, physical: u32) {
        s.post().send(move |s: &mut State| {
            let waiting: Vec<_> = s
                .art
                .iter()
                .filter_map(|(crop, url, entry)| {
                    let job = entry.loading.as_ref()?;
                    job.task.abort();
                    Some((crop, url.clone(), job.ticket))
                })
                .collect();
            // A result keeps its permit until the player takes it, so the
            // loader's own tasks must be gone before this frame waits.
            drop(self.0);
            for some in waiting.chunks(load::AT_ONCE) {
                let jobs: Vec<_> = some
                    .iter()
                    .map(|(crop, url, _)| {
                        let read = load::read(s.source(), url.clone(), *crop, physical);
                        s.transport.runtime.spawn(read)
                    })
                    .collect();
                for ((crop, url, ticket), job) in some.iter().zip(jobs) {
                    let mut cover = s.transport.runtime.block_on(job).unwrap();
                    // This fixture reads every batch before the drop runs.
                    if let Ok(image) = &mut cover {
                        image.let_next();
                    }
                    land(s, url, *crop, *ticket, cover);
                }
            }
        });
    }
}

#[cfg(all(test, feature = "probe"))]
pub(crate) fn prime_field(s: &mut State, track: &Track) -> rune::Color {
    let url = Arc::<str>::from(track_url(track).unwrap().as_ref());
    let tile = s
        .transport
        .runtime
        .block_on(load::read(s.source(), url.clone(), Crop::Square, 226))
        .unwrap()
        .cover;
    let mean = tile.fields.as_ref().unwrap()[usize::from(!s.theme.dark)].mean;
    s.art.entries.insert(
        url,
        Entry {
            ready: Some(tile),
            ..Default::default()
        },
    );
    mean
}

fn radius(width: f32) -> f32 {
    (width / 9.).min(12.)
}

pub(crate) fn track_url(track: &Track) -> Option<Cow<'_, str>> {
    track
        .square_thumbnail()
        .filter(|url| !url.is_empty())
        .map(Cow::Borrowed)
        .or_else(|| video_url(track))
}

fn video_url(track: &Track) -> Option<Cow<'_, str>> {
    if let Some(url) = track.thumbnail.as_deref().filter(|url| !url.is_empty()) {
        return Some(Cow::Borrowed(url));
    }
    let id = &track.id.0;
    #[cfg(any(test, feature = "probe"))]
    if let Some(slug) = id.strip_prefix("demo-")
        && load::slug_ok(slug)
    {
        return Some(Cow::Owned(format!("demo://{slug}")));
    }
    // The relay can omit Up next thumbnails to fit its message budget.
    is_video_id(id).then(|| Cow::Owned(format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg")))
}

impl State {
    /// A round one stands for a person.
    fn placeholder(&self, tile: El, width: f32, height: f32, corner: f32) -> El {
        let t = &self.theme;
        let glyph = (height * 0.4).round();
        let empty = if let Some(own) = t.no_cover() {
            own
        } else if t.themed {
            t.raised
        } else {
            rune::Color::srgb(if t.dark { 0x272727 } else { 0xe5e5e5 })
        };
        tile.fill(empty).border(1., t.overlay(0.078, 0.102)).child(
            if corner * 2. < width {
                crate::ui::Icon::Note
            } else {
                crate::ui::Icon::Person
            }
            .element(glyph, t.dim.alpha(0.6))
            .absolute((width - glyph) * 0.5, (height - glyph) * 0.5)
            .a11y_hidden(),
        )
    }

    /// The placeholder of a tile whose cover is on its way, which the cover
    /// fills in where it stands.
    fn waiting(
        &self,
        empty: El,
        url: &Arc<str>,
        crop: Crop,
        [width, height, corner]: [f32; 3],
    ) -> El {
        let physical = physical_width(width, self.art.scale.get());
        let mut all = self.art.waiting[crop as usize].borrow_mut();
        let waiting = all.entry(url.clone()).or_default();
        waiting.edge = waiting.edge.max(request_edge(width, self.art.scale.get()));
        // Widths in the same interval always resolve to the same picture,
        // even when a small source has fewer levels. Videos have only one.
        let level = LEVELS
            .into_iter()
            .find(|side| crop == Crop::Square && *side >= physical)
            .unwrap_or(u32::MAX);
        let pixels = match waiting.pixels.iter().find(|(side, _)| *side == level) {
            Some((_, pixels)) => pixels.clone(),
            None => {
                // A clear dot rather than no picture: Rune keeps drawing a tile
                // whose picture is missing in every frame.
                let pixels = Pixels::from_rgba(1, 1, vec![0; 4]);
                waiting.pixels.push((level, pixels.clone()));
                pixels
            }
        };
        // The picture lies over the placeholder and stays clear until the
        // cover fills it. It is drawn over the corners of the tile, so it has them too.
        let picture = el()
            .absolute(0., 0.)
            .size(width, height)
            .radius(corner)
            .pixels(&pixels)
            .a11y_hidden();
        empty.child(picture)
    }

    pub(crate) fn cover(&self, track: &Track, size: f32) -> El {
        self.image(track_url(track).as_deref(), size)
    }

    pub(crate) fn image(&self, url: Option<&str>, size: f32) -> El {
        self.image_in(url, size, radius(size))
    }

    /// With this corner. A `radius` on what `image` gives would leave the picture its
    /// own one until the page is built again.
    pub(crate) fn image_in(&self, url: Option<&str>, size: f32, corner: f32) -> El {
        self.cropped_image(url, [size, size, corner], Crop::Square, None, None)
    }

    /// An artist, who is round wherever they are.
    pub(crate) fn artist(&self, url: Option<&str>, size: f32) -> El {
        self.image_in(url, size, size * 0.5)
    }

    /// Somebody's round picture over `letters`, which are there until it comes and stay if
    /// it does not.
    pub(crate) fn portrait(&self, url: &str, size: f32, letters: El) -> El {
        let round = [size, size, size * 0.5];
        self.cropped_image(Some(url), round, Crop::Square, None, Some(letters))
    }

    pub(crate) fn playing_cover(&self, track: Option<&Track>, size: f32, corner: f32) -> El {
        let url = track.and_then(track_url);
        self.cropped_image(
            url.as_deref(),
            [size, size, corner],
            Crop::Square,
            crate::controls::pending_cover(self),
            None,
        )
    }

    pub(crate) fn video_cover(&self, track: &Track, width: f32, height: f32) -> El {
        self.cropped_image(
            video_url(track).as_deref(),
            [width, height, radius(width)],
            Crop::Video,
            None,
            None,
        )
    }

    fn cropped_image(
        &self,
        url: Option<&str>,
        [width, height, corner]: [f32; 3],
        crop: Crop,
        previous: Option<&str>,
        instead: Option<El>,
    ) -> El {
        let ground = match &instead {
            Some(_) => rune::Color::TRANSPARENT,
            None => self.theme.no_cover().unwrap_or(self.theme.raised),
        };
        // What stands there without a picture.
        let stands = |tile: El| match instead {
            Some(own) => tile.child(own),
            None => self.placeholder(tile, width, height, corner),
        };
        let mut tile = el().size(width, height).fill(ground).radius(corner);
        let Some(url) = url.filter(|url| !url.is_empty() && url.len() <= 2048) else {
            return stands(tile);
        };
        let physical = physical_width(width, self.art.scale.get());
        let edge = edge_for(physical);
        let cached = self.art.for_crop(crop).get_key_value(url);
        let needs = cached.is_none_or(|(_, entry)| {
            entry.needs(edge, station_id(self, url, crop, physical).is_some())
        });
        let mut displayed = 0;
        if let Some((key, entry)) = cached {
            entry.draw(self.art.tick(), self.art.view.get(), physical);
            if entry.failed().is_some() {
                // `poll` sees when it is due.
                self.wake()();
            }
            if let Some(image) = &entry.ready {
                displayed = image.edge;
                let sample = if crate::browse::flight::enlarging(self, url, width) {
                    u32::MAX
                } else {
                    physical
                };
                let pixels = image.for_pixels(sample);
                tile = tile.pixels(pixels);
                if crop == Crop::Square
                    && let Some(soft) = &self.art.soft
                {
                    tile = tile.children(soft.over(url, sample, width, corner));
                }
                if needs {
                    self.art.waiting[crop as usize]
                        .borrow_mut()
                        .entry(key.clone())
                        .or_default()
                        .upgrade(image, physical);
                } else if image.pixels.get().is_some_and(|p| std::ptr::eq(p, pixels)) {
                    entry.whole_in_use.set(true);
                }
            }
        }
        let mut empty = false;
        if displayed == 0 {
            // Keep the new URL's request mounted even while old pixels
            // fill the tile. The same two-second deadline bounds both.
            if let Some(old) = previous.and_then(|key| self.art.entries.get(key))
                && let Some(image) = &old.ready
                && cached.is_none_or(|(_, entry)| entry.retry_at.is_none())
            {
                old.draw(self.art.tick(), self.art.view.get(), physical);
                tile = tile.pixels(image.for_size(width, self.art.scale.get()));
            } else {
                empty = true;
            }
        }
        if !needs {
            return if empty { stands(tile) } else { tile };
        }

        // A larger tile may share a pending thumbnail. Re-mount it to upgrade
        // once the smaller pixels arrive. Keep URLs out of Rune's diagnostic keys.
        let generation = self.art.generation;
        let failures = cached.map_or(0, |(_, entry)| entry.failures);
        let mut hash = DefaultHasher::new();
        (generation, url, crop, edge, displayed, failures).hash(&mut hash);
        let key = format!("art-{:x}", hash.finish());
        let url: Arc<str> = cached.map_or_else(|| url.into(), |(key, _)| key.clone());
        let leaving = url.clone();
        let tile = if empty {
            self.waiting(stands(tile), &url, crop, [width, height, corner])
        } else {
            tile
        };
        tile.child(
            el().size(width, height)
                .key(key)
                .on_mount(move |s: &mut State, tx| {
                    if s.art.generation == generation {
                        let other = other_window(s, &url);
                        match &mut s.art.asleep {
                            Some(asleep) if !other => {
                                asleep.wanted.push((crop, url.clone(), physical));
                            }
                            _ => {
                                request(s, &url, crop, physical);
                                s.art.asks(&url, crop, true);
                            }
                        }
                    }
                    tx.live_only();
                })
                .on_unmount(move |s: &mut State, tx| {
                    if s.art.generation == generation {
                        let mine = |(c, url, physical): &(Crop, Arc<str>, u32)| {
                            *c == crop && *url == leaving && edge_for(*physical) == edge
                        };
                        let wanted = s.art.asleep.as_mut().map(|asleep| &mut asleep.wanted);
                        if let Some(wanted) = wanted
                            && let Some(at) = wanted.iter().position(mine)
                        {
                            wanted.remove(at);
                        } else {
                            s.art.asks(&leaving, crop, false);
                            s.art.unmount(&leaving, crop);
                        }
                    }
                    tx.live_only();
                }),
        )
    }
}
