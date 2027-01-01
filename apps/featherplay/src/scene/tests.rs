//! Every way between the scene's places and views, turned round and taken back
//! at any moment. Each frame is checked for the order of the layers, for who
//! takes the input, for the focus and for jumps. That reads the tree, so only
//! the checks at rest paint.
//!
//! `Window` drives the real screens. `Plain` drives the scene alone, with
//! simple content, because no screen puts the song beside the library yet.
use std::time::{Duration, Instant};

use featherplay_controller::controller::UiEvent;
use featherplay_store::ReduceMotion;
use rune::{
    App, AppSpec, Cx, El, Env, Key, KeyEvent, Mods, Runtime, WheelEvent, col, el, row,
    tooling::HeadlessScopeGuard,
};

use super::{Frame, Layers, Place, Song, View, watch};
use crate::probe::journeys::desk::Gate;
use crate::ui::size::Class;
use crate::{Page, State, art, browse, lyrics, shell};

const FRAME: f64 = 1. / 60.;
/// Every movement rests by then, and one more frame draws the result.
const REST: usize = 38;
/// The most a spring of ours covers in one frame, with some room.
const STEP: f32 = 0.2;
/// Turned round on its first frame, midway and just before it arrives.
const TURNS: [usize; 3] = [2, 7, 20];

/// A paused song whose lyrics are there, over Settings.
fn settings(dark: bool) -> State {
    let mut s = crate::probe::start("still-settings", dark).unwrap();
    s.settings.reduce_motion = ReduceMotion::Off;
    s.settings.queue_open = false;
    s.settings.nowplaying_side_open = false;
    let mut player = s.player.clone().unwrap();
    player.playing = false;
    s.event(UiEvent::Player(player));
    s
}

fn with_lyrics(mut s: State) -> State {
    let page = s.page;
    s.navigate(Page::Lyrics);
    crate::probe::wait(&mut s, |s| Ok(lyrics::ready(s))).unwrap();
    s.back();
    assert_eq!(s.page, page);
    s
}

fn escape(rt: &mut Runtime<State>) {
    rt.key(Key::Escape.into());
    rt.key_up(Key::Escape.into());
}

fn wheel(rt: &mut Runtime<State>, key: &str, by: f32) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
    rt.wheel_event(WheelEvent::new(0., -by).at(x, y));
}

fn settle(rt: &mut Runtime<State>) {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut still = 0;
    while still < 6 {
        assert!(Instant::now() < deadline, "the window never came to rest");
        let before = rt.stats.commits;
        rt.step_headless(0.1);
        if !art::perf_ready(&rt.state) {
            std::thread::park_timeout(Duration::from_millis(1));
            still = 0;
        } else if rt.stats.commits == before && !rt.state.scene.moving() {
            still += 1;
        } else {
            still = 0;
        }
    }
}

/// How much of the window the song's light had in the last frame, 0 when it is
/// not there.
fn song(rt: &Runtime<State>) -> f32 {
    rt.state.scene.rise().value()
}

/// The key of the first line that is built on the song's page.
fn first(rt: &Runtime<State>) -> Option<String> {
    lyrics::regressions::line_key(rt)
}

/// What has to hold in every frame, whatever is on its way.
fn audit(rt: &Runtime<State>, what: &str) {
    let elements = rt.elements();
    let core = rt.core();
    let paint = core.paint.layer_paint_order();
    let at = |key: &str| {
        let node = core
            .tree
            .nodes
            .iter()
            .position(|n| n.key.as_deref() == Some(key))?;
        // Rune leaves the list empty while tree order is paint order.
        if paint.is_empty() {
            Some(node)
        } else {
            paint.iter().position(|&n| n as usize == node)
        }
    };
    let layers: Vec<_> = ["library-layer", "now-field", "player-bar"]
        .into_iter()
        .filter_map(|key| at(key).map(|place| (place, key)))
        .collect();
    assert!(layers.is_sorted(), "{what}: drawn as {layers:?}");

    let info = |key: &str| elements.iter().find(|e| e.key.as_deref() == Some(key));
    let library = info("library-layer").expect("the library left the tree");
    let hidden = library.rect[2] == 0.;
    let place = rt.state.scene.place();
    let width = elements[0].rect[2];
    let beside = place == Place::Beside && Class::of(width) > Class::Narrow;
    assert_eq!(
        library.inert || hidden,
        place != Place::Bar && !beside,
        "{what}: the library's input at {place:?}"
    );
    assert_eq!(library.layer_opacity, 1., "{what}: the library fades");
    if let Some(song) = info("now-field") {
        assert_eq!(
            song.inert,
            place == Place::Bar,
            "{what}: the song's input at {place:?}"
        );
        let there = rt.state.scene.rise().value() == 1.;
        assert!(!hidden || there, "{what}: hidden early");
    } else {
        assert!(place == Place::Bar && !hidden, "{what}: nothing is shown");
    }
    for e in elements.iter().filter(|e| e.focused) {
        assert!(
            !e.inert && !e.exiting && e.rect[2] > 0.,
            "{what}: the focus is on {}, which is covered or leaving",
            e.path
        );
    }
}

/// Step and audit, and keep the song from jumping.
fn step(rt: &mut Runtime<State>, before: &mut f32, what: &str) {
    rt.step_headless(FRAME);
    audit(rt, what);
    let now = song(rt);
    assert!(
        (now - *before).abs() < STEP,
        "{what}: the song went from {before} to {now}"
    );
    *before = now;
}

fn play(rt: &mut Runtime<State>, frames: usize, what: &str) {
    let mut before = song(rt);
    for i in 0..frames {
        step(rt, &mut before, &format!("{what}, frame {}", i + 1));
    }
}

/// Play until the movement has come to rest and its result is drawn.
fn arrive(rt: &mut Runtime<State>, what: &str) {
    let mut before = song(rt);
    for i in 0.. {
        step(rt, &mut before, &format!("{what}, frame {}", i + 1));
        if !rt.state.scene.moving() {
            break;
        }
        assert!(i < REST, "{what}: still moving");
    }
    play(rt, 2, what);
}

