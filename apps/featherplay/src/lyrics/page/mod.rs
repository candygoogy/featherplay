//! The words of the song, in the places a window has for them.
//!
//! The page is given a place, the window's spring and the song's clock, and
//! draws. `Page::poll` moves what moves, through `Live` values: a travel sets
//! the scroll offset and what the lines trail by, a sung word the clips of one
//! row. The view is built again only when a line lights up, a set comes or goes,
//! or the reader scrolls past the lines that are built.
use std::rc::Rc;

use rune::{Color, El, Key, KeyEvent, Tx, WakeKey};

use crate::lyrics::Act;
use crate::song::ground::Spread;
use crate::ui::motion::{Motion, Tick, speed};

mod back;
mod breaks;
mod layer;
mod phrases;
mod place;
mod plan;
#[cfg(feature = "probe")]
pub(crate) mod preview;
mod sets;
pub(crate) mod single;
mod song;
#[cfg(all(test, feature = "probe"))]
mod tests;
mod travel;
mod view;
mod word;

pub(crate) use place::Place;
pub(super) use plan::{LEAST, Stop, TRAVEL, What};
pub(crate) use song::Words;
pub(crate) use song::additions;
pub(super) use song::{endings, side_plan};
pub(super) use travel::Trips;

pub(super) fn addition_pace(reduced: bool) -> f32 {
    if reduced {
        speed::MARK
    } else {
        (speed::REVEAL + speed::EXPAND) / 2.
    }
}

/// One name per line, in the order the listener sees it.
pub(super) fn line_name(original: &str, shown: [Option<&str>; 2]) -> String {
    let mut name = original.to_owned();
    for text in shown.into_iter().flatten().filter(|s| !s.trim().is_empty()) {
        name.push_str(". ");
        name.push_str(text);
    }
    name
}

use back::{Back, Reader};
use layer::Layer;
use place::Kind;

const WAKE: WakeKey = WakeKey::new(u64::from_be_bytes(*b"lyr-page"));
/// Turning the page by hand counts as a look around until the line is this near.
const LOOKED: f64 = 80.;
const BACK: f64 = 28.;
const RESTS: f64 = 260.;
/// A pointer that lies still over the words this long reads no more.
const STILL: f64 = 2500.;
/// The light in a word needs no more than some 60 frames a second, whatever the
/// screen can show. Less than a frame at 60 Hz, so that none is missed there.
const LIGHT: f64 = 13.;
/// It never moves less often than this, so that a held note glows evenly.
const FAINT: f64 = 33.;

/// How long to wait for a light that looks different after so many ms.
fn light(ms: f64) -> f64 {
    ms.clamp(LIGHT, FAINT)
}
/// The first words of a line are not cut off by a press on it.
const INTO: f64 = 20.;

/// What the place of the words says.
#[derive(Clone)]
pub(crate) enum Body {
    Words(Rc<Words>),
    /// Looking up the words of the song with this key.
    Looking(String),
    Missing(String, &'static str),
    Failed(String),
    /// Nobody knows whether it has any: LRCLIB is out.
    Down(String),
}

impl Body {
    fn key(&self) -> &str {
        match self {
            Self::Words(words) => &words.key,
            Self::Looking(key) | Self::Missing(key, _) | Self::Failed(key) | Self::Down(key) => key,
        }
    }

    fn words(&self) -> Option<&Rc<Words>> {
        match self {
            Self::Words(words) => Some(words),
            _ => None,
        }
    }
}

/// The inks of the lines, by how far they are from the one that is sung.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Inks {
    /// What has been sung of that line, and what of it is to come.
    pub voice: Color,
    /// The song's name and what else is small and has to be read.
    pub name: Color,
    /// They stand on a light page.
    pub pale: bool,
    pub ahead: Color,
    /// The next two, the two after them with the one before, and the rest.
    pub near: Color,
    pub soft: Color,
    pub softer: Color,
    /// Every other line while someone reads, and what stands under them.
    pub read: Color,
    pub quiet: Color,
    /// Behind the letters of the line that is sung: close to them, and wide.
    pub halo: Option<[Color; 2]>,
}

impl Inks {
    /// The sharp next line in a pair uses three readable inks. The
    /// pronunciation takes the colour of the unsung words as the voice starts.
    pub(crate) fn line(&self, k: f32, sung: f32, reading: f32, paired: f32) -> [Color; 3] {
        let line = self.at(k);
        let base = line.mix(self.ahead, paired).mix(self.near, reading);
        [
            base.mix(self.voice, sung),
            line.mix(self.near, paired.max(reading))
                .mix(self.ahead, sung),
            line.mix(self.read, sung.max(reading)),
        ]
    }

