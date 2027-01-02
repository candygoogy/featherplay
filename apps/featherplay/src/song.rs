//! The song on the whole window: its cover, its title and its words on the
//! cover's own colours. `measure` says where each part stands, `ground` what
//! it stands on, and `lyrics` has the words. Up next beside it is `stage`'s.
use std::cell::Cell;
use std::sync::Arc;

use featherplay_controller::place;
use featherplay_core::model::{ArtistId, Track, VideoType};
use featherplay_core::text::plain;
use rune::{Color, Cx, El, Family, RenderTier, RetainedRegion, TextStyle, Tx, col, el, row, text};

use crate::controls::{self, Tones, Way, artists};
use crate::lyrics::page::{Inks, Over};
use crate::scene::{At, Frame, smooth};
use crate::ui::light::Change;
use crate::ui::motion::{self, Motion};
use crate::ui::parts::button::{self, On, Spot, round};
use crate::ui::parts::pop::Aimed as _;
use crate::ui::parts::{self, Glyph, Say};
use crate::ui::{self, Theme, tokens};
use crate::{State, art, browse, chrome, lyrics, menus};

pub(crate) mod ground;
pub(crate) mod measure;

use ground::{Ground, Light, Spread, Turn};
use measure::{ABOVE, BUTTONS, Look, Measures, Room};

/// What the ground was made from.
#[derive(Clone, PartialEq)]
struct Made {
    sleeve: Option<Arc<str>>,
    theme: [Color; 3],
    kind: [bool; 4],
}

#[derive(Default)]
pub(crate) struct Song {
    /// On Cover the record and these two buttons keep their places while
    /// the album and lyrics lookups finish.
    credit: RetainedRegion,
    lyrics: RetainedRegion,
    pub(crate) bar_lyrics: RetainedRegion,
    pub(crate) in_place: bool,
    new_credit: bool,
    new_lyrics: bool,
    made: Option<Made>,
    /// Those were made before their cover was here.
    blind: bool,
    light: Light,
    inks: Option<Inks>,
    /// The player bar's ground while it lies on the page, and as it is shown.
    bar: Option<Color>,
    tone: Option<Tones>,
    /// The colour of the light behind the sound in full screen.
    glow: Option<Color>,
    /// Where this song's colours set off, and the bar's own tone then.
    turn: Option<([f32; 2], Option<Tones>)>,
    turns: bool,
    /// Whether the page was there at the last poll.
    there: bool,
    /// The tones of the place in it that the cover has left.
    place: Option<[Color; 2]>,
    /// The window as the last view had it, and whether a graphics card draws it.
    pub(crate) window: Cell<[f32; 2]>,
    full: Cell<bool>,
    resized: Cell<bool>,
    graphics: Cell<bool>,
}

/// A drag checks drops against the indices of the last paint. Leave any
/// rebuild to the normal input path until the queued drop has run.
pub(crate) fn fixed_cover(s: &State) -> bool {
    s.page == crate::Page::NowPlaying
        && !s.hidden
        && !s.art.unseen
        && !s.scene.words().moving()
        && !s.scene.words().open()
        && Arc::strong_count(&s.press.payload) == 1
}

impl Song {
    pub(crate) fn credit_arrived(&mut self) {
        if self.credit.is_mounted() {
            self.in_place = true;
            self.new_credit = true;
        }
    }

    pub(crate) fn lyrics_arrived(&mut self) {
        if self.lyrics.is_mounted() && self.bar_lyrics.is_mounted() {
            self.in_place = true;
            self.new_lyrics = true;
        }
    }

    /// Collect all replies from this poll in the same animated commit.
    pub(crate) fn refresh(&mut self, tx: &mut Tx) -> bool {
        let credit = std::mem::take(&mut self.new_credit);
        let lyrics = std::mem::take(&mut self.new_lyrics);
        if credit {
            tx.invalidate_region(self.credit.token());
        }
        if lyrics {
            tx.invalidate_region(self.lyrics.token());
            tx.invalidate_region(self.bar_lyrics.token());
        }
        credit || lyrics
    }
}

/// The light behind the letters on a light page.
pub(crate) fn pale() -> [Color; 2] {
    [0.75, 0.96].map(|k| Color::WHITE.alpha(k))
}

/// The inks that can be read on this ground.
pub(crate) fn inks(ground: &Ground, t: &Theme, look: &ui::look::Look) -> Inks {
    let on = &look.light;
    if t.high_contrast || t.system {
        return Inks {
            pale: !t.dark,
            voice: look.accent,
            name: on.ink,
            ahead: on.ink,
            near: on.ink,
            soft: on.ink,
            softer: on.ink,
            read: on.ink,
            quiet: on.ink,
            halo: None,
        };
    }
    if t.themed {
        let [voice, ahead, near] = ui::look::lyric_inks(on.ink, on.ink2, on.hardest);
        let far = if ui::contrast(on.ink3, on.hardest) < ui::contrast(near, on.hardest) {
            on.ink3
        } else {
            near
        };
        return Inks {
            pale: !t.dark,
            voice,
            name: on.ink,
            ahead,
            near,
            soft: near.mix(far, 0.6),
            softer: far,
            read: near,
            quiet: on.ink2,
            halo: Some(if t.dark {
                [0.42, 0.64].map(|k| on.ink.alpha(k))
            } else {
                pale()
            }),
        };
    }
    let ink = |[l, c]: [f32; 2]| ground.ink(l, c);
    let [name, second, soft, softer, quiet] = if t.dark {
        [
            [1., 0.],
            [0.74, 0.028],
            [0.635, 0.042],
            [0.558, 0.05],
            [0.815, 0.026],
        ]
    } else {
        [
            [0.19, 0.03],
            [0.45, 0.05],
            [0.545, 0.052],
            [0.615, 0.052],
            [0.42, 0.035],
        ]
    }
    .map(ink);
    let [voice, ahead, near] = ui::look::lyric_inks(name, second, ground.hardest(t.dark));
    Inks {
        pale: !t.dark,
        voice,
        name,
        ahead,
        near,
        soft,
        softer,
        read: near,
        quiet,
        halo: Some(if t.dark {
            [ink([0.93, 0.07]).alpha(0.42), ink([0.8, 0.12]).alpha(0.64)]
        } else {
            pale()
        }),
    }
}

impl Song {
    pub(crate) fn inks(&self) -> Option<&Inks> {
        self.inks.as_ref()
    }

