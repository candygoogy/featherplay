//! The tray player shares the main window's transport and lyric lookup. Only
//! its pin and what moves in it belong to the lifetime of an opening.

use std::sync::Arc;
use std::time::{Duration, Instant};

use featherplay_controller::catalog::Source;
use featherplay_controller::controller::{AccountAction, Action, Change};
use featherplay_core::model::{LikeStatus, RepeatMode, Track, TrackId};
use featherplay_core::queue::EntryId;
use featherplay_core::tr;
use featherplay_integrations::UiCommand;
use rune::{KeyEvent, Tx};

#[cfg(feature = "probe")]
use crate::art;
use crate::controls::{self, Pace, Playing, Turned};
use crate::lyrics::{self, MiniLines};
use crate::ui::Theme;
use crate::ui::look::Look;
use crate::ui::motion::{Swell, speed};
use crate::ui::small::{Kind, Tone, Toned};
use crate::{Page, State};

mod cover;
mod layout;
#[cfg(not(feature = "probe"))]
mod live;
mod moves;
#[cfg(any(test, not(feature = "probe")))]
mod place;
mod seek;
mod view;
mod volume;
#[cfg(not(feature = "probe"))]
pub(crate) use live::{attach, release, restore, settle, tick};

use layout::Layout;
use moves::Moves;

#[cfg(test)]
const WIDTH: f32 = 384.;
/// Height of the large player without words, also used to read old positions.
const DECK: f32 = 210.;
#[cfg(test)]
const WORDS: f32 = 200.;
pub(crate) const COVER: f32 = cover::SIDE;
#[cfg(test)]
pub(crate) const COMPACT: (f32, f32) = (WIDTH, DECK);
#[cfg(test)]
const EXPANDED: (f32, f32) = (WIDTH, DECK + WORDS);
/// From the edges of the screen, until it is carried somewhere.
const GAP: f32 = 8.;

/// The largest zoom up to this one with which a window of this size has room.
pub(crate) fn fits(room: (f32, f32), zoom: f32, size: (f32, f32)) -> f32 {
    let most = |room: f32, size: f32| (room - 2. * GAP) / size;
    zoom.min(most(room.0, size.0)).min(most(room.1, size.1))
}
const REOPEN_GUARD: Duration = Duration::from_millis(400);

#[derive(Default)]
pub(crate) struct Mini {
    open: bool,
    /// Only keep a lyrics pane that was already open when radio started.
    pub(crate) live_note: bool,
    resizing: Option<Swell>,
    pinned: bool,
    dismissed: Option<Instant>,
    /// The colour of the cover that is shown, which stays until the next one
    /// has some.
    tone: Option<Toned>,
    #[cfg(feature = "probe")]
    sleeve: art::Overlay,
    #[cfg(not(feature = "probe"))]
    host: live::Host,
    #[cfg(feature = "probe")]
    moves: Moves,
}

pub(crate) fn is_open(s: &State) -> bool {
    s.mini.open
}

pub(crate) fn expanded(s: &State) -> bool {
    is_open(s) && wants_lyrics(s)
}

fn wants_lyrics(s: &State) -> bool {
    if s.live().is_some() {
        return s.settings.lyrics && s.mini.live_note;
    }
    s.settings.lyrics && s.settings.mini_lyrics && !crate::browse::listening::episode(s)
}

fn layout(s: &State) -> Layout {
    Layout::new(
        s.mini
            .resizing
            .map_or(f32::from(s.settings.mini_large), Swell::value),
    )
}

/// The desktop and its contents take the same step, even on a reversal.
pub(crate) fn resize(s: &mut State, tx: &mut Tx) -> bool {
    let Some(size) = &mut s.mini.resizing else {
        return false;
    };
    let travel = s.settings.reduce_motion.motion(!s.wheel.reduced.get());
    size.step(s.settings.mini_large, speed::MOVE, (&*tx).into(), travel);
    if size.moving() {
        tx.wake_after(Duration::ZERO);
    } else {
        s.mini.resizing = None;
    }
    true
}

pub(crate) fn toggle(s: &mut State) {
    if is_open(s) {
        close(s);
        return;
    }
    // Taking focus away from the flyout can precede the same tray click.
    if s.mini
        .dismissed
        .take()
        .is_some_and(|at| at.elapsed() < REOPEN_GUARD)
    {
        return;
    }
    s.mini.open = true;
    s.mini.pinned = false;
    lyrics::sync(s);
    tick(s);
}

/// The tray icon was pressed at this point of the screen.
#[cfg(not(feature = "probe"))]
pub(crate) fn clicked(s: &mut State, at: (i32, i32)) {
    let zoom = crate::appearance::zoom(s);
    let deck = layout(s).size(false);
    s.mini.host.pressed(at, zoom, deck);
    toggle(s);
    s.mini.host.missed();
}

fn close(s: &mut State) {
    if !is_open(s) {
        return;
    }
    s.mini.open = false;
    s.mini.live_note = false;
    s.mini.resizing = None;
    s.mini.pinned = false;
    #[cfg(not(feature = "probe"))]
    live::hide(s);
    // What the window still says after this is not heard.
    controls::turn_volume(s, Turned::Cancel);
    lyrics::sync(s);
}

pub(crate) fn close_unpinned(s: &mut State) {
    if !s.mini.pinned {
        close(s);
    }
}

#[derive(Clone, Copy)]
enum Command {
    Close,
    Pin,
    Large(bool),
    Expand,
    Show,
    ShowLyrics,
    Retry,
    Line(usize),
    Previous,
    /// The pointer is on Play.
    Wake,
    Toggle,
    Next,
    Rate(LikeStatus),
    Shuffle(bool),
    Repeat(RepeatMode),
    /// The line is in the hand, and leads into the song that comes.
    Meet,
    Seek(u64),
    SeekBy(i64),
    Volume(Turned),
}