    /// `k` lines after the one that is sung.
    fn at(&self, k: f32) -> Color {
        let [near, soft, softer] = [self.near, self.soft, self.softer];
        match k {
            k if k <= -1. => soft.mix(softer, (-1. - k).min(1.)),
            k if k < 0. => near.mix(soft, -k),
            k if k <= 2. => near,
            k if k <= 3. => near.mix(soft, k - 2.),
            k if k <= 4. => soft,
            k => soft.mix(softer, (k - 4.).min(1.)),
        }
    }
}

/// The cover and its title on their way past the words, in the same points as a
/// `Place`.
#[derive(Clone, Copy)]
pub(crate) struct Over {
    pub cover: [f32; 4],
    pub title: [f32; 4],
    /// How much of the title is there.
    pub named: f32,
    /// Lines this near begin to go.
    pub near: f32,
}

impl Over {
    /// How much is left of a line in this place. Words alone are there above
    /// them, and words beside them below them or clear at their side, so no
    /// line goes twice.
    fn leaves(&self, [left, top, wide, high]: [f32; 4], alone: bool) -> f32 {
        let clear = |[x, y, w, h]: [f32; 4]| {
            let gap = if alone {
                y - top - high
            } else {
                // They pass a column at its side much nearer.
                let aside = (left - x - w).max(x - left - wide);
                (top - y - h).max(aside * 2.5)
            };
            crate::scene::smooth(gap / self.near)
        };
        clear(self.cover).min(1. - self.named * (1. - clear(self.title)))
    }
}

/// What the page is drawn for, on every poll.
pub(crate) struct Stage<'a> {
    pub inks: &'a Inks,
    /// Where the words end up, not where the window has got to.
    pub place: Place,
    /// The spring that takes the window there.
    pub drive: Motion,
    /// The light the page opens with, while it opens or closes.
    pub open: Option<Spread>,
    /// No line lies under these.
    pub over: Option<Over>,
    /// When the words of this song may come, and from which side: 1 from the
    /// right.
    pub due: f64,
    pub side: f32,
    pub reduced: bool,
    /// The strip that times the words takes this much at the foot.
    pub raised: f32,
    /// Only the line that is sung and the next one are there, as in full screen
    /// with the words alone. The page always goes with the song.
    pub pair: bool,
    /// Halo and blur: the setting "glow and depth", on a graphics card.
    pub effects: bool,
    pub romanized: bool,
    pub translated: bool,
    /// False while the page is closed, covered or minimised.
    pub seen: bool,
    /// The song's clock.
    pub position_ms: f64,
    pub running: bool,
    /// Not paused, though the sound may still be on its way.
    pub playing: bool,
    pub speed: f64,
    pub act: Act,
}

/// Where a press leads, by the lyrics' own count of the lines.
#[derive(Clone, Copy)]
pub(crate) enum Goal {
    Line(usize),
    /// Over a break, to the line after it.
    After(usize),
}

/// How the page reaches the state it lives in.
pub(crate) struct Host<S> {
    pub page: fn(&mut S) -> &mut Page,
    /// Go there, which is at this time in the song.
    pub press: fn(&mut S, Goal, f64, &mut Tx),
    /// A press by hand on a line or a gap began, or was let go.
    pub hold: fn(&mut S, bool, &mut Tx),
    /// A key on a line or a gap, before it presses it. Whether the app took it.
    pub key: fn(&mut S, &KeyEvent, &mut Tx) -> bool,
    pub retry: fn(&mut S, &mut Tx),
    /// A line was asked for its menu, or to be copied.
    pub menu: fn(&mut S, Asked),
    pub copy: fn(&mut S, &str),
    /// A scrolling column with this key, with the wheel as the app has it.
    pub scroll: fn(&str) -> El,
}

/// One line of the words, and the point of the window it was asked at.
pub(crate) struct Asked {
    pub key: String,
    pub text: String,
    /// Which line of the lyrics it is, if they have times.
    pub line: Option<usize>,
    pub at: [f32; 2],
}

impl<S> Clone for Host<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S> Copy for Host<S> {}

/// A reader's place in this sheet. The original, not one of its additions,
/// stands this far above or below the usual reading line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Bookmark {
    pub line: usize,
    pub offset: f32,
}

