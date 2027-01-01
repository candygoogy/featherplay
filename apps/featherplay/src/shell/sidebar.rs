//! The permanent rail follows the saved preference. When space forces a
//! rail, the same control temporarily opens the full list over the page.
//!
//! As in `scene`, the view is built where a movement starts, turns or rests,
//! and where the labels come and go. In between, `poll` moves what was built.
use std::cell::Cell;
use std::time::Duration;

use rune::live::LiveValue;
use rune::{Color, El, Live, Tx, WakeKey, col, el, row};

use crate::ui::motion::{self, Followers, Swell, Tick, speed};
use crate::ui::parts::navigation::{self as nav, HIGH, NAME, WORD};
use crate::ui::parts::{Glyph, Inks, Say, button, opening};
use crate::ui::size::Class;
use crate::ui::{self, Icon};
use crate::{Page, State, browse, chrome, home, preferences, search};

pub(super) const RAIL: f32 = 72.;
pub(crate) const FULL: f32 = 232.;
pub(crate) const TRAVEL: f32 = FULL - RAIL;
/// A row and the part of it that a rail shows.
pub(crate) const ROW: f32 = 208.;
const BREAK: f32 = 16.;
const HEAD: f32 = 50.;
const TOP: f32 = 8.;
/// From choosing a page in the drawer until that goes.
const LINGER: f64 = 0.09;
const LEAVE: WakeKey = WakeKey::new(u64::from_be_bytes(*b"drawer  "));
const FOOT: f32 = BREAK + HIGH + 8.;

/// Where each movement is: from the full width to the rail, the drawer from
/// outside the window, its scrim and the space for Update.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct At {
    fold: f32,
    drawer: f32,
    shade: f32,
    offer: f32,
}

#[derive(Clone, Copy, Default)]
struct Motion {
    edge: Swell,
    drawer: Swell,
    shade: Swell,
    offer: Swell,
}

/// What a view depends on besides where things are, as in `scene`: which way
/// each movement goes, whether the edge and the drawer have both arrived and
/// the scrim too, and whether there are labels. One of them alone arriving
/// changes nothing.
type Marks = ([bool; 3], [bool; 2], bool);

impl Motion {
    fn moving(self) -> bool {
        self.edge.moving() || self.drawer.moving() || self.shade.moving()
    }

    /// A drawer that opens out of the rail takes the fold along.
    fn update(&mut self, (fold, drawer, over): (bool, bool, bool), tick: Tick, reduced: bool) {
        let way = if drawer { speed::REVEAL } else { speed::CLOSE };
        let ink = if drawer { speed::MARK } else { speed::TOUCH };
        // Reduce Motion keeps the scrim's fade in.
        self.shade.step(drawer, ink, tick, drawer || !reduced);
        let folds = if over { way } else { speed::MOVE };
        self.edge.step(fold, folds, tick, !reduced);
        self.drawer.step(drawer, way, tick, !reduced);
    }

    fn jump(&mut self, fold: bool, drawer: bool) {
        self.shade.step(drawer, 0., Tick::NONE, false);
        self.edge.step(fold, 0., Tick::NONE, false);
        self.drawer.step(drawer, 0., Tick::NONE, false);
    }
}

fn edge(fold: f32) -> f32 {
    FULL - TRAVEL * fold
}

/// The text is gone before the edge reaches it, and comes back once there is
/// room to read it.
const LABEL_END: f32 = 0.4;

fn labels(fold: f32) -> f32 {
    (1. - fold / LABEL_END).max(0.)
}

#[derive(Default)]
pub(crate) struct Sidebar {
    pub open: bool,
    forced: Cell<bool>,
    /// The same without a rail that the person chose.
    short: Cell<bool>,
    small: Cell<bool>,
    motion: Cell<Option<Motion>>,
    /// The drawer stays this long after a page was chosen in it. The first
    /// poll sets the end.
    lingers: Cell<Option<f64>>,
    /// The window fits Up next only alongside the rail, so its slide folds the
    /// sidebar.
    coupled: Cell<bool>,
    marks: Cell<Marks>,
    /// Whether the window's material is behind the page, which has no ground then.
    pub(super) bare: Cell<bool>,
    /// What moves in the library, which is not built with every view, and in
    /// the drawer over it.
    pub(super) inline: Followers<At>,
    overlay: Followers<At>,
}

impl Sidebar {
    pub(crate) fn expandable(&self, s: &State) -> bool {
        if self.forced.get() {
            !self.open
        } else {
            s.settings.sidebar_collapsed
        }
    }

    fn target(&self, s: &State) -> (bool, bool) {
        let drawer = (self.open || self.lingers.get().is_some()) && self.forced.get();
        let fold =
            !self.small.get() && !drawer && (self.forced.get() || s.settings.sidebar_collapsed);
        (fold, drawer)
    }

    #[cfg(all(test, feature = "probe"))]
    pub(crate) fn moving(&self) -> bool {
        self.motion.get().is_some_and(Motion::moving)
    }

    fn at(&self, s: &State) -> At {
        let motion = self.motion.get().unwrap_or_default();
        At {
            fold: if self.coupled.get() {
                s.scene.beside()
            } else {
                motion.edge.value()
            },
            drawer: motion.drawer.value(),
            shade: motion.shade.value(),
            offer: motion.offer.value(),
        }
    }

    fn marks(&self, s: &State) -> Marks {
        let motion = self.motion.get().unwrap_or_default();
        (
            [motion.edge, motion.drawer, motion.shade].map(Swell::open),
            [
                motion.edge.moving() || motion.drawer.moving(),
                motion.moving(),
            ],
            labels(self.at(s).fold) > 0.,
        )
    }
}

pub(super) fn toggle(s: &mut State) {
    if s.sidebar.forced.get() {
        if s.library() == Page::Settings {
            // The title opens its sections there.
            return;
        }
        search::dismiss(s);
        s.hide_compact_queue();
        if s.sidebar.open {
            close(s);
        } else {
            s.sidebar.open = true;
        }
        s.wheel.stop();
    } else {
        let target = !s.settings.sidebar_collapsed;
        if s.send(super::Action::Account(super::AccountAction::Set(
            super::Change::SidebarCollapsed(target),
        ))) {
            s.settings.sidebar_collapsed = target;
            if s.library() == Page::Settings {
                // Its sections go to the title, or come back from there.
                s.rise.appear();
            }
        }
    }
}

/// Puts the drawer away.
pub(crate) fn close(s: &mut State) {
    s.sidebar.open = false;
}

/// The same once a page was chosen: it shows the choice before it goes.
pub(crate) fn leave(s: &mut State) {
    if s.sidebar.open {
        s.sidebar.lingers.set(Some(f64::INFINITY));
    }
    close(s);
}

/// Over the page, from a rail that has no room for names.
pub(crate) fn open(s: &mut State) {
    s.hide_compact_queue();
    s.sidebar.open = true;
}

