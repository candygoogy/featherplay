//! Switches between every pair of main views and looks at each frame's tree.
//! Rune fades whatever a commit adds or removes unless told not to. A view
//! that has been left may stay only inside a transition from `ui::motion`, or
//! in one of the layers `scene` moves itself. Menus, dialogs and notes keep
//! their own short transitions, which the second half checks. Everything has
//! to come to rest.
//!
//! What only reads the tree steps without painting, which halves the time.
use std::collections::{BTreeMap, HashSet};
use std::time::{Duration, Instant};

use featherplay_controller::{catalog::Source, place::Place};
use featherplay_store::ReduceMotion;
use rune::{Env, Key, KeyEvent, Mods, NodeId, Runtime, tooling::HeadlessScopeGuard};

use crate::ui::motion::speed;
use crate::{Page, State, art, browse, home, shell};

pub(super) const PAGES: [Page; 12] = [
    Page::Home,
    Page::Explore,
    Page::Library,
    Page::Search,
    Page::List,
    Page::Lyrics,
    Page::Settings,
    Page::Account,
    Page::Room,
    Page::NowPlaying,
    Page::History,
    Page::Stats,
];

/// Moved by `scene` on its own clock, and gone when that stops.
const STAGE: [&str; 8] = [
    // It leaves with the library under the song's light, from a layer of its own.
    "page-header",
    "now-field",
    "now-flight",
    "bar-page",
    "bar-cover",
    "bar-arrow",
    "queue-panel",
    "queue-overlay",
];

const FRAME: f64 = 1. / 60.;
/// The most a change may take, in frames.
const REST: usize = 90;

#[derive(Clone, Copy, Debug)]
enum Input {
    Pointer,
    Enter,
    /// A window shortcut, which lands its whole commit.
    Chord,
}

struct Seen {
    pub id: NodeId,
    pub index: usize,
    pub exiting: bool,
    /// Inside a named transition or a moving stage layer.
    pub asked: bool,
    /// Rune would fade or slide this element by default.
    pub loose: bool,
}

fn look(rt: &Runtime<State>) -> Vec<Seen> {
    let core = rt.core();
    let nodes = &core.tree.nodes;
    let moving = rt.state.scene.moving();
    (0..nodes.len())
        .map(|i| {
            let named = nodes[i].cold.trace_name.is_some();
            let asked = std::iter::successors(Some(i), |&i| nodes[i].parent()).any(|i| {
                nodes[i].cold.trace_name.is_some()
                    || moving && nodes[i].key.as_deref().is_some_and(|k| STAGE.contains(&k))
            });
            Seen {
                id: nodes[i].id,
                index: i,
                exiting: core.subtree_exiting(i),
                asked,
                loose: !named && !nodes[i].instant_changes(),
            }
        })
        .collect()
}

pub(super) fn rest(rt: &mut Runtime<State>) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut still = 0;
    while still < 4 {
        assert!(Instant::now() < deadline, "the window never came to rest");
        let before = rt.stats.commits;
        rt.step_headless(0.1);
        if !art::perf_ready(&rt.state) {
            std::thread::park_timeout(Duration::from_millis(1));
            still = 0;
        } else if rt.stats.commits == before && !super::travels(&rt.state) {
            still += 1;
        } else {
            still = 0;
        }
    }
}

/// Whether everything the page asked for is there.
fn loaded(rt: &Runtime<State>) -> bool {
    let s = &rt.state;
    art::perf_ready(s)
        && !s.browse.loading()
        && !s.home.loading()
        && match s.page {
            Page::Library | Page::List | Page::Search => browse::perf_ready(s).unwrap(),
            Page::Home | Page::Explore => home::perf_ready(s).unwrap(),
            // Counted aside, which takes longer on a busy machine.
            Page::Stats => !s.stats.waiting(),
            _ => true,
        }
}

/// Go there the way the app does, without input.
fn go(rt: &Runtime<State>, page: Page) {
    rt.state.post().send(move |s| match page {
        Page::List => {
            let Source::Fixtures(set) = s.transport.catalog.source() else {
                panic!("no offline catalog");
            };
            let list = set.library_playlists().unwrap().swap_remove(0);
            browse::open_place(s, Place::Playlist(list.id));
        }
        Page::Search => browse::search(s, "music".into()),
        _ => s.navigate(page),
    });
}

