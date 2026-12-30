//! What is on screen, decided in one place: where the song is, what leaves and
//! what arrives, in which order the layers are drawn, which of them takes the
//! input and where the focus goes. Screens hand in their content and read no
//! other progress than what `Frame` gives them.
//!
//! The library is always there and the song lies over it. Bottom to top:
//! library, the sidebar's drawer, the song, the player bar. Up next is one
//! surface, a panel over the library or a card over the song. It lies on
//! whichever of the two is in front. Menus and notes come after those. Every
//! picture follows from the positions of a few movements, so turning round goes
//! on from what is drawn.
//!
//! The view is built when a movement starts, turns or rests, laid out for where
//! things are going. In between, `poll` moves what was built through the values
//! handed out by `Frame::follow`, and builds nothing.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use rune::live::LiveValue;
use rune::{Align, Cx, El, Live, Side, Tx, col};

use crate::ui::motion::{Followers, Motion, Tick, speed};
use crate::ui::parts::opening::{self, Opening};
use crate::ui::size::Class;
use crate::{Page, State, home, lyrics, preferences};

/// Where the song is, from the smallest to the largest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd)]
pub(crate) enum Place {
    Bar,
    /// Beside the library. In a narrow window that is all of it. No screen
    /// asks for it yet.
    Beside,
    Whole,
}

/// What the song shows, one at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum View {
    Cover,
    Lyrics,
    UpNext,
}

/// A focused element, and whether it showed its ring.
type Focus = (String, bool);

/// Where a page is, or was left. The history entry shares it with the scene,
/// which keeps it up to date while the page is there.
#[derive(Clone, Default)]
pub(crate) struct Spot(Rc<RefCell<Left>>);

#[derive(Clone, Default)]
struct Left {
    offset: f32,
    focus: Option<Focus>,
    /// What was searched for in the page itself, which decides its list.
    find: String,
}

struct Return {
    to: Left,
    /// What is to get the focus. Rune scrolls to it when it does.
    focus: Option<Focus>,
    /// Polls left to get there once the page has its content.
    tries: u8,
}

enum Arrival {
    Play,
    WaitingForPlay,
    First,
}

/// Everything the library is built from. It is as it was while this is.
#[derive(Clone, Copy, PartialEq)]
struct Built {
    changes: u64,
    layout: Layout,
    /// The window, and what is taken from the page's right.
    room: [f32; 4],
    look: [f32; 6],
}

pub(crate) struct Scene {
    place: Place,
    view: View,
    /// Where the song was before it took the whole window.
    below: Place,
    library: Page,
    /// Whether the library's page has been entered, and so has its content.
    loaded: bool,
    layout: Cell<Option<Layout>>,
    slides: Cell<Slides>,
    /// What the last view was built for, and what moves in it.
    marks: Cell<Marks>,
    followers: Rc<Followers<At>>,
    /// Counts what may have changed the library: all but the scene's movement.
    changes: u64,
    /// Rune's number for the frame of the last poll, and how many there were.
    frame: u64,
    polls: u64,
    /// The poll the library was last drawn after.
    drawn: Cell<u64>,
    /// What the library was last built from, none if it must not be shown
    /// again, and the number of that build.
    built: Cell<Option<Built>>,
    kept: Cell<u64>,
    /// It was built in this view, and `keep` has yet to see it.
    loose: Cell<bool>,
    /// The place at the last poll, and what opened each larger one.
    seen: Place,
    openers: [Option<Focus>; 2],
    /// The same for Up next.
    seen_next: bool,
    /// A key asked for Up next, whether a ring showed or not.
    pub(crate) by_key: bool,
    next_opener: Option<Focus>,
    /// Whether the focus is in the library's page, the song and Up next.
    within: [bool; 3],
    /// The same at the last poll, and what had the focus.
    had_within: [bool; 3],
    had: Option<Focus>,
    spot: Spot,
    /// The page that held focus when navigation began.
    leaving: Option<Spot>,
    /// A keyboard visit whose first controls may still be loading.
    entering: Option<Arrival>,
    returning: Option<Return>,
    /// Set by the window's wheel and buttons. Input of any kind wins over
    /// bringing a page back to its place.
    pub(crate) touched: Rc<Cell<bool>>,
    /// How often the library was built.
    #[cfg(all(test, feature = "probe"))]
    pub(crate) builds: Cell<usize>,
}

impl Default for Scene {
    fn default() -> Self {
        Self {
            place: Place::Bar,
            view: View::Cover,
            below: Place::Bar,
            library: Page::Home,
            loaded: false,
            layout: Cell::default(),
            slides: Cell::default(),
            marks: Cell::default(),
            followers: Rc::default(),
            changes: 0,
            frame: 0,
            polls: 0,
            drawn: Cell::default(),
            built: Cell::default(),
            kept: Cell::default(),
            loose: Cell::default(),
            seen: Place::Bar,
            openers: [None, None],
            seen_next: false,
            by_key: false,
            next_opener: None,
            within: [false; 3],
            had_within: [false; 3],
            had: None,
            spot: Spot::default(),
            leaving: None,
            entering: None,
            returning: None,
            touched: Rc::default(),
            #[cfg(all(test, feature = "probe"))]
            builds: Cell::default(),
        }
    }
}

