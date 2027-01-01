//! Resolve a settled screen while playing, and hint a likely click after a
//! short rest. While nothing plays, a list that opens hints its first song, which
//! is the likeliest click and what its Play starts with. Only the controller
//! decides which streams to request and when.
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::ops::Range;

use featherplay_controller::catalog::Source;
use featherplay_controller::controller::{Action, PREPARE_ROWS};
use featherplay_core::model::{LikeStatus, Track, TrackId};
use rune::{BoolHandler, El, Tx, WakeKey};

use crate::{Page, State};

const SETTLE: WakeKey = WakeKey::new(u64::from_be_bytes(*b"prepRows"));
const REST: WakeKey = WakeKey::new(u64::from_be_bytes(*b"prepRest"));

#[derive(Default)]
pub(crate) struct Prepare {
    browse: Range<usize>,
    songs: BTreeSet<(usize, usize)>,
    upcoming: Range<usize>,
    related: Range<usize>,
    page_version: (u64, u64),
    queue_version: u64,
    sheet: bool,
    changed: bool,
    settle: Option<f64>,
    suspended: bool,
    sent: Vec<TrackId>,
    /// The visit whose first song had its turn.
    opened: u64,
    hover: Option<(Row, f64)>,
}

#[derive(Clone, Copy)]
pub(crate) enum List {
    Browse,
    Upcoming,
    Related,
}

impl List {
    /// Rune reports the actual viewport, independent of mounted overscan.
    pub(crate) fn watch(self, list: El) -> El {
        list.on_visible_rows(move |s: &mut State, range| {
            self.shown(s, range);
            false
        })
        .on_unmount(move |s: &mut State, tx| {
            self.shown(s, 0..0);
            tx.live_only();
        })
    }

    fn shown(self, s: &mut State, range: Range<usize>) {
        let last = match self {
            Self::Browse => &mut s.prepare.browse,
            Self::Upcoming => &mut s.prepare.upcoming,
            Self::Related => &mut s.prepare.related,
        };
        if *last != range {
            *last = range;
            // Range callbacks have no Tx. Request one poll for the batch.
            if !std::mem::replace(&mut s.prepare.changed, true) {
                s.wake()();
            }
        }
    }
}

/// Home clips columns horizontally inside a vertical shelf list.
pub(crate) fn song(tile: El, shelf: usize, index: usize) -> El {
    tile.on_visible(move |s: &mut State, visible, tx| {
        tx.live_only();
        let rows = &mut s.prepare.songs;
        let changed = if visible {
            rows.insert((shelf, index))
        } else {
            rows.remove(&(shelf, index))
        };
        if changed {
            s.prepare.changed = true;
            tx.request_poll();
        }
    })
}

#[cfg(all(test, feature = "probe"))]
impl Prepare {
    /// Whether a list that changed is still to be read.
    pub(crate) fn waits(&self) -> bool {
        self.settle.is_some()
    }
}

/// A pointer entry belongs to a particular visit and row order. A recycled
/// slot must never hint its replacement under a stationary pointer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Row {
    Home(u64, usize, usize),
    Song(crate::browse::rows::Song),
    Previous(u64, usize),
    Related(u64, usize),
}

impl Row {
    pub(crate) fn watch(self, tile: El) -> El {
        self.press(self.hover(tile))
    }

    pub(crate) fn hover(self, tile: El) -> El {
        tile.on_hover_change(move |s: &mut State, inside, tx| {
            tx.live_only();
            if inside && !s.wheel.held() && !s.wheel.scrolling() && !suspended(s) {
                let at = tx.clock() + 0.120;
                s.prepare.hover = Some((self, at));
                tx.wake_at_key(REST, at);
            } else if s.prepare.hover.is_some_and(|(row, _)| row == self) {
                s.prepare.hover = None;
                tx.cancel_wake(REST);
            }
        })
    }