    pub(crate) fn bar(&self) -> Option<&Tones> {
        self.bar.and(self.tone.as_ref())
    }

    pub(crate) fn glow(&self) -> Option<Color> {
        self.glow
    }

    pub(crate) fn width(&self) -> f32 {
        self.window.get()[0]
    }

    pub(crate) fn graphics(&self) -> bool {
        self.graphics.get()
    }

    pub(crate) fn trim(&mut self) {
        self.light.trim();
    }

    /// The page takes this song's colours in the frame it starts to open in.
    fn prepare(s: &State) {
        let made = s.song.made.as_ref().and_then(|made| made.sleeve.as_ref());
        let sleeve = s.controls.flow.sleeve();
        if let Some(url) = sleeve.filter(|url| made != Some(*url)) {
            art::prepare_light(s, url);
        }
    }

    fn colour(s: &mut State) -> bool {
        let t = &s.theme;
        let plain = t.high_contrast || t.system || t.themed;
        // The accent can come from the cover, and only a plain page shows it.
        let accent = if plain { t.accent } else { Color::TRANSPARENT };
        let made = Made {
            sleeve: s.controls.flow.sleeve().cloned(),
            theme: [t.bg, t.text, accent],
            kind: [t.dark, t.themed, t.high_contrast, t.system],
        };
        let here = made.sleeve.as_ref().is_some_and(|url| art::here(s, url));
        if s.song.made.as_ref() == Some(&made) && !(s.song.blind && here) {
            return false;
        }
        s.song.blind = made.sleeve.is_some() && !here;
        let ground = |url: Option<&Arc<str>>| {
            let cells = url.and_then(|url| art::light_cells(s, url, false));
            Ground::new(cells.as_ref(), &s.theme, &s.look)
        };
        let flows = s.controls.flow.way().is_some();
        // A page that opens meanwhile shows them where the bar has them.
        let joins = (flows && !s.song.there).then(|| ground(s.controls.flow.last()));
        let ground = ground(made.sleeve.as_ref());
        s.song.inks = Some(inks(&ground, &s.theme, &s.look));
        s.song.bar = (!plain).then(|| ground.raised(s.theme.dark));
        s.song.place = Some(if plain {
            [s.look.tone, s.look.tone_hover]
        } else if s.theme.dark {
            [0.13, 0.22].map(|k| ground.ink(0.93, 0.05).alpha(k))
        } else {
            [0.11, 0.19].map(|k| ground.ink(0.45, 0.09).alpha(k))
        });
        s.song.glow = if t.high_contrast || t.system {
            None
        } else if plain {
            Some(s.look.light.ink.alpha(0.1))
        } else {
            Some(ground.shine(t.dark))
        };
        let last = s.song.made.replace(made);
        let next = last.zip(s.song.made.as_ref()).is_some_and(|(last, made)| {
            let same = last.theme[..2] == made.theme[..2] && last.kind == made.kind;
            same && last.sleeve != made.sleeve
        });
        let joined = joins.is_some();
        if let Some(last) = joins {
            s.song.tone = s
                .song
                .bar
                .map(|_| controls::even(last.raised(s.theme.dark)));
            s.song.light.set(last);
        }
        let new = s.song.light.set(ground);
        // The accent can change while they are on their way.
        if new || s.song.turn.is_none() {
            s.song.turn = None;
            s.song.turns = new && flows && (joined || next);
            if !s.song.turns {
                s.song.tone = s.song.bar.map(controls::even);
            }
        }
        new
    }

    /// Move the colours on, over a window with the middle of the cover here.
    /// Whether they are still on their way.
    fn turn(&mut self, way: Option<Way>, cover: [f32; 2], window: [f32; 2]) -> Option<Turn> {
        if std::mem::take(&mut self.turns) {
            self.turn = Some((cover, self.tone));
        }
        let (from, shown) = self.turn?;
        let turn = way.map(|way| Turn { from, way });
        if let Some(bar) = self.bar {
            let to = controls::even(bar);
            self.tone = Some(turn.zip(shown).map_or(to, |(turn, from)| {
                let [x, y, w, h] = controls::outer(window.into());
                let at = turn.over(window);
                let step = w / (to.len() - 1) as f32;
                std::array::from_fn(|i| {
                    Change::between(from[i], to[i], at(x + step * i as f32, y + h * 0.5))
                })
            }));
        }
        if turn.is_none() {
            self.turn = None;
        }
        turn
    }
}

fn measure(s: &State, window: [f32; 2], look: Look, card: bool) -> Measures {
    Measures::new(Room {
        window,
        look,
        letters: s.settings.lyrics_size,
        full: lyrics::immersive(s),
        timing: if lyrics::controls_visible(s) {
            lyrics::raised(s)
        } else {
            0.
        },
        card,
    })
}

/// Where everything stands with the cover alone and with the words, each
/// without and with the card of Up next.
pub(crate) fn measures(s: &State, window: [f32; 2]) -> [[Measures; 2]; 2] {
    let words = if lyrics::karaoke(s) {
        Look::Alone
    } else {
        Look::Both
    };
    [Look::Cover, words].map(|look| [false, true].map(|card| measure(s, window, look, card)))
}

/// What has become of the words on the song's page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Words {
    /// The cover has the page, or there is no page.
    Away,
    /// Up next has their place, or lies over all of them.
    Hidden,
    /// Up next lies over them, and some of them are seen beside it.
    Behind,
    /// They can be read and pressed.
    Shown,
}

/// By the layout that is drawn. Whatever depends on a line being seen on the
/// page asks here.
pub(crate) fn words(s: &State) -> Words {
    if !wanted(s) {
        return Words::Away;
    }
    if s.queue_visible()
        && let Some(under) = under_next(s)
    {
        return under;
    }
    if showing(s) {
        Words::Shown
    } else {
        Words::Away
    }
}

pub(crate) fn showing(s: &State) -> bool {
    crate::browse::listening::showing(s) || lyrics::showing(s)
}

/// Whether the page is open for the words, and there are some or may be.
fn wanted(s: &State) -> bool {
    if crate::browse::listening::episode(s) {
        return !s.hidden && crate::browse::listening::showing(s);
    }
    !s.hidden
        && s.page == crate::Page::Lyrics
        && s.settings.lyrics
        && s.current().is_some()
        && matches!(
            lyrics::status(s),
            lyrics::Match::Found | lyrics::Match::Looking
        )
}