fn apply(s: &mut State, command: Command) {
    match command {
        Command::Close => close(s),
        Command::Pin => s.mini.pinned = !s.mini.pinned,
        Command::Show | Command::ShowLyrics => {
            if matches!(command, Command::ShowLyrics)
                && s.settings.lyrics
                && !crate::browse::listening::episode(s)
            {
                s.navigate(Page::Lyrics);
            }
            close_unpinned(s);
            let _ = s.transport.commands.send(UiCommand::Show);
        }
        Command::Large(large) => {
            let change = Change::MiniLarge(large);
            if large != s.settings.mini_large
                && s.send(Action::Account(AccountAction::Set(change.clone())))
            {
                s.mini.resizing.get_or_insert_with(|| {
                    if large {
                        Swell::default()
                    } else {
                        Swell::there()
                    }
                });
                change.apply(&mut s.settings);
            }
        }
        Command::Expand => {
            if s.live().is_some() {
                s.mini.live_note = false;
            } else if s.settings.lyrics && !crate::browse::listening::episode(s) {
                let open = !wants_lyrics(s);
                let change = Change::MiniLyrics(open);
                if s.send(Action::Account(AccountAction::Set(change.clone()))) {
                    change.apply(&mut s.settings);
                    lyrics::sync(s);
                }
            }
        }
        Command::Retry => lyrics::reload(s),
        Command::Line(i) => lyrics::press_line(s, i),
        Command::Meet => s.meet(),
        Command::Seek(ms) => s.seek(ms),
        Command::SeekBy(delta) => s.seek_by(delta),
        Command::Volume(turned) => controls::turn_volume(s, turned),
        Command::Wake => {
            s.send(Action::WakeOutput);
        }
        Command::Previous | Command::Toggle | Command::Next => {
            if s.current().is_some() {
                s.send(match command {
                    Command::Previous => Action::Previous,
                    Command::Next => Action::Next,
                    _ => Action::Toggle,
                });
            }
        }
        Command::Shuffle(on) => {
            s.send(Action::SetShuffle(on));
        }
        Command::Repeat(mode) => {
            s.send(Action::SetRepeat(mode));
        }
        Command::Rate(rating) => {
            if let Some(track) = s.current().cloned() {
                let next = toggled(track.like, rating);
                if next == LikeStatus::Dislike {
                    crate::undo::skip(s, track);
                } else {
                    s.rate(&track, next, s.source());
                }
            }
        }
    }
    tick(s);
}

fn toggled(current: LikeStatus, pressed: LikeStatus) -> LikeStatus {
    if current == pressed {
        LikeStatus::Indifferent
    } else {
        pressed
    }
}

/// Both Rune models use the same controls. A live overlay posts to the main
/// window. The probe already runs there and can issue the command directly.
trait Target: 'static {
    fn issue(&mut self, command: Command);
    fn moves(&mut self) -> &mut Moves;
}

fn panel_key<T: Target>(model: &mut T, event: &KeyEvent, tx: &mut Tx) -> bool {
    let leaves = crate::shell::leaves(event);
    if leaves {
        let [open, held] = model.moves().volume.dismiss();
        if held {
            model.issue(Command::Volume(Turned::Cancel));
        }
        if open {
            tx.request_poll();
            return true;
        }
    }
    if leaves || crate::shell::mini_shortcut(event) {
        if !tx.key_repeat() {
            model.issue(Command::Close);
        }
        return true;
    }
    if !crate::shell::space_plays(event, tx) {
        return false;
    }
    if !tx.key_repeat() {
        model.issue(Command::Toggle);
    }
    true
}

/// What one state of the player looks like. It crosses over to the window.
struct Frame {
    layout: Layout,
    large: bool,
    theme: Theme,
    look: Look,
    tone: Tone,
    pace: Pace,
    reduced: bool,
    #[cfg_attr(all(feature = "probe", not(test)), expect(dead_code))]
    source: Arc<Source>,
    track: Option<Arc<Track>>,
    live: Option<featherplay_core::live::LiveState>,
    can_next: bool,
    can_previous: bool,
    entry: Option<EntryId>,
    /// The song that a seek lands in, and how long it is. In a crossfade that
    /// is the next one already.
    lands: Option<(Playing, u64)>,
    position: u64,
    /// Where the song is that a seek lands in, at that same moment.
    there: u64,
    playing: bool,
    /// How fast the song's clock runs, if it does.
    speed: Option<f64>,
    /// Why this listener can't choose the song or the place in it.
    why: Option<String>,
    /// Whether the songs are shuffled and repeated, and why this listener can't
    /// change that.
    order: (bool, RepeatMode),
    why_order: Option<String>,
    /// The level, and whether it is off.
    volume: (f32, bool),
    /// Where the song came from: 1 from the right, -1 from the left.
    side: f32,
    /// Time left until the words can enter after a quick second skip.
    lyrics_delay: f64,
    pinned: bool,
    offered: bool,
    stage: Option<MiniLines>,
    /// The words lie under the player, away from the taskbar.
    below: bool,
    /// It was carried away from its corner, so it doesn't come up from there.
    away: bool,
}

