//! What a song's row, and a card, says of what plays: that it is starting, plays, is paused or
//! couldn't start. There is one sign for all of them. It answers a press in the next frame,
//! before the player does, and moves without another view.
use std::cell::Cell;
use std::collections::BTreeSet;
use std::f32::consts::TAU;
use std::rc::Rc;

use featherplay_controller::controller::{Action, PlayerState, QueueAction};
use featherplay_controller::place::Place;
use featherplay_core::model::{PlaylistId, Track, TrackId};
use featherplay_ytm::HomeItem;
use featherplay_ytm::convert::bare_playlist_id;
use rune::{Color, El, LineCap, Live, LiveShape, Shape, Tx, WakeKey, canvas_live, el, row};

use crate::State;
use crate::browse::rows;
use crate::ui::look::Look;
use crate::ui::motion::{Swell, Tick, speed};
use crate::ui::parts::{self, list::Now};
use crate::ui::tokens::Type;

/// Between two frames of the bars, and of the ring.
const BARS: f64 = 1. / 15.;
const RING: f64 = 1. / 60.;
/// A frame can come this much before its time.
const EARLY: f64 = 0.004;
/// Turns a second.
const TURNS: f64 = 1.1;
/// A song that takes longer than this to start says so in words too.
const LATE: f64 = 1.;
const WAKE: WakeKey = WakeKey::new(u64::from_be_bytes(*b"playmark"));
/// The side it is drawn for.
const SIDE: f32 = 40.;
const RADIUS: f32 = 11.5;
const LINE: f32 = 2.25;
/// Low, high and in between, so that they are never taken for the two of a pause.
const REST: [f32; 3] = [8., 19., 13.];
const PAUSE: f32 = 15.;

#[derive(Clone, Debug, PartialEq)]
enum Of {
    Song(TrackId),
    Place(Place),
}

/// What was pressed, until the player says how that went.
struct Asked {
    of: Vec<Of>,
    entry: Option<featherplay_ytm::EntryId>,
    /// The edit of the queue that starts it. None while its songs are being fetched, and
    /// what played before goes on.
    number: Option<u64>,
}

#[derive(Default)]
pub(crate) struct Playing {
    asked: Option<Asked>,
    /// A place whose songs didn't come.
    failed: Option<Place>,
    /// The song that was heard. Waiting in the middle of it is not a start.
    heard: Option<TrackId>,
    signs: Vec<Sign>,
}

struct Sign {
    /// When it began to start, and to sound. The next poll sets them.
    began: Option<f64>,
    sounded: Option<f64>,
    late: bool,
    on: Swell,
    ring: Swell,
    bars: Swell,
    /// Only the bars' own clock drives this spring, even while it settles.
    swing: Swell,
    pause: Swell,
    bang: Swell,
    words: Swell,
    /// The rows where it is to be seen, by their keys.
    shown: BTreeSet<String>,
    /// When it moves next, by itself.
    next: Option<f64>,
    drawn: Drawn,
    inks: [Color; 2],
    seen: Seen,
}

