//! Desktop lyrics: a small window with the line that is sung. The desktop and
//! the probe draw the same view. The window moves the words by its own clock,
//! so the main window tells it a song and a place in it, not every line.
use std::sync::Arc;
use std::time::Duration;

use featherplay_controller::controller::Change;
use featherplay_core::tr;
use featherplay_store::{DesktopLyrics, StripSize};
use rune::{Color, El, Tx, el, row, text};

use super::page::single::{NARROW, Single, Sizes, Song};
use super::{AccountAction, Action, Sheet, Timing, view::status_text};
use crate::controls::{Pace, Way};
use crate::ui::font;
use crate::ui::look::Look;
use crate::ui::motion::{self, Followers, Swell, Trail, speed};
use crate::ui::parts::button::{self, On, Spot};
use crate::ui::parts::{Can, Glyph, Inks, Say};
use crate::ui::small::{self, Clock, Kind, RISE, Tone, Toned, Turn};
use crate::{State, art};

#[cfg(not(feature = "probe"))]
mod live;
#[cfg(not(feature = "probe"))]
pub(crate) use live::{Host, attach_first, flush_place, release, restore};
#[cfg(all(windows, not(feature = "probe")))]
pub(crate) use live::{attach, retry};

#[cfg(feature = "probe")]
#[derive(Default)]
pub(super) struct Host {
    hint: bool,
    sleeve: art::Overlay,
    tone: Option<Toned>,
    moves: Moves,
    // The native overlay keeps the last frame until its window is hidden.
    frame: Option<Frame>,
    /// How wide the screen is, as the view last found it.
    wide: std::cell::Cell<Option<f32>>,
}

#[cfg(feature = "probe")]
impl Host {
    pub fn hide(&mut self) {
        self.hint = false;
    }
}

/// Ask for the cover that colours the window, which the main window may not
/// show, and take its colour.
fn take_tone(s: &mut State) {
    let url = s.current().and_then(art::track_url);
    let url = url.map(std::borrow::Cow::into_owned);
    let mut sleeve = std::mem::take(&mut s.lyrics.strip.sleeve);
    sleeve.pixels(s, url.as_deref(), 120);
    s.lyrics.strip.sleeve = sleeve;
    if let Some(new) = Toned::take(s, s.lyrics.strip.tone.as_ref(), Kind::Strip) {
        s.lyrics.strip.tone = Some(new);
    }
}

pub(crate) fn tick(s: &mut State) {
    if crate::preferences::applying_file(s) {
        return;
    }
    #[cfg(not(feature = "probe"))]
    live::tick(s);
    #[cfg(feature = "probe")]
    if super::desktop_visible(s) {
        sync_hint(s);
    } else {
        s.lyrics.strip.hide();
    }
}

// A restored strip can appear without a settings edit. Record its first
// hint here without recursively synchronizing the overlay.
fn sync_hint(s: &mut State) {
    let prefs = &s.settings.desktop_lyrics;
    if prefs.locked {
        s.lyrics.strip.hint = false;
    } else if !prefs.hinted && !s.lyrics.strip.hint {
        s.lyrics.strip.hint = true;
        write_desktop(s, prefs.clone());
    }
}

fn write_desktop(s: &mut State, mut prefs: DesktopLyrics) -> bool {
    // When the user turns it on, persist the hint together with the toggle.
    let first = prefs.on && !prefs.locked && !prefs.hinted && super::desktop_offered(s);
    prefs.hinted |= first;
    let change = Change::DesktopLyrics(prefs);
    if !s.send(Action::Account(AccountAction::Set(change.clone()))) {
        return false;
    }
    s.lyrics.strip.hint |= first;
    change.apply(&mut s.settings);
    true
}

pub(crate) fn set_desktop(s: &mut State, prefs: DesktopLyrics) -> bool {
    if !write_desktop(s, prefs) {
        return false;
    }
    super::sync(s);
    true
}

pub(super) fn supported() -> bool {
    cfg!(feature = "probe")
        || featherplay_platform::supports(featherplay_platform::Feature::DesktopLyrics)
}

pub(crate) fn edit_desktop(s: &mut State, f: impl FnOnce(&mut DesktopLyrics)) {
    let mut prefs = s.settings.desktop_lyrics.clone();
    f(&mut prefs);
    set_desktop(s, prefs);
}