    pub(crate) fn press(self, tile: El) -> El {
        let pressed = BoolHandler::new(move |s: &mut State, on, tx| self.pressed(s, on, tx));
        tile.chain_on_pressing_change_handler(pressed)
    }

    pub(crate) fn pressed(self, s: &mut State, on: bool, tx: &mut Tx) {
        tx.live_only();
        if on && s.prepare.hover.is_some_and(|(row, _)| row == self) {
            s.prepare.hover = None;
            tx.cancel_wake(REST);
            self.hint(s);
        }
    }

    fn hint(self, s: &mut State) {
        if suspended(s)
            || s.wheel.held()
            || s.wheel.scrolling()
            || crate::menus::visible(s)
            || !current(s)
        {
            return;
        }
        let track = match self {
            Self::Home(g, i, j)
                if !s.queue_sheet_open()
                    && s.home.prepare_generation() == g
                    && !s.home.shelf_moving(i) =>
            {
                s.home_song(i, j).map(Cow::Borrowed)
            }
            Self::Song(pick) if !s.queue_sheet_open() => pick.track(s),
            Self::Previous(r, i) => s.previous_song(r, i).map(Cow::Borrowed),
            Self::Related(r, i) if r == s.queue.revision => {
                s.panel_song(true, i).map(Cow::Borrowed)
            }
            _ => None,
        };
        if let Some(t) = track.filter(|t| worth_it(s, t)) {
            let t = t.into_owned();
            s.send(Action::WakeOutput);
            fetch(s, t);
        }
    }
}

/// Whether this song may be asked for ahead of a click, and isn't the one in the player.
fn worth_it(s: &State, t: &Track) -> bool {
    let current = s.current();
    eligible(s, t) && !current.is_some_and(|now| now.ids().any(|id| id == &t.id))
}

/// Windows lets an idle sound device sleep, and a press on Play would wait for it.
pub(crate) fn wake(s: &mut State) {
    if !s.player.as_ref().is_some_and(|p| p.playing) {
        s.send(Action::WakeOutput);
    }
}

/// The bar's Play.
pub(crate) fn play(button: El) -> El {
    button.on_hover_change(|s: &mut State, inside, tx| {
        tx.live_only();
        if inside {
            wake(s);
        }
    })
}

fn fetch(s: &mut State, t: Track) {
    s.send(Action::Prefetch {
        id: t.id.clone(),
        track: Some(t),
    });
}

/// Once a visit, whatever becomes of it. The controller asks for no stream twice, so a
/// pointer that comes to rest on the row costs nothing more.
fn opened(s: &mut State) {
    let Some((visit, song)) = s.list_opens_with() else {
        return;
    };
    if s.prepare.opened == visit || suspended(s) || !current(s) {
        return;
    }
    let plays = s.player.as_ref().is_some_and(|p| p.playing);
    let song = (!plays && worth_it(s, song)).then(|| song.clone());
    s.prepare.opened = visit;
    if let Some(song) = song {
        fetch(s, song);
    }
}

fn eligible(s: &State, t: &Track) -> bool {
    !t.is_live()
        && !t.id.0.is_empty()
        && !t.ids().any(|id| s.refused.contains(id))
        && s.filters.why(t).is_none()
        && !(s.settings.skip_disliked && crate::menus::rating(s, t) == LikeStatus::Dislike)
}

fn suspended(s: &State) -> bool {
    s.hidden || s.desktop.hidden || s.following() || crate::account::pending(s)
}

fn current(s: &State) -> bool {
    let source = s.source();
    !matches!(&*source, Source::Unreachable) && crate::menus::current(s, &source)
}

pub(crate) fn page_changed(s: &mut State) {
    s.prepare.hover = None;
    s.prepare.browse = 0..0;
    if s.page != Page::Home {
        s.prepare.songs.clear();
    }
    send(s);
}