impl Bookmark {
    /// Prefer the same words after inserted lines. At a repeated chorus use
    /// the nearest occurrence. A rewritten line keeps its place by number.
    pub(super) fn after<'a>(
        self,
        text: &str,
        lines: impl Iterator<Item = (usize, &'a str)>,
    ) -> Option<Self> {
        let (line, _) = lines
            .filter(|(_, s)| !s.trim().is_empty())
            .min_by_key(|(i, s)| (s.trim() != text.trim(), i.abs_diff(self.line)))?;
        Some(Self { line, ..self })
    }
}

/// A correction only replaces the printed groups that changed. Their targets,
/// focus and layout belong to the lines outside those groups.
#[derive(Default)]
pub(super) struct Wording {
    revision: u32,
    lines: Vec<u32>,
    pending: bool,
    arriving: bool,
}

impl Wording {
    pub(super) fn revise<'a, 'b>(
        &mut self,
        old: impl ExactSizeIterator<Item = &'a str> + DoubleEndedIterator + Clone,
        new: impl ExactSizeIterator<Item = &'b str> + DoubleEndedIterator + Clone,
    ) {
        // An insertion shifts the following lines without rewriting them.
        let tail = if old.len() == new.len() {
            0
        } else {
            old.clone()
                .rev()
                .zip(new.clone().rev())
                .take_while(|(a, b)| a == b)
                .count()
        };
        self.revision = self.revision.wrapping_add(1);
        self.lines.resize(new.len(), 0);
        let through = new.len() - tail;
        for (i, (a, b)) in old.zip(new).take(through).enumerate() {
            if a != b {
                self.lines[i] = self.revision;
                self.pending = true;
            }
        }
    }

    /// Only the first commit can replace a mounted line. A later scroll can
    /// bring the same words back into view without an entrance.
    pub(super) fn step(&mut self, shown: bool, tx: &mut Tx) {
        self.arriving = std::mem::take(&mut self.pending) && shown && tx.window_visible();
        if self.arriving {
            // An answer arrives without a press. Keep the outgoing ink too
            // when the rest of the layout lands under Reduce motion.
            tx.animated();
        }
    }

    pub(super) fn draw(
        &self,
        parent: El,
        group: El,
        (i, row): (usize, usize),
        reduced: bool,
    ) -> El {
        let revision = self.lines.get(i).copied().unwrap_or_default();
        let group = group.key(format!("lyrics-copy-{i}-{row}-{revision}"));
        let corrected = self.arriving && revision == self.revision;
        crate::ui::motion::phrase(parent, group, corrected, reduced)
    }
}

/// While additions leave, keep what was drawn and just the latest answer.
struct Removing {
    next: Body,
    extras: [bool; 2],
    /// For each disappearing reading or meaning, its last drawn opacity.
    from: Vec<[Option<f32>; 2]>,
    left: Motion,
}

impl Removing {
    fn new(layer: &Layer, next: &Body, extras: [bool; 2], tick: Tick) -> Option<Self> {
        let (old, new) = layer.body.words().zip(next.words())?;
        if old.key != new.key || old.timed != new.timed || !old.same_lines(new) {
            return None;
        }
        let set = layer.sets.last()?;
        let mut from = Vec::new();
        for (n, block) in set.layout.blocks.iter().enumerate() {
            let Kind::Line(i) = block.kind else { continue };
            let verse = &new.verses[i];
            let has = [verse.romanized.is_some(), verse.translated.is_some()];
            let had = [block.romanized.is_some(), block.translated.is_some()];
            for k in 0..2 {
                if had[k] && !(extras[k] && has[k]) {
                    if from.is_empty() {
                        from.resize(old.verses.len(), [None; 2]);
                    }
                    from[i][k] = Some(set.lives[n].added[k].get());
                }
            }
        }
        if from.is_empty() {
            return None;
        }
        let mut left = Motion::paced(speed::TOUCH, speed::TOUCH);
        left.jump(true);
        left.step(false, tick);
        Some(Self {
            next: next.clone(),
            extras,
            from,
            left,
        })
    }

    fn draw(&self, layer: &Layer) {
        for set in &layer.sets {
            for (block, lives) in set.layout.blocks.iter().zip(&set.lives) {
                if let Kind::Line(i) = block.kind {
                    for (live, from) in lives.added.iter().zip(self.from[i]) {
                        if let Some(from) = from {
                            live.set(from * self.left.value());
                        }
                    }
                }
            }
        }
    }
}