impl Scene {
    /// The page of the library, also while the song covers it.
    pub(crate) fn library(&self) -> Page {
        self.library
    }

    pub(crate) fn place(&self) -> Place {
        self.place
    }

    pub(crate) fn loaded(&self) -> bool {
        self.loaded
    }

    pub(crate) fn open(&mut self, place: Place, view: View) {
        if place == Place::Whole && self.place != place {
            self.below = self.place;
        }
        self.place = place;
        self.view = view;
        self.changes += 1;
    }

    /// One step back: from the whole window to where the song was before.
    pub(crate) fn close(&mut self) {
        self.place = if self.place == Place::Whole {
            std::mem::replace(&mut self.below, Place::Bar)
        } else {
            Place::Bar
        };
        self.changes += 1;
    }

    /// Whether the song leaves the library to be seen and used, wholly or
    /// beside it, or is on its way to do so.
    fn shows_library(&self) -> bool {
        match self.place {
            Place::Bar => true,
            Place::Beside => self.class() > Class::Narrow,
            Place::Whole => false,
        }
    }

    /// Replace the library's page.
    pub(crate) fn enter(&mut self, page: Page) {
        let spot = std::mem::take(&mut self.spot);
        if self.within[0] {
            self.leaving.get_or_insert(spot);
        }
        self.entering = None;
        self.returning = None;
        self.library = page;
        self.loaded = true;
    }

    /// The account changed. What the library showed is gone, with the way back
    /// to it. The song stays where it is.
    pub(crate) fn forget(&mut self, page: Page) {
        self.library = page;
        self.loaded = false;
        self.built.set(None);
        self.spot = Spot::default();
        self.leaving = None;
        self.entering = None;
        self.returning = None;
        self.openers = [None, None];
        self.next_opener = None;
        self.had = None;
    }

    /// Something other than the scene's movement asks for a new view. A second
    /// poll in one frame follows a handler, which may have changed anything.
    pub(crate) fn polled(&mut self, tx: &Tx, dirty: bool) {
        if std::mem::replace(&mut self.frame, tx.frame_id()) == tx.frame_id() || dirty {
            self.changes += 1;
        }
        self.polls += 1;
    }

    pub(crate) fn spot(&self) -> Spot {
        self.spot.clone()
    }

    /// Bring back where a page was left, once it can be scrolled that far.
    pub(crate) fn restore(&mut self, spot: &Spot) {
        self.touched.set(false);
        self.returning = Some(Return {
            to: spot.0.borrow().clone(),
            focus: None,
            tries: 4,
        });
    }

    /// The page's list gave way to another one, which starts at its top.
    pub(crate) fn at_top(&self) {
        self.spot.0.borrow_mut().offset = 0.;
    }

    /// Keep what was searched for in the page, as it is left.
    pub(crate) fn keep_find(&self, text: &str) {
        self.spot.0.borrow_mut().find = text.to_owned();
    }

    /// Something else takes the focus as the song closes.
    pub(crate) fn forget_opener(&mut self) {
        self.openers = [None, None];
    }

    pub(crate) fn holds_lyrics(&self) -> bool {
        self.slides.get().hold_lyrics()
    }

    /// Whether the song has set out for the whole window, or is still there.
    pub(crate) fn song_there(&self) -> bool {
        self.place != Place::Bar || self.slides.get().rise.value() > 0.
    }

    /// The same for its words, and for Up next beside them.
    pub(crate) fn words(&self) -> Words {
        self.slides.get().words
    }

    pub(crate) fn card(&self) -> Motion {
        self.slides.get().card
    }

    /// Whether Up next is on its way over the song.
    pub(crate) fn next_moves(&self) -> bool {
        let slides = self.slides.get();
        slides.card.moving() || slides.next.moving()
    }

    /// Where everything is that moves.
    pub(crate) fn at(&self) -> At {
        self.slides.get().at()
    }

    pub(crate) fn rise(&self) -> Motion {
        self.slides.get().rise
    }

    pub(crate) fn alone(&self) -> Motion {
        self.slides.get().alone
    }

    /// How far the page is out over the bar.
    pub(crate) fn out(&self) -> f32 {
        let slides = self.slides.get();
        slides.rise.value() * slides.veil.value()
    }

    /// Whether the bar is on its way between its own colour and the page's.
    pub(crate) fn bar_turns(&self) -> bool {
        let slides = self.slides.get();
        self.song_there() && (slides.rise.moving() || slides.veil.moving())
    }

    /// Whether the cover has left the bar, or is still on its way back.
    pub(crate) fn cover_out(&self) -> bool {
        let alone = self.slides.get().alone;
        self.song_there() && !(alone.open() && !alone.moving())
    }

    /// Up next goes at once with the page it lay on in a narrow window, and in
    /// a medium one when the song comes or goes. Between two pages there, the
    /// sidebar follows it, even through a second Back.
    pub(crate) fn close_sheet(&self, song: bool) {
        let class = self.class();
        if class == Class::Narrow || song && class == Class::Medium {
            let mut slides = self.slides.get();
            slides.next.jump(false);
            self.slides.set(slides);
        }
    }

