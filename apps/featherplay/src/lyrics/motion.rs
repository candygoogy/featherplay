//! Follow the measured centre of the sung words. The viewport carries the
//! whole list. Only a change of readings or translations moves individual rows.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use rune::{Curve, Cx, Easing, El, Live, ScrollSource, Tx, WakeKey, el};

use super::{
    Of,
    lookup::Rows,
    page::{self, Stop, Trips, What},
};
use crate::State;
use crate::ui::motion::{Followers, Trail, speed};

pub(super) const LIST: &str = "lyrics-lines";
pub(super) const BODY: &str = "lyrics-rows";
const FOLLOW: WakeKey = WakeKey::new(u64::from_be_bytes(*b"lyr-move"));
const ADDED: WakeKey = WakeKey::new(u64::from_be_bytes(*b"lyr-plus"));
pub(super) const ROW_PAD: f32 = 7.;
const HOLD: f64 = 5.;
const TIME: f64 = 0.4;
const NEAR: usize = 4;
const LYRIC: Easing = Easing::cubic(0.42, 0., 0.18, 1.);

// Playback commits are instant. Keep the same live sources on neighbouring
// lines so only their text scale eases between changes.
struct Emphasis {
    scale: Live<f32>,
}

/// One of the two additions. On a turn the start is its last drawn value.
#[derive(Clone, Copy)]
struct Ink {
    from: f32,
    to: f32,
}

impl Ink {
    fn at(self, left: f32) -> f32 {
        self.to + (self.from - self.to) * left
    }
}

/// The same lines have gained or lost rows. Like the page, lay them out once at
/// their full height, then draw them from their last places relative to the voice.
#[derive(Default)]
struct Reveal {
    seen: Option<(Of, u64, [Rows; 2])>,
    settled: u64,
    left: Trail,
    followers: Followers<f32>,
    tops: Vec<f32>,
    /// The meaning can move within its line, independently of the line.
    meanings: HashMap<usize, f32>,
    ink: HashMap<(usize, usize), Ink>,
    leaving: bool,
    reading: Option<(usize, f32)>,
}

fn top(i: usize, scroll: f32) -> f32 {
    rune::memo::layout(&format!("lyric-{i}")).map_or(0., |r| r[1] - scroll)
}

fn meaning(i: usize) -> Option<f32> {
    let y = rune::memo::layout(&format!("lyric-{i}-meaning"))?[1];
    Some(y - top(i, 0.))
}

impl Reveal {
    fn prepare(&mut self, s: &State, reduced: bool, count: usize) {
        self.followers.clear();
        let l = &s.lyrics;
        if l.follow.wait_until.get().is_some() {
            return;
        }
        let ready = self.leaving && !self.left.moving();
        if !ready
            && self
                .seen
                .as_ref()
                .is_some_and(|(of, rev, _)| (*of, *rev) == (l.of, l.extra.revision))
        {
            return;
        }
        let now = [l.extra.romanized.clone(), l.extra.translated.clone()];
        let last = self.seen.replace((l.of, l.extra.revision, now.clone()));
        let Some((_, _, old)) = last.filter(|(of, ..)| *of == l.of) else {
            self.finish();
            return;
        };
        if !self.leaving && old == now {
            return;
        }
        // Keep the old lines until their departing ink is gone. Answer changes
        // in between only redirect the fade. No intermediate answer is queued.
        let removed = |i: usize, k: usize| now[k].get(i).is_none_or(Option::is_none);
        self.leaving = !ready
            && old.iter().enumerate().any(|(k, rows)| {
                rows.iter()
                    .enumerate()
                    .any(|(i, row)| row.is_some() && removed(i, k))
            });
        let shown = if self.leaving { &old } else { &now };
        let left = self.left.value();
        let mut ink = HashMap::new();
        let mut meanings = HashMap::new();
        for (k, rows) in shown.iter().enumerate() {
            for (i, row) in rows.iter().enumerate().filter(|(_, row)| row.is_some()) {
                let same = old[k].get(i) == Some(row);
                if k == 1
                    && same
                    && !reduced
                    && (old[0].get(i) != shown[0].get(i) || self.meanings.contains_key(&i))
                    && let Some(y) = meaning(i)
                {
                    let was = self.meanings.get(&i).copied().unwrap_or(y);
                    meanings.insert(i, y + (was - y) * left);
                }
                let from = if !same {
                    0.
                } else {
                    self.ink.get(&(i, k)).map_or(1., |was| was.at(left))
                };
                let to = f32::from(!removed(i, k));
                if from != to || to == 0. {
                    ink.insert((i, k), Ink { from, to });
                }
            }
        }
        self.meanings = meanings;
        self.ink = ink;
        if self.leaving {
            self.seen = Some((l.of, l.extra.revision, old));
        }
        let manual = l.lines().is_empty() || l.follow.paused();
        let scroll = if manual {
            rune::memo::window_layout("lyric-0").map_or(0., |r| top(0, 0.) - r[1])
        } else {
            l.follow.destination.get()
        };
        l.follow.destination.set(scroll);
        // While reading ahead, keep the line at the voice's usual place.
        self.reading = if manual && scroll > 0. {
            rune::memo::layout(LIST).map(|[_, y, _, h]| {
                let i = (0..count)
                    .rev()
                    .find(|&i| top(i, scroll) <= y + h / 3.)
                    .unwrap_or(0);
                (i, top(i, scroll))
            })
        } else {
            None
        };
        self.tops = if reduced {
            Vec::new()
        } else {
            (0..count)
                .map(|i| {
                    let y = top(i, scroll);
                    y + (self.tops.get(i).copied().unwrap_or(y) - y) * left
                })
                .collect()
        };
        self.left.jump(1.);
        let pace = if self.leaving {
            speed::TOUCH
        } else {
            page::addition_pace(reduced)
        };
        self.left.go(0., pace, s.clock);
    }

    fn anchor(&mut self, now: f64) {
        if self.left.moving() {
            self.left.anchor(now);
        }
    }

    fn step(&mut self, tx: &mut Tx) -> bool {
        if !self.left.moving() {
            return false;
        }
        self.left.step(tx.clock());
        self.followers.at(&self.left.value());
        if self.left.moving() {
            tx.wake_at_key(ADDED, tx.clock());
            return false;
        }
        if !self.leaving {
            self.finish();
        }
        self.settled = self.settled.wrapping_add(1);
        true
    }

    fn finish(&mut self) {
        self.left.jump(0.);
        self.leaving = false;
        self.tops.clear();
        self.meanings.clear();
        self.ink.clear();
        self.reading = None;
        self.followers.clear();
    }
}

/// The song clock and the frame clock can both stop and start. Only an
/// audible player can set off for a line before its stamp.
fn playback(s: &State) -> f64 {
    s.player
        .as_ref()
        .filter(|p| p.audible && p.playing && !p.loading)
        .map_or(0., |p| f64::from(p.speed.clamp(0.1, 4.)))
}

#[derive(PartialEq)]
struct Score {
    generation: u64,
    revision: u64,
    timing: featherplay_lyrics::tap::Timing,
    length: Option<std::time::Duration>,
    speed: f64,
}

impl Score {
    fn new(s: &State, speed: f64) -> Self {
        Self {
            generation: s.lyrics.generation,
            revision: s.lyrics.extra.revision,
            timing: s.lyrics.timing,
            speed,
            length: super::mount::length(s),
        }
    }
}