/// The words, wherever they are shown.
pub(crate) struct Page {
    body: Option<Body>,
    layer: Option<Layer>,
    leaving: Option<Layer>,
    removing: Option<Removing>,
    inks: Option<Inks>,
    seen: bool,
    armed: bool,
    speed: f64,
    extras: [bool; 2],
    effects: bool,
    reduced: bool,
    act: Act,
    /// For a change of place that the window doesn't move for.
    own: Motion,
    ids: u32,
    /// The reader has gone somewhere else, how far, and when they last moved.
    away: Option<Away>,
    bookmark: Option<Bookmark>,
    /// They asked for the line that is sung.
    asked: bool,
    back: Back,
    /// The line that is sung and the next one have the page to themselves, and
    /// no others are built.
    pair: Motion,
    paired: bool,
    /// Someone reads: all lines are sharp. The pointer last moved over them
    /// then. And the halo while a song plays.
    pointed: Option<f64>,
    reading: Motion,
    glow: Motion,
    toned: bool,
    position_ms: f64,
    /// The line that Tab reaches.
    stop: Option<usize>,
    /// Nothing moves but the light in the rows that are sung.
    still: bool,
    /// Its own drawing changed and nothing around it, so it can be drawn alone.
    redraw: bool,
    /// While a parent moves, keep the same bindings until it rests.
    pub(super) live: bool,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            body: None,
            layer: None,
            leaving: None,
            removing: None,
            inks: None,
            seen: false,
            armed: false,
            speed: 1.,
            extras: [false; 2],
            effects: false,
            reduced: false,
            act: Act::default(),
            own: Motion::default(),
            ids: 0,
            away: None,
            bookmark: None,
            asked: false,
            back: Back::default(),
            pair: Motion::paced(speed::MARK, speed::MARK),
            paired: false,
            pointed: None,
            reading: Motion::paced(speed::MARK, speed::MARK),
            glow: Motion::paced(speed::MARK, speed::MARK),
            toned: false,
            position_ms: 0.,
            stop: None,
            still: false,
            redraw: false,
            live: false,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Away {
    far: f64,
    /// Only a hand that brought the page back can start this wait.
    resume: Option<f64>,
}

impl Page {
    /// Say something else from the next poll on. Another song fades over, the
    /// same one is laid out anew where it stands.
    pub(crate) fn show(&mut self, body: Body) {
        self.body = Some(body);
    }

    /// Nothing of the words stays, on the screen or in store.
    pub(crate) fn forget(&mut self) {
        *self = Self {
            ids: self.ids,
            armed: self.armed,
            ..Self::default()
        };
    }

    /// Where the words lie, while they can be seen.
    pub(crate) fn place(&self) -> Option<Place> {
        let layer = self.layer.as_ref().filter(|_| self.seen)?;
        layer.sets.last().map(|set| set.place)
    }

    #[cfg(all(test, feature = "probe"))]
    pub(crate) fn list(&self) -> Option<String> {
        Some(self.layer.as_ref()?.sets.last()?.key.clone())
    }

    /// How opaque a line was drawn, by the lyrics' own count.
    pub(crate) fn opacity(&self, line: usize) -> f32 {
        let layer = self.layer.as_ref().filter(|_| self.seen);
        layer.map_or(0., |layer| layer.opacity(line))
    }

    /// Whether the beginning of a line was drawn where it can be read, and not
    /// under `strip`.
    pub(crate) fn clear(&self, line: usize, strip: [f32; 4]) -> bool {
        let layer = self.layer.as_ref().filter(|_| self.seen);
        layer.is_some_and(|layer| layer.clear(line, strip))
    }

    /// Whether the page goes with the song.
    pub(crate) fn follows(&self) -> bool {
        self.away.is_none()
    }

    /// A manual position can be handed to the other view of this sheet.
    pub(super) fn bookmark(&self) -> Option<Bookmark> {
        if self.asked || !self.seen {
            return None;
        }
        let layer = self.layer.as_ref()?;
        let words = layer.body.words()?;
        let set = layer.sets.last()?;
        if self.follows() && (words.timed || set.y == 0.) {
            return None;
        }
        set.built
            .clone()
            .filter_map(|n| {
                let Kind::Line(i) = set.layout.blocks[n].kind else {
                    return None;
                };
                let lives = &set.lives[n];
                let top = set.top(n, lives.scale.get()) + lives.aside.get()[1];
                Some(Bookmark {
                    line: words.verses[i].line,
                    offset: top - set.place.h * set.place.hold,
                })
            })
            .min_by(|a, b| a.offset.abs().total_cmp(&b.offset.abs()))
    }

    pub(super) fn read_from(&mut self, mark: Bookmark) {
        self.bookmark = Some(mark);
        self.asked = false;
    }

    /// Go back to the line that is sung.
    pub(crate) fn follow(&mut self) {
        self.asked = true;
    }