    /// Before the first view it is as wide as the window opens.
    pub(crate) fn class(&self) -> Class {
        self.layout.get().map_or(Class::Wide, |layout| layout.class)
    }

    #[cfg(all(test, feature = "probe"))]
    pub(crate) fn moving(&self) -> bool {
        self.slides.get().moving()
    }

    /// How far Up next is out beside the library.
    pub(crate) fn beside(&self) -> f32 {
        self.slides.get().side.value()
    }

    /// Medium windows give up a rail to the card. Wider pages follow the panel.
    pub(crate) fn page_slide(&self) -> f32 {
        if self.class() == Class::Medium {
            self.slides.get().next.at()[0]
        } else {
            self.beside()
        }
    }
}

impl State {
    /// Whether the library is what the person sees and can use. It stays in the
    /// tree under the song, so whatever acts on its page from outside of it, a
    /// shortcut, a bar over it or a menu, has to ask this first. Replies to
    /// what was asked earlier do not: they go by `State::library`.
    pub(crate) fn library_live(&self) -> bool {
        self.scene.shows_library() && !self.sidebar.open && !self.queue_sheet_open()
    }
}

/// The library's layer, and what is kept in it.
const LAYER: &str = "library-layer";
const LIBRARY: &str = "library-view";

/// What Up next takes of the library's width, and of the song's.
pub(crate) const PANEL: f32 = 400.;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Layout {
    pub class: Class,
    /// Too narrow for anything to stand beside the page: Up next is a card that
    /// a press beside it closes.
    pub compact: bool,
    immersive: bool,
    pub reduced: bool,
    /// The song beside the library.
    beside: f32,
}

impl Layout {
    /// The same arrangement, apart from widths that follow the window.
    fn resembles(self, other: Self) -> bool {
        Self {
            beside: other.beside,
            ..self
        } == other
    }
}

impl Spot {
    pub(crate) fn find(&self) -> String {
        self.0.borrow().find.clone()
    }
}

/// Only the free space beside the words moves straight away on the return to
/// the cover. The rest starts later, while the words are fading.
#[derive(Clone, Copy)]
pub(crate) struct Words {
    room: Motion,
    edge: [Motion; 2],
    /// Positive for the words, negative for the cover.
    from: f32,
    /// The small cover lifts off stationary lines, even on a turn.
    uncover: bool,
    still: bool,
}

impl Default for Words {
    fn default() -> Self {
        let reveal = Motion::paced(speed::REVEAL, speed::REVEAL);
        Self {
            room: reveal,
            edge: [reveal; 2],
            from: -1.,
            uncover: false,
            still: false,
        }
    }
}

impl Words {
    pub(crate) fn open(self) -> bool {
        self.room.open()
    }

    pub(crate) fn moving(self) -> bool {
        self.room.moving() || self.edge.iter().any(|m| m.moving())
    }

    pub(crate) fn uncovering(self) -> bool {
        self.uncover
    }

    pub(crate) fn ink(self) -> f32 {
        self.room.exchange(self.from)
    }

    pub(crate) fn value(self) -> f32 {
        if self.still {
            f32::from(self.ink() > 0.)
        } else {
            self.room.value()
        }
    }

    fn crossing(self) -> f32 {
        if self.still {
            self.value()
        } else {
            (self.edge[0].value() + self.edge[1].value()) * 0.5
        }
    }

    fn jump(&mut self, open: bool) {
        self.room.jump(open);
        for edge in &mut self.edge {
            edge.jump(open);
        }
    }

    fn follow(&mut self, open: bool, tick: Tick, travel: bool, reduced: bool) {
        if !travel {
            self.jump(open);
            return;
        }
        if open != self.open() {
            self.from = self.ink();
            // While the line is visible, keep it on the same side of the mask.
            if !self.moving() || self.from <= 0. {
                self.uncover = open;
            }
        }
        self.still = reduced;
        self.room.step(open, tick);
        for (edge, rate) in self.edge.iter_mut().zip([speed::CLOSE, speed::MARK]) {
            if !open && self.from > 0. {
                // Only a visible line needs time to fade. At phase 6.63835
                // each edge is 99% there, arriving with Reveal.
                let wait = 6.63835 * (1. / speed::REVEAL - 1. / rate);
                edge.after(open, tick, f64::from(wait), rate);
            } else {
                // No wait to make up. Carry the turn at Reveal's pace.
                edge.step(open, tick);
            }
        }
    }
}

/// One movement for each thing that moves on its own.
#[derive(Clone, Copy)]
struct Slides {
    /// The song, up out of the bar.
    rise: Motion,
    /// From beside the library to the whole window.
    whole: Motion,
    /// From the cover to the lyrics, and to Up next.
    words: Words,
    list: Motion,
    /// The room the library makes for Up next, and the song.
    side: Motion,
    card: Motion,
    next: Opening,
    /// The words have the page to themselves, and the cover is in the bar.
    alone: Motion,
    /// How much of the song is seen. With reduced motion it dissolves where it
    /// stands; otherwise this is always whole.
    veil: Motion,
    /// The song has been beside the library since it rose. The library keeps
    /// clear of it until it is gone.
    clear: bool,
}