/// Go there, and wait for its content.
pub(super) fn visit(rt: &mut Runtime<State>, page: Page) {
    go(rt, page);
    rt.step_headless(0.);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !loaded(rt) {
        assert!(Instant::now() < deadline, "{page:?} never loaded");
        std::thread::park_timeout(Duration::from_millis(1));
        rt.step_headless(0.);
    }
    rest(rt);
    assert_eq!(rt.state.page, page);
}

/// Step until nothing moves, is built or wakes the window, then paint until
/// nothing is painted anew either. No time passes while something loads. A
/// notice holds a `timer` of its own.
pub(super) fn frames_to_rest(rt: &mut Runtime<State>, what: &str, timer: bool) -> usize {
    let deadline = Instant::now() + Duration::from_secs(20);
    let (mut frames, mut paint) = (0, false);
    loop {
        let waits = !loaded(rt);
        let before = rt.stats.commits;
        let dt = if waits { 0. } else { FRAME };
        let moving = if paint {
            rt.frame(dt)
        } else {
            rt.step_headless(dt)
        };
        assert!(rt.panic_report().is_none() && !rt.state.quit, "{what}");
        if waits {
            assert!(Instant::now() < deadline, "{what}: never loaded");
            std::thread::park_timeout(Duration::from_millis(1));
            continue;
        }
        let soon = Duration::from_secs(u64::from(timer));
        let paints = rt.frame_cache_counts().paint_misses;
        if !moving
            && rt.stats.commits == before
            && (paints == 0 || !paint)
            && rt.next_wake().is_none_or(|wake| timer && wake > soon)
        {
            if paint {
                return frames;
            }
            paint = true;
        }
        frames += 1;
        assert!(
            frames <= REST,
            "{what}: no rest after {REST} frames, moving {moving}, {paints} paints, wake {:?}",
            rt.next_wake()
        );
    }
}

/// Lyrics and Now Playing share a history entry, so Back never joins them.
fn switch(rt: &mut Runtime<State>, input: Input, between_stages: bool) {
    let target = match (between_stages, rt.state.page.is_stage()) {
        (true, _) => "bar-lyrics",
        (false, true) => "song-back",
        (false, false) => "back",
    };
    match input {
        Input::Pointer => {
            let (x, y) = rt.find(target).unwrap();
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.step_headless(FRAME);
            rt.pointer_up(x, y);
        }
        Input::Enter => {
            let name = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(target))
                .and_then(|e| e.label)
                .unwrap();
            rt.focus_by_role("button", &name);
            rt.key(Key::Enter.into());
            rt.key_up(Key::Enter.into());
        }
        Input::Chord => {
            let event = if between_stages {
                KeyEvent {
                    key: Key::Command('l'),
                    mods: Mods::CMD,
                }
            } else {
                KeyEvent {
                    key: Key::Left,
                    mods: Mods::ALT,
                }
            };
            rt.key(event.clone());
            rt.key_up(event);
        }
    }
}

fn window(page: &str, motion: ReduceMotion) -> Runtime<State> {
    let mut state = super::start(page, true).unwrap();
    state.settings.reduce_motion = motion;
    let mut rt = shell::app(state).headless_runtime((1280., 800.), Env::new(true, 1.));
    rt.frame(0.);
    rest(&mut rt);
    rt
}