/// Nothing asks for another frame, and none that comes builds the view.
fn assert_rests(rt: &mut Runtime<State>, what: &str) {
    assert!(!rt.state.scene.moving(), "{what}: still moving");
    // The cover of the playing song builds the view whenever it lands, and so does
    // all else that was asked for.
    crate::probe::journeys::desk::landed(rt);
    // Rune sharpens text that was scaled, and a list is read once more.
    for _ in 0..4 {
        rt.frame(0.1);
    }
    let commits = rt.stats.commits;
    for _ in 0..6 {
        assert!(!rt.frame(FRAME), "{what}: still drawing");
    }
    assert_eq!(rt.wake_deadline(), None, "{what}: left a wake behind");
    assert_eq!(rt.stats.commits, commits, "{what}: built after rest");
}

/// The real screens over Settings.
struct Window {
    rt: Runtime<State>,
    scroll: f64,
    _scope: HeadlessScopeGuard,
}

const LIST: &str = "preferences-scroll";

impl Window {
    fn new(state: impl FnOnce() -> State) -> Self {
        let scope = HeadlessScopeGuard::enter();
        let state = state();
        let mut rt = shell::app(state).headless_runtime((1280., 800.), Env::new(true, 1.));
        rt.frame(0.);
        settle(&mut rt);
        // Only the wheel, so nothing in the page has the focus.
        wheel(&mut rt, LIST, 300.);
        settle(&mut rt);
        let scroll = rt.scroll_offset_f64(LIST).unwrap().1;
        assert!(scroll > 200., "Settings did not scroll: {scroll}");
        Self {
            rt,
            scroll,
            _scope: scope,
        }
    }

    /// Ask for a view as the app does, and draw the frame that answers.
    fn go(&mut self, page: Page, what: &str) {
        self.rt.state.post().send(move |s: &mut State| {
            if page == Page::Settings {
                s.back();
            } else {
                s.navigate(page);
            }
        });
        play(&mut self.rt, 1, what);
        assert_eq!(self.rt.state.page, page, "{what}");
    }

    fn check_scroll(&self, what: &str) {
        let now = self.rt.scroll_offset_f64(LIST).unwrap().1;
        assert_eq!(now, self.scroll, "{what}: Settings lost its place");
    }
}

/// From one view to another: turned round after some frames, and again, then
/// all the way there. The second time Escape takes it back out just as early.
/// Now playing and Lyrics are one step of the history, so one is enough.
fn between(dark: bool, from: Page, to: Page) {
    let mut w = Window::new(|| with_lyrics(settings(dark)));
    let start = |w: &mut Window| {
        if w.rt.state.page != from {
            w.go(from, "to the start");
            arrive(&mut w.rt, "to the start");
        }
    };
    for frames in TURNS {
        start(&mut w);
        let what = format!("{from:?} to {to:?}, turned after {frames}");
        for page in [to, from] {
            w.go(page, &what);
            play(&mut w.rt, frames - 1, &what);
        }
        w.go(to, &what);
        arrive(&mut w.rt, &what);
        assert_eq!(song(&w.rt), f32::from(to.is_stage()), "{what}");
        assert_rests(&mut w.rt, &what);
        w.check_scroll(&what);

        let what = format!("{from:?} to {to:?}, Escape after {frames}");
        start(&mut w);
        w.go(to, &what);
        play(&mut w.rt, frames - 1, &what);
        if to.is_stage() {
            escape(&mut w.rt);
        }
        arrive(&mut w.rt, &what);
        assert_eq!(w.rt.state.page, Page::Settings, "{what}");
        assert_eq!(song(&w.rt), 0., "{what}");
        w.check_scroll(&what);
    }
    assert_rests(&mut w.rt, "at the end");
}

macro_rules! between {
    ($($name:ident $dark:literal $from:ident $to:ident;)*) => {$(
        #[test]
        fn $name() {
            between($dark, Page::$from, Page::$to);
        }
    )*};
}

between! {
    from_the_library_to_the_cover true Settings NowPlaying;
    from_the_library_to_the_lyrics true Settings Lyrics;
    from_the_cover_to_the_lyrics true NowPlaying Lyrics;
    from_the_cover_to_the_library true NowPlaying Settings;
    from_the_lyrics_to_the_cover true Lyrics NowPlaying;
    from_the_lyrics_to_the_library true Lyrics Settings;
    from_the_library_to_the_lyrics_in_the_light_theme false Settings Lyrics;
}

/// The lyrics arrive whenever they do. The way there is the same.
#[test]
fn lyrics_that_are_not_loaded_yet_open_the_same_way() {
    let mut w = Window::new(|| settings(true));
    // Nothing the app asks for arrives until this opens.
    let gate = Gate::close(&w.rt.state.transport.runtime);
    w.go(Page::Lyrics, "not loaded");
    play(&mut w.rt, 3, "not loaded");
    w.go(Page::Settings, "not loaded, back");
    play(&mut w.rt, 3, "not loaded, back");
    w.go(Page::Lyrics, "not loaded, again");
    play(&mut w.rt, 8, "not loaded, again");
    assert!(!lyrics::ready(&w.rt.state) && first(&w.rt).is_none());
    drop(gate);
    // However long that takes, no time passes in the window.
    while !lyrics::ready(&w.rt.state) {
        std::thread::park_timeout(Duration::from_millis(1));
        w.rt.step_headless(0.);
    }
    arrive(&mut w.rt, "loaded");
    assert!(first(&w.rt).is_some(), "the lyrics never came");
    settle(&mut w.rt);
    assert_rests(&mut w.rt, "loaded");
    escape(&mut w.rt);
    arrive(&mut w.rt, "loaded, Escape");
    assert_eq!(w.rt.state.page, Page::Settings);
    w.check_scroll("loaded, Escape");
}

