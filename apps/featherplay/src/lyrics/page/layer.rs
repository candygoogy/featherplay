//! One song in all its places: what is lit, where the page stands and how far
//! each set of words is drawn.
use std::collections::HashMap;

use rune::{Color, Easing, Live, Tx};

use super::place::{Block, Kind, Layout, Place, Rows};
use super::plan::{Stop, TRAVEL, What};
use super::sets::{Share, Turn};
use super::travel::Trips;
use super::{Body, Inks, Stage, light, song, viewport, word};
use crate::scene::smooth;
use crate::ui::motion::{Motion, Trail, speed};

mod appear;

const SMALL: f32 = 0.86;
/// Where on the way to the next song its words begin.
const COMES: f32 = 0.3;
/// A line farther away than this share of the height is not travelled to: the
/// words dissolve and arrive from a little way off.
const FAR: f64 = 0.6;
const NEAR: f64 = 56.;
const ARRIVES: f64 = 320.;
/// Lines built above and below what is seen, as a share of the height.
const SPARE: f32 = 0.4;
/// The dots fill in steps this far apart, too small to be seen one by one.
const DOT: f64 = 100.;

/// A value on its way between two others, in ms of the frame clock.
#[derive(Clone, Copy)]
pub(super) struct Fade {
    pub from: f32,
    pub to: f32,
    pub start: f64,
    pub time: f64,
    pub curve: Easing,
}

impl Fade {
    pub fn at(&self, now: f64) -> f32 {
        if self.over(now) {
            return self.to;
        }
        let k = ((now - self.start) / self.time).clamp(0., 1.);
        self.from + (self.to - self.from) * self.curve.eval(k as f32)
    }

    pub fn over(&self, now: f64) -> bool {
        now >= self.start + self.time
    }
}

/// The line that is sung, or the break, and the next one: how much of them is
/// seen where they have the page to themselves, now and before.
#[derive(Default)]
struct Pair {
    was: Vec<(Kind, f32)>,
    now: Vec<(Kind, f32)>,
    way: Option<Fade>,
    /// The last line, if dots come after it. They stand in its place.
    last: Option<usize>,
}

/// How far the one of two is gone, and the other is there, that follow one
/// another in one place.
fn turns(k: f32) -> [f32; 2] {
    [k / 0.6, (k - 0.6) / 0.4].map(|k| k.clamp(0., 1.))
}

impl Pair {
    fn of(list: &[(Kind, f32)], kind: Kind) -> f32 {
        list.iter().find(|l| l.0 == kind).map_or(0., |l| l.1)
    }

    /// What has the same place.
    fn twin(&self, kind: Kind) -> Option<Kind> {
        let last = Kind::Line(self.last?);
        match kind {
            Kind::Outro => Some(last),
            kind => (kind == last).then_some(Kind::Outro),
        }
    }

    fn level(&self, kind: Kind, clock: f64) -> f32 {
        let (was, now) = (Self::of(&self.was, kind), Self::of(&self.now, kind));
        let Some(way) = &self.way else { return now };
        // What leaves is gone before the others are there, and before anything
        // comes in its own place.
        let k = way.at(clock);
        let [goes, comes] = turns(k);
        let after = self.twin(kind).is_some_and(|k| Self::of(&self.was, k) > 0.);
        let k = match (now < was, after) {
            (true, _) => goes,
            (_, true) => comes,
            _ => k,
        };
        was + (now - was) * k
    }

    /// The same where the two are alone only as far as `paired`. Without them
    /// every line is there, and no dots after the last one.
    fn share(&self, kind: Kind, clock: f64, paired: f32) -> f32 {
        let level = self.level(kind, clock);
        let [goes, comes] = turns(paired);
        let alone = if self.twin(kind).is_some() {
            goes
        } else {
            paired
        };
        match kind {
            Kind::Outro => level * comes,
            _ => 1. + (level - 1.) * alone,
        }
    }

    fn go(&mut self, now: Vec<(Kind, f32)>, clock: f64, time: Option<f64>) {
        if self.now == now {
            return;
        }
        let kinds = self.was.iter().chain(&self.now).map(|l| l.0);
        let mut was: Vec<_> = kinds.map(|kind| (kind, self.level(kind, clock))).collect();
        was.retain(|l| l.1 > 0.);
        (self.was, self.now) = (was, now);
        self.way = time.map(|time| Fade {
            from: 0.,
            to: 1.,
            start: clock,
            time,
            curve: Easing::EASE_OUT,
        });
    }
}

/// How much of a line this far from the light is seen a little blurred, and
/// blurred. The next two and the one that is sung are sharp.
fn blur(k: f32) -> [f32; 2] {
    let past = |edge: f32| ((k.abs() - edge) / 0.5 + 0.5).clamp(0., 1.);
    let (soft, softer) = if k < 0. {
        (past(0.5), past(1.5))
    } else {
        (past(2.5), past(4.5))
    };
    [soft - softer, softer]
}

/// What stands under a line.
pub(super) fn added<'a>(body: &'a Body, block: &Block) -> [Option<&'a str>; 2] {
    let (Kind::Line(i), Some(words)) = (block.kind, body.words()) else {
        return [None; 2];
    };
    let verse = &words.verses[i];
    let of = |rows: &Option<Rows>, flow: &'a Option<song::Flow>| {
        let flow = flow.as_ref().filter(|_| rows.is_some());
        flow.map(|flow| flow.text.as_str())
    };
    [
        of(&block.romanized, &verse.romanized),
        of(&block.translated, &verse.translated),
    ]
}

/// The words leave, and arrive somewhere else.
#[derive(Clone, Copy)]
pub(super) enum Dissolve {
    Out(Fade),
    In(Fade),
}

pub(super) struct Lives {
    pub ink: Vec<Live<Color>>,
    /// What a sung row leaves of its own ink.
    pub rest: Vec<Live<f32>>,
    pub second: [Live<Color>; 2],
    pub plate: Vec<Live<f32>>,
    pub reading: Vec<Live<Color>>,
    pub roll: [Live<[f32; 2]>; 2],
    /// How much of the line is seen sharp, a little blurred and blurred.
    pub focus: [Live<f32>; 3],
    pub scale: Live<f32>,
    /// How much of it is there while the words come or go, and how far aside.
    pub seen: Live<f32>,
    pub aside: Live<[f32; 2]>,
    /// How far it was from here before rows were added under the lines, and how
    /// much was there then of its own two. How much of them is there now.
    shift: f32,
    from: [f32; 2],
    pub added: [Live<f32>; 2],
    /// The translation can change places within a block when its reading
    /// leaves or comes back. Keep the offset only for rows that move.
    pub meaning: Option<(f32, Live<[f32; 2]>)>,
    /// Where the first row of its own words was drawn, while lines are timed.
    pub first: Live<[f32; 4]>,
}