/// Comes after the scene's own poll, which may move it along.
pub(crate) fn poll(s: &State, tx: &mut Tx) -> bool {
    let side = &s.sidebar;
    let Some(mut motion) = side.motion.get() else {
        return false;
    };
    let now = tx.clock();
    if let Some(mut until) = side.lingers.get() {
        until = until.min(now + LINGER);
        if side.open || now >= until || s.hidden || s.wheel.reduced.get() {
            side.lingers.set(None);
        } else {
            side.lingers.set(Some(until));
            tx.wake_at_key(LEAVE, until);
        }
    }
    let (fold, drawer) = side.target(s);
    let moves = motion.moving() || motion.edge.open() != fold || motion.shade.open() != drawer;
    let update = preferences::announcement::later(s);
    if !moves && !side.coupled.get() && !motion.offer.moving() && motion.offer.open() == update {
        return false;
    }
    let hidden = s.hidden || !tx.window_visible();
    let leaving = !update && motion.offer.value() > 0.;
    motion.offer.step(
        update,
        speed::MOVE,
        (&*tx).into(),
        !hidden && !s.wheel.reduced.get(),
    );
    if hidden {
        motion.jump(fold, drawer);
    } else {
        let over = side.forced.get() && (drawer || motion.shade.value() > 0.);
        motion.update((fold, drawer, over), (&*tx).into(), s.wheel.reduced.get());
    }
    side.motion.set(Some(motion));
    if motion.moving() || motion.offer.moving() {
        tx.wake_after(Duration::ZERO);
    }
    let at = side.at(s);
    side.inline.at(&at);
    side.overlay.at(&at);
    side.marks(s) != side.marks.get() || leaving && !motion.offer.moving()
}

/// It is laid out for where it comes to rest.
pub(super) struct Layout {
    /// Space the card or panel needs from a list that disappears entirely.
    pub retreat: f32,
    /// What the page leaves free for it.
    pub rail: f32,
    pub edge: f32,
    pub short: bool,
    /// Whether there is one at all.
    shown: bool,
    fold: f32,
    now: At,
    moves: bool,
    overlay: bool,
    small: bool,
    /// The sections of Settings are in its place.
    ways: bool,
    /// What the player bar takes from its foot.
    foot: f32,
    /// What the window's own buttons take from its top.
    head: f32,
    /// The right edge of the drawer title clear of the caption buttons.
    title_end: f32,
}

/// The panel and the sidebar can both change the width of the sheet.
/// Lay out the widest strip once. Only its right clip moves between views.
pub(crate) enum ShelfMotion {
    Still,
    Panel { end: f32, travel: f32 },
    Sidebar { end: f32 },
}

impl ShelfMotion {
    pub fn edges(
        &self,
        s: &State,
        width: f32,
        left: f32,
        right: f32,
    ) -> crate::ui::parts::list::ShelfEdges {
        let mut edges = crate::ui::parts::list::ShelfEdges {
            left,
            right,
            ..Default::default()
        };
        let span = edges.span(width);
        match *self {
            Self::Still => (),
            Self::Panel { end, travel } => {
                edges.extra = end * travel;
                let full = span + edges.extra;
                edges.share = Some(
                    s.queue
                        .page
                        .live(&s.scene.page_slide(), move |at| 1. - at * travel / full),
                );
            }
            Self::Sidebar { end } => {
                edges.extra = (1. - end) * TRAVEL;
                let full = span + edges.extra;
                edges.share = Some(s.sidebar.inline.live(&s.sidebar.at(s), move |at| {
                    1. - (1. - at.fold) * TRAVEL / full
                }));
            }
        }
        edges
    }
}

impl Layout {
    pub(super) fn shelf_motion(&self, s: &State, scene: &crate::scene::Frame) -> ShelfMotion {
        if scene.layout.class == Class::Medium && scene.next().moving() {
            let width = scene.size.0;
            ShelfMotion::Panel {
                end: scene.end().next[0],
                travel: width - crate::stage::next_at(width) - self.retreat,
            }
        } else if scene.side().moving() && scene.clear() == scene.push() {
            let fold = if s.sidebar.coupled.get() { TRAVEL } else { 0. };
            ShelfMotion::Panel {
                end: scene.end().side,
                travel: crate::scene::PANEL - fold,
            }
        } else if self.moves && !self.overlay && self.rail > 0. {
            ShelfMotion::Sidebar { end: self.fold }
        } else {
            ShelfMotion::Still
        }
    }

    /// `buttons` is what the window's own take from its top, left and right.
    pub(super) fn new(
        s: &State,
        class: Class,
        scene: &crate::scene::Frame,
        hidden: bool,
        buttons: (f32, f32),
    ) -> Self {
        let side = &s.sidebar;
        // Up next beside the library.
        let next = scene.side();
        let (width, height) = scene.size;
        let closed = if class <= Class::Medium { RAIL } else { FULL };
        let sections = closed + super::SEARCH_INSET - class.inset();
        let free = if class == Class::Medium {
            crate::stage::next_at(width)
        } else {
            width - crate::scene::PANEL
        };
        let cramped = |free: f32| {
            class == Class::Medium && free - RAIL - 2. * class.inset() < class.library()
        };
        let mut retreat = 0.;
        if !hidden && !cramped(width) && cramped(free) {
            retreat = RAIL;
        }
        let ways = (!hidden && s.library() == Page::Settings).then(|| {
            retreat = if !s.settings.sidebar_collapsed
                && width >= preferences::LISTED
                && free < preferences::LISTED
            {
                sections
            } else {
                0.
            };
            let free = width - scene.clear();
            // The form, title and field begin where the ordinary search does.
            let list = if free < preferences::LISTED || s.settings.sidebar_collapsed {
                0.
            } else {
                sections
            };
            let room = preferences::Room::new(list, free, height);
            s.preferences.room.set(room);
            (list, free < preferences::LISTED)
        });
        // In a small window, and wherever Settings has no list, there is
        // nothing at the left that a drawer would grow from.
        // Keep a full column of content beside a medium sheet. At the
        // narrow end even the rail would squeeze the actions off Home.
        let small = class == Class::Narrow
            || ways.is_some_and(|(_, narrow)| narrow)
            || cramped(width - scene.clear());
        // The page keeps its share of the width beside Up next.
        let tight = class == Class::Wide
            && ways.is_none()
            && width - FULL - crate::scene::PANEL < class.library();
        let short = match ways {
            Some((_, narrow)) => narrow,
            None => !hidden && (class <= Class::Medium || tight && next.open() && !next.moving()),
        };
        let resized = side.short.replace(short) != short;
        let resized = side.small.replace(small) != small || resized;
        // A rail by choice opens over the page too, for the whole list.
        let forced = short || !hidden && side.open && s.settings.sidebar_collapsed;
        side.forced.set(forced);
        if side.open && !forced {
            s.post().send(|s| s.sidebar.open = false);
        }
        let (fold, drawer) = side.target(s);
        let mut motion = side.motion.get().unwrap_or_default();
        if resized || hidden || side.motion.get().is_none() {
            motion.jump(fold, drawer);
            motion
                .offer
                .step(preferences::announcement::later(s), 0., Tick::NONE, false);
            side.motion.set(Some(motion));
        }
        let overlay =
            drawer || motion.drawer.value() > 0. || (forced && !small && motion.edge.moving());
        // These widths fit Up next only alongside the rail. Couple both edges
        // to its slide, including mid-flight reversals.
        let coupled = tight && !hidden && !fold && !overlay && !motion.edge.moving();
        side.coupled.set(coupled);
        side.marks.set(side.marks(s));
        let folds = if coupled {
            next.open()
        } else {
            motion.edge.open()
        };
        let rail = if let Some((list, _)) = ways {
            list
        } else if hidden || small {
            0.
        } else if forced || fold || coupled && folds {
            RAIL
        } else {
            FULL
        };
        let shown = ways.is_none() && (rail > 0. || overlay);
        let fold = f32::from(folds);
        Self {
            retreat,
            rail,
            short,
            edge: if shown && !small { edge(fold) } else { 0. },
            shown,
            fold,
            now: side.at(s),
            moves: motion.moving() || coupled && next.moving(),
            overlay,
            small,
            ways: ways.is_some_and(|(list, _)| list > 0.),
            foot: class.foot(),
            head: if buttons.0 > 0. { chrome::HEIGHT } else { 0. },
            title_end: FULL.min(width - buttons.1),
        }
    }