/// What the rows draw it from.
#[derive(Clone)]
pub(crate) struct Seen {
    pub now: Now,
    of: Of,
    /// What the second line tells, until it is gone from there again.
    says: Option<Now>,
    /// Include rows held just outside the viewport.
    mounted: Rc<Cell<usize>>,
    veil: Live<f32>,
    /// What the sign stands in for.
    rest: Live<f32>,
    /// What a press does.
    tool: Live<f32>,
    title: Live<Color>,
    by: Live<f32>,
    said: Live<f32>,
    /// On a cover, and on the page.
    white: LiveShape,
    accent: LiveShape,
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Drawn {
    on: f32,
    ring: f32,
    turn: f32,
    bang: f32,
    bars: [f32; 3],
    seen: f32,
    pause: f32,
    words: f32,
}

impl Of {
    fn is(&self, p: &PlayerState) -> bool {
        let Some(current) = &p.current else {
            return false;
        };
        match self {
            Self::Song(id) => current.id == *id || current.video_version() == Some(id),
            Self::Place(place) => {
                p.queue.playing_from.page.as_ref().map(bare).as_ref() == Some(place)
            }
        }
    }
}

/// The service writes the id of one list in two ways. Signs know the short one.
fn bare(place: &Place) -> Place {
    match place {
        Place::Playlist(id) => Place::Playlist(PlaylistId(bare_playlist_id(&id.0).to_owned())),
        place => place.clone(),
    }
}

fn now(s: &State, of: &Of) -> Now {
    if let Some(asked) = &s.playing.asked {
        if asked.of.contains(of) {
            return Now::Starting;
        }
        if asked.number.is_some() {
            return Now::No;
        }
    }
    if matches!((of, &s.playing.failed), (Of::Place(a), Some(b)) if a == b) {
        return Now::Failed;
    }
    let Some(p) = s.player.as_deref().filter(|p| of.is(p)) else {
        return Now::No;
    };
    let id = p.current.as_ref().map(|t| &t.id);
    if p.live().is_some_and(|state| state.stopped()) {
        Now::No
    } else if p.live().is_none() && p.playing && p.loading && s.playing.heard.as_ref() != id {
        Now::Starting
    } else if p.playing {
        Now::Playing
    } else if crate::controls::failed(s) {
        Now::Failed
    } else {
        Now::Paused
    }
}

/// A press goes out to the player.
pub(crate) fn asks(s: &mut State, action: &Action) {
    let Action::QueueFrom(edit, _, asked) = action else {
        return;
    };
    let (song, place, entry) = match edit {
        QueueAction::PlayFrom {
            tracks,
            start,
            from,
            ..
        } => (
            tracks.get(*start),
            &from.page,
            asked.playlist.get(*start).and_then(Option::as_ref),
        ),
        QueueAction::RadioFrom { page, start, from } => (page.tracks.get(*start), &from.page, None),
        QueueAction::Chapter(track, _) if s.current().is_some_and(|t| t.id == track.id) => return,
        QueueAction::Chapter(track, _) => (Some(track.as_ref()), &None, None),
        QueueAction::Replay(track) => (Some(track), &None, None),
        QueueAction::SkipTo(id) => {
            let Some(p) = s.player.as_deref() else { return };
            let song = p.upcoming.row(*id).and_then(|i| p.upcoming.get(i));
            (song, &p.queue.playing_from.page, p.queue.playlist.get(*id))
        }
        _ => return,
    };
    let Some(song) = song else { return };
    let mut of = vec![Of::Song(song.id.clone())];
    of.extend(place.as_ref().map(|place| Of::Place(bare(place))));
    s.playing.asked = Some(Asked {
        of,
        entry: entry.cloned(),
        number: Some(asked.number),
    });
    s.playing.failed = None;
    s.playing.heard = None;
    sync(s);
}

/// The songs of a place are fetched to be played.
pub(crate) fn fetches(s: &mut State, place: Place) {
    s.playing.asked = Some(Asked {
        of: vec![Of::Place(bare(&place))],
        entry: None,
        number: None,
    });
    s.playing.failed = None;
    sync(s);
}

/// They didn't come.
pub(crate) fn nothing_came(s: &mut State) {
    if let Some(asked) = s.playing.asked.take_if(|asked| asked.number.is_none())
        && let Some(Of::Place(place)) = asked.of.into_iter().next()
    {
        s.playing.failed = Some(place);
    }
    sync(s);
}

/// The press didn't get there.
pub(crate) fn forget(s: &mut State) {
    s.playing.asked = None;
    sync(s);
}

/// The player has another state, which the window took.
pub(crate) fn follow(s: &mut State) {
    if let Some(p) = s.player.as_deref() {
        let playing = &mut s.playing;
        let id = p.current.as_ref().map(|t| &t.id);
        // An older state can still be on its way when a song is pressed.
        playing.asked.take_if(|asked| {
            asked.number.is_some_and(|number| {
                p.queue.answered >= number
                    || (asked.entry.is_none() && asked.of.first().is_some_and(|of| of.is(p)))
            })
        });
        if playing.heard.as_ref() != id {
            playing.heard = None;
        }
        if playing.asked.is_none() && p.audible && !p.loading && playing.heard.is_none() {
            playing.heard = id.cloned();
        }
    }
    sync(s);
}

/// Every song and place that has something to say has its sign, and knows what. True when
/// one of them says something else.
fn sync(s: &mut State) -> bool {
    let playing = &s.playing;
    let mut more: Vec<Of> = Vec::new();
    let has = |of: &dyn Fn(&Of) -> bool| playing.signs.iter().any(|sign| of(&sign.seen.of));
    let place = |more: &mut Vec<Of>, place: Option<&Place>| {
        if let Some(place) = place.filter(|p| !has(&|of| matches!(of, Of::Place(i) if i == *p))) {
            more.push(Of::Place(place.clone()));
        }
    };
    if let Some(p) = s.player.as_deref()
        && let Some(song) = &p.current
    {
        if !has(&|of| matches!(of, Of::Song(id) if *id == song.id)) {
            more.push(Of::Song(song.id.clone()));
        }
        place(
            &mut more,
            p.queue.playing_from.page.as_ref().map(bare).as_ref(),
        );
    }
    place(&mut more, playing.failed.as_ref());
    let asked = playing.asked.iter().flat_map(|asked| &asked.of);
    more.extend(asked.filter(|asked| !has(&|of| of == *asked)).cloned());
    let looks = [s.look.ink, s.look.accent];
    for of in more {
        if now(s, &of) != Now::No && s.playing.signs.iter().all(|sign| sign.seen.of != of) {
            s.playing.signs.push(Sign::new(of, looks));
        }
    }
    let mut news = false;
    for i in 0..s.playing.signs.len() {
        let to = now(s, &s.playing.signs[i].seen.of);
        news |= s.playing.signs[i].turn(to, looks);
    }
    news
}

/// A song can be on a playlist twice. Only narrow the match when we know
/// which of this very list's entries was queued.
pub(crate) fn matches_entry(s: &State, index: usize) -> bool {
    let Some(list) = crate::browse::playlist(s) else {
        return true;
    };
    let (place, entry) =
        if let Some(asked) = s.playing.asked.as_ref().filter(|a| a.number.is_some()) {
            let place = asked.of.iter().find_map(|of| match of {
                Of::Place(place) => Some(place),
                _ => None,
            });
            (place, asked.entry.as_ref())
        } else if let Some(p) = s.player.as_deref() {
            (
                p.queue.playing_from.page.as_ref(),
                p.queue.current.and_then(|id| p.queue.playlist.get(id)),
            )
        } else {
            return true;
        };
    match (place, entry) {
        (Some(Place::Playlist(id)), Some(entry))
            if bare_playlist_id(&id.0) == bare_playlist_id(&list.summary.id.0) =>
        {
            list.entries.get(index).and_then(Option::as_ref) == Some(entry)
        }
        _ => true,
    }
}

/// What this song's row says, if anything.
pub(crate) fn song<'a>(s: &'a State, track: &Track) -> Option<&'a Seen> {
    let of = |id: &TrackId| {
        let mut signs = s.playing.signs.iter().map(|sign| &sign.seen);
        signs.find(|seen| matches!(&seen.of, Of::Song(of) if of == id))
    };
    of(&track.id).or_else(|| of(&s.current().filter(|_| rows::current(s, track))?.id))
}