/// The lines leave with the song. Only then are they let go, also when a
/// resize ends the movement.
#[test]
fn the_lines_stay_on_the_song_until_it_has_left() {
    let loaded = |rt: &Runtime<State>| rt.state.lyrics.next_cue(0, false).is_some();
    let mut w = Window::new(|| with_lyrics(settings(true)));
    w.go(Page::Lyrics, "open");
    settle(&mut w.rt);
    for turned in [true, false] {
        let key = first(&w.rt).expect("no lines");
        let line = w.rt.presented(&key).unwrap().0;
        escape(&mut w.rt);
        play(&mut w.rt, 1, "closing");
        assert_eq!(w.rt.presented(&key).map(|l| l.0), Some(line));
        while song(&w.rt) > 0. {
            assert!(first(&w.rt).is_some(), "at {}", song(&w.rt));
            play(&mut w.rt, 1, "closing");
            if turned && song(&w.rt) < 0.5 {
                w.go(Page::Lyrics, "turned");
                assert!(first(&w.rt).is_some(), "turned");
                settle(&mut w.rt);
                break;
            }
        }
    }
    play(&mut w.rt, 2, "closed");
    assert!(!loaded(&w.rt), "the lines outlive the song");

    for (width, still) in [(601., true), (900., false)] {
        w.rt.set_viewport((600., 800.), 1.);
        settle(&mut w.rt);
        w.go(Page::Lyrics, "narrow");
        settle(&mut w.rt);
        w.go(Page::Settings, "narrow");
        play(&mut w.rt, 5, "narrow");
        w.rt.set_viewport((width, 800.), 1.);
        w.rt.step_headless(FRAME);
        assert_eq!(w.rt.state.scene.moving(), still, "resized to {width}");
        settle(&mut w.rt);
        assert!(!loaded(&w.rt), "the lines outlive a resize to {width}");
    }
}

/// An episode's notes never lie over Home, and Home keeps its own layout
/// under the page while that comes and goes.
#[test]
fn notes_and_home_keep_apart_while_the_song_comes_and_goes() {
    let _scope = HeadlessScopeGuard::enter();
    for width in [480., 1100., 1600.] {
        let mut s = crate::probe::start("still-listening-now-playing", true).unwrap();
        s.settings.reduce_motion = ReduceMotion::Off;
        s.settings.queue_open = false;
        s.settings.nowplaying_side_open = true;
        s.navigate(Page::Home);
        let mut rt = shell::app(s).headless_runtime((width, 900.), Env::new(true, 1.));
        rt.frame(0.);
        settle(&mut rt);
        let home = rt.presented("home-now").unwrap().0;
        for page in [Page::NowPlaying, Page::Home, Page::NowPlaying, Page::Home] {
            rt.state.post().send(move |s: &mut State| match page {
                Page::Home => s.back(),
                _ => s.navigate(page),
            });
            for frame in 0..60 {
                rt.step_headless(FRAME);
                let rise = song(&rt);
                let notes = rt.presented("now-episode").map_or(0., |p| p.1);
                let what = format!("{width}, to {page:?}, frame {frame}, {rise}");
                assert!(rise > 0.5 || notes < 0.02, "{what}: notes at {notes}");
                if rise < 1. {
                    let now = rt.presented("home-now").unwrap().0;
                    assert_eq!(now, home, "{what}: Home changed");
                }
            }
            // In between, the page has no room for them beside the cover.
            if page == Page::NowPlaying && width != 1100. {
                assert_eq!(rt.presented("now-episode").unwrap().1, 1., "{width}");
            }
        }
    }
}

/// What a replaced account had on the page, and the way back to it, go at
/// once, also under the song.
#[test]
fn a_covered_page_leaves_with_its_account() {
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("library", true).unwrap();
    let mut rt = shell::app(s).headless_runtime((1280., 800.), Env::new(true, 1.));
    rt.frame(0.);
    settle(&mut rt);
    let list = super::list(&rt.state);
    let row = focusable(&rt, &list);
    let focused = row.clone();
    rt.update(move |_, tx| tx.focus(&focused, true));
    play(&mut rt, 2, "focused");
    assert_eq!(focus(&rt), Some((row.clone(), true)));
    rt.state.post().send(|s| s.navigate(Page::NowPlaying));
    settle(&mut rt);
    let held = |rt: &Runtime<State>| {
        let elements = rt.elements();
        let old = |e: &&str| *e == list || *e == row;
        elements
            .iter()
            .filter_map(|e| e.key.as_deref())
            .any(|e| old(&e))
    };
    assert!(held(&rt), "nothing was kept under the song");
    assert!(rt.state.scene.openers.iter().any(Option::is_some));
    rt.state.post().send(|s| s.event(UiEvent::Unreachable));
    rt.step_headless(FRAME);
    assert_eq!(rt.state.scene.place(), Place::Whole);
    assert!(!held(&rt), "the old page is still there");
    assert!(rt.state.scene.openers.iter().all(Option::is_none));
    assert_eq!(rt.state.scene.spot.0.borrow().offset, 0.);
}

/// Back is where the page under it has its own way back. A press there
/// belongs to the song from the first frame it is drawn in, and to the page
/// from the first frame the song leaves in.
#[test]
fn back_takes_its_presses_from_the_first_frame() {
    let mut w = Window::new(|| with_lyrics(settings(true)));
    for frames in [1, 2, 3] {
        for round in 0..2 {
            let what = format!("{frames} frames, round {round}");
            w.go(Page::Lyrics, &what);
            play(&mut w.rt, frames - 1, &what);
            let (x, y) = w.rt.find("song-back").unwrap();
            w.rt.pointer_move(x, y);
            w.rt.pointer_down(x, y);
            play(&mut w.rt, 1, &what);
            w.rt.pointer_up(x, y);
            play(&mut w.rt, 1, &what);
            assert_eq!(w.rt.state.page, Page::Settings, "{what}");
            play(&mut w.rt, frames - 1, &what);
        }
        // The leaving song lies over this button.
        let (x, y) = w.rt.find("back").unwrap();
        w.rt.pointer_move(x, y);
        w.rt.pointer_down(x, y);
        w.rt.step_headless(FRAME);
        w.rt.pointer_up(x, y);
        w.rt.step_headless(FRAME);
        assert_eq!(w.rt.state.page, Page::Home, "after {frames} frames");
        w.rt.update(|s, _| s.forward());
        arrive(&mut w.rt, "forward");
    }
}