struct Plan {
    score: Score,
    lines: Vec<(usize, Stop)>,
}

impl Plan {
    fn new(s: &State, score: Score) -> Self {
        let l = &s.lyrics;
        let sheet = l.sheet.as_ref().expect("timed lyrics");
        let lines = l.lines();
        // A lyric and its reading may share a stamp. Choose the voice
        // before planning, or its duplicate consumes an entire trip.
        let mut group = None;
        let voice = |i: usize| {
            let stamp = lines[i].start;
            if group.is_some_and(|(start, _)| start == stamp) {
                return group == Some((stamp, Some(i)));
            }
            if lines.get(i + 1).is_none_or(|next| next.start != stamp) {
                return true;
            }
            let chosen = l.active(score.timing.to_song(stamp).as_millis() as u64);
            group = Some((stamp, chosen));
            chosen == Some(i)
        };
        let stops = page::side_plan(
            lines,
            &sheet.words,
            score.timing,
            score.length,
            score.speed,
            voice,
        );
        let lines = stops
            .into_iter()
            .filter_map(|stop| match stop.what {
                What::Line(i) => Some((i, stop)),
                What::Gap(_) => None,
            })
            .collect();
        Self { score, lines }
    }
}

#[derive(Clone, Copy, Debug)]
struct Departure {
    go: f64,
    by: f64,
    y: f32,
}

#[derive(Clone, Copy)]
struct Target {
    active: Option<usize>,
    y: f32,
    height: f32,
    reduced: bool,
    speed: f64,
    next: Option<Departure>,
}

impl Target {
    fn destination(self, ms: u64) -> (f32, f64) {
        if let Some(next) = self.next {
            let now = ms as f64 / self.speed;
            if next.go <= now {
                return (next.y, (next.by - now).max(200.));
            }
        }
        // Keep the familiar short move for a manual seek while paused.
        (
            self.y,
            if self.speed == 0. {
                TIME * 1000.
            } else {
                page::TRAVEL
            },
        )
    }

