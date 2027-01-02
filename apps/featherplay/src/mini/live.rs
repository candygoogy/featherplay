use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use featherplay_controller::controller::{AccountAction, Action, Change};
use featherplay_core::i18n;
use featherplay_store::{MiniCorner, MiniPlace};
use rune::{
    Align, AppHandle, Availability, Cx, DisplayTarget, El, KeyPolicy, LayoutHandler, OverlayHandle,
    OverlayInput, OverlayOptions, OverlaySpec, ScreenEdge, Tx, WakeKey, WindowPointerKind, el,
};

use super::cover::Picture;
use super::moves::Moves;
use super::place::{self, Gaps, Hang, nearest, under};
#[cfg(test)]
use super::{COMPACT, EXPANDED};
use super::{Command, Frame, Layout, Target, fits, layout};
use super::{close, expanded, is_open, panel_key, take_tone};
use crate::appearance::zoom;
use crate::ui::small::Clock;
use crate::{Post, State, art};

#[cfg(windows)]
mod taskbar;

#[derive(Default)]
pub(super) struct Host {
    app: Option<AppHandle<State>>,
    handle: Option<OverlayHandle<Panel>>,
    shown: Option<Arc<Displayed>>,
    backdrop: rune::WindowBackdrop,
    opening: u64,
    /// The screen that it is on.
    screen: Option<Screen>,
    /// Where it hangs there, from its opening until it closes.
    hang: Option<Hang>,
    /// It has room for the words, and keeps it until they are gone.
    tall: bool,
    /// What the window was last given: what this screen leaves of the listener's
    /// zoom, and its size before that.
    zoom: f32,
    size: (f32, f32),
    layout: Layout,
    /// How many pixels one of its points has there.
    scale: f32,
    /// It has come to rest somewhere, and the screens have changed.
    dropped: bool,
    changed: bool,
    /// The listener has it in the hand, or had until just now, and it was found
    /// elsewhere than it was placed. Only both together are a carry.
    held: bool,
    moved: bool,
    /// The window was given a place, where the desktop has one of its own.
    placed: bool,
    /// That is another than its usual one.
    away: bool,
    /// It was open when it had to let go of the graphics device.
    returns: bool,
    /// The corner that was chosen for it, and the tray icon's as it was last pressed.
    corner: MiniCorner,
    icon: Option<(DisplayTarget, Hang)>,
    /// The screen of the press that opens it.
    opens: Option<Screen>,
}

impl Host {
    fn refused(&self) -> bool {
        let handle = self.handle.as_ref().filter(|_| self.shown.is_some());
        handle.is_some_and(|handle| handle.availability() == Availability::Unavailable)
    }

    /// Have room for the words, or for the player alone. They go away from the edge
    /// of the screen that is nearest, so that Play stays where it is. `kept` is where
    /// it opens. What there is to keep of where it was put.
    fn place(
        &mut self,
        words: bool,
        zoom: f32,
        opening: bool,
        kept: Option<&MiniPlace>,
    ) -> Option<Kept> {
        self.tall = words || self.tall && !opening;
        let size = self.layout.size(self.tall);
        let other = (fits(self.room(), zoom, size), size) != (self.zoom, self.size);
        let rested = std::mem::take(&mut self.dropped);
        let dropped = rested || other;
        let changed = std::mem::take(&mut self.changed);
        let mut put = None;
        if self.hang.is_none() {
            let kept = kept.filter(|_| can_place());
            let back = kept.and_then(|kept| goes_back(kept, zoom, size));
            let (screen, hang) = back.unzip();
            // Where it opens anew it can be on another screen.
            let stays = self.screen.take().filter(|_| !opening);
            let screen = screen.or(stays).or(self.opens.take());
            self.screen = screen.or_else(opens_on);
            self.hang = hang;
        } else if !opening && rested {
            put = self.let_go();
        } else if !opening && (changed && !self.measure() || other && self.size.0 == size.0) {
            // While the width changes, an earlier resize can still be on
            // its way to the desktop. It mustn't count as a drag.
            self.find();
        }
        let room = self.room();
        if dropped || changed || opening {
            self.scale = self.sharp() * fits(room, zoom, size);
        }
        let places = dropped || changed || opening || self.hang.is_none();
        // On Linux it is asked for at the X server.
        if places {
            let usual = self.usual();
            self.away = self.hang.get_or_insert(usual).away(usual);
        }
        if let Some(handle) = &self.handle
            && let Some(hang) = self.hang.as_mut().filter(|_| places)
        {
            let display = (self.screen.as_ref())
                .map_or(DisplayTarget::UnderPointer, |(display, _)| display.clone());
            let (zoom, place) = hang.fit(room, zoom, size);
            (self.zoom, self.size) = (zoom, size);
            // Elsewhere it stays the desktop's to place.
            self.placed = cfg!(windows) || can_choose();
            if self.placed {
                handle.set_display(display);
                let taken = self.screen.as_ref().map(|(target, _)| taken(target));
                let taken = taken.filter(|_| !cfg!(windows)).unwrap_or_default();
                handle.set_placement(Some(place::on_bounds(place, taken)));
            }
            handle.resize((size.0 * zoom, size.1 * zoom));
        }
        put
    }