pub(crate) fn poll(s: &mut State, tx: &mut Tx) {
    let paused = suspended(s);
    if paused || s.wheel.held() || s.wheel.scrolling() {
        if s.prepare.hover.take().is_some() {
            tx.cancel_wake(REST);
        }
    } else if let Some((row, at)) = s.prepare.hover
        && tx.clock() >= at
    {
        s.prepare.hover = None;
        row.hint(s);
    }
    opened(s);
    let version = match s.page {
        Page::Home => (s.home.prepare_generation(), 0),
        _ => s.browse.prepare_version(),
    };
    let sheet = s.queue_sheet_open();
    let p = &mut s.prepare;
    // A sort or a skip can replace every song without moving the viewport.
    let replaced = (p.page_version != version && (!p.browse.is_empty() || !p.songs.is_empty()))
        || (p.queue_version != s.queue.revision
            && (!p.upcoming.is_empty() || !p.related.is_empty()));
    p.page_version = version;
    p.queue_version = s.queue.revision;
    let changed = std::mem::take(&mut p.changed) || replaced || p.sheet != sheet;
    p.sheet = sheet;
    if paused != p.suspended {
        p.suspended = paused;
        p.settle = None;
        tx.cancel_wake(SETTLE);
        send(s);
    } else if !paused && changed {
        let at = tx.clock() + 0.300;
        p.settle = Some(at);
        tx.wake_at_key(SETTLE, at);
    } else if p.settle.is_some_and(|at| tx.clock() >= at) {
        if s.wheel.scrolling() || s.home.rail_scrolling() {
            let at = tx.clock() + 0.300;
            p.settle = Some(at);
            tx.wake_at_key(SETTLE, at);
        } else {
            p.settle = None;
            send(s);
        }
    }
}