impl Frame {
    fn new(s: &State, old: Option<&Self>) -> Self {
        let track = s.current().map(|track| {
            old.and_then(|f| f.track.as_ref())
                .filter(|t| t.as_ref() == track)
                .cloned()
                .unwrap_or_else(|| Arc::new(track.clone()))
        });
        let theme = s.theme.for_overlay();
        let (tone, pace) = Toned::of(s, s.mini.tone.as_ref(), Kind::Mini);
        let player = s.player.as_deref();
        let restricted = crate::rooms::controls_hidden(s);
        Self {
            layout: layout(s),
            large: s.settings.mini_large,
            look: tone.look(&theme),
            theme,
            tone,
            pace,
            reduced: !s.settings.reduce_motion.motion(!s.wheel.reduced.get()),
            source: s.source(),
            track,
            live: s.live(),
            can_next: player.is_some_and(|p| p.can_next()),
            can_previous: player.is_none_or(|p| p.can_previous()),
            entry: player.and_then(|p| p.queue.current),
            lands: lands(s),
            position: s.position_ms,
            there: s.landing_at(),
            playing: player.is_some_and(|p| p.playing),
            speed: player
                .filter(|p| p.live().is_none() && p.audible && p.playing && !p.loading)
                .map(|p| f64::from(p.speed.clamp(0.1, 4.))),
            why: restricted
                .then(|| tr!("{} chooses the songs", crate::rooms::host_name(s)).to_string()),
            order: order(s),
            why_order: controls::why_order(s),
            volume: controls::volume_shows(s),
            side: s.controls.names.from,
            lyrics_delay: (s.controls.names.due - s.clock).max(0.),
            pinned: s.mini.pinned,
            offered: s.settings.lyrics && !crate::browse::listening::episode(s),
            stage: wants_lyrics(s).then(|| MiniLines::new(s)),
            below: false,
            away: false,
        }
    }

    fn id(&self) -> Option<&TrackId> {
        self.track.as_ref().map(|track| &track.id)
    }

    #[cfg(any(not(feature = "probe"), test))]
    fn apply_posted(&self, s: &mut State, command: Command) {
        if self.accepts(s, command) {
            apply(s, command);
        }
    }

    /// An overlay command can wait behind a player or account notification.
    #[cfg(any(not(feature = "probe"), test))]
    fn accepts(&self, s: &State, command: Command) -> bool {
        if matches!(
            command,
            Command::Close
                | Command::Pin
                | Command::Large(_)
                | Command::Show
                | Command::ShowLyrics
                | Command::Expand
                | Command::Volume(_)
        ) {
            return true;
        }
        let Some(track) = s.current() else {
            return false;
        };
        if !Arc::ptr_eq(&self.source, &s.source()) {
            return false;
        }
        if matches!(
            command,
            Command::Meet | Command::Seek(_) | Command::SeekBy(_)
        ) {
            return self.lands.as_ref().is_some_and(|((entry, id), _)| {
                *entry == s.landing_entry() && s.lands().is_some_and(|t| t.id == *id)
            });
        }
        // They are for whatever plays. A second press on what the first one
        // changed already asks for nothing new.
        let (shuffle, repeat) = order(s);
        match command {
            Command::Shuffle(_) if self.order.0 != shuffle => return false,
            Command::Repeat(_)
                if self.order.1 != repeat || self.live.is_some() != s.live().is_some() =>
            {
                return false;
            }
            Command::Shuffle(_) | Command::Repeat(_) => return controls::why_order(s).is_none(),
            _ => {}
        }
        if self.id() != Some(&track.id)
            || self.entry != s.player.as_ref().and_then(|p| p.queue.current)
        {
            return false;
        }
        match command {
            // The button must still offer the action the listener saw.
            Command::Rate(rating) => self
                .track
                .as_ref()
                .is_some_and(|shown| toggled(shown.like, rating) == toggled(track.like, rating)),
            Command::Toggle => self.playing == s.player.as_ref().is_some_and(|p| p.playing),
            Command::Line(_) | Command::Retry => {
                let Some(old) = &self.stage else { return false };
                let current = MiniLines::new(s);
                expanded(s)
                    && old.revision == current.revision
                    && match command {
                        Command::Line(i) => old.synced && current.synced && i < current.len(),
                        _ => current.state == lyrics::Match::Failed,
                    }
            }
            _ => true,
        }
    }
}

/// Shuffle and Repeat, both off with no song.
fn order(s: &State) -> (bool, RepeatMode) {
    let player = s.player.as_deref().filter(|p| p.current.is_some());
    player.map_or_else(Default::default, |p| (p.shuffle, p.repeat))
}

fn lands(s: &State) -> Option<(Playing, u64)> {
    let track = s.lands()?;
    Some((
        (s.landing_entry(), track.id.clone()),
        s.landing().unwrap_or_default(),
    ))
}

/// Take the colour of the cover once it is there.
fn take_tone(s: &mut State) {
    if let Some(new) = Toned::take(s, s.mini.tone.as_ref(), Kind::Mini) {
        s.mini.tone = Some(new);
    }
}

#[cfg(feature = "probe")]
impl Target for State {
    fn issue(&mut self, command: Command) {
        // On its way out it says nothing more, as the window itself.
        if is_open(self) {
            apply(self, command);
        }
    }

    fn moves(&mut self) -> &mut Moves {
        &mut self.mini.moves
    }
}

/// The probe draws the window's view in its own, on its own frames.
#[cfg(feature = "probe")]
pub(crate) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    if !is_open(s) && !s.mini.moves.shown() {
        return false;
    }
    take_tone(s);
    let mut sleeve = std::mem::take(&mut s.mini.sleeve);
    let url = s.current().and_then(art::track_url);
    let url = url.map(std::borrow::Cow::into_owned);
    sleeve.pixels(s, url.as_deref(), art::mini_edge(tx.scale()));
    s.mini.sleeve = sleeve;
    let resized = resize(s, tx);
    let frame = Frame::new(s, None);
    let picture = picture(s);
    let open = is_open(s);
    let moves = &mut s.mini.moves;
    moves.clock = crate::ui::small::Clock {
        ms: frame.position as f64,
        since: tx.clock(),
        speed: frame.speed,
    };
    moves.poll(&frame, &picture, open, tx) || resized
}

#[cfg(feature = "probe")]
fn picture(s: &State) -> cover::Picture {
    match s.current().and_then(art::track_url) {
        Some(url) if art::dominant_for(s, &url).is_some() => {
            cover::Picture::Song(url.as_ref().into())
        }
        Some(url) if !art::failed(s, &url) => cover::Picture::Waits,
        _ => cover::Picture::None,
    }
}