/// The sidebar's piece of the title bar belongs to the sidebar. It keeps its
/// size and its colour under a song that comes or goes, and while pages change.
#[test]
fn the_sidebar_and_its_title_bar_keep_still_during_a_change() {
    let mut w = Window::new(|| with_lyrics(settings(true)));
    let boxes = |rt: &Runtime<State>| -> Vec<_> {
        let elements = rt.elements();
        ["sidebar-top", "home", "back"]
            .map(|key| {
                let e = elements.iter().find(|e| e.key.as_deref() == Some(key));
                e.map(|e| (e.rect, e.fill, e.opacity * e.layer_opacity))
            })
            .into()
    };
    // Settings has its sections there.
    w.go(Page::History, "still");
    settle(&mut w.rt);
    let still = boxes(&w.rt);
    assert!(still.iter().all(Option::is_some));
    // A page that is left by Back also brings the one before it.
    for (page, frames) in [
        (Some(Page::Lyrics), 12),
        (None, 12),
        (Some(Page::NowPlaying), 5),
        (None, REST),
        (Some(Page::Library), 12),
        (None, REST),
    ] {
        let go = move |s: &mut State| match page {
            Some(page) => s.navigate(page),
            None => s.back(),
        };
        w.rt.state.post().send(go);
        play(&mut w.rt, 1, "still");
        assert_eq!(boxes(&w.rt)[..2], still[..2], "to {page:?}");
        for frame in 0..frames {
            play(&mut w.rt, 1, "still");
            assert_eq!(boxes(&w.rt)[..2], still[..2], "to {page:?}, frame {frame}");
        }
    }
    assert_eq!(boxes(&w.rt)[2].unwrap().0, still[2].unwrap().0);
}

/// The key that has the focus, and whether it shows.
fn focus(rt: &Runtime<State>) -> Option<(String, bool)> {
    let e = rt.elements().into_iter().find(|e| e.focused)?;
    Some((e.key?, e.focus_visible))
}

/// Something in a list that takes the focus and is in view.
fn focusable(rt: &Runtime<State>, list: &str) -> String {
    let elements = rt.elements();
    let e = elements
        .iter()
        .find(|e| {
            e.focusable
                && e.key.is_some()
                && e.path.split('/').any(|part| part == list)
                && e.visible[3] == e.rect[3]
                && e.rect[1] > 200.
                && e.rect[1] < 500.
        })
        .expect("nothing to focus in the list");
    e.key.clone().unwrap()
}

#[test]
fn the_focus_returns_to_what_opened_the_song() {
    let chord = KeyEvent {
        key: Key::Command('l'),
        mods: Mods::CMD,
    };
    let mut w = Window::new(|| with_lyrics(settings(true)));
    let key = focusable(&w.rt, LIST);
    let wanted = key.clone();
    w.rt.update(move |_, tx| tx.focus(&wanted, true));
    play(&mut w.rt, 2, "focused");
    let was = Some((key.clone(), true));
    assert_eq!(focus(&w.rt), was);
    for frames in [2, 9, REST] {
        w.rt.key(chord.clone());
        w.rt.key_up(chord.clone());
        play(&mut w.rt, frames, "opening");
        assert_eq!(w.rt.state.page, Page::Lyrics);
        assert_ne!(focus(&w.rt).map(|f| f.0), Some(key.clone()));
        escape(&mut w.rt);
        arrive(&mut w.rt, "closing");
        assert_eq!(focus(&w.rt), was, "after {frames} frames");
        w.check_scroll("focus");
    }
}

#[derive(Clone, Copy, Debug)]
enum Input {
    Click,
    /// Enter on the button, and Alt and an arrow back.
    Keys,
}

/// Go from Settings back to Home, and forward to it again.
fn there_and_back(input: Input, focused: bool) {
    let mut w = Window::new(|| settings(true));
    let click = |rt: &mut Runtime<State>, key: &str| {
        let (x, y) = rt.find(key).unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    };
    let key = focused.then(|| focusable(&w.rt, LIST));
    if let Some(key) = key.clone() {
        w.rt.update(move |_, tx| tx.focus(&key, true));
        play(&mut w.rt, 2, "focused");
    }
    let place = |rt: &Runtime<State>| rt.scroll_offset_f64(LIST).map(|o| o.1);
    let mut left = w.scroll;
    match (input, focused) {
        (Input::Click, _) => click(&mut w.rt, "back"),
        (Input::Keys, false) => {
            w.rt.update(|_, tx| tx.focus("back", true));
            play(&mut w.rt, 2, "focused");
            w.rt.key(Key::Enter.into());
            w.rt.key_up(Key::Enter.into());
        }
        (Input::Keys, true) => {
            // From inside the page only a shortcut leaves it at once.
            left = place(&w.rt).unwrap();
        }
    }
    let arrow = |w: &mut Window, key: Key| {
        let event = KeyEvent {
            key,
            mods: Mods::ALT,
        };
        w.rt.key(event.clone());
        w.rt.key_up(event);
    };
    let by_arrow = matches!((input, focused), (Input::Keys, true));
    if by_arrow {
        arrow(&mut w, Key::Left);
    }
    play(&mut w.rt, 1, "away");
    assert_ne!(w.rt.state.page, Page::Settings);
    assert!(place(&w.rt).is_none(), "Settings lingers");
    settle(&mut w.rt);
    match input {
        Input::Click => click(&mut w.rt, "forward"),
        Input::Keys => arrow(&mut w, Key::Right),
    }
    for frame in 0..4 {
        play(&mut w.rt, 1, "back");
        if frame > 0 {
            assert_eq!(place(&w.rt), Some(left), "{input:?}, frame {frame}");
        }
    }
    assert!(w.rt.state.scene.returning.is_none(), "still scrolling");
    settle(&mut w.rt);
    assert_eq!(w.rt.state.page, Page::Settings);
    assert_eq!(place(&w.rt), Some(left), "{input:?}, at rest");
    if by_arrow {
        assert_eq!(focus(&w.rt).map(|f| f.0), key);
    }
    assert_rests(&mut w.rt, "back");
}