    /// Whether a drawer is over the page, or on its way.
    pub(super) fn over(&self) -> bool {
        self.overlay
    }

    /// Its edge in the row at the top, which a drawer opens under.
    pub(super) fn top(&self) -> f32 {
        if self.overlay && !self.small {
            self.rail
        } else {
            self.edge
        }
    }

    /// The part of the page that moves with it.
    pub(super) fn within<'a>(&self, s: &'a State) -> Fold<'a> {
        Fold {
            fold: self.fold,
            now: self.now,
            // A narrow window has no rail to go to or come from.
            moves: self.moves && self.shown && !self.small,
            followers: &s.sidebar.inline,
        }
    }

    pub(super) fn inline(&self, s: &State, height: f32, leaving: bool) -> El {
        if leaving {
            let fold = Fold::still(s, true);
            return el()
                .key("sidebar-slot")
                .absolute(-self.retreat, 0.)
                .size(self.retreat, height)
                .child(navigation(s, &fold, height, self.foot, None, None))
                .inert()
                .a11y_hidden();
        }
        if self.overlay {
            el().w(self.rail).h(height)
        } else {
            let fold = self.within(s);
            // It stands on the frame and has no ground of its own.
            let panel = navigation(s, &fold, height, self.foot, None, None);
            el().key("sidebar-slot")
                .w(self.rail)
                .h(height)
                .child(panel.absolute(0., 0.))
        }
    }

    /// Keep `el` aligned with the inline sidebar edge without laying out
    /// `page-body` on every frame of the fold. A drawer goes over it.
    pub(super) fn rides(&self, s: &State, el: El) -> El {
        if self.overlay || self.rail <= 0. {
            el
        } else {
            self.within(s).beside(el)
        }
    }

    pub(super) fn beside_inline(&self, s: &State, page: El) -> El {
        self.rides(s, el().key("page-slot").shrink_by(0.).child(page))
    }

    /// The sections of Settings, where they have the room.
    pub(super) fn ways(&self, s: &State, height: f32, leaving: bool) -> Option<El> {
        (self.ways || leaving).then(|| {
            let width = if leaving { self.retreat } else { self.rail };
            let list = preferences::sections(s, height, self.head, self.foot, width);
            if leaving {
                list.absolute(-width, 0.).inert().a11y_hidden()
            } else {
                list
            }
        })
    }

    pub(super) fn drawer(
        &self,
        s: &State,
        width: f32,
        height: f32,
        card: &mut Option<El>,
    ) -> Option<El> {
        s.sidebar.overlay.clear();
        if !self.overlay {
            return None;
        }
        let y = if self.small { 0. } else { chrome::HEIGHT };
        let h = height - y;
        let dismiss = |s: &mut State| close(s);
        let fold = Fold {
            followers: &s.sidebar.overlay,
            ..self.within(s)
        };
        let shade = if s.theme.dark { 0.702 } else { 0.4 };
        let scrim = fold.follow(move |at| Color::srgb(0).alpha(at.shade * shade));
        // The glass comes in as it opens out of the rail, not at once. Out of the
        // window's material it is the solid ground that comes in.
        let (bare, frosted) = (s.sidebar.bare.get(), s.frosted.get());
        let ground = (!self.small && bare != frosted).then(|| {
            let there = move |at: &At| if bare { solid(at) } else { 1. - at.drawer };
            el().key("sidebar-ground")
                .fill(s.theme.sidebar())
                .live_opacity(&fold.follow(there))
                .inert()
        });
        let mut panel = navigation(
            s,
            &fold,
            h,
            self.foot,
            self.small.then_some(self.title_end),
            ground,
        )
        .absolute(0., 0.)
        .hit();
        if self.small || !bare || frosted {
            panel = panel.fill(s.theme.sidebar());
        }
        if self.small {
            let slide = fold.follow(|at| [FULL * (at.drawer - 1.), 0.]);
            panel = panel.live_offset(&slide);
        }
        // The rail is flush when the drawer closes. Its edge and shadow
        // travel with the fold, including over a transparent desktop.
        let depth = s.look.lift();
        let (stroke, edge) = depth.line();
        panel = panel
            .border(stroke, edge)
            .live_border(&fold.follow(move |at| edge.alpha(edge.a * at.drawer)));
        panel = depth.folding(panel, |ink| {
            fold.follow(move |at| ink.alpha(ink.a * at.drawer))
        });
        if s.sidebar.open && !home::opened_by_drag(s) {
            // Not on its way out, or it would hold on to the focus and all input.
            // A drag that opened it would end with that.
            panel = panel.modal(true, dismiss);
            // The messages are in its focus scope then, in their usual place above the bar.
            if let Some(card) = card.take() {
                panel = panel.portal("home-popup", card);
            }
        }
        let overlay = col()
            .absolute(0., y)
            .size(width, h)
            .child(
                motion::filled(el().absolute(0., 0.).size(width, h), &scrim)
                    .hit()
                    .on_press(dismiss)
                    .on_wheel(|_: &mut State, _, _| true),
            )
            .child(crate::frosted::Surface::Drawer.apply(s, panel));
        Some(if s.sidebar.open {
            overlay
        } else {
            overlay.inert()
        })
    }
}

/// How the sidebar's parts go from its full width to the rail. An element is
/// given its place at the end of the way and what it does on it.
#[derive(Clone, Copy)]
pub(crate) struct Fold<'a> {
    /// Where it comes to rest: 0 at its full width, 1 as a rail.
    pub fold: f32,
    now: At,
    pub(super) moves: bool,
    followers: &'a Followers<At>,
}

impl<'a> Fold<'a> {
    pub fn still(s: &'a State, rail: bool) -> Self {
        let fold = f32::from(rail);
        let now = At {
            fold,
            ..At::default()
        };
        Self {
            fold,
            now,
            moves: false,
            followers: &s.sidebar.inline,
        }
    }