/// The song of an entry of Up next that was pressed, until it is the one that plays. The
/// same song can be there again.
pub(crate) fn pressed<'a>(s: &'a State, track: &Track) -> Option<&'a Seen> {
    s.playing.asked.as_ref()?;
    song(s, track).filter(|seen| seen.now == Now::Starting)
}

/// What a card says: of its song, or of what was started from its page.
pub(crate) fn item<'a>(s: &'a State, item: &HomeItem) -> Option<&'a Seen> {
    if let HomeItem::Track(track) = item {
        return song(s, track);
    }
    let mut signs = s.playing.signs.iter().map(|sign| &sign.seen);
    signs.find(|seen| match (&seen.of, item) {
        (Of::Place(Place::Album(id)), HomeItem::Album(a)) => *id == a.id,
        (Of::Place(Place::Artist(id)), HomeItem::Artist(a)) => *id == a.id,
        (Of::Place(Place::Playlist(id)), HomeItem::Playlist(p)) => {
            id.0 == bare_playlist_id(&p.id.0)
        }
        _ => false,
    })
}

pub(crate) fn state(seen: Option<&Seen>) -> Now {
    seen.map_or(Now::No, |seen| seen.now)
}

/// The same for assistive technology, at the end of what a row or card is called.
pub(crate) fn tell(s: &State, label: &mut String, seen: Option<&Seen>) {
    let Some(seen) = seen else { return };
    let words = match (seen.now, &seen.of) {
        (Now::No, _) => return,
        (Now::Starting, _) =>
        /* tr */
        {
            "Starting"
        }
        (Now::Playing, _) =>
        /* tr */
        {
            "Playing"
        }
        (Now::Paused, _) =>
        /* tr */
        {
            "Paused"
        }
        (Now::Failed, Of::Song(_)) => "Couldn't play this song.",
        (Now::Failed, Of::Place(_)) => "Couldn't play this.",
    };
    label.push_str(" · ");
    label.push_str(&s.tr(words));
}

/// What its second line says in place of its own words, or nothing.
pub(crate) fn says(s: &State, seen: Option<&Seen>) -> String {
    match seen.and_then(|seen| seen.says) {
        Some(Now::Starting) => s.tr("Loading…"),
        Some(Now::Failed) => {
            let why = s.tr("Couldn't play this song.");
            format!("{why} {}", featherplay_core::tr!("short" => "Try again"))
        }
        _ => String::new(),
    }
}