    /// Where it opens and goes back to, unless it was put somewhere.
    fn usual(&self) -> Hang {
        if !can_choose() {
            return Hang::new(edge());
        }
        let screen = self.screen.as_ref().map(|(target, _)| target);
        let panel = || Hang::panel(taken(screen?));
        Hang::corner(self.corner)
            .or_else(|| place::by_icon(self.icon.as_ref(), screen))
            .or_else(panel)
            .unwrap_or_else(|| Hang::new(edge()))
    }

    /// The tray icon was pressed here, as its panel says.
    pub(super) fn pressed(&mut self, at: (i32, i32), zoom: f32, deck: (f32, f32)) {
        if !can_choose() {
            return;
        }
        let displays = rune::displays();
        // Where the app can tell where it is, that is in pixels.
        let Some((on, point)) = place::pressed(at, &displays, !can_place()) else {
            return;
        };
        let room = place::room(on);
        let zoom = fits(room, zoom, deck);
        let size = (deck.0 * zoom, deck.1 * zoom);
        let Some(hang) = Hang::by(point, place::taken(on), room, size) else {
            return;
        };
        let id = on.id.clone().map(DisplayTarget::Id);
        self.opens = id.clone().map(|id| (id, room));
        self.icon = Some((id.unwrap_or(DisplayTarget::UnderPointer), hang));
    }

    /// It didn't open there.
    pub(super) fn missed(&mut self) {
        self.opens = None;
    }

    /// How many pixels a point has on its screen, or on the sharpest one where that
    /// isn't known.
    fn sharp(&self) -> f32 {
        let displays = rune::displays();
        let on = displays.iter().find(|d| match &self.screen {
            Some((DisplayTarget::Id(id), _)) => d.id.as_ref() == Some(id),
            _ => false,
        });
        let best = || displays.iter().map(|d| d.scale).fold(1., f64::max);
        on.map_or_else(best, |d| d.scale) as f32
    }

    /// The room of its screen, without an end where that isn't known.
    fn room(&self) -> (f32, f32) {
        let known = self.screen.as_ref().map(|(_, room)| *room);
        known.unwrap_or((f32::INFINITY, f32::INFINITY))
    }

    /// Take in where the window is now, at the size that it still has. Elsewhere
    /// than on Windows only what the listener does is looked at.
    fn find(&mut self) -> Option<Gaps> {
        if !cfg!(windows) && !(can_place() && (self.held || self.placed)) {
            self.measure();
            return None;
        }
        let (Some(handle), Some(hang)) = (&self.handle, &mut self.hang) else {
            return None;
        };
        let mut screens = crate::appearance::screens(handle);
        let areas: Vec<_> = screens.iter().map(|(_, area)| *area).collect();
        let size = (self.size.0 * self.zoom, self.size.1 * self.zoom);
        let (i, gaps) = nearest(&areas, size)?;
        self.moved |= hang.find(gaps, self.size.1 <= super::DECK);
        let (display, [start, end]) = screens.swap_remove(i);
        self.screen = Some((display, (end.0 - start.0, end.1 - start.1)));
        Some(gaps)
    }

    /// It has come to rest, or goes. What there is to keep if it was carried here.
    fn let_go(&mut self) -> Option<Kept> {
        let gaps = self.find();
        let usual = self.usual();
        let carried = std::mem::take(&mut self.held) & std::mem::take(&mut self.moved);
        let (gaps, hang) = (gaps.filter(|_| carried)?, self.hang.as_mut()?);
        if hang.let_go(usual, gaps, self.size.1 <= super::DECK) {
            return Some(None);
        }
        let Some((DisplayTarget::Id(id), _)) = &self.screen else {
            return None;
        };
        let displays = rune::displays();
        let on = displays.iter().find(|d| d.id.as_ref() == Some(id))?;
        Some(Some(hang.kept(on, self.layout.deck)))
    }

    /// Take the room of its screen again. Whether that is still there.
    fn measure(&mut self) -> bool {
        let Some((DisplayTarget::Id(id), room)) = &mut self.screen else {
            return false;
        };
        let displays = rune::displays();
        let now = displays.iter().find(|d| d.id.as_ref() == Some(&*id));
        now.is_some_and(|now| {
            *room = super::place::room(now);
            true
        })
    }
}

/// A screen and its room, in points.
type Screen = (DisplayTarget, (f32, f32));