    fn follow<T: LiveValue>(&self, value: impl Fn(&At) -> T + 'static) -> Live<T> {
        self.followers.live(&self.now, value)
    }

    /// What stands beside its edge goes with that, laid out for where it rests.
    pub fn beside(&self, el: El) -> El {
        if !self.moves {
            return el;
        }
        let rest = edge(self.fold);
        el.live_offset(&self.follow(move |at| [edge(at.fold) - rest, 0.]))
    }

    /// An icon beside its name goes to the middle of the rail.
    pub fn icon(&self, el: El, x: f32, y: f32) -> El {
        const WAY: f32 = nav::RAIL_ICON - nav::ICON;
        if self.moves {
            el.absolute(x, y)
                .live_offset(&self.follow(|at| [WAY * at.fold, 0.]))
        } else {
            el.absolute(x + WAY * self.fold, y)
        }
    }

    /// Whether any text can be seen. If not it is not there, and tips name
    /// what is left.
    pub fn labelled(&self) -> bool {
        labels(self.now.fold) > 0.
    }

    /// Whether it has come to rest as a rail.
    pub fn railed(&self) -> bool {
        self.now.fold == 1. && self.fold == 1.
    }

    /// How wide a row is: a rail shows only its picture.
    pub fn row(&self) -> f32 {
        if self.railed() { NAME } else { ROW }
    }

    /// For the text.
    pub fn fade(&self) -> Fade {
        Fade(self.moves.then(|| self.follow(|at| labels(at.fold))))
    }

    /// For what a rail has in the place of text.
    pub fn instead(&self) -> Fade {
        // These are mounted only once the labels have disappeared.
        Fade(
            self.moves.then(|| {
                self.follow(|at| ((at.fold - LABEL_END) / (1. - LABEL_END)).clamp(0., 1.))
            }),
        )
    }
}

#[derive(Clone)]
pub(crate) struct Fade(Option<Live<f32>>);

impl Fade {
    pub fn on(&self, el: El) -> El {
        match &self.0 {
            Some(live) => el.live_opacity(live),
            None => el,
        }
    }
}

/// Up to the sidebar's edge, without laying out on every frame.
pub(super) fn to_edge(fold: &Fold, el: El) -> El {
    if fold.moves {
        el.w(FULL)
            .origin(0., 0.)
            .live_w_frac(&fold.follow(|at| edge(at.fold) / FULL))
    } else {
        el.w(edge(fold.fold))
    }
}

/// How much of its own ground the drawer has on its way out of the rail.
fn solid(at: &At) -> f32 {
    (2. * at.drawer).clamp(0., 1.)
}

/// The sidebar's part of the title row.
pub(super) fn head(s: &State, fold: &Fold, drawer: bool) -> El {
    let top = row().key("sidebar-top").h(chrome::HEIGHT).absolute(0., 0.);
    let closes = drawer && s.sidebar.bare.get() && !s.frosted.get();
    top.children(closes.then(|| {
        el().absolute(0., 0.)
            .w_full()
            .h_full()
            .fill(s.theme.sidebar())
            .live_opacity(&fold.follow(solid))
    }))
}

/// The same ground and label tracks serve the fixed links and the list,
/// including any rows that scroll into sight while the sidebar folds.
pub(crate) struct SidebarRows {
    pub wide: f32,
    pub fade: Option<Fade>,
    width: Option<Live<f32>>,
}

impl SidebarRows {
    pub fn new(fold: &Fold) -> Self {
        Self {
            wide: fold.row(),
            fade: fold.labelled().then(|| fold.fade()),
            width: (fold.moves && !fold.railed())
                .then(|| fold.follow(|at| (ROW - TRAVEL * at.fold) / ROW)),
        }
    }

    pub fn row(&self, s: &State, of: Say<'_>, selected: bool, menu: bool) -> El {
        nav::row(
            &s.look,
            of,
            selected,
            menu,
            s.wheel.reduced.get(),
            self.width.as_ref(),
        )
        .w(self.wide)
    }

    /// With a cover, or what is as large.
    pub fn line(&self, s: &State, of: Say<'_>, picture: El, selected: bool) -> El {
        self.named(s, of, cover(picture), selected)
    }

    fn named(&self, s: &State, of: Say<'_>, picture: El, selected: bool) -> El {
        self.with_name(self.row(s, of, selected, false), of, picture, || {
            nav::level(s, nav::title(&s.look, of.name, selected))
                .grow(1.)
                .min_w(0.)
        })
    }

    fn with_name(&self, base: El, of: Say<'_>, picture: El, name: impl FnOnce() -> El) -> El {
        let base = base.child(picture);
        match &self.fade {
            Some(fade) => base.child(fade.on(name())),
            None => base.help(of.name),
        }
    }
}

fn cover(picture: El) -> El {
    row().size(NAME, HIGH).shrink_by(0.).center().child(picture)
}

fn icon_of(fold: &Fold, icon: El) -> El {
    let icon = row().size(20., HIGH).center().child(icon);
    el().size(WORD, HIGH)
        .shrink_by(0.)
        .child(fold.icon(icon, nav::ICON, 0.))
}

/// The frame: what the sidebar and the top row stand on, round the page. The
/// window's material goes on behind it, a step darker than behind the page. The
/// drawer lies over the page and keeps its own ground.
pub(crate) fn under(s: &State) -> Color {
    match (s.sidebar.bare.get(), s.theme.dark) {
        (false, _) => s.theme.sidebar(),
        (true, true) => Color::BLACK.alpha(0.43),
        (true, false) => Color::BLACK.alpha(0.035),
    }
}

fn account(s: &State, fold: &Fold, rows: &SidebarRows, selected: bool) -> El {
    let look = &s.look;
    let identity = crate::account::named(s);
    let label = s.tr(if s.signed_in { "Account" } else { "Sign in" });
    let (name, photo) = identity.unwrap_or((&label, None));
    let ink = nav::ink(look, selected);
    // Keep the picture's centre as the sidebar folds, with five points clear
    // between a portrait and the column of names in the open sidebar.
    let (side, face) = if identity.is_none() {
        (
            20.,
            Glyph::Artist
                .el(20., ink)
                .group_color(if selected { ink } else { look.ink }),
        )
    } else {
        let scale = s.art.scale.get();
        let side = 2. * (12. * scale).round() / scale;
        (side, crate::account::face(s, name, photo, side))
    };
    // Who it is comes a while after the account.
    let still = s.wheel.reduced.get();
    let comes = |key: &str, el: El| {
        let el = motion::answers(el.key(format!("{key}-{name}")), still);
        row().mount_whole().child(el)
    };
    let menu = crate::account::popover(s);
    let face = el().size(WORD, HIGH).shrink_by(0.).child(fold.icon(
        comes("account-face", face),
        nav::ICON + (20. - side) * 0.5,
        (HIGH - side) * 0.5,
    ));
    let of = Say::new("account", name);
    let mut base = rows
        .with_name(rows.row(s, of, selected, menu.is_some()), of, face, || {
            let title = nav::title(look, name, selected).w_full();
            // As far as the gear.
            let title = row()
                .min_w(0.)
                .grow(1.)
                .pr(ROW - nav::END + 4.)
                .child(nav::level(s, title).min_w(0.).grow(1.));
            comes("account-name", title).grow(1.).min_w(0.)
        })
        .label(label.as_str())
        .on_press(crate::account::open);
    if s.signed_in {
        base = base.expanded(menu.is_some());
        if identity.is_some() {
            base = base.description(name);
        }
    } else {
        // Sign in leads to a page. An account menu only expands.
        base = base.a11y_selected(selected);
    }
    match menu {
        Some(menu) => base.portal("home-popup", menu),
        None => base,
    }
}