/// What a press on its cover does.
pub(crate) fn press(s: &State, now: Now) -> String {
    s.tr(match now {
        Now::Starting | Now::Playing => "Pause",
        Now::Failed => "Try again",
        Now::No | Now::Paused => "Play",
    })
}

impl Sign {
    fn new(of: Of, [ink, _]: [Color; 2]) -> Self {
        Self {
            seen: Seen {
                now: Now::No,
                of,
                says: None,
                mounted: Rc::default(),
                veil: Live::new(0.),
                rest: Live::new(1.),
                tool: Live::new(1.),
                title: Live::new(ink),
                by: Live::new(1.),
                said: Live::new(0.),
                white: LiveShape::default(),
                accent: LiveShape::default(),
            },
            began: None,
            sounded: None,
            late: false,
            on: Swell::default(),
            ring: Swell::default(),
            bars: Swell::default(),
            swing: Swell::default(),
            pause: Swell::default(),
            bang: Swell::default(),
            words: Swell::default(),
            shown: BTreeSet::new(),
            next: None,
            drawn: Drawn::default(),
            inks: [ink; 2],
        }
    }

    fn turn(&mut self, to: Now, inks: [Color; 2]) -> bool {
        if self.seen.now == to {
            return false;
        }
        self.seen.now = to;
        (self.began, self.sounded) = (None, None);
        if to == Now::Starting {
            // The answer to a press is whole in the next frame.
            (self.on, self.ring) = (Swell::there(), Swell::there());
            let drawn = Drawn {
                on: 1.,
                ring: 1.,
                turn: 0.,
                ..self.drawn
            };
            self.show(drawn, inks);
        }
        self.late = to == Now::Failed;
        if self.late {
            self.seen.says = Some(to);
        }
        true
    }

    fn step(&mut self, tick: Tick, travel: bool) {
        let now = self.seen.now;
        let step = |swell: &mut Swell, on: bool| swell.step(on, speed::MARK, tick, travel);
        step(&mut self.on, now != Now::No);
        step(&mut self.ring, matches!(now, Now::Starting | Now::Failed));
        step(&mut self.bars, matches!(now, Now::Playing | Now::Paused));
        step(&mut self.pause, now == Now::Paused);
        step(&mut self.bang, now == Now::Failed);
        step(&mut self.words, self.late);
    }

    fn moving(&self) -> bool {
        let Self {
            on,
            ring,
            bars,
            pause,
            bang,
            words,
            ..
        } = self;
        [on, ring, bars, pause, bang, words]
            .iter()
            .any(|swell| swell.moving())
    }

    fn at(&self, clock: f64, moves: bool) -> Drawn {
        let mut bars = REST;
        if let Some(start) = self.sounded.filter(|_| self.swing.value() > 0.) {
            let since = (clock - start) as f32;
            for (i, bar) in bars.iter_mut().enumerate() {
                *bar += (swing(i, since) - *bar) * self.swing.value();
            }
        }
        let turn = match self.began.filter(|_| moves) {
            Some(began) => ((clock - began) * TURNS).fract() as f32,
            None => self.drawn.turn,
        };
        Drawn {
            on: self.on.value(),
            ring: self.ring.value(),
            turn,
            bang: self.bang.value(),
            bars,
            seen: self.bars.value(),
            pause: self.pause.value(),
            words: self.words.value(),
        }
    }

    fn show(&mut self, drawn: Drawn, inks: [Color; 2]) {
        if drawn == self.drawn && inks == self.inks {
            return;
        }
        (self.drawn, self.inks) = (drawn, inks);
        let [ink, accent] = inks;
        let seen = &self.seen;
        // A song that couldn't start isn't the one that plays.
        let own = (drawn.on - drawn.bang).clamp(0., 1.);
        seen.title.set(ink.mix(accent, own));
        seen.veil.set(drawn.on);
        seen.rest.set(1. - drawn.on);
        seen.tool.set((1. - drawn.ring + drawn.bang).clamp(0., 1.));
        seen.by.set((1. - 2. * drawn.words).max(0.));
        seen.said.set((2. * drawn.words - 1.).max(0.));
        seen.white.update(|shape| sign(shape, drawn, Color::WHITE));
        seen.accent.update(|shape| sign(shape, drawn, accent));
    }
}

/// How high a bar is at a time, when it moves.
fn swing(i: usize, at: f32) -> f32 {
    let (fast, slow) = ([8.1, 10.3, 6.9][i], [3.1, 2.3, 4.1][i]);
    let wave = 0.5 + 0.5 * (at * fast + 2. * i as f32).sin();
    7. + 12. * wave * (0.72 + 0.28 * (at * slow + i as f32).sin())
}

