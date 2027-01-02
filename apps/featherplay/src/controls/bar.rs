//! The player bar: a card that floats over the foot of the window, with the
//! song at the left, its transport and its line in the middle and the tools at
//! the right. The times stand beside the line. Everything has a fixed place at
//! each width. What a width has no room for is in More.

mod aside;

use featherplay_controller::catalog::Source;
use featherplay_controller::controller::Action;
use featherplay_core::model::{ArtistId, ArtistRef, RepeatMode, Track};
use featherplay_core::tr;
use rune::{BlendMode, Color, Cx, El, Live, Tx, canvas_live, el, row, text};

use super::beside::{self, Line};
use super::panels::{self, Panel};
use super::words::Whys;
use super::{light, more, order, sliders, visualizer, volume};
use crate::imports::Heard;
use crate::ui::parts::button::{self, On, PLAY, Spot};
use crate::ui::parts::{self, Can, Glyph, Inks, Say, float};
use crate::ui::size::Class;
use crate::ui::tokens::{self, Type};
use crate::ui::{font, motion, parts::slide::Kind};
use crate::{Page, State, lyrics, rooms, search};

/// The target of a round button.
pub(super) const TOOL: (f32, f32) = (36., 40.);
/// Between the song's line and the time on either side of it.
const BESIDE: f32 = 12.;
/// Space after the song title, still inside its button.
pub(super) const TITLE_PAD: f32 = 10.;

/// Where everything stands, from the left and the top edge of the bar.
#[derive(Clone, Copy)]
pub(super) struct Places {
    pub class: Class,
    pub width: f32,
    pub(super) window: f32,
    /// The middle of the cover, the song's words and the tools.
    pub(super) middle: f32,
    /// The left end of the song's line, and its length. Without the times it
    /// is as long as the row they share (`timed`).
    pub line: (f32, f32),
    /// The room of a time beside it, none in a narrow bar.
    clock: f32,
    /// The most the song's name may take.
    pub(super) name: f32,
    /// Where both lines of the name begin.
    text_x: f32,
    /// Distances from Play to each pair of buttons, by their centres.
    skip: f32,
    shuffle: f32,
    outside: f32,
}

impl Places {
    /// In a window of this width.
    pub(super) fn new(window: f32) -> Self {
        // Ten points after the title inside the target and ten before the clock.
        const CLEAR: f32 = TITLE_PAD + 10.;
        const INSETS: f32 = 94. + CLEAR;
        // Keep the short retry message and its button together.
        const LEAST: f32 = 144.;
        // A long name stops here in a large window, and its help has all of it.
        const NAMES: f32 = 400.;
        let class = Class::of(window);
        let width = (window - 2. * class.bar_gap()).max(1.);
        let line = match class {
            Class::Narrow => width - 28.,
            // At 276 the three buttons on each side still have 40 points each.
            Class::Medium => (width - 2. * (INSETS + LEAST)).clamp(276., 300.),
            // At 1040 the name has reached 244 points. Grow the line from
            // its 300 points without taking any of that space back.
            _ => ((2. * (width * 0.185).round()).min(600.) + 40.).min(width - 2. * (INSETS + 244.)),
        };
        let side = ((width - line) * 0.5).floor();
        let (text_x, name) = match class {
            Class::Narrow => (72., width - 268.),
            _ => {
                // At 800 the words come eight points closer to the cover.
                let inset = INSETS.min(side - LEAST);
                (inset - CLEAR, (side - inset).min(NAMES))
            }
        };
        // Like starts at least six points after the song target. The seven
        // buttons share the space equally, allowing for the larger Play.
        let extra = (PLAY - TOOL.0) * 0.5;
        let step = (((line * 0.5 - 14.).max(124.) - extra) / 3.).min(44.);
        Self {
            class,
            width,
            window,
            middle: if class == Class::Narrow { 34. } else { 46. },
            line: (side, line),
            clock: 0.,
            name: name.floor(),
            text_x,
            skip: extra + step,
            shuffle: extra + 2. * step,
            outside: extra + 3. * step,
        }
    }

    /// With the times of a song beside its line. Both have the room of its
    /// length, the longest they show, so the line stays while it plays.
    pub(super) fn timed(mut self, end: &str) -> Self {
        if !self.narrow() {
            let figures: String = end
                .chars()
                .map(|c| if c.is_ascii_digit() { '0' } else { c })
                .collect();
            self.clock = beside::wide(&figures, Type::Clock);
            self.line.0 += self.clock + BESIDE;
            self.line.1 -= 2. * (self.clock + BESIDE);
        }
        self
    }

    /// The middle of the song's line, from the bar's top edge.
    fn line_middle(&self) -> f32 {
        if self.narrow() { 66. } else { 73. }
    }

    fn narrow(&self) -> bool {
        self.class == Class::Narrow
    }

    /// Whether the heart stands in the bar.
    pub(super) fn likes(&self) -> bool {
        !self.narrow()
    }

    /// A button this far from the bar's right end.
    fn before_edge(&self, right: f32) -> f32 {
        self.width - right - TOOL.0
    }

    pub(super) fn more(&self) -> f32 {
        self.before_edge(if self.narrow() { 6. } else { 12. })
    }

    fn queue(&self) -> f32 {
        self.before_edge(52.)
    }

    /// None in a narrow bar, whose volume is in More.
    pub(super) fn volume(&self) -> Option<f32> {
        (!self.narrow()).then(|| self.before_edge(100.))
    }