/// What becomes of them while Up next is open, if it reaches them.
fn under_next(s: &State) -> Option<Words> {
    let window = s.song.window.get();
    if window[0] <= 0. || lyrics::immersive(s) {
        return None;
    }
    let m = measures(s, window)[1][1];
    let place = m.words;
    let next = crate::stage::next_at(window[0]);
    if m.hidden || next <= place.x + place.pads[0] {
        Some(Words::Hidden)
    } else {
        (next < place.x + place.w - place.pads[1]).then_some(Words::Behind)
    }
}

/// Whether the words can be read and nothing takes them anywhere, or covers
/// them on its own way.
pub(crate) fn rests(s: &State) -> bool {
    let at = &s.scene;
    let ways = [at.rise(), at.card(), at.alone()];
    words(s) == Words::Shown && !at.words().moving() && !ways.iter().any(|way| way.moving())
}

/// How opaque this line was drawn, by the lyrics' own count.
pub(crate) fn opacity(s: &State, line: usize) -> f32 {
    let taken = taken(s, s.song.window.get(), [s.scene.card(), s.scene.alone()]);
    come(&s.scene.at(), taken) * lyrics::page_opacity(s, line)
}

/// Whether the card of Up next takes the place of words beside the cover, or
/// gives it back.
fn taken(s: &State, window: [f32; 2], ways: [Motion; 2]) -> bool {
    ways.iter().any(|way| way.moving()) && measure(s, window, Look::Both, true).hidden
}

/// How much of the words is there while they come or go.
fn come(at: &At, taken: bool) -> f32 {
    let under = if taken { at.card * (1. - at.alone) } else { 0. };
    at.ink.max(0.) * smooth((1. - under - 0.4) / 0.37)
}

/// Move the light and the words. Whether the view changed.
pub(crate) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    s.song.resized.set(false);
    let window = s.song.window.get();
    let there = s.scene.song_there() && !s.hidden;
    if !there || window[0] == 0. {
        s.song.there = false;
        if !s.hidden {
            Song::prepare(s);
        }
        return lyrics::poll_page(s, tx, None);
    }
    let dirty = Song::colour(s);
    s.song.there = true;
    let from = controls::cover_slot((window[0], window[1]));
    let open = spread(window);
    let (words, card) = (s.scene.words(), s.scene.card());
    let measures = measures(s, window).map(|m| m[usize::from(card.open())]);
    let [x, y, side] = if s.scene.cover_out() {
        measures[usize::from(words.open())].cover
    } else {
        from
    };
    let middle = [x + side * 0.5, y + side * 0.5];
    let turns = s.song.turn.is_some();
    let turn = s.song.turn(s.controls.flow.way(), middle, window);
    // At rest the page has another picture.
    let dirty = dirty || turns && turn.is_none();
    let rise = s.scene.rise();
    // Bind the moving picture on the first closing frame, while still fully open.
    let open = rise.moving().then(|| open.at_way(rise.value()));
    s.song.light.paint(open, turn, window, Some(s.wake()));
    // Under Up next they stay where they are until nothing of them is left.
    let gives = measures[1].hidden && (card.moving() || s.scene.alone().moving());
    let mut at = measures[1];
    if gives {
        at.hidden = false;
        at.words = lyrics::page_place(s).unwrap_or(at.words);
    }
    // Nothing moves them while Up next lies still over them.
    let goes = [rise, s.scene.alone()];
    let seen = matches!(self::words(s), Words::Shown | Words::Behind)
        || s.scene.next_moves()
        || words.moving()
        || goes.iter().any(|way| way.moving());
    // The departing page keeps its last lines. Only the opening page needs
    // to work out which ones are under the cover.
    let uncover = measures[1].small
        && words.open()
        && words.moving()
        && words.uncovering()
        && !s.wheel.reduced.get();
    let over = (uncover || card.moving() || goes.iter().any(|way| way.moving())).then(|| {
        let now = s.scene.at();
        passing(&self::measures(s, window), from, &now)
    });
    let at = (!crate::browse::listening::episode(s) && seen && (words.open() || words.ink() > 0.))
        .then_some((&at, card, open, over));
    lyrics::poll_page(s, tx, at) || dirty
}

fn mix(from: f32, to: f32, k: f32) -> f32 {
    from + (to - from) * k
}

/// First the gap between the cover and the words. The cover crosses the
/// words' own space only as their last ink goes.
fn share(m: &[[Measures; 2]; 2], at: &At) -> f32 {
    if at.words == at.cross {
        return at.words;
    }
    // Up next may be moving at the same time. Interpolate both layouts.
    let gap = [0, 1].map(|card| {
        let [cover, both] = m.map(|pair| pair[card]);
        let edge = |p: &Measures| p.cover[usize::from(both.small)] + p.cover[2];
        let distance = edge(&cover) - edge(&both);
        let room = if both.small {
            both.words.y - 4.
        } else {
            both.words.x + both.words.pads[0] - 16.
        };
        ((room - edge(&both)) / distance.max(1.)).clamp(0., 1.)
    });
    let gap = mix(gap[0], gap[1], at.card);
    mix(at.cross, at.words, gap)
}

/// One measure, for one position of the movements.
fn over(m: &[[Measures; 2]; 2], at: &At, f: impl Fn(&Measures) -> f32) -> f32 {
    let of = |m: &[Measures; 2]| mix(f(&m[0]), f(&m[1]), at.card);
    mix(of(&m[0]), of(&m[1]), share(m, at))
}

/// The cover's place and its title's, for one position of the movements.
fn pose(m: &[[Measures; 2]; 2], at: &At) -> ([f32; 3], [f32; 2]) {
    let over = |f: fn(&Measures) -> f32| over(m, at, f);
    // Keep the compact title beside the small cover while it leaves. Centre
    // the larger sleeve only on the last part of the return.
    let x = if m[1][0].small {
        let x = |n: usize| mix(m[n][0].cover[0], m[n][1].cover[0], at.card);
        mix(x(1), x(0), smooth(1. - share(m, at) / 0.4))
    } else {
        over(|m| m.cover[0])
    };
    (
        [x, over(|m| m.cover[1]), over(|m| m.cover[2])],
        [over(|m| m.title[0]), over(|m| m.title[1])],
    )
}

