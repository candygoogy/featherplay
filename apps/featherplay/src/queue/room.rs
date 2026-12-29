//! Rows of Up next make room for songs that come, close over ones that went,
//! and give way to one that is dragged. The list is laid out as it will be, and
//! every row goes there from where it was drawn.
use std::collections::HashMap;
use std::ops::Range;

use rune::{El, Tx, el};

use super::panel::{EARLIER, PART, ROW, Why, heads, part, top, why};
use super::picks::Moved;
use super::song::ghost;
use super::travel;
use crate::State;
use crate::ui::motion::{Followers, Swell, Tick, speed};
use featherplay_controller::controller::PlayerState;
use featherplay_core::model::Track;
use featherplay_core::queue::EntryId;

/// The room is this far open before a song shows in it, so that no two covers
/// lie on each other.
const CLEAR: f32 = 36. / 48.;
/// A row that comes from further away only travels the last part of its way.
const FAR: f32 = 2. * (ROW + PART);
/// More songs than this do not stay to be seen as they go.
const MOST: usize = 8;

/// How far the rows are on their way, the ink of what is new, and the ink of
/// what went.
type At = [f32; 3];

#[derive(Default)]
pub(super) struct Making {
    on: bool,
    tuning: bool,
    /// How far rows are from their place, and how far they will be, from the
    /// row `first` on. The others stay where they are. The end of the list is a
    /// row too.
    first: usize,
    ways: Vec<[f32; 2]>,
    way: Swell,
    /// The rows that are new, and the names of parts that are.
    fresh: Vec<usize>,
    named: Vec<usize>,
    gone: Vec<Gone>,
    ink: Swell,
    out: Swell,
    /// During a drag the drop targets stay put. A heading can move separately
    /// from its first song, which may itself be in the hand.
    hand: bool,
    headings: Vec<(usize, [f32; 2])>,
    /// The rows that are dragged. They are in the pointer's hand.
    lifted: Vec<usize>,
    /// Keep the drag preview's backing while these rows cross their neighbours.
    landing: Vec<usize>,
    /// The row they are over.
    over: Option<usize>,
    /// The number of the edit a drop waits for. What came from a page has only made room.
    dropped: Option<u64>,
    /// Whether anybody sees the list.
    seen: bool,
    /// The first earlier song adds a line above all the coming ones.
    had_earlier: bool,
    adding_earlier: bool,
    followers: Followers<At>,
}

/// A song that is no longer in the list, on its way out.
struct Gone {
    /// The row it is drawn with, and how far below the top of that.
    row: usize,
    y: f32,
    what: What,
}

enum What {
    Song(Box<Track>),
    /// The name of a part, and the list it said the songs come from.
    Name(Why, String),
}

/// Where each of the entries was.
fn before(old: &[EntryId], new: &[EntryId]) -> Vec<Option<usize>> {
    let mut places = None;
    let mut next = 0;
    let place = |id| {
        // Most lists are the last one, but for a song or two.
        let same = [next, next + 1]
            .into_iter()
            .find(|&i| old.get(i) == Some(id));
        let was = same.or_else(|| {
            let places = places.get_or_insert_with(|| -> HashMap<_, _> {
                old.iter().enumerate().map(|(i, id)| (*id, i)).collect()
            });
            places.get(id).copied()
        });
        if let Some(was) = was {
            next = was + 1;
        }
        was
    };
    new.iter().map(place).collect()
}

/// Whether these come from one edit, which takes some rows to one place. A
/// shuffle is there at once.
fn one_edit(was: &[Option<usize>]) -> bool {
    let kept: Vec<_> = was.iter().flatten().collect();
    !kept.is_empty() && kept.windows(2).filter(|w| w[0] > w[1]).count() <= 2
}