/// The words in one place.
pub(super) struct Set {
    pub id: u32,
    pub place: Place,
    pub layout: Layout,
    pub lives: Vec<Lives>,
    pub alpha: Live<f32>,
    pub share: Share,
    pub y: f64,
    /// What the viewport was last told.
    pub sent: Option<f64>,
    pub key: String,
    pub trips: Trips,
    pub dissolve: Option<Dissolve>,
    /// The blocks that are built.
    pub built: std::ops::Range<usize>,
    pub runs: Vec<word::Run>,
    pub readings: Vec<word::Run>,
    /// From the place before, while the same rows move to another.
    pub slide: Option<[f32; 2]>,
    pub slid: Live<[f32; 2]>,
    /// Where the two boxes were drawn that fade the words at the top and at the
    /// foot, while lines are timed.
    pub clips: [Live<[f32; 4]>; 2],
}

/// What is sung now.
#[derive(Default, PartialEq, Clone, Debug)]
pub(super) struct Lit {
    /// The last stop that was entered.
    pub stop: Option<usize>,
    pub lines: Vec<usize>,
    pub gap: Option<usize>,
    /// The last line that began.
    pub lead: Option<usize>,
}

/// One song in all its places.
pub(super) struct Layer {
    pub body: Body,
    pub wording: super::Wording,
    pub plan: Vec<Stop>,
    pub lit: Lit,
    /// The row being sung when a single original fills more than the page.
    row: usize,
    /// The same a poll ago, kept for its memory.
    before: Lit,
    pub sets: Vec<Set>,
    /// Where the focus is on its way from one line to the next.
    ride: (f64, Trips),
    pair: Pair,
    /// Each voice keeps its own light, including across interrupted seeks.
    voices: Vec<(usize, Fade)>,
    pub turn: Option<(Turn, bool)>,
    /// A song's words on their way in, from which side, and out. And when they
    /// may set off, while that is still to come.
    comes: Trail,
    side: f32,
    goes: Trail,
    pub due: Option<f64>,
    /// Rows were added under the lines and come in, from 1 to 0.
    settles: Trail,
    /// The page stays where they left it, until the song goes on.
    pub stays: bool,
    /// Whether all of it was drawn whole.
    whole: bool,
    pub dots: [Live<f32>; 3],
    /// Bars that say the words are on their way, after a moment.
    pub bars: (f64, Live<f32>),
}

impl Set {
    pub fn new(body: &Body, place: Place, extras: [bool; 2], ids: &mut u32) -> Self {
        *ids = ids.wrapping_add(1);
        let mut set = Self {
            id: *ids,
            place,
            layout: Layout {
                blocks: Vec::new(),
                focus: None,
                opens: false,
                total: 0.,
            },
            lives: Vec::new(),
            alpha: Live::new(0.),
            share: Share::default(),
            y: 0.,
            sent: None,
            key: viewport(*ids),
            trips: Trips::default(),
            dissolve: None,
            built: 0..0,
            runs: Vec::new(),
            readings: Vec::new(),
            slide: None,
            slid: Live::new([0.; 2]),
            clips: [0, 1].map(|_| Live::new([0.; 4])),
        };
        set.lay(body, extras);
        set
    }

    pub fn lay(&mut self, body: &Body, [romanized, translated]: [bool; 2]) {
        let Some(words) = body.words() else { return };
        let focus = self.layout.focus;
        self.layout = Layout::new(words, &self.place, romanized, translated);
        self.layout.compose(focus);
        self.lives = self
            .layout
            .blocks
            .iter()
            .map(|block| Lives {
                ink: block
                    .words
                    .list
                    .iter()
                    .map(|_| Live::new(Color::TRANSPARENT))
                    .collect(),
                rest: block.words.list.iter().map(|_| Live::new(1.)).collect(),
                plate: block
                    .romanized
                    .iter()
                    .flat_map(|ro| &ro.list)
                    .map(|_| Live::new(1.))
                    .collect(),
                reading: block
                    .romanized
                    .iter()
                    .flat_map(|ro| &ro.list)
                    .map(|_| Live::new(Color::TRANSPARENT))
                    .collect(),
                roll: [0, 1].map(|_| Live::new([0.; 2])),
                second: [0, 1].map(|_| Live::new(Color::TRANSPARENT)),
                focus: [1., 0., 0.].map(Live::new),
                scale: Live::new(1.),
                seen: Live::new(f32::from(block.kind != Kind::Outro)),
                aside: Live::new([0.; 2]),
                shift: 0.,
                from: [1.; 2],
                added: [0, 1].map(|_| Live::new(1.)),
                meaning: None,
                first: Live::new([0.; 4]),
            })
            .collect();
        self.runs.clear();
        self.readings.clear();
        self.built = 0..0;
    }

    /// Where the letters of a block are, in the same points as the place.
    fn letters(&self, n: usize, words: Option<&song::Words>) -> [f32; 4] {
        let (block, p) = (&self.layout.blocks[n], &self.place);
        let rows = [
            Some(&block.words),
            block.romanized.as_ref(),
            block.translated.as_ref(),
        ];
        let rows = rows
            .into_iter()
            .flatten()
            .filter(|rows| !rows.list.is_empty());
        let ends = rows.map(|rows| (rows.wide.iter().copied().fold(0., f32::max), rows.end()));
        let ends = ends.reduce(|a, b| (a.0.max(b.0), a.1.max(b.1)));
        let (top, wide, end) = match (ends, block.kind) {
            (Some((wide, end)), _) => (block.words.y, wide, end),
            // The dots, and what they mean.
            (None, Kind::Gap(_) | Kind::Outro) => (0., p.size * 4., block.h),
            _ => (0., p.inner(), block.h),
        };
        let right = matches!(block.kind, Kind::Line(i)
            if words.is_some_and(|w| w.verses[i].answer || w.verses[i].script == song::Script::Right));
        let left = match (p.middle, right) {
            (true, _) => (p.inner() - wide) * 0.5,
            (_, true) => p.inner() - wide,
            _ => 0.,
        };
        let [x, y] = self.slid.get();
        [
            p.x + p.pads[0] + left + x,
            p.y + block.y + top - self.y as f32 + y,
            wide,
            end - top,
        ]
    }