    /// The left and the top edge of the volume's capsule. Its foot lies on the
    /// button, middle on middle.
    pub(super) fn capsule(&self) -> Option<[f32; 2]> {
        let (wide, high) = volume::SIZE;
        let left = self.volume()? + (TOOL.0 - wide) * 0.5;
        Some([left, self.middle + wide * 0.5 - high])
    }

    /// The middle of Play and of what stands beside it.
    fn play(&self) -> (f32, f32) {
        if self.narrow() {
            (self.width - 138. - 21., 34.)
        } else {
            (self.width * 0.5, 34.)
        }
    }

    /// A button this far to either side of Play, by its middle.
    fn beside_play(&self, distance: f32) -> (f32, f32) {
        let (x, y) = self.play();
        (x + distance - TOOL.0 * 0.5, y)
    }

    /// From the middle of Play to the outside edge of Lyrics or Like.
    pub(super) fn transport_radius(&self) -> f32 {
        self.outside + TOOL.0 * 0.5
    }

    /// The middles of the cover and of what turns Shuffle on, as shares of the
    /// width. The song's colour and Shuffle's wave begin there.
    fn along(&self) -> [f32; 2] {
        let (side, inset) = self.cover();
        let shuffle = if self.narrow() {
            self.more() + TOOL.0 * 0.5
        } else {
            self.play().0 - self.shuffle
        };
        [inset + side * 0.5, shuffle].map(|x| x / self.width)
    }

    /// The cover's side, and its distance from the bar's edges.
    fn cover(&self) -> (f32, f32) {
        if self.narrow() {
            (48., 10.)
        } else {
            (64., 14.)
        }
    }

    /// Where the song's words begin, and their two lines.
    fn words(&self) -> (f32, f32) {
        (self.text_x, if self.narrow() { 12. } else { 24. })
    }

    /// The top of the second one.
    pub(super) fn second(&self) -> f32 {
        self.words().1 + 24.
    }

    fn title(&self) -> Type {
        if self.narrow() {
            Type::SmallBarTitle
        } else {
            Type::BarTitle
        }
    }
}

/// The bar's own rectangle in a window of this size: x, y, width and height.
/// What stands above the bar asks for its top here.
pub(crate) fn outer((width, height): (f32, f32)) -> [f32; 4] {
    let p = Places::new(width);
    let x = ((width - p.width) * 0.5).floor();
    [x, height - p.class.foot(), p.width, p.class.bar()]
}

/// Over this much above the bar a page goes out.
const GOES: f32 = 14.;

/// The end of a page at the bar, from `left` to the window's edge, in what begins
/// at `top` and holds all of the page but its ground. A shelf runs to
/// that edge and on under the bar, and would show in the gap beside it. The page
/// goes out just above the bar, over its whole width, and is gone beside it. What
/// passes under the bar stays for its glass. `ground` covers the page. Without one
/// the page is cut out, down to its own ground, which lets the desktop's material
/// through and so can't be laid a second time. `rides` takes along what goes with
/// the sidebar's edge. Rune gives what holds a cut a surface of its own, so that is
/// only for glass, and any other page ends by itself (`page_stop`).
pub(crate) fn page_end(
    window: (f32, f32),
    (left, top): (f32, f32),
    ground: Option<Color>,
    rides: impl Fn(El) -> El,
) -> Vec<El> {
    let [x, y, w, _] = outer(window);
    let corner = if Class::of(window.0) == Class::Narrow {
        16.
    } else {
        20.
    };
    let foot = window.1 - y;
    let place = |key: &str, x: f32, y: f32, w: f32, h: f32| {
        let place = el().key(format!("page-end-{key}"));
        let place = place.absolute(x, y - top).size(w, h);
        place.inert().a11y_hidden()
    };
    let ink = ground.unwrap_or(Color::BLACK);
    // Wider by what that edge travels, as the page's ground is.
    let wide = window.0 - left + crate::shell::TRAVEL;
    let over = place("over", left, y - GOES, wide, GOES)
        .linear_gradient(std::f32::consts::PI, [(0., ink.alpha(0.)), (1., ink)]);
    let right = x + w - corner;
    let beside = [("left", left, x + corner), ("right", right, window.0)]
        .into_iter()
        .filter(|(_, from, to)| to > from)
        .map(|(part, from, to)| place(part, from, y, to - from, foot).fill(ink));
    let ends = [rides(over)].into_iter().chain(beside);
    let mode = if ground.is_some() {
        BlendMode::Normal
    } else {
        BlendMode::DstOut
    };
    ends.map(|end| end.blend_mode(mode)).collect()
}

/// How far above its usual end a page is gone that nothing can take away and no
/// glass shows, and over how much.
pub(crate) fn page_stop(width: f32) -> (f32, f32) {
    let class = Class::of(width);
    (class.foot() - class.page_end(), GOES)
}

/// The cover in a window of this size, which the song's page grows out of: its
/// left and its top edge, and its side.
pub(crate) fn cover_slot(window: (f32, f32)) -> [f32; 3] {
    let [x, y, ..] = outer(window);
    let (side, inset) = Places::new(window.0).cover();
    [x + inset, y + inset, side]
}

/// The middle of that cover, which a menu of the song opens out of.
pub(crate) fn cover_middle(window: (f32, f32)) -> (f32, f32) {
    let [x, y, side] = cover_slot(window);
    (x + side * 0.5, y + side * 0.5)
}