fn sign(shape: Shape, d: Drawn, ink: Color) -> Shape {
    let mut shape = shape.view_box(SIDE, SIDE);
    let mid = SIDE * 0.5;
    let point = |turn: f32| {
        let (sin, cos) = (turn * TAU).sin_cos();
        [mid + RADIUS * sin, mid - RADIUS * cos]
    };
    let arc = |from: f32, to: f32| {
        let ([ax, ay], [bx, by]) = (point(from), point(to));
        format!("M{ax} {ay}A{RADIUS} {RADIUS} 0 0 1 {bx} {by}")
    };
    if d.ring > 0. {
        let round = arc(0., 0.5) + &arc(0.5, 1.);
        shape = shape.stroke_svg(&round, LINE, LineCap::Butt, ink.alpha(0.3 * d.ring));
        let part = d.ring * (1. - d.bang);
        if part > 0. {
            let (arc, part) = (arc(d.turn, d.turn + 0.28), ink.alpha(part));
            shape = shape.stroke_svg(&arc, LINE, LineCap::Round, part);
        }
    }
    if d.bang > 0. {
        for [from, to] in [[14.2, 21.4], [25.6, 25.7]] {
            let ink = ink.alpha(d.bang);
            shape = shape.segment([mid, from], [mid, to], 2.5, LineCap::Round, ink);
        }
    }
    if d.seen > 0. {
        let wide = 3.5 + 0.5 * d.pause;
        let apart = 6. - 1.8 * d.pause;
        for (i, bar) in d.bars.into_iter().enumerate() {
            // The one in the middle goes, and the outer two are the pause.
            let (to, left) = if i == 1 {
                (0., 1. - d.pause)
            } else {
                (PAUSE, 1.)
            };
            if left <= 0. {
                continue;
            }
            let high = (bar + (to - bar) * d.pause) * d.seen;
            let half = ((high - wide) * 0.5).max(0.01);
            let x = mid + (i as f32 - 1.) * apart;
            let ink = ink.alpha((1.4 * d.seen).min(1.) * left);
            let ends = [[x, mid - half], [x, mid + half]];
            shape = shape.segment(ends[0], ends[1], wide, LineCap::Round, ink);
        }
    }
    shape
}

/// True when a view has to say more or less than the last one.
pub(crate) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let fetched = |asked: &Asked| asked.number.is_none();
    if s.playing.asked.as_ref().is_some_and(fetched) && !crate::quick::fetches(s) {
        // Another press came before the songs of a place did.
        s.playing.asked = None;
    }
    let mut dirty = sync(s);
    let looks = [s.look.ink, s.look.accent];
    let clock = tx.clock();
    let visible = !s.hidden && tx.window_visible();
    let moves = !s.wheel.reduced.get();
    let tick: Tick = (&*tx).into();
    let mut soon = false;
    let mut wake: Option<f64> = None;
    let mut wakes = |at: f64| wake = Some(wake.map_or(at, |wake| wake.min(at)));
    for sign in &mut s.playing.signs {
        // One that no row shows arrives without a frame of its own.
        let seen = visible && !sign.shown.is_empty();
        match sign.seen.now {
            Now::Starting => {
                let began = *sign.began.get_or_insert(clock);
                let due = if moves { began + LATE } else { began };
                if !sign.late && clock >= due {
                    sign.late = true;
                    sign.seen.says = Some(Now::Starting);
                    dirty |= seen;
                } else if !sign.late && seen {
                    wakes(due);
                }
            }
            Now::Playing => {
                sign.sounded.get_or_insert(clock);
            }
            _ => {}
        }
        sign.step(tick, seen && moves);
        let playing = sign.seen.now == Now::Playing && seen && moves;
        sign.swing
            .step(playing && s.desktop.focused, speed::EXPAND, tick, playing);
        if !sign.late && sign.seen.says.is_some() && !sign.words.moving() {
            sign.seen.says = None;
            dirty |= seen;
        }
        let every = match sign.seen.now {
            Now::Starting => Some(RING),
            Now::Playing if sign.swing.open() || sign.swing.moving() => Some(BARS),
            _ => None,
        };
        let mut drawn = sign.at(clock, moves);
        if let Some(every) = every.filter(|_| seen && moves) {
            let next = sign.next.get_or_insert(clock);
            if clock + EARLY >= *next {
                *next = clock + every;
            } else {
                (drawn.turn, drawn.bars) = (sign.drawn.turn, sign.drawn.bars);
            }
            wakes(*next);
        } else {
            sign.next = None;
        }
        sign.show(drawn, looks);
        soon |= seen && sign.moving();
    }
    s.playing.signs.retain(|sign| {
        let keep =
            sign.seen.now != Now::No || sign.moving() || (!visible && !sign.shown.is_empty());
        // The view of the new song can already have removed the last row
        // using this sign. In that case there is nothing left to rebuild.
        if !keep {
            dirty |= sign.seen.mounted.get() != 0 || !sign.shown.is_empty();
        }
        keep
    });
    if soon {
        tx.wake_after(std::time::Duration::ZERO);
    }
    match wake {
        Some(at) => tx.wake_at_key(WAKE, at),
        None => tx.cancel_wake(WAKE),
    }
    dirty
}