/// What the window says. The words themselves are laid out where they are drawn.
#[derive(Clone)]
enum Told {
    Song {
        sheet: Arc<Sheet>,
        added: [super::lookup::Rows; 2],
        timing: Timing,
        end: Option<Duration>,
    },
    Said([String; 2]),
}

impl PartialEq for Told {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Said(a), Self::Said(b)) => a == b,
            (
                Self::Song {
                    sheet,
                    added,
                    timing,
                    end,
                },
                Self::Song {
                    sheet: s,
                    added: a,
                    timing: t,
                    end: e,
                },
            ) => {
                Arc::ptr_eq(sheet, s)
                    && (timing, end) == (t, e)
                    && added.iter().zip(a).all(|(x, y)| Arc::ptr_eq(x, y))
            }
            _ => false,
        }
    }
}

impl Told {
    fn new(s: &State) -> Self {
        let Some(track) = s.current() else {
            return Self::Said(
                [
                    tr!("Nothing playing"),
                    tr!("Play a song to see its lyrics here"),
                ]
                .map(str::to_owned),
            );
        };
        if let Some(sheet) = &s.lyrics.sheet
            && !s.lyrics.lines().is_empty()
        {
            return Self::Song {
                sheet: sheet.clone(),
                added: [
                    s.lyrics.extra.romanized.clone(),
                    s.lyrics.extra.translated.clone(),
                ],
                timing: s.lyrics.timing,
                end: track.duration,
            };
        }
        let status = s
            .live()
            .map_or_else(|| status_text(s), crate::radio::status);
        let missing = track.is_live() || status == super::missing();
        let status = featherplay_core::i18n::text("", status);
        let artists = track.artists.iter().map(|a| a.name.as_str());
        let artists: Vec<_> = artists.filter(|a| !a.is_empty()).collect();
        let artists = artists.join(", ");
        let title = track.title.as_str();
        let (line, under) = if missing {
            (title, [artists.as_str(), status])
        } else {
            (status, [title, artists.as_str()])
        };
        let under: Vec<_> = under.into_iter().filter(|t| !t.is_empty()).collect();
        Self::Said([line.to_owned(), under.join(" · ")])
    }

    fn song(&self) -> Song {
        match self {
            Self::Song {
                sheet,
                added,
                timing,
                end,
            } => Song::new(sheet.tappable(), &sheet.words, *timing, *end)
                .with_added(&added[0], &added[1]),
            Self::Said([line, under]) => Song::told(line, under),
        }
    }

    fn width(&self, sizes: &Sizes, room: f32) -> f32 {
        let width = match self {
            Self::Song { sheet, .. } => sizes.width(sheet.tappable()),
            Self::Said(_) => sizes.bare,
        };
        width.min(room).max(NARROW)
    }
}

/// How near the window may come to the sides of the screen.
const GAP: f32 = 8.;

/// The zoom on a screen this wide, and how wide the window may be there, in its
/// own points. That gives way first, and its lines wrap. If the narrowest window
/// is still too wide, the zoom does, for all three sizes alike. So a larger size
/// is larger on every screen.
fn fits(wide: f32, zoom: f32) -> (f32, f32) {
    let wide = wide - 2. * GAP;
    let zoom = zoom.min(wide / NARROW);
    (zoom, wide / zoom)
}

fn scale(size: StripSize) -> Sizes {
    let [line, next, most, bare] = match size {
        StripSize::Small => [22., 14., 600., 400.],
        StripSize::Medium => [26., 17., 760., 464.],
        StripSize::Large => [32., 20., 920., 560.],
    };
    Sizes {
        line,
        next,
        most,
        bare,
    }
}

/// What the window looks like. It crosses over to the window.
#[derive(Clone)]
struct Frame {
    look: Look,
    tone: Tone,
    pace: Pace,
    told: Told,
    ms: f64,
    running: bool,
    speed: f64,
    reduced: bool,
    size: StripSize,
    width: f32,
    /// How wide it may be on this screen.
    room: f32,
    locked: bool,
    hint: bool,
}