pub(crate) fn play_middle(width: f32) -> f32 {
    let p = Places::new(width);
    ((width - p.width) * 0.5).floor() + p.play().0
}

/// What the song's page lends the bar while it is out.
pub(crate) struct Lit {
    /// How far the page is out, whose colour the bar takes.
    pub page: Live<f32>,
    /// The cover is on the page, and a small place with the way back stands
    /// for it.
    pub place: Option<Place>,
}

/// Every value follows the cover, so it goes the same way back.
pub(crate) struct Place {
    pub seen: Live<f32>,
    /// How much of the cover is still there, where nothing may travel.
    pub cover: Option<Live<f32>>,
    /// From the cover's size down to its own.
    pub scale: Live<f32>,
    pub arrow: Live<f32>,
    /// How much closer the song's words stand.
    pub words: Live<[f32; 2]>,
    /// Its tone at rest and under the pointer.
    pub tones: [Color; 2],
}

/// The side of that place, and how much closer the song's words come to it.
pub(crate) fn place(window: f32) -> (f32, f32) {
    let p = Places::new(window);
    if p.narrow() {
        (36., 8.)
    } else {
        // Stop at the old cover's edge, leaving room for a skip back.
        let (side, inset) = p.cover();
        (44., p.text_x - inset - side)
    }
}

/// The middle of the button Up next opens out of. Under 800 that is More.
pub(crate) fn queue_middle(window: (f32, f32)) -> (f32, f32) {
    let [x, y, ..] = outer(window);
    let p = Places::new(window.0);
    let left = if p.narrow() { p.more() } else { p.queue() };
    (x + left + TOOL.0 * 0.5, y + p.middle)
}

pub(crate) fn measured(text: &str, size: f32, weight: f32) -> f32 {
    rune::text::measure(text, &[], font(size, weight), None)
        .0
        .ceil()
}

/// Menus find the edge above a button by this.
pub(super) fn lid_key(button: &str) -> String {
    format!("{button}-lid")
}

/// Show a clipped message whole above itself.
pub(super) fn cut_label(s: &State, label: El, text: &str) -> El {
    if s.settings.tooltips {
        label.help_when_truncated(text)
    } else {
        label
    }
}

/// Marks the bar's top edge over a control, where its menu begins.
pub(super) fn lid(s: &State, key: &str, base: El, top: f32) -> El {
    let lid = lid_key(key);
    let base = if s.settings.tooltips {
        base
    } else {
        base.help("")
    };
    base.child(
        el().key(lid)
            .absolute(0., -top)
            .w_full()
            .h(1.)
            .inert()
            .a11y_hidden(),
    )
}

/// The buttons of one view of the bar.
struct Tools<'a> {
    s: &'a State,
    inks: Inks,
}

impl Tools<'_> {
    /// `at` is its left edge and its middle.
    fn round(
        &self,
        spot: Spot,
        at: (f32, f32),
        say: Say<'_>,
        glyph: Glyph,
        on: On,
        act: impl Fn(&mut State, &mut Tx) + 'static,
    ) -> El {
        let base = button::round(&self.s.look, self.inks, spot, say, glyph, on);
        self.place(base, at, say, act)
    }

    /// The same for what is about the song that plays.
    fn of_song(
        &self,
        spot: Spot,
        at: (f32, f32),
        say: Say<'_>,
        glyph: Glyph,
        on: On,
        act: impl Fn(&mut State) + 'static,
    ) -> El {
        let base = button::round(&self.s.look, self.inks, spot, say, glyph, on);
        let base = self.lay(base, at, say);
        if say.can == Can::Yes {
            super::of_song(base, move |s, _| act(s))
        } else {
            base
        }
    }

    fn lay(&self, base: El, at: (f32, f32), say: Say<'_>) -> El {
        let top = at.1 - TOOL.1 * 0.5;
        lid(self.s, say.key, base, top).absolute(at.0, top)
    }

    fn place(
        &self,
        base: El,
        at: (f32, f32),
        say: Say<'_>,
        act: impl Fn(&mut State, &mut Tx) + 'static,
    ) -> El {
        let base = self.lay(base, at, say);
        if say.can == Can::Yes {
            base.on_press(act)
        } else {
            base
        }
    }
}