/// Where each movement is, for what is drawn from it.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct At {
    pub rise: f32,
    pub whole: f32,
    pub words: f32,
    pub cross: f32,
    pub ink: f32,
    pub list: f32,
    pub side: f32,
    pub card: f32,
    /// How far Up next is open, and how far its words are to be seen.
    pub next: [f32; 2],
    pub alone: f32,
    pub veil: f32,
}

impl At {
    /// How far the cover is out of the bar.
    pub(crate) fn out(&self) -> f32 {
        self.rise * (1. - self.alone)
    }
}

impl Default for Slides {
    fn default() -> Self {
        let plain = Motion::default();
        let glide = Motion::paced(speed::REVEAL, speed::REVEAL);
        Self {
            rise: Motion::paced(speed::EXPAND, speed::REVEAL),
            whole: plain,
            words: Words::default(),
            list: plain,
            side: opening::pace(),
            card: opening::pace(),
            next: Opening::default(),
            alone: glide,
            veil: Motion::paced(speed::MARK, speed::MARK),
            clear: false,
        }
    }
}

/// What a view depends on besides where things are: which way each movement
/// goes, whether it has arrived, and whether the library keeps clear.
type Marks = ([(bool, bool); 9], bool, bool);

/// From 0 to 1 without a corner at either end.
pub(crate) fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

/// Rune sends no press to what cannot be seen. What has set out to stay takes
/// them from its first frame.
pub(crate) fn seen(k: f32, stays: bool) -> f32 {
    if stays { k.max(0.002) } else { k }
}

impl Slides {
    fn goals(self) -> [(bool, bool); 9] {
        let of = |m: Motion| (m.open(), m.moving());
        [
            of(self.rise),
            of(self.whole),
            (self.words.open(), self.words.moving()),
            of(self.list),
            of(self.side),
            of(self.card),
            (self.next.open(), self.next.moving()),
            of(self.alone),
            of(self.veil),
        ]
    }

    fn marks(self, layout: Layout) -> Marks {
        // Only a narrow title changes its measure as the words come in.
        // On the way out all sizes release the page at the end of its fade.
        let swaps = layout.class == Class::Narrow || !self.words.open();
        (self.goals(), self.clear, swaps && self.words.ink() > 0.)
    }

    fn at(self) -> At {
        At {
            rise: self.rise.value(),
            whole: self.whole.value(),
            words: self.words.value(),
            cross: self.words.crossing(),
            ink: self.words.ink(),
            list: self.list.value(),
            side: self.side.value(),
            card: self.card.value(),
            next: self.next.at(),
            alone: self.alone.value(),
            veil: self.veil.value(),
        }
    }

    /// The same once everything has come to rest.
    fn end(self) -> At {
        let [rise, whole, words, list, side, card, next, alone, veil] =
            self.goals().map(|(open, _)| f32::from(open));
        At {
            rise,
            whole,
            words,
            cross: words,
            ink: 2. * words - 1.,
            list,
            side,
            card,
            next: [next; 2],
            alone,
            veil,
        }
    }

    /// Whether the song is still seen with its words, or with the line that is
    /// sung under its cover.
    fn hold_lyrics(&self) -> bool {
        self.words.value() > 0. || self.rise.value() > 0.
    }

    fn update(&mut self, s: &State, layout: Layout, tick: Tick, snap: bool) {
        let place = s.scene.place;
        let up = place != Place::Bar;
        let docks = !layout.compact && !layout.immersive;
        let next = !layout.immersive && place != Place::Beside && s.queue_visible();
        // A medium sheet takes input like a narrow one, but the song still
        // fits beside it. Follow the sheet, not the saved wide-window choice.
        let card = if layout.class == Class::Medium {
            up && next
        } else {
            docks && s.queue_open_on(true)
        };
        // The song's own ways are the same in full screen.
        let visible = !snap && !s.hidden;
        let own = visible && !layout.reduced;
        let snap = snap || layout.immersive || s.hidden;
        let travel = !snap && !layout.reduced;
        if up {
            // Out of the bar the song goes straight to its place, and shows
            // its view from the start.
            let gone = self.rise.value() == 0.;
            let words = if place == Place::Whole {
                crate::song::showing(s)
            } else {
                s.scene.view == View::Lyrics
            };
            self.whole
                .follow(place == Place::Whole, tick, travel && !gone);
            self.words
                .follow(words, tick, visible && !gone, layout.reduced);
            self.list
                .follow(s.scene.view == View::UpNext, tick, travel && !gone);
            self.alone.follow(lyrics::karaoke(s), tick, own && !gone);
        } else {
            // On its way down the song stays as it is, apart from what was
            // already moving, so opening it again finds it there.
            self.words
                .follow(self.words.open(), tick, !snap, layout.reduced);
            for slide in [&mut self.whole, &mut self.list, &mut self.alone] {
                slide.follow(slide.open(), tick, travel);
            }
        }
        let gone = !up && (self.rise.value() == 0. || self.veil.value() == 0.);
        if !layout.reduced {
            self.veil.jump(true);
        } else if gone {
            self.veil.jump(false);
        } else {
            self.veil.follow(up, tick, !snap);
        }
        // What dissolves keeps its place until nothing of it is left.
        let rises = up || layout.reduced && !gone && self.veil.moving();
        for (slide, open) in [
            (&mut self.rise, rises),
            (
                &mut self.side,
                docks && s.queue_open_on(false) && place != Place::Beside,
            ),
            (&mut self.card, card),
        ] {
            slide.follow(open, tick, travel);
        }
        if self.rise.value() == 0. {
            // Nobody sees the card yet, so it has nowhere to come from.
            self.card.jump(self.card.open());
        }
        if snap {
            self.next.jump(next);
        } else {
            self.next.step(next, tick, layout.reduced);
        }
        if !up && self.rise.value() == 0. {
            self.words.jump(false);
            self.list.jump(false);
            self.alone.jump(false);
        }
        self.clear = place == Place::Beside || self.clear && self.rise.value() > 0.;
    }