#[cfg(feature = "probe")]
pub(crate) fn tick(_: &mut State) {}

/// The size of the window, with room for words that are on their way out.
#[cfg(feature = "probe")]
pub(crate) fn size(s: &State) -> (f32, f32) {
    let words = wants_lyrics(s) || s.mini.moves.roomy();
    layout(s).size(words)
}

#[cfg(feature = "probe")]
pub(crate) fn view(s: &State) -> rune::El {
    let frame = Frame::new(s, None);
    let draw = |picture: &cover::Picture| match picture {
        // As in the live window, only the sleeve rounds the picture.
        cover::Picture::Song(url) => s.image_in(Some(url), frame.layout.cover, 0.),
        _ => rune::el(),
    };
    let now = s.position_ms;
    frame.render::<State>(&s.mini.moves, &draw, now, s.desk, size(s).1)
}

/// The window with its clock, for the tests.
#[cfg(all(test, feature = "probe"))]
pub(crate) fn runtime(s: State) -> rune::Runtime<State> {
    let size = size(&s);
    let mut spec = rune::AppSpec::without_init("mini", size, |s: &State, _: &mut _| view(s));
    spec.poll = Some(|s, _, tx| {
        controls::poll_cover(s, tx);
        controls::poll_colours(s, tx);
        poll(s, tx)
    });
    let mut rt = rune::App::new(spec)
        .with_state(s)
        .headless_runtime(size, rune::Env::new(true, 1.));
    // It fades in first.
    for _ in 0..40 {
        rt.frame(1. / 60.);
    }
    rt
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use rune::Key;

    use super::*;

    /// A poll just before a second, as a pointer or a state brings one, doesn't
    /// make the clock pass over it.
    #[cfg(feature = "probe")]
    #[test]
    fn the_clock_says_every_second() {
        use rune::{AppSpec, Env, tooling::HeadlessScopeGuard};

        struct Panel(Frame, Moves, u64);
        impl Target for Panel {
            fn issue(&mut self, _: Command) {}
            fn moves(&mut self) -> &mut Moves {
                &mut self.1
            }
        }

        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-mini-player", true).unwrap();
        let p = s.player.as_mut().unwrap();
        (p.playing, p.audible, p.loading) = (true, true, false);
        p.current.as_mut().unwrap().duration = Some(std::time::Duration::from_secs(240));
        let mut frame = Frame::new(&s, None);
        frame.stage = None;
        let mut spec = AppSpec::without_init("mini", COMPACT, |m: &Panel, _: &mut _| {
            m.0.render::<Panel>(&m.1, &|_| rune::el(), m.2, false, DECK)
        });
        spec.poll = Some(|Panel(frame, moves, now): &mut Panel, _, tx| {
            *now = (tx.clock() * 1_000.) as u64;
            moves.poll(frame, &cover::Picture::None, true, tx)
        });
        let mut panel = Panel(frame, Moves::default(), 0);
        panel.1.clock = crate::ui::small::Clock {
            ms: 0.,
            since: 0.,
            speed: Some(1.),
        };
        let mut rt = rune::App::new(spec)
            .with_state(panel)
            .headless_runtime(COMPACT, Env::new(true, 1.));
        rt.frame(0.);
        let mut early = Some(4.997);
        let mut said: Vec<(String, f64)> = Vec::new();
        while rt.core().clock < 6.5 {
            let now = rt.core().clock;
            // By its wakes alone once it is open: a frame soon after would put it right.
            let least = if now < 4. { 1. / 60. } else { 0.0001 };
            let wake = rt.wake_deadline().unwrap_or(now + 0.1).max(now + least);
            let to = match early {
                Some(at) if at <= wake => {
                    early = None;
                    rt.update(|_, tx| tx.request_poll());
                    at
                }
                _ => wake,
            };
            rt.frame(to - now);
            let mut texts = rt.elements().into_iter().filter_map(|e| e.text);
            let clock = texts.find(|t| t.contains(':')).unwrap();
            if said.last().is_none_or(|(last, _)| *last != clock) {
                said.push((clock, rt.core().clock));
            }
        }
        let texts: Vec<&str> = said.iter().map(|(text, _)| text.as_str()).collect();
        let whole = [
            "0:00", "0:01", "0:02", "0:03", "0:04", "0:05", "0:06", "0:07",
        ];
        assert_eq!(texts, whole, "{said:?}");
    }

    #[test]
    fn mini_space_after_clicking_next_toggles_once_and_enter_still_skips() {
        use rune::{Env, Runtime, tooling::HeadlessScopeGuard};

        // Run the same view as the overlay without the main window's
        // playback shortcut, and record exactly what it sends.
        struct Recorder {
            frame: Frame,
            commands: Vec<Command>,
            moves: Moves,
        }
        impl Target for Recorder {
            fn issue(&mut self, command: Command) {
                self.commands.push(command);
            }
            fn moves(&mut self) -> &mut Moves {
                &mut self.moves
            }
        }
        let _scope = HeadlessScopeGuard::enter();
        let s = crate::probe::start("mini-player", true).unwrap();
        let model = Recorder {
            frame: Frame::new(&s, None),
            commands: Vec::new(),
            moves: Moves::default(),
        };
        let mut rt = Runtime::new(
            model,
            |m, _| {
                m.frame
                    .render::<Recorder>(&m.moves, &|_| rune::el(), 0, false, DECK)
            },
            COMPACT,
            Env::new(true, 1.),
        );
        rt.frame(0.);
        rt.settle_all();
        rt.click("mini-next");
        assert_eq!(rt.presented_focus_key(), Some("mini-next"));
        let shifted = KeyEvent {
            key: Key::Text(" ".into()),
            mods: rune::Mods::SHIFT,
        };
        rt.key(shifted.clone());
        rt.key_up(shifted);
        let space = KeyEvent::from(Key::Text(" ".into()));
        rt.key(space.clone());
        rt.repeat_key(space.clone());
        rt.key_up(space);
        rt.key(Key::Enter.into());
        rt.key_up(Key::Enter.into());
        rt.frame(1. / 60.);
        assert!(matches!(
            rt.state.commands.as_slice(),
            [Command::Next, Command::Toggle, Command::Next]
        ));

        rt.state.commands.clear();
        for key in ["mini-next", "mini-seek"] {
            rt.update(|_, tx| tx.focus(key, true));
            rt.frame(0.);
            assert_eq!(rt.presented_focus_key(), Some(key));
            let space = KeyEvent::from(Key::Text(" ".into()));
            rt.key(space.clone());
            rt.repeat_key(space.clone());
            rt.key_up(space);
            rt.frame(1. / 60.);
        }
        assert!(matches!(
            rt.state.commands.as_slice(),
            [Command::Next, Command::Toggle]
        ));
    }

    #[test]
    fn mini_close_shortcut_ignores_extra_modifiers_and_repeats() {
        use rune::{Mods, tooling::HeadlessScopeGuard};

        let _scope = HeadlessScopeGuard::enter();
        let s = crate::probe::start("still-mini-player", true).unwrap();
        let mut rt = runtime(s);
        rt.frame(0.);
        rt.settle_all();
        rt.click("mini-pin");
        let shortcut = |mods| KeyEvent {
            key: Key::Command('m'),
            mods,
        };
        for extra in [Mods::SHIFT, Mods::ALT] {
            let chord = shortcut(Mods::CMD | extra);
            rt.key(chord.clone());
            rt.key_up(chord);
            rt.frame(0.);
            assert!(is_open(&rt.state), "closed with {extra:?}");
        }
        let key = shortcut(Mods::CMD);
        rt.repeat_key(key.clone());
        rt.key_up(key.clone());
        rt.frame(0.);
        assert!(is_open(&rt.state));
        rt.key(key.clone());
        rt.key_up(key);
        rt.frame(0.);
        assert!(!is_open(&rt.state));

        // So do the keys that close any window.
        rt.update(|s, _| toggle(s));
        rt.frame(0.);
        rt.settle_all();
        assert!(is_open(&rt.state));
        let key = KeyEvent {
            key: Key::Function(4),
            mods: Mods::ALT,
        };
        rt.key(key.clone());
        rt.key_up(key);
        rt.frame(0.);
        assert!(!is_open(&rt.state));
    }

    #[test]
    fn compact_controls_seek_immediately_and_send_playback_and_rating_actions_once() {
        use rune::tooling::HeadlessScopeGuard;

        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-mini-player", true).unwrap();
        let track = s.player.as_mut().unwrap().current.as_mut().unwrap();
        track.like = LikeStatus::Indifferent;
        let id = track.id.clone();
        let quarter = track.duration.unwrap() / 4;
        let mut rt = runtime(s);
        rt.frame(0.);
        rt.settle_all();
        let ([left, top, width, height], opacity) = rt.presented("mini-seek").unwrap();
        assert_eq!(opacity, 1.);
        let mut actions = rt.state.transport.capture_actions();
        let (x, y) = (left + width / 4., top + height / 2.);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.);
        let sent = actions.try_recv();
        let Ok(Action::SeekTo(at)) = sent else {
            panic!("expected a seek on click, got {sent:?}");
        };
        assert!(at.abs_diff(quarter) <= Duration::from_millis(1));
        assert_eq!(u128::from(rt.state.position_ms), at.as_millis());
        rt.click("mini-play");
        rt.click("mini-prev");
        rt.click("mini-next");
        rt.click("mini-like");
        rt.click("mini-dislike");
        assert!(matches!(actions.try_recv(), Ok(Action::Toggle)));
        assert!(matches!(actions.try_recv(), Ok(Action::Previous)));
        assert!(matches!(actions.try_recv(), Ok(Action::Next)));
        for expected in [LikeStatus::Like, LikeStatus::Dislike] {
            assert!(
                matches!(actions.try_recv(), Ok(Action::RateFrom(song, rating, origin))
                if song == id && rating == expected && Arc::ptr_eq(&origin, &rt.state.source()))
            );
        }
        assert!(matches!(actions.try_recv(), Ok(Action::Next)));
        assert!(actions.is_empty());
        assert!(rt.state.undo.is_some());
        // Taking it back skips nothing.
        rt.click("mini-dislike");
        assert!(matches!(
            actions.try_recv(),
            Ok(Action::RateFrom(_, LikeStatus::Indifferent, _))
        ));
        assert!(actions.is_empty());
        rt.key(Key::Escape.into());
        rt.key_up(Key::Escape.into());
        rt.frame(0.);
        assert!(!is_open(&rt.state));
    }

    #[test]
    fn posted_mini_likes_do_what_was_shown_and_never_cross_tracks_or_accounts() {
        use LikeStatus::{Dislike, Indifferent, Like};
        use featherplay_controller::controller::UiEvent;

        let mut s = crate::probe::start("still-mini-player", true).unwrap();
        let mut player = s.player.clone().unwrap();
        player.current.as_mut().unwrap().like = Indifferent;
        s.event(UiEvent::Player(player.clone()));
        let shown = Arc::new(Frame::new(&s, None));
        let post = s.post();
        let press = |rating| {
            let frame = shown.clone();
            post.send(move |s| frame.apply_posted(s, Command::Rate(rating)));
        };
        let mut actions = s.transport.capture_actions();

        // Both presses left the overlay before it received an updated frame. A
        // second Like is for a heart that was full by then.
        for (second, sends) in [(Like, &[Like][..]), (Dislike, &[Like, Dislike])] {
            press(Like);
            press(second);
            s.drain();
            for expected in sends {
                let sent = actions.try_recv();
                assert!(
                    matches!(&sent, Ok(Action::RateFrom(id, rating, origin))
                        if Some(id) == shown.id() && rating == expected && Arc::ptr_eq(origin, &shown.source)),
                    "expected {expected:?}, got {sent:?}"
                );
            }
            if second == Dislike {
                assert!(matches!(actions.try_recv(), Ok(Action::Next)));
            }
            assert_eq!(Some(&s.current().unwrap().like), sends.last());
            assert!(actions.is_empty());
            if second == Like {
                let id = shown.id().unwrap().clone();
                s.event(UiEvent::RatingResult(id, Some(Indifferent)));
            }
        }

        // A stale Not for me must not undo the dislike, nor can a stale
        // Remove Not for me turn into a skip after a Like.
        let disliked = Frame::new(&s, None);
        press(Dislike);
        press(Like);
        post.send(move |s| disliked.apply_posted(s, Command::Rate(Dislike)));
        s.drain();
        assert!(matches!(
            actions.try_recv(),
            Ok(Action::RateFrom(_, Like, _))
        ));
        assert!(actions.is_empty());

        press(Like);
        let mut other = player.clone();
        other.current.as_mut().unwrap().id.0.push_str("-other");
        s.event(UiEvent::Player(other));
        s.drain();
        assert!(actions.is_empty());

        s.event(UiEvent::Player(player));
        press(Like);
        s.event(UiEvent::Account { signed_in: true });
        s.drain();
        assert_eq!(shown.id(), s.current().map(|track| &track.id));
        assert!(actions.is_empty());
    }

    #[test]
    fn posted_shuffle_and_repeat_set_what_was_shown_for_whatever_plays() {
        use featherplay_controller::controller::{TogetherPhase, UiEvent};

        let mut s = crate::probe::start("still-mini-player", true).unwrap();
        let player = s.player.clone().unwrap();
        assert!(!player.shuffle && player.repeat == RepeatMode::Off);
        let post = s.post();
        let press = |shown: &Arc<Frame>, command| {
            let frame = shown.clone();
            post.send(move |s| frame.apply_posted(s, command));
        };
        let mut actions = s.transport.capture_actions();
        let (shuffle, repeat) = (Command::Shuffle(true), Command::Repeat(RepeatMode::All));

        // Both are pressed twice before the window heard of the first press.
        let shown = Arc::new(Frame::new(&s, None));
        for command in [shuffle, repeat, shuffle, repeat] {
            press(&shown, command);
        }
        s.drain();
        assert!(matches!(actions.try_recv(), Ok(Action::SetShuffle(true))));
        assert!(matches!(
            actions.try_recv(),
            Ok(Action::SetRepeat(RepeatMode::All))
        ));
        assert!(actions.is_empty());
        assert_eq!(Frame::new(&s, None).order, (true, RepeatMode::All));

        // The next song came between a press and its answer.
        s.event(UiEvent::Player(player.clone()));
        let shown = Arc::new(Frame::new(&s, None));
        press(&shown, shuffle);
        let mut other = player.clone();
        other.current.as_mut().unwrap().id.0.push_str("-other");
        s.event(UiEvent::Player(other));
        s.drain();
        assert!(matches!(actions.try_recv(), Ok(Action::SetShuffle(true))));

        // A room that someone else leads, no song, and another account.
        let changes: [fn(&mut State); 3] = [
            |s| {
                let room = crate::rooms::tests::room(false, TogetherPhase::Open);
                s.event(UiEvent::Together(Some(room)));
            },
            |s| {
                s.event(UiEvent::Together(None));
                let mut none = s.player.clone().unwrap();
                none.current = None;
                s.event(UiEvent::Player(none));
            },
            |s| s.event(UiEvent::Account { signed_in: true }),
        ];
        for (i, change) in changes.into_iter().enumerate() {
            s.event(UiEvent::Player(player.clone()));
            let shown = Arc::new(Frame::new(&s, None));
            press(&shown, shuffle);
            press(&shown, repeat);
            change(&mut s);
            if i == 2 {
                s.event(UiEvent::Player(player.clone()));
            }
            s.drain();
            assert!(actions.is_empty(), "change {i}");
        }
    }

    #[test]
    fn episode_skips_in_both_mini_sizes_use_media_time_even_without_a_length() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        for large in [false, true] {
            let mut s = crate::probe::start("still-listening-mini-player", true).unwrap();
            s.settings.mini_large = large;
            let player = s.player.as_mut().unwrap();
            player.speed = if large { 2. } else { 0.5 };
            player.current.as_mut().unwrap().duration = None;
            let start = s.position_ms;
            let mut rt = runtime(s);
            let mut actions = rt.state.transport.capture_actions();
            for (key, ms) in [
                ("mini-back-15", start - 15_000),
                ("mini-forward-30", start + 15_000),
            ] {
                rt.click(key);
                rt.frame(0.);
                assert!(
                    matches!(actions.try_recv(),Ok(Action::SeekTo(at)) if at.as_millis()==u128::from(ms))
                );
            }
        }
    }

    /// Its Repeat says and sends what the one in the bar does, so going past "the list" here
    /// leaves the songs that were to come alone, too.
    #[test]
    fn repeat_goes_through_the_same_three_as_in_the_bar() {
        use rune::tooling::HeadlessScopeGuard;

        let _scope = HeadlessScopeGuard::enter();
        let mut rt = runtime(crate::probe::start("still-mini-player", true).unwrap());
        let mut actions = rt.state.transport.capture_actions();
        for (label, mode) in [
            ("Repeat off", RepeatMode::All),
            ("Repeat the list", RepeatMode::One),
            ("Repeat this song", RepeatMode::Off),
        ] {
            rt.click_by_role("button", label);
            rt.frame(0.);
            let sent: Vec<_> = std::iter::from_fn(|| actions.try_recv().ok()).collect();
            assert!(
                matches!(sent.as_slice(), [Action::SetRepeat(m)] if *m == mode),
                "{label}: {sent:?}"
            );
        }
    }

    #[test]
    fn tab_goes_from_what_plays_to_the_song_and_past_what_the_volume_covers() {
        use rune::tooling::HeadlessScopeGuard;

        const ALL: [&str; 14] = [
            "shuffle", "prev", "play", "next", "repeat", "seek", "like", "dislike", "lyrics",
            "volume", "size", "open", "pin", "close",
        ];
        let _scope = HeadlessScopeGuard::enter();
        for covers in [false, true] {
            let mut rt = runtime(crate::probe::start("still-mini-player", true).unwrap());
            if covers {
                rt.update(|s, tx| s.mini.moves.volume.show(tx.clock()));
                rt.frame(0.);
                rt.settle_all();
            }
            let covered =
                |key: &&str| covers && ["dislike", "close", "pin", "open", "size"].contains(key);
            let walk: Vec<_> = ALL.into_iter().filter(|key| !covered(key)).collect();
            let went: Vec<_> = (0..walk.len())
                .map(|_| {
                    rt.key(Key::Tab.into());
                    rt.frame(0.);
                    let key = rt.presented_focus_key().unwrap_or_default();
                    key.trim_start_matches("mini-").to_owned()
                })
                .collect();
            assert_eq!(went, walk, "covers: {covers}");
        }
    }

    /// The wheel opens the volume for a moment over the button that has the focus.
    #[test]
    fn the_focus_stays_on_a_button_that_the_volume_opens_over() {
        use rune::{WheelEvent, tooling::HeadlessScopeGuard};

        let _scope = HeadlessScopeGuard::enter();
        for key in [
            "mini-dislike",
            "mini-close",
            "mini-pin",
            "mini-open",
            "mini-size",
        ] {
            let mut rt = runtime(crate::probe::start("still-mini-player", true).unwrap());
            rt.update(|_, tx| tx.focus(key, true));
            rt.frame(0.);
            assert_eq!(rt.presented_focus_key(), Some(key));
            rt.wheel_event(WheelEvent::new(0., 60.).at(190., 90.));
            for _ in 0..30 {
                rt.frame(1. / 60.);
                assert_eq!(rt.presented_focus_key(), Some(key));
            }
            assert!(rt.state.mini.moves.volume.open());
            for _ in 0..180 {
                rt.frame(1. / 60.);
            }
            assert!(!rt.state.mini.moves.volume.open());
            assert_eq!(rt.presented_focus_key(), Some(key));
        }
    }

    #[test]
    fn the_open_volume_takes_every_press_on_what_it_covers() {
        use rune::tooling::HeadlessScopeGuard;

        let _scope = HeadlessScopeGuard::enter();
        let mut rt = runtime(crate::probe::start("still-mini-player", true).unwrap());
        let mut actions = rt.state.transport.capture_actions();
        let at = |rt: &rune::Runtime<State>, key| {
            let [x, y, w, h] = rt.presented(key).unwrap().0;
            (x + w * 0.5, y + h * 0.5)
        };
        let press = |rt: &mut rune::Runtime<State>, (x, y)| {
            rt.pointer_down(x, y);
            rt.frame(0.);
            rt.pointer_up(x, y);
            rt.frame(0.);
        };
        let covered = ["mini-dislike", "mini-close"].map(|key| at(&rt, key));
        for open in [true, false] {
            rt.update(move |s, tx| {
                if open {
                    s.mini.moves.volume.show(tx.clock());
                } else {
                    s.mini.moves.volume.dismiss();
                }
                tx.request_poll();
            });
            for _ in 0..60 {
                rt.frame(1. / 60.);
            }
            for place in covered {
                press(&mut rt, place);
            }
            let sent: Vec<_> = std::iter::from_fn(|| actions.try_recv().ok()).collect();
            let rated = sent.iter().any(|a| matches!(a, Action::RateFrom(..)));
            let turned = sent.iter().any(|a| matches!(a, Action::SetVolume { .. }));
            assert_eq!((rated, turned), (!open, open), "{sent:?}");
            assert_eq!(is_open(&rt.state), open);
        }
    }

    #[test]
    fn pinned_seek_previews_the_drag_and_sends_one_seek_on_release() {
        use rune::tooling::HeadlessScopeGuard;

        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("mini-player", true).unwrap();
        let duration = s.current().unwrap().duration.unwrap();
        let mut actions = s.transport.capture_actions();
        let mut rt = runtime(s);
        rt.frame(0.);
        rt.settle_all();
        rt.click("mini-pin");
        let (x, y) = rt.find("mini-seek").unwrap();
        rt.pointer_down(x - 50., y);
        rt.pointer_move(x, y + 2.);
        rt.frame(0.01);
        assert!(rt.state.mini.moves.seek.held());
        assert!(actions.is_empty());
        rt.pointer_up(x, y + 2.);
        rt.frame(0.01);
        assert!(!rt.state.mini.moves.seek.held());
        let Ok(Action::SeekTo(at)) = actions.try_recv() else {
            panic!("expected a seek on release");
        };
        assert!(at.abs_diff(duration / 2) <= Duration::from_millis(1));
        assert!(actions.is_empty());
    }

    #[test]
    fn held_mini_controls_stay_with_their_copy_of_a_repeated_song() {
        use featherplay_controller::controller::UiEvent;
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut unexpected = Vec::new();
        for button in ["mini-seek", "mini-dislike", "mini-forward-30"] {
            let page = if button == "mini-forward-30" {
                "still-listening-mini-player"
            } else {
                "still-mini-player"
            };
            let mut s = crate::probe::start(page, true).unwrap();
            let mut actions = s.transport.capture_actions();
            let mut rt = runtime(s);
            let (x, y) = rt.find(button).unwrap();
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.frame(0.02);
            rt.update(|s, _| {
                let mut player = s.player.clone().unwrap();
                player.queue.current = Some(EntryId(1 << 40));
                s.event(UiEvent::Player(player));
            });
            rt.frame(0.02);
            rt.pointer_up(x, y);
            rt.frame(0.02);
            while let Ok(a) = actions.try_recv() {
                if matches!(a, Action::SeekTo(_) | Action::RateFrom(..) | Action::Next) {
                    unexpected.push((button, a));
                }
            }
        }
        assert!(unexpected.is_empty(), "{unexpected:?}");
    }

    #[test]
    fn a_mini_command_waiting_behind_a_skip_cannot_change_the_next_copy() {
        let mut s = crate::probe::start("still-mini-player", true).unwrap();
        let shown = Frame::new(&s, None);
        let commands = [
            Command::Seek(200),
            Command::SeekBy(-15_000),
            Command::Rate(LikeStatus::Dislike),
            Command::Next,
        ];
        assert!(commands.iter().all(|&command| shown.accepts(&s, command)));
        s.player.as_mut().unwrap().queue.current = Some(EntryId(1 << 40));
        assert!(commands.iter().all(|&command| !shown.accepts(&s, command)));
    }

    #[test]
    fn size_changes_keep_the_song_pin_words_and_keyboard_focus() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-mini-player", true).unwrap();
        s.settings.mini_lyrics = true;
        s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
        let mut rt = runtime(s);
        let id = rt.state.current().unwrap().id.clone();
        let position = rt.state.position_ms;
        assert_eq!(size(&rt.state), (340., 332.));
        rt.click("mini-pin");
        rt.update(|_, tx| tx.focus("mini-size", true));
        rt.frame(0.);
        for large in [true, false] {
            rt.key(Key::Enter.into());
            rt.key_up(Key::Enter.into());
            let mut between = false;
            for _ in 0..60 {
                rt.frame(1. / 60.);
                let (w, h) = size(&rt.state);
                between |= 340. < w && w < 384. && 332. < h && h < 410.;
            }
            assert!(between);
            assert_eq!(rt.state.settings.mini_large, large);
            assert_eq!(
                size(&rt.state),
                if large { (384., 410.) } else { (340., 332.) }
            );
            assert_eq!(rt.presented_focus_key(), Some("mini-size"));
            assert!(rt.state.mini.pinned && expanded(&rt.state));
            assert_eq!(rt.state.current().unwrap().id, id);
            assert_eq!(rt.state.position_ms, position);
        }
        rt.update(|s, _| {
            s.settings.reduce_motion = featherplay_store::ReduceMotion::On;
            crate::rooms::moment(s, "guest").unwrap();
        });
        rt.frame(0.);
        assert!(crate::rooms::controls_hidden(&rt.state));
        assert!(rt.accessibility_action("mini-size", rune::a11y::Action::Click, None));
        rt.frame(1. / 60.);
        assert_eq!(size(&rt.state), (384., 410.));
    }

    #[test]
    fn pinned_player_keeps_its_lyrics_preference_but_reopens_unpinned() {
        use rune::tooling::HeadlessScopeGuard;

        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-lyrics", true).unwrap();
        s.position_ms = 0;
        toggle(&mut s);
        let mut rt = runtime(s);
        rt.frame(0.);
        rt.settle_all();
        assert!(rt.find("mini-stage").is_none());
        rt.click("mini-pin");
        rt.click("mini-lyrics");
        let turned = |rt: &mut rune::Runtime<State>| {
            for _ in 0..60 {
                rt.frame(1. / 60.);
            }
        };
        turned(&mut rt);
        assert!(rt.find("mini-stage").is_some());
        let line = lyrics::regressions::line_key(&rt).unwrap();
        assert!(line.ends_with("-line-0"));
        rt.click(&line);
        assert_eq!(rt.state.position_ms, 22_930);
        close_unpinned(&mut rt.state);
        assert!(expanded(&rt.state));
        rt.update(|s, tx| {
            s.settings.lyrics = false;
            lyrics::sync(s);
            tx.request_poll();
        });
        turned(&mut rt);
        assert!(rt.find("mini-stage").is_none());
        assert!(rt.find("mini-lyrics").is_none());
        assert!(rt.state.settings.mini_lyrics);
        rt.click("mini-close");
        assert!(!is_open(&rt.state));
        rt.state.settings.lyrics = true;
        toggle(&mut rt.state);
        assert!(expanded(&rt.state));
        close_unpinned(&mut rt.state);
        assert!(!is_open(&rt.state));
    }

    #[test]
    fn hidden_main_has_the_lines_and_rejects_stale_overlay_commands() {
        use featherplay_controller::controller::UiEvent;
        let mut s = crate::probe::start("mini-player", true).unwrap();
        s.hidden = true;
        apply(&mut s, Command::Expand);
        assert!(expanded(&s));
        let deadline = Instant::now() + Duration::from_secs(10);
        while !lyrics::ready(&s) {
            assert!(Instant::now() < deadline);
            s.drain();
            std::thread::park_timeout(Duration::from_millis(2));
        }
        let shown = Frame::new(&s, None);
        assert!(shown.stage.as_ref().is_some_and(|stage| stage.synced));
        assert!(shown.accepts(&s, Command::Line(0)));
        assert!(shown.accepts(&s, Command::Seek(200)));
        // The lines stay while they are looked up again, until others come.
        lyrics::reload(&mut s);
        assert!(shown.accepts(&s, Command::Line(0)));
        lyrics::preview_words(&mut s, "come");
        assert!(!shown.accepts(&s, Command::Line(0)));
        s.event(UiEvent::Account { signed_in: true });
        assert_eq!(shown.id(), s.current().map(|track| &track.id));
        assert!(!shown.accepts(&s, Command::Seek(200)));
        assert!(!shown.accepts(&s, Command::Next));
        assert!(shown.accepts(&s, Command::Close));
        close(&mut s);
        assert!(!expanded(&s));
        assert!(lyrics::ready(&s));
    }
}