    fn relay(&mut self, body: &Body, extras: [bool; 2], lead: Option<Kind>, place: Place) {
        let top = |set: &Set, kind: Kind| {
            set.layout
                .find(kind)
                .map(|i| set.layout.blocks[i].y - set.place.h * set.place.hold)
        };
        let anchor = lead.or_else(|| self.reading());
        let before = anchor.and_then(|kind| top(self, kind));
        self.place = place;
        self.lay(body, extras);
        self.stop();
        let after = anchor.and_then(|kind| top(self, kind));
        self.push(before.zip(after).map_or(0., |(a, b)| b - a));
    }

    /// Everything lies this much further down, and the page goes with it.
    fn push(&mut self, by: f32) {
        let end = f64::from(self.layout.end(self.place.h));
        let y = (self.y + f64::from(by)).clamp(0., end);
        self.trips.shift(y - self.y);
        self.y = y;
    }

    /// How far down the first row of a block is drawn at this scale.
    pub fn top(&self, n: usize, scale: f32) -> f32 {
        let block = &self.layout.blocks[n];
        let pivot = block.pivot();
        block.y + pivot + (block.words.y - pivot) * scale - self.y as f32
    }

    /// Other rows under the same lines. The one that is `sung` stays, and the
    /// others set off from where they were drawn, with `left` of the last such
    /// change still to go.
    fn add(&mut self, [old, new]: [&Body; 2], extras: [bool; 2], sung: Option<Kind>, left: f32) {
        let anchor = sung.or_else(|| self.reading());
        let was = std::mem::take(&mut self.lives);
        let tops = was.iter().enumerate();
        let tops = tops.map(|(n, l)| self.top(n, l.scale.get()) + l.shift * left);
        let tops: Vec<f32> = tops.collect();
        let blocks = std::mem::take(&mut self.layout.blocks);
        self.lay(new, extras);
        let places = blocks.iter().enumerate().map(|(n, b)| (b.kind, n));
        let places: HashMap<Kind, usize> = places.collect();
        let before = |kind: Kind| places.get(&kind).copied();
        let by = anchor.and_then(|kind| {
            let (o, n) = (before(kind)?, self.layout.find(kind)?);
            Some(self.top(n, was[o].scale.get()) - tops[o])
        });
        self.push(by.unwrap_or(0.));
        for n in 0..self.lives.len() {
            let block = &self.layout.blocks[n];
            let Some(o) = before(block.kind) else {
                continue;
            };
            let shift = tops[o] - self.top(n, was[o].scale.get());
            let (had, has) = (added(old, &blocks[o]), added(new, block));
            let lives = &mut self.lives[n];
            lives.shift = shift;
            if had[1] == has[1]
                && let Some((before, after)) =
                    blocks[o].translated.as_ref().zip(block.translated.as_ref())
            {
                let left = was[o].meaning.as_ref().map_or(0., |(_, at)| at.get()[1]);
                let by = left + (before.y - blocks[o].shift()) - (after.y - block.shift());
                if by.abs() > 0.05 {
                    lives.meaning = Some((by, Live::new([0., by])));
                }
            }
            for k in 0..2 {
                if has[k].is_some() {
                    let same = had[k] == has[k];
                    lives.from[k] = if same { was[o].added[k].get() } else { 0. };
                }
            }
        }
    }

    fn reading(&self) -> Option<Kind> {
        // At the start leave the note and the first row in place.
        if self.y <= 0. {
            return None;
        }
        let y = self.y as f32 + self.place.h * self.place.hold;
        let blocks = &self.layout.blocks;
        let i = blocks.partition_point(|b| b.y + b.h <= y);
        blocks.get(i).map(|b| b.kind)
    }

    pub fn stop(&mut self) {
        self.trips.clear();
        self.dissolve = None;
    }

    pub fn jump(&mut self, to: f64) {
        self.stop();
        self.y = to;
    }

    /// Put the page at `to` by the moment `time` has passed.
    pub fn travel(&mut self, clock: f64, time: f64, to: f64, reduced: bool) {
        let heading = match self.dissolve {
            // The words are on their way out: they arrive at the right place.
            Some(Dissolve::Out(_)) => return,
            _ => self.trips.target().unwrap_or(self.y),
        };
        if (to - heading).abs() < 1. {
            return;
        }
        if reduced || (to - self.y).abs() > f64::from(self.place.h) * FAR {
            self.dissolve = Some(Dissolve::Out(Fade {
                from: 1.,
                to: 0.,
                start: clock,
                time: 90.,
                curve: Easing::Linear,
            }));
        } else {
            self.trips.go(clock, time, self.y, to);
        }
    }

    /// Whether the lines that will be seen are built, and if not, build them.
    pub fn reach(&mut self) -> bool {
        let h = self.place.h;
        let ends = [self.y, self.trips.target().unwrap_or(self.y)].map(|y| y as f32);
        let (top, bottom) = (ends[0].min(ends[1]), ends[0].max(ends[1]) + h);
        let need = self.layout.between(top, bottom);
        if self.built.start <= need.start && need.end <= self.built.end && !self.built.is_empty() {
            return false;
        }
        let built = self.layout.between(top - h * SPARE, bottom + h * SPARE);
        let changed = built != self.built;
        self.built = built;
        changed
    }
}

impl Layer {
    pub fn new(body: Body, speed: f64, clock: f64) -> Self {
        let mut layer = Self {
            body,
            wording: super::Wording::default(),
            plan: Vec::new(),
            lit: Lit::default(),
            before: Lit::default(),
            sets: Vec::new(),
            ride: (0., Trips::default()),
            pair: Pair::default(),
            voices: Vec::new(),
            turn: None,
            comes: Trail::at(1.),
            side: 0.,
            goes: Trail::at(0.),
            due: None,
            settles: Trail::at(0.),
            stays: false,
            row: 0,
            whole: true,
            dots: [0, 1, 2].map(|_| Live::new(0.26)),
            bars: (clock, Live::new(0.)),
        };
        layer.plan = layer.plan(speed);
        layer
    }

    pub fn plan(&self, speed: f64) -> Vec<Stop> {
        self.body.words().map_or_else(Vec::new, |w| w.plan(speed))
    }

    /// One set, whole, where it belongs.
    pub fn snap(&mut self, stage: &Stage, extras: [bool; 2], ids: &mut u32) {
        let last = self.sets.pop();
        let mut set = match last {
            Some(mut set) => {
                if set.place != stage.place {
                    set.relay(&self.body, extras, None, stage.place);
                }
                set
            }
            None => Set::new(&self.body, stage.place, extras, ids),
        };
        set.share = Share::FULL;
        set.slide = None;
        set.slid.snap([0.; 2]);
        self.sets = vec![set];
        self.turn = None;
    }