    /// Hold the old rows until their ink has gone. A reversal relays the same
    /// words from their last opacity, just as a new answer does.
    fn removing(&mut self, extras: [bool; 2], tick: Tick, fresh: bool) -> bool {
        if let Some(mut out) = self.removing.take() {
            if !fresh && self.body.is_none() && out.extras == extras {
                out.left.step(false, tick);
                if out.left.moving() {
                    self.removing = Some(out);
                    return false;
                }
                self.body = Some(out.next);
                return true;
            }
            self.body.get_or_insert(out.next);
        }
        if !fresh
            && (self.body.is_some() || self.extras != extras)
            && let Some(layer) = &self.layer
            && let Some(out) = Removing::new(
                layer,
                self.body.as_ref().unwrap_or(&layer.body),
                extras,
                tick,
            )
        {
            self.removing = Some(out);
            self.body = None;
            return true;
        }
        false
    }

    /// Move everything to where it belongs now. Whether the view changed.
    pub(crate) fn poll(&mut self, stage: &Stage, tx: &mut Tx) -> bool {
        if !stage.seen || !(stage.place.w > 0. && stage.place.h > 0.) {
            self.sleep(tx);
            return false;
        }
        let tick = Tick::from(&*tx);
        let clock = tick.now * 1000.;
        let fresh = !std::mem::replace(&mut self.seen, true);
        let now = stage.position_ms;
        let mut dirty = false;

        let inks = *stage.inks;
        dirty |= self.inks.replace(inks) != Some(inks);
        let extras = [stage.romanized, stage.translated];
        dirty |= self.removing(extras, tick, fresh);
        let extras = if self.removing.is_some() {
            self.extras
        } else {
            extras
        };
        let mut relaid = std::mem::replace(&mut self.extras, extras) != extras;
        relaid |= std::mem::replace(&mut self.speed, stage.speed) != stage.speed;
        dirty |= std::mem::replace(&mut self.reduced, stage.reduced) != stage.reduced;
        dirty |= std::mem::replace(&mut self.effects, stage.effects) != stage.effects;
        let timing = (self.act == Act::Tap) != (stage.act == Act::Tap);
        dirty |= std::mem::replace(&mut self.act, stage.act) != stage.act;
        self.pair.follow(stage.pair, tick, !fresh);
        let paired = stage.pair && !self.pair.moving();
        dirty |= std::mem::replace(&mut self.paired, paired) != paired;
        if stage.pair {
            self.asked |= self.away.is_some();
            self.stop = None;
        }

        // Another song, or the same one with other times or more lines.
        let mut jump = fresh;
        if let Some(body) = self.body.take() {
            let same = self.layer.as_ref().is_some_and(|l| {
                // A plain sheet starts with its note, even halfway through a song.
                l.body.key() == body.key()
                    && std::mem::discriminant(&l.body) == std::mem::discriminant(&body)
                    && l.body.words().map(|w| w.timed) == body.words().map(|w| w.timed)
            });
            let reading = same.then(|| self.bookmark()).flatten();
            if same && let Some(layer) = &mut self.layer {
                let old = std::mem::replace(&mut layer.body, body);
                if !fresh
                    && let Some((a, b)) = old.words().zip(layer.body.words())
                    && !a.same_lines(b)
                {
                    layer.wording.revise(
                        a.verses.iter().map(|v| v.words.text.as_str()),
                        b.verses.iter().map(|v| v.words.text.as_str()),
                    );
                    if let Some(mark) = reading
                        && let Some(row) = a.verses.iter().find(|v| v.line == mark.line)
                    {
                        self.bookmark = mark.after(
                            &row.words.text,
                            b.verses.iter().map(|v| (v.line, v.words.text.as_str())),
                        );
                    }
                }
                layer.plan = layer.plan(stage.speed);
                layer.relay(&old, stage, extras, self.away.is_some(), clock);
            } else {
                self.stop = None;
                self.away = None;
                let last = self.layer.take().filter(|_| !fresh);
                let other = last.as_ref().is_some_and(|l| l.body.key() != body.key());
                let mut layer = Layer::new(body, stage.speed, clock);
                // The lookup bars have their own grace period.
                if last.is_some() && !matches!(layer.body, Body::Looking(_)) {
                    layer.come(if other { stage.side } else { 0. }, stage.due.max(clock));
                }
                // Words that nobody has seen yet leave the ones before to go.
                if let Some(mut old) = last.filter(|l| !l.unseen()) {
                    old.quit(stage.reduced, clock);
                    self.leaving = Some(old);
                }
                layer.snap(stage, extras, &mut self.ids);
                self.layer = Some(layer);
                jump = true;
            }
            dirty = true;
        } else if relaid && let Some(layer) = &mut self.layer {
            layer.plan = layer.plan(stage.speed);
            let body = layer.body.clone();
            layer.relay(&body, stage, extras, self.away.is_some(), clock);
            dirty = true;
        }
        if self.leaving.as_ref().is_some_and(Layer::gone) {
            self.leaving = None;
            dirty = true;
        }
        let Some(layer) = &mut self.layer else {
            return dirty;
        };

        layer.wording.step(true, tx);

        // Where the words lie.
        let here = layer.sets.last().map(|s| s.place);
        if fresh {
            layer.snap(stage, extras, &mut self.ids);
            dirty = true;
        } else if here != Some(stage.place) {
            let rides = stage.drive.moving();
            // A resize can change the type size too. The old rows may already
            // be outside the window, so they cannot fade into the new ones.
            let reflow =
                here.is_some_and(|h| h.window != stage.place.window || h.size == stage.place.size);
            if !rides && reflow {
                layer.move_all(stage, extras);
                jump = self.away.is_none();
            } else {
                if !rides {
                    self.own.jump(false);
                    self.own.step(true, tick);
                }
                let drive = if rides { stage.drive } else { self.own };
                layer.change(stage, drive, !rides, extras, &mut self.ids);
            }
            dirty = true;
        } else if self.own.moving() {
            self.own.step(true, tick);
        }
        let drives = [stage.drive, self.own];
        dirty |= layer.shares(drives, stage.reduced);

        // What is sung.
        let (relit, moved_on) = layer.light(now / stage.speed);
        let mut own = relit;
        if dirty || own || jump {
            layer.follow(stage, clock, jump);
        }
        let (riding, faded) = layer.ride(clock);
        if dirty || own || faded {
            layer.kindle();
        }
        let row = stage.act != Act::Tap && layer.follow_row(now, stage.speed);

        if let Some(mark) = self.bookmark.take()
            && !stage.pair
            && let Some(words) = layer.body.words()
            && let Some(i) = words.verses.iter().position(|v| v.line == mark.line)
            && let Some(n) = layer
                .sets
                .last()
                .and_then(|set| set.layout.find(Kind::Line(i)))
        {
            let scale = Layer::scale(layer.emphasis(i, clock), stage.reduced || !words.timed);
            let set = layer.sets.last_mut().unwrap();
            let top = set.top(n, scale) + set.lives[n].aside.get()[1];
            let by = top - set.place.h * set.place.hold - mark.offset;
            let end = f64::from(set.layout.end(set.place.h));
            set.jump((set.y + f64::from(by)).clamp(0., end));
            set.sent = None;
            self.away = words.timed.then(Away::default);
            dirty = true;
        }
        let mut resumed = std::mem::take(&mut self.asked);
        if resumed {
            self.away = None;
        }
        if let Some(away) = &mut self.away {
            let set = layer.sets.last();
            let to = set.map_or(0., |s| layer.hold(s, stage));
            let y = set.map_or(0., |s| s.y);
            let distance = (y - to).abs();
            away.far = away.far.max(distance);
            if distance >= BACK || away.far <= LOOKED {
                away.resume = None;
            } else if away.resume.is_some_and(|at| clock >= at) {
                self.away = None;
                resumed = true;
            }
        }
        let follows = self.away.is_none();
        own |= layer.compose(stage, clock, follows, jump || fresh);
        let moved = moved_on || resumed || row;
        layer.stays &= !moved && !jump && !timing;
        if follows && (moved || dirty || own) && !layer.stays {
            let still = !stage.running && !moved && !layer.settles();
            layer.go(stage, clock, jump || still);
        }
        own |= faded;
        let mut frames = layer.step(stage, clock, tx);
        own |= layer.reach();

        // The way back to the line.
        let timed = layer.body.words().is_some_and(|w| w.timed);
        let set = layer.sets.last();
        let reader = set.filter(|_| !follows && timed);
        let reader = reader.map(|set| Reader {
            layer,
            set,
            off: layer.hold(set, stage) - set.y,
            raised: stage.raised,
        });
        dirty |= if fresh && reader.is_none() {
            self.back.hide();
            true
        } else {
            self.back.poll(set, reader, tick.now, !stage.reduced, &inks)
        };
        frames |= self.back.moving();

        // How it is read, and what is drawn of the voice.
        let over = layer.over(now / stage.speed);
        let looks = self.pointed.map(|at| at + STILL).filter(|&at| at > clock);
        let reads = !follows || looks.is_some() && !stage.pair || !stage.playing || over;
        self.reading.follow(reads, tick, !fresh);
        self.glow.follow(stage.playing, tick, !fresh);
        let turns = self.reading.moving() || self.glow.moving() || self.pair.moving();
        let (sings, turned) = layer.sing(stage);
        // A seek within a paused word changes its glow too. Moving the
        // clip alone leaves the halo from the previous position.
        let sought = !stage.running && now != self.position_ms;
        self.position_ms = now;
        let visible = stage.running && (follows || layer.in_sight());
        let sings = sings.filter(|_| visible);
        frames |= riding || turns;
        if dirty || own || riding || turns || turned || sought || sings.is_some() || self.toned {
            let glow = word::PAUSED + (1. - word::PAUSED) * self.glow.value();
            let shares = [self.reading.value(), self.pair.value(), glow];
            layer.tone(&inks, stage, clock, shares);
            // Once more when all of it has come to rest.
            self.toned = riding || turns || sings.is_some();
        }
        for layer in [Some(&mut *layer), self.leaving.as_mut()]
            .into_iter()
            .flatten()
        {
            frames |= layer.pass(stage, clock, self.pair.value());
            layer.fade(stage, clock);
        }
        if let Some(out) = &self.removing {
            out.draw(layer);
            frames = true;
        }
        self.back.fade(layer, stage);
        let due = layer.due.filter(|&at| at > clock);
        frames |= layer.turn.is_some();
        // The view binds the lines anew, before the first of them moves.
        let still = !self.live && !frames && stage.open.is_none() && stage.over.is_none();
        own |= std::mem::replace(&mut self.still, still) != still;
        let next = if stage.running {
            layer.next(stage, visible)
        } else {
            None
        };
        let bars = matches!(layer.body, Body::Looking(_)) && clock < layer.bars.0 + 700.;
        let look = self.away.and_then(|a| a.resume);
        let waits = [
            frames.then_some(clock),
            sings.map(|ms| clock + ms),
            next.map(|ms| clock + ms),
            due,
            bars.then(|| clock.max(layer.bars.0 + 400.)),
            look,
            looks.filter(|_| stage.playing),
        ];
        match waits.into_iter().flatten().reduce(f64::min) {
            Some(at) => {
                self.armed = true;
                tx.wake_at_key(WAKE, at / 1000.);
            }
            None => self.rest(tx),
        }
        self.redraw = own && !dirty;
        dirty || own
    }