#[test]
fn a_page_comes_back_scrolled_and_focused() {
    there_and_back(Input::Click, false);
    there_and_back(Input::Keys, false);
    there_and_back(Input::Keys, true);
}

/// The wheel wins over a page that is still on its way to its old place.
#[test]
fn a_page_that_is_scrolled_again_stays_there() {
    let mut w = Window::new(|| settings(true));
    w.go(Page::History, "away");
    settle(&mut w.rt);
    w.go(Page::Settings, "back");
    wheel(&mut w.rt, LIST, 40.);
    settle(&mut w.rt);
    let now = w.rt.scroll_offset_f64(LIST).unwrap().1;
    assert!(now != w.scroll, "the wheel did nothing: {now}");
}

#[test]
fn wheel_beside_a_shorter_column_scrolls_its_page() {
    let _scope = HeadlessScopeGuard::enter();
    let mut missed = Vec::new();
    for page in ["stats", "history", "home", "long-playlist"] {
        let state = crate::probe::start(page, true).unwrap();
        let mut rt = browse::tests::still(state, (2560., 480.));
        let list = super::list(&rt.state);
        if page == "stats" {
            // Even the first day of a month can have no songs.
            browse::tests::wait_for(&mut rt, "periods", |rt| rt.find("stats-all").is_some());
            rt.click("stats-all");
            browse::tests::wait_for(&mut rt, "songs", |rt| rt.find("stats-songs").is_some());
        }
        settle(&mut rt);
        assert!(
            rt.scroll_max_f64(&list).unwrap().1 > 80.,
            "{page} has no room to scroll"
        );
        let [left, _, width, _] = rt.presented("page-content").unwrap().0;
        for (x, notch) in [(left + 20., false), (left + width - 20., true)] {
            let before = rt.scroll_offset_f64(&list).unwrap().1;
            if notch {
                rt.wheel_event(
                    WheelEvent::new(0., -60.)
                        .at(x, 210.)
                        .notch(true)
                        .ticks(Some(-1.)),
                );
            } else {
                rt.wheel(x, 210., -40.);
            }
            settle(&mut rt);
            if rt.scroll_offset_f64(&list).unwrap().1 <= before {
                missed.push((page, x));
            }
        }
    }
    assert!(missed.is_empty(), "{missed:?}");
}

/// A search in Settings is part of where the page was left. A new visit has
/// none, and a list that took another's place starts at its top.
#[test]
fn settings_come_back_with_their_search() {
    let mut w = Window::new(|| settings(true));
    let left = |rt: &Runtime<State>| {
        let list = super::list(&rt.state);
        let at = rt.scroll_offset_f64(&list).unwrap().1;
        (list, at)
    };
    w.rt.update(|s, _| crate::preferences::search(s, "play".into()));
    settle(&mut w.rt);
    let list = super::list(&w.rt.state);
    assert_ne!(list, LIST);
    wheel(&mut w.rt, &list, 200.);
    settle(&mut w.rt);
    let was = left(&w.rt);
    assert!(was.1 > 100., "the results did not scroll: {was:?}");
    let back = |w: &mut Window| {
        w.rt.state
            .post()
            .send(|s: &mut State| s.navigate(Page::History));
        w.rt.step_headless(FRAME);
        settle(&mut w.rt);
        w.go(Page::Settings, "back");
        settle(&mut w.rt);
    };
    back(&mut w);
    assert_eq!(left(&w.rt), was);

    w.rt.update(|s, _| crate::preferences::search(s, String::new()));
    settle(&mut w.rt);
    let was = left(&w.rt);
    back(&mut w);
    assert_eq!(left(&w.rt), was, "the offset of the results");

    w.rt.update(|s, _| crate::preferences::search(s, "play".into()));
    settle(&mut w.rt);
    for page in [Page::History, Page::Settings] {
        w.rt.state
            .post()
            .send(move |s: &mut State| s.navigate(page));
        w.rt.step_headless(FRAME);
        settle(&mut w.rt);
    }
    assert_eq!(left(&w.rt), (LIST.to_owned(), 0.), "a new visit");
}

/// These pages are read again when they come back, and may first be shorter
/// than they were. The window is low because the offline lists are short.
fn comes_back(page: &str) {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start(page, true).unwrap();
    s.settings.reduce_motion = ReduceMotion::Off;
    let mut rt = shell::app(s).headless_runtime((860., 360.), Env::new(true, 1.));
    rt.frame(0.);
    settle(&mut rt);
    let was = rt.state.page;
    let list = super::list(&rt.state);
    // Near its top: the bar lies over the rest in a window this low.
    let ([x, y, ..], _) = rt.presented(&list).unwrap();
    rt.wheel_event(WheelEvent::new(0., -180.).at(x + 40., y + 12.));
    settle(&mut rt);
    let left = rt.scroll_offset_f64(&list).unwrap().1;
    assert!(left > 60., "{page} did not scroll: {left}");
    rt.state
        .post()
        .send(|s: &mut State| s.navigate(Page::Settings));
    play(&mut rt, 1, "away");
    settle(&mut rt);
    rt.state.post().send(|s: &mut State| s.back());
    play(&mut rt, 1, "back");
    let deadline = Instant::now() + Duration::from_secs(10);
    while rt.state.scene.returning.is_some()
        || matches!(was, Page::List | Page::Library | Page::Search)
            && !browse::perf_ready(&rt.state).unwrap()
    {
        assert!(Instant::now() < deadline, "{page} never came back");
        play(&mut rt, 1, "back");
        std::thread::park_timeout(Duration::from_millis(1));
    }
    settle(&mut rt);
    assert_eq!(rt.state.page, was);
    let list = super::list(&rt.state);
    assert_eq!(rt.scroll_offset_f64(&list).unwrap().1, left, "{page}");
}