    /// Keep the line being read when extra rows arrive, even far from the voice.
    /// `old` is what the page said before. Rows under the same lines come softly.
    pub fn relay(&mut self, old: &Body, stage: &Stage, extras: [bool; 2], away: bool, clock: f64) {
        let gap = self.lit.gap.map(|i| self.gap(i));
        let lead = gap.or(self.lit.lead.map(Kind::Line)).filter(|_| !away);
        let same = (old.words().zip(self.body.words())).is_some_and(|(a, b)| a.same_lines(b));
        // Two lines alone share their room anew, and the page goes there.
        self.stays = same && stage.place.room().is_none();
        if !same {
            for set in &mut self.sets {
                set.relay(&self.body, extras, lead, set.place);
            }
            return;
        }
        let left = self.settles.value();
        let mut settles = false;
        for set in &mut self.sets {
            set.add([old, &self.body], extras, lead, left);
            for lives in &mut set.lives {
                if stage.reduced {
                    lives.shift = 0.;
                    lives.meaning = None;
                }
                settles |=
                    lives.shift.abs() > 0.05 || lives.from != [1.; 2] || lives.meaning.is_some();
            }
        }
        if settles {
            let pace = super::addition_pace(stage.reduced);
            self.settles.jump(1.);
            self.settles.go(0., pace, clock / 1000.);
        }
    }

    /// Whether rows that were added are still on their way in.
    pub fn settles(&self) -> bool {
        self.settles.moving()
    }

    pub fn move_all(&mut self, stage: &Stage, extras: [bool; 2]) {
        if let Some(mut set) = self.sets.pop() {
            set.relay(&self.body, extras, None, stage.place);
            set.share = Share::FULL;
            set.slide = None;
            set.slid.snap([0.; 2]);
            self.sets = vec![set];
        }
        self.turn = None;
    }

    /// The words go to another place, as far as `drive` has.
    pub fn change(
        &mut self,
        stage: &Stage,
        drive: Motion,
        own: bool,
        extras: [bool; 2],
        ids: &mut u32,
    ) {
        let place = stage.place;
        self.stays = false;
        let found = self.sets.iter().position(|s| s.place == place);
        let set = if let Some(i) = found {
            // A press back takes over the words that are still there.
            self.sets.remove(i)
        } else if let Some(i) = self.sets.iter().position(|s| s.place.same_rows(&place)) {
            let mut set = self.sets.remove(i);
            let [x, y] = set.slid.get();
            set.slide =
                (!stage.reduced).then_some([set.place.x + x - place.x, set.place.y + y - place.y]);
            set.place = place;
            // The height decides where the lines begin.
            let shares = set.share;
            let focus = set.layout.focus;
            let lead = Kind::Line(self.lit.lead.unwrap_or(0));
            let before = set.layout.find(lead).map(|i| set.layout.blocks[i].y);
            set.layout = match self.body.words() {
                Some(words) => Layout::new(words, &place, extras[0], extras[1]),
                None => set.layout,
            };
            set.layout.compose(focus);
            set.share = shares;
            set.built = 0..0;
            set.stop();
            let after = set.layout.find(lead).map(|i| set.layout.blocks[i].y);
            if let Some((a, b)) = before.zip(after) {
                set.y = (set.y + f64::from(b - a)).max(0.);
            }
            set
        } else {
            let mut set = Set::new(&self.body, place, extras, ids);
            // Someone reading ahead goes on at the same line.
            if let Some(kind) = self.sets.last().and_then(Set::reading)
                && let Some(i) = set.layout.find(kind)
            {
                set.y = set.layout.offset(i, &place);
            }
            set
        };
        self.sets.push(set);
        let last = self.sets.len() - 1;
        if stage.reduced && !place.middle {
            // The cover stands there at once, so what it covers is gone.
            for set in self.sets.iter_mut().filter(|set| set.place.middle) {
                set.share.now = 0.;
            }
        }
        let shares = self.sets.iter_mut().enumerate();
        let shares = shares.map(|(i, s)| (i == last, &mut s.share));
        self.turn = Some((Turn::new(drive, shares), own));
    }

    /// How much every set shows. Whether one has gone.
    pub fn shares(&mut self, [window, own]: [Motion; 2], reduced: bool) -> bool {
        let Some((turn, rides_own)) = &self.turn else {
            return false;
        };
        let drive = if *rides_own { own } else { window };
        if !drive.moving() {
            self.turn = None;
            let last = self.sets.pop();
            let gone = !self.sets.is_empty();
            self.sets.clear();
            self.sets.extend(last);
            for set in &mut self.sets {
                set.share = Share::FULL;
                set.slide = None;
                set.slid.snap([0.; 2]);
            }
            return gone;
        }
        // The whole side leaves: every set goes with it as it is.
        if !turn.follows(drive) {
            return false;
        }
        let last = self.sets.len() - 1;
        for (i, set) in self.sets.iter_mut().enumerate() {
            turn.draw(drive, i == last, &mut set.share);
            if let Some([x, y]) = set.slide.filter(|_| !reduced) {
                let left = 1. - turn.way(drive);
                set.slid.snap([x * left, y * left]);
            }
        }
        false
    }

    /// Whether something lit up or went out, and whether the page may have to move.
    pub fn light(&mut self, now: f64) -> (bool, bool) {
        std::mem::swap(&mut self.lit, &mut self.before);
        self.lit.lines.clear();
        (self.lit.stop, self.lit.gap, self.lit.lead) = (None, None, None);
        for (n, stop) in self.plan.iter().enumerate() {
            if stop.enter > now {
                continue;
            }
            self.lit.stop = Some(n);
            match stop.what {
                What::Line(i) => {
                    self.lit.lead = Some(i);
                    if now < stop.leave {
                        self.lit.lines.push(i);
                    }
                }
                What::Gap(i) if now < stop.leave => self.lit.gap = Some(i),
                What::Gap(_) => {}
            }
        }
        (self.lit != self.before, self.lit.stop != self.before.stop)
    }

    /// Only a voice too tall to fit needs to move within a line. Use the same
    /// timings as its light, including a phrase split across multiple rows.
    pub fn follow_row(&mut self, now: f64, speed: f64) -> bool {
        let current = || {
            let set = self.sets.last()?;
            let line = self.lit.lead.filter(|_| self.lit.gap.is_none())?;
            let mut rows = set
                .runs
                .iter()
                .rev()
                .filter(|r| r.line == line && r.row > 0)
                .peekable();
            rows.peek()?;
            let block = &set.layout.blocks[set.layout.find(Kind::Line(line))?];
            let [top, bottom] = set.place.fades();
            let foot = set.place.pair.unwrap_or(set.place.h - bottom);
            if block.words.end() - block.words.y <= foot - top {
                return None;
            }
            let verse = &self.body.words()?.verses[line];
            if set.place.pair.is_some() && verse.parts.is_empty() {
                // With only a line stamp, share its time across the rows. The
                // ordinary playback clock already polls once a second.
                let stop = self.plan.get(self.lit.stop?)?;
                let end = if stop.leave.is_finite() {
                    stop.leave * speed
                } else {
                    verse.start + song::SUNG
                };
                let share = ((now - verse.start) / (end - verse.start).max(1.)).clamp(0., 1.);
                return Some((share * block.words.list.len() as f64) as usize);
            }
            rows.find(|r| r.begun(now)).map(|r| r.row)
        };
        let row = current().unwrap_or(0);
        std::mem::replace(&mut self.row, row) != row
    }