fn transport(b: &Tools<'_>, p: &Places, whys: &Whys) -> Vec<El> {
    let s = b.s;
    let player = s.player.as_deref().filter(|p| p.current.is_some());
    let (play_x, y) = p.play();
    // From the middle of Play, each by its own middle. A narrow bar has only
    // Next beside it.
    let wide = |x: f32| (!p.narrow()).then(|| p.beside_play(x));
    let (shuffle, previous, repeat) = (wide(-p.shuffle), wide(-p.skip), wide(p.shuffle));
    let next = wide(p.skip).unwrap_or((p.before_edge(96.), y));
    let mut out = Vec::new();
    let moves = s.controls.moves();
    let order = |say: Say<'_>, on, glyph| {
        let inks = (&s.look, b.inks, s.theme.dark);
        order::button(
            inks,
            (&s.controls.followers, &moves, |m| &m.order),
            say,
            on,
            glyph,
        )
    };
    let episode = order::is_episode(s.current());
    let jump = |at, key, name, glyph, delta| {
        let name = s.tr(name);
        let say = Say::new(key, &name).can(whys.skip());
        let base = b.lay(order(say, false, glyph), at, say);
        if say.can == Can::Yes {
            super::of_song(base, move |s, _| s.seek_by(delta))
        } else {
            base
        }
    };
    if let Some(at) = shuffle.filter(|_| episode) {
        out.push(jump(
            at,
            "back-15",
            "Back 15 seconds",
            Glyph::Back15,
            -15_000,
        ));
    } else if let Some(at) = shuffle {
        let on = player.is_some_and(|p| p.shuffle);
        let name = s.tr(order::shuffles(on));
        let say = Say::new("shuffle", &name).hint("Ctrl S").can(whys.order());
        let base = order(say, on, Glyph::Shuffle);
        out.push(b.place(base, at, say, move |s, _| {
            s.send(Action::SetShuffle(!on));
        }));
    }
    if let Some(at) = previous {
        let name = s.tr("Previous");
        let say = Say::new("previous", &name)
            .hint("Ctrl ←")
            .can(whys.previous());
        out.push(
            b.of_song(Spot::Skip, at, say, Glyph::Previous, On::Never, |s| {
                s.send(Action::Previous);
            }),
        );
    }
    {
        let side = if p.narrow() { 42. } else { PLAY };
        let heard = crate::imports::bar(s).is_some();
        let playing = heard || player.is_some_and(|p| p.playing);
        let name = s.tr(match (playing, crate::rooms::controls_hidden(s)) {
            (true, true) if !heard => "Pause for you",
            (true, _) => "Pause",
            _ => s.live().map_or("Play", crate::radio::play),
        });
        let space = s.tr("Space");
        let can = if heard {
            Can::Yes
        } else if crate::radio::finished(s.live()).is_some() {
            Can::No(&name)
        } else {
            whys.song()
        };
        let say = Say::new("play", &name).hint(&space).can(can);
        let top = y - side * 0.5;
        let play = button::play(&s.look, say, side, playing, |draw| {
            s.controls.shape(move |m, shape| draw(m.play, shape))
        });
        let play = lid(s, "play", play, top).absolute(play_x - side * 0.5, top);
        let play = crate::prepare::play(play);
        out.push(if heard {
            play.on_press(crate::imports::listened)
        } else if player.is_some() && can == Can::Yes {
            play.on_press(|s: &mut State| {
                s.send(Action::Toggle);
            })
        } else {
            play
        });
    }
    let name = s.tr("Next");
    let why;
    let can = if player.is_some_and(|p| !p.can_next()) {
        why = s.tr("Nothing up next");
        Can::No(&why)
    } else {
        whys.skip()
    };
    let say = Say::new("next", &name).hint("Ctrl →").can(can);
    out.push(
        b.of_song(Spot::Skip, next, say, Glyph::Next, On::Never, |s| {
            s.send(Action::Next);
        }),
    );
    if let Some(at) = repeat.filter(|_| episode) {
        out.push(jump(
            at,
            "forward-30",
            "Forward 30 seconds",
            Glyph::Forward30,
            30_000,
        ));
    } else if let Some(at) = repeat {
        let mode = player.map_or(RepeatMode::Off, |p| p.repeat);
        let (name, glyph) = order::repeats(mode);
        let name = s.tr(name);
        let say = Say::new("repeat", &name).hint("Ctrl R").can(whys.order());
        let on = mode != RepeatMode::Off;
        let base = order(say, on, glyph);
        out.push(b.place(base, at, say, move |s, _| {
            s.send(Action::SetRepeat(mode.next_for(s.live().is_some())));
        }));
    }
    if repeat.is_some() && !episode {
        out.push(lyrics_button(b, p.beside_play(p.outside)));
    }
    out
}

/// The tools that stay at the right end, even without a song.
fn tools(b: &Tools<'_>, p: &Places, hidden: &[&str], capsule: Option<[El; 2]>) -> Vec<El> {
    let s = b.s;
    let mut out = Vec::new();
    if let Some(x) = p.volume() {
        let (name, _) = sliders::mute_label(s);
        let say = Say::new("mute", &name);
        let mut inks = b.inks;
        if capsule.is_some() {
            inks = Inks::plain(&s.look);
        }
        if capsule.is_some() || s.look.edge.is_some() {
            inks.ink2 = inks.ink;
        }
        // It is the capsule's foot, and takes all of its width.
        let foot = p.capsule().filter(|_| s.controls.volume_popup.open());
        let (spot, at) = match foot {
            Some([left, top]) => (Spot::Foot, (left, top + volume::SIZE.1 - volume::SIZE.0)),
            None => (Spot::Bar, (x, p.middle - TOOL.1 * 0.5)),
        };
        let base = button::marked(&s.look, inks, spot, say, On::Never, |size, ink| {
            volume::waves(s, [ink, inks.ink], size)
        });
        let button = volume::button(s, base.absolute(at.0, at.1));
        // The slider is next to it for the keyboard too.
        let (ground, slider) = capsule.map(|[a, b]| (a, b)).unzip();
        out.extend(ground);
        out.push(button);
        out.extend(slider);
    }
    if !p.narrow() {
        let open = s.queue_visible();
        let name = s.tr(if open { "Close Up next" } else { "Up next" });
        let on = if open { On::Tone } else { On::Off };
        let say = Say::new("queue", &name);
        let at = (p.queue(), p.middle);
        let button = b.round(Spot::Bar, at, say, Glyph::Queue, on, |s, tx| {
            s.toggle_queue_by(tx);
        });
        out.push(crate::queue::on_button(s, button));
    }
    let opened = s.controls.panel.is_some_and(|open| open.from == "more");
    let name = s.tr("More");
    let on = if opened { On::Tone } else { On::Never };
    let say = Say::new("more", &name);
    let at = (p.more(), p.middle);
    let more = b.round(Spot::Bar, at, say, Glyph::More, on, |s, tx| {
        panels::open_by(s, tx, Panel::More, "more");
    });
    let mut more = more.expanded(opened);
    if !hidden.is_empty() {
        let hidden = hidden.join(", ");
        more = more.description(&hidden).child(
            el().key("more-dot")
                .absolute(TOOL.0 - 13., 9.)
                .size(7., 7.)
                .radius(3.5)
                .fill(b.inks.ink)
                .inert()
                .a11y_hidden(),
        );
        if s.settings.tooltips {
            more = more.help(&name).help_row(hidden);
        }
    }
    out.push(more);
    out
}

