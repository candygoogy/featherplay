//! Follow the measured centre of the sung words. The viewport carries the
//! leading motion. Live offsets let neighbours follow and make room for a
//! reading or a translation without rebuilding the list on every frame.
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;

use rune::{Curve, Cx, Easing, El, Live, ScrollSource, Tx, WakeKey, el};

use super::{Of, lookup::Rows};
use crate::State;
use crate::ui::motion::{Followers, Trail};

pub(super) const LIST: &str = "lyrics-lines";
pub(super) const BODY: &str = "lyrics-rows";
const FOLLOW: WakeKey = WakeKey::new(u64::from_be_bytes(*b"lyr-move"));
const ADDED: WakeKey = WakeKey::new(u64::from_be_bytes(*b"lyr-plus"));
const HOLD: f64 = 5.;
const TIME: f64 = 0.4;
const STAGGER: f64 = 0.03;
const RIPPLE: usize = 4;
const BANDS: usize = RIPPLE * 2 + 1;
const LYRIC: Easing = Easing::cubic(0.42, 0., 0.18, 1.);

// Playback commits are instant. Keep the same live sources on neighbouring
// lines so only their text scale eases between changes.
struct Emphasis {
    scale: Live<f32>,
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
    ink: HashMap<(usize, usize), f32>,
    reading: Option<(usize, f32)>,
}

fn top(i: usize, scroll: f32) -> f32 {
    rune::memo::layout(&format!("lyric-{i}")).map_or(0., |r| r[1] - scroll)
}

impl Reveal {
    fn prepare(&mut self, s: &State, reduced: bool, count: usize) {
        self.followers.clear();
        let l = &s.lyrics;
        if l.follow.wait_until.get().is_some() {
            return;
        }
        if self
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
        if old == now {
            return;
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
        let left = self.left.value();
        let mut ink = HashMap::new();
        for (k, rows) in now.iter().enumerate() {
            for (i, row) in rows.iter().enumerate().filter(|(_, row)| row.is_some()) {
                if old[k].get(i) != Some(row) {
                    ink.insert((i, k), 1.);
                } else if let Some(from) = self.ink.get(&(i, k)) {
                    ink.insert((i, k), left * from);
                }
            }
        }
        self.ink = ink;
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
        self.left
            .go(0., super::page::addition_pace(reduced), s.clock);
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
        self.finish();
        self.settled = self.settled.wrapping_add(1);
        true
    }

    fn finish(&mut self) {
        self.left.jump(0.);
        self.tops.clear();
        self.ink.clear();
        self.reading = None;
        self.followers.clear();
    }
}

// The outer bands include every row at least four lines away. Both sides
// are bound so reversing a glide doesn't require replacing any handlers.
fn band(row: usize, active: Option<usize>) -> usize {
    (row + RIPPLE + 1)
        .saturating_sub(active.map_or(0, |i| i + 1))
        .min(BANDS - 1)
}

#[derive(Clone, Copy)]
struct Target {
    active: Option<usize>,
    y: f32,
    height: f32,
    reduced: bool,
}

struct Glide {
    start: f64,
    from: f32,
    to: f32,
    shifts: [f32; BANDS],
}

impl Glide {
    fn sample(&self, now: f64) -> (f32, [f32; BANDS]) {
        let mut ys = [0.; BANDS];
        for (i, y) in ys.iter_mut().enumerate() {
            let delay = if self.to < self.from {
                RIPPLE.saturating_sub(i)
            } else {
                i.saturating_sub(RIPPLE)
            };
            let elapsed = now - self.start - delay as f64 * STAGGER;
            let k = LYRIC.eval((elapsed / TIME).clamp(0., 1.) as f32);
            *y = self.to + (self.from - self.shifts[i] - self.to) * (1. - k);
        }
        let lead = ys[RIPPLE];
        (lead, ys.map(|y| lead - y))
    }
}

#[derive(Default)]
pub(super) struct Follow {
    reveal: RefCell<Reveal>,
    wait_until: Cell<Option<f64>>,
    destination: Cell<f32>,
    offsets: OnceCell<[Live<[f32; 2]>; BANDS]>,
    emphasis: RefCell<HashMap<usize, Emphasis>>,
    target: Option<Target>,
    offset: f32,
    glide: Option<Glide>,
    until: Option<f64>,
    show_resume: bool,
    armed: bool,
}

impl Follow {
    pub(super) fn paused(&self) -> bool {
        self.until.is_some()
    }