/// Retuning replaces the station's list. Only a recording still in its
/// own slot stays visible throughout. Nothing travels across other titles.
fn tuned_places(old: &[Track], new: &[Track]) -> Vec<Option<usize>> {
    new.iter()
        .enumerate()
        .map(|(i, track)| old.get(i).filter(|t| t.id == track.id).map(|_| i))
        .collect()
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_tuned_page_keeps_only_the_recordings_in_the_same_places() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-recorded-queue", true).unwrap();
    let songs = &s.player.as_ref().unwrap().upcoming;
    let old = [songs[0].clone(), songs[0].clone(), songs[1].clone()];
    let new = [
        songs[1].clone(),
        songs[0].clone(),
        songs[0].clone(),
        songs[1].clone(),
    ];
    assert_eq!(tuned_places(&old, &new), [None, Some(1), None, None]);
}

impl Making {
    fn way(&self, i: usize) -> [f32; 2] {
        let row = i.checked_sub(self.first).and_then(|i| self.ways.get(i));
        let [from, to] = row.copied().unwrap_or_default();
        [
            if self.adding_earlier {
                from - EARLIER
            } else {
                from
            },
            to,
        ]
    }

    fn off(&self, i: usize) -> f32 {
        let [from, to] = self.way(i);
        from + (to - from) * self.way.value()
    }

    fn hold(&mut self, heads: &[usize]) {
        if !self.hand {
            self.rest();
            self.hand = true;
            self.headings = heads.iter().map(|&i| (i, [0.; 2])).collect();
        }
    }

    fn start_headings(&mut self) {
        for (_, [from, to]) in &mut self.headings {
            *from += (*to - *from) * self.way.value();
        }
    }

    /// Go to other places from where they are: these rows, and any others back.
    fn go(&mut self, rows: Range<usize>, to: impl Fn(usize) -> f32) {
        let moved = self.first..self.first + self.ways.len();
        let all = match (moved.is_empty(), rows.is_empty()) {
            (true, _) => rows.clone(),
            (_, true) => moved,
            _ => moved.start.min(rows.start)..moved.end.max(rows.end),
        };
        let first = all.start;
        let ways = all.map(|i| [self.off(i), if rows.contains(&i) { to(i) } else { 0. }]);
        self.ways = ways.collect();
        self.start_headings();
        for (_, [_, to]) in &mut self.headings {
            *to = 0.;
        }
        self.adding_earlier = false;
        self.first = first;
        self.on = true;
        self.way = Swell::default();
    }

    fn rest(&mut self) {
        *self = Self {
            seen: self.seen,
            had_earlier: self.had_earlier,
            followers: std::mem::take(&mut self.followers),
            ..Self::default()
        };
    }

    /// The list is another one.
    pub(super) fn changed(&mut self, before_it: &PlayerState, now: &PlayerState) {
        if !self.seen {
            self.rest();
            return;
        }
        let (old, new) = (&before_it.upcoming, &now.upcoming);
        let tuned = !new.is_empty()
            && before_it.queue.station == now.queue.station
            && matches!((&before_it.queue.tuning, &now.queue.tuning),
                (Some(a), Some(b)) if a.selected != b.selected);
        let was = if tuned {
            tuned_places(old, new)
        } else {
            let was = before(old.ids(), new.ids());
            if !one_edit(&was) {
                self.rest();
                return;
            }
            was
        };
        let (a, b) = (heads(before_it), heads(now));
        let drawn: Vec<_> = (0..=old.len()).map(|i| top(&a, i) + self.off(i)).collect();
        let ends = was.iter().copied().chain([Some(old.len())]);
        let ways = ends.enumerate().map(|(i, was)| match was {
            Some(was) => [(drawn[was] - top(&b, i)).clamp(-FAR, FAR), 0.],
            None => [0.; 2],
        });
        let ways: Vec<_> = ways.collect();

        // A song that went stays with the next one that did not.
        let mut row = vec![None; old.len()];
        for (i, was) in was.iter().enumerate() {
            if let Some(was) = was {
                row[*was] = Some(i);
            }
        }
        let last = new.len() - 1;
        let beside = |i: usize| row[i..].iter().flatten().next().copied().unwrap_or(last);
        let away = (0..old.len()).filter(|&i| row[i].is_none()).take(MOST);
        let leaves = |i: usize, y: f32, what| {
            // A whole station can change. Tying the first songs to the
            // last slot would remove them as soon as that slot is offscreen.
            let next = if tuned { i.min(last) } else { beside(i) };
            // It is drawn from the top of the slot, which the name is in.
            let name = if b.binary_search(&next).is_ok() {
                PART
            } else {
                0.
            };
            Gone {
                row: next,
                y: y - top(&b, next) + name,
                what,
            }
        };
        let song = |i| leaves(i, drawn[i], What::Song(Box::new(old[i].clone())));
        let mut gone: Vec<_> = away.map(song).collect();
        // The name of a part goes with the last of its songs.
        let of = |player: &PlayerState, i: &usize| why(&player.queue, *i);
        for i in &a {
            let part = of(before_it, i);
            if b.iter().any(|i| of(now, i) == part) {
                continue;
            }
            let name = What::Name(part, before_it.queue.playing_from.label.clone());
            gone.push(leaves(*i, drawn[*i] - PART, name));
        }

        let fresh = |&i: &usize| was[i].is_none();
        let named = |&i: &usize| was[i].is_none_or(|was| a.binary_search(&was).is_err());
        // What has landed already stays so, however late the list answers.
        let flying = self.way.value() < 1.;
        let landing = self.landing.iter().filter(|_| flying);
        let mut landing: Vec<_> = landing.filter_map(|&i| row[i]).collect();
        landing.sort_unstable();
        self.rest();
        self.landing = landing;
        self.on = true;
        self.tuning = tuned;
        self.ways = ways;
        self.fresh = (0..new.len()).filter(fresh).collect();
        self.named = b.iter().copied().filter(named).collect();
        self.gone = gone;
    }