/// Where it opens from now on: where it was put, or by the clock.
type Kept = Option<MiniPlace>;

fn keep(s: &mut State, place: Option<Kept>) {
    let Some(place) = place.filter(|place| *place != s.settings.mini_place) else {
        return;
    };
    let change = Change::MiniPlace(place);
    if s.send(Action::Account(AccountAction::Set(change.clone()))) {
        change.apply(&mut s.settings);
    }
}

/// Whether the app may say where the window goes, and can tell where it is.
fn can_place() -> bool {
    use featherplay_platform::{Feature, supports};
    cfg!(windows) || cfg!(target_os = "linux") && supports(Feature::MiniPlayerPlacement)
}

/// Whether it opens in a corner that the listener can choose. Windows and macOS have
/// their trays in one place.
fn can_choose() -> bool {
    use featherplay_platform::{Feature, supports};
    supports(Feature::MiniPlayerCorner)
}

/// Another corner was chosen. One that is open goes there now.
pub(crate) fn settle(s: &mut State) {
    let host = &mut s.mini.host;
    host.hang = None;
    host.changed = true;
    tick(s);
}

/// The screen and the place on it, if that is there, for a window of this size.
fn goes_back(kept: &MiniPlace, zoom: f32, size: (f32, f32)) -> Option<(Screen, Hang)> {
    let displays = rune::displays();
    let on = place::of(kept, &displays)?;
    let target = DisplayTarget::Id(on.id.clone()?);
    let room = place::room(on);
    Some(((target, room), Hang::back(kept, fits(room, zoom, size))))
}

/// What the taskbars take from a screen, on its four sides.
fn taken(target: &DisplayTarget) -> Gaps {
    let DisplayTarget::Id(id) = target else {
        return [0.; 4];
    };
    let displays = rune::displays();
    let on = displays.iter().find(|d| d.id.as_ref() == Some(id));
    on.map_or([0.; 4], place::taken)
}

/// The screen that the pointer is on. Where that can't be known Rune chooses it,
/// and only a single one is sure.
fn opens_on() -> Option<Screen> {
    let displays = rune::displays();
    let pointer = featherplay_platform::window::pointer();
    let on = pointer.and_then(|at| under(at, &displays));
    let on = on.or(match &displays[..] {
        [only] => Some(only),
        _ => None,
    })?;
    let id = on.id.clone();
    let target = id.map_or(DisplayTarget::UnderPointer, DisplayTarget::Id);
    Some((target, super::place::room(on)))
}

fn edge() -> ScreenEdge {
    #[cfg(windows)]
    let edge = taskbar::edge();
    #[cfg(not(windows))]
    let edge = ScreenEdge::Bottom;
    edge
}

impl Drop for Host {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.close();
        }
    }
}

struct Displayed {
    frame: Frame,
    picture: Picture,
    language: &'static str,
    opening: u64,
    zoom: f32,
    /// The window has room for the words.
    tall: bool,
    /// When the frame's position was read.
    at: Instant,
}

impl Displayed {
    fn clock(&self) -> Clock {
        Clock {
            ms: self.frame.position as f64,
            since: 0.,
            speed: self.frame.speed,
        }
    }

    /// Where the window's own clock is now.
    fn position(&self) -> f64 {
        self.clock().at(self.at.elapsed().as_secs_f64())
    }

    /// Whether the window shows all of this already, and at the right time.
    fn shows(&self, s: &State, frame: &Frame, picture: &Picture, language: &str) -> bool {
        let old = &self.frame;
        let host = &s.mini.host;
        Arc::ptr_eq(&frame.source, &old.source)
            && (self.position() - s.position_ms as f64).abs() < DRIFT
            && frame.entry == old.entry
            && frame.live == old.live
            && frame.can_next == old.can_next
            && frame.can_previous == old.can_previous
            && (&frame.track, &frame.lands) == (&old.track, &old.lands)
            && (frame.playing, frame.speed, frame.reduced) == (old.playing, old.speed, old.reduced)
            && (frame.layout, frame.large) == (old.layout, old.large)
            && (frame.pinned, frame.offered) == (old.pinned, old.offered)
            && (frame.below, frame.away) == (old.below, old.away)
            && (&frame.why, frame.volume) == (&old.why, old.volume)
            && (&frame.why_order, frame.order) == (&old.why_order, old.order)
            && frame.stage == old.stage
            && frame.tone == old.tone
            && frame.look.ink == old.look.ink
            && frame.look.solid == old.look.solid
            && frame.theme.high_contrast == old.theme.high_contrast
            && language == self.language
            && (self.zoom, self.tall) == (host.zoom, host.tall)
            && picture.same(&self.picture)
    }
}