    pub(super) fn resume(&mut self) {
        self.until = None;
        self.show_resume = false;
    }

    pub(super) fn reset(&mut self) {
        *self.reveal.get_mut() = Reveal::default();
        self.wait_until.set(None);
        self.destination.set(0.);
        self.stop();
        self.resume();
        self.target = None;
        self.emphasis.get_mut().clear();
    }

    fn stop(&mut self) {
        if self.glide.take().is_some() {
            self.shift([0.; BANDS]);
        }
    }

    fn shift(&self, values: [f32; BANDS]) {
        if let Some(offsets) = self.offsets.get() {
            for (offset, y) in offsets.iter().zip(values) {
                offset.set([0., y]);
            }
        }
    }

    pub(super) fn row(&self, item: El, i: usize, active: Option<usize>) -> El {
        let offsets = self
            .offsets
            .get_or_init(|| std::array::from_fn(|_| Live::new([0., 0.])));
        item.live_offset(&offsets[band(i, active)])
    }

    /// The extra lines are still moving to their new places.
    pub(super) fn placing(&self) -> bool {
        self.reveal.borrow().left.moving()
    }

    pub(super) fn prepare(&self, active: Option<usize>, reduced: bool) {
        let centre = active.unwrap_or(0);
        self.emphasis
            .borrow_mut()
            .retain(|&i, _| !reduced && i.abs_diff(centre) <= RIPPLE);
    }