    /// The edit with this number is through. When it left the list as it was,
    /// what was dropped goes back.
    pub(super) fn answered(&mut self, number: u64) {
        if self.dropped.is_some_and(|dropped| dropped <= number) {
            self.dropped = None;
            self.release();
        }
    }

    /// Nothing is dragged any more. What was dropped waits for the list.
    pub(super) fn release(&mut self) {
        if self.dropped.is_none() && (self.over.is_some() || !self.lifted.is_empty()) {
            if !self.lifted.is_empty() {
                self.landing = std::mem::take(&mut self.lifted);
            }
            self.over = None;
            self.go(0..0, |_| 0.);
        }
    }

    /// The room stays for what was dropped there, until that edit is answered.
    pub(super) fn wait(&mut self, number: u64) {
        if self.over.is_some() && self.lifted.is_empty() {
            self.dropped = Some(number);
        }
    }

    fn now(&self) -> At {
        [self.way.value(), self.ink.value(), self.out.value()]
    }

    /// Before a view of the list.
    pub(super) fn drawn(&self) {
        self.followers.clear();
    }

    /// Whether the name of a part over this row was not there before. It does
    /// not go with the row then.
    pub(super) fn named(&self, i: usize) -> bool {
        self.named.binary_search(&i).is_ok()
    }

    pub(super) fn earlier(&self, line: El) -> El {
        if self.adding_earlier {
            self.inked(line)
        } else {
            line
        }
    }

    fn moves(&self, i: usize, el: El) -> El {
        self.slide(self.way(i), el)
    }

    fn slide(&self, [from, to]: [f32; 2], el: El) -> El {
        if from == 0. && to == 0. {
            return el;
        }
        let way = self
            .followers
            .live(&self.now(), move |at| [0., from + (to - from) * at[0]]);
        el.live_offset(&way)
    }

    /// What comes after so many rows goes with the last of them.
    pub(super) fn after(&self, rows: usize, el: El) -> El {
        if self.on { self.moves(rows, el) } else { el }
    }

    /// A row on its way to its place.
    pub(super) fn ride(&self, i: usize, el: El) -> El {
        if self.hand || !self.on {
            return el;
        }
        let el = self.moves(i, el);
        if self.fresh.binary_search(&i).is_err() {
            return el;
        }
        self.inked(el)
    }

    /// The name over a row. A new one stands in its place at once, and shows when
    /// the rows that lay there have gone.
    pub(super) fn name(&self, i: usize, el: El) -> El {
        if let Ok(at) = self.headings.binary_search_by_key(&i, |&(row, _)| row) {
            return self.slide(self.headings[at].1, el);
        }
        if self.named(i) { self.inked(el) } else { el }
    }