impl Frame {
    fn new(s: &State, old: Option<&Self>, room: f32) -> Self {
        let theme = s.theme.for_overlay();
        let (tone, pace) = Toned::of(s, s.lyrics.strip.tone.as_ref(), Kind::Strip);
        let prefs = &s.settings.desktop_lyrics;
        let told = Told::new(s);
        let same = |old: &&Self| old.told == told && (old.size, old.room) == (prefs.size, room);
        let width = old
            .filter(same)
            .map_or_else(|| told.width(&scale(prefs.size), room), |old| old.width);
        let player = s.player.as_deref();
        Self {
            look: tone.look(&theme),
            tone,
            pace,
            told,
            ms: s.position_ms as f64,
            running: player.is_some_and(|p| p.audible && p.playing && !p.loading),
            speed: player.map_or(1., |p| f64::from(p.speed.clamp(0.1, 4.))),
            reduced: !s.settings.reduce_motion.motion(!s.wheel.reduced.get()),
            size: prefs.size,
            width,
            room,
            locked: prefs.locked,
            hint: s.lyrics.strip.hint,
        }
    }

    fn clock(&self, since: f64) -> Clock {
        Clock {
            ms: self.ms,
            since,
            speed: self.running.then_some(self.speed),
        }
    }
}

#[derive(Clone, Copy)]
enum Command {
    Resize(i32),
    Open,
    Lock,
    Close,
}

fn apply(s: &mut State, command: Command) {
    match command {
        Command::Resize(step) => edit_desktop(s, |d| {
            if let Some(size) = d.size.step(step) {
                d.size = size;
            }
        }),
        Command::Lock => edit_desktop(s, |d| d.locked = true),
        Command::Close => edit_desktop(s, |d| d.on = false),
        Command::Open => {
            #[cfg(not(feature = "probe"))]
            crate::desktop::show(s);
            #[cfg(feature = "probe")]
            {
                s.hidden = false;
            }
        }
    }
}

/// How long the window says that it is locked.
const SAYS: f64 = 5.;
const TOLD: rune::WakeKey = rune::WakeKey::new(u64::from_be_bytes(*b"strip-by"));

#[derive(Clone, Copy)]
struct At {
    open: f32,
    tools: f32,
    /// How far the next song's colour is.
    way: Way,
    /// How high the ground is.
    tall: f32,
}

#[derive(Default)]
struct Moves {
    followers: Followers<At>,
    began: bool,
    open: Swell,
    tools: Swell,
    turn: Turn,
    tall: Trail,
    clock: Clock,
    /// The pointer is over the window, or the keyboard is in it.
    inside: bool,
    within: bool,
    single: Single,
    told: Option<Told>,
    song: Option<std::rc::Rc<Song>>,
    locked: Option<bool>,
    /// Until when it says that it was locked.
    says: Option<f64>,
}

impl Moves {
    fn at(&self) -> At {
        At {
            open: if self.began { self.open.value() } else { 1. },
            tools: self.tools.value(),
            way: self.turn.way(),
            tall: self.tall.value(),
        }
    }

    /// The window comes back and was never meant to go: it is there at once.
    #[cfg(not(feature = "probe"))]
    fn stand(&mut self, tx: &Tx) {
        self.open.step(true, 0., tx.into(), false);
    }

    #[cfg(feature = "probe")]
    fn shown(&self) -> bool {
        self.began && self.open.value() > 0.
    }

    /// How high the window is. It has room for what leaves it.
    fn high(&self) -> f32 {
        self.single.tall().max(self.tall.value()).ceil()
    }