/// The window's clock may be this far off, in milliseconds.
const DRIFT: f64 = 40.;
/// It has been dropped when it has not moved for so long, in seconds.
const STANDS: f64 = 0.4;
const DROPPED: WakeKey = WakeKey::new(u64::from_be_bytes(*b"minidrop"));
/// The window fades out in this time, as at `speed::CLOSE`.
const LEAVES: Duration = Duration::from_millis(157);

struct Panel {
    app: AppHandle<State>,
    post: Post,
    shown: Option<Arc<Displayed>>,
    moves: Moves,
    /// It goes away, and may be asked back on the way.
    leaves: bool,
    /// It has told that the words are gone.
    folded: bool,
    /// A press took hold of it, which the window's own loop then moves.
    pressed: Arc<AtomicBool>,
    /// Where it was when it last moved, and when it has come to rest.
    at: [f32; 2],
    rests: Option<f64>,
    #[cfg(windows)]
    watch: Option<taskbar::Watch>,
}

fn dismiss(post: &Post, opening: u64) {
    post.send(move |s: &mut State| {
        if is_open(s) && !s.mini.pinned && s.mini.host.opening == opening {
            s.mini.dismissed = Some(Instant::now());
            close(s);
        }
    });
}

impl Target for Panel {
    fn issue(&mut self, command: Command) {
        let Some(shown) = self.shown.clone() else {
            return;
        };
        self.post.send(move |s: &mut State| {
            if !is_open(s) || s.mini.host.opening != shown.opening {
                return;
            }
            shown.frame.apply_posted(s, command);
        });
    }

    fn moves(&mut self) -> &mut Moves {
        &mut self.moves
    }
}

/// The window moves in a loop of the system's own, which takes the end of the
/// drag. So it is dropped when it has stood still for a moment.
fn moved(panel: &mut Panel, [x, y, ..]: [f32; 4], tx: &mut Tx) {
    tx.live_only();
    if std::mem::replace(&mut panel.at, [x, y]) != [x, y] {
        let due = tx.clock() + STANDS;
        let starts = panel.rests.replace(due).is_none();
        tx.wake_at_key(DROPPED, due);
        // A hand can stop on the way, so the press counts until the next one.
        if starts && panel.pressed.load(Ordering::Relaxed) {
            panel
                .post
                .send(|s: &mut State| s.mini.host.held |= is_open(s));
        }
    }
}

/// Ask again what fits where the window is.
fn asks(post: &Post, why: fn(&mut Host) -> &mut bool) {
    post.send(move |s: &mut State| {
        if is_open(s) {
            *why(&mut s.mini.host) = true;
            tick(s);
        }
    });
}

impl Panel {
    fn new(app: AppHandle<State>, post: Post, pressed: Arc<AtomicBool>) -> Self {
        Self {
            app,
            post,
            shown: None,
            moves: Moves::default(),
            leaves: false,
            folded: false,
            pressed,
            at: [0.; 2],
            rests: None,
            #[cfg(windows)]
            watch: None,
        }
    }

    fn step(&mut self, tx: &mut Tx) -> bool {
        if self.rests.is_some_and(|due| tx.clock() >= due) {
            self.rests = None;
            asks(&self.post, |host| &mut host.dropped);
        }
        let Some(shown) = self.shown.clone() else {
            return false;
        };
        let dirty = (self.moves).poll(&shown.frame, &shown.picture, !self.leaves, tx);
        if shown.tall && !self.moves.roomy() && !std::mem::replace(&mut self.folded, true) {
            let opening = shown.opening;
            self.post.send(move |s: &mut State| {
                if is_open(s) && s.mini.host.opening == opening && !expanded(s) {
                    s.mini.host.tall = false;
                    tick(s);
                }
            });
        }
        dirty
    }
}

fn overlay(panel: &Panel, cx: &mut Cx<Panel>) -> El {
    // A view as a screen reader connects, or its first answer is the time of the last one.
    cx.a11y_active();
    let Some(shown) = &panel.shown else {
        return el();
    };
    let frame = &shown.frame;
    cx.zoom(shown.zoom);
    cx.reduced_motion(frame.reduced);
    let draw = |picture: &Picture| match picture {
        Picture::Pixels(_, pixels) => el().pixels(pixels),
        Picture::None | Picture::Waits => el(),
    };
    let glass = crate::frosted::active(cx, &frame.theme);
    let now = shown.position() as u64;
    let high = cx.window_size().1;
    let view = frame
        .render::<Panel>(&panel.moves, &draw, now, glass, high)
        .on_screen_layout_handler(LayoutHandler::new(moved));
    crate::ui::motion::still(view)
}