    /// Whether the last poll changed only what the page itself draws.
    pub(super) fn redraws_alone(&mut self) -> bool {
        std::mem::take(&mut self.redraw)
    }

    /// Keep the last drawing during an exit. Only its owner needs a wake.
    pub(super) fn rest(&mut self, tx: &mut Tx) {
        if std::mem::take(&mut self.armed) {
            tx.cancel_wake(WAKE);
        }
    }

    /// Closed or covered. The next time it is seen it stands where it belongs.
    pub(crate) fn sleep(&mut self, tx: &mut Tx) {
        self.rest(tx);
        if std::mem::take(&mut self.seen) {
            self.leaving = None;
            if let Some(out) = self.removing.take() {
                self.body.get_or_insert(out.next);
            }
            // A covered page is still the reader's. Only the gesture has ended.
            if let Some(away) = &mut self.away {
                away.resume = None;
            }
            self.pointed = None;
            self.own.jump(true);
        }
    }

    /// The reader moved the words by hand.
    fn let_go(&mut self, id: u32, y: f64, now: f64) {
        if self.pair.open() {
            // They stay with the song: the next poll puts them back.
            for set in self.layer.iter_mut().flat_map(|l| &mut l.sets) {
                set.sent = None;
            }
            return;
        }
        let Some(layer) = &mut self.layer else { return };
        for set in &mut layer.sets {
            set.stop();
            if set.id == id {
                set.y = y;
                set.sent = Some(y);
            }
        }
        // Without times there is no line to come back to.
        if !layer.body.words().is_some_and(|w| w.timed) {
            return;
        }
        let away = self.away.get_or_insert_default();
        away.resume = Some(now + RESTS);
    }