/// The heart stands just outside Shuffle, opposite Lyrics.
fn heart(b: &Tools<'_>, p: &Places, whys: &Whys) -> Option<El> {
    p.likes().then(|| {
        let like = more::like(b.s, whys);
        let say = Say::new("like", &like.name).can(whys.song());
        let at = p.beside_play(-p.outside);
        let (now, moves) = (&b.s.controls.followers, b.s.controls.moves());
        // On its way out it still has to be seen.
        let fills = say.can == Can::Yes && (like.on != On::Off || moves.like > 0.);
        let glyph = if fills { Glyph::Heart } else { like.glyph };
        let base = button::round(&b.s.look, b.inks, Spot::Bar, say, glyph, like.on);
        let mut base = b.lay(base, at, say);
        if say.can == Can::Yes {
            base = super::of_current_rating(base, |s, _| more::toggle_like(s));
        }
        if !fills {
            return base;
        }
        const SIDE: f32 = 19.;
        let ink = b.inks.ink;
        let place = |el: El| {
            el.absolute((TOOL.0 - SIDE) * 0.5, (TOOL.1 - SIDE) * 0.5)
                .size(SIDE, SIDE)
                .inert()
                .a11y_hidden()
        };
        // Drawn while it fills, and an icon like the others once it is full.
        let filling = now.shape(&moves, move |m, shape| {
            if m.like >= 1. {
                return shape;
            }
            button::heart(shape, SIDE, 0.4 + 0.6 * m.like, ink)
        });
        let full = Glyph::Liked.el(SIDE, ink);
        let full = full.live_opacity(&now.live(&moves, |m| f32::from(m.like >= 1.)));
        let filling =
            canvas_live(&filling).live_opacity(&now.live(&moves, |m| (2.5 * m.like).min(1.)));
        base.child(place(filling)).child(place(full))
    })
}

/// Where the words are not on the page, its tip shows the line that is sung.
fn lyrics_button(b: &Tools<'_>, at: (f32, f32)) -> El {
    let inks = b.inks;
    b.s.song
        .bar_lyrics
        .view("bar-lyrics-slot", move |s: &State, _: &mut Cx<State>| {
            // The tip still measures from the top of the bar.
            let b = Tools { s, inks };
            lyrics_switch(&b, at, &Whys::new(s)).absolute(0., 0.)
        })
        .absolute(at.0, at.1 - TOOL.1 * 0.5)
        .size(TOOL.0, TOOL.1)
}

fn lyrics_switch(b: &Tools<'_>, at: (f32, f32), whys: &Whys) -> El {
    let s = b.s;
    let on = lyrics::on_page(s) || lyrics::on_side(s);
    let name = lyrics::toggle_label(s);
    let reason;
    let can = if s.live().is_some() {
        reason = s.tr(crate::radio::NO_LYRICS);
        Can::No(&reason)
    } else if !s.settings.lyrics {
        reason = s.tr("Lyrics are off in Settings");
        Can::No(&reason)
    } else if lyrics::none(s) {
        reason = s.tr(lyrics::missing());
        Can::No(&reason)
    } else {
        whys.song()
    };
    let say = Say::new("bar-lyrics", &name).hint("Ctrl L").can(can);
    let lit = if on { On::Tone } else { On::Off };
    let base = b.round(Spot::Bar, at, say, Glyph::Lyrics, lit, |s, _| {
        lyrics::from_bar(s);
    });
    if let Can::No(why) = can
        && s.live().is_some()
    {
        return base.help(s.theme.tooltip(why));
    }
    if can != Can::Yes {
        return base;
    }
    let sung = lyrics::sung(s).filter(|_| s.settings.tooltips && !on);
    let base = match sung {
        Some(line) => base.help_row(line),
        None => base,
    };
    // Lines are only looked up while something shows them.
    base.on_hover_change(|s: &mut State, over, _| lyrics::peek(s, over))
        .on_focus_change(|s: &mut State, on, tx| lyrics::peek(s, on && tx.focus_visible()))
}