/// A post is processed in poll. An update here would give the change an
/// input event, which makes Rune animate it even if poll forgets to ask.
#[test]
fn posted_changes_turn_from_the_frame_on_screen_and_rest_when_hidden() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = super::start("still-lyrics", true).unwrap();
    s.settings.nowplaying_side_open = false;
    s.settings.reduce_motion = ReduceMotion::Off;
    s.player.as_mut().unwrap().playing = false;
    super::wait(&mut s, |s| Ok(crate::lyrics::ready(s))).unwrap();
    let mut rt = shell::app(s).headless_runtime((1280., 800.), Env::new(true, 1.));
    rt.frame(0.);
    rest(&mut rt);
    let words = |rt: &Runtime<State>| rt.state.scene.words().value();
    let target = |rt: &Runtime<State>| {
        let tree = rt.accessibility_tree();
        let count = tree
            .nodes
            .iter()
            .filter(|(_, node)| node.author_id() == Some("song-lyrics"))
            .count();
        assert_eq!(count, 1, "Lyrics at {}", words(rt));
    };
    for (from, to) in [
        (Page::Lyrics, Page::NowPlaying),
        (Page::NowPlaying, Page::Lyrics),
    ] {
        let start = f32::from(from == Page::Lyrics);
        for quarter in [0.25, 0.5, 0.75] {
            assert_eq!(words(&rt), start);
            go(&mut rt, to);
            rt.frame(0.);
            rt.frame(0.25);
            let first = (words(&rt) - start).abs();
            assert!(
                first > 0. && first <= speed::most(speed::REVEAL, FRAME),
                "first frame {first}"
            );
            for _ in 0..REST {
                target(&rt);
                if (words(&rt) - start).abs() >= quarter {
                    break;
                }
                rt.frame(1. / 240.);
            }
            let before = words(&rt);
            assert!(
                ((before - start).abs() - quarter).abs() < 0.05,
                "missed {quarter}"
            );
            go(&mut rt, from);
            rt.frame(0.);
            assert_eq!(words(&rt), before, "jump at {quarter}");
            target(&rt);
            frames_to_rest(&mut rt, "posted reversal", false);
            assert_eq!(words(&rt), start);
            assert!(look(&rt).iter().all(|e| !e.exiting));
        }
        go(&mut rt, to);
        rt.frame(0.);
        rt.frame(FRAME);
        rt.set_live_visible(false);
        frames_to_rest(&mut rt, "covered during the change", false);
        assert_eq!(words(&rt), 1. - start);
        rt.set_live_visible(true);
        rt.frame(0.);
        target(&rt);
        frames_to_rest(&mut rt, "uncovered", false);
    }
}

#[test]
fn a_cue_without_input_changes_the_selection_and_pause_leaves_no_wake() {
    use crate::lyrics::regressions::sung;
    use featherplay_controller::controller::UiEvent;

    let _scope = HeadlessScopeGuard::enter();
    let mut s = super::start("still-home", true).unwrap();
    s.settings.queue_open = true;
    crate::queue::preview_lyrics(&mut s);
    super::wait(&mut s, |s| Ok(crate::lyrics::ready(s))).unwrap();
    let mut rt = shell::app(s).headless_runtime((1568., 980.), Env::new(true, 1.5));
    rt.frame(0.);
    rest(&mut rt);
    let start = 73_050;
    let cue = rt.state.lyrics.next_change(start, false).unwrap();
    let play = |rt: &Runtime<State>, at, on| {
        let mut p = rt.state.player.clone().unwrap();
        p.position = Duration::from_millis(at);
        p.audible = on;
        p.playing = on;
        rt.state.post().send(move |s| s.event(UiEvent::Player(p)));
    };
    play(&rt, start, true);
    rt.frame(0.);
    let before = sung(&rt.state).0.unwrap();
    let started = Instant::now();
    super::ceilings::set_song_ms(&mut rt, started, cue + 1);
    rt.frame(FRAME);
    let after = sung(&rt.state).0.unwrap();
    assert_ne!(before, after);
    let tree = rt.accessibility_tree();
    let selected: Vec<_> = tree
        .nodes
        .iter()
        .filter_map(|(_, node)| {
            let id = node.author_id()?;
            (id.starts_with("lyric-") && node.is_selected() == Some(true)).then_some(id)
        })
        .collect();
    assert_eq!(selected, [format!("lyric-{after}")]);
    play(&rt, cue + 1, false);
    frames_to_rest(&mut rt, "paused at a cue", false);
    assert!(look(&rt).iter().all(|e| !e.exiting));
}