/// How wide the moving sleeve is on screen when its larger picture arrives.
pub(crate) fn cover_side(s: &State) -> f32 {
    let window = s.song.window.get();
    let slot = controls::cover_slot(window.into());
    flown(&measures(s, window), slot, &s.scene.at())[2]
}

/// The cover's place on its way out of the bar: up first, then across, so
/// that it is lifted and not dragged.
fn flown(m: &[[Measures; 2]; 2], slot: [f32; 3], at: &At) -> [f32; 3] {
    let [x, y, side] = pose(m, at).0;
    let [from_x, from_y, small] = slot;
    let out = at.out();
    // Grow gently at the bar, with no second push as the cover clears it.
    // The top edge drives the title, so it follows the window all the way.
    let travel = out * out * (2. - out);
    // A wide, shallow window needs more lift before crossing the title.
    let slope = (x - from_x) / (from_y - y).max(small);
    let across = travel.powf((1. + 0.4 * slope).clamp(1., 2.));
    [
        mix(from_x, x, across),
        mix(from_y, y, out),
        mix(small, side, travel),
    ]
}

/// Where the title stands by the cover: under it, or beside a small one.
fn beside(m: &[[Measures; 2]; 2], [x, y, side]: [f32; 3], at: &At) -> [f32; 2] {
    if m[1][0].small && at.ink > 0. {
        [x + side + 16., y + 8.]
    } else {
        [x, y + side + 20.]
    }
}

/// How much of the title is there. From the one place to the other it would
/// cross the cover, so it goes and comes.
fn named(m: &[[Measures; 2]; 2], at: &At, flies: bool) -> f32 {
    let out = if flies {
        smooth((at.out() - 0.4) / 0.35)
    } else {
        1.
    };
    if m[1][0].small {
        out * at.ink.abs()
    } else {
        out
    }
}

/// The cover and its title between the bar and the page, for the words they
/// pass.
fn passing(m: &[[Measures; 2]; 2], slot: [f32; 3], at: &At) -> Over {
    let cover = flown(m, slot, at);
    let [x, y, side] = cover;
    let [left, top] = beside(m, cover, at);
    let now = &m[usize::from(at.ink > 0.)][usize::from(at.card > 0.5)];
    let high = if now.small { 60. } else { 120. };
    let tools = if now.below { ABOVE + BUTTONS } else { 0. };
    let out = at.out();
    // Before it is seen, so that no line goes at once.
    let there = if m[1][0].small { at.ink.abs() } else { 1. };
    Over {
        cover: [x, y, side, side],
        title: [left, top, now.title[2], high + tools],
        named: there * smooth((out - 0.15) / 0.25),
        // Little at both ends, where they lie clear of all lines.
        near: 12. + 280. * out * (1. - out),
    }
}

/// The page's light on its way out of the cover in the bar.
fn spread(window: [f32; 2]) -> Spread {
    let [x, y, side] = controls::cover_slot(window.into());
    Spread::new([x + side * 0.5, y + side * 0.5], window)
}

/// How much of the light the darkest corner of a place has.
fn lit_whole(light: Spread, place: &lyrics::page::Place) -> f32 {
    let [left, top, right, foot] = [place.x, place.y, place.x + place.w, place.y + place.h];
    [(left, top), (right, top), (left, foot), (right, foot)]
        .into_iter()
        .map(|(x, y)| light.at(x, y))
        .fold(1., f32::min)
}

/// What the player bar shows of the page.
pub(crate) fn lit(s: &State, f: &Frame) -> controls::Lit {
    let m = measures(s, [f.size.0, f.size.1]);
    let slot = controls::cover_slot(f.size);
    let (own, closer) = controls::place(f.size.0);
    let side = slot[2];
    // How high the cover stands over its place in the bar.
    let rise = move |at: &At| slot[1] - flown(&m, slot, at)[1];
    let shrunk = move |at: &At| smooth((rise(at) - 8.) / 150.);
    controls::Lit {
        page: f.follow(|at| at.rise * at.veil),
        place: s.scene.cover_out().then(|| controls::Place {
            seen: f.follow(move |at| smooth(rise(at) / 36.) * at.veil),
            cover: f.dissolves().then(|| f.follow(|at| 1. - at.veil)),
            scale: f.follow(move |at| mix(side, own, shrunk(at)) / own),
            arrow: f.follow(move |at| smooth((shrunk(at) - 0.5) * 2.)),
            words: f.follow(move |at| [-closer * smooth((rise(at) - side * 0.9) / 110.), 0.]),
            tones: s.song.place.unwrap_or([Color::TRANSPARENT; 2]),
        }),
    }
}

/// The cover at one size, scaled to where it is.
fn cover(s: &State, f: &Frame, m: &[[Measures; 2]; 2]) -> El {
    let (end, _) = pose(m, &f.end());
    let [x, y, side] = end;
    // Keep the large image until it has shrunk. Enlarging the thumbnail
    // would blur the cover as soon as Lyrics is pressed.
    let side = if f.lyrics().moving() {
        side.max(m[0][0].cover[2])
    } else if side > 0. {
        side
    } else {
        68.
    };
    let look = &s.look;
    let corner = tokens::radius::cover(side);
    let sleeve = controls::playing_cover(s, s.current(), side, corner);
    let mut cover = look
        .lift()
        .cast(sleeve)
        .key("now-cover")
        .a11y_hidden()
        .size(side, side)
        .absolute(x, y)
        .origin(0., 0.)
        // Back has the name, the key and the focus for it.
        .on_press(State::back)
        .focusable(false)
        .on_secondary_press(menus::opener::secondary(|s| {
            if let Some(track) = s.current().cloned() {
                s.open_track_menu(track, s.source());
            }
        }));
    if flies(f) && look.edge.is_none() {
        // It throws the deepest shadow half-way, where it is highest.
        let high = f.follow(|at| 4. * at.out() * (1. - at.out()));
        let shade = el()
            .absolute(0., 0.)
            .size(side, side)
            .radius(corner)
            .live_opacity(&high);
        let shade = look.held().cast(shade);
        cover = el()
            .key("now-flight")
            .size(side, side)
            .absolute(x, y)
            .origin(0., 0.)
            .child(shade)
            .child(cover.absolute(0., 0.));
    }
    if !(flies(f) || f.lyrics().moving() || f.card().moving()) {
        return cover;
    }
    let slot = controls::cover_slot(f.size);
    let m = *m;
    let (at, of) = (m, m);
    if s.wheel.reduced.get() && f.lyrics().moving() {
        cover = cover.live_opacity(&f.follow(|at| at.ink.abs()));
    }
    cover
        .live_offset(&f.follow(move |now| {
            let [left, top, _] = flown(&at, slot, now);
            [left - x, top - y]
        }))
        .live_scale(&f.follow(move |now| flown(&of, slot, now)[2] / side))
}