/// No queue action is implied by an empty player. In a room the host
/// supplies the music, and offline the catalogue has to come back first.
fn empty(s: &State, p: &Places) -> El {
    let look = &s.look;
    let high = p.class.bar();
    const ACTION: f32 = 208.;
    let offline = matches!(&*s.source(), Source::Unreachable);
    let status = s.tr(if offline {
        "Offline"
    } else {
        "Nothing playing"
    });
    let glyph = if offline { Glyph::Offline } else { Glyph::Note };
    let compact = p.window < 400.;
    let (left, gap) = if compact {
        (12., 8.)
    } else if p.narrow() {
        (18., 12.)
    } else {
        (26., 12.)
    };
    let room = p.volume().unwrap_or_else(|| p.more()) - 6. - left;
    // Keep the action on Play until the status needs more space. Then
    // move it right and shrink it to 80 points before cutting the status.
    let label = row()
        .h(high)
        .min_w((p.play().0 - ACTION / 2. - left - gap).max(0.))
        .max_w(room - gap - 80.)
        .gap(gap)
        .center_y()
        .child(glyph.el(24., look.ink2).a11y_hidden())
        .child(parts::say(&status, p.title(), look.ink2).help_when_truncated(&status));
    let pill = |say, glyph| {
        if compact {
            button::pill(look, say, false, None).px(8.)
        } else {
            button::pill(look, say, false, glyph)
        }
    };
    let action = if rooms::following(s) {
        if s.page == Page::Room {
            let name = rooms::label(s);
            parts::say(&name, Type::Button, look.ink2).help_when_truncated(&name)
        } else {
            let say = s.tr("Room details");
            pill(Say::new("bar-room", &say), Some(Glyph::People)).on_press(rooms::details)
        }
    } else if offline {
        let say = s.tr("Try again");
        pill(Say::new("bar-retry", &say), None).on_press(|s: &mut State| {
            s.send(Action::Reconnect);
        })
    } else {
        let say = s.tr("Find music");
        pill(Say::new("bar-find", &say), Some(Glyph::Search)).on_press(
            |s: &mut State, tx: &mut Tx| {
                // Ctrl K in Settings searches settings. This always finds music.
                if s.library() == Page::Settings {
                    s.navigate(Page::Home);
                }
                search::focus(s, tx);
            },
        )
    };
    row()
        .key("bar-empty")
        .absolute(left, 0.)
        .size(room, high)
        .gap(gap)
        .child(label)
        .child(
            row()
                .size(ACTION, high)
                .shrink()
                .center()
                .child(action.shrink()),
        )
}

/// The cover and the two lines beside it open the song.
fn song(
    b: &Tools<'_>,
    p: &Places,
    track: &Track,
    line: &Line,
    under: Option<El>,
    lit: Option<&Lit>,
) -> El {
    let s = b.s;
    let look = &s.look;
    let (side, cover) = p.cover();
    let (text_x, title_y) = p.words();
    let name = track.display_title();
    let room = if p.narrow() && track.is_live() {
        p.name
    } else {
        beside::wide(&name, p.title()).max(line.end()).min(p.name)
    };
    let out = lit.and_then(|lit| lit.place.as_ref());
    // Measure at rest. The names move up to eight points on a skip and
    // towards the arrow as the cover leaves. Neither moves the target.
    let right = text_x + room + TITLE_PAD;
    // In a narrow bar stop where the seek line's target starts.
    let (bottom, inset, corner) = if p.narrow() {
        (57., 5., 11.)
    } else {
        (p.class.bar() - 8., 8., 12.)
    };
    let cover = cover - inset;
    let title = p.title();
    let ground = el()
        .key("bar-ground")
        .absolute(0., 0.)
        .w_full()
        .h_full()
        .radius(corner)
        .group_fill(look.hover)
        .focus_ring_for("bar-current", 2., 0., b.s.look.ink)
        .inert()
        .a11y_hidden();
    let by = line.artists();
    let label = tr!("Now playing: {}", name);
    let up = s.page.is_stage();
    let exit = (lyrics::immersive(s) && !lyrics::karaoke(s)).then(|| s.tr("Exit full screen"));
    let say = Say::new("bar-current", exit.as_deref().unwrap_or(&label));
    let base = parts::target(look, say, false);
    let cut = room >= p.name;
    let mut base = parts::felt(base, 1.)
        .absolute(inset, inset)
        .size(right - inset, bottom - inset)
        .radius(corner)
        .no_focus_ring()
        .press_group()
        .description(by)
        .expanded(up)
        .on_secondary_press(crate::menus::opener::secondary(|s| {
            if let Some(track) = s.current().cloned() {
                s.open_track_menu(track, s.source());
            }
        }))
        .on_press(|s: &mut State| {
            if lyrics::leave_alone(s) {
                // The words had the page. The cover comes out to them.
            } else if s.page.is_stage() {
                s.back()
            } else {
                s.navigate(lyrics::destination(s))
            }
        });
    if let Some(exit) = &exit {
        base = base
            .description(format!("{label} {by}"))
            .help(exit.as_str());
    }
    if cut {
        base = base.help(name.as_ref()).help_row(by);
    }
    if cut || exit.is_some() {
        base = lid(s, "bar-current", base, inset);
    }
    base = base.child(ground);
    base = match out {
        Some(out) => {
            let own = place(p.window).0;
            let at = cover + (side - own) * 0.5;
            let [rest, over] = out.tones;
            let ground = el()
                .absolute(0., 0.)
                .size(own, own)
                .radius(if p.narrow() { 9. } else { 10. })
                .fill(rest)
                .group_fill(over)
                .live_scale(&out.scale);
            let ground = match look.edge {
                Some(edge) => ground.border(1., edge),
                None => ground,
            };
            let left = out.cover.as_ref().map(|left| {
                super::cover::view(s, Some(track), side, tokens::radius::BAR_COVER)
                    .absolute(cover, cover)
                    .live_opacity(left)
            });
            base.children(left).child(
                el().key("bar-cover")
                    .absolute(at, at)
                    .size(own, own)
                    .center()
                    .live_opacity(&out.seen)
                    .child(ground)
                    .child(
                        Glyph::Down
                            .el(20., b.inks.ink2)
                            .group_color(b.inks.ink)
                            .live_opacity(&out.arrow),
                    ),
            )
        }
        None => {
            let arrow = if up { Glyph::Down } else { Glyph::Up };
            let response = motion::fade(motion::HOVER);
            base.child(
                look.lift()
                    .cast(super::cover::view(
                        s,
                        Some(track),
                        side,
                        tokens::radius::BAR_COVER,
                    ))
                    .key("bar-cover")
                    .absolute(cover, cover),
            )
            .child(
                el().absolute(cover, cover)
                    .size(side, side)
                    .key("bar-arrow")
                    .radius(tokens::radius::BAR_COVER)
                    .center()
                    .fill(Color::BLACK.alpha(0.42))
                    .group_press()
                    .press_fill(Color::BLACK.alpha(0.6))
                    .press_motion(response, response)
                    .group_opacity(0., 1.)
                    .group_motion(motion::HOVER, motion::HOVER)
                    .child(arrow.el(20., Color::WHITE)),
            )
        }
    };
    let along = |el: El| match out {
        Some(place) => el.live_offset(&place.words),
        None => el,
    };
    // The next song's name is there at once, and then moves to its place.
    let words = el()
        .key("bar-names")
        .absolute(-inset, -inset)
        .live_offset(&s.controls.names.at[0]);
    let words = words.child(along(
        text(name.as_ref())
            .key("bar-title")
            .font(title.style())
            .color(b.inks.ink)
            .truncate()
            .absolute(text_x, title_y)
            .w(room),
    ));
    let second = under.unwrap_or_else(|| credit(s, b.inks, track, room, true));
    let second = second
        .max_w(room.max(line.end()))
        .absolute(text_x, p.second());
    base.child(words.child(along(second)))
}