    fn inked(&self, el: El) -> El {
        let ink = self.followers.live(&self.now(), |at| at[1]);
        el.live_opacity(&ink)
    }

    /// The songs that went from beside this row, on their way out.
    pub(super) fn gone(&self, s: &State, i: usize) -> Option<El> {
        let mut rows = self.gone.iter().filter(|gone| gone.row == i).peekable();
        rows.peek()?;
        // On a retune the two titles occupy the same line. Let the old
        // title fall behind faster, crossing the new one at 38% opacity.
        let tuning = self.tuning;
        let ink = self.followers.live(&self.now(), move |at| {
            let left = 1. - at[2];
            if tuning { left * left } else { left }
        });
        let rows = rows.map(|gone| {
            el().absolute(0., gone.y).w_full().child(match &gone.what {
                What::Song(track) => ghost(s, track, None),
                What::Name(why, from) => part(s, &why.name(s, from), None),
            })
        });
        Some(
            el().key("gone")
                .absolute(0., 0.)
                .w_full()
                .paint_order(-1)
                .inert()
                .a11y_hidden()
                .live_opacity(&ink)
                .children(rows),
        )
    }

    /// Whether a dragged song is over this row.
    pub(super) fn aims(&self, i: usize) -> bool {
        self.over == Some(i)
    }

    pub(super) fn landing(&self, i: usize) -> bool {
        self.landing.binary_search(&i).is_ok()
    }

    pub(super) fn backing(&self, s: &State, i: usize) -> El {
        // A cancelled drag can cross many rows. Only fade in the last gap.
        let [from, to] = self.way(i);
        let rows = ((from - to).abs() / ROW).max(1.);
        let ink = self.followers.live(&self.now(), move |at| {
            ((1. - at[0]) * rows / (1. - CLEAR)).clamp(0., 1.)
        });
        el().key(format!("queue-landing-{i}"))
            .absolute(0., 0.)
            .w_full()
            .h(ROW)
            .radius(crate::ui::tokens::radius::ROW)
            .fill(crate::frosted::lifted(s))
            .paint_order(-1)
            .live_opacity(&ink)
            .inert()
    }

    /// A row that gives way, or one that is dragged.
    pub(super) fn aside(&self, i: usize, el: El) -> El {
        if !self.hand {
            return el;
        }
        let held = self.dropped.is_none() && self.lifted.binary_search(&i).is_ok();
        self.moves(i, el.opacity(if held { 0. } else { 1. }))
    }
}

/// The dragged songs are over this row, or over none.
pub(super) fn aim(s: &mut State, over: Option<usize>) {
    let (Some(drag), Some(player)) = (&s.queue.dragging, &s.player) else {
        return;
    };
    let making = &mut s.queue.making;
    // The row it was dropped on is left only after that.
    if making.dropped.is_some() {
        return;
    }
    let moved = over.map(|at| Moved::over(drag.rows.clone(), drag.from, at));
    let heads = heads(player);
    making.hold(&heads);
    making.lifted.clone_from(&drag.rows);
    making.landing.clear();
    making.over = over;
    if let (Some(moved), Some(at)) = (moved, over) {
        making.go(moved.rows(), |i| {
            if drag.rows.binary_search(&i).is_ok() {
                // All picked songs land under the target's headings,
                // even when the move shifts those headings.
                top(&heads, at) - top(&heads, i) + (moved.place(i) as f32 - at as f32) * ROW
            } else {
                (moved.place(i) as f32 - i as f32) * ROW
            }
        });
        // Count only songs crossing this heading. The other songs stay on
        // their own side of it, even when the selection spans several parts.
        for (i, [_, to]) in &mut making.headings {
            let taken = drag.rows.partition_point(|row| row < i);
            let put = if at < *i { drag.rows.len() } else { 0 };
            *to = (put as f32 - taken as f32) * ROW;
        }
    } else {
        making.go(0..0, |_| 0.);
    }
}