/// Whether the cover is between the bar and the page.
fn flies(f: &Frame) -> bool {
    f.rise().moving() || f.alone().moving()
}

fn link(
    s: &State,
    key: &str,
    name: &str,
    (style, line): (TextStyle, f32),
    ink: Color,
    to: Option<place::Place>,
) -> El {
    let label = text(name)
        .font(style)
        .color(ink)
        .truncate()
        .help_when_truncated(name);
    linked(s, key, name, label, line, ink, to)
}

/// `label` is what is seen of the name.
fn linked(
    s: &State,
    key: &str,
    name: &str,
    label: El,
    line: f32,
    ink: Color,
    to: Option<place::Place>,
) -> El {
    let Some(to) = to else {
        return label.key(key.to_owned());
    };
    let source = s.source();
    parts::target(&s.look, Say::new(key, name), false)
        .shrink()
        .min_w(0.)
        .radius(4.)
        .hover_group()
        .child(label)
        .child(el().absolute(0., line - 1.).h(1.).w_full().group_fill(ink))
        .on_press(move |s: &mut State, tx: &mut Tx| {
            if menus::current(s, &source) {
                browse::open_credit(s, tx, to.clone());
            }
        })
}

fn heading(size: f32, line: f32) -> TextStyle {
    TextStyle::new(size, 700.)
        .family(Family::Named("Manrope"))
        .lh(line)
        .tracking(-0.014 * size)
}

fn title_help(s: &State, track: &Track) -> String {
    let mut help = s.tr("Copy name and artist");
    if let Some(player) = &s.player
        && player.current.as_ref().is_some_and(|t| t.id == track.id)
        && let Some(format) = player.format.and_then(controls::stream_format)
    {
        help.push('\n');
        help.push_str(&format);
    }
    help
}

/// The title, who it is by and where it is from.
fn title(s: &State, cx: &mut Cx<State>, m: &Measures, inks: &Inks) -> El {
    let wide = m.title[2];
    let (big, by, from) = match m {
        m if m.small => ((18., 24.), (14., 20.), (13., 19.)),
        m if m.low => ((19., 25.), (15., 21.), (13., 19.)),
        m if m.huge => ((26., 33.), (17., 24.), (14., 20.)),
        m if m.large => ((26., 33.), (15., 21.), (13., 19.)),
        _ => ((22., 28.), (15., 21.), (13., 19.)),
    };
    let rows = if m.small || m.low { 1 } else { 2 };
    let Some(track) = s.current() else {
        return col().w(wide).child(
            text(s.tr("Nothing playing"))
                .font(heading(big.0, big.1))
                .color(inks.quiet),
        );
    };
    let name = track.display_title();
    let label = plain(&name);
    let mut block = col()
        .w(wide)
        .items_start()
        .children(crate::radio::above_title(s, inks.quiet));
    if !label.trim().is_empty() {
        let copy = title_help(s, track);
        let style = heading(big.0, big.1);
        // A title that needs an ellipsis should keep the whole width.
        let width = if rows == 2
            && rune::text::measure_line_metrics(&label, style, Some(wide)).len() == 2
        {
            ui::small::balanced(&label, style, wide)
        } else {
            wide
        };
        block = block.child(
            parts::target(&s.look, Say::new("now-title", &label), false)
                .radius(4.)
                .hover_group_pointer()
                .help(s.theme.tooltip(&copy))
                .description(&copy)
                .child(
                    text(label.as_ref())
                        .font(style)
                        .color(inks.name)
                        .max_w(width)
                        .max_lines(rows)
                        .help_when_truncated(label.as_ref()),
                )
                .child(
                    col()
                        .absolute(0., 0.)
                        .h_full()
                        .w_full()
                        .justify_end()
                        .child(el().h(1.).w_full().group_fill(inks.name)),
                )
                .on_aimed_press(
                    |s| s.current().map(|t| t.id.clone()),
                    |s, tx| {
                        if let Some(track) = s.current() {
                            menus::copy_name(track, tx);
                        }
                    },
                ),
        );
    }
    let artist = artists(track);
    if !artist.is_empty() {
        let to = controls::first_artist_page(&track.artists)
            .map(|id| place::Place::Artist(ArtistId(id.into())));
        let style = (ui::font(by.0, 600.).lh(by.1), by.1);
        let strong = s.theme.high_contrast || s.theme.system;
        let ink = inks.name.alpha(if strong { 1. } else { 0.88 });
        block = block
            .child(el().h(if rows == 1 { 2. } else { 5. }))
            .child(link(s, "now-artist", &plain(&artist), style, ink, to).max_w(wide));
    }
    let style = (ui::font(from.0, 400.).lh(from.1), from.1);
    let ink = inks.quiet;
    if matches!(track.video_type, VideoType::Song | VideoType::Room) {
        // The album can come later. Reserve this line even before it does.
        let line = s
            .song
            .credit
            .view("now-credits-slot", move |s: &State, _: &mut Cx<State>| {
                let from = s
                    .current()
                    .and_then(|t| album(s, t, &t.display_title(), style, ink, wide));
                let from = from.map(|el| motion::answers(el, s.wheel.reduced.get()));
                row().key("now-from").h(style.1).max_w(wide).children(from)
            });
        block = block.child(line.mt(1.).size(wide, style.1).items_start());
    } else if let Some(from) = album(s, track, &name, style, ink, wide) {
        let from = motion::answers(from, s.wheel.reduced.get());
        block = block.child(
            row()
                .key("now-from")
                .mt(1.)
                .h(style.1)
                .max_w(wide)
                .child(from),
        );
    }
    block.children(crate::rooms::sit_out_line(s, cx, &s.theme))
}