/// Each credit keeps its own name and destination even when the line shortens.
/// The old line that fades out behind it has the same layout but no targets.
pub(super) fn credit(s: &State, inks: Inks, track: &Track, room: f32, live: bool) -> El {
    let style = Type::SecondLine;
    let plain = |name: &str| parts::say(name, style, inks.ink2).pt(1.);
    let part = |i: usize, artist: &ArtistRef, name: &str| {
        let id = artist.id.as_ref().map(|id| id.0.trim()).unwrap_or_default();
        if !live || !super::page_id(id) {
            return plain(name);
        }
        let key = if i == 0 {
            "bar-artist".to_owned()
        } else {
            format!("bar-artist-{i}")
        };
        let link = parts::target(&s.look, Say::new(&key, name), false)
            .role("link")
            // Leave the strip below the credit to the song, especially
            // above the narrow seek line.
            .h(20.)
            .justify_start()
            .label(&artist.name)
            .help(artist.name.as_str());
        let place = featherplay_controller::place::Place::Artist(ArtistId(id.into()));
        let text = parts::say(name, style, inks.ink2);
        let link = button::name(s, link, text, inks.ink);
        super::of_song(link, move |s, tx| {
            crate::browse::open_credit(s, tx, place.clone())
        })
    };
    super::artist_line(track, style.style(), room, plain, part).h(24.)
}

/// The bar without its parts, and the only place that decides what it is: its
/// corners, its tone, the song's light, its edge and its shadow.
fn ground(s: &State, p: &Places, lit: Option<&Lit>, empty: bool) -> El {
    let look = &s.look;
    #[cfg(all(test, feature = "probe"))]
    let clear = crate::probe::glass::fault() == crate::probe::glass::Fault::ClearBar;
    #[cfg(not(all(test, feature = "probe")))]
    let clear = false;
    let size = (p.width, p.class.bar());
    let corner = if p.narrow() { 16. } else { 20. };
    let bar = el()
        .key("player-bar")
        .size(size.0, size.1)
        .radius(corner)
        .fill(if clear { look.bar.alpha(0.5) } else { look.bar })
        .hit();
    let bar = if clear {
        bar
    } else {
        crate::frosted::Surface::Bar { lit: !empty }.apply(s, bar)
    };
    let over = el()
        .key("bar-edge")
        .absolute(0., 0.)
        .size(size.0, size.1)
        .radius(corner)
        .inert()
        .a11y_hidden();
    if let Some(edge) = look.edge {
        return bar.child(over.border(1., edge));
    }
    let bar = if clear || empty {
        bar
    } else {
        bar.child(light::view(s, size, corner))
    };
    let page = lit.filter(|_| !empty && s.song.bar().is_some()).map(|lit| {
        light::page(s, size, corner)
            .key("bar-page")
            .live_opacity(&lit.page)
    });
    let bar = bar.children(page);
    let depth = look.lift();
    depth.cast(bar).child(depth.rim(over))
}

/// The times on either side of the line, on its middle.
fn times(
    s: &State,
    inks: Inks,
    p: &Places,
    heard: Option<&Heard<'_>>,
    end: &str,
) -> Option<[El; 2]> {
    if p.narrow() || (heard.is_none() && s.live().is_some()) {
        return None;
    }
    let (x, wide) = p.line;
    let place = |key, x: f32| {
        row()
            .key(key)
            .absolute(x, p.line_middle() - 8.)
            .size(p.clock, 16.)
            .inert()
    };
    let last = || parts::say(end, Type::Clock, inks.ink2);
    let (left, right, now, last) = if let Some(heard) = heard {
        let now = parts::say(&aside::said(heard.at), Type::Clock, inks.ink2);
        ("bar-heard-now", "bar-heard-end", now, last())
    } else {
        let (live, now) = sliders::clock(s)?;
        let now = text(&now)
            .key("bar-time")
            .font(Type::Clock.style())
            .color(inks.ink2)
            .live_text(live);
        ("bar-now", "bar-last", now, last().key("bar-end"))
    };
    Some([
        place(left, x - BESIDE - p.clock).justify_end().child(now),
        place(right, x + wide + BESIDE).child(last),
    ])
}