fn spawn_overlay(s: &State, handle: AppHandle<State>) -> OverlayHandle<Panel> {
    let post = s.post();
    let app = handle.clone();
    let renderer = s.overlay_renderer();
    let deck = layout(s).size(false);
    handle.overlay(move || {
        let pressed = Arc::new(AtomicBool::new(false));
        let press = pressed.clone();
        let spec = OverlaySpec::new("featherplay mini player", deck, overlay)
            .renderer(renderer)
            .edge(ScreenEdge::Bottom)
            .align(Align::End)
            .margin(8.)
            .inset(8.)
            .options(OverlayOptions {
                display: DisplayTarget::UnderPointer,
                keys: KeyPolicy::OnDemand,
                input: OverlayInput::All,
                ..Default::default()
            })
            .release_gpu_when_hidden()
            .on_focus(|panel, focused, _| {
                if focused {
                    #[cfg(windows)]
                    {
                        panel.watch = None;
                    }
                } else if let Some(shown) = &panel.shown {
                    dismiss(&panel.post, shown.opening);
                }
            })
            .on_key(panel_key::<Panel>)
            .on_window_pointer(move |event| {
                if event.kind() == WindowPointerKind::Down {
                    let button = matches!(event.role(), "button" | "slider");
                    press.store(!button, Ordering::Relaxed);
                }
            })
            .on_displays(|panel, _, _, _| asks(&panel.post, |host| &mut host.changed))
            .poll(|panel, _clock, tx| {
                #[cfg(windows)]
                taskbar::poll(panel, _clock, tx);
                panel.step(tx)
            })
            .on_availability(|panel, status, _| {
                if status == Availability::Unavailable {
                    // Rune reports transitions only. Recreate the failed host
                    // so another click can retry after a compositor change.
                    let app = panel.app.clone();
                    panel.post.send(move |s: &mut State| {
                        if s.mini.host.refused() {
                            crate::renderer::refused(s, &app);
                        }
                    });
                }
            });
        (
            crate::frosted::corners(spec),
            Panel::new(app, post, pressed),
        )
    })
}

pub(crate) fn attach(s: &mut State, handle: AppHandle<State>) {
    let put = s.mini.host.let_go();
    keep(s, put);
    let host = &mut s.mini.host;
    // A renderer change leaves a pinned one where it is, a lost device any.
    if !s.mini.pinned && !host.returns {
        host.hang = None;
    }
    if let Some(old) = host.handle.take() {
        old.close();
        host.shown = None;
    }
    host.app = Some(handle);
    host.backdrop = rune::WindowBackdrop::None;
    tick(s);
}

/// Close it at once if it couldn't be shown, or in any case with `all`. It is
/// still open for the listener.
pub(crate) fn release(s: &mut State, all: bool) {
    let host = &mut s.mini.host;
    if !all && !host.refused() {
        return;
    }
    let put = host.let_go();
    if let Some(handle) = host.handle.take() {
        handle.close();
        host.returns = host.shown.take().is_some();
        // The window that goes loses the focus, which must not dismiss the next.
        host.opening = host.opening.wrapping_add(1);
    }
    keep(s, put);
}

pub(crate) fn restore(s: &mut State, handle: &AppHandle<State>, show: bool) {
    if s.mini.host.handle.is_some() {
        return;
    }
    if !show && s.mini.host.returns {
        let pinned = s.mini.pinned;
        close(s);
        s.notice(s.tr("The mini player is unavailable on this desktop."));
        if !pinned {
            // It was asked for just now, so there is something to see.
            let show = featherplay_integrations::UiCommand::Show;
            let _ = s.transport.commands.send(show);
        }
    }
    attach(s, handle.clone());
}

pub(super) fn hide(s: &mut State) {
    // Carried and closed at once, it has not come to rest.
    let put = (s.mini.host.held).then(|| s.mini.host.let_go()).flatten();
    keep(s, put);
    let host = &mut s.mini.host;
    (host.dropped, host.moved) = (false, false);
    host.shown = None;
    host.hang = None;
    host.returns = false;
    if let Some(handle) = &host.handle {
        // Keep the panel until the fade ends. It may be asked back on the way.
        handle.update_if(|panel, tx| {
            #[cfg(windows)]
            {
                panel.watch = None;
            }
            panel.leaves = true;
            tx.request_poll();
            false
        });
        handle.fade_out(LEAVES);
        let opening = host.opening;
        handle.after_hidden(move |panel, tx| {
            if panel
                .shown
                .as_ref()
                .is_some_and(|shown| shown.opening == opening)
            {
                panel.shown = None;
                panel.moves.page.sleep(tx);
                panel.moves = Moves::default();
                panel.post.send(move |s: &mut State| {
                    if !is_open(s)
                        && s.mini.host.opening == opening
                        && let Some(handle) = s.mini.host.handle.take()
                    {
                        handle.close();
                        s.mini.host.backdrop = rune::WindowBackdrop::None;
                    }
                });
            }
        });
    }
    let _ = art::mini_pixels(s, None);
}