#[test]
fn a_page_that_is_read_again_comes_back_scrolled() {
    for page in ["playlist", "home", "library", "search"] {
        comes_back(page);
    }
}

/// The scene with a list for a library and boxes for the rest.
fn plain(s: &State, cx: &mut Cx<State>) -> El {
    let (w, h) = cx.window_size();
    let f = Frame::new(s, cx, Class::of(w), false, true);
    let button = |key: &str| {
        el().key(key.to_owned())
            .size(80., 30.)
            .focusable(true)
            .on_press(|_: &mut State| {})
    };
    let library = f.library(s, [0.; 6], || {
        let list = col()
            .key(LIST)
            .w_full()
            .h(h - 84.)
            .min_h(0.)
            .scroll(rune::ScrollSpec::default());
        let page = list
            // Just enough to scroll by 250.
            .children((0..34).map(|i| button(&format!("row-{i}"))))
            .child(el().key(format!("zoom-{}", s.settings.zoom)));
        let page = watch(page, 0);
        col().child(col().key("page").w((w - f.clear()).max(1.)).child(page))
    });
    let (x, width) = f.song();
    let (words, next) = (f.words(), f.list());
    let song = f.song_shown().then(|| {
        let view = |key: &str, k: f32| el().key(key.to_owned()).size(100. * k, 10.);
        col()
            .key("plain-song")
            .absolute(x, 0.)
            .size(width, h)
            .hit()
            .child(button("song-back"))
            .child(view("cover", (1. - words) * (1. - next)))
            .child(view("words", words))
            .child(view("next", next))
    });
    let layers = Layers {
        library,
        drawer: None,
        song: song.map(|room| Song {
            light: el(),
            head: None,
            room,
            flight: None,
        }),
        next: None,
        foot: None,
        card: None,
        tools: None,
        bar: Some(
            row()
                .key("player-bar")
                .absolute(0., h - 84.)
                .size(w, 84.)
                .hit()
                .child(button("bar-current").on_press(|s: &mut State| s.settings.zoom += 1)),
        ),
    };
    // As every window of the app ends.
    let root = crate::ui::motion::still(col().key("plain").w_full().h_full());
    super::keep(s, f.draw(root, layers))
}

struct Plain {
    rt: Runtime<State>,
    width: f32,
    _scope: HeadlessScopeGuard,
}

type Stop = (Place, View);

const STOPS: [Stop; 7] = [
    (Place::Bar, View::Cover),
    (Place::Beside, View::Cover),
    (Place::Beside, View::Lyrics),
    (Place::Beside, View::UpNext),
    (Place::Whole, View::Cover),
    (Place::Whole, View::Lyrics),
    (Place::Whole, View::UpNext),
];

/// What a screen's button would do.
fn stop(s: &mut State, (place, view): Stop) {
    if place == Place::Whole {
        s.navigate(if view == View::Lyrics {
            Page::Lyrics
        } else {
            Page::NowPlaying
        });
    } else if s.page.is_stage() {
        s.back();
    }
    if place == Place::Bar {
        while s.scene.place() != Place::Bar {
            s.scene.close();
        }
    } else {
        s.scene.open(place, view);
    }
}

impl Plain {
    fn new(width: f32) -> Self {
        let scope = HeadlessScopeGuard::enter();
        let state = with_lyrics(settings(true));
        let spec = AppSpec::<State> {
            poll: Some(|s, _, tx| s.poll(tx)),
            on_key: Some(shell::key),
            ..AppSpec::without_init("plain", (width, 800.), plain)
        };
        let app = crate::wheel::configure(App::new(spec), state);
        let mut rt = app.headless_runtime((width, 800.), Env::new(true, 1.));
        rt.frame(0.);
        settle(&mut rt);
        wheel(&mut rt, LIST, 250.);
        settle(&mut rt);
        Self {
            rt,
            width,
            _scope: scope,
        }
    }

    fn go(&mut self, to: Stop, what: &str) {
        self.rt.state.post().send(move |s: &mut State| stop(s, to));
        play(&mut self.rt, 1, what);
    }

    fn rect(&self, key: &str) -> [f32; 4] {
        self.rt
            .presented(key)
            .unwrap_or_else(|| panic!("no {key}"))
            .0
    }

    /// One place, one view, and the library clear of the song or under it.
    fn check(&self, (place, view): Stop, what: &str) {
        assert_eq!(self.rt.state.scene.place(), place, "{what}");
        assert_eq!(
            self.rt.scroll_offset_f64(LIST).unwrap().1,
            250.,
            "{what}: the library lost its place"
        );
        if place == Place::Bar {
            assert!(self.rt.find("plain-song").is_none(), "{what}");
            assert_eq!(self.rect("page")[2], self.width, "{what}");
            return;
        }
        let song = self.rect("plain-song");
        let wide = match (place, self.width as u32) {
            (Place::Whole, _) | (_, ..800) => self.width,
            (_, ..1040) => 360.,
            (_, ..1400) => 400.,
            _ => 480.,
        };
        assert_eq!((song[0], song[2]), (self.width - wide, wide), "{what}");
        if wide < self.width {
            let page = self.rect("page");
            assert_eq!(page[0] + page[2], song[0], "{what}: not side by side");
        }
        let shown: Vec<_> = [
            ("cover", View::Cover),
            ("words", View::Lyrics),
            ("next", View::UpNext),
        ]
        .into_iter()
        .filter(|(key, _)| self.rt.presented(key).is_some_and(|(r, _)| r[2] > 0.))
        .map(|(_, view)| view)
        .collect();
        assert_eq!(shown, [view], "{what}");
    }
}