    /// The pointer moved over the words, or has left them. Whether they turn.
    fn point(&mut self, now: Option<f64>) -> bool {
        let seen = |at: Option<f64>| at.zip(now).is_some_and(|(at, now)| now - at < STILL / 2.);
        if seen(self.pointed) || self.pointed == now {
            return false;
        }
        self.pointed = now;
        true
    }

    /// Whether there are words, but no times for them.
    fn plain(&self) -> bool {
        let words = self.layer.as_ref().and_then(|l| l.body.words());
        words.is_some_and(|w| !w.timed)
    }

    fn scrolled(&mut self, id: u32, y: f64, by_hand: bool, tx: &mut Tx) {
        let now = tx.clock() * 1000.;
        let set = self
            .layer
            .as_ref()
            .and_then(|l| l.sets.iter().find(|s| s.id == id));
        let Some(set) = set else { return };
        // The page's own travel arrives here too. The app's wheel glide looks the
        // same, but only once `wheel` has let the page go.
        let timed = self.follows() && !self.plain();
        if !by_hand && (timed || (y - set.y).abs() < 0.5) {
            return;
        }
        self.let_go(id, y, now);
        tx.request_poll();
    }

    /// The wheel turned over the list with this key. The app glides there by
    /// itself, so the page has to be told that it is the reader who moves it.
    pub(crate) fn wheel(&mut self, list: &str, tx: &mut Tx) {
        let set = self.layer.as_ref().and_then(|l| l.sets.last());
        if let Some((id, y)) = set.filter(|s| s.key == list).map(|s| (s.id, s.y)) {
            self.let_go(id, y, tx.clock() * 1000.);
            tx.request_poll();
        }
    }

