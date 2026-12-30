//! The line under the song's name in a wide bar: the artist, and after them
//! what the bar has to say. The artist is cut first, then the last words go.
//! A word that comes or goes moves what stands after it.

use std::cell::Cell;

use featherplay_core::model::TrackId;
use rune::{El, Tx, el};

use super::bar::{Places, TITLE_PAD, credit};
use super::words::{self, Trouble, Word};
use super::{Moves, artists};
use crate::State;
use crate::ui::motion::{Swell, Tick, answers, speed};
use crate::ui::parts::{self, Inks};
use crate::ui::size::Class;
use crate::ui::tokens::Type;

/// A dot between two of them, with the room on either side of it.
const DOT: f32 = 13.;
/// What stays of an artist before a word goes, and of a word that is cut.
const LEAST: f32 = 40.;
const CUT: f32 = 60.;
/// A word comes from this much closer to the artist.
const FROM: f32 = 8.;

/// All that the line depends on.
#[derive(Clone, Default, PartialEq)]
struct Told {
    window: f32,
    song: Option<TrackId>,
    by: String,
    trouble: Option<Trouble>,
    words: Vec<Word>,
}

impl Told {
    fn new(s: &State, window: f32) -> Self {
        let class = Class::of(window);
        Self {
            window,
            song: s.current().map(|t| t.id.clone()),
            by: s.current().map(artists).unwrap_or_default(),
            trouble: words::trouble(s),
            words: words::words(s, class),
        }
    }
}

/// Where everything in it stands, from the left end of the name.
#[derive(Clone, Default)]
pub(super) struct Line {
    told: Told,
    /// How long the artist is, or what went wrong with the song.
    lead: f32,
    /// The left end and the length of each word that has room.
    spots: Vec<(f32, f32)>,
}

impl Line {
    pub(super) fn new(s: &State, p: &Places) -> Self {
        Self::of(s, Told::new(s, p.window), p.name)
    }

    fn of(s: &State, told: Told, room: f32) -> Self {
        let mut spots = Vec::new();
        let narrow = Class::of(told.window) == Class::Narrow;
        if let Some(trouble) = told.trouble {
            // Let the action use the title's end padding without moving Like.
            let limit = if narrow { room } else { room + TITLE_PAD };
            let lead = words::failure_width(s, trouble, room).min(limit);
            return Self { told, lead, spots };
        }
        // A status in place of the artist can take the whole second line.
        if narrow && let Some(word) = told.words.iter().find(|word| word.loud) {
            let lead = wide(&word.text, Type::Time).min(room);
            return Self { told, lead, spots };
        }
        let by = s.current().map_or(0., |track| {
            super::artist_width(track, &told.by, Type::SecondLine.style())
        });
        if narrow {
            let lead = by.min(room);
            return Self { told, lead, spots };
        }
        let mut left = room - by.min(LEAST);
        for word in &told.words {
            let long = wide(&word.text, Type::Button);
            let most = left - DOT;
            // A word that is cut is the only one, and a figure is never cut.
            let cut = spots.is_empty() && most >= CUT && word.may_be_cut();
            if long > most && !cut {
                break;
            }
            let long = long.min(most);
            spots.push((0., long));
            left -= DOT + long;
        }
        let lead = by.min(by.min(LEAST) + left);
        let mut x = lead;
        for (at, long) in &mut spots {
            x += if x > 0. { DOT } else { 0. };
            *at = x;
            x += *long;
        }
        Self { told, lead, spots }
    }

    pub(super) fn end(&self) -> f32 {
        self.spots.last().map_or(self.lead, |(x, long)| x + long)
    }

    pub(super) fn artists(&self) -> &str {
        &self.told.by
    }