/// The sound stays on the page while the controls are away.
pub(crate) fn foot(s: &State, cx: &Cx<State>) -> Option<El> {
    let window = cx.window_size();
    let [x, y, ..] = outer(window);
    let p = Places::new(window.0).timed(&sliders::end(s));
    let place = el().absolute(x, y).size(p.width, p.class.bar()).inert();
    Some(place.child(visualizer::view(s, cx, &p, true)?))
}

pub(crate) fn bar(s: &State, cx: &mut Cx<State>, lit: Option<Lit>) -> El {
    // The seek line moves without a view, and its value would be old for the first question
    // of a screen reader. Reading this builds one as it connects.
    cx.a11y_active();
    let look = &s.look;
    let window = cx.window_size();
    let [x, y, ..] = outer(window);
    let heard = crate::imports::bar(s);
    let end = heard.as_ref().map_or_else(|| sliders::end(s), aside::end);
    let p = Places::new(window.0).timed(&end);
    s.controls.window.set(window.0);
    let still = cx.is_reduced_motion();
    // Up next can close under a still pointer. A listener for that would build
    // the window once more.
    let queue_tip = s.controls.queue_tip.get() && s.queue_visible();
    s.controls.queue_tip.set(queue_tip);
    let tips = if s.controls.bar_tip || queue_tip {
        look.tip(light::tone(s))
    } else {
        *look
    };
    cx.help_look(float::tips(&tips, window.0));
    let inks = Inks::lit(look);
    let b = Tools { s, inks };
    let whys = Whys::new(s);
    s.controls.followers.clear();
    let line = Line::new(s, &p);
    let (mut under, hidden) = line.view(s, inks, &p);
    s.controls.along.set(p.along());
    let kind = if p.narrow() { Kind::Edge } else { Kind::Seek };
    let seek_y = p.line_middle() - kind.axis();
    let visual = visualizer::view(s, cx, &p, false);
    let card = visualizer::card_ink(s);
    let (visual, moving) = if card.is_some() {
        (None, visual)
    } else {
        (visual, None)
    };
    // In the order the eye reads, which is the one the keyboard goes in.
    let playing = match (&heard, s.current()) {
        (Some(heard), _) => Some((aside::song(&b, &p, heard), aside::line(inks, &p, heard))),
        (_, Some(track)) => {
            let time = if let Some(state) = s.live() {
                let badge = crate::radio::transport(state, inks.ink, still);
                if p.narrow() {
                    under = Some(badge);
                    el()
                } else {
                    row()
                        .key("bar-station")
                        .absolute(p.line.0, p.line_middle() - 9.)
                        .size(p.line.1, 18.)
                        .center()
                        .child(badge)
                }
            } else {
                sliders::seek(s, inks, &p, &whys, still).absolute(p.line.0, seek_y)
            };
            Some((song(&b, &p, track, &line, under, lit.as_ref()), time))
        }
        _ => None,
    };
    let ground = ground(s, &p, lit.as_ref(), playing.is_none());
    let contents = if let Some((song, seek)) = playing {
        el().key("bar-song")
            .absolute(0., 0.)
            .size(p.width, p.class.bar())
            .child(song)
            .children(heart(&b, &p, &whys))
            .children(transport(&b, &p, &whys))
            .child(seek)
            .children(
                times(s, inks, &p, heard.as_ref(), &end)
                    .into_iter()
                    .flatten(),
            )
            .children(
                (p.narrow() && !order::is_episode(s.current()))
                    .then(|| lyrics_button(&b, (p.before_edge(46.), p.middle))),
            )
    } else {
        empty(s, &p)
    };
    let bar = crate::wheel::bounded(ground, sliders::wheel)
        .children(visual)
        .child(motion::answers(contents, still))
        .children(tools(&b, &p, &hidden, volume::view(s, &p, [x, y], still)))
        .children(volume::number(s, &p));
    s.controls.beside.drew(line);
    // During the return the card comes up underneath the same canvas.
    let bar = if let (Some(level), Some(moving)) = (card, moving) {
        el().size(p.width, p.class.bar())
            .child(bar.absolute(0., 0.).live_opacity(level))
            .child(moving)
    } else {
        bar
    };
    around(s, window.0, [x, y], p.class, bar)
}

/// Catch presses in the gaps too, without making the whole bar a button.
fn around(s: &State, width: f32, [x, y]: [f32; 2], class: Class, bar: El) -> El {
    let around = el()
        .key("bar-around")
        .absolute(0., y)
        .size(width, class.foot())
        .on_press(|_: &mut State, tx: &mut Tx| tx.live_only())
        .role("group");
    // A row held over it scrolls the list it came from, and the wheel does not.
    around
        .on_hover_change(|s: &mut State, over, _| s.controls.bar_tip = over)
        .on_unmount(|s: &mut State, _| s.controls.bar_tip = false)
        .hit()
        .wheel_scrolls(crate::wheel::dragged(s))
        .on_wheel(|_: &mut State, _, _| true)
        .child(bar.absolute(x, 0.))
}