/// All pairs of a place and a view, at one width, each turned round, taken all
/// the way and left with Escape.
fn every_pair(width: f32) {
    let mut p = Plain::new(width);
    for from in STOPS {
        for to in STOPS.into_iter().filter(|&to| to != from) {
            let what = format!("{width}: {from:?} to {to:?}");
            p.go(from, &what);
            arrive(&mut p.rt, &what);
            p.check(from, &what);
            for frames in TURNS {
                let what = format!("{what}, turned after {frames}");
                p.go(to, &what);
                play(&mut p.rt, frames - 1, &what);
                let x = p.rt.presented("plain-song").map(|(r, _)| r[0]);
                p.go(from, &what);
                let turned = p.rt.presented("plain-song").map(|(r, _)| r[0]);
                if let (Some(x), Some(turned)) = (x, turned) {
                    assert!((x - turned).abs() < STEP * width, "{what}: {x}, {turned}");
                }
                arrive(&mut p.rt, &what);
                p.check(from, &what);
            }
            p.go(to, &what);
            arrive(&mut p.rt, &what);
            p.check(to, &what);
            // One step at a time, whatever was on its way.
            p.go(from, &what);
            arrive(&mut p.rt, &what);
            p.go(to, &what);
            play(&mut p.rt, 3, &what);
            let steps = match (from.0, to.0) {
                (_, Place::Bar) => 0,
                (Place::Beside, Place::Whole) => 2,
                (Place::Whole, Place::Whole) if p.rt.state.scene.below == Place::Beside => 2,
                _ => 1,
            };
            for step in 0..steps {
                assert_ne!(p.rt.state.scene.place(), Place::Bar, "{what}: step {step}");
                escape(&mut p.rt);
                play(&mut p.rt, 3, &what);
            }
            assert_eq!(p.rt.state.scene.place(), Place::Bar, "{what}: Escape");
            arrive(&mut p.rt, &what);
            p.check((Place::Bar, View::Cover), &what);
        }
    }
    assert_rests(&mut p.rt, "after every pair");
}

#[test]
fn every_pair_of_places_and_views_in_a_narrow_window() {
    every_pair(760.);
}

/// The other widths move the same way and only place the song elsewhere.
#[test]
fn every_pair_of_places_and_views_beside_the_library() {
    every_pair(1280.);
    for width in [1000., 1500.] {
        let mut p = Plain::new(width);
        for to in STOPS {
            let what = format!("{width}: {to:?}");
            p.go(to, &what);
            arrive(&mut p.rt, &what);
            p.check(to, &what);
        }
    }
}

/// Under the song the library is built for the press that opened it and for
/// what changes in it, not for the frames of the movement, a covered window
/// that is resized, or a commit it has no part in. On its way back, and beside
/// the song, it is as alive as alone.
#[test]
fn a_library_under_the_song_is_not_built() {
    let mut p = Plain::new(1280.);
    let built = |p: &mut Plain, act: &mut dyn FnMut(&mut Plain)| {
        let before = p.rt.state.scene.builds.get();
        act(p);
        p.rt.state.scene.builds.get() - before
    };
    for (to, opening, commits, resized) in [
        ((Place::Whole, View::Cover), 1..=2, 0, 0),
        ((Place::Beside, View::Cover), 1..=4, 5, 5),
        ((Place::Whole, View::Lyrics), 1..=2, 0, 0),
        ((Place::Bar, View::Cover), 1..=4, 5, 5),
    ] {
        let there = built(&mut p, &mut |p| {
            p.go(to, "covered");
            arrive(&mut p.rt, "covered");
        });
        let same = built(&mut p, &mut |p| {
            for _ in 0..5 {
                p.rt.state.post().send(|_| {});
                p.rt.step_headless(FRAME);
            }
        });
        let wider = built(&mut p, &mut |p| {
            for width in [1290., 1300., 1310., 1300., 1280.] {
                p.rt.set_viewport((width, 800.), 1.);
                p.rt.step_headless(FRAME);
            }
        });
        assert!(opening.contains(&there), "{to:?}: {there} on the way");
        assert_eq!((same, wider), (commits, resized), "{to:?}");
        assert_rests(&mut p.rt, "covered");
        p.check(to, "covered");
    }
}

/// What changes the page shows in the next frame, whoever changed it, while
/// any of the page can be seen.
#[test]
fn a_library_that_changes_under_the_song_is_never_stale() {
    let mut p = Plain::new(1280.);
    let shows = |p: &Plain| {
        let key = format!("zoom-{}", p.rt.state.settings.zoom);
        p.rt.elements().iter().any(|e| e.key.as_ref() == Some(&key))
    };
    p.go((Place::Whole, View::Cover), "opening");
    for frame in 0..12 {
        match frame % 3 {
            // A load that comes in, and a press on the song or its bar.
            0 => p.rt.state.post().send(|s| s.settings.zoom += 1),
            1 => {
                let (x, y) = p.rt.find("bar-current").unwrap();
                p.rt.pointer_down(x, y);
                p.rt.pointer_up(x, y);
            }
            _ => {}
        }
        let before = p.rt.state.settings.zoom;
        play(&mut p.rt, 1, "opening");
        let after = p.rt.state.settings.zoom;
        assert_eq!(after - before, u8::from(frame % 3 != 2), "frame {frame}");
        assert!(shows(&p), "frame {frame} is stale");
    }
    arrive(&mut p.rt, "covered");
    p.rt.state.post().send(|s| s.settings.zoom += 1);
    play(&mut p.rt, 1, "covered");
    assert!(!shows(&p), "built under the song");
    p.go((Place::Bar, View::Cover), "back");
    assert!(shows(&p), "the first frame back is stale");
}