impl Seen {
    /// One at rest, which nothing moves.
    #[cfg(feature = "probe")]
    pub(crate) fn still(look: &Look, now: Now) -> Self {
        let mut sign = Sign::new(Of::Place(Place::History), [look.ink; 2]);
        sign.turn(now, [look.ink, look.accent]);
        sign.step(Tick::NONE, false);
        sign.show(sign.at(0., false), [look.ink, look.accent]);
        sign.seen
    }

    /// `at` is the key of the row or card.
    fn canvas(&self, at: &str, shape: &LiveShape, side: f32) -> El {
        // It never becomes another's, or another row's.
        let key = match &self.of {
            Of::Song(id) => format!("sign-{}-{at}", id.0),
            Of::Place(place) => format!("sign-{place:?}-{at}"),
        };
        let tells = |at: &str| {
            let (of, at) = (self.of.clone(), at.to_owned());
            move |s: &mut State, shown: bool, tx: &mut Tx| {
                if let Some(sign) = s.playing.signs.iter_mut().find(|sign| sign.seen.of == of) {
                    // The same song can be in several rows.
                    if shown {
                        sign.shown.insert(at.clone());
                    } else {
                        sign.shown.remove(&at);
                    }
                }
                tx.live_only();
                tx.request_poll();
            }
        };
        // What is taken away doesn't say that it left the screen.
        let gone = tells(at);
        let mounted = self.mounted.clone();
        let unmounted = self.mounted.clone();
        canvas_live(shape)
            .key(key)
            .size(side, side)
            .on_visible(tells(at))
            .on_mount(move |_: &mut State, tx: &mut Tx| {
                mounted.set(mounted.get() + 1);
                tx.live_only();
            })
            .on_unmount(move |s: &mut State, tx: &mut Tx| {
                unmounted.set(unmounted.get().saturating_sub(1));
                gone(s, false, tx);
            })
            .inert()
            .a11y_hidden()
    }

    /// Under the pointer it leaves its place to what a press does. The ring stays.
    fn leaves(&self, el: El) -> El {
        if self.now == Now::Starting {
            el
        } else {
            el.group_opacity(1., 0.)
        }
    }

    /// Over a cover with these corners. `tool` is whether a press there does something else
    /// than on the row, and says so.
    pub(crate) fn over(&self, at: &str, look: &Look, side: f32, corner: f32, tool: bool) -> El {
        let dark = if look.edge.is_some() { 1. } else { 0.72 };
        let sign = self.canvas(at, &self.white, side);
        let sign = if tool { self.leaves(sign) } else { sign };
        el().key("sign")
            .absolute(0., 0.)
            .size(side, side)
            .radius(corner)
            .fill(Color::BLACK.alpha(dark))
            .inert()
            .child(sign)
            .live_opacity(&self.veil)
    }

    /// On a card, in the place of its Play button.
    pub(crate) fn round(&self, at: &str, side: f32) -> El {
        let dark = if self.covers() { 1. } else { 0.9 };
        let round = el()
            .size(side, side)
            .radius(side * 0.5)
            .fill(parts::list::black().alpha(dark))
            .inert()
            .child(self.canvas(at, &self.white, side))
            .live_opacity(&self.veil);
        self.leaves(el().size(side, side).child(round))
    }

    /// Whether it lies over that button, or under it.
    pub(crate) fn covers(&self) -> bool {
        self.now == Now::Starting
    }

    /// On the page itself, in the place of a number.
    pub(crate) fn plain(&self, at: &str, side: f32) -> El {
        let sign = self.leaves(self.canvas(at, &self.accent, side));
        el().absolute(0., 0.).size(side, side).inert().child(sign)
    }

    /// What it stands in for.
    pub(crate) fn beneath(&self, el: El) -> El {
        row().child(el).live_opacity(&self.rest)
    }