/// Settings, at the end of the account's row. A rail has no room for it there, and gets a row
/// above the picture. It is the same button for the keyboard and changes places unseen.
fn gear(s: &State, fold: &Fold, rows: &SidebarRows, page: Page) -> El {
    let look = &s.look;
    let name = s.tr("Settings");
    let of = Say::new("settings", &name);
    let selected = page == Page::Settings;
    let gear = if fold.labelled() {
        let reverse = look.edge.is_some();
        let ink = nav::ink(look, selected);
        let inks = Inks {
            ink: if selected { ink } else { look.ink },
            ink2: ink,
            ..Inks::plain(look)
        };
        let gear = button::marked(
            look,
            inks,
            button::Spot::Row,
            of,
            button::On::Never,
            |size, ink| Icon::Settings.element(size, ink),
        );
        let gear = match (selected, reverse) {
            (true, true) => gear.fill(look.ink),
            (true, false) => gear.fill(look.tone),
            // In high contrast the chosen row under it is reversed.
            (false, true) if page == Page::Account => gear.fill(look.ground),
            (false, _) => gear,
        };
        fold.fade()
            .on(gear.pin(Some(nav::END), None, None, Some(4.)))
    } else {
        let ink = nav::ink(look, selected);
        let picture =
            Icon::Settings
                .element(20., ink)
                .group_color(if selected { ink } else { look.ink });
        let gear = rows.named(s, of, icon_of(fold, picture), selected).pin(
            Some(0.),
            None,
            None,
            Some(HIGH),
        );
        // Let the line over it go by first.
        if fold.moves {
            gear.live_opacity(&fold.follow(|at| opening::over(at.fold, [0.6, 1.])))
        } else {
            gear
        }
    };
    gear.a11y_selected(selected)
        .on_press(|s: &mut State| s.navigate(Page::Settings))
}

/// The account and Settings: one row, or two in a rail, which grow up from the player bar.
fn last(s: &State, fold: &Fold, rows: &SidebarRows, page: Page) -> El {
    let account = account(s, fold, rows, page == Page::Account).pin(Some(0.), None, None, Some(0.));
    let gear = gear(s, fold, rows, page);
    let high = |fold: f32| HIGH * (1. + fold);
    let base = el().key("sidebar-foot").w(fold.row()).shrink_by(0.);
    let base = if fold.moves {
        base.live_height(&fold.follow(move |at| high(at.fold)))
    } else {
        base.h(high(fold.fold))
    };
    base.children(if fold.labelled() {
        [account, gear]
    } else {
        [gear, account]
    })
}

/// The name of the app over a drawer that covers the top row, and the way out.
fn heading(s: &State, end: f32) -> El {
    let close_name = s.tr("Close");
    el().absolute(0., 0.)
        .size(FULL, chrome::HEIGHT)
        .child(ui::brand(20.).absolute(12. + nav::ICON, 14.))
        .child(ui::title(&s.theme, "featherplay", 14.).absolute(12. + WORD, 13.))
        .child(
            button::round(
                &s.look,
                Inks::plain(&s.look),
                button::Spot::Head,
                Say::new("sidebar-close", &close_name),
                Glyph::Close,
                button::On::Never,
            )
            .on_press(close)
            .absolute(end - 46., 8.),
        )
}