    /// A word sweep belongs to its voice until the last of its light is gone.
    pub fn kindle(&mut self) {
        let Some(words) = self.body.words().filter(|w| w.timed) else {
            return;
        };
        for set in &mut self.sets {
            set.readings
                .retain(|r| self.voices.iter().any(|v| v.0 == r.line));
            set.runs
                .retain(|r| self.voices.iter().any(|v| v.0 == r.line));
            for &(i, _) in &self.voices {
                if set.runs.iter().any(|r| r.line == i) {
                    continue;
                }
                let Some(at) = set.layout.find(Kind::Line(i)) else {
                    continue;
                };
                let verse = &words.verses[i];
                let rows = &set.layout.blocks[at].words;
                set.runs.extend(word::light(
                    i,
                    (&verse.words.text, &verse.parts),
                    rows,
                    song::face(rows.size, true, verse.script),
                    &set.lives[at].rest,
                    verse.script == song::Script::Right,
                ));
                set.pronunciation(words, i, at);
            }
        }
    }

    fn gap(&self, i: usize) -> Kind {
        let words = self.body.words();
        match words.and_then(|w| w.outro()) {
            Some(outro) if outro == i => Kind::Outro,
            _ => Kind::Gap(i),
        }
    }

    /// From where to where the pair reaches.
    fn span(set: &Set, pair: &[(Kind, f32)]) -> Option<[f32; 2]> {
        let blocks = pair.iter().filter_map(|(kind, _)| set.layout.find(*kind));
        let reach = blocks
            .map(|i| &set.layout.blocks[i])
            .map(|b| [b.y, b.y + b.h]);
        reach.reduce(|a, b| [a[0].min(b[0]), a[1].max(b[1])])
    }

    /// Whether the last of them has room under the others.
    fn fits(&self, pair: &[(Kind, f32)]) -> bool {
        let Some(set) = self.sets.last() else {
            return true;
        };
        let room = set.place.room().zip(Self::span(set, pair));
        room.is_none_or(|([top, foot], [from, end])| end - from <= foot - top + 0.5)
    }

    /// Send the light to the line that is sung, over the time the page takes.
    pub fn follow(&mut self, stage: &Stage, clock: f64, at_once: bool) {
        // In a break, before the first line and after the last one.
        let rests = self.lit.gap.is_some() || self.lit.lines.is_empty();
        let verses = self.body.words().map_or(&[][..], |w| &w.verses[..]);
        let to = match self.lit.lead {
            // In a break the next lines are the ones to read.
            Some(i) if rests && (self.lit.gap.is_some() || i + 1 < verses.len()) => i as f64 + 1.,
            Some(i) => i as f64,
            None => 0.,
        };
        let time = if stage.reduced {
            180.
        } else {
            self.time(stage)
        };
        let (now, trip) = &mut self.ride;
        if at_once {
            trip.clear();
            *now = to;
        } else if trip.target().unwrap_or(*now) != to {
            trip.go(clock, time, *now, to);
        }
        let lead = self.lit.lead;
        let mut pair: Vec<_> = match (self.lit.gap, lead) {
            (Some(gap), _) => vec![(self.gap(gap), 1.)],
            (None, Some(i)) if !rests || i + 1 == verses.len() => {
                let beside = self.lit.lines.iter().filter(|&&l| l != i);
                beside.chain([&i]).map(|&l| (Kind::Line(l), 1.)).collect()
            }
            _ => Vec::new(),
        };
        let after = lead.map_or(0, |i| i + 1);
        let mut rest = (after..verses.len()).filter(|&i| !verses[i].words.text.is_empty());
        if let Some(next) = rest.next() {
            pair.push((Kind::Line(next), 1.));
            if pair.len() > 1 && !self.fits(&pair) {
                pair.pop();
            }
        }
        // Of voices that have no room together the last one stays.
        while pair.len() > 1 && !self.fits(&pair) {
            pair.remove(0);
        }
        let outro = self.body.words().is_some_and(|w| w.outro().is_some());
        self.pair.last = verses.len().checked_sub(1).filter(|_| outro);
        self.pair.go(pair, clock, (!at_once).then_some(time));
        // A new lead can arrive before the last two have exchanged the light.
        // Leave an unchanged voice on its way, including a harmony held over.
        let fade = |from, to| Fade {
            from,
            to,
            start: clock,
            time: if at_once { 0. } else { time },
            curve: Easing::Linear,
        };
        for (i, light) in &mut self.voices {
            let to = f32::from(self.lit.lines.contains(i));
            if at_once || light.to != to {
                *light = fade(light.at(clock), to);
            }
        }
        for &i in &self.lit.lines {
            if !self.voices.iter().any(|v| v.0 == i) {
                self.voices.push((i, fade(0., 1.)));
            }
        }
    }

    /// Whether the light is moving and whether any voices have faded out.
    pub fn ride(&mut self, clock: f64) -> (bool, bool) {
        let (now, trip) = &mut self.ride;
        if let Some(at) = trip.place(clock) {
            *now = at;
            if !trip.moving(clock) {
                trip.clear();
            }
        }
        let before = self.voices.len();
        self.voices
            .retain(|(_, light)| light.to > 0. || !light.over(clock));
        let moving = trip.moving(clock) || self.voices.iter().any(|(_, light)| !light.over(clock));
        (moving, before != self.voices.len())
    }