    /// What a press does, which comes with the pointer once the ring is gone.
    pub(crate) fn tool(&self, side: f32, tool: El) -> El {
        el().absolute(0., 0.)
            .size(side, side)
            .child(tool)
            .live_opacity(&self.tool)
    }

    pub(crate) fn title(&self, title: El) -> El {
        title.live_text_color(&self.title)
    }

    /// The second line, which says what the sign can't: that it takes long, or failed.
    pub(crate) fn second(&self, look: &Look, said: &str, by: El) -> El {
        if said.is_empty() {
            return by;
        }
        let words = parts::say(said, Type::SecondLine, look.ink)
            .absolute(0., 0.)
            .w_full()
            .help_when_truncated(said)
            .a11y_hidden();
        el().w_full()
            .child(by.live_opacity(&self.by))
            .child(words.live_opacity(&self.said))
    }
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use featherplay_controller::controller::UiEvent;
    use rune::{Env, Runtime, tooling::HeadlessScopeGuard};

    use super::*;

    type Window = Runtime<State>;

    fn song_at(rt: &Window, i: usize) -> Track {
        rt.state.browse_song(0, i).expect("a song").clone()
    }

    fn says(rt: &Window, i: usize) -> Now {
        state(song(&rt.state, &song_at(rt, i)))
    }

    fn sign_of(rt: &Window, i: usize) -> Option<&Sign> {
        let of = Of::Song(song_at(rt, i).id);
        let mut signs = rt.state.playing.signs.iter();
        signs.find(|sign| sign.seen.of == of)
    }

    fn drawn(rt: &Window, i: usize) -> Drawn {
        sign_of(rt, i).map(|sign| sign.drawn).unwrap_or_default()
    }

    fn tells(rt: &Window, words: &str) -> bool {
        let all = rt.elements();
        all.iter().any(|e| e.text.as_deref() == Some(words))
    }

    fn player(rt: &mut Window, i: usize, change: impl FnOnce(&mut PlayerState)) {
        let mut player = rt.state.player.clone().unwrap();
        player.current = Some(song_at(rt, i));
        player.queue.answered = rt.state.queue.asked;
        (player.playing, player.loading, player.audible) = (true, false, true);
        change(&mut player);
        rt.update(|s, _| s.event(UiEvent::Player(player)));
    }

    fn frames(rt: &mut Window, seconds: f64) {
        for _ in 0..(seconds * 60.).round() as usize {
            rt.frame(1. / 60.);
        }
    }

    #[test]
    fn a_row_says_that_its_song_starts_plays_rests_and_could_not() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("playlist", true).unwrap();
        s.settings.queue_open = false;
        let mut rt = crate::shell::app(s).headless_runtime((1280., 800.), Env::new(true, 1.));
        rt.frame(0.);
        let actions = rt.state.transport.capture_actions();
        player(&mut rt, 0, |_| {});
        frames(&mut rt, 3.);
        assert_eq!((says(&rt, 0), drawn(&rt, 0).bars), (Now::Playing, REST));

        // The answer is there in the first frame, before the player has said anything.
        rt.click("browse-track-0-1");
        rt.frame(1. / 60.);
        assert_eq!([says(&rt, 0), says(&rt, 1)], [Now::No, Now::Starting]);
        let at = drawn(&rt, 1);
        assert_eq!((at.on, at.ring), (1., 1.));
        frames(&mut rt, 0.2);
        assert_ne!(drawn(&rt, 1).turn, at.turn);
        assert_eq!(drawn(&rt, 0).on, 0.);

        // It goes on while the song loads, and says so in words after a second.
        player(&mut rt, 1, |p| (p.loading, p.audible) = (true, false));
        assert!(!tells(&rt, "Loading…"));
        frames(&mut rt, 1.);
        assert_eq!(says(&rt, 1), Now::Starting);
        assert!(tells(&rt, "Loading…"));

        // The bars move as long as this is the window in use.
        rt.window_focus(true);
        rt.pointer_move(4., 400.);
        player(&mut rt, 1, |_| {});
        rt.frame(0.);
        rt.frame(10.);
        frames(&mut rt, 0.3);
        assert_eq!(says(&rt, 1), Now::Playing);
        let bars = drawn(&rt, 1).bars;
        frames(&mut rt, 0.1);
        assert_ne!(drawn(&rt, 1).bars, bars);
        rt.window_focus(false);
        frames(&mut rt, 0.1);
        assert_ne!(drawn(&rt, 1).bars, REST);
        frames(&mut rt, 0.8);
        assert_eq!(drawn(&rt, 1).bars, REST);
        let sign = sign_of(&rt, 1).unwrap();
        assert!(!sign.shown.is_empty(), "no row counts it");
        assert!(sign.next.is_none() && !sign.moving());
        rt.window_focus(true);
        frames(&mut rt, 0.3);
        assert_ne!(drawn(&rt, 1).bars, REST);