/// Something from a page makes room for one row, including below the last song.
pub(super) fn open(s: &mut State, over: Option<usize>) {
    let Some(player) = &s.player else { return };
    // Where there are no rows, none can make room.
    let over = over.filter(|_| !player.upcoming.is_empty());
    let making = &mut s.queue.making;
    if making.dropped.is_some() || !making.lifted.is_empty() || making.over == over {
        return;
    }
    let (heads, rows) = (heads(player), player.upcoming.len());
    making.hold(&heads);
    making.over = over;
    let moved = over.map_or(0..0, |over| over..rows + 1);
    making.go(moved, |_| ROW);
    if let Some(at) = over {
        for (i, [_, to]) in &mut making.headings {
            // A new song belongs below Added by you, above the next part.
            if at < *i || at == *i && why(&player.queue, at) != Why::Added {
                *to = ROW;
            }
        }
    }
}

/// Start the return or the drop at the top of the preview in the window.
fn from_hand(s: &mut State, y: f32) {
    let heads = s.player.as_deref().map(heads).unwrap_or_default();
    let [at, _] = travel::below(s, y);
    let making = &mut s.queue.making;
    // From where they are to where they were going already.
    for i in 0..making.ways.len() {
        making.ways[i][0] = making.off(making.first + i);
    }
    making.start_headings();
    making.way = Swell::default();
    for &i in &making.lifted {
        let row = i.checked_sub(making.first);
        if let Some(way) = row.and_then(|i| making.ways.get_mut(i)) {
            way[0] = at - top(&heads, i);
        }
    }
}

pub(super) fn rest(s: &mut State, y: f32) {
    let Some(drag) = &s.queue.dragging else {
        return;
    };
    if s.queue.making.over.is_none() {
        return;
    }
    let top = y - drag.grab;
    from_hand(s, top);
    let making = &mut s.queue.making;
    making.landing = std::mem::take(&mut making.lifted);
    making.dropped = Some(s.queue.asked);
}

/// The drag is over, wherever that was.
pub(super) fn let_go(s: &mut State) {
    if s.queue.making.dropped.is_none()
        && s.queue.making.over.is_some()
        && let Some(top) = s.queue.dragging.as_ref().and_then(|drag| drag.top)
    {
        from_hand(s, top);
    }
    s.queue.making.release();
    s.queue.dragging = None;
}

pub(super) fn poll(s: &mut State, tx: &mut Tx, visible: bool) {
    let reduced = s.wheel.reduced.get();
    let making = &mut s.queue.making;
    let earlier = !s.queue.previous.tracks.is_empty();
    let added = earlier && !making.had_earlier;
    making.had_earlier = earlier;
    if added && visible && making.seen && !reduced && !making.hand {
        // The player can answer before the notification that the song started.
        // Begin at the height the surviving rows had on that very frame.
        if making.on && making.way.value() > 0. {
            making.go(0..0, |_| 0.);
        }
        for gone in &mut making.gone {
            gone.y -= EARLIER;
        }
        making.on = true;
        making.adding_earlier = true;
        making.ink = Swell::default();
    }
    making.seen = visible;
    if !making.on {
        return;
    }
    let tick: Tick = (&*tx).into();
    let travel = visible && !reduced;
    making.way.step(true, speed::MOVE, tick, travel);
    if making.tuning {
        // The space for a replacement is already there.
        making.ink.step(true, speed::MARK, tick, travel);
        making.out = making.ink;
    } else {
        let clear = making.way.value() >= CLEAR;
        making.ink.step(clear, speed::MARK, tick, visible);
        making.out.step(true, speed::TOUCH, tick, visible);
    }
    let new = making.adding_earlier || !making.fresh.is_empty() || !making.named.is_empty();
    let inking = new && making.ink.value() < 1.;
    let going = !making.gone.is_empty() && making.out.moving();
    let moving = making.way.moving() || inking || going;
    making.followers.at(&making.now());
    if moving {
        tx.wake_after(std::time::Duration::ZERO);
    } else if making.lifted.is_empty() && making.over.is_none() {
        // They stay in hand until the list has changed, and the room for as
        // long as something is over it.
        making.rest();
    }
}