    /// Every line in the ink, the size and the focus of its distance from the
    /// light. `reading` brings all of them into focus, `glow` is how much of
    /// the halo is left.
    /// `paired` is how much two lines have the page to themselves.
    pub fn tone(&self, inks: &Inks, stage: &Stage, clock: f64, [reading, paired, glow]: [f32; 3]) {
        let Some(words) = self.body.words() else {
            return;
        };
        let r = self.ride.0 as f32;
        let now = stage.position_ms;
        let reading = if stage.reduced || !stage.effects {
            1.
        } else {
            reading
        };
        for set in &self.sets {
            for n in set.built.clone() {
                let (block, lives) = (&set.layout.blocks[n], &set.lives[n]);
                let Kind::Line(i) = block.kind else { continue };
                if !words.timed {
                    for live in &lives.ink {
                        live.set(inks.voice);
                    }
                    lives.second[0].set(inks.quiet);
                    lives.second[1].set(inks.read.mix(inks.voice, 0.65));
                    continue;
                }
                let sung = self.emphasis(i, clock);
                let k = (i as f32 - r) * (1. - sung);
                let [voice, ahead, meaning] = inks.line(k, sung, reading, paired);
                let runs = || set.runs.iter().filter(|run| run.line == i);
                let held = runs().map(|run| run.held(now)).fold(0., f32::max);
                for (row, (live, rest)) in lives.ink.iter().zip(&lives.rest).enumerate() {
                    let run = runs().find(|run| run.row == row);
                    let done = run.is_none_or(word::Run::done);
                    live.set(if done { voice } else { ahead });
                    if run.is_none() {
                        rest.set(1.);
                    }
                    if let Some(run) = run {
                        let visible = if block.rolling {
                            let shift = lives.roll[0].get()[1] / block.words.height;
                            1. - (row as f32 + shift).abs()
                        } else {
                            1.
                        };
                        run.shine(now, held, sung * glow * visible);
                    }
                }
                for (row, ink) in lives.reading.iter().enumerate() {
                    let run = set.readings.iter().find(|r| r.line == i && r.row == row);
                    ink.set(if run.is_none_or(word::Run::done) {
                        voice
                    } else {
                        ahead
                    });
                }
                lives.second[0].set(ahead);
                lives.second[1].set(if set.place.row {
                    meaning
                } else {
                    meaning.mix(inks.voice, sung * 0.78)
                });
                let blurs = stage.effects && set.place.blur != [0.; 2];
                let [soft, softer] = if blurs && !stage.reduced {
                    blur(k).map(|share| share * (1. - reading))
                } else {
                    [0.; 2]
                };
                lives.focus[0].set((1. - soft - softer).max(0.));
                lives.focus[1].set(soft);
                lives.focus[2].set(softer);
                // Only ink moves with reduced motion.
                lives.scale.set(Self::scale(sung, stage.reduced));
            }
        }
    }

    pub fn emphasis(&self, i: usize, clock: f64) -> f32 {
        self.voices
            .iter()
            .find(|v| v.0 == i)
            .map_or(0., |(_, light)| light.at(clock))
    }

    pub fn scale(sung: f32, reduced: bool) -> f32 {
        if reduced {
            1.
        } else {
            SMALL + (1. - SMALL) * sung
        }
    }

    /// The stop the page stands at: a line that is read where it stands
    /// doesn't move it.
    pub fn spot(&self, now: f64) -> Option<&Stop> {
        let on = self.plan.iter().rev().find(|s| s.enter <= now && !s.stay);
        on.or(self.plan.first())
    }

    /// Whether all lines have been sung.
    pub fn over(&self, now: f64) -> bool {
        self.plan.last().is_some_and(|stop| match stop.what {
            What::Line(_) => stop.leave <= now,
            What::Gap(_) => stop.enter <= now,
        })
    }

    pub fn block(&self, set: &Set, stop: &Stop) -> Option<usize> {
        set.layout.find(match stop.what {
            What::Line(i) => Kind::Line(i),
            What::Gap(i) => self.gap(i),
        })
    }

    pub fn hold(&self, set: &Set, stage: &Stage) -> f64 {
        let now = stage.position_ms / stage.speed;
        let block = self.spot(now).and_then(|stop| self.block(set, stop));
        // While marking times the next line is the target. Keep its position
        // beside the timing strip instead of following the previous voice.
        if stage.act == super::Act::Tap && set.place.pair.is_none() {
            return block.map_or(0., |i| f64::from(set.layout.centered(i, &set.place)));
        }
        let to = block.map_or(0., |i| set.layout.offset(i, &set.place));
        let Some(([top, foot], [from, end])) =
            set.place.room().zip(Self::span(set, &self.pair.now))
        else {
            // A quick second line normally stays where it is. Long additions
            // to the first must not leave the second outside the page.
            if let Some(stop) = self.lit.stop.and_then(|i| self.plan.get(i))
                && (stop.stay || self.row > 0)
                && let Some(n) = self.block(set, stop)
            {
                return set.layout.readable(n, &set.place, to as f32, self.row);
            }
            return to;
        };
        // A voice taller than the pair's room has that room to itself.
        if end - from > foot - top
            && let [(kind @ Kind::Line(_), _)] = self.pair.now.as_slice()
            && let Some(n) = set.layout.find(*kind)
        {
            return set.layout.readable(n, &set.place, to as f32, self.row);
        }
        let most = f64::from(set.layout.end(set.place.h));
        to.max(f64::from(end - foot).ceil())
            .min(f64::from(from - top).floor())
            .clamp(0., most)
    }

    /// Where the page turns to with reduced motion: nowhere while the line that
    /// is sung can still be read, else to a place with room for more.
    pub fn turn_to(&self, set: &Set, stage: &Stage) -> Option<f64> {
        if let Some([top, foot]) = set.place.room() {
            let [from, end] = Self::span(set, &self.pair.now)?;
            let y = set.y as f32;
            return (from - y < top - 1. || end - y > foot + 1.).then(|| self.hold(set, stage));
        }
        let block = self.block(set, self.plan.get(self.lit.stop?)?)?;
        let h = set.place.h;
        let b = &set.layout.blocks[block];
        let y = b.y - set.y as f32;
        let turn = y < 40. || y + b.h > h * 0.74;
        if stage.act == super::Act::Tap {
            return turn.then(|| f64::from((b.y - h * 0.16).round().clamp(0., set.layout.end(h))));
        }
        let to = if turn {
            (b.y - h * 0.16).round()
        } else {
            set.y as f32
        };
        let to = set.layout.readable(block, &set.place, to, self.row);
        (turn || (to - set.y).abs() >= 1.).then_some(to)
    }

    /// How long the page has, to arrive with the voice.
    fn time(&self, stage: &Stage) -> f64 {
        let now = stage.position_ms / stage.speed;
        self.spot(now).map_or(TRAVEL, |stop| {
            let left = stop.by - now;
            if left > 0. && stop.go <= now + 60. && left <= 600. {
                left.max(200.)
            } else {
                TRAVEL
            }
        })
    }