/// Change the page and look at every frame until it rests.
fn gives_way(
    rt: &mut Runtime<State>,
    to: Page,
    change: impl FnOnce(&mut Runtime<State>),
) -> Result<(), String> {
    let what = format!("{:?} to {to:?}", rt.state.page);
    let old: HashSet<_> = look(rt).into_iter().map(|e| e.id).collect();
    change(rt);
    // The last frame each one was seen in, and whether it was a copy that Rune
    // kept to fade out.
    let mut seen = BTreeMap::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut frames = 0;
    loop {
        let waits = !loaded(rt);
        let before = rt.stats.commits;
        let moving = rt.step_headless(if waits { 0. } else { FRAME });
        assert_eq!(rt.state.page, to, "{what}");
        for e in look(rt) {
            let path = || rt.core().tree.nodes[e.index].path.to_string();
            if e.loose && !e.exiting {
                return Err(format!("{what}: {} would fade or slide unasked", path()));
            }
            if !e.asked && (e.exiting || old.contains(&e.id)) {
                seen.insert((e.id.0, e.exiting), (frames, path()));
            }
        }
        if waits {
            assert!(Instant::now() < deadline, "{what}: never loaded");
            std::thread::park_timeout(Duration::from_millis(1));
        } else if !moving && rt.stats.commits == before && rt.wake_deadline().is_none() {
            break;
        } else {
            frames += 1;
            assert!(frames <= REST, "{what}: no rest after {REST} frames");
        }
    }
    let new: HashSet<_> = look(rt).into_iter().map(|e| e.id.0).collect();
    let mut left = seen
        .into_iter()
        .filter(|((id, copy), _)| *copy || !new.contains(id));
    left.next().map_or(Ok(()), |(_, (frame, path))| {
        let more = left.count();
        Err(format!(
            "{what}: {path} and {more} more were drawn, until frame {frame}"
        ))
    })
}