    // Keep drawing the last layout while the lines travel. A new cue may be
    // part of this same view, before its glide has mounted. The newest answer
    // stays in extra, so neither replacing it nor dropping it needs a queue.
    pub(super) fn version(&self, s: &State, active: Option<usize>, reduced: bool) -> (u64, u64) {
        let reveal = self.reveal.borrow();
        let revision = s.lyrics.extra.revision;
        if !reduced
            && !s.hidden
            && !self.paused()
            && let Some((of, old, _)) = &reveal.seen
            && *of == s.lyrics.of
            && *old != revision
            && (self.glide.is_some() || self.target.is_some_and(|t| t.active != active))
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
        let key = format!("lyrics-added-{revision}-{reading:?}");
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

    pub(super) fn addition(&self, line: El, i: usize, k: usize) -> El {
        let reveal = self.reveal.borrow();
        let Some(&from) = reveal.ink.get(&(i, k)) else {
            return line;
        };
        let ink = reveal
            .followers
            .live(&reveal.left.value(), move |left| 1. - from * left);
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
        if i.abs_diff(active.unwrap_or(0)) > RIPPLE {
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

    fn place(&mut self, target: Target, tx: &mut Tx) {
        let old = self.target.replace(target);
        let travel = (target.y - self.offset).abs();
        // Mount, resize, decoration changes and jumps of a viewport or
        // more land immediately. A resume can move within the same line.
        if let Some(old) = old
            && !target.reduced
            && (old.active != target.active || old.y == target.y)
            && travel > 0.
            && travel < target.height
        {
            let now = tx.clock();
            let shifts = self.glide.as_ref().map_or([0.; BANDS], |g| {
                let (_, previous) = g.sample(now);
                let delta = target.active.map_or(0, |i| i + 1) as isize
                    - old.active.map_or(0, |i| i + 1) as isize;
                std::array::from_fn(|i| previous[i.saturating_add_signed(delta).min(BANDS - 1)])
            });
            self.glide = Some(Glide {
                start: now,
                from: self.offset,
                to: target.y,
                shifts,
            });
            self.step(tx);
        } else {
            self.stop();
            self.cancel(tx);
            tx.scroll_to_instant(LIST, 0., target.y);
            // A cue at the scroll limit may need no travel at all.
            if self.wait_until.get().is_some() {
                self.wake(tx, tx.clock());
            }
        }
    }

    fn step(&mut self, tx: &mut Tx) {
        let Some(g) = &self.glide else { return };
        let now = tx.clock();
        let (offset, shifts) = g.sample(now);
        if offset != self.offset {
            tx.scroll_to_instant(LIST, 0., offset);
        }
        if now >= g.start + TIME + RIPPLE as f64 * STAGGER {
            self.stop();
            self.cancel(tx);
        } else {
            self.shift(shifts);
            self.wake(tx, now);
        }
    }
}

pub(crate) fn poll_follow(s: &mut State, tx: &mut Tx) -> bool {
    let side = super::on_side(s);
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
    let follow = &mut s.lyrics.follow;
    if let Some(end) = follow.until {
        if tx.clock() < end {
            return std::mem::take(&mut follow.show_resume);
        }
        follow.resume();
        follow.cancel(tx);
        return true;
    }
    if follow.glide.is_some() {
        follow.step(tx);
    } else if follow.armed {
        follow.cancel(tx);
    } else {
        return false;
    }
    // The existing glide wakes suffice even for a run of fast cues.
    follow
        .wait_until
        .get()
        .is_some_and(|end| follow.glide.is_none() || tx.clock() >= end)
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
        let f = &mut s.lyrics.follow;
        f.offset = pos.offset[1];
        if matches!(pos.source, ScrollSource::Direct | ScrollSource::Momentum) {
            f.interrupt(tx);
        }
        tx.live_only();
    });
    if s.lyrics.follow.paused() || s.hidden {
        return list;
    }
    // Register all reads on the first pass, even before any row exists.
    // Rune bounds how many times it resolves layout reads per commit.
    let row = active.and_then(|i| cx.layout(&format!("lyric-{i}-words")));
    let (Some([_, top, _, height]), Some([_, content])) = (cx.layout(LIST), cx.layout_size(BODY))
    else {
        return list;
    };
    let y = if let Some([_, y, _, h]) = row {
        (y - top + h * 0.5 - height / 3.).clamp(0., (content - height).max(0.))
    } else {
        0.
    };
    let reduced = cx.is_reduced_motion();
    s.lyrics.follow.destination.set(y);
    let target = Target {
        active,
        y,
        height,
        reduced,
    };
    // Layout reads are unscrolled. Only a new destination mounts a marker,
    // so word highlighting and the glide itself never restart the motion.
    let key = format!(
        "follow-{}-{active:?}-{y}-{height}-{reduced}",
        s.lyrics.generation
    );
    list.child(
        el().absolute(0., 0.)
            .size(0., 0.)
            .key(key)
            .on_mount(move |s: &mut State, tx| {
                s.lyrics.follow.place(target, tx);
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
        for translate in [false, true] {
            let mut rt = runtime::<true>();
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
                    if rt.state.lyrics.follow.glide.is_some() {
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
                            .glide
                            .as_ref()
                            .map(|g| g.sample(rt.clock() + 1. / 60.).0);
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
        assert!(rt.state.lyrics.follow.glide.is_none());
        rt.update(|s, _| s.position_ms = 0);
        rt.frame(0.);
        assert_eq!(offset(&rt), 0.);
        rt.update(|s, _| s.position_ms = 1_000);
        rt.frame(0.);
        assert_eq!(offset(&rt), 0.);
        turn(&mut rt);
        rt.frame(0.2);
        assert!(offset(&rt) > 0.);
        rt.click("lyrics-follow");
        rt.frame(0.6);
        assert_eq!(offset(&rt), 0.);
        assert!(!rt.state.lyrics.follow.paused());
        // A line lies under the pointer now, where the button was.
        rt.frame(0.1);
        assert_eq!(rt.wake_deadline(), None);
    }

    #[test]
    fn follow_staggers_both_ways_without_rebuilding_the_view() {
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
        assert!((line(&rt, 14) - ahead).abs() < 0.1);
        rt.frame(0.32);
        assert!((line(&rt, 11) - anchor).abs() < 0.1);
        rt.frame(0.13);
        assert_eq!(rt.stats.commits, commits);
        assert_eq!(rt.wake_deadline(), None);
        let above = line(&rt, 7);
        rt.update(|s, _| s.position_ms = 11_000);
        rt.frame(0.);
        rt.frame(0.08);
        assert!((line(&rt, 7) - above).abs() < 0.1);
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