    fn plan(&mut self, s: &State, cx: &Cx<State>, top: f32, limit: f32) {
        let Some(active) = self.active else { return };
        let l = &s.lyrics;
        if self.reduced || self.speed == 0. || l.follow.placing() {
            return;
        }
        let score = Score::new(s, self.speed);
        let mut plan = l.follow.plan.borrow_mut();
        if plan.as_ref().is_none_or(|p| p.score != score) {
            *plan = Some(Plan::new(s, score));
        }
        let lines = &plan.as_ref().unwrap().lines;
        let Ok(at) = lines.binary_search_by_key(&active, |(i, _)| *i) else {
            return;
        };
        let centre = |i: usize| {
            let [_, y, _, h] = cx.layout(&format!("lyric-{i}-words"))?;
            Some((y - top + h * 0.5 - self.height / 3.).clamp(0., limit))
        };
        // A quick reply stays below its partner only if the two whole
        // rows, including any reading and translation, clear the edge fade.
        let fits = |i: usize, y: f32| {
            cx.layout(&format!("lyric-{i}"))
                .is_some_and(|[_, start, _, h]| {
                    let lo = start - top - y;
                    lo >= 24. && lo + h <= self.height - 24.
                })
        };
        // A start or speed change may find the reply already centred.
        // Never reach back for the first voice in that case.
        let centred = l
            .follow
            .target
            .is_some_and(|t| t.active == self.active && t.y == self.y);
        if lines[at].1.stay
            && !centred
            && let Some(&(first, _)) = at.checked_sub(1).and_then(|i| lines.get(i))
            && let Some(y) = centre(first)
            && fits(first, y)
            && fits(active, y)
        {
            self.y = y;
        }
        let mut upcoming = lines[at + 1..].iter();
        if let Some(&(second, stop)) = upcoming.next() {
            let next = if stop.stay {
                if !fits(active, self.y) || !fits(second, self.y) {
                    return;
                }
                upcoming.next().copied()
            } else {
                Some((second, stop))
            };
            if let Some((i, stop)) = next
                && let Some(y) = centre(i)
                && y != self.y
            {
                self.next = Some(Departure {
                    go: stop.go,
                    by: stop.by,
                    y,
                });
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Follow {
    pub(super) wording: page::Wording,
    reveal: RefCell<Reveal>,
    wait_until: Cell<Option<f64>>,
    destination: Cell<f32>,
    plan: RefCell<Option<Plan>>,
    emphasis: RefCell<HashMap<usize, Emphasis>>,
    target: Option<Target>,
    offset: f32,
    trips: Trips,
    unseen: bool,
    until: Option<f64>,
    /// Original line tops relative to the reading line before scrolling.
    reading: RefCell<Vec<page::Bookmark>>,
    show_resume: bool,
    armed: bool,
}

impl Follow {
    pub(super) fn paused(&self) -> bool {
        self.until.is_some()
    }

    pub(super) fn bookmark(&self) -> Option<page::Bookmark> {
        if !self.paused() && self.offset == 0. {
            return None;
        }
        self.reading
            .borrow()
            .iter()
            .map(|mark| page::Bookmark {
                line: mark.line,
                offset: mark.offset - self.offset,
            })
            .min_by(|a, b| a.offset.abs().total_cmp(&b.offset.abs()))
    }

    pub(super) fn resume(&mut self) {
        self.reading.get_mut().clear();
        self.until = None;
        self.show_resume = false;
    }

    pub(super) fn reset(&mut self) {
        *self.reveal.get_mut() = Reveal::default();
        self.wording = page::Wording::default();
        self.wait_until.set(None);
        self.destination.set(0.);
        self.stop();
        self.resume();
        self.target = None;
        self.unseen = false;
        *self.plan.get_mut() = None;
        self.emphasis.get_mut().clear();
    }

    fn stop(&mut self) {
        self.trips.clear();
    }

    /// The extra lines are still moving to their new places.
    pub(super) fn placing(&self) -> bool {
        self.reveal.borrow().left.moving()
    }

    pub(super) fn prepare(&self, active: Option<usize>, reduced: bool) {
        let centre = active.unwrap_or(0);
        self.emphasis
            .borrow_mut()
            .retain(|&i, _| !reduced && i.abs_diff(centre) <= NEAR);
    }

    // Keep drawing the last layout while the lines travel. A new cue may be
    // part of this same view, before its glide has mounted. The newest answer
    // stays in extra, so neither replacing it nor dropping it needs a queue.
    pub(super) fn version(&self, s: &State, active: Option<usize>, reduced: bool) -> (u64, u64) {
        let reveal = self.reveal.borrow();
        let revision = s.lyrics.extra.revision;
        if !reduced
            && !s.hidden
            && !reveal.leaving
            && !self.paused()
            && let Some((of, old, _)) = &reveal.seen
            && *of == s.lyrics.of
            && *old != revision
            && (self.trips.target().is_some() || self.target.is_some_and(|t| t.active != active))
        {
            let end = self.wait_until.get().unwrap_or(s.clock + 1.);
            if s.clock < end {
                self.wait_until.set(Some(end));
                return (*old, reveal.settled);
            }
        }
        self.wait_until.set(None);
        (revision, reveal.settled)
    }

    pub(super) fn begin(
        &self,
        s: &State,
        reduced: bool,
        count: usize,
        list: El,
    ) -> (El, [Rows; 2]) {
        let mut reveal = self.reveal.borrow_mut();
        reveal.prepare(s, reduced, count);
        let (_, revision, rows) = reveal.seen.as_ref().expect("prepared side lyrics");
        let rows = rows.clone();
        if !reveal.left.moving() {
            return (list, rows);
        }
        let reading = reveal.reading.map(|(i, was)| top(i, was).max(0.));
        if let Some(y) = reading {
            self.destination.set(y);
        }
        let key = format!("lyrics-added-{revision}-{}-{reading:?}", reveal.settled);
        let list = list.child(el().key(key).absolute(0., 0.).size(0., 0.).on_mount(
            move |s: &mut State, tx| {
                if let Some(y) = reading {
                    tx.scroll_to_instant(LIST, 0., y);
                }
                s.lyrics.follow.reveal.get_mut().anchor(tx.clock());
                tx.wake_at_key(ADDED, tx.clock());
                tx.live_only();
            },
        ));
        (list, rows)
    }

    pub(super) fn leaving(&self, i: usize, k: usize) -> bool {
        self.reveal
            .borrow()
            .ink
            .get(&(i, k))
            .is_some_and(|ink| ink.to == 0.)
    }

    pub(super) fn addition(&self, line: El, i: usize, k: usize) -> El {
        let reveal = self.reveal.borrow();
        let mut line = line;
        if k == 1 {
            line = line.key(format!("lyric-{i}-meaning"));
            if let Some(&was) = reveal.meanings.get(&i)
                && let Some(y) = meaning(i)
            {
                let offset = reveal
                    .followers
                    .live(&reveal.left.value(), move |left| [0., (was - y) * left]);
                line = line.live_offset(&offset);
            }
        }
        let Some(&change) = reveal.ink.get(&(i, k)) else {
            return line;
        };
        let ink = reveal
            .followers
            .live(&reveal.left.value(), move |left| change.at(*left));
        line.live_opacity(&ink)
    }

    pub(super) fn placed(&self, item: El, i: usize) -> El {
        let reveal = self.reveal.borrow();
        let Some(&was) = reveal.tops.get(i) else {
            return item;
        };
        let delta = was - top(i, self.destination.get());
        let offset = reveal
            .followers
            .live(&reveal.left.value(), move |left| [0., delta * left]);
        item.live_offset(&offset)
    }

    pub(super) fn lift(&self, group: El, i: usize, active: Option<usize>, effects: bool) -> El {
        // Keep the full-width press target and wrap fixed while the text lifts.
        // Growing below the words must not move them through a change of origin.
        let group = group.origin(0., 0.);
        if i.abs_diff(active.unwrap_or(0)) > NEAR {
            return group.scale(0.9);
        }
        let scale = match (active == Some(i), effects) {
            (false, _) => 0.9,
            (true, false) => 1.,
            (true, true) => 1.015,
        };
        let mut lines = self.emphasis.borrow_mut();
        let line = lines.entry(i).or_insert_with(|| Emphasis {
            scale: Live::new(scale),
        });
        line.scale.set(scale);
        group.live_scale(line.scale.smooth_with(Curve::tween(TIME as f32, LYRIC)))
    }

    fn wake(&mut self, tx: &mut Tx, at: f64) {
        self.armed = true;
        tx.wake_at_key(FOLLOW, at);
    }

    fn cancel(&mut self, tx: &mut Tx) {
        if self.armed {
            self.armed = false;
            tx.cancel_wake(FOLLOW);
        }
    }

    fn interrupt(&mut self, tx: &mut Tx) {
        self.stop();
        if !self.paused() {
            // The outer wheel listener scrolls live-only. Commit once to
            // remove the marker and show the resume button.
            self.show_resume = true;
            tx.request_poll();
        }
        let end = tx.clock() + HOLD;
        self.until = Some(end);
        self.wake(tx, end);
    }

    fn place(&mut self, target: Target, ms: u64, tx: &mut Tx) {
        let (to, time) = target.destination(ms);
        let old = self.target.replace(target);
        if !tx.window_visible() {
            self.unseen = true;
            self.stop();
            self.cancel(tx);
            return;
        }
        // Pausing part way towards the next line leaves the voice in sight.
        if old.is_some_and(|was| {
            was.speed > 0.
                && target.speed == 0.
                && was.active == target.active
                && was.height == target.height
                && !target.reduced
        }) {
            self.stop();
            self.cancel(tx);
            self.destination.set(self.offset);
            return;
        }
        let smooth = old.is_some_and(|was| {
            !target.reduced
                && (was.active != target.active || was.y == target.y || was.speed != target.speed)
        });
        // At the cue the ink changes, but a trip that already started
        // belongs to the same words. Let it finish on its original clock.
        if old.is_none_or(|was| was.speed != target.speed)
            || self.trips.target() != Some(f64::from(to))
        {
            // After a seek just beyond the viewport, bring the new voice
            // into sight in time for even a short reply.
            let centre = target.height / 3. + target.y - self.offset;
            let outside = !(0. ..=target.height).contains(&centre);
            let short =
                target.speed > 0. && outside && old.is_some_and(|was| was.active != target.active);
            let time = if short {
                time.min((page::LEAST / target.speed).clamp(200., page::LEAST))
            } else {
                time
            };
            self.aim(to, time, smooth, tx);
        }
        self.step(ms, tx);
    }

    fn aim(&mut self, to: f32, time: f64, smooth: bool, tx: &mut Tx) {
        self.destination.set(to);
        let distance = (to - self.offset).abs();
        if smooth && distance > 0. && self.target.is_some_and(|t| distance < t.height) {
            self.trips
                .go(tx.clock() * 1000., time, self.offset.into(), to.into());
        } else {
            // Mount, resize and jumps of a viewport or more land at once.
            self.stop();
            self.scroll(to, tx);
        }
    }

    fn scroll(&mut self, y: f32, tx: &mut Tx) {
        // The scroll callback can come after the next cue has mounted.
        // Remember this frame so that its last fraction is not a new trip.
        self.offset = y;
        tx.scroll_to_instant(LIST, 0., y);
    }

    fn step(&mut self, ms: u64, tx: &mut Tx) {
        let clock = tx.clock();
        let now = clock * 1000.;
        // A seek can cross a departure in either direction without
        // crossing a lyric stamp. It does not need another view.
        if let Some(t) = self.target
            && t.next.is_some()
        {
            let (to, time) = t.destination(ms);
            if self.destination.get() != to {
                self.aim(to, time, true, tx);
            }
        }
        if let Some(y) = self.trips.place(now) {
            let offset = y as f32;
            if offset != self.offset {
                self.scroll(offset, tx);
            }
            // The list takes f32 offsets. A fraction left on the f64 clock
            // after the exact destination was drawn needs no extra wake.
            if self.trips.moving(now) && self.trips.target() != Some(f64::from(offset)) {
                self.wake(tx, clock);
                return;
            }
            self.stop();
        }
        if self.wait_until.get().is_some() {
            self.wake(tx, clock);
        } else if let Some(t) = self.target
            && let Some(next) = t.next
            && next.go > ms as f64 / t.speed
        {
            self.wake(tx, clock + (next.go - ms as f64 / t.speed) / 1000.);
        } else {
            self.cancel(tx);
        }
    }
}

pub(crate) fn poll_follow(s: &mut State, tx: &mut Tx) -> bool {
    let side = super::on_side(s);
    s.lyrics.follow.wording.step(side, tx);
    move_lines(s, side, tx)
}

fn move_lines(s: &mut State, side: bool, tx: &mut Tx) -> bool {
    let settled = side && s.lyrics.follow.reveal.get_mut().step(tx);
    follow_lines(s, side, tx) || settled
}

fn follow_lines(s: &mut State, side: bool, tx: &mut Tx) -> bool {
    if s.lyrics.follow.target.is_none() && !s.lyrics.follow.armed {
        return false;
    }
    if !side || s.lyrics.lines().is_empty() {
        s.lyrics.follow.reset();
        s.lyrics.follow.cancel(tx);
        return false;
    }
    let speed = playback(s);
    let follow = &mut s.lyrics.follow;
    if let Some(end) = follow.until {
        if tx.clock() < end {
            return std::mem::take(&mut follow.show_resume);
        }
        follow.resume();
        follow.cancel(tx);
        return true;
    }
    if !tx.window_visible() {
        follow.stop();
        follow.cancel(tx);
        follow.unseen = true;
        return false;
    }
    // Let the last frame reach its destination before relaying out a
    // pending answer. A cue on that same frame can continue the trip.
    let moving = follow.trips.target().is_some();
    if std::mem::take(&mut follow.unseen) {
        if let Some(target) = follow.target {
            follow.place(target, s.position_ms, tx);
        }
    } else if follow.armed || follow.target.is_some_and(|t| t.next.is_some()) {
        if follow.target.is_some_and(|t| t.speed != speed) {
            follow.stop();
            follow.cancel(tx);
        } else {
            follow.step(s.position_ms, tx);
        }
    }
    follow
        .wait_until
        .get()
        .is_some_and(|end| !moving && follow.trips.target().is_none() || tx.clock() >= end)
}

// Rune sends subsequent deltas to the listener that took the gesture.
// Observe them there too, so the five seconds start at the last input.
pub(crate) fn wheel(s: &mut State, key: &str, tx: &mut Tx) {
    if key == LIST && !s.lyrics.lines().is_empty() {
        s.lyrics.follow.interrupt(tx);
    }
    super::mount::wheel(s, key, tx);
}

pub(super) fn track(s: &State, cx: &Cx<State>, list: El, active: Option<usize>) -> El {
    let list = list.on_scroll_offset_state(move |s: &mut State, pos, tx| {
        let timed = !s.lyrics.lines().is_empty();
        let f = &mut s.lyrics.follow;
        f.offset = pos.offset[1];
        if timed && matches!(pos.source, ScrollSource::Direct | ScrollSource::Momentum) {
            f.interrupt(tx);
        }
        tx.live_only();
    });
    if s.hidden {
        return list;
    }
    let plain = s.lyrics.lines().is_empty();
    let at = |i| {
        cx.layout(&format!("lyric-{i}"))
            .map(|r| r[1] + if plain { 0. } else { ROW_PAD })
    };
    // Measure the original line once per layout. Moving just the viewport
    // needs only the new offset, even when a reading is still coming in.
    if plain || s.lyrics.follow.paused() {
        if let Some([_, top, _, height]) = cx.layout(LIST) {
            let count = if plain {
                s.lyrics.sheet.as_ref().map_or(0, |sheet| sheet.plain.len())
            } else {
                s.lyrics.lines().len()
            };
            let mut rows = s.lyrics.follow.reading.borrow_mut();
            rows.clear();
            for line in 0..count {
                if !plain && s.lyrics.lines()[line].text.trim().is_empty() {
                    continue;
                }
                if let Some(y) = at(line) {
                    rows.push(page::Bookmark {
                        line,
                        offset: y - top - height / 3.,
                    });
                }
            }
        }
        if !plain && s.lyrics.panel.side.is_none() {
            return list;
        }
    }
    if let Some((of, mark)) = s.lyrics.panel.side.filter(|(of, _)| *of == s.lyrics.of) {
        // Register the original line even before the list has a first layout.
        let row = at(mark.line);
        if let (Some(y), Some([_, top, _, h]), Some([_, body])) =
            (row, cx.layout(LIST), cx.layout_size(BODY))
        {
            let y = (y - top - h / 3. - mark.offset).clamp(0., (body - h).max(0.));
            return list.child(
                el().absolute(0., 0.)
                    .size(0., 0.)
                    .key(format!("lyrics-read-{}", of.0))
                    .on_mount(move |s: &mut State, tx| {
                        let l = &mut s.lyrics;
                        if l.panel.side.take() == Some((of, mark)) && l.of == of {
                            if !plain && !l.follow.paused() {
                                l.follow.interrupt(tx);
                            }
                            l.follow.scroll(y, tx);
                        }
                    }),
            );
        }
    }
    if plain {
        return list;
    }
    // Register all reads on the first pass, even before any row exists.
    // Rune bounds how many times it resolves layout reads per commit.
    let row = active.and_then(|i| cx.layout(&format!("lyric-{i}-words")));
    let (Some([_, top, _, height]), Some([_, content])) = (cx.layout(LIST), cx.layout_size(BODY))
    else {
        return list;
    };
    let limit = (content - height).max(0.);
    let y = if let Some([_, y, _, h]) = row {
        (y - top + h * 0.5 - height / 3.).clamp(0., limit)
    } else if active.is_some() {
        s.lyrics.follow.offset
    } else {
        0.
    };
    let reduced = cx.is_reduced_motion();
    let speed = playback(s);
    let mut target = Target {
        active,
        y,
        height,
        reduced,
        speed,
        next: None,
    };
    if row.is_some() {
        target.plan(s, cx, top, limit);
    }
    s.lyrics
        .follow
        .destination
        .set(target.destination(s.position_ms).0);
    // Layout reads are unscrolled. Only a new destination mounts a marker,
    // so word highlighting and the glide itself never restart the motion.
    let key = format!(
        "follow-{}-{active:?}-{}-{height}-{reduced}-{speed}-{:?}",
        s.lyrics.generation, target.y, target.next
    );
    list.child(
        el().absolute(0., 0.)
            .size(0., 0.)
            .key(key)
            .on_mount(move |s: &mut State, tx| {
                s.lyrics.follow.place(target, s.position_ms, tx);
                tx.live_only();
            }),
    )
}

#[cfg(all(test, feature = "probe"))]
pub(super) fn long_sheet(s: &mut State) {
    use crate::lyrics::lookup::Sheet;
    use featherplay_lyrics::Line;
    use std::{sync::Arc, time::Duration};

    let mut sheet = Sheet::default();
    sheet.credit = "Source".into();
    sheet.lines = (0..40)
        .map(|i| Line {
            start: Duration::from_secs(i + 1),
            text: format!("Verse {i}"),
        })
        .collect();
    s.lyrics.sheet = Some(Arc::new(sheet));
    s.lyrics.extra.clear();
}

/// The same lines, found for the song that plays.
#[cfg(all(test, feature = "probe"))]
pub(super) fn long_lines(s: &mut State) {
    let had = s.lyrics.sheet.clone();
    long_sheet(s);
    let long = std::mem::replace(&mut s.lyrics.sheet, had).unwrap();
    super::install(s, long, true);
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use super::*;
    use rune::{App, AppSpec, Env, Runtime, WheelEvent, col, tooling::HeadlessScopeGuard};

    fn lyrics() -> Runtime<State> {
        runtime::<false>()
    }

    // Measure the explicit arrival with Rune's default transitions disabled, as in the shell.
    fn runtime<const STILL: bool>() -> Runtime<State> {
        let mut s = crate::probe::start("now-playing", true).unwrap();
        long_sheet(&mut s);
        s.position_ms = 11_000;
        // Drive only the lyrics view and wheel with Rune's logical clock.
        // The player and cover workers must not advance or invalidate it.
        let spec = AppSpec {
            poll: Some(|s: &mut State, _, tx| {
                s.clock = tx.clock();
                s.wheel.poll(tx);
                move_lines(s, true, tx)
            }),
            ..AppSpec::without_init("lyrics", (720., 540.), |s, cx| {
                let view = col()
                    .w_full()
                    .h_full()
                    .child(crate::lyrics::side(s, cx, 720.));
                if STILL {
                    crate::ui::motion::still(view)
                } else {
                    view
                }
            })
        };
        let mut rt = crate::wheel::configure(App::new(spec), s)
            .headless_runtime((720., 540.), Env::new(true, 1.));
        rt.check_live_only(false);
        rt.frame(0.);
        rt.frame(0.6);
        rt
    }

    fn turn(rt: &mut Runtime<State>) {
        let (x, y) = rt.find(LIST).unwrap();
        rt.wheel_event(
            WheelEvent::new(0., -60.)
                .notch(true)
                .ticks(Some(-1.))
                .at(x, y),
        );
        rt.frame(0.);
    }

    fn offset(rt: &Runtime<State>) -> f64 {
        rt.scroll_offset_f64(LIST).unwrap().1
    }

    fn line(rt: &Runtime<State>, i: usize) -> f32 {
        rt.find(&format!("lyric-{i}")).unwrap().1
    }

    fn additions(rt: &mut Runtime<State>, reading: bool, translation: bool) {
        rt.update(move |s, _| {
            let extra = &mut s.lyrics.extra;
            let rows =
                |on: bool, name: &str| (0..40).map(|i| on.then(|| format!("{name} {i}"))).collect();
            extra.romanized = rows(reading, "Reading");
            extra.translated = rows(translation, "Meaning");
            extra.revision += 1;
        });
        rt.frame(0.);
    }

    #[test]
    fn a_silent_ending_keeps_the_last_words_in_sight() {
        use std::time::Duration;

        let _scope = HeadlessScopeGuard::enter();
        let mut rt = lyrics();
        rt.update(|s, _| s.position_ms = 51_000);
        rt.frame(1.);
        assert_eq!(rt.state.lyrics.active(51_000), None);
        rt.update(|s, _| {
            let sheet = std::sync::Arc::get_mut(s.lyrics.sheet.as_mut().unwrap()).unwrap();
            sheet.lines.last_mut().unwrap().text.clear();
            s.lyrics.generation += 1;
        });
        for (ms, last) in [(39_100, true), (41_000, true), (0, false), (39_100, true)] {
            rt.update(|s, _| s.position_ms = ms);
            rt.frame(0.);
            rt.frame(1.);
            rt.frame(1.);
            assert_eq!(offset(&rt) > 0., last, "{ms}");
            assert!((0. ..540.).contains(&line(&rt, if last { 38 } else { 0 })));
        }
        rt.update(|s, _| {
            let sheet = std::sync::Arc::get_mut(s.lyrics.sheet.as_mut().unwrap()).unwrap();
            sheet.lines.last_mut().unwrap().start = Duration::from_secs(50);
            sheet.words.resize(39, Vec::new());
            sheet.words[38].push(featherplay_lyrics::Part {
                text: "Verse".into(),
                start: Duration::from_secs(39),
                end: Duration::from_secs(41),
                spaced: false,
            });
            s.lyrics.generation += 1;
        });
        let l = &rt.state.lyrics;
        assert_eq!(l.next_change(40_000, true), Some(41_800));
        assert_eq!(l.active(41_799), Some(38));
        assert_eq!(l.active(41_800), None);
    }

    #[test]
    fn a_translation_keeps_the_line_being_pressed() {
        let _scope = HeadlessScopeGuard::enter();
        for (scale, translate) in [(1., false), (1., true), (1.5, false), (1.5, true)] {
            let mut rt = runtime::<true>();
            rt.set_viewport((720., 540.), scale);
            rt.set_system_reduced_motion(false);
            rt.update(|s, _| {
                crate::queue::preview_lyrics(s);
                long_sheet(s);
            });
            rt.frame(0.6);
            let (x, y) = rt.find("lyric-8").unwrap();
            rt.pointer_down(x, y);
            if translate {
                additions(&mut rt, false, true);
            }
            rt.pointer_up(x, y);
            rt.frame(0.);
            assert_eq!(
                rt.state.position_ms, 9_030,
                "seek with translation: {translate}"
            );
        }
    }

    #[test]
    fn side_buttons_name_only_the_additions_on_show() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = runtime::<true>();
        for (reading, translation, name) in [
            (true, false, "Verse 10. Reading 10"),
            (true, true, "Verse 10. Reading 10. Meaning 10"),
            (false, true, "Verse 10. Meaning 10"),
            (false, false, "Verse 10"),
        ] {
            additions(&mut rt, reading, translation);
            for (key, expected) in [
                ("lyric-10", name.to_owned()),
                ("lyric-11", name.replace("10", "11")),
            ] {
                let button = rt
                    .elements()
                    .into_iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap();
                assert_eq!(button.accessible_name, Some(expected));
            }
        }
    }

    #[test]
    fn an_answer_on_the_same_turn_as_a_cue_waits_for_the_glide() {
        check_changes(false);
    }

    #[test]
    fn losing_text_near_the_scroll_limit_waits_for_the_glide() {
        check_changes(true);
    }

    fn check_changes(remove: bool) {
        let _scope = HeadlessScopeGuard::enter();
        for reduced in [false, true] {
            let mut rt = runtime::<true>();
            rt.set_system_reduced_motion(reduced);
            for (from, to) in [(3, 4), (4, 3), (11, 12), (12, 11), (39, 40), (40, 39)] {
                for ms in [0, 20, 100, 300] {
                    rt.update(|s, _| s.position_ms = from * 1000);
                    rt.frame(0.);
                    rt.frame(0.6);
                    additions(&mut rt, false, remove);
                    rt.frame(0.6);
                    rt.frame(0.6);
                    let verse = format!("Verse {}", to - 1);
                    let top = |rt: &Runtime<State>| {
                        rt.elements()
                            .into_iter()
                            .find(|e| e.text.as_ref() == Some(&verse))
                            .unwrap()
                            .rect[1]
                    };
                    let case = format!("{from}->{to} {ms} ms remove={remove} reduced={reduced}");
                    if ms != 0 {
                        rt.update(|s, _| s.position_ms = to * 1000);
                        rt.frame(0.);
                        rt.frame(ms as f64 / 1000.);
                    }
                    let before = top(&rt);
                    rt.update(|s, _| {
                        s.position_ms = to * 1000;
                        s.lyrics.extra.translated =
                            vec![(!remove).then(|| "Meaning".to_owned()); 40].into();
                        s.lyrics.extra.revision += 1;
                    });
                    rt.frame(0.);
                    let mut last = top(&rt);
                    if !reduced {
                        assert!((before - last).abs() < 0.1, "{case}: {before} -> {last}");
                    }
                    if rt.state.lyrics.follow.trips.target().is_some() {
                        assert!(rt.state.lyrics.follow.wait_until.get().is_some(), "{case}");
                    }
                    // Track the original glide through the handover frame.
                    // At the scroll limit the usual arrival then eases the
                    // words to their new position within the viewport.
                    let mut scroll = offset(&rt);
                    for _ in 0..80 {
                        if rt.wake_deadline().is_none() {
                            break;
                        }
                        let moving = rt
                            .state
                            .lyrics
                            .follow
                            .trips
                            .place((rt.clock() + 1. / 60.) * 1000.)
                            .map(|y| y as f32);
                        rt.frame(1. / 60.);
                        let next = top(&rt);
                        if let Some(y) = moving {
                            let expected = last + scroll as f32 - y;
                            assert!(
                                (next - expected).abs() < 1.,
                                "{case}: {last} -> {next}, expected {expected}"
                            );
                        }
                        scroll = offset(&rt);
                        last = next;
                    }
                    assert_eq!(rt.wake_deadline(), None, "{case}");
                    assert!(rt.state.lyrics.follow.wait_until.get().is_none(), "{case}");
                    assert_eq!(
                        rt.elements()
                            .iter()
                            .any(|e| e.text.as_deref().is_some_and(|t| t.starts_with("Meaning"))),
                        !remove,
                        "{case}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_held_answer_cannot_reappear_after_the_sheet_or_setting_changes() {
        let _scope = HeadlessScopeGuard::enter();
        for sheet in [false, true] {
            let mut rt = runtime::<true>();
            rt.update(|s, _| s.position_ms = 12_000);
            additions(&mut rt, true, true);
            assert!(rt.state.lyrics.follow.wait_until.get().is_some());
            if sheet {
                rt.update(|s, _| {
                    let mut replacement = s.lyrics.sheet.as_deref().unwrap().clone();
                    replacement.lines[11].text = "Different words".into();
                    s.lyrics.show(replacement.into(), true);
                });
            } else {
                additions(&mut rt, false, false);
            }
            for _ in 0..80 {
                rt.frame(1. / 60.);
            }
            assert_eq!(rt.wake_deadline(), None);
            assert!(rt.state.lyrics.follow.wait_until.get().is_none());
            assert!(
                !rt.elements()
                    .iter()
                    .any(|e| matches!(e.text.as_deref(), Some("Meaning 11" | "Reading 11")))
            );
        }
    }

    #[test]
    fn fast_cues_share_one_second_for_the_latest_answer() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = runtime::<true>();
        rt.update(|s, _| {
            let sheet = std::sync::Arc::make_mut(s.lyrics.sheet.as_mut().unwrap());
            for (i, line) in sheet.lines.iter_mut().enumerate() {
                line.start = std::time::Duration::from_millis((i as u64 + 1) * 400);
            }
            s.position_ms = 4400;
        });
        rt.frame(0.);
        rt.frame(0.6);
        let has = |rt: &Runtime<State>, name: &str| {
            rt.elements()
                .into_iter()
                .any(|e| e.text.as_deref() == Some(name))
        };
        for n in 0..3 {
            rt.update(|s, _| s.position_ms = 4800 + n * 400);
            if n == 0 {
                additions(&mut rt, false, true);
            } else if n == 1 {
                additions(&mut rt, true, false);
            }
            rt.frame(0.);
            assert!(!has(&rt, "Meaning 11") && !has(&rt, "Reading 11"));
            if n < 2 {
                rt.frame(0.4);
            }
        }
        rt.frame(0.19);
        assert!(!has(&rt, "Reading 11"));
        rt.frame(0.011);
        assert!(has(&rt, "Reading 11") && !has(&rt, "Meaning 11"));
        for _ in 0..60 {
            rt.frame(1. / 60.);
        }
        assert_eq!(rt.wake_deadline(), None);
    }

    #[test]
    fn a_translation_keeps_each_line_in_place_during_a_glide() {
        let _scope = HeadlessScopeGuard::enter();
        for reduced in [false, true] {
            for (ms, later_only) in [(20, false), (100, false), (300, false), (100, true)] {
                let mut rt = runtime::<true>();
                rt.set_system_reduced_motion(reduced);
                rt.frame(0.6);
                let tops = |rt: &Runtime<State>| {
                    let rows = rt.elements();
                    [11, 12, 14].map(|i| {
                        let text = format!("Verse {i}");
                        rows.iter()
                            .find(|e| e.text.as_ref() == Some(&text))
                            .unwrap()
                            .rect[1]
                    })
                };
                rt.update(|s, _| s.position_ms = 12_000);
                rt.frame(0.);
                rt.frame(ms as f64 / 1000.);
                let before = tops(&rt);
                if later_only {
                    rt.update(|s, _| {
                        let extra = &mut s.lyrics.extra;
                        extra.translated = (0..40)
                            .map(|i| (i > 11).then(|| format!("Meaning {i}")))
                            .collect();
                        extra.revision += 1;
                    });
                    rt.frame(0.);
                } else {
                    additions(&mut rt, false, true);
                }
                for (i, (a, b)) in before.into_iter().zip(tops(&rt)).enumerate() {
                    if !reduced || i == 0 {
                        assert!((a - b).abs() < 0.1, "{ms} ms, row {i}: {a} -> {b}");
                    }
                }
                // Allow the arrival fade to finish after the glide.
                for _ in 0..80 {
                    rt.frame(1. / 60.);
                }
                assert_eq!(rt.wake_deadline(), None);
            }
        }
    }

    #[test]
    fn side_additions_do_not_jump_four_frames_on_first_240hz_frame() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = runtime::<true>();
        rt.set_system_reduced_motion(false);
        rt.frame(0.6);
        let alpha = |rt: &Runtime<State>| {
            rt.elements()
                .into_iter()
                .find(|e| e.text.as_deref() == Some("Meaning 10"))
                .unwrap()
                .opacity
        };
        additions(&mut rt, false, true);
        assert_eq!(alpha(&rt), 0.);
        rt.frame(1. / 240.);
        let first = alpha(&rt);
        assert!(
            first > 0. && first < 0.05,
            "side addition jumped on first 240 Hz frame: {first}"
        );
    }

    #[test]
    fn side_additions_fade_without_moving_the_sung_words() {
        let _scope = HeadlessScopeGuard::enter();
        for reduced in [false, true] {
            let mut rt = runtime::<true>();
            rt.set_system_reduced_motion(reduced);
            rt.frame(0.6);
            let row = |rt: &Runtime<State>, text: &str| {
                rt.elements()
                    .into_iter()
                    .find(|e| e.text.as_deref() == Some(text))
                    .unwrap()
            };
            let top = |rt: &Runtime<State>| row(rt, "Verse 10").rect[1];
            let alpha = |rt: &Runtime<State>| row(rt, "Meaning 10").opacity;
            let before = top(&rt);
            let next_top = |rt: &Runtime<State>| row(rt, "Verse 11").rect[1];
            let next = next_top(&rt);
            additions(&mut rt, false, true);
            assert_eq!(alpha(&rt), 0.);
            if reduced {
                assert!(next_top(&rt) > next + 10.);
            } else {
                assert!((next_top(&rt) - next).abs() < 0.1);
            }
            rt.frame(0.05);
            assert!(alpha(&rt) > 0. && alpha(&rt) < 1.);
            assert!(
                (top(&rt) - before).abs() < 0.1,
                "sung {before} -> {}",
                top(&rt)
            );
            rt.frame(0.6);
            assert_eq!(alpha(&rt), 1.);
            assert!(
                (top(&rt) - before).abs() < 0.1,
                "sung {before} -> {}",
                top(&rt)
            );
            assert!(next_top(&rt) > next + 10.);
            additions(&mut rt, true, true);
            assert_eq!(alpha(&rt), 1.);
            assert_eq!(row(&rt, "Reading 10").opacity, 0.);
            for _ in 0..40 {
                rt.frame(1. / 60.);
            }
            assert_eq!(rt.wake_deadline(), None);
        }
    }

    #[test]
    fn side_readings_leave_before_their_space_and_turn_from_their_last_frame() {
        let _scope = HeadlessScopeGuard::enter();
        for reduced in [false, true] {
            let mut rt = runtime::<true>();
            rt.set_system_reduced_motion(reduced);
            additions(&mut rt, true, true);
            rt.frame(0.6);
            rt.frame(0.6);
            let row = |rt: &Runtime<State>, name: &str| {
                rt.elements()
                    .into_iter()
                    .find(|e| e.text.as_deref() == Some(name))
            };
            let pos =
                |rt: &Runtime<State>| ["Verse 10", "Verse 11"].map(|v| row(rt, v).unwrap().rect[1]);
            let ink = |rt: &Runtime<State>| row(rt, "Reading 10").map(|e| e.opacity);
            let start = pos(&rt);
            for reverse in [true, false] {
                additions(&mut rt, false, true);
                let mut last = ink(&rt).expect("the reading was cut");
                assert_eq!(last, 1.);
                for _ in 0..3 {
                    rt.frame(1. / 60.);
                    let seen = ink(&rt).unwrap();
                    assert!(seen > 0. && seen < last, "{last} to {seen}");
                    assert_eq!(row(&rt, "Meaning 10").unwrap().opacity, 1.);
                    assert_eq!(pos(&rt), start);
                    last = seen;
                }
                if reverse {
                    additions(&mut rt, true, true);
                    assert!((ink(&rt).unwrap() - last).abs() < 0.001);
                }
                let mut last = row(&rt, "Meaning 10").unwrap().rect[1];
                for _ in 0..45 {
                    rt.frame(1. / 60.);
                    assert!((pos(&rt)[0] - start[0]).abs() < 0.1);
                    let top = row(&rt, "Meaning 10").unwrap().rect[1];
                    assert!(
                        reduced || (top - last).abs() < 6.,
                        "meaning {last} to {top}"
                    );
                    last = top;
                }
                assert_eq!(ink(&rt), reverse.then_some(1.));
                assert_eq!(pos(&rt)[1] < start[1] - 10., !reverse);
                assert_eq!(rt.wake_deadline(), None);
            }
        }
    }

    #[test]
    fn a_plain_line_stays_in_reach_as_its_reading_arrives() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = runtime::<true>();
        rt.update(|s, _| {
            let mut plain = super::super::lookup::Sheet::default();
            plain.plain = (0..40).map(|i| format!("Parcel {i}")).collect();
            s.lyrics.show(plain.into(), true);
        });
        rt.frame(0.);
        rt.update(|_, tx| tx.scroll_to_instant(LIST, 0., 220.));
        rt.frame(0.6);
        let at = |rt: &Runtime<State>| {
            rt.elements()
                .into_iter()
                .find(|e| e.text.as_deref() == Some("Parcel 13"))
                .unwrap()
                .rect[1]
        };
        let before = at(&rt);
        assert!(offset(&rt) > 200.);
        additions(&mut rt, true, false);
        for _ in 0..40 {
            rt.frame(1. / 60.);
        }
        assert!(
            (at(&rt) - before).abs() < 22.,
            "plain {before} -> {}",
            at(&rt)
        );
        assert_eq!(rt.wake_deadline(), None);
    }

    #[test]
    fn intro_and_large_jumps_land_immediately_and_resize_keeps_the_anchor() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = lyrics();
        let anchor = line(&rt, 10);
        rt.update(|s, _| s.position_ms = 31_000);
        rt.frame(0.);
        assert!((line(&rt, 30) - anchor).abs() < 0.1);
        rt.set_viewport((720., 690.), 1.);
        rt.frame(0.);
        assert!((line(&rt, 30) - anchor - 50.).abs() < 0.1);
        assert!(rt.state.lyrics.follow.trips.target().is_none());
        rt.update(|s, _| s.position_ms = 0);
        rt.frame(0.);
        assert_eq!(offset(&rt), 0.);
        rt.update(|s, _| s.position_ms = 1_000);
        rt.frame(0.);
        assert_eq!(offset(&rt), 0.);
        turn(&mut rt);
        rt.frame(0.2);
        assert!(offset(&rt) > 0.);
        let back = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("lyrics-follow"))
            .unwrap();
        assert_eq!(back.accessible_name.as_deref(), Some("Back to the line"));
        rt.click("lyrics-follow");
        rt.frame(0.6);
        assert_eq!(offset(&rt), 0.);
        assert!(!rt.state.lyrics.follow.paused());
        // A line lies under the pointer now, where the button was.
        rt.frame(0.1);
        assert_eq!(rt.wake_deadline(), None);
    }

    #[test]
    fn only_the_voice_leads_when_two_rows_share_a_stamp() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-home", true).unwrap();
        long_sheet(&mut s);
        let sheet = std::sync::Arc::make_mut(s.lyrics.sheet.as_mut().unwrap());
        sheet.lines[11].start = sheet.lines[10].start;
        sheet.words.resize(40, Vec::new());
        sheet.words[11] = page::preview::parts(11_000, 400, &sheet.lines[11].text);
        sheet.lines[12].text.clear();
        let plan = Plan::new(&s, Score::new(&s, 1.));
        assert_eq!(s.lyrics.active(11_000), Some(11));
        let (source, stop) = plan.lines[10];
        assert_eq!(source, 11);
        assert!(!stop.stay, "a duplicate used the trip meant for the voice");
        assert_eq!(stop.by, 11_000.);
        assert_eq!(plan.lines[11].0, 13);
    }

    #[test]
    fn the_list_moves_before_the_voice_but_the_ink_waits_for_the_cue() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = runtime::<true>();
        rt.update(|s, _| {
            let sheet = std::sync::Arc::make_mut(s.lyrics.sheet.as_mut().unwrap());
            sheet.words = sheet
                .lines
                .iter()
                .map(|line| {
                    crate::lyrics::page::preview::parts(
                        line.start.as_millis() as u64,
                        400,
                        &line.text,
                    )
                })
                .collect();
            s.lyrics.extra.turn();
            let player = s.player.as_mut().unwrap();
            player.speed = 1.;
            player.playing = true;
            player.audible = true;
            player.loading = false;
        });
        rt.frame(0.);
        let start = offset(&rt);
        let anchor = line(&rt, 10);
        let builds = rt.stats.commits;
        rt.state.position_ms = 11_560;
        rt.frame(0.56);
        assert_eq!(offset(&rt), start);
        rt.state.position_ms = 11_780;
        rt.frame(0.22);
        assert!(offset(&rt) > start + 2., "still waiting for the cue");
        rt.state.position_ms = 11_983;
        rt.frame(0.203);
        assert!((line(&rt, 11) - anchor).abs() < 0.1);
        assert_eq!(rt.stats.commits, builds);
        assert_eq!(rt.state.lyrics.active(rt.state.position_ms), Some(10));
        rt.update(|s, _| s.position_ms = 12_000);
        rt.frame(0.017);
        assert!(
            rt.state.lyrics.follow.trips.target().is_none(),
            "arriving must not start a second trip"
        );
        assert_eq!(rt.state.lyrics.active(rt.state.position_ms), Some(11));
        assert!((line(&rt, 11) - anchor).abs() < 0.1);
        assert_eq!(rt.stats.commits, builds + 1);

        // A seek just above the viewport can turn again within one short
        // reply. Show the words before that happens, without a jump.
        rt.update(|s, _| s.position_ms = 7_000);
        rt.frame(0.);
        rt.frame(0.14);
        let y = rt.presented("lyric-6-words").unwrap().0[1];
        assert!(
            y >= rt.presented(LIST).unwrap().0[1] + 24.,
            "still clipped at {y}"
        );
        let before = offset(&rt);
        rt.update(|s, _| s.position_ms = 12_000);
        rt.frame(0.);
        assert_eq!(offset(&rt), before, "the reversal jumped");
        rt.frame(0.6);
        assert!((line(&rt, 11) - anchor).abs() < 0.1);
        rt.update(|s, _| s.player.as_mut().unwrap().playing = false);
        rt.frame(0.6);
        assert_eq!(rt.wake_deadline(), None);
    }