    /// Move everything on. `open` is false while the window goes away. Whether
    /// the view changed.
    fn poll(&mut self, frame: &Frame, open: bool, tx: &mut Tx) -> bool {
        let now = tx.clock();
        let first = !std::mem::replace(&mut self.began, true);
        let pace = if open { speed::REVEAL } else { speed::CLOSE };
        self.open.step(open, pace, (&*tx).into(), true);
        let plain = first || frame.look.edge.is_some();
        let mut dirty = first
            | (self.turn).poll(
                (frame.tone, frame.pace),
                plain,
                frame.reduced,
                (&*tx).into(),
            );

        if self.locked.replace(frame.locked) == Some(false) && frame.locked {
            self.says = Some(now + SAYS);
        }
        if frame.locked {
            (self.inside, self.within) = (false, false);
        }
        match self.says {
            Some(until) if frame.locked && now < until => tx.wake_at_key(TOLD, until),
            Some(_) => {
                self.says = None;
                tx.cancel_wake(TOLD);
            }
            None => {}
        }
        let note = if self.says.is_some() {
            Some(tr!("Locked. Right-click the tray icon to unlock."))
        } else if frame.hint {
            Some(tr!("Drag to move it · lock it to let clicks through"))
        } else {
            None
        };

        // The buttons are there while they can be pressed or still seen.
        let had = self.tools.open() || self.tools.moving();
        let hot = self.inside || self.within;
        self.tools.step(hot, speed::TOUCH, (&*tx).into(), true);
        dirty |= had != (hot || self.tools.moving());

        if self.told.as_ref() != Some(&frame.told) {
            self.song = Some(frame.told.song().into());
            self.told = Some(frame.told.clone());
        }
        if let Some(song) = &self.song {
            let stage = super::page::single::Stage {
                song,
                sizes: scale(frame.size),
                width: frame.width,
                ms: self.clock.at(now),
                running: frame.running,
                speed: frame.speed,
                reduced: frame.reduced,
                note,
                tools: self.tools.value(),
                inks: frame.tone.lyrics,
            };
            dirty |= self.single.poll(&stage, tx);
        }
        let high = self.single.high();
        if first || frame.reduced || self.tall.goal() == 0. {
            self.tall.jump(high);
        } else if self.tall.goal() != high {
            self.tall.go(high, speed::MOVE, now);
        }
        let grew = self.tall.moving();
        self.tall.step(now);
        // The window gives back the room that it no longer needs.
        dirty |= grew && !self.tall.moving();

        self.followers.at(&self.at());
        if [self.open, self.tools].iter().any(|s| s.moving())
            || self.turn.leaves().is_some()
            || self.tall.moving()
        {
            tx.wake_after(Duration::ZERO);
        }
        dirty
    }
}

/// The live window posts to the main one. The probe is the main one.
trait Target: 'static {
    fn issue(&mut self, command: Command);
    fn moves(&mut self) -> &mut Moves;
}

const CORNER: f32 = 16.;

impl Frame {
    fn render<T: Target>(&self, moves: &Moves) -> El {
        let look = &self.look;
        moves.followers.clear();
        let at = moves.at();
        let (w, h) = (self.width, moves.high());
        let window = small::Frame {
            size: [w, h],
            glass: false,
            round: CORNER,
        };
        // The ground grows from the foot, under what is already in its place.
        let turn = moves.turn.leaves().map(|&last| {
            let to = self.tone;
            moves.followers.shape(&at, move |at, shape| {
                let top = (h - at.tall).max(0.);
                let span = [top, h - top];
                last.spread(&to, at.way, window, span, [w * 0.5, h * 0.5], shape)
            })
        });
        let tall = moves.followers.live(&at, move |at| at.tall / h.max(1.));
        let grows = |el: El| el.origin(0.5, 1.).live_h_frac(&tall);
        let light = grows(window.light(look));
        let ground = window.ground(&self.tone, turn.as_ref(), grows);
        let still = self.reduced;
        let open = moves.followers.live(&at, |at| at.open.clamp(0.002, 1.));
        let way = (moves.followers).live(&at, move |at| {
            [0., if still { 0. } else { RISE * (1. - at.open) }]
        });
        let mut inside = el()
            .absolute(0., 0.)
            .size(w, h)
            .live_offset(&way)
            .child(moves.single.view(h, self.tone.lyrics));
        if !self.locked && (moves.tools.open() || moves.tools.moving()) {
            inside = inside.child(self.tools::<T>(moves, &at, h));
        }
        let panel = el()
            .key("desktop-strip")
            .role("group")
            .label(tr!("Desktop lyrics"))
            .size(w, h)
            .live_opacity(&open)
            .child(ground)
            .child(light)
            .child(inside);
        let panel = if self.locked {
            panel
        } else {
            panel
                .hit()
                .window_drag_only()
                .hover_delays(Duration::ZERO, Duration::from_secs(1))
                .on_hover_change(|m: &mut T, inside, tx| {
                    m.moves().inside = inside;
                    tx.live_only();
                    tx.request_poll();
                })
                .on_focus_within_change(|m: &mut T, within, tx| {
                    m.moves().within = within && tx.focus_visible();
                    tx.live_only();
                    tx.request_poll();
                })
        };
        motion::still(panel)
    }