    /// What a menu needs to know about a line.
    fn asked(&self, i: usize, at: [f32; 2]) -> Option<Asked> {
        let layer = self.layer.as_ref()?;
        let words = layer.body.words()?;
        let verse = words.verses.get(i)?;
        Some(Asked {
            key: key(layer.sets.last()?.id, Kind::Line(i)),
            text: verse.words.text.to_string(),
            line: words.timed.then_some(verse.line),
            at,
        })
    }

    /// Where a press on this leads.
    fn goal(&mut self, kind: Kind) -> Option<(Goal, f64)> {
        let words = self.layer.as_ref()?.body.words()?;
        let (goal, start) = match kind {
            Kind::Line(i) => {
                self.stop = Some(i);
                let verse = words.verses.get(i)?;
                (Goal::Line(verse.line), verse.start)
            }
            Kind::Gap(i) => {
                let gap = words.gaps.get(i)?;
                let next = words.verses.get(gap.before?)?;
                (Goal::After(next.line), gap.end)
            }
            Kind::Outro | Kind::Note | Kind::Credit => return None,
        };
        Some((goal, start + INTO))
    }

    /// Move the focus between lines. The page stays where the reader takes it.
    fn walk(&mut self, from: Kind, e: &KeyEvent, tx: &mut Tx) -> bool {
        let step = match e.key {
            Key::Down => 1,
            Key::Up => -1,
            Key::PageDown => 6,
            Key::PageUp => -6,
            Key::Home => isize::MIN / 2,
            Key::End => isize::MAX / 2,
            _ => return false,
        };
        if e.mods.ctrl || e.mods.alt || e.mods.cmd || self.pair.open() {
            return false;
        }
        let Some(set) = self.layer.as_ref().and_then(|l| l.sets.last()) else {
            return false;
        };
        let blocks = &set.layout.blocks;
        let stops: Vec<_> = (0..blocks.len())
            .filter(|&i| matches!(blocks[i].kind, Kind::Line(_) | Kind::Gap(_)))
            .collect();
        let Some(at) = stops.iter().position(|&i| blocks[i].kind == from) else {
            return false;
        };
        let to = at.saturating_add_signed(step).min(stops.len() - 1);
        let block = &blocks[stops[to]];
        let (id, kind, h) = (set.id, block.kind, f64::from(set.place.h));
        let top = f64::from(block.y) - 80.;
        let bottom = f64::from(block.y + block.h) + 90. - h;
        let end = f64::from(set.layout.end(set.place.h));
        let y = set.y.max(bottom).min(top).clamp(0., end);
        self.let_go(id, y, tx.clock() * 1000.);
        if let Kind::Line(i) = kind {
            self.stop = Some(i);
        }
        tx.scroll_to_instant(viewport(id), 0., y as f32);
        tx.focus_when_shown(key(id, kind), true);
        tx.request_poll();
        true
    }
}

fn viewport(id: u32) -> String {
    format!("lyrics-page-{id}")
}

fn key(id: u32, kind: Kind) -> String {
    match kind {
        Kind::Line(i) => format!("lyrics-page-{id}-line-{i}"),
        Kind::Gap(i) => format!("lyrics-page-{id}-gap-{i}"),
        Kind::Outro => format!("lyrics-page-{id}-gap-outro"),
        Kind::Note => format!("lyrics-page-{id}-note"),
        Kind::Credit => format!("lyrics-page-{id}-credit"),
    }
}