/// To the next six views and back from each, so that with the other tests
/// every view gives way to every other one.
fn leaves_nothing(at: usize) {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window("still-queue", ReduceMotion::Off);
    let from = PAGES[at];
    visit(&mut rt, from);
    let mut wrong = Vec::new();
    // Views that face each other in the ring would meet twice.
    for by in 1..=if at < 6 { 6 } else { 5 } {
        let to = PAGES[(at + by) % PAGES.len()];
        let stages = from.is_stage() && to.is_stage();
        if stages && crate::lyrics::covered(&rt.state) {
            // Up next has the place of the words: the first press puts it away.
            switch(&mut rt, Input::Pointer, true);
            rest(&mut rt);
        }
        let there = gives_way(&mut rt, to, |rt| match stages {
            true => switch(rt, Input::Pointer, true),
            false => go(rt, to),
        });
        let back = gives_way(&mut rt, from, |rt| switch(rt, Input::Pointer, stages));
        wrong.extend(there.err().into_iter().chain(back.err()));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

// One test for each view, so that they run in parallel.
macro_rules! views {
    ($($name:ident $at:literal)*) => {
        mod views {
            $(
                #[test]
                fn $name() {
                    super::leaves_nothing($at);
                }
            )*
        }
    };
}

views! {
    home 0 explore 1 library 2 search 3 playlist 4 lyrics 5
    settings 6 account 7 listen_together 8 now_playing 9 history 10 stats 11
}

/// Rune lands what a key asks for at once, whichever views are concerned, so
/// each is left and entered once by each way.
fn leaves_nothing_by(input: Input) {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window("still-queue", ReduceMotion::Off);
    let mut wrong = Vec::new();
    for (i, &to) in PAGES.iter().enumerate() {
        visit(&mut rt, to);
        visit(&mut rt, PAGES[(i + 1) % PAGES.len()]);
        wrong.extend(gives_way(&mut rt, to, |rt| switch(rt, input, false)).err());
    }
    visit(&mut rt, Page::NowPlaying);
    for to in [Page::Lyrics, Page::NowPlaying] {
        wrong.extend(gives_way(&mut rt, to, |rt| switch(rt, input, true)).err());
    }
    assert!(wrong.is_empty(), "by {input:?}: {wrong:#?}");
}

#[test]
fn enter_leaves_nothing_of_a_view() {
    leaves_nothing_by(Input::Enter);
}

#[test]
fn a_shortcut_leaves_nothing_of_a_view() {
    leaves_nothing_by(Input::Chord);
}

/// Something that opens over a view and closes again.
pub(super) struct Popup {
    pub(super) test: &'static str,
    pub(super) page: &'static str,
    pub(super) opener: &'static str,
    pub(super) secondary: bool,
    /// Pressed to close it, in place of the space beside it.
    pub(super) closer: Option<&'static str>,
    pub(super) key: &'static str,
    pub(super) name: &'static str,
}

impl Popup {
    pub(super) fn press(rt: &mut Runtime<State>, key: &str, secondary: bool) {
        // No button that is always there asks for one.
        if key == "notice" {
            return rt.update(|s, tx| {
                tx.animated();
                s.notice("Saved");
            });
        }
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
        rt.pointer_move(x, y);
        if secondary {
            rt.secondary_down(x, y);
            rt.secondary_up(x, y);
        } else {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        }
    }

    pub(super) fn open(&self, rt: &mut Runtime<State>, by_key: bool) {
        if by_key {
            rt.update(|_, tx| tx.focus(self.opener, true));
            let key = KeyEvent {
                key: if self.secondary {
                    Key::Function(10)
                } else {
                    Key::Enter
                },
                mods: if self.secondary {
                    Mods::SHIFT
                } else {
                    Mods::NONE
                },
            };
            rt.key(key.clone());
            rt.key_up(key);
        } else {
            Self::press(rt, self.opener, self.secondary);
        }
    }

    pub(super) fn close(&self, rt: &mut Runtime<State>, by_key: bool) {
        if by_key {
            rt.key(Key::Escape.into());
            rt.key_up(Key::Escape.into());
        } else if let Some(key) = self.closer {
            Self::press(rt, key, false);
        } else {
            rt.pointer_down(640., 8.);
            rt.pointer_up(640., 8.);
        }
    }

    /// How much of it shows, and that nothing moves without a name.
    fn shown(&self, rt: &Runtime<State>) -> f32 {
        let nodes = &rt.core().tree.nodes;
        for e in look(rt) {
            assert!(!e.loose, "{} is not still", nodes[e.index].path);
            assert!(!e.exiting || e.asked, "{} fades", nodes[e.index].path);
        }
        let found = nodes.iter().find(|n| n.key.as_deref() == Some(self.key));
        if let Some(node) = found {
            // The card of a message moves on live values, which have no name.
            let named = !matches!(self.name, "" | "live") && !rt.state.wheel.reduced.get();
            let expected = named.then_some(self.name);
            assert_eq!(node.cold.trace_name, expected);
        }
        rt.presented(self.key).map_or(0., |(_, opacity)| opacity)
    }

    /// One that grows out of its opener on live values. It only gets larger,
    /// closed on the way and opened again it goes on from where it is, and by
    /// the keyboard or without motion it is there at once.
    fn grows(&self) {
        let _scope = HeadlessScopeGuard::enter();
        // Its ground shows how far it has come, also on its way out.
        let pictures =
            ["ground", "ground-leaves", "leaves"].map(|way| format!("{}-{way}", self.key));
        let rect = |rt: &Runtime<State>| {
            let picture = pictures.iter().find_map(|key| rt.presented(key));
            let at = picture.or_else(|| rt.presented(self.key));
            at.map(|(rect, _)| rect)
        };
        for motion in [ReduceMotion::Off, ReduceMotion::On] {
            let mut rt = window(self.page, motion);
            if let Some(p) = &mut rt.state.player {
                p.playing = false;
            }
            assert_eq!(rect(&rt), None);
            self.open(&mut rt, false);
            let mut opening = Vec::new();
            for _ in 0..24 {
                rt.step_headless(FRAME);
                self.shown(&rt);
                opening.extend(rect(&rt));
            }
            frames_to_rest(&mut rt, self.test, false);
            let whole = rect(&rt).unwrap();
            // One is only as high as its rows, which are laid out first.
            opening.retain(|r| *r != [0.; 4]);
            let shown = format!("{motion:?}: {opening:.0?}, then {whole:.0?}");
            let [wide, high] = [2, 3].map(|i| opening.iter().map(move |r| r[i]));
            assert!(wide.is_sorted() && high.is_sorted(), "{shown}");
            if motion == ReduceMotion::On {
                assert!(opening.iter().all(|r| *r == whole), "{shown}");
            } else {
                assert!(
                    opening.iter().filter(|r| **r != whole).count() > 6,
                    "{shown}"
                );
                self.close(&mut rt, false);
                for _ in 0..3 {
                    rt.step_headless(FRAME);
                }
                let left = rect(&rt).unwrap();
                assert!(left[2] < whole[2] && left[3] < whole[3]);
                self.open(&mut rt, false);
                rt.step_headless(FRAME);
                let on = rect(&rt).unwrap();
                // It goes on closing in the frame that turns it round.
                let most = speed::most(speed::TOUCH, FRAME);
                for i in [2, 3] {
                    let moved = (on[i] - left[i]).abs();
                    assert!(moved <= most * whole[i] + 1., "{left:?}, then {on:?}");
                }
                frames_to_rest(&mut rt, self.test, false);
                assert_eq!(rect(&rt), Some(whole));
            }
            self.close(&mut rt, false);
            rest(&mut rt);
            assert_eq!(rect(&rt), None, "{motion:?}: it stayed");

            // Its place is another one then: beside its row, not under a pointer.
            self.open(&mut rt, true);
            for _ in 0..2 {
                rt.step_headless(FRAME);
            }
            let first = rect(&rt).unwrap();
            assert_eq!(first[2..], whole[2..], "{motion:?}: by the keyboard");
            frames_to_rest(&mut rt, self.test, false);
            assert_eq!(rect(&rt), Some(first));
            self.close(&mut rt, true);
            rest(&mut rt);
            assert_eq!(rect(&rt), None);
        }
    }

    fn play(&self, rt: &mut Runtime<State>) -> Vec<f32> {
        (0..14)
            .map(|_| {
                rt.step_headless(FRAME);
                self.shown(rt)
            })
            .collect()
    }

    fn check(&self) {
        if matches!(self.name, "" | "opens") {
            return self.grows();
        }
        self.fades();
        self.answers_at_once();
    }

    fn fades(&self) {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = window(self.page, ReduceMotion::Off);
        if let Some(p) = &mut rt.state.player {
            p.playing = false;
        }
        assert_eq!(self.shown(&rt), 0.);
        self.open(&mut rt, false);
        // A dialog is solid from its first frame and rises, only what lies
        // under it darkens.
        let scrim = format!("{}-scrim", self.key);
        let solid = self.name == "dialog";
        let (mut tops, mut opening) = (Vec::new(), Vec::new());
        for _ in 0..14 {
            rt.step_headless(FRAME);
            let shown = self.shown(&rt);
            if solid {
                assert_eq!(shown, 1.);
                tops.push(rt.presented(self.key).unwrap().0[1]);
                opening.push(rt.presented(&scrim).map_or(0., |(_, opacity)| opacity));
            } else {
                opening.push(shown);
            }
        }
        if solid {
            assert!(tops[0] > 2. && tops[0] <= 4., "{tops:.2?}");
            assert!(tops.is_sorted_by(|a, b| a >= b), "{tops:.2?}");
            assert!(tops[13].abs() < 0.05, "{tops:.2?}");
        }
        frames_to_rest(&mut rt, self.test, self.name == "live");
        assert_eq!(self.shown(&rt), 1.);
        self.close(&mut rt, false);
        let closing = self.play(&mut rt);
        frames_to_rest(&mut rt, self.test, false);
        assert_eq!(self.shown(&rt), 0.);
        let shown = format!("opening {opening:.2?} closing {closing:.2?}");
        let partly = |o: &&f32| **o > 0.02 && **o < 0.98;
        // A card also rises, and has all of its ink before it is there. It goes on a
        // spring, whose last hundredth nobody sees and which `frames_to_rest` waits for.
        let (least, left) = if self.name == "live" {
            (2, 0.01)
        } else {
            (3, 0.001)
        };
        assert!(opening.iter().filter(partly).count() >= least, "{shown}");
        assert!(closing.iter().filter(partly).count() > 2, "{shown}");
        // A spring comes to its end only with its last frame.
        assert!(opening.is_sorted() && opening[13] > 0.999, "{shown}");
        assert!(closing.is_sorted_by(|a, b| a >= b), "{shown}");
        assert!(closing[13] < left, "{shown}");
    }

    /// Without motion the first frame is the settled one, both ways, the
    /// second time from the keyboard.
    fn answers_at_once(&self) {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = window(self.page, ReduceMotion::On);
        assert_eq!(self.shown(&rt), 0.);
        for by_key in [false, true] {
            if by_key && (self.secondary || self.closer.is_some()) {
                continue;
            }
            self.open(&mut rt, by_key);
            rt.step_headless(FRAME);
            assert_eq!(self.shown(&rt), 1.);
            let first = pose(&rt, self.key);
            assert!(!first.is_empty());
            rest(&mut rt);
            assert_eq!(first, pose(&rt, self.key));
            self.close(&mut rt, by_key);
            rt.step_headless(FRAME);
            assert_eq!(self.shown(&rt), 0.);
            rest(&mut rt);
            assert_eq!(self.shown(&rt), 0.);
        }
    }
}

/// Where everything in the element is drawn, and how much of it shows.
fn pose(rt: &Runtime<State>, key: &str) -> Vec<String> {
    let within = |path: &str| path.split('/').any(|part| part == key);
    rt.elements()
        .iter()
        .filter(|e| within(&e.path) && !e.exiting)
        .map(|e| format!("{} {:?} {:?} {}", e.path, e.rect, e.visible, e.opacity))
        .collect()
}

macro_rules! popups {
    ($all:ident $of:ident: $($test:ident $page:literal $opener:literal $secondary:literal $closer:expr, $key:literal $name:literal;)*) => {
        pub(super) const $all: &[Popup] = &[$(Popup {
            test: stringify!($test),
            page: $page,
            opener: $opener,
            secondary: $secondary,
            closer: $closer,
            key: $key,
            name: $name,
        }),*];

        mod $of {
            $(
                #[test]
                fn $test() {
                    let mut all = super::$all.iter();
                    let popup = all.find(|p| p.test == stringify!($test)).unwrap();
                    popup.check();
                }
            )*
        }
    };
}

popups! {
    GROWN grown:
    more_menu "home" "more" false None, "bar-popup-ground" "";
    row_menu "album" "browse-track-0-0" true None, "actions-ground" "";
    song_menu "still-now-playing" "bar-current" true None, "actions-ground" "";
}

popups! {
    POPUPS popups:
    sort_menu "library" "browse-sort" false None, "browse-sort-menu" "opens";
    shortcut_menu "home" "home-shortcut-0" true None, "home-shortcut-actions" "opens";
    sidebar_menu "home" "liked-songs" true None, "sidebar-menu" "opens";
    lyrics_menu "still-lyrics" "lyrics-menu" false None, "lyrics-settings" "opens";
    album_dialog "album" "album-tools" false None, "dialog-layer" "dialog";
    notice "still-now-playing" "notice" false Some("dismiss-notice"), "notice" "live";
    selection_bar "playlist" "playlist-pick-0" false Some("picked-clear"), "selection-holder" "selection";
}

#[test]
fn suggestions_answer_at_once_without_motion_and_rest_with_it() {
    let _scope = HeadlessScopeGuard::enter();
    let tap = |rt: &mut Runtime<State>, event: KeyEvent| {
        rt.key(event.clone());
        rt.key_up(event);
    };
    for motion in [ReduceMotion::Off, ReduceMotion::On] {
        let mut rt = window("home", motion);
        let search = KeyEvent {
            key: Key::Command('k'),
            mods: Mods::CMD,
        };
        tap(&mut rt, search);
        // The answer to "d" is kept, so typing it again shows the rows at once.
        tap(&mut rt, Key::Text("d".into()).into());
        let deadline = Instant::now() + Duration::from_secs(10);
        while pose(&rt, "search-panel").len() < 5 {
            assert!(Instant::now() < deadline, "no suggestions came");
            std::thread::park_timeout(Duration::from_millis(1));
            rt.step_headless(0.05);
        }
        frames_to_rest(&mut rt, "suggestions open", false);
        for _ in 0..2 {
            tap(&mut rt, Key::Escape.into());
            if motion == ReduceMotion::On {
                rt.step_headless(FRAME);
                assert!(rt.presented("search-panel").is_none_or(|(_, o)| o == 0.));
            }
            frames_to_rest(&mut rt, "suggestions closed", false);
            assert!(rt.find("search-panel").is_none());
            tap(&mut rt, Key::Backspace.into());
            rest(&mut rt);
            tap(&mut rt, Key::Text("d".into()).into());
            rt.step_headless(FRAME);
            let first = pose(&rt, "search-panel");
            assert!(first.len() > 5, "{first:?}");
            rest(&mut rt);
            if motion == ReduceMotion::On {
                assert_eq!(first, pose(&rt, "search-panel"));
            }
        }
    }
}

/// Alt+Left raises the page by the 8 points a click does. Pressed again on
/// the way, it lands the next page where it stays.
#[test]
fn back_by_keyboard_rises_once_and_never_stacks() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window("still-queue", ReduceMotion::Off);
    let top = |rt: &Runtime<State>| rt.presented("page-content").unwrap().0[1];
    let rested = top(&rt);
    for page in [Page::Explore, Page::History, Page::Library] {
        visit(&mut rt, page);
    }
    switch(&mut rt, Input::Chord, false);
    rt.frame(0.);
    assert_eq!(rt.state.page, Page::History);
    let first = top(&rt) - rested;
    assert!((first - 12.).abs() < 0.1, "rose {first}");
    rt.step_headless(FRAME);
    let next = top(&rt) - rested;
    assert!(0. < next && next < first, "{first} then {next}");
    switch(&mut rt, Input::Chord, false);
    for _ in 0..12 {
        rt.step_headless(FRAME);
        assert_eq!(rt.state.page, Page::Explore);
        assert_eq!(top(&rt), rested);
        assert!(look(&rt).iter().all(|e| !e.exiting));
    }
    // Home lies above Settings in the sidebar, so it comes from there.
    switch(&mut rt, Input::Chord, false);
    rt.frame(0.);
    assert_eq!(rt.state.page, Page::Home);
    let first = top(&rt) - rested;
    assert!((first + 12.).abs() < 0.1, "came from {first}");
    rt.step_headless(FRAME);
    let next = top(&rt) - rested;
    assert!(first < next && next < 0., "{first} then {next}");
}

/// The small windows draw the same content here as on their own.
fn small_window_stays_still(page: &str, size: (f32, f32), presses: &[&str]) {
    let _scope = HeadlessScopeGuard::enter();
    let state = super::start(page, true).unwrap();
    let mut rt = shell::app(state).headless_runtime(size, Env::new(true, 1.));
    rt.frame(0.);
    rest(&mut rt);
    let check = |rt: &Runtime<State>| {
        for e in look(rt) {
            let path = &rt.core().tree.nodes[e.index].path;
            assert!(!e.loose, "{path} is not still");
            assert!(!e.exiting || e.asked, "{path} fades");
        }
    };
    check(&rt);
    for key in presses {
        Popup::press(&mut rt, key, false);
        for _ in 0..6 {
            rt.step_headless(0.04);
            check(&rt);
        }
        rest(&mut rt);
    }
}

#[test]
fn the_mini_player_stays_still() {
    let presses = ["mini-lyrics", "mini-play", "mini-open"];
    small_window_stays_still("still-mini-player", (600., 500.), &presses);
}

#[test]
fn the_desktop_lyrics_stay_still() {
    small_window_stays_still("still-desktop-lyrics", (1000., 300.), &[]);
}

#[test]
fn quick_search_stays_still() {
    small_window_stays_still("quick-search", (800., 600.), &[]);
}