/// A name that is too long, up to where it ends. What stands behind it then
/// follows at once: a text that is cut by itself keeps all of its room.
pub(crate) fn cut(name: &str, style: TextStyle, room: f32) -> Option<String> {
    let wide = |text: &str| rune::text::measure(text, &[], style, None).0;
    if wide(name) <= room {
        return None;
    }
    let short = |end: usize| format!("{}…", name[..end].trim_end());
    let ends = name.char_indices().map(|(at, _)| at).collect::<Vec<_>>();
    let fit = ends.partition_point(|&end| wide(&short(end)) <= room);
    Some(short(ends[fit.saturating_sub(1)]))
}

/// Where the song is from, and since when, on a line of `wide`.
fn album(
    s: &State,
    track: &Track,
    song: &str,
    style: (TextStyle, f32),
    ink: Color,
    wide: f32,
) -> Option<El> {
    let album = track.album.as_ref().filter(|a| !a.title.is_empty())?;
    let release = controls::release(s, &album.id);
    let single = album.title == song && release.is_some_and(|r| r.1);
    let year = release.and_then(|r| r.0).filter(|y| !y.is_empty());
    // Its own name again says nothing beside a year. Without one it is all there is.
    let named = album.title != song || single || release.is_some_and(|r| r.0.is_none());
    if !named && year.is_none() {
        return None;
    }
    let mut line = row().min_w(0.);
    let year = year.map(|year| format!("{}{}", if named { ", " } else { "" }, plain(year)));
    if named {
        let to = (!album.id.0.is_empty()).then(|| place::Place::Album(album.id.clone()));
        let name = if single {
            s.tr("Single").into()
        } else {
            plain(&album.title)
        };
        let beside = year.as_deref().map_or(0., |year| {
            rune::text::measure(year, &[], style.0, None).0.ceil()
        });
        let key = "now-album";
        line = line.child(match cut(&name, style.0, wide - beside - 1.) {
            Some(short) => {
                let label = text(short).font(style.0).color(ink).nowrap();
                linked(s, key, &name, label.help(&*name), style.1, ink, to)
            }
            None => link(s, key, &name, style, ink, to),
        });
    }
    if let Some(year) = year {
        let year = text(year).key("now-year").font(style.0).color(ink).nowrap();
        // The page of the album tells it, and that comes later.
        line = line.child(motion::answers(year.shrink_by(0.), s.wheel.reduced.get()));
    }
    Some(line)
}

/// The buttons' own inks on the page.
fn tool_inks(s: &State) -> parts::Inks {
    s.song.inks().map_or_else(
        || parts::Inks::lit(&s.look),
        |inks| parts::Inks {
            ink: inks.name,
            ink2: inks.quiet,
            rail: s.look.light.rail,
        },
    )
}

fn tools(s: &State, page: Vec<El>, below: bool) -> El {
    let pad = if below { 4. } else { 0. };
    let width = page.len() as f32 * BUTTONS + 2. * pad;
    let mut group = row().key("now-tools").size(width, BUTTONS).px(pad);
    if below {
        let t = &s.theme;
        let tone = match t.dark {
            _ if t.high_contrast || t.system || t.themed => s.look.tone,
            true => Color::WHITE.alpha(0.07),
            false => Color::WHITE.alpha(0.42),
        };
        let mut ground = el()
            .key("now-tools-ground")
            .absolute(0., 0.)
            .size(width, BUTTONS)
            .radius(BUTTONS * 0.5)
            .fill(tone)
            .inert();
        if let Some(edge) = s.look.edge {
            ground = ground.border(1., edge);
        }
        let (resized, reduced) = (s.song.resized.get(), s.wheel.reduced.get());
        group = group
            .mt(ABOVE)
            .child(motion::seat(ground, resized, reduced));
    }
    group.children(page)
}

/// The cover and even the row of tools travel when the words open. Keep the
/// switch beside Back, including when the words have the page to themselves.
fn lyrics_button(s: &State, small: bool, available: f32) -> (El, f32) {
    let name = s.tr("Lyrics");
    let style = tokens::Type::Button.style();
    let glyph = (!small).then_some(Glyph::Lyrics);
    let width = controls::measured(&name, style.size, style.weight) + if small { 32. } else { 58. };
    let pill = width <= available;
    let width = if pill { width } else { 36. };
    let slot = s
        .song
        .lyrics
        .view("song-lyrics-slot", move |s: &State, _: &mut Cx<State>| {
            lyrics_switch(s, &name, glyph, pill, width)
        });
    (slot.size(width, 36.), width)
}

fn lyrics_switch(s: &State, name: &str, glyph: Option<Glyph>, pill: bool, width: f32) -> El {
    let on = lyrics::on_page(s);
    let reason = if s.live().is_some() {
        Some(s.tr(crate::radio::NO_LYRICS))
    } else if !s.settings.lyrics {
        Some(s.tr("Lyrics are off in Settings"))
    } else if lyrics::none(s) {
        Some(s.tr(lyrics::missing()))
    } else if s.current().is_none() {
        Some(s.tr("Play a song to see its lyrics here"))
    } else {
        None
    };
    let can = reason.as_deref().map_or(parts::Can::Yes, parts::Can::No);
    let say = Say::new("song-lyrics", name).can(can);
    let base = if pill {
        let pill = button::pill(&s.look, say, false, glyph);
        let pill = if on && s.look.edge.is_none() {
            pill.fill(s.look.ink.alpha(0.14))
        } else {
            pill
        };
        pill.motion(rune::Spring::NONE)
            .size(width, 36.)
            .radius(18.)
            .checked(on)
    } else {
        let lit = if on { On::Tone } else { On::Off };
        round(&s.look, tool_inks(s), Spot::Tool, say, Glyph::Lyrics, lit)
    };
    if say.live() {
        let base = base
            .help(&*lyrics::toggle_label(s))
            .help_keys(["Ctrl", "L"])
            .on_press(lyrics::toggle);
        if lyrics::status(s) == lyrics::Match::Failed {
            let why = s.tr(lyrics::failure(s));
            base.help(&*why)
                .help_row(&*s.tr("Try again"))
                .description(&*why)
        } else {
            base
        }
    } else if let Some(why) = reason
        && s.live().is_some()
    {
        base.help(s.theme.tooltip(&why))
    } else if lyrics::none(s) {
        base.help_row(&*s.tr(lyrics::searched(s)))
    } else {
        base
    }
}