    /// Send the page to where the song is.
    pub fn go(&mut self, stage: &Stage, clock: f64, at_once: bool) {
        if self.plan.is_empty() {
            return;
        }
        let time = self.time(stage);
        let ends: Vec<_> = self
            .sets
            .iter()
            .map(|set| {
                if stage.reduced && !at_once {
                    self.turn_to(set, stage)
                } else {
                    Some(self.hold(set, stage))
                }
            })
            .collect();
        let last = self.sets.len() - 1;
        for (i, (set, to)) in self.sets.iter_mut().zip(ends).enumerate() {
            let Some(to) = to else { continue };
            // A set that comes in stands where it belongs from its first frame.
            if at_once || i == last && set.share.now == 0. {
                set.jump(to);
            } else {
                set.travel(clock, time, to, stage.reduced);
            }
        }
    }

    /// Move the page along. Whether there is more to come.
    pub fn step(&mut self, stage: &Stage, clock: f64, tx: &mut Tx) -> bool {
        let mut frames = false;
        for i in 0..self.sets.len() {
            if let Some(Dissolve::Out(fade)) = self.sets[i].dissolve
                && fade.over(clock)
            {
                let set = &self.sets[i];
                let turned = stage.reduced.then(|| self.turn_to(set, stage));
                let to = turned.map_or_else(|| self.hold(set, stage), |to| to.unwrap_or(set.y));
                let set = &mut self.sets[i];
                let from = to - (to - set.y).signum() * NEAR;
                set.jump(if stage.reduced { to } else { from });
                if !stage.reduced {
                    set.trips.go(clock, ARRIVES, from, to);
                }
                set.dissolve = Some(Dissolve::In(Fade {
                    from: 0.,
                    to: 1.,
                    start: clock,
                    time: 220.,
                    curve: Easing::EASE_OUT,
                }));
            }
            let set = &mut self.sets[i];
            if let Some(Dissolve::In(fade)) = set.dissolve
                && fade.over(clock)
            {
                set.dissolve = None;
            }
            frames |= set.dissolve.is_some();
            let previous = set.y;
            if let Some(y) = set.trips.place(clock) {
                set.y = y.clamp(0., f64::from(set.layout.end(set.place.h)));
                if set.trips.moving(clock) {
                    frames = true;
                } else {
                    set.trips.clear();
                }
            }
            if set.sent != Some(set.y) && self.body.words().is_some() {
                // A wheel turn can reach the viewport before its callback runs.
                // Add this frame's travel to it instead of replacing that input.
                if set.sent == Some(previous) {
                    tx.scroll_by_f64(set.key.as_str(), None, Some(set.y - previous));
                } else {
                    tx.scroll_to_instant(set.key.as_str(), 0., set.y as f32);
                }
                set.sent = Some(set.y);
            }
        }
        frames
    }

    pub fn reach(&mut self) -> bool {
        // Every set, or a second one would wait for the next frame.
        self.sets
            .iter_mut()
            .fold(false, |any, set| set.reach() | any)
    }

    /// Draw the voice. How long until it is drawn differently, if it moves, and
    /// whether a row has been sung to its end or not any more.
    pub fn sing(&self, stage: &Stage) -> (Option<f64>, bool) {
        let Some(words) = self.body.words() else {
            return (None, false);
        };
        let now = stage.position_ms;
        if let Some(gap) = self.lit.gap.map(|i| &words.gaps[i]) {
            let long = (gap.full() - gap.start).max(1.);
            let k = ((now - gap.start) / long).clamp(0., 1.) * 3.;
            for (i, dot) in self.dots.iter().enumerate() {
                dot.set((0.26 + 0.74 * (k - i as f64).clamp(0., 1.)) as f32);
            }
        }
        let (mut wait, mut turned) = (f64::INFINITY, false);
        let halo = stage.effects && !stage.reduced && stage.inks.halo.is_some();
        for set in &self.sets {
            wait = wait.min(set.roll(stage));
        }
        for run in self
            .sets
            .iter()
            .flat_map(|set| set.runs.iter().chain(&set.readings))
        {
            let (more, other) = run.step(now, stage.reduced);
            // The halo of a held note goes on for a moment after it.
            let glows = halo && run.held(now) > 0.;
            let more = more.or(glows.then_some(f64::INFINITY));
            wait = wait.min(more.map_or(f64::INFINITY, |ms| light(ms / stage.speed)));
            turned |= other;
        }
        (wait.is_finite().then_some(wait), turned)
    }

    /// Take the place of another song's words from this moment on.
    pub fn come(&mut self, side: f32, due: f64) {
        self.comes = Trail::at(0.);
        (self.side, self.due) = (side, Some(due));
    }

    pub fn unseen(&self) -> bool {
        self.comes.value() < COMES
            || matches!(self.body, Body::Looking(_)) && self.bars.1.get() == 0.
    }

    /// Make room for another song's.
    pub fn quit(&mut self, reduced: bool, clock: f64) {
        self.comes = Trail::at(self.comes.value());
        self.due = None;
        let pace = if self.body.words().is_none() {
            speed::TOUCH
        } else if reduced {
            speed::MARK
        } else {
            speed::MOVE
        };
        self.goes.go(1., pace, clock / 1000.);
    }

    pub fn gone(&self) -> bool {
        self.goes.value() >= 0.99
    }

    /// Every line's part in a song that comes or goes and in the page opening.
    /// The lines around the one that is sung are the first. Whether there is
    /// more to come. `paired` is how much the pair has the page to itself.
    pub fn pass(&mut self, stage: &Stage, clock: f64, paired: f32) -> bool {
        let now = clock / 1000.;
        if self.due.is_some_and(|due| clock >= due) {
            self.due = None;
            let pace = if stage.reduced || self.body.words().is_none() {
                speed::MARK
            } else {
                speed::MOVE
            };
            self.comes.go(1., pace, now);
        }
        self.comes.step(now);
        self.goes.step(now);
        let settled = !self.settles.moving();
        self.settles.step(now);
        let left = self.settles.value();
        let (comes, goes) = (self.comes.value(), self.goes.value());
        let fades = self.pair.way.is_some_and(|way| !way.over(clock));
        let still = stage.open.is_none() && stage.over.is_none();
        let whole = comes == 1. && goes == 0. && still && paired == 0.;
        if whole && self.whole && settled {
            return false;
        }
        self.whole = whole;
        for set in &self.sets {
            for (n, (block, lives)) in set.layout.blocks.iter().zip(&set.lives).enumerate() {
                let y = block.y + block.h * 0.5 - set.y as f32;
                let (mut seen, aside) = self.part(stage, &set.place, y);
                if let Some([top, foot]) = set.place.room()
                    && block.h <= foot - top
                {
                    // On its way in it is not seen under the bar.
                    let below = y + block.h * 0.5 - foot - 1.;
                    seen *= 1. - smooth(below / 15.) * paired;
                }
                if let Some(over) = stage.over.filter(|_| set.built.contains(&n)) {
                    let letters = set.letters(n, self.body.words().map(|w| &**w));
                    seen *= over.leaves(letters, set.place.middle);
                }
                lives
                    .seen
                    .set(seen * self.pair.share(block.kind, clock, paired));
                lives.aside.set([aside, lives.shift * left]);
                if !settled {
                    if let Some((by, at)) = &lives.meaning {
                        at.set([0., by * left]);
                    }
                    for (live, from) in lives.added.iter().zip(lives.from) {
                        live.set(from + (1. - from) * (1. - left));
                    }
                }
            }
        }
        let moves = [self.comes, self.goes, self.settles].map(Trail::moving);
        moves.contains(&true) || paired > 0. && fades
    }