        // Waiting in the middle of it is not another start.
        player(&mut rt, 1, |p| p.loading = true);
        assert_eq!(says(&rt, 1), Now::Playing);
        player(&mut rt, 1, |p| (p.playing, p.audible) = (false, false));
        frames(&mut rt, 0.3);
        assert_eq!((says(&rt, 1), drawn(&rt, 1).pause), (Now::Paused, 1.));

        rt.click("browse-track-0-0");
        player(&mut rt, 0, |p| (p.loading, p.audible) = (true, false));
        player(&mut rt, 0, |p| (p.playing, p.audible) = (false, false));
        rt.update(|s, _| {
            s.event(UiEvent::Stopped {
                text: "Playback stopped.",
                help: None,
                network_song: None,
            });
        });
        frames(&mut rt, 0.3);
        assert_eq!((says(&rt, 0), drawn(&rt, 0).bang), (Now::Failed, 1.));

        // Nothing keeps it going on a page that shows no row of it.
        rt.click("browse-track-0-1");
        rt.pointer_move(4., 400.);
        frames(&mut rt, 0.2);
        let sign = sign_of(&rt, 1).unwrap();
        assert!(!sign.shown.is_empty());
        let of = sign.seen.of.clone();
        rt.update(|s, _| s.navigate(crate::Page::Settings));
        frames(&mut rt, 0.5);
        let mut signs = rt.state.playing.signs.iter();
        let sign = signs.find(|sign| sign.seen.of == of).unwrap();
        assert_eq!(sign.seen.now, Now::Starting);
        assert!(sign.shown.is_empty() && sign.next.is_none());
        drop(actions);
    }

    #[test]
    fn on_home_the_sign_of_what_plays_stays_under_the_pointer() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("home", true).unwrap();
        s.settings.queue_open = false;
        // High enough for the shelves of songs, which start below the cards.
        let mut rt = crate::shell::app(s).headless_runtime((1280., 2400.), Env::new(true, 1.));
        rt.frame(0.);
        let track = (0..8).find_map(|shelf| rt.state.home_song(shelf, 0).cloned());
        let track = track.expect("a song on Home");
        let mark = format!("sign-{}-", track.id.0);
        let play = |rt: &mut Window, playing: bool| {
            let mut player = rt.state.player.clone().unwrap();
            player.current = Some(track.clone());
            player.queue.answered = rt.state.queue.asked;
            (player.playing, player.loading, player.audible) = (playing, false, playing);
            rt.update(|s, _| s.event(UiEvent::Player(player)));
            frames(rt, 0.5);
        };
        let seen = |rt: &Window| {
            let all = rt.elements();
            let is = |key: &Option<String>| key.as_ref().is_some_and(|k| k.starts_with(&mark));
            let sign = all.iter().find(|e| is(&e.key)).expect("its sign");
            let [x, y, w, h] = sign.rect;
            ((x + w * 0.5, y + h * 0.5), sign.opacity)
        };
        play(&mut rt, true);
        let ((x, y), rests) = seen(&rt);
        assert!(y < 2200., "the bar covers it at {y}");
        rt.pointer_move(x, y);
        frames(&mut rt, 0.5);
        assert_eq!((rests, seen(&rt).1), (1., 1.), "at {x} {y}");

        // Paused, it leaves its place to what a press does.
        rt.pointer_move(4., 400.);
        play(&mut rt, false);
        rt.pointer_move(x, y);
        frames(&mut rt, 0.5);
        assert_eq!(seen(&rt).1, 0., "at {x} {y}");
    }

    #[test]
    fn a_place_says_that_its_songs_are_fetched_and_what_played_goes_on() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("playlist", true).unwrap();
        s.settings.queue_open = false;
        let mut rt = crate::shell::app(s).headless_runtime((1280., 800.), Env::new(true, 1.));
        rt.frame(0.);
        player(&mut rt, 0, |_| {});
        let place = Place::Album(featherplay_core::model::AlbumId("not-there".into()));
        let of = Of::Place(place.clone());
        rt.update(|s, _| crate::quick::play_place(s, place, false));
        assert_eq!(now(&rt.state, &of), Now::Starting);
        assert_eq!(says(&rt, 0), Now::Playing);
        rt.update(|s, _| nothing_came(s));
        assert_eq!(now(&rt.state, &of), Now::Failed);
        assert_eq!(says(&rt, 0), Now::Playing);
    }
}