/// Back and the language controls stay in the header. Return the page
/// controls separately when there's room to put them under the title, and the
/// menu that is open.
fn head(s: &State, f: &Frame, margins: (f32, f32), m: &Measures) -> [Option<El>; 3] {
    let small = f.size.0 < 800.;
    let inks = tool_inks(s);
    let button = |key: &str, name: &str, hint: &str, glyph, on| {
        let say = Say::new(key, name).hint(hint);
        round(&s.look, inks, Spot::Tool, say, glyph, on)
    };
    let left = margins.0 + if small { 8. } else { 14. };
    let (name, glyph) = if lyrics::immersive(s) {
        (s.tr("Exit full screen"), Glyph::NotFull)
    } else {
        (s.tr("Back"), Glyph::Down)
    };
    let back = button("song-back", &name, "Esc", glyph, On::Never)
        .absolute(left, 8.)
        .on_press(State::back);
    // Reserve room, the fixed buttons and a gap to the caption before measuring
    // Lyrics. No arrival or removal of a language moves any of these targets.
    let right = f.size.0 - margins.1 - 2.;
    let room_width = if s.rooms.view.is_some() { 40. } else { 0. };
    let full = s.settings.lyrics && (!small || lyrics::immersive(s));
    let open = f.lyrics().open() && !crate::browse::listening::episode(s);
    let covered = f.card().open() && wanted(s) && under_next(s) == Some(Words::Hidden);
    let reserve = open && !covered;
    let fixed = if m.below {
        0.
    } else {
        (1 + usize::from(full) + usize::from(open)) as f32
    };
    let available = right - fixed * BUTTONS - left - 44. - room_width - 4.;
    let (lyrics, width) = if crate::browse::listening::episode(s) {
        (el(), 0.)
    } else {
        lyrics_button(s, small, available)
    };
    let lyrics = lyrics.absolute(left + 44., 8.);
    let end = left + 44. + width;
    let stand = lyrics::Stand {
        under: m.below,
        full,
        reserve,
        language: reserve && lyrics::languages(s),
        resized: s.song.resized.get(),
    };
    let (mut page, menu) = lyrics::tools(s, stand, inks);
    let mut hits = vec![(left, end - left)];
    let room = s.rooms.view.is_some().then(|| {
        let x = end + 4.;
        hits.push((x, room_width));
        let name = crate::rooms::label(s);
        button("song-room", &name, "", Glyph::People, On::Tone)
            .absolute(x, 8.)
            .on_press(crate::rooms::details)
    });
    let edge = right - page.len() as f32 * BUTTONS;
    // In the header the languages come and go on their own, and the rest stands.
    let apart = (stand.language && !m.below).then(|| page.remove(0).absolute(edge, 4.));
    let end = right - page.len() as f32 * BUTTONS;
    let page = tools(s, page, m.below);
    let (beside, below) = if m.below {
        (None, Some(page))
    } else {
        hits.push((edge, right - edge));
        (Some(page.absolute(end, 4.)), None)
    };
    if s.page.is_stage() {
        chrome::hits(s, &hits);
    }
    let head = row()
        .key("now-head")
        .w_full()
        .h(chrome::HEIGHT)
        .window_drag()
        .child(back)
        .child(lyrics)
        .children(room)
        .children(apart)
        .children(beside);
    [Some(head), below, menu]
}

/// An episode's chapters and notes, where a song has its words.
fn notes(s: &State, f: &Frame, m: [[Measures; 2]; 2], now: &Measures) -> El {
    let place = now.words;
    let width = (place.w - place.pads[0] - place.pads[1] + 20.).clamp(0., 560.);
    let left = place.x + (place.w - width + place.pads[0] - place.pads[1]) * 0.5;
    // Fade the positioned column. If only its contents fade, they
    // lose this origin on exit and briefly paint over the next cover.
    let notes = col()
        .key("now-episode")
        .absolute(left, place.y)
        .size(width, place.h)
        .child(crate::browse::listening::view(
            s,
            false,
            tool_inks(s).ink,
            0.,
        ));
    let notes = motion::pane(notes, s.wheel.reduced.get());
    if now.small || !f.lyrics().moving() {
        return notes;
    }
    let slot = controls::cover_slot(f.size);
    notes.live_offset(&f.follow(move |at| {
        let [x, _, side] = flown(&m, slot, at);
        [(x + side + 16. - left).max(0.), 0.]
    }))
}