    /// Whether the pair has this one, and whether it is on its way out.
    pub fn paired(&self, kind: Kind) -> Option<bool> {
        let there = Pair::of(&self.pair.now, kind) > 0.;
        (there || Pair::of(&self.pair.was, kind) > 0.).then_some(!there)
    }

    /// How much is there of what stands `y` below the top of its place, and how
    /// far aside it is.
    fn part(&self, stage: &Stage, p: &Place, y: f32) -> (f32, f32) {
        let (comes, goes) = (self.comes.value(), self.goes.value());
        let away = ((y - p.h * p.hold).abs() / (p.h * 0.55)).min(1.);
        let (mut seen, mut aside) = if stage.reduced || self.body.words().is_none() {
            (comes * (1. - goes), 0.)
        } else {
            let late = comes - 0.3 * away;
            let gone = smooth((goes - 0.2 * away) / 0.22);
            let left = 1. - smooth((late - COMES + 0.12) / 0.4);
            let seen = smooth((late - COMES) / 0.28) * (1. - gone);
            (seen, left * self.side * 12.)
        };
        let on = Self::opened(stage, p, y);
        if !stage.reduced {
            aside -= (1. - on) * 26.;
        }
        seen *= on;
        (seen, aside)
    }

    /// The part of that which the page's own opening and closing has.
    pub(super) fn opened(stage: &Stage, p: &Place, y: f32) -> f32 {
        let Some(open) = stage.open else {
            return 1.;
        };
        let away = ((y - p.h * p.hold).abs() / (p.h * 0.55)).min(1.);
        let lit = open.at(p.x + p.w * 0.55, p.y + y);
        let on = smooth((open.way - 0.4 - 0.16 * away) / 0.37);
        on.min(smooth((lit - 0.65) / 0.25))
    }

    pub fn fade(&mut self, stage: &Stage, clock: f64) {
        // What has no lines comes and goes as one.
        let whole = self.whole || self.body.words().is_some();
        let layer = self.sets.last().filter(|_| !whole).map_or(1., |set| {
            let p = set.place;
            self.part(stage, &p, p.h * p.hold).0
        });
        for set in &mut self.sets {
            let dissolve = match set.dissolve {
                Some(Dissolve::Out(f) | Dissolve::In(f)) => f.at(clock),
                None => 1.,
            };
            set.alpha.set(set.share.now * layer * dissolve);
        }
        if matches!(self.body, Body::Looking(_)) && self.goes.value() == 0. {
            let k = ((clock - self.bars.0 - 400.) / 300.).clamp(0., 1.);
            self.bars.1.set(k as f32);
        }
    }

    /// The built block of a line, by the lyrics' own count.
    fn built(&self, set: &Set, line: usize) -> Option<usize> {
        let verses = &self.body.words()?.verses;
        let i = verses.iter().position(|v| v.line == line)?;
        let n = set.layout.find(Kind::Line(i))?;
        set.built.contains(&n).then_some(n)
    }

    /// How opaque a line was drawn.
    pub fn opacity(&self, line: usize) -> f32 {
        let of = |set: &Set| {
            let n = self.built(set, line)?;
            Some(set.lives[n].seen.get() * set.alpha.get())
        };
        self.sets.iter().filter_map(of).fold(0., f32::max)
    }

    /// Whether the first row of a line was drawn whole inside the words' clip,
    /// and clear of `strip`, with the words in one place.
    pub fn clear(&self, line: usize, strip: [f32; 4]) -> bool {
        let ([set], None) = (&self.sets[..], &self.turn) else {
            return false;
        };
        let Some(n) = self.built(set, line) else {
            return false;
        };
        let [x, y, w, h] = set.lives[n].first.get();
        let [under, above] = [0, 1].map(|i| set.clips[i].get());
        // Halfway through a fade it is no longer read.
        let [top, foot] = set.place.fades().map(|fade| fade * 0.5);
        let inside = y >= under[1] + top && y + h <= above[1] + above[3] - foot;
        let [left, up, wide, high] = strip;
        let over = x < left + wide && left < x + w && y < up + high && up < y + h;
        w > 0. && inside && !over
    }

    /// While reading elsewhere, keep the line changes but let an unseen sweep
    /// or instrumental break wait until the page moves back.
    pub fn in_sight(&self) -> bool {
        self.sets.iter().any(|set| {
            let top = set.y as f32;
            let visible = set.layout.between(top, top + set.place.h);
            set.layout.blocks[visible].iter().any(|b| match b.kind {
                Kind::Line(i) => self.lit.lines.contains(&i),
                Kind::Gap(i) => self.lit.gap == Some(i),
                _ => false,
            })
        })
    }

    /// How many milliseconds from now something begins or ends.
    pub fn next(&self, stage: &Stage, visible: bool) -> Option<f64> {
        let speed = stage.speed;
        let now = stage.position_ms / speed;
        let stops = self.plan.iter().flat_map(|s| [s.enter, s.leave]);
        let set = self.sets.last()?;
        let runs = set
            .runs
            .iter()
            .chain(&set.readings)
            .filter(|_| visible)
            .filter_map(|r| r.next(stage.position_ms));
        let dots = self.lit.gap.filter(|&i| {
            let gap = self.body.words().map(|words| &words.gaps[i]);
            let fills = gap.is_some_and(|gap| stage.position_ms < gap.full());
            visible && fills && (stage.pair || self.gap(i) != Kind::Outro)
        });
        let dots = dots.map(|_| now + DOT);
        let words = runs.map(|at| at / speed);
        let next = stops.chain(words).chain(dots).filter(|&at| at > now);
        next.reduce(f64::min)
            .filter(|at| at.is_finite())
            // A hair late, or a rounded wake would find the moment not yet there.
            .map(|at| at - now + 0.5)
    }
}