/// Its ground reaches the window's foot, and what stands on it ends above the
/// player bar, which takes `foot` there. `under` lies over the whole ground.
fn navigation(
    s: &State,
    fold: &Fold,
    height: f32,
    foot: f32,
    title_end: Option<f32>,
    under: Option<El>,
) -> El {
    let look = &s.look;
    let library = match s.library() {
        // It is a part of it.
        Page::Import => Page::Library,
        page => page,
    };
    let liked = browse::showing_liked(s);
    let pages = [
        ("home", "Home", Icon::Home, Page::Home),
        ("explore", "Explore", Icon::Explore, Page::Explore),
        ("library", "Library", Icon::Library, Page::Library),
        ("history", "History", Icon::History, Page::History),
        ("stats", "Stats", Icon::Stats, Page::Stats),
    ];
    let pages = &pages[..if s.settings.keep_listening_stats {
        5
    } else {
        4
    }];
    let links = pages.len() as f32 * HIGH;
    // Keep Settings and the account reachable at large text scales. Put the
    // links in their own scroller only if the fixed stack cannot fit.
    let top = TOP
        + if title_end.is_some() {
            chrome::HEIGHT
        } else {
            0.
        };
    // Use the taller layout to choose the scroller, with a rail's row for the
    // gear. Folding must not move a focused row into a different list.
    let head = home::sidebar_head(s, fold);
    let update = preferences::announcement::later(s);
    let extra = if update { HIGH } else { 0. };
    let rail = if title_end.is_some() { 0. } else { HIGH };
    let available = height - foot - top - FOOT - rail;
    // Keep at least one full link above Update at 150%, without shifting
    // the first link when the offer comes or goes.
    let short = available < 2. * HIGH;
    let room = available - extra - links - BREAK - HIGH;
    let tight = room < 2. * HIGH + if s.signed_in { HEAD } else { 0. };
    let rows = SidebarRows::new(fold);
    let link = |&(key, name, icon, page): &(&str, &'static str, Icon, Page)| {
        let selected = library == page;
        let name = s.tr(name);
        let ink = nav::ink(look, selected);
        // Keep the same hover track on the picture and the words when a
        // press makes the row current, even with the pointer still over it.
        let picture = icon
            .element(20., ink)
            .group_color(if selected { ink } else { look.ink });
        rows.named(s, Say::new(key, &name), icon_of(fold, picture), selected)
            .a11y_selected(selected)
            .on_press(move |s: &mut State| {
                if page == Page::Library {
                    browse::library(s)
                } else {
                    s.navigate(page)
                }
            })
    };
    let mut base = to_edge(fold, col())
        .key("sidebar-panel")
        .h(height)
        .px(12.)
        .pt(if short { top - TOP } else { top })
        .pb(8. + foot)
        .items_start()
        .clip_rounded(0.)
        .children(under.map(|under| under.absolute(0., 0.).size(FULL, height)))
        .children(title_end.map(|end| heading(s, end)));
    let mut top = if tight {
        // Its end can fall between two links, where nothing would show that it goes on.
        home::scrolls_pages(s, s.home.hold_folder(ui::scroll("sidebar-pages")))
            .w_full()
            .scroll_fade(
                rune::ScrollFade::strength(if short { 6. } else { 24. })
                    .linear()
                    .full_at(1.)
                    .below_sticky(),
            )
            .scroll_margin(24.)
    } else {
        col()
    };
    let name = s.tr("Liked songs");
    let heart = rows
        .line(
            s,
            Say::new("liked-songs", &name),
            home::liked_art(s, 28.).radius(3.),
            liked,
        )
        .a11y_selected(liked)
        .on_press(browse::liked);
    let span = (fold.moves && !fold.railed())
        .then(|| fold.follow(|at| 1. - TRAVEL * at.fold / (ROW - 20.)));
    let split = || {
        let line = el().size(fold.row() - 20., 1.).fill(look.hair);
        let line = match &span {
            Some(width) => line.origin(0., 0.5).live_w_frac(width),
            None => line,
        };
        row()
            .w(fold.row())
            .h(BREAK)
            .center()
            .shrink_by(0.)
            .child(line)
            .a11y_hidden()
    };
    let offer = (update || fold.now.offer > 0.).then(|| {
        let name = s.tr("Update");
        let arrow = Glyph::ArrowUp.el(20., look.ink2).group_color(look.ink);
        let show = rows.named(
            s,
            Say::new("sidebar-update", &name),
            icon_of(fold, arrow),
            false,
        );
        if update {
            show.on_press(preferences::announcement::again)
        } else {
            show.inert().a11y_hidden()
        }
    });
    let last = last(s, fold, &rows, library);
    let space = if head.is_some() { HEAD } else { 0. };
    top = top
        .children(pages.iter().map(link))
        .child(split())
        .child(home::liked_menu(s, heart))
        .child(head.unwrap_or_else(el).h(space));
    let mut lists = home::sidebar(s, rows, (!tight).then_some(room - space));
    // Once the tabs have faded the list closes the space they occupied.
    // Keep its end behind the foot while it is on the way.
    if fold.moves && s.signed_in && space == 0. {
        lists = lists.live_offset(
            &fold.follow(|at| [0., HEAD * ((1. - at.fold) / (1. - LABEL_END)).clamp(0., 1.)]),
        );
    }
    base = if tight {
        base.child(ui::parts::menu::guarded(top.child(lists)))
    } else {
        let slot = col()
            .w_full()
            .grow(1.)
            .shrink()
            .min_h(0.)
            .clip_rounded(0.)
            .child(lists);
        base.child(top).child(slot)
    };
    // Let the gap reach the letters before the ink comes in.
    let place = col()
        .clip_y()
        .shrink_by(0.)
        .children(offer)
        .live_height(&fold.follow(|at| HIGH * at.offer))
        .live_opacity(&fold.follow(|at| opening::over(at.offer, [0.7, 0.99])));
    base.child(if short { split().h(6.) } else { split() })
        .child(place)
        .child(last)
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn the_account_and_the_gear_share_the_last_row_and_a_rail_has_them_one_above_the_other() {
    use rune::tooling::HeadlessScopeGuard;

    let _scope = HeadlessScopeGuard::enter();
    for (signed_in, name) in [(true, "Listener"), (false, "Sign in")] {
        for width in [1100., 900., 560.] {
            let mut s = crate::probe::start("still-home-returning", true).unwrap();
            s.signed_in = signed_in;
            let size = (width, 480.);
            let mut rt = crate::browse::tests::still(s, size);
            if width == 560. {
                rt.click("sidebar");
                rt.settle_all();
            }
            let at = |key| rt.presented(key).unwrap().0;
            let [x, y, w, h] = at("account");
            assert_eq!(h, HIGH);
            assert_eq!(y + h + 8., crate::controls::outer(size)[1]);
            let rail = width == 900.;
            let gear = if rail {
                [x, y - HIGH, w, HIGH]
            } else {
                [x + nav::END, y + 4., 32., 32.]
            };
            assert_eq!(at("settings"), gear, "{width}");
            let all = rt.elements();
            let words = |text: &str| {
                let mut all = all.iter().filter(|e| e.path.contains("sidebar-panel"));
                all.find(|e| e.text.as_deref() == Some(text))
            };
            let left = words(name).map(|e| e.rect[0]);
            assert_eq!(left, (!rail).then_some(x + WORD));
            // As quiet as the pages above it, and nothing under it.
            let ink = |text| words(text).map(|e| e.text_color);
            assert_eq!(ink(name), ink("History"));
            assert!(words("@listener").is_none());
            if signed_in {
                let left = if rail { nav::RAIL_ICON } else { nav::ICON };
                let face = at("account-face-Listener");
                assert_eq!(face, [x + left - 2., y + 8., 24., 24.]);
            }
        }
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn the_name_and_the_gear_are_two_buttons_that_light_up_and_open_by_themselves() {
    use rune::{Env, Key, Runtime, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let window = || {
        let s = crate::probe::start("still-home-returning", true).unwrap();
        let mut rt = super::app(s).headless_runtime((1280., 800.), Env::new(true, 1.));
        rt.set_system_reduced_motion(true);
        rt.frame(0.);
        rt
    };
    let mut rt = window();
    let lit = |rt: &Runtime<State>, key: &str| {
        let mut all = rt.elements().into_iter();
        all.any(|e| e.hover > 0.5 && e.key.as_deref() == Some(key))
    };
    // The end of the row belongs to the gear alone.
    for (key, across, expected) in [
        ("account", 60., [true, false]),
        ("settings", 16., [false, true]),
    ] {
        let [x, y, _, h] = rt.presented(key).unwrap().0;
        rt.pointer_move(x + across, y + h * 0.5);
        rt.frame(0.3);
        let now = ["account", "settings"].map(|key| lit(&rt, key));
        assert_eq!(now, expected, "over {key}");
    }
    let gear = rt.find_by_role("button", "Settings").unwrap();
    assert_eq!(gear.key.as_deref(), Some("settings"));
    assert_eq!(gear.help.as_deref(), Some("Settings"));
    assert!(!gear.path.contains("(account)"), "a button in a button");

    rt.update(|_, tx| tx.focus("account", true));
    rt.frame(0.);
    crate::probe::press(&mut rt, Key::Tab);
    assert_eq!(rt.presented_focus_key(), Some("settings"));
    crate::probe::press(&mut rt, Key::Enter);
    assert_eq!(rt.state.page, Page::Settings);
    assert!(rt.presented("account-menu").is_none());

    let mut rt = window();
    rt.click("account");
    rt.frame(0.);
    assert!(rt.presented("account-menu").is_some());
    assert_eq!(rt.state.page, Page::Home);
}

/// The gear fades at the end of the row and comes again above the picture. It is never seen on
/// its way through the name, and the keyboard stays on it.
#[cfg(all(test, feature = "probe"))]
#[test]
fn the_gear_changes_places_out_of_sight_while_the_foot_grows() {
    use featherplay_store::ReduceMotion;
    use rune::{Env, Runtime, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-home-returning", true).unwrap();
    s.settings.reduce_motion = ReduceMotion::Off;
    let mut rt = super::app(s).headless_runtime((1280., 800.), Env::new(true, 1.));
    rt.frame(0.);
    rt.frame(0.5);
    rt.update(|_, tx| tx.focus("settings", true));
    rt.frame(0.);
    let row = rt.presented("account").unwrap().0;
    let foot = |rt: &Runtime<State>| rt.presented("sidebar-foot").unwrap().0;
    for (folds, end) in [(true, 2. * HIGH), (false, HIGH)] {
        rt.key(rune::KeyEvent {
            key: rune::Key::Command('b'),
            mods: crate::probe::PRIMARY,
        });
        let (mut was, mut high) = (rt.presented("settings").unwrap(), foot(&rt)[3]);
        for frame in 0..60 {
            rt.frame(1. / 120.);
            let what = format!("frame {frame}, folds {folds}");
            let now = rt.presented("settings").unwrap();
            let moved = (0..2).any(|i| (now.0[i] - was.0[i]).abs() > 0.5);
            assert!(
                !moved || now.1.max(was.1) < 0.25,
                "seen moving: {what}, {was:?} {now:?}"
            );
            was = now;
            let [_, y, _, h] = foot(&rt);
            assert!(
                (y + h - row[1] - row[3]).abs() < 0.1,
                "its end moves: {what}"
            );
            let grows = if folds { h - high } else { high - h };
            assert!((-0.01..14.).contains(&grows), "from {high} to {h}: {what}");
            high = h;
            assert_eq!(rt.presented("account").unwrap().0[1], row[1], "{what}");
            assert_eq!(rt.presented_focus_key(), Some("settings"), "{what}");
        }
        assert_eq!((high, was.1), (end, 1.));
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn navigation_and_saved_music_share_the_same_columns_and_close_up_in_the_rail() {
    use rune::{Env, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-home-returning", true).unwrap();
    s.settings.sidebar_short = false;
    let mut rt = super::app(s).headless_runtime((1280., 800.), Env::new(true, 1.));
    rt.frame(0.);
    let tree = rt.accessibility_tree();
    for (key, selected) in [
        ("home", Some(true)),
        ("settings", Some(false)),
        ("account", None),
        ("sidebar-create", None),
    ] {
        let (_, node) = tree
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some(key))
            .unwrap();
        assert_eq!(node.is_selected(), selected, "{key}");
    }
    let all = rt.elements();
    for (key, name, left) in [
        ("home", "Home", 12. + WORD),
        ("liked-songs", "Liked songs", 12. + NAME),
        ("sidebar-create", "New playlist", 12. + NAME),
    ] {
        let [x, y, w, h] = rt.presented(key).unwrap().0;
        let right = if key == "sidebar-create" {
            let [fx, fy, fw, fh] = rt.presented("sidebar-new-folder").unwrap().0;
            assert_eq!([fx, fy - y, fw, fh], [12. + nav::END, 4., 32., 32.]);
            assert!(x + w < fx);
            168.
        } else {
            208.
        };
        assert_eq!([x, w, h], [12., right, 40.], "{key}");
        let label = all
            .iter()
            .find(|e| {
                e.text.as_deref() == Some(name)
                    && e.rect[0] < FULL
                    && (y..y + h).contains(&e.rect[1])
            })
            .unwrap();
        assert_eq!(label.rect[0], left, "{key}");
    }
    let at = |key| rt.presented(key).unwrap().0;
    assert_eq!(at("sidebar-create")[1], at("liked-songs")[1] + HIGH + HEAD);
    assert_eq!(at("sidebar-lists")[0], at("sidebar-new-folder")[0]);
    rt.click("sidebar");
    // The fold follows the app's clock, outside Rune's own animation tracks.
    for _ in 0..40 {
        rt.frame(1. / 60.);
    }
    assert_eq!(rt.presented("sidebar-top").unwrap().0[2], RAIL);
    // The window buttons can take the logo's place. The toggle then stays
    // beside the rail, clear of the buttons.
    let (key, middle, width) = if rt.chrome_insets().leading > 0. {
        assert!(rt.presented("header-brand").is_none());
        ("sidebar", RAIL + 12. + 18., 36.)
    } else if rt.presented("caption").is_some() {
        ("header-brand", 36., 20.)
    } else {
        assert!(rt.presented("header-brand").is_none());
        ("sidebar", 36., 36.)
    };
    let [x, _, w, _] = rt.presented(key).unwrap().0;
    assert_eq!([x + w * 0.5, w], [middle, width]);
    let [x, y, w, h] = rt.presented("liked-songs").unwrap().0;
    assert_eq!(x + w * 0.5, 36.);
    assert_eq!(w, 48.);
    assert_eq!(rt.presented("sidebar-create").unwrap().0, [x, y + h, w, h]);

    // In a short window the page links and music share a scroller.
    for width in [1100., 480.] {
        let s = crate::probe::start("still-home-returning", true).unwrap();
        let mut rt = crate::browse::tests::still(s, (width, 552.));
        if width == 480. {
            rt.click("sidebar");
        }
        rt.update(|_, tx| tx.focus("sidebar-lists", true));
        rt.frame(0.);
        let first = home::sidebar_key(&rt.state, 0, 0);
        for key in ["sidebar-create", "sidebar-new-folder", &first] {
            crate::probe::press(&mut rt, rune::Key::Tab);
            rt.settle_all();
            assert_eq!(rt.presented_focus_key(), Some(key));
            let [_, top, _, high] = rt.presented("sidebar-pages").unwrap().0;
            let [_, y, _, h] = rt.presented(key).unwrap().0;
            let clear = top + high - y - h;
            assert!(clear >= 24., "{key} at {width} has {clear} points below it");
        }
        if width == 480. {
            rt.update(|_, tx| tx.focus("history", true));
            rt.frame(0.);
            rt.settle_all();
            let [x, y, w, h] = rt.presented("sidebar-pages").unwrap().0;
            rt.wheel(x + w * 0.5, y + h * 0.5, -900.);
            rt.frame(0.);
            rt.settle_all();
            assert!(rt.presented("history").unwrap().0[1] + HIGH < y);
            crate::probe::press(&mut rt, rune::Key::Enter);
            assert_eq!(rt.presented_focus_key(), Some("history"));
            assert!(rt.presented("history").unwrap().0[1] >= y);
        }
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_page_icon_and_name_take_the_same_ink_through_a_press() {
    use featherplay_store::ReduceMotion;
    use rune::{Env, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-home", true).unwrap();
    s.settings.reduce_motion = ReduceMotion::Off;
    let mut rt = super::app(s).headless_runtime((1280., 800.), Env::new(true, 1.));
    rt.frame(0.);
    let (x, y) = rt.find("library").unwrap();
    // Choose before the hover has finished, then move straight on to History.
    for frame in 0..16 {
        match frame {
            1 => rt.pointer_move(x, y),
            2 => rt.pointer_down(x, y),
            4 => rt.pointer_up(x, y),
            8 => rt.pointer_move(x, y + HIGH),
            _ => {}
        }
        rt.frame(1. / 60.);
        let all = rt.elements();
        let mut inks = all.iter().filter_map(|e| {
            let [left, top, ..] = e.rect;
            (left < FULL && (y - HIGH * 0.5..y + HIGH * 0.5).contains(&top))
                .then_some(e.text_color)
                .flatten()
        });
        let icon = inks.next().expect("Library icon");
        let name = inks.next().expect("Library label");
        assert_eq!(icon, name, "frame {frame}");
        if frame >= 4 {
            assert_eq!(name, rt.state.look.ink, "chosen at frame {frame}");
        }
    }
}

/// The logo and the name are over the sidebar, and the buttons and the search over the
/// page, however the window is and also on the way.
#[cfg(all(test, feature = "probe"))]
#[test]
fn the_edge_runs_between_the_buttons_of_the_top_row() {
    use featherplay_store::ReduceMotion;
    use rune::{Env, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    for system in [false, true] {
        for width in [820., 1060., 1280., 1920., 2560.] {
            let mut s = crate::probe::start("still-home", true).unwrap();
            s.settings.reduce_motion = ReduceMotion::Off;
            s.settings.system_title_bar = system;
            let mut rt = super::app(s).headless_runtime((width, 800.), Env::new(true, 1.));
            let mut was: Option<f32> = None;
            // Folded, or as a drawer, and back.
            for press in 0..3 {
                if press > 0 {
                    rt.key(rune::KeyEvent {
                        key: rune::Key::Command('b'),
                        mods: crate::probe::PRIMARY,
                    });
                }
                for frame in 0..40 {
                    rt.frame(1. / 60.);
                    let at = |key: &str| rt.presented(key).map(|(rect, _)| rect);
                    let what = format!("{width}, system {system}, press {press}, frame {frame}");
                    let edge = at("sidebar-top").unwrap()[2];
                    let mut last = rt.chrome_insets().leading;
                    for key in [
                        "header-brand",
                        "wordmark",
                        "sidebar",
                        "back",
                        "forward",
                        "search",
                    ] {
                        let Some([x, _, w, _]) = at(key) else {
                            continue;
                        };
                        let faded = key == "wordmark";
                        assert!(x + w <= edge || x >= edge || faded, "{key} is cut: {what}");
                        assert!(x >= last - 0.5 || faded, "{key} lies on another: {what}");
                        last = if faded { last } else { x + w };
                    }
                    let back = at("back").unwrap()[0];
                    let jump = was.replace(back).map_or(0., |was| (back - was).abs());
                    assert!(jump < 60., "it jumps by {jump}: {what}");
                }
                let back = rt.presented("back").unwrap().0[0];
                let edge = rt.presented("sidebar-top").unwrap().0[2];
                assert!(back - edge <= 60., "a gap: {width}, {system}, {press}");
            }
        }
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_fold_keeps_its_labels_rows_and_place() {
    use featherplay_store::ReduceMotion;
    use rune::{Env, Runtime, tooling::HeadlessScopeGuard};

    fn window(page: &str, width: f32) -> Runtime<State> {
        let mut s = crate::probe::start(page, true).unwrap();
        s.settings.reduce_motion = ReduceMotion::Off;
        s.player.as_mut().unwrap().playing = false;
        let mut rt = super::app(s).headless_runtime((width, 800.), Env::new(true, 1.));
        play(&mut rt, 12);
        rt
    }
    fn play(rt: &mut Runtime<State>, frames: usize) {
        for _ in 0..frames {
            rt.frame(1. / 60.);
        }
    }
    let edge = |rt: &Runtime<State>| rt.presented("sidebar-top").unwrap().0[2];
    let readable = |rt: &Runtime<State>| labels((FULL - edge(rt)) / TRAVEL) > 0.;
    let check = |rt: &Runtime<State>| {
        let all = rt.elements();
        let row = all
            .iter()
            .find(|e| e.key.as_deref() == Some("library"))
            .unwrap();
        let [x, y, w, h] = row.rect;
        assert_eq!([x, y], [12., crate::chrome::HEIGHT + TOP + 2. * HIGH]);
        let named = all.iter().any(|e| {
            let [left, top, ..] = e.rect;
            e.text.as_deref() == Some("Library") && left < x + w && (y..y + h).contains(&top)
        });
        let now = edge(rt);
        assert_eq!(named, readable(rt), "label at {now}");
        assert_eq!(row.help.is_none(), readable(rt), "tip at {now}");
        let page = rt.presented("page-sheet").unwrap().0[0];
        assert!(
            (page - now).abs() < 0.01,
            "the page is at {page}, not {now}"
        );
    };
    let _scope = HeadlessScopeGuard::enter();
    // By its own button, and with Up next, which leaves a list no room for the
    // labels.
    for (key, page, width) in [
        ("sidebar", "still-home", 1280.),
        ("queue", "still-library", 1100.),
    ] {
        for frames in [3, 8] {
            let mut rt = window(page, width);
            let mut last = edge(&rt);
            for (n, folds) in [(frames, true), (32, false)] {
                rt.click(key);
                for _ in 0..n {
                    rt.frame(1. / 60.);
                    check(&rt);
                    let now = edge(&rt);
                    if page == "still-home" {
                        let [x, _, w, _] = rt.presented("shelf-window").unwrap().0;
                        assert!((x - now).abs() < 0.1);
                        assert!((x + w - width).abs() < 0.1, "shelf ends at {}", x + w);
                    }
                    assert!((now - last).abs() < 60., "{key} jumps from {last} to {now}");
                    last = now;
                }
                assert!(!folds || last < FULL && last > RAIL, "{key} is at {last}");
            }
            assert_eq!(last, FULL, "{key}");
        }
    }
    // A row answers on the way, also to a press during which its label goes.
    let mut rt = window("still-home", 1280.);
    let [x, y, _, h] = rt.presented("library").unwrap().0;
    let (x, y) = (x + 20., y + h / 2.);
    let lit = |rt: &Runtime<State>| {
        let all = rt.elements();
        let ground = all
            .iter()
            .find(|e| e.path.contains("(library)") || e.path.contains("/library/"));
        ground.expect("the ground under the pointer").opacity
    };
    assert_eq!(lit(&rt), 0.);
    rt.click("sidebar");
    let brief = |rt: &mut Runtime<State>, frames: usize| {
        for _ in 0..frames {
            rt.frame(1. / 240.);
        }
    };
    brief(&mut rt, 2);
    rt.pointer_move(x, y);
    brief(&mut rt, 3);
    assert!(readable(&rt), "the names went at once");
    assert!(lit(&rt) > 0., "no hover on the way");
    rt.pointer_down(x, y);
    while readable(&rt) {
        brief(&mut rt, 1);
    }
    assert!(rt.state.sidebar.moving());
    rt.pointer_up(x, y);
    rt.frame(1. / 60.);
    assert_eq!(rt.state.page, Page::Library);
}