    fn moving(self) -> bool {
        self.goals().iter().any(|&(_, moving)| moving)
    }
}

/// What scrolls in the library's page.
pub(crate) fn list(s: &State) -> String {
    match s.library() {
        Page::Home | Page::Explore | Page::History => home::list_key(&s.home).to_owned(),
        Page::Library | Page::Search | Page::List => format!("browse-{}", s.browse.visit),
        Page::Settings => preferences::list_key(s).to_owned(),
        Page::Room => "room-page".to_owned(),
        Page::Stats => "stats-page".to_owned(),
        Page::Import => "import-page".to_owned(),
        _ => "account-page".to_owned(),
    }
}

pub(crate) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let had = s.scene.had.take();
    let within = s.scene.had_within;
    follow(s, tx, had, within);
    go_back(s, tx);
    s.scene.had = focus(tx);
    s.scene.had_within = s.scene.within;
    let Some(layout) = s.scene.layout.get() else {
        return false;
    };
    let mut slides = s.scene.slides.get();
    let was = slides.at();
    let held = slides.hold_lyrics();
    let closed = !slides.next.open();
    // Nobody sees it move under another window, and Rune draws only where it ends.
    let covered = !tx.window_visible();
    slides.update(s, layout, (&*tx).into(), covered);
    let keys = std::mem::take(&mut s.scene.by_key) || tx.focus_visible();
    if closed && slides.next.open() && keys {
        // The keyboard has it at once.
        slides.next.jump(true);
    }
    s.scene.slides.set(slides);
    if held && !slides.hold_lyrics() {
        lyrics::sync(s);
    }
    if slides.moving() {
        tx.wake_after(Duration::ZERO);
    }
    if slides.at() != was {
        s.scene.followers.at(&slides.at());
    }
    slides.marks(layout) != s.scene.marks.get()
}

fn focus(tx: &Tx) -> Option<Focus> {
    tx.focused().map(|key| (key.to_owned(), tx.focus_visible()))
}

/// A list was scrolled. Only the library's page is of interest.
pub(crate) fn scrolled(s: &State, id: &str, offset: f32) {
    if id == list(s) {
        s.scene.spot.0.borrow_mut().offset = offset;
    }
}

/// A shortcut draws its change at once, and Enter on a button does too. So the
/// first is followed from the key handler, and the second goes by what the
/// last poll saw.
pub(crate) fn key(s: &mut State, tx: &mut Tx) {
    let (had, within) = (focus(tx), s.scene.within);
    follow(s, tx, had, within);
}

/// Note what had the focus before a change, and hand it back after one.
fn follow(s: &mut State, tx: &mut Tx, mut had: Option<Focus>, within: [bool; 3]) {
    let next = s.queue_visible();
    let scene = &mut s.scene;
    // The panel and the card are one, so what is in it keeps the focus as long
    // as it is there.
    let left = within[2] && !next;
    if next && !scene.seen_next {
        scene.next_opener.clone_from(&had);
    } else if scene.seen_next && !next {
        let opener = scene.next_opener.take();
        if (left || tx.focused().is_none())
            && let Some((key, ring)) = opener.clone()
        {
            tx.return_focus(key, ring);
        }
        if left {
            had = opener;
        }
    }
    scene.seen_next = next;
    if let Some(spot) = scene.leaving.take() {
        // A page can change before the first poll after a Tab. If it has
        // already been replaced, only the previous poll knows the opener.
        let opener = if tx.focus_within("page-content") {
            focus(tx)
        } else {
            had.clone().filter(|_| within[0])
        };
        if opener.as_ref().is_some_and(|(_, ring)| *ring)
            && !s.wheel.interrupted(tx)
            && !scene.returns()
        {
            scene.entering = Some(if scene.library == Page::List {
                Arrival::Play
            } else {
                Arrival::First
            });
        }
        spot.0.borrow_mut().focus = opener;
        scene.touched.set(false);
    }
    let (from, to) = (scene.seen, scene.place);
    scene.seen = to;
    if to > from {
        scene.openers[to as usize - 1] = had;
    } else if to < from {
        // Whatever opened the lowest of the places being left.
        let opener = scene.openers[to as usize..from as usize]
            .iter_mut()
            .fold(None, |first, o| first.or(o.take()));
        // The focus stays on anything that stays, such as the player bar.
        if scene.entering.is_none()
            && (within[1] || left || tx.focused().is_none())
            && let Some((key, ring)) = opener
        {
            tx.return_focus(key, ring);
        }
    }
}