/// Its light, its head, and the cover, the title and the words.
pub(crate) fn view(
    s: &State,
    cx: &mut Cx<State>,
    f: &Frame,
    margins: (f32, f32),
) -> crate::scene::Song {
    let (w, h) = f.size;
    let layer = || el().absolute(0., 0.).size(w, h);
    let mut light = layer().key("now-light").a11y_hidden();
    if !f.rise().moving() {
        light = light.fill(s.theme.bg);
    }
    if let Some(pixels) = s.song.light.pixels() {
        light = light.pixels(&pixels);
    }
    let m = measures(s, [w, h]);
    let end = f.end();
    let now = m[usize::from(end.words > 0.5)][usize::from(end.card > 0.5)];
    let episode = crate::browse::listening::episode(s);
    let compact = m[1][0].small;
    // Outgoing words still own their old measure. The new one, for the
    // cover alone, has no place for words.
    let leaving =
        !episode && !f.lyrics().open() && f.lyrics().ink() > 0. && lyrics::page_place(s).is_some();
    let gives = f.card().moving() || f.alone().moving();
    let shown = leaving || f.lyrics().open() && (!now.hidden || gives);
    let words = if !shown {
        el()
    } else if episode {
        notes(s, f, m, &now)
    } else {
        lyrics::page_view(s)
    };
    let words = if leaving || shown && now.hidden {
        words.inert().a11y_hidden()
    } else {
        words
    };
    let taken = taken(s, [w, h], [f.card(), f.alone()]);
    let words = if shown && (f.lyrics().moving() || f.rise().moving() || taken) {
        let slot = controls::cover_slot(f.size);
        // A small cover rises over the words' own place. They are seen only
        // where its foot is clear of them.
        let foot = move |at: &At| {
            let [_, y, side] = flown(&m, slot, at);
            y + side
        };
        // Lyrics are hidden line by line until the light reaches them. The notes wait
        // until it has reached them all, so they never lie over the library.
        let light = episode.then(|| spread(f.size.into()));
        let words = words.live_opacity(&f.follow(move |at| {
            let lit = light.map_or(1., |light| lit_whole(light.at_way(at.rise), &now.words));
            come(at, taken) * lit
        }));
        if !episode
            && f.lyrics().moving()
            && !(compact && f.lyrics().uncovering())
            && !s.wheel.reduced.get()
            && let Some(place) = lyrics::page_place(s)
        {
            // Use one clearance on the way in, out and on a turn. In
            // particular, don't switch to a different mask on the first
            // frame of a reversal.
            let clear = move |at: &At| {
                let [x, y, side] = flown(&m, slot, at);
                if compact {
                    [0., (y + side + 8. - place.y).max(0.)]
                } else {
                    [(x + side + 16. - place.x - place.pads[0]).max(0.), 0.]
                }
            };
            let words = words.live_offset(&f.follow(clear));
            if compact {
                layer().h(place.y + place.h).clip_y().child(words)
            } else {
                words
            }
        } else if compact && !s.wheel.reduced.get() {
            // On a turn the destination is already the cover alone. Keep
            // the same mask on the lines that are still fading beneath it.
            layer()
                .inert()
                .clip_fade(0., 32., 0., 0.)
                .live_offset(&f.follow(move |at| [0., foot(at)]))
                .child(words.live_offset(&f.follow(move |at| [0., -foot(at)])))
        } else {
            words
        }
    } else {
        words
    };
    let [head, tools, menu] = if lyrics::controls_visible(s) {
        head(s, f, margins, &now)
    } else {
        [None, None, None]
    };
    let head = head.map(|head| lyrics::controls_ink(s, head.absolute(0., 0.)));
    let tools = tools.map(|group| lyrics::controls_ink(s, group));
    let mut flight = None;
    let mut room = layer().key("now-stage");
    if let Some(inks) = s.song.inks()
        && (f.alone().moving() || !f.alone().open())
    {
        let (_, [x, y]) = pose(&m, &end);
        let title_at = if compact && f.lyrics().moving() {
            &m[usize::from(f.lyrics().ink() > 0.)][usize::from(end.card > 0.5)]
        } else {
            &now
        };
        let names = title(s, cx, title_at, inks).live_offset(&s.controls.names.at[1]);
        let mut block = col()
            .absolute(x, y)
            .items_start()
            .child(names)
            .children(tools);
        if flies(f) || f.lyrics().moving() || f.card().moving() {
            // It keeps to the cover.
            let slot = controls::cover_slot(f.size);
            let flies = flies(f);
            let dim = !compact && s.wheel.reduced.get();
            block = block
                .live_offset(&f.follow(move |at| {
                    let [left, top] = beside(&m, flown(&m, slot, at), at);
                    [left - x, top - y]
                }))
                .live_opacity(&f.follow(move |at| {
                    let ink = named(&m, at, flies);
                    if dim { ink * at.ink.abs() } else { ink }
                }));
        }
        if flies(f) {
            let mut cover = cover(s, f, &m);
            if !lyrics::controls_visible(s) {
                // No bar is there to take it.
                cover = cover.live_opacity(&f.follow(|at| smooth(at.out() * 3.)));
            }
            flight = Some(cover);
        } else if now.cover[2] > 0. || f.lyrics().moving() || f.card().moving() {
            room = room.child(cover(s, f, &m));
        }
        room = room.child(block.key("now-song"));
    }
    room = room.child(words);
    if let Some(menu) = menu.or_else(|| lyrics::line_menu(s)) {
        room = room.portal("home-popup", menu);
    }
    let [middle, foot, wide] = now.strip;
    if let Some(strip) = lyrics::timing(s, wide) {
        let place = col()
            .absolute(middle - wide / 2., 0.)
            .size(wide, foot)
            .justify_end()
            .child(row().w_full().center().child(strip));
        let moves = f.lyrics().moving() || f.card().moving();
        room = room.child(if moves {
            place.live_offset(&f.follow(move |at| {
                let to = |n: usize| over(&m, at, |m| m.strip[n]);
                [to(0) - middle, to(1) - foot]
            }))
        } else {
            place
        });
    }
    crate::scene::Song {
        light,
        head,
        room,
        flight,
    }
}

/// The poll runs before the view learns the new size. Measure the words and
/// paint the light again on mount, before this frame leaves the window.
pub(crate) fn sees(s: &State, cx: &mut Cx<State>) -> Option<El> {
    let (w, h) = cx.window_size();
    let card = cfg!(feature = "probe") || cx.render_tier() == Some(RenderTier::HardwareGpu);
    let known = s.song.graphics.replace(card) == card;
    let resized = s.song.window.replace([w, h]) != [w, h];
    let full = lyrics::immersive(s);
    // A virtual list can ask for the view again before mount. Keep the
    // resize through every pass until poll fills the new picture.
    let pending = s.song.resized.get();
    let resized = s.song.full.replace(full) != full || resized || pending;
    s.song.resized.set(resized);
    if resized && known && s.song.there && s.scene.song_there() && !s.hidden {
        s.song.light.resize([w, h]);
        let cover = s.page == crate::Page::NowPlaying
            && !s.scene.rise().moving()
            && !s.scene.words().moving()
            && !s.scene.words().open()
            && !s.song.turns
            && s.song.turn.is_none();
        if cover && let Some(bound) = s.song.light.for_resize([w, h]) {
            if bound.size().0 > 0 {
                // Most sizes share the grain already on the page.
                return None;
            }
            // Fill the view's handle on mount. A different size needs its
            // own mount even if the last view did not need a second pass.
            return Some(
                el().absolute(0., 0.)
                    .size(0., 0.)
                    .key(format!("measure-song-{w}-{h}"))
                    .on_mount(move |s: &mut State, tx| {
                        let changed = poll(s, tx);
                        if !changed
                            && bound.size().0 > 0
                            && s.song
                                .light
                                .pixels()
                                .is_some_and(|p| p.signature() == bound.signature())
                        {
                            tx.live_only();
                        }
                    }),
            );
        }
    }
    ((resized || !known) && s.scene.song_there()).then(|| {
        let first = pending && s.song.made.is_none();
        el().absolute(0., 0.)
            .size(0., 0.)
            .key("measure-song")
            .on_mount(move |s: &mut State, tx| {
                poll(s, tx);
                // An extra layout can bring this first poll forward. Paint
                // the thumbnail now, but sample the cover at the usual poll.
                if first && art::playing_thumbnail_only(s) {
                    s.song.made = None;
                }
            })
    })
}

#[cfg(test)]
mod tests;