pub(crate) fn tick(s: &mut State) {
    if !is_open(s) || crate::preferences::applying_file(s) {
        return;
    }
    let opening = s.mini.host.shown.is_none();
    // A show can beat the close posted by after_hidden. Only reverse a
    // fade on a live surface. After release start with a fresh overlay,
    // so the old material can't show before the new panel is drawn.
    #[cfg(windows)]
    if opening
        && let Some(old) = s
            .mini
            .host
            .handle
            .take_if(|handle| handle.surface_description().is_none())
    {
        old.close();
    }
    if s.mini.host.handle.is_none() {
        let Some(app) = s.mini.host.app.clone() else {
            return;
        };
        s.mini.host.backdrop = rune::WindowBackdrop::None;
        s.mini.host.handle = Some(spawn_overlay(s, app));
    }
    let backdrop = crate::frosted::overlay(s);
    if backdrop != s.mini.host.backdrop
        && let Some(handle) = &s.mini.host.handle
    {
        crate::ui::small::material(handle, backdrop);
        s.mini.host.backdrop = backdrop;
    }
    let zoom = zoom(s);
    let kept = s.settings.mini_place.clone();
    s.mini.host.corner = s.settings.mini_corner;
    let words = super::wants_lyrics(s);
    s.mini.host.layout = layout(s);
    let put = s.mini.host.place(words, zoom, opening, kept.as_ref());
    keep(s, put);
    let pixels = art::mini_pixels(s, Some(s.mini.host.scale));
    take_tone(s);
    let previous = s.mini.host.shown.as_deref();
    let mut frame = Frame::new(s, previous.map(|d| &d.frame));
    let picture = match (s.current().and_then(art::track_url), pixels) {
        (Some(url), Some(pixels)) => Picture::Pixels(url.as_ref().into(), pixels),
        // Only a request on its way holds the last one for a moment.
        _ if art::mini_pending(s) => Picture::Waits,
        _ => Picture::None,
    };
    let language = i18n::selected();
    if let Some(hang) = &s.mini.host.hang {
        (frame.below, frame.away) = (hang.top, s.mini.host.away);
    }
    let previous = s.mini.host.shown.as_deref();
    if previous.is_some_and(|old| old.shows(s, &frame, &picture, language)) {
        return;
    }
    let host = &mut s.mini.host;
    let Some(handle) = &host.handle else { return };
    // Rebuilding a pinned panel after a renderer change must leave focus
    // with the settings window and skip the taskbar dismissal watcher.
    // So must one that comes back after the graphics device was lost.
    let returns = std::mem::take(&mut host.returns);
    let watch = opening && !frame.pinned;
    let take_keys = watch && !returns;
    if opening {
        host.opening = host.opening.wrapping_add(1);
    }
    let shown = Arc::new(Displayed {
        frame,
        picture,
        language,
        opening: host.opening,
        zoom: host.zoom,
        tall: host.tall,
        at: Instant::now(),
    });
    host.shown = Some(shown.clone());
    handle.update(move |panel, tx| {
        #[cfg(windows)]
        if watch {
            panel.watch = None;
            panel.watch = Some(taskbar::Watch::start(&panel.post, shown.opening, tx));
        } else if shown.frame.pinned {
            panel.watch = None;
        }
        panel.leaves = false;
        panel.folded = false;
        if returns {
            panel.moves.stand(tx);
        } else if opening {
            // A new opening can interrupt the fade with the old button still focused.
            tx.blur();
            panel.moves.begin();
        }
        if shown.frame.why.is_some() {
            panel.moves.seek.let_go();
        }
        panel.moves.clock = Clock {
            since: tx.clock() - shown.at.elapsed().as_secs_f64(),
            ..shown.clock()
        };
        panel.shown = Some(shown);
        tx.request_poll();
    });
    if opening {
        handle.show();
        if take_keys {
            handle.request_keys();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{state, transport::Transport};
    use featherplay_controller::controller::UiEvent;

    fn runtime(s: &State) -> rune::Runtime<Panel> {
        let app = rune::AppSpec::without_init("test", COMPACT, |_: &State, _: &mut _| el());
        let panel = Panel::new(rune::App::new(app).handle(), s.post(), Arc::default());
        let mut spec = rune::AppSpec::without_init("mini", COMPACT, overlay);
        spec.poll = Some(|panel, _, tx| panel.step(tx));
        rune::App::new(spec)
            .with_state(panel)
            .headless_runtime(COMPACT, rune::Env::new(true, 1.))
    }

    #[cfg(windows)]
    #[test]
    fn reopening_only_reuses_a_window_that_is_still_fading() {
        let mut s = State::new(Transport::stalled(), state::bridge().1);
        let app = rune::AppSpec::without_init("test", COMPACT, |_: &State, _: &mut _| el());
        let app = rune::App::new(app);
        s.mini.host.app = Some(app.handle());
        let (window, handle) = OverlayHandle::pending();
        s.mini.host.handle = Some(handle);
        *window.core.surface.lock().unwrap() = Some("DX12".into());
        s.mini.open = true;
        tick(&mut s);
        hide(&mut s);
        tick(&mut s);
        assert!(!window.core.is_closed());
        hide(&mut s);
        *window.core.surface.lock().unwrap() = None;
        tick(&mut s);
        assert!(window.core.is_closed());
        assert!(s.mini.host.handle.is_some() && s.mini.host.shown.is_some());
    }

    #[cfg(windows)]
    #[test]
    fn the_native_fade_keeps_the_tint_and_contents_together() {
        let mut s = State::new(Transport::stalled(), state::bridge().1);
        let (window, handle) = OverlayHandle::pending();
        *window.core.surface.lock().unwrap() = Some("DX12".into());
        s.mini.host.handle = Some(handle);
        (s.mini.open, s.mini.pinned) = (true, true);
        let mut rt = runtime(&s);
        rt.set_transparent(true);
        rt.set_render_tier(Some(rune::RenderTier::HardwareGpu));
        rt.set_window_backdrop(rune::WindowBackdrop::Mica);
        let mut step = |frames| {
            let updates = window.updates.lock().unwrap().take();
            rt.update(|panel, tx| {
                for update in updates {
                    update(panel, tx);
                }
            });
            for _ in 0..frames {
                rt.frame(1. / 60.);
            }
            assert!(rt.state.moves.glass.get());
            (
                rt.presented("mini-player").unwrap().1,
                rt.presented("mini-deck").unwrap(),
            )
        };
        tick(&mut s);
        let (tint, (_, contents)) = step(4);
        let rest = step(45);
        close(&mut s);
        assert_eq!(step(5), rest);
        assert_eq!(tint, 1.);
        assert!(contents > 0. && contents < 1.);
    }

    /// All that the main window asks of this one is recorded, and it moves as it
    /// does on a screen.
    #[test]
    fn it_is_as_high_as_the_player_again_once_the_words_are_gone() {
        for (percent, room, heights, zooms) in [
            (100, (1920., 1032.), [210., 410., 210.], [1.; 3]),
            (
                150,
                (1920., 516.),
                [315., 500., 315.],
                [1.5, 500. / EXPANDED.1, 1.5],
            ),
        ] {
            let mut s = State::new(Transport::stalled(), state::bridge().1);
            s.settings.mini_large = true;
            s.settings.zoom = percent;
            (s.settings.lyrics, s.settings.mini_lyrics) = (true, false);
            (s.mini.open, s.mini.pinned) = (true, true);
            let (window, handle) = OverlayHandle::pending();
            *window.core.surface.lock().unwrap() = Some("DX12".into());
            let host = &mut s.mini.host;
            host.handle = Some(handle);
            host.hang = Some(Hang::new(ScreenEdge::Bottom));
            host.screen = Some((DisplayTarget::UnderPointer, room));
            let mut rt = runtime(&s);
            for (step, words) in [false, true, false].into_iter().enumerate() {
                s.settings.mini_lyrics = words;
                tick(&mut s);
                for _ in 0..120 {
                    let updates = window.updates.lock().unwrap().take();
                    rt.update(|panel, tx| {
                        for update in updates {
                            update(panel, tx);
                        }
                    });
                    rt.frame(1. / 60.);
                    s.take_posts();
                }
                let (_, high) = window.core.requests.lock().unwrap().size.unwrap();
                assert!((high - heights[step]).abs() < 0.01, "{high} at {step}");
                let shown = rt.state.shown.as_ref().unwrap();
                assert_eq!((shown.zoom, shown.tall), (zooms[step], words));
                assert_eq!(s.mini.host.scale, zooms[step], "no screen is sharper here");
                let hang = s.mini.host.hang.unwrap();
                assert_eq!(hang, Hang::new(ScreenEdge::Bottom), "at {step}");
            }
        }
    }

    /// Its clock runs on without a view, as the player bar's does.
    #[test]
    fn a_screen_reader_that_connects_hears_the_time_that_shows() {
        let mut s = State::new(Transport::stalled(), state::bridge().1);
        let mut player = crate::desktop::menu_player();
        player.current.as_mut().unwrap().duration = Some(Duration::from_secs(181));
        player.position = Duration::from_secs(53);
        (player.playing, player.audible) = (true, true);
        s.event(UiEvent::Player(player));
        (s.mini.open, s.mini.pinned) = (true, true);
        let (window, handle) = OverlayHandle::pending();
        *window.core.surface.lock().unwrap() = Some("DX12".into());
        s.mini.host.handle = Some(handle);
        let mut rt = runtime(&s);
        tick(&mut s);
        let updates = window.updates.lock().unwrap().take();
        rt.update(|panel, tx| {
            for update in updates {
                update(panel, tx);
            }
        });
        rt.frame(0.);
        s.mini.host.shown = None;
        let shown = Arc::get_mut(rt.state.shown.as_mut().unwrap()).unwrap();
        shown.at -= Duration::from_secs(79);
        rt.frame(79.);
        // Its clock is the real one, which goes on during the test.
        let seconds = |panel: &Panel| panel.shown.as_ref().unwrap().position() as u64 / 1000;
        let from = seconds(&rt.state);
        let mut link = rune::AccessibilityLink::new();
        link.activate();
        link.service(&mut rt, "mini");
        rt.frame(0.);
        let tree = rt.accessibility_tree();
        let key = Some("mini-seek");
        let seek = tree.nodes.iter().find(|(_, n)| n.author_id() == key);
        let told = seek.unwrap().1.value().unwrap();
        let mut times = (from..=seconds(&rt.state)).map(|s| crate::ui::times::length_ms(s * 1000));
        assert!(times.any(|time| time == told), "{told}, and not {from} s");
    }

    /// Two screens, and a window that lies where it is put or carried to.
    #[cfg(windows)]
    #[test]
    fn it_opens_where_it_was_carried_and_only_a_carry_is_kept() {
        use rune::{Display, DisplayId, OverlayPlacement};
        use rune_host::window::displays::remember;

        let screens = [("ONE", 0, 1.), ("TWO", 1920, 1.25)].map(|(name, x, scale)| Display {
            id: Some(DisplayId::from_raw(x as u64 + 1)),
            name: Some(name.into()),
            position: (x, 0),
            size: (1920, 1080),
            scale,
            primary: x == 0,
        });
        remember(&screens);
        let usual = Hang::new(edge());
        let (window, handle) = OverlayHandle::pending();
        let mut host = Host::default();
        host.layout = Layout::new(1.);
        host.handle = Some(handle);
        let lie = |x: i32, y: i32, scale: f32| {
            *window.core.screen_transform.lock().unwrap() = Some(((x, y), scale));
        };
        // `hand` moves it, or something else does.
        let rest = |host: &mut Host, hand: bool, (x, y, scale)| {
            lie(x, y, scale);
            (host.held, host.dropped) = (hand, true);
            host.place(false, 1., false, None)
        };
        assert_eq!(host.place(false, 1., true, None), None);
        assert_eq!(host.hang, Some(usual));

        // By a hand, to the second screen, and there once more without a move.
        let there = (1920 + 500, 250, 1.25);
        let kept = rest(&mut host, true, there).flatten().unwrap();
        assert_eq!((kept.top, kept.left, kept.gaps), (true, true, [200., 400.]));
        assert_eq!(host.scale, 1.25);
        assert_eq!(kept.screen, "TWO");
        assert_eq!(rest(&mut host, true, there), None);
        assert_eq!(rest(&mut host, false, (1920 + 700, 250, 1.25)), None);

        // Another zoom and the words are no carry, though a press went before.
        rest(&mut host, true, there);
        for (words, zoom) in [(false, 1.5), (true, 1.5), (true, 1.), (false, 1.)] {
            for rested in [false, true] {
                (host.held, host.dropped) = (true, rested);
                let put = host.place(words, zoom, false, None);
                assert_eq!(put, None, "{words}, {zoom}");
            }
        }

        // It opens there again, and by the clock while that screen is gone.
        let open = |host: &mut Host| {
            host.hang = None;
            assert_eq!(host.place(false, 1., true, Some(&kept)), None);
            let requests = window.core.requests.lock().unwrap();
            requests.placement.unwrap().unwrap()
        };
        let back = OverlayPlacement::Edge {
            edge: ScreenEdge::Top,
            margin: 200.,
            align: Align::Start,
            inset: 400.,
        };
        assert_eq!(open(&mut host), back);
        remember(&screens[..1]);
        assert_ne!(open(&mut host), back);
        assert_eq!(host.hang, Some(usual));
        remember(&screens);
        assert_eq!(open(&mut host), back);

        // Near enough to its corner nothing is kept any more.
        let right = 1920 - COMPACT.0 as i32;
        let x = if edge() == ScreenEdge::Left {
            20
        } else {
            right - 20
        };
        let low = 1080 - COMPACT.1 as i32;
        let y = if edge() == ScreenEdge::Top {
            25
        } else {
            low - 25
        };
        assert_eq!(rest(&mut host, true, (x, y, 1.)), Some(None));
        assert_eq!(host.hang, Some(usual));
    }
}