impl Scene {
    /// A credit outside the page can survive navigation. Release it so
    /// waiting for the first songs can still yield to the next Tab.
    pub(crate) fn focus_play(&mut self, tx: &mut Tx) {
        tx.blur();
        self.touched.set(false);
        self.entering = Some(Arrival::Play);
    }

    /// A page is on its way back to where it was left.
    pub(crate) fn returns(&self) -> bool {
        self.returning.is_some()
    }

    /// A control moving to a different parent loses its old path in the tree.
    pub(crate) fn remount_focus(&self, key: &str, tx: &mut Tx) {
        if let Some((had, ring)) = &self.had
            && had == key
        {
            tx.focus(key, *ring);
            tx.scroll_into_view(key);
        }
        tx.live_only();
    }
}

/// Scroll a page that came back to where it was left, and focus what had the
/// focus there. The list reports where it is a frame later, so this goes on
/// until it does. A page may first be shorter than it was.
fn go_back(s: &mut State, tx: &mut Tx) {
    if s.scene.touched.take() {
        s.scene.returning = None;
        s.scene.entering = None;
    }
    let loading = match s.library() {
        Page::Home | Page::Explore | Page::History => s.home.loading(),
        Page::Library | Page::Search | Page::List => s.browse.loading(),
        Page::Stats => s.stats.waiting(),
        _ => false,
    };
    if (!loading || !matches!(s.scene.entering, Some(Arrival::First)))
        && let Some(arrival) = s.scene.entering.take()
        && s.library_live()
        && !s.asking()
    {
        match arrival {
            // After the opener has gone, any new focus wins. Keep the
            // wait here so a pointer press or scroll can cancel it too.
            Arrival::WaitingForPlay if tx.focused().is_some() => {}
            Arrival::Play | Arrival::WaitingForPlay if loading && !s.browse.can_play() => {
                s.scene.entering = Some(Arrival::WaitingForPlay);
            }
            Arrival::Play | Arrival::WaitingForPlay => {
                tx.focus_in("page-content", "browse-play-0", true);
                // Empty lists and errors can have controls but no Play.
                if !loading {
                    s.scene.entering = Some(Arrival::First);
                    tx.wake_after(Duration::ZERO);
                }
            }
            Arrival::First if s.library() == Page::List && tx.focused().is_some() => {}
            Arrival::First if !tx.focus_within("page-content") => {
                tx.focus_next_in("page-content", true)
            }
            Arrival::First => {}
        }
    }
    let Some(back) = &mut s.scene.returning else {
        return;
    };
    // Focusing scrolls to what gets the focus, so the offset comes after it.
    if let Some((key, ring)) = back.to.focus.take() {
        let ring =
            ring && !s.wheel.interrupted(tx) && (tx.focused().is_none() || tx.focus_visible());
        tx.focus_when_shown_in("page-content", &key, ring);
        back.focus = Some((key, ring));
    }
    let offset = back.to.offset;
    if loading {
        // The content wakes the window when it comes.
        return;
    }
    let there = (s.scene.spot.0.borrow().offset - offset).abs() < 0.5;
    if back
        .focus
        .as_ref()
        .is_some_and(|(key, _)| Some(key.as_str()) == tx.focused())
    {
        back.focus = None;
    }
    if back.tries == 0 || there && back.focus.is_none() {
        if let Some((_, ring)) = back.focus.take()
            && !tx.focus_within("page-content")
        {
            tx.focus_next_in("page-content", ring);
        }
        s.scene.returning = None;
        return;
    }
    let list = list(s);
    if let Some(back) = &mut s.scene.returning {
        back.tries -= 1;
    }
    tx.scroll_to_instant(list, 0., offset);
    tx.wake_after(Duration::ZERO);
}

/// The song's own layer: its light, the way back at its top, and what else
/// stands in the light.
pub(crate) struct Song {
    pub light: El,
    pub head: Option<El>,
    pub room: El,
    /// The cover between the bar and its place, over all the rest.
    pub flight: Option<El>,
}

/// The layers of one frame, as the screens hand them in.
pub(crate) struct Layers {
    pub library: El,
    pub drawer: Option<El>,
    pub song: Option<Song>,
    pub next: Option<El>,
    /// What stays of the bar while the controls are away.
    pub foot: Option<El>,
    /// What the app says, which comes out from behind the bar too.
    pub card: Option<El>,
    /// More, which comes out from behind the bar.
    pub tools: Option<El>,
    pub bar: Option<El>,
}

/// Everything a frame needs to know about the scene.
pub(crate) struct Frame {
    pub layout: Layout,
    place: Place,
    slides: Slides,
    followers: Rc<Followers<At>>,
    pub size: (f32, f32),
    /// Whether the library is there to be used, but for the card on it.
    library: bool,
    /// Up next is open in a narrow window and takes the input from all but the
    /// bar.
    sheet: bool,
}