    /// The window's buttons, in the place of the next line.
    fn tools<T: Target>(&self, moves: &Moves, at: &At, h: f32) -> El {
        let look = &self.look;
        let inks = Inks::plain(look);
        let ink = moves.followers.live(at, |at| at.tools.clamp(0.002, 1.));
        let mut tools = row().gap(2.).center_y().no_window_drag();
        let lettered = |letters: &'static str| {
            move |_: f32, ink: Color| text(letters).font(font(12., 600.)).color(ink)
        };
        for (command, key, label) in [
            (Command::Resize(-1), "strip-smaller", tr!("Smaller")),
            (Command::Resize(1), "strip-larger", tr!("Larger")),
            (Command::Lock, "strip-lock", tr!("Lock: let clicks through")),
            (Command::Open, "strip-open", tr!("Open featherplay")),
            (
                Command::Close,
                "strip-close",
                tr!("Turn off desktop lyrics"),
            ),
        ] {
            let ends = matches!(command, Command::Resize(step) if self.size.step(step).is_none());
            let why = if key == "strip-smaller" {
                tr!("This is the smallest size")
            } else {
                tr!("This is the largest size")
            };
            let say = Say::new(key, label).can(if ends { Can::No(why) } else { Can::Yes });
            let button = match command {
                Command::Resize(-1) => {
                    button::marked(look, inks, Spot::Head, say, On::Never, lettered(tr!("A−")))
                }
                Command::Resize(_) => {
                    button::marked(look, inks, Spot::Head, say, On::Never, lettered(tr!("A+")))
                }
                _ => {
                    let glyph = match command {
                        Command::Lock => Glyph::Lock,
                        Command::Open => Glyph::Open,
                        _ => Glyph::Close,
                    };
                    let mark = |_, ink| glyph.el(16., ink);
                    button::marked(look, inks, Spot::Head, say, On::Never, mark)
                }
            };
            if matches!(command, Command::Lock) {
                let rule = el().size(1., 16.).fill(self.tone.inks[2].alpha(0.35));
                tools = tools.child(row().px(5.).child(rule));
            }
            tools = tools.child(if ends {
                button
            } else {
                button.on_press(move |m: &mut T| m.issue(command))
            });
        }
        let low = 42.;
        let grip = Glyph::Grip.el(16., self.tone.inks[2]);
        el().key("strip-controls")
            .absolute(0., h - low - 0.)
            .size(self.width, low)
            .live_opacity(&ink)
            .child(
                row()
                    .absolute(0., 0.)
                    .size(self.width, 30.)
                    .center()
                    .child(tools),
            )
            .child(grip.absolute(10., 7.).inert().a11y_hidden())
    }
}

#[cfg(feature = "probe")]
impl Target for State {
    fn issue(&mut self, command: Command) {
        apply(self, command);
    }

    fn moves(&mut self) -> &mut Moves {
        &mut self.lyrics.strip.moves
    }
}

/// The probe draws the window in its own, on its own frames.
#[cfg(feature = "probe")]
pub(crate) fn poll_desktop(s: &mut State, tx: &mut Tx) -> bool {
    let open = super::desktop_visible(s);
    if open {
        take_tone(s);
        let frame = previewed(s);
        s.lyrics.strip.moves.clock = frame.clock(tx.clock());
        s.lyrics.strip.frame = Some(frame);
    }
    let strip = &mut s.lyrics.strip;
    let Some(frame) = &strip.frame else {
        return false;
    };
    let dirty = strip.moves.poll(frame, open, tx);
    if !open && !strip.moves.shown() {
        strip.frame = None;
        strip.moves = Moves::default();
        tx.cancel_wake(TOLD);
        tx.cancel_wake(super::page::single::WAKE);
        return true;
    }
    dirty
}

#[cfg(feature = "probe")]
fn previewed(s: &State) -> Frame {
    let wide = s.lyrics.strip.wide.get().unwrap_or(f32::INFINITY);
    Frame::new(
        s,
        s.lyrics.strip.frame.as_ref(),
        fits(wide, crate::appearance::zoom(s)).1,
    )
}