    /// What stands in the artist's place and what only More tells.
    pub(super) fn view(&self, s: &State, inks: Inks, p: &Places) -> (Option<El>, Vec<&str>) {
        let words = &self.told.words;
        let mut loud = None;
        let narrow = p.class == Class::Narrow;
        let under = if !narrow {
            beside(s, inks, p, self)
        } else if let Some(trouble) = self.told.trouble {
            let failure = words::failure(s, inks, trouble, p, self.lead).key("bar-trouble");
            Some(answers(failure, s.wheel.reduced.get()))
        } else {
            loud = words.iter().position(|w| w.loud);
            loud.map(|i| words::draw(s, inks, &words[i], p).w(self.lead))
        };
        let hidden = words.iter().enumerate().filter(|(i, word)| {
            if narrow {
                return Some(*i) != loud
                    || (self.lead == p.name && wide(&word.text, Type::Time) > self.lead);
            }
            let shown = self.spots.get(*i).map_or(0., |spot| spot.1);
            shown < wide(&word.text, Type::Button)
        });
        (under, hidden.map(|(_, word)| word.text.as_str()).collect())
    }

    fn shown(&self) -> impl Iterator<Item = (&Word, (f32, f32))> {
        self.told.words.iter().zip(self.spots.iter().copied())
    }
}

/// How long a text is.
pub(super) fn wide(text: &str, style: Type) -> f32 {
    let (wide, _) = rune::text::measure(text, &[], style.style(), None);
    wide.ceil()
}

/// A word as it was last drawn.
struct Was {
    word: Word,
    x: f32,
    long: f32,
    ink: f32,
}

/// The line on its way from what it was.
pub(super) struct Way {
    to: Line,
    /// The bar already laid out this line at a new width.
    resized: Cell<Option<Line>>,
    from: Vec<Was>,
    /// The artist's previous length.
    lead: f32,
    /// First what goes is gone, then the rest moves and what is new comes.
    gone: Swell,
    came: Swell,
}

impl Default for Way {
    fn default() -> Self {
        Self {
            to: Line::default(),
            resized: Cell::default(),
            from: Vec::new(),
            lead: 0.,
            gone: Swell::there(),
            came: Swell::there(),
        }
    }
}

/// How clear a new word is this far on its way.
fn comes(came: f32) -> f32 {
    ((came - 0.35) / 0.65).clamp(0., 1.)
}

fn between(from: f32, to: f32, at: f32) -> f32 {
    from + (to - from) * at
}

impl Way {
    pub(super) fn drew(&self, line: Line) {
        let resized = line.told.window != self.to.told.window;
        self.resized.set(resized.then_some(line));
    }

    pub(super) fn at(&self) -> [f32; 2] {
        [self.gone.value(), self.came.value()]
    }

    pub(super) fn moving(&self) -> bool {
        self.gone.moving() || self.came.moving()
    }

    /// Where a word was, unless it is new.
    fn was(&self, word: &Word) -> Option<&Was> {
        self.from.iter().find(|was| was.word.same(word))
    }

    fn leaves(&self) -> impl Iterator<Item = &Was> {
        let stays = |was: &Was| self.to.shown().any(|(word, _)| was.word.same(word));
        self.from.iter().filter(move |was| !stays(was))
    }

    fn go(&mut self, to: Line) {
        let [gone, came] = self.at();
        let mut from: Vec<_> = self
            .to
            .shown()
            .map(|(word, (x, long))| {
                let (from, ink) = match self.was(word) {
                    Some(was) => (was.x, between(was.ink, 1., came)),
                    None => (x - FROM, comes(came)),
                };
                Was {
                    word: word.clone(),
                    x: between(from, x, came),
                    long,
                    ink,
                }
            })
            .collect();
        from.extend(self.leaves().map(|was| Was {
            word: was.word.clone(),
            ink: was.ink * (1. - gone),
            ..*was
        }));
        from.retain(|was| was.ink > 0.05);
        self.lead = self.to.lead;
        self.from = from;
        self.to = to;
        let waits = self.leaves().next().is_some() || self.to.lead < self.lead;
        self.gone = if waits {
            Swell::default()
        } else {
            Swell::there()
        };
        self.came = Swell::default();
    }

    fn rest(&mut self) {
        self.from.clear();
        (self.gone, self.came) = (Swell::there(), Swell::there());
    }

    fn step(&mut self, tick: Tick) {
        self.gone.step(true, speed::TOUCH, tick, true);
        let clear = self.gone.value() > 0.9;
        self.came.step(clear, speed::MOVE, tick, true);
    }
}