impl Frame {
    /// `covers` is false while something other than the song has the window.
    pub(crate) fn new(
        s: &State,
        cx: &mut Cx<State>,
        class: Class,
        immersive: bool,
        covers: bool,
    ) -> Self {
        // A replaced page's nearest surviving neighbour is often Account.
        // Within a page Rune should still hand focus to the next row.
        if s.scene.leaving.is_some() || s.scene.entering.is_some() || s.scene.returns() {
            cx.no_focus_rescue();
        }
        let size = cx.window_size();
        let layout = Layout {
            class,
            compact: class <= Class::Medium,
            immersive,
            reduced: cx.is_reduced_motion(),
            beside: class.song(size.0),
        };
        let mut slides = s.scene.slides.get();
        let before = s.scene.layout.replace(Some(layout));
        if !before.is_some_and(|before| before.resembles(layout)) {
            // First paint, resize across a breakpoint or changed accessibility
            // setting. The new layout has no old edge to glide from.
            let held = slides.hold_lyrics();
            slides.update(s, layout, Tick::NONE, true);
            s.scene.slides.set(slides);
            if held && !slides.hold_lyrics() {
                // The next poll no longer sees them end.
                s.post().send(lyrics::sync);
            }
        }
        s.scene.marks.set(slides.marks(layout));
        s.scene.followers.clear();
        Self {
            layout,
            place: s.scene.place,
            slides,
            followers: s.scene.followers.clone(),
            size,
            library: !covers || s.scene.shows_library(),
            sheet: layout.compact && !immersive && s.queue_sheet_open(),
        }
    }

    /// Whether the song is there at all. Keyboard focus is resolved against
    /// the tree the input handler's own frame builds, so it is from the start.
    pub(crate) fn song_shown(&self) -> bool {
        self.place != Place::Bar || self.slides.rise.value() > 0.
    }

    /// A value that follows the movements until the next view.
    pub(crate) fn follow<T: LiveValue>(&self, value: impl Fn(&At) -> T + 'static) -> Live<T> {
        self.followers.live(&self.slides.at(), value)
    }

    /// The same, for what draws itself from them.
    pub(crate) fn moves(&self) -> (&Followers<At>, At) {
        (&self.followers, self.slides.at())
    }

    /// Where everything will be, which is what the view is laid out for.
    pub(crate) fn end(&self) -> At {
        self.slides.end()
    }

    /// Where the song is laid out: its left edge, and its width. On its way
    /// between its places it is as wide as the window and shifted.
    #[cfg_attr(not(all(test, feature = "probe")), expect(dead_code))]
    pub(crate) fn song(&self) -> (f32, f32) {
        let (width, whole) = (self.size.0, self.slides.whole);
        if whole.open() || whole.moving() {
            (0., width)
        } else {
            (width - self.layout.beside, self.layout.beside)
        }
    }

    #[cfg_attr(not(all(test, feature = "probe")), expect(dead_code))]
    pub(crate) fn words(&self) -> f32 {
        self.slides.words.value()
    }

    #[cfg_attr(not(all(test, feature = "probe")), expect(dead_code))]
    pub(crate) fn list(&self) -> f32 {
        self.slides.list.value()
    }

    /// How much of the window's width Up next takes from the page,
    /// and how much the library must leave free on its right in all.
    pub(crate) fn push(&self) -> f32 {
        PANEL * self.end().side
    }

    pub(crate) fn clear(&self) -> f32 {
        if self.layout.class == Class::Medium && self.next().open() {
            return self.size.0 - crate::stage::next_at(self.size.0);
        }
        if self.slides.clear && self.layout.beside < self.size.0 {
            self.push().max(self.layout.beside)
        } else {
            self.push()
        }
    }

    /// Whether the song has set out to stay.
    pub(crate) fn leads(&self) -> bool {
        self.place != Place::Bar
    }

    pub(crate) fn rise(&self) -> Motion {
        self.slides.rise
    }

    /// Whether the song comes or goes where it stands.
    pub(crate) fn dissolves(&self) -> bool {
        self.slides.veil.moving()
    }

    pub(crate) fn lyrics(&self) -> Words {
        self.slides.words
    }

    pub(crate) fn alone(&self) -> Motion {
        self.slides.alone
    }

    pub(crate) fn side(&self) -> Motion {
        self.slides.side
    }

    pub(crate) fn card(&self) -> Motion {
        self.slides.card
    }

    pub(crate) fn next(&self) -> Opening {
        self.slides.next
    }

    /// The song has the whole window and has come to rest, so nothing below
    /// it can be seen.
    pub(crate) fn covered(&self) -> bool {
        !self.library
            && self.slides.rise.value() == 1.
            && self.slides.veil.value() == 1.
            && (self.slides.whole.value() == 1. || self.layout.beside >= self.size.0)
    }