    #[test]
    fn a_fast_start_keeps_the_reply_and_a_fast_seek_finds_the_previous_line() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = runtime::<true>();
        assert!(
            Plan::new(&rt.state, Score::new(&rt.state, 2.)).lines[10]
                .1
                .stay
        );
        let start = offset(&rt);
        rt.update(|s, _| {
            let p = s.player.as_mut().unwrap();
            p.playing = true;
            p.audible = true;
            p.loading = false;
            p.speed = 2.;
        });
        rt.frame(0.);
        rt.frame(0.1);
        assert_eq!(
            offset(&rt),
            start,
            "resuming reached back for the first voice"
        );
        rt.update(|s, _| s.position_ms = 6_000);
        rt.frame(0.);
        assert_eq!(offset(&rt), start, "the seek jumped");
        // Two presses 180 song milliseconds apart at double speed.
        rt.frame(0.0875);
        let y = rt.presented("lyric-5-words").unwrap().0[1];
        assert!(
            y >= rt.presented(LIST).unwrap().0[1],
            "still clipped at {y}"
        );
    }

    #[test]
    fn pausing_on_a_quick_reply_holds_the_list_and_a_new_clock_replans() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = runtime::<true>();
        rt.update(|s, _| {
            let p = s.player.as_mut().unwrap();
            p.audible = true;
            p.playing = true;
            p.loading = false;
            p.speed = 1.;
        });
        rt.frame(0.);
        rt.frame(0.6);
        let pair = offset(&rt);
        assert!(line(&rt, 10) > line(&rt, 9));
        rt.state.position_ms = 11_800;
        rt.frame(0.2);
        rt.state.position_ms = 11_920;
        rt.frame(0.12);
        let before = offset(&rt);
        assert!(before > pair);
        rt.update(|s, _| s.player.as_mut().unwrap().playing = false);
        rt.frame(0.);
        rt.frame(0.6);
        assert_eq!(offset(&rt), before, "pause interrupted the reader");
        assert!(rt.wake_deadline().is_none());

        // The new speed and the timing adjustment both move the departure.
        rt.update(|s, _| {
            let p = s.player.as_mut().unwrap();
            p.playing = true;
            p.speed = 1.5;
            s.lyrics.timing.offset_ms = 500;
        });
        rt.frame(0.);
        assert_eq!(offset(&rt), before, "resume jumped");
        rt.frame(0.5);
        let at = rt.state.lyrics.follow.target.unwrap().next.unwrap();
        assert!((at.go - (12_500. / 1.5 - 200.)).abs() < 0.01);
        rt.set_live_visible(false);
        rt.frame(0.5);
        assert!(!rt.state.lyrics.follow.armed);
        rt.set_live_visible(true);
        rt.frame(0.);
        assert!(rt.state.lyrics.follow.armed);
        rt.state.position_ms = 12_200;
        rt.frame(0.18);
        rt.state.position_ms = 12_380;
        rt.frame(0.12);
        let reached = offset(&rt);
        rt.state.position_ms = 11_850;
        rt.frame(0.);
        assert_eq!(offset(&rt), reached, "the turn jumped");
        rt.frame(0.6);
        assert!(offset(&rt) < reached, "the seek did not turn the trip");
    }

    #[test]
    fn follow_keeps_neighbour_spacing_both_ways_without_rebuilding_the_view() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = lyrics();
        let start = offset(&rt);
        assert!(start > 0.);
        let anchor = line(&rt, 10);
        let ahead = line(&rt, 14);
        rt.update(|s, _| s.position_ms = 12_000);
        rt.frame(0.);
        let commits = rt.stats.commits;
        rt.frame(0.08);
        assert!(offset(&rt) > start);
        assert!(line(&rt, 14) < ahead);
        assert!((line(&rt, 14) - line(&rt, 10) - (ahead - anchor)).abs() < 0.1);
        rt.frame(0.32);
        assert!((line(&rt, 11) - anchor).abs() < 0.1);
        rt.frame(0.13);
        assert_eq!(rt.stats.commits, commits);
        assert_eq!(rt.wake_deadline(), None);
        let above = line(&rt, 7);
        let gap = line(&rt, 11) - above;
        rt.update(|s, _| s.position_ms = 11_000);
        rt.frame(0.);
        rt.frame(0.08);
        assert!(line(&rt, 7) > above);
        assert!((line(&rt, 11) - line(&rt, 7) - gap).abs() < 0.1);
        rt.frame(0.5);
        assert_eq!(offset(&rt), start);
        assert_eq!(rt.wake_deadline(), None);

        rt.update(|s, _| s.position_ms = 35_000);
        rt.frame(0.);
        let credit = |rt: &Runtime<State>| rt.find("lyrics-sources").unwrap().1;
        let before = credit(&rt);
        let gap = before - line(&rt, 39);
        rt.update(|s, _| s.position_ms = 36_000);
        rt.frame(0.);
        rt.frame(0.2);
        assert!(credit(&rt) < before);
        assert!((credit(&rt) - line(&rt, 39) - gap).abs() < 0.1);
    }

    #[test]
    fn wheel_interrupts_and_resumes_five_seconds_after_the_last_turn() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = lyrics();
        let start = offset(&rt);
        rt.update(|s, _| s.position_ms = 12_000);
        rt.frame(0.);
        rt.frame(0.14);
        let interrupted = offset(&rt);
        assert!(interrupted > start);
        turn(&mut rt);
        rt.frame(0.09);
        assert!((offset(&rt) - interrupted - 45.).abs() < 0.01);
        turn(&mut rt);
        rt.frame(0.3);
        let held = offset(&rt);
        assert!((held - interrupted - 120.).abs() < 0.01);
        rt.update(|s, _| s.position_ms = 11_000);
        rt.frame(4.65);
        assert!(rt.find("lyrics-follow").is_some());
        assert_eq!(offset(&rt), held);
        rt.frame(0.06);
        assert!(rt.find("lyrics-follow").is_none());
        rt.frame(0.54);
        assert_eq!(offset(&rt), start);
        assert_eq!(rt.wake_deadline(), None);
    }
}