fn send(s: &mut State) {
    let p = &s.prepare;
    let mut rows = Vec::new();
    if !suspended(s) && current(s) {
        let page = p
            .browse
            .clone()
            .filter_map(|slot| s.browse_visible_song(slot))
            .chain(p.songs.iter().filter_map(|&(i, j)| s.home_song(i, j)))
            .take_while(|_| !s.queue_sheet_open())
            .chain(p.related.clone().filter_map(|i| s.panel_song(true, i)));
        let queue = p.upcoming.clone().filter_map(|i| s.panel_song(false, i));
        for (t, known) in page.map(|t| (t, false)).chain(queue.map(|t| (t, true))) {
            if !eligible(s, t) || rows.iter().any(|(id, _)| *id == &t.id) {
                continue;
            }
            rows.push((&t.id, (!known).then_some(t)));
            if rows.len() == PREPARE_ROWS {
                break;
            }
        }
    }
    if p.sent.iter().eq(rows.iter().map(|(id, _)| *id)) {
        return;
    }
    // Copy metadata only once the screen changes. Up next already lives in
    // the controller, including each video's preferred song version.
    let ids = rows.iter().map(|(id, _)| (*id).clone()).collect();
    let rows = rows
        .into_iter()
        .map(|(id, t)| (id.clone(), t.cloned()))
        .collect();
    if s.send(Action::Prepare(rows)) {
        s.prepare.sent = ids;
    }
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use super::*;
    use featherplay_controller::controller::{TogetherPhase, UiEvent};
    use rune::{Env, Runtime, WheelEvent, tooling::HeadlessScopeGuard};
    use tokio::sync::mpsc::UnboundedReceiver;

    fn settle(rt: &mut Runtime<State>) {
        rt.frame(0.);
        for _ in 0..8 {
            rt.frame(0.1);
        }
        assert!(rt.panic_report().is_none());
    }

    fn screens(actions: &mut UnboundedReceiver<Action>) -> Vec<Vec<TrackId>> {
        std::iter::from_fn(|| actions.try_recv().ok())
            .filter_map(|a| match a {
                Action::Prepare(rows) => Some(
                    rows.into_iter()
                        .map(|(id, track)| {
                            if let Some(t) = track {
                                assert_eq!(t.id, id);
                            }
                            id
                        })
                        .collect(),
                ),
                Action::TrimMemory => None,
                other => panic!("unexpected action: {other:?}"),
            })
            .collect()
    }

    #[test]
    fn playlist_settles_after_scroll_clears_on_hide_and_leaves_on_navigation() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("long-playlist", true).unwrap();
        let mut actions = s.transport.capture_actions();
        let mut rt = crate::shell::app(s).headless_runtime((1280., 800.), Env::new(true, 1.));
        rt.frame(0.);
        rt.frame(0.2);
        // Nothing plays, so its first song is hinted, and the screen has to settle.
        let Ok(Action::Prefetch { id, .. }) = actions.try_recv() else {
            panic!("no hint")
        };
        assert_eq!(id, rt.state.browse_visible_song(0).unwrap().id);
        assert!(actions.is_empty());
        settle(&mut rt);
        let top = screens(&mut actions);
        assert_eq!(top.len(), 1);
        assert!((2..=PREPARE_ROWS).contains(&top[0].len()));
        for (i, id) in top[0].iter().enumerate() {
            assert_eq!(id, &rt.state.browse_visible_song(i).unwrap().id);
        }

        rt.wheel_event(
            WheelEvent::new(0., -480.)
                .at(700., 500.)
                .notch(true)
                .ticks(Some(-8.)),
        );
        rt.frame(0.);
        rt.frame(0.05);
        rt.pointer_move(705., 500.);
        rt.frame(0.);
        rt.frame(0.12);
        assert!(actions.is_empty());
        rt.pointer_leave();
        settle(&mut rt);
        let start = rt.state.prepare.browse.start;
        assert!(start > 0);
        let after = screens(&mut actions);
        assert_eq!(after.len(), 1);
        assert_eq!(after[0][0], rt.state.browse_visible_song(start).unwrap().id);

        rt.state.desktop.hidden = true;
        settle(&mut rt);
        assert_eq!(screens(&mut actions), [Vec::<TrackId>::new()]);
        rt.state.desktop.hidden = false;
        rt.frame(0.);
        assert_eq!(screens(&mut actions), after);
        rt.state.navigate(Page::Settings);
        assert_eq!(screens(&mut actions), [Vec::<TrackId>::new()]);
        settle(&mut rt);
        assert!(actions.is_empty());
    }

    #[test]
    fn album_precedes_up_next_and_replacing_the_same_slots_refreshes_once() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-album", true).unwrap();
        s.settings.queue_open = true;
        let mut actions = s.transport.capture_actions();
        let mut rt = crate::shell::app(s).headless_runtime((1440., 900.), Env::new(true, 1.));
        settle(&mut rt);
        let mut player = rt.state.player.clone().unwrap();
        let first = &player.upcoming[0].id;
        let Action::Prepare(rows) = actions.try_recv().unwrap() else {
            panic!()
        };
        assert_eq!(rows[0].1.as_ref(), rt.state.browse_visible_song(0));
        assert!(
            rows.iter()
                .any(|(id, track)| id == first && track.is_none())
        );
        let mut upcoming = player.upcoming.to_vec();
        upcoming.swap(0, 1);
        let next = upcoming[0].id.clone();
        player.upcoming = upcoming.into();
        rt.update(|s, _| s.event(UiEvent::Player(player.clone())));
        settle(&mut rt);
        let sent = screens(&mut actions);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0][1], next);
    }

    #[test]
    fn a_list_that_opens_while_nothing_plays_hints_its_first_song_once() {
        let _scope = HeadlessScopeGuard::enter();
        for (playing, guest) in [(false, false), (true, false), (false, true)] {
            let mut s = crate::probe::start("library", true).unwrap();
            s.player.as_mut().unwrap().playing = playing;
            if guest {
                let room = crate::rooms::tests::room(false, TogetherPhase::Open);
                s.event(UiEvent::Together(Some(room)));
            }
            let mut actions = s.transport.capture_actions();
            let preview = !playing && !guest;
            if preview {
                let fixtures = s.transport.catalog.fixtures().unwrap();
                let mut old = fixtures.library_songs().unwrap().remove(0);
                old.id = TrackId("cached-song".into());
                s.preview_library_songs(old.clone());
                assert_eq!(s.browse_visible_song(0).unwrap().id, old.id);
                opened(&mut s);
            }
            let mut rt = crate::shell::app(s).headless_runtime((1280., 800.), Env::new(true, 1.));
            rt.frame(0.);
            if !preview {
                rt.click("library-songs");
            }
            crate::browse::tests::wait_for(&mut rt, "liked songs", |rt| {
                crate::browse::perf_ready(&rt.state) == Ok(true)
            });
            settle(&mut rt);
            let hints: Vec<_> = std::iter::from_fn(|| actions.try_recv().ok())
                .filter_map(|a| match a {
                    Action::Prefetch { id, .. } => Some(id),
                    _ => None,
                })
                .collect();
            let first = rt.state.browse_visible_song(0).unwrap().id.clone();
            let expected = (!playing && !guest).then_some(first);
            assert_eq!(hints, Vec::from_iter(expected), "{playing} {guest}");
        }
    }

    #[test]
    fn the_pointer_on_play_wakes_an_idle_output_only() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-album", true).unwrap();
        let mut actions = s.transport.capture_actions();
        let mut rt = crate::shell::app(s).headless_runtime((1440., 900.), Env::new(true, 1.));
        settle(&mut rt);
        for playing in [false, true] {
            rt.pointer_leave();
            rt.state.player.as_mut().unwrap().playing = playing;
            settle(&mut rt);
            let (x, y) = rt.find("play").unwrap();
            while actions.try_recv().is_ok() {}
            rt.pointer_move(x, y);
            settle(&mut rt);
            let sent = std::iter::from_fn(|| actions.try_recv().ok());
            let wakes = sent.filter(|a| matches!(a, Action::WakeOutput)).count();
            assert_eq!(wakes, usize::from(!playing));
        }
    }

    #[test]
    fn a_guest_or_a_replaced_catalog_cannot_hint_a_liked_song() {
        let _scope = HeadlessScopeGuard::enter();
        let s = crate::probe::start("library", true).unwrap();
        let mut rt = crate::shell::app(s).headless_runtime((1280., 800.), Env::new(true, 1.));
        rt.frame(0.);
        rt.click("library-songs");
        crate::browse::tests::wait_for(&mut rt, "liked songs", |rt| {
            crate::browse::perf_ready(&rt.state) == Ok(true)
        });
        settle(&mut rt);
        let mut actions = rt.state.transport.capture_actions();
        let (x, y) = rt.find("browse-track-0-0").unwrap();
        rt.pointer_move(x, y);
        settle(&mut rt);
        // What is asked for. No rows only take back those that were.
        let mut asked = || {
            let sent = std::iter::from_fn(|| actions.try_recv().ok());
            let none = |a: &Action| matches!(a, Action::Prepare(rows) if rows.is_empty());
            sent.filter(|a| !none(a)).collect::<Vec<_>>()
        };
        let hint = asked();
        let both = matches!(hint[..], [Action::WakeOutput, Action::Prefetch { .. }]);
        assert!(both, "{hint:?}");

        rt.pointer_leave();
        rt.frame(0.);
        rt.pointer_move(x, y);
        rt.frame(0.);
        rt.state
            .event(UiEvent::Together(Some(crate::rooms::tests::room(
                false,
                TogetherPhase::Open,
            ))));
        settle(&mut rt);
        assert!(rt.state.following() && asked().is_empty());
        rt.state.transport.catalog.set(Source::Unreachable);
        rt.state.event(UiEvent::Together(None));
        rt.pointer_leave();
        rt.frame(0.);
        rt.pointer_move(x, y);
        settle(&mut rt);
        assert!(asked().is_empty());
    }
}