/// True when the bar has to be built again.
pub(super) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let window = s.controls.window.get();
    let told = Told::new(s, window);
    let way = &s.controls.beside;
    // A resize never moves the words separately. Reuse that drawing unless
    // the song or one of its messages has changed since the view.
    if let Some(line) = way.resized.take().filter(|line| line.told == told) {
        let way = &mut s.controls.beside;
        way.to = line;
        way.rest();
        return false;
    }
    let travels = super::visible(s) && !s.wheel.reduced.get();
    if told == way.to.told {
        if !way.moving() {
            return false;
        }
        let way = &mut s.controls.beside;
        if travels {
            way.step((&*tx).into());
        }
        if travels && way.moving() {
            return false;
        }
        way.rest();
        return true;
    }
    let old = &way.to.told;
    // Another song has its own words, and a window that is pulled moves all.
    let same = told.song == old.song && told.window == old.window && told.trouble == old.trouble;
    let class = Class::of(window);
    let to = Line::of(s, told, Places::new(window).name);
    let way = &mut s.controls.beside;
    if same && travels && class != Class::Narrow {
        way.go(to);
        way.step((&*tx).into());
    } else {
        way.to = to;
        way.rest();
    }
    true
}

/// Only what the last poll has set off moves.
fn on_way<'a>(s: &'a State, line: &Line) -> Option<&'a Way> {
    let way = &s.controls.beside;
    (way.moving() && way.to.told == line.told).then_some(way)
}

fn beside(s: &State, inks: Inks, p: &Places, line: &Line) -> Option<El> {
    let track = s.current()?;
    let base = el().key("bar-beside").size(line.end(), 24.);
    if let Some(trouble) = line.told.trouble {
        let failure = words::failure(s, inks, trouble, p, line.lead).w(line.lead);
        let failure = answers(failure.key("bar-trouble"), s.wheel.reduced.get());
        return Some(base.child(failure));
    }
    let way = on_way(s, line);
    let ink = |el: El, ink: fn([f32; 2]) -> f32| {
        el.live_opacity(&s.controls.live(move |m: &Moves| ink(m.beside)))
    };
    let mut lead = credit(s, inks, track, line.lead, true);
    let mut old = None;
    if let Some(way) = way.filter(|way| way.lead != line.lead) {
        let ghost = credit(s, inks, track, way.lead, false)
            .absolute(0., 0.)
            .inert()
            .a11y_hidden();
        // The two lie on each other, and one of them is always all there.
        old = Some(if way.lead > line.lead {
            ink(ghost, |[gone, _]| 1. - gone)
        } else {
            lead = ink(lead, |[_, came]| (2. * came).min(1.));
            ink(ghost, |[_, came]| (2. - 2. * came).min(1.))
        });
    }
    let mut base = base.children(old).child(lead.absolute(0., 0.));
    let dot = |x: f32| {
        let dot = el().absolute(5. - DOT, 9.).size(3., 3.).radius(1.5);
        (x > 0.).then(|| dot.fill(inks.ink2).inert().a11y_hidden())
    };
    for (word, (x, long)) in line.shown() {
        let mut place = el()
            .absolute(x, 0.)
            .size(long, 24.)
            .children(dot(x))
            .child(words::draw(s, inks, word, p).w(long));
        if let Some(way) = way {
            let (by, least) = match way.was(word) {
                Some(was) => (was.x - x, Some(was.ink)),
                None => (-FROM, None),
            };
            let at = s.controls.live(move |m| [by * (1. - m.beside[1]), 0.]);
            let ink = s.controls.live(move |m| match least {
                Some(least) => between(least, 1., m.beside[1]),
                None => comes(m.beside[1]),
            });
            place = place.live_offset(&at).live_opacity(&ink);
        }
        base = base.child(place);
    }
    for was in way.iter().flat_map(|way| way.leaves()) {
        let ink = was.ink;
        let gone = s.controls.live(move |m| ink * (1. - m.beside[0]));
        let colour = if was.word.opens() {
            inks.ink
        } else {
            inks.ink2
        };
        base = base.child(
            el().absolute(was.x, 0.)
                .size(was.long, 24.)
                .children(dot(was.x))
                .child(
                    parts::say(&was.word.text, Type::Button, colour)
                        .pt(1.)
                        .w(was.long),
                )
                .inert()
                .a11y_hidden()
                .live_opacity(&gone),
        );
    }
    Some(base)
}