    /// The library. While it is covered it stays mounted, keeps its scroll
    /// and its state, and is neither built nor laid out. On the way there it is
    /// built for what changed in it alone. `look` is what the shell adds to it.
    pub(crate) fn library(&self, s: &State, look: [f32; 6], build: impl FnOnce() -> El) -> El {
        let scene = &s.scene;
        let covered = self.covered();
        let size = self.size;
        let build = || {
            #[cfg(all(test, feature = "probe"))]
            scene.builds.set(scene.builds.get() + 1);
            build().absolute(0., 0.).size(size.0, size.1)
        };
        let now = Built {
            changes: scene.changes,
            layout: self.layout,
            room: [self.size.0, self.size.1, self.push(), self.clear()],
            look,
        };
        // Rune asks again within a frame when something the view measured moved.
        let again = scene.drawn.replace(scene.polls) == scene.polls;
        let keeps = match scene.built.get() {
            None => false,
            Some(_) if covered => true,
            Some(built) => !self.library && !again && built == now,
        };
        let view = if keeps {
            rune::memo::memo_unverified(LIBRARY, scene.kept.get(), || {
                // Rune dropped it, as it does when the theme or the scale changes.
                scene.built.set(None);
                build()
            })
        } else {
            scene.kept.set(scene.kept.get() + 1);
            scene.built.set(Some(now));
            // Built out here, so that what it measures is not tied to what is
            // kept: under the song nothing has a size, and the window's changes.
            scene.loose.set(true);
            build()
        };
        // Covered, the library keeps its built size inside a 0x0 clipped,
        // a11y-hidden layer. `.hidden(true)` would collapse its text to width 0
        // and shape every ellipsis once. Rune does not draw what is anchored to
        // no place, so it passes over the library instead of working out each of
        // its elements in every frame of the song.
        let layer = col().key(LAYER).absolute(0., 0.);
        if covered {
            layer
                .anchored_rect([f32::NAN; 4], Side::Top, Align::Start, 0.)
                .size(0., 0.)
                .clip_rounded(0.)
                .a11y_hidden()
                .child(view)
        } else {
            layer.size(self.size.0, self.size.1).child(view)
        }
    }

    /// The song's light spreads as a circle that `song` paints. What stands in
    /// it comes once the light is there. The way back takes presses from the
    /// first frame.
    fn open(&self, song: Song) -> El {
        let (w, h) = self.size;
        let mut all = col().absolute(0., 0.).size(w, h).key("now-field");
        let mut head = song.head;
        if self.rise().moving() {
            let stays = self.leads();
            let there = self.follow(move |at| seen(smooth((at.rise - 0.6) / 0.35), stays));
            head = head.map(|el| el.live_opacity(&there));
        }
        if self.slides.veil.moving() {
            let stays = self.leads();
            all = all.live_opacity(&self.follow(move |at| seen(at.veil, stays)));
        }
        if self.slides.whole.moving() {
            let left = w - self.layout.beside;
            all = all.live_offset(&self.follow(move |at| [left * (1. - at.whole), 0.]));
        }
        // A full-width card leaves only its margins. Fade the entire song
        // together so a line from the old size cannot show through them.
        let mut room = song.room;
        if self.layout.class == Class::Narrow && (self.next().open() || self.next().moving()) {
            room = room.live_opacity(&self.follow(|at| 1. - smooth(at.next[0] * 4.)));
        }
        all.child(song.light).children(head).child(room)
    }

    /// The library's page and its header take input together.
    pub(crate) fn library_layer(&self, el: El) -> El {
        if self.library && !self.sheet {
            el
        } else {
            el.inert()
        }
    }

    /// Order the layers of the scene and say which of them take input.
    /// What is on its way out takes none, so a press goes to what is arriving
    /// under it.
    pub(crate) fn draw(&self, root: El, layers: Layers) -> El {
        let song = self.place != Place::Bar && !self.sheet;
        let gate = |live: bool, el: El| if live { el } else { el.inert() };
        let mut layers = layers;
        let flight = layers.song.as_mut().and_then(|song| song.flight.take());
        let mut next = layers.next.map(|el| gate(self.next().open(), watch(el, 2)));
        let below = if self.song_shown() { None } else { next.take() };
        // The header comes first in tab order and lies over the page.
        root.child(self.library_layer(layers.library.paint_order(-1)))
            .children(below)
            .children(layers.drawer.map(|el| self.library_layer(el.key("drawer"))))
            .children(layers.song.map(|it| gate(song, watch(self.open(it), 1))))
            .children(next)
            .children(layers.foot)
            .children(layers.card)
            .children(layers.tools)
            .children(layers.bar)
            .children(flight.map(El::inert))
    }
}

/// Keep the library that this view built. What is kept shows nothing of what is
/// in it, so whatever reads or changes the whole window comes before this.
pub(crate) fn keep(s: &State, mut root: El) -> El {
    fn layer(el: &mut El) -> Option<&mut El> {
        if el.key_ref() == Some(LAYER) {
            return Some(el);
        }
        el.children.iter_mut().find_map(layer)
    }
    if s.scene.loose.take()
        && let Some(view) = layer(&mut root).and_then(|el| el.children.first_mut())
    {
        let built = std::mem::replace(view, rune::el());
        *view = rune::memo::memo_unverified(LIBRARY, s.scene.kept.get(), || built);
    }
    root
}

/// Note whether the focus is in the library's page (0), the song or Up next.
pub(crate) fn watch(el: El, part: usize) -> El {
    el.on_focus_within_change(move |s: &mut State, within, tx| {
        s.scene.within[part] = within;
        tx.live_only();
    })
}

#[cfg(all(test, feature = "probe"))]
mod tests;