/// On a desk this wide, in its own points.
#[cfg(feature = "probe")]
pub(crate) fn desktop(s: &State, wide: f32) -> El {
    let wide = wide * crate::appearance::zoom(s);
    let strip = &s.lyrics.strip;
    strip.wide.set(Some(wide));
    if super::desktop_visible(s) {
        previewed(s).render::<State>(&strip.moves)
    } else {
        strip.frame.as_ref().map_or_else(el, |frame| {
            frame.render::<State>(&strip.moves).inert().a11y_hidden()
        })
    }
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use featherplay_core::model::ArtistRef;
    use featherplay_lyrics::Line;
    use featherplay_store::ReduceMotion;
    use rune::{Env, Runtime, tooling::HeadlessScopeGuard};

    use super::*;
    use crate::lyrics::install;

    #[test]
    fn strip_names_the_song_without_synced_lyrics() {
        let mut s = crate::probe::start("still-desktop-lyrics", true).unwrap();
        let said = |s: &State| match Told::new(s) {
            Told::Said(said) => said,
            Told::Song { .. } => panic!("no lines have a time"),
        };
        let track = s.player.as_mut().unwrap().current.as_mut().unwrap();
        track.title = "Origami".into();
        track.artists = vec![ArtistRef {
            id: None,
            name: "Scott Buckley".into(),
        }];
        let mut sheet = Sheet::default();
        sheet.plain.push("One".into());
        install(&mut s, sheet.into(), true);
        let who = "Origami · Scott Buckley";
        assert_eq!(said(&s), ["Lines aren't synced for this song", who]);
        let mut sheet = Sheet::failed();
        sheet.plain.push("One".into());
        install(&mut s, sheet.into(), true);
        assert_eq!(said(&s), ["Lines aren't synced for this song", who]);
        install(&mut s, Sheet::default().into(), true);
        let none = "Scott Buckley · No lyrics for this song";
        assert_eq!(said(&s), ["Origami", none]);
        install(&mut s, Sheet::failed().into(), true);
        assert_eq!(said(&s)[1], who);
        let track = s.player.as_mut().unwrap().current.as_mut().unwrap();
        track.artists.clear();
        s.lyrics.sheet = None;
        assert_eq!(said(&s), ["Finding lyrics…", "Origami"]);
        s.player = None;
        let idle = "Play a song to see its lyrics here";
        assert_eq!(said(&s), ["Nothing playing", idle]);
    }

    #[test]
    fn a_larger_size_is_larger_on_every_screen() {
        for long in [0, 1, 3, 9] {
            let mut sheet = Sheet::default();
            sheet.lines.push(Line {
                start: Duration::ZERO,
                text: "Home ".to_owned() + &"on the long road that is calling ".repeat(long),
            });
            let told = Told::Song {
                sheet: sheet.into(),
                added: Default::default(),
                timing: Timing::default(),
                end: None,
            };
            for wide in [360., 540., 720., 800., 1920.] {
                for zoom in [0.8, 1., 1.5, 2.] {
                    let types = StripSize::ALL.map(|size| {
                        let (zoom, room) = fits(wide, zoom);
                        let width = told.width(&scale(size), room);
                        assert!(width * zoom < wide, "{width} on {wide} at {zoom}");
                        told.song().size(0, &scale(size), width) * zoom
                    });
                    assert!(types.is_sorted_by(|a, b| a < b), "{types:?} on {wide}");
                }
            }
        }
        // The app's own zoom, wherever the narrowest window has room for it.
        assert_eq!(fits(720., 2.), (2., 352.));
    }

    fn runtime(texts: &[&str], reduce: ReduceMotion) -> Runtime<State> {
        let mut s = crate::probe::start("still-desktop-lyrics", true).unwrap();
        s.settings.reduce_motion = reduce;
        let mut sheet = Sheet::default();
        for (i, text) in texts.iter().enumerate() {
            sheet.lines.push(Line {
                start: Duration::from_secs(i as u64 * 4),
                text: (*text).into(),
            });
        }
        // Reopening loads the first cached match, which must be this one.
        s.lyrics.cache.clear();
        install(&mut s, Arc::new(sheet), true);
        s.player.as_mut().unwrap().playing = false;
        s.position_ms = 0;
        crate::shell::app(s).headless_runtime((1100., 260.), Env::new(true, 1.))
    }

    fn rest(rt: &mut Runtime<State>) {
        // A cover wakes the window when it lands.
        rt.frame(0.);
        crate::browse::tests::wait_for(rt, "covers", |rt| crate::art::perf_ready(&rt.state));
        for _ in 0..60 {
            rt.frame(1. / 60.);
        }
    }

    fn says(rt: &Runtime<State>, words: &str) -> bool {
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some(words) || e.label.as_deref() == Some(words))
    }

    #[test]
    fn desktop_readings_travel_with_the_sung_line_and_leave_independently() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = runtime(&["青い切手", "赤い切手"], ReduceMotion::On);
        rest(&mut rt);
        let height = |rt: &Runtime<State>| rt.presented("strip-line").unwrap().0[3];
        let bare = height(&rt);
        rt.update(|s, _| {
            s.settings.lyrics_translation = true;
            s.settings.lyrics_translation_target = "en".into();
            s.settings.lyrics_romanization = true;
            crate::lyrics::lookup::answer(s, None, |i| Some(["Aoi kitte", "Akai kitte"][i].into()));
            crate::lyrics::lookup::answer(s, Some("en"), |i| {
                Some(["Blue stamp", "Red stamp"][i].into())
            });
        });
        rest(&mut rt);
        let both = height(&rt);
        assert!(both > bare + 30.);
        assert!(says(&rt, "Aoi kitte") && says(&rt, "Blue stamp"));
        rt.update(|s, _| {
            s.position_ms = 4_200;
            s.settings.lyrics_romanization = false;
            crate::lyrics::lookup::decorate(s);
        });
        rest(&mut rt);
        assert!(height(&rt) < both && height(&rt) > bare);
        assert!(says(&rt, "Red stamp") && !says(&rt, "Akai kitte"));
        assert!(!says(&rt, "Blue stamp"));
    }

    #[test]
    fn a_locked_strip_grows_from_its_foot_and_sleeps_after_the_reading_arrives() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = runtime(&["青い切手", "赤い切手"], ReduceMotion::Off);
        rt.state.settings.desktop_lyrics.locked = true;
        rt.state.lyrics.strip.hint = false;
        rest(&mut rt);
        let bounds = |rt: &Runtime<State>| rt.presented("desktop-strip").unwrap().0;
        let height = |rt: &Runtime<State>| rt.state.lyrics.strip.moves.tall.value();
        let before = bounds(&rt);
        let mut last = height(&rt);
        rt.update(|s, _| {
            s.settings.lyrics_romanization = true;
            s.settings.lyrics_translation = true;
            s.settings.lyrics_translation_target = "en".into();
            crate::lyrics::lookup::answer(s, None, |_| Some("Aoi kitte".into()));
            crate::lyrics::lookup::answer(s, Some("en"), |_| Some("Blue stamp".into()));
        });
        let mut growing = 0;
        for _ in 0..90 {
            rt.frame(1. / 60.);
            let now = height(&rt);
            assert!(
                (now - last).abs() < 18.,
                "height jumped from {last} to {now}"
            );
            growing += usize::from(now > last);
            last = now;
            let panel = bounds(&rt);
            assert!((before[1] + before[3] - panel[1] - panel[3]).abs() < 0.6);
            assert_eq!((before[0], before[2]), (panel[0], panel[2]));
        }
        assert!(growing > 3 && last > before[3] + 30.);
        assert!(rt.state.settings.desktop_lyrics.locked);
        assert!(rt.find("strip-lock").is_none());
        assert_eq!(rt.wake_deadline(), None);
        assert!(!rt.frame(1. / 60.));
    }

    #[test]
    fn closing_keeps_the_last_frame_until_the_strip_is_gone() {
        let _scope = HeadlessScopeGuard::enter();
        for reduced in [ReduceMotion::Off, ReduceMotion::On] {
            let mut rt = runtime(&["The pier", "Late crossing"], reduced);
            rest(&mut rt);
            let strip = |rt: &Runtime<State>| {
                rt.elements()
                    .into_iter()
                    .find(|e| e.key.as_deref() == Some("desktop-strip"))
            };
            let width = strip(&rt).unwrap().rect[2];
            rt.update(|s, _| apply(s, Command::Close));
            let (mut steps, mut last) = (0, 1.);
            for _ in 0..60 {
                rt.frame(1. / 120.);
                if let Some(panel) = strip(&rt) {
                    assert_eq!(panel.rect[2], width);
                    assert!(says(&rt, "The pier") && !says(&rt, "Finding lyrics…"));
                    let ink = panel.opacity * panel.layer_opacity;
                    assert!(ink <= last);
                    steps += usize::from(ink < last);
                    last = ink;
                }
            }
            assert!(steps > 4 && strip(&rt).is_none());
            assert_eq!(rt.wake_deadline(), None);
            rt.update(|s, _| edit_desktop(s, |d| d.on = true));
            for _ in 0..60 {
                rt.frame(1. / 120.);
                assert!(!says(&rt, "Finding lyrics…"));
            }
            assert_eq!(strip(&rt).unwrap().rect[2], width);
            assert!(says(&rt, "The pier"));
        }
    }

    #[test]
    fn strip_keeps_its_width_grows_upwards_and_spends_the_hint_once() {
        let _scope = HeadlessScopeGuard::enter();
        let long = "whenever the long road home is calling ".repeat(3);
        let texts = ["A short line", "Another line of words", &long, "The end"];
        let mut rt = runtime(&texts, ReduceMotion::On);
        rest(&mut rt);
        const HINT: &str = "Drag to move it · lock it to let clicks through";
        assert!(says(&rt, HINT));
        assert!(rt.state.settings.desktop_lyrics.hinted);
        let one = rt.presented("desktop-strip").unwrap().0;
        assert!(rt.find("strip-lock").is_none());
        rt.pointer_move(one[0] + one[2] / 2., one[1] + 20.);
        rest(&mut rt);
        assert_eq!(rt.presented("desktop-strip").unwrap().0, one);
        rt.click("strip-lock");
        rest(&mut rt);
        assert!(rt.state.settings.desktop_lyrics.locked);
        assert!(!says(&rt, HINT) && rt.find("strip-lock").is_none());
        rt.update(|s, _| {
            apply(s, Command::Close);
            edit_desktop(s, |d| (d.on, d.locked) = (true, false));
            s.position_ms = 8_000;
        });
        rest(&mut rt);
        assert!(!says(&rt, HINT) && says(&rt, long.trim()));
        assert_eq!(rt.wake_deadline(), None, "unlock cancelled the lock notice");
        let two = rt.presented("desktop-strip").unwrap().0;
        // The same line, while it is only the next one.
        rt.update(|s, _| s.position_ms = 4_000);
        rest(&mut rt);
        let next = rt.presented("desktop-strip").unwrap().0;
        assert_eq!((one[0], one[2]), (next[0], next[2]));
        assert!((one[1] + one[3] - next[1] - next[3]).abs() < 0.6);
        assert_eq!((one[0], one[2]), (two[0], two[2]));
        assert!(two[3] >= one[3] + 32., "{one:?} / {two:?}");
        assert!((one[1] + one[3] - two[1] - two[3]).abs() < 0.6);
    }

    #[test]
    fn the_next_line_grows_into_its_place_and_reduced_motion_only_fades() {
        let _scope = HeadlessScopeGuard::enter();
        for reduce in [ReduceMotion::Off, ReduceMotion::On] {
            let mut rt = runtime(&["Again", "Again", "Again", "Last"], reduce);
            rt.state.settings.desktop_lyrics.hinted = true;
            rest(&mut rt);
            let place = rt.presented("strip-line").unwrap().0;
            rt.update(|s, _| {
                s.lyrics.strip.hint = false;
                s.position_ms = 3_700;
            });
            rest(&mut rt);
            // As if it were played on to the next line.
            rt.update(|s, _| s.position_ms = 3_900);
            rt.frame(1. / 60.);
            rt.frame(1. / 60.);
            let below = rt.presented("strip-line").unwrap().0[1] - place[1];
            assert_eq!(below > 10., reduce == ReduceMotion::Off, "{below}");
            rest(&mut rt);
            assert_eq!(rt.presented("strip-line").unwrap().0, place);
            assert!(!rt.frame(1. / 60.), "nothing runs at rest");
        }
    }
}