/// From the library, beside it, whole, and back a step at a time.
#[test]
fn each_step_back_returns_the_focus_to_its_opener() {
    let mut p = Plain::new(1280.);
    p.rt.update(|_, tx| tx.focus("row-12", true));
    play(&mut p.rt, 2, "focus");
    p.go((Place::Beside, View::Cover), "beside");
    // The library is still there to be used, so the focus stays.
    assert_eq!(focus(&p.rt), Some(("row-12".into(), true)));
    arrive(&mut p.rt, "beside");
    p.rt.update(|_, tx| tx.focus("song-back", true));
    play(&mut p.rt, 2, "beside");
    p.go((Place::Whole, View::Cover), "whole");
    arrive(&mut p.rt, "whole");
    escape(&mut p.rt);
    arrive(&mut p.rt, "back beside");
    assert_eq!(p.rt.state.scene.place(), Place::Beside);
    assert_eq!(focus(&p.rt), Some(("song-back".into(), true)));
    escape(&mut p.rt);
    arrive(&mut p.rt, "back in the bar");
    assert_eq!(focus(&p.rt), Some(("row-12".into(), true)));
}

#[test]
fn a_window_that_gets_lower_keeps_the_focus_clear_of_the_bar() {
    let _scope = HeadlessScopeGuard::enter();
    // At once, and as by hand.
    for (width, from, to, step) in [(480., 800., 600., 200.), (1100., 950., 650., 20.)] {
        let mut s = crate::probe::start("still-long-playlist", true).unwrap();
        s.settings.queue_open = false;
        let mut rt = shell::app(s).headless_runtime((width, from), Env::new(true, 1.));
        rt.frame(0.);
        settle(&mut rt);
        let list = super::list(&rt.state);
        let bar = |rt: &Runtime<State>| rt.presented("player-bar").unwrap().0[1];
        let place = |rt: &Runtime<State>| {
            let e = rt.elements().into_iter().find(|e| e.focused)?;
            let [_, y, _, h] = e.rect;
            e.path
                .split('/')
                .any(|part| part == list)
                .then_some((e.path, y, y + h))
        };
        let low = |rt: &mut Runtime<State>, height| {
            rt.set_viewport((width, height), 1.);
            // No longer than it asks for.
            for _ in 0..REST {
                if !rt.frame(FRAME) {
                    break;
                }
            }
        };
        // Allow one pass through the controls, including those before the list.
        let stops = rt.elements().iter().filter(|e| e.focusable).count();
        let had = (0..stops).find_map(|_| {
            rt.key(Key::Tab.into());
            settle(&mut rt);
            place(&rt).filter(|on| on.2 > bar(&rt) - 60.)
        });
        let had = had.unwrap_or_else(|| panic!("{width}: nothing low on the page took the focus"));
        let mut height = from;
        while height > to {
            height -= step;
            low(&mut rt, height);
        }
        let now = place(&rt).unwrap();
        assert_eq!(now.0, had.0);
        assert!(now.2 <= bar(&rt), "{width}: {now:?} under {}", bar(&rt));
        assert!(now.1 > crate::chrome::HEIGHT, "{width}: {now:?}");

        // What was scrolled away from it stays where it is.
        rt.update(|_, tx| tx.scroll_to_instant(list.clone(), 0., 0.));
        settle(&mut rt);
        assert!(place(&rt).unwrap().1 > bar(&rt), "{width}: still in view");
        low(&mut rt, to - 20.);
        assert_eq!(rt.scroll_offset_f64(&list).unwrap().1, 0., "{width}");
    }
}

#[test]
fn what_has_the_focus_is_never_under_a_message() {
    let _scope = HeadlessScopeGuard::enter();
    let long = "A list with a name that is far too long for one line of a bar, and then some more";
    for size in [(480., 600.), (1100., 760.)] {
        let mut s = crate::probe::start("still-playlist", true).unwrap();
        s.settings.queue_open = false;
        let mut rt = shell::app(s).headless_runtime(size, Env::new(true, 1.));
        rt.frame(0.);
        settle(&mut rt);
        let list = super::list(&rt.state);
        let rest = |rt: &mut Runtime<State>| {
            // Start the movement, give its first step a normal frame, then
            // advance to the same tenth frame. Only layout and focus are read.
            rt.step_headless(FRAME);
            rt.step_headless(FRAME);
            rt.step_headless(8. * FRAME);
        };
        // However long it is, its button has its room.
        let bar = rt.presented("player-bar").unwrap().0[1];
        let done = crate::messages::Message::of(long, long).act("Undo", |_| {});
        rt.update(|s, _| s.tell(done));
        rest(&mut rt);
        let [x, y, w, h] = rt.presented("notice").unwrap().0;
        let act = rt.presented("notice-act").unwrap().0;
        assert!(y + h <= bar && act[2] >= 44., "{size:?}: {act:?}");
        assert!(act[0] + act[2] <= x + w + 0.5, "{size:?}: {act:?}");
        rt.update(|s, _| s.dismiss_notice());
        rest(&mut rt);

        // It comes before the focus or after it.
        let mut stops = 0;
        for before in [false, true] {
            rt.update(|_, tx| tx.focus("browse-menu-0-2", true));
            rest(&mut rt);
            // On from there to the end of the page.
            loop {
                if before {
                    rt.update(|s, _| s.notice(long));
                    rest(&mut rt);
                }
                rt.key(Key::Tab.into());
                rest(&mut rt);
                rt.update(|s, _| s.notice(long));
                rest(&mut rt);
                let focused = rt.elements().into_iter().find(|e| e.focused).unwrap();
                if !focused.path.split('/').any(|part| part == list) {
                    break;
                }
                let [_, top, _, tall] = focused.rect;
                let foot = top + tall;
                let card = rt.presented("notice").unwrap().0[1];
                let place = format!("{size:?}, {before}: {} {top} to {foot}", focused.path);
                assert!(foot <= card, "{place}, under {card}");
                assert!(top >= crate::chrome::HEIGHT, "{place}");
                stops += 1;
                if !before {
                    rt.update(|s, _| s.dismiss_notice());
                    rest(&mut rt);
                }
            }
        }
        assert!(stops >= 20, "{size:?}: only {stops} on the page");
    }
}
