//! The window, driven step by step.
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

use featherplay_controller::catalog::Source;
use featherplay_controller::controller::{Action, PlayerState, UiEvent};
use featherplay_core::model::{LikeStatus, TrackId};
use featherplay_store::{ReduceMotion, Settings};
use rune::{Env, Key, KeyEvent, Mods, Runtime, WheelEvent, tooling::HeadlessScopeGuard};

use super::audit::{self, Look, Verdict, broken};
use super::desk::{self, Desk, Gate};
use super::{Journey, Step};
use crate::{Page, State, art, shell};

pub(super) const FRAME: f64 = 1. / 60.;
const HEIGHT: f32 = 800.;
const WIDTH: f32 = 1280.;
/// By then everything has to have come to rest.
const REST: usize = 90;
/// Beside everything that can be pressed.
const ASIDE: (f32, f32) = (900., 3.);

struct World {
    rt: Runtime<State>,
    desk: Desk,
    gate: Option<Gate>,
    /// Whether frames are painted, which takes twice as long.
    paint: bool,
    /// The last frame asked for another one.
    moving: bool,
    /// Something was chosen that stays, such as a tab or another account.
    chose: bool,
    look: Look,
    size: (f32, f32),
    /// Tasks of the runtime that always run.
    tasks: usize,
    /// The first line of each song's lyrics.
    lines: HashMap<TrackId, Option<String>>,
    begun: Begun,
    _scope: HeadlessScopeGuard,
}

struct Begun {
    page: Page,
    settings: Settings,
    player: Box<PlayerState>,
    song: Vec<(TrackId, LikeStatus)>,
    picture: Vec<String>,
}

/// Play a journey, bring the window back to its start and compare.
pub(super) fn play(start: &str, steps: &Journey) -> Verdict {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let mut w = World::new(start);
        for (i, &(step, frames)) in steps.iter().enumerate() {
            let what = |mut e: audit::Broken| {
                e.what = format!("{} (step {} {step:?})", e.what, i + 1);
                e
            };
            w.step(step).map_err(what)?;
            w.frames(frames.into()).map_err(what)?;
        }
        w.end()
    }));
    result.unwrap_or_else(|panic| {
        let text = panic.downcast_ref::<String>().cloned();
        let text = text.or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_owned()));
        broken("panic", text.unwrap_or_default())
    })
}

impl World {
    fn new(start: &str) -> Self {
        let scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start(start, true).unwrap();
        s.settings.reduce_motion = ReduceMotion::Off;
        s.settings.queue_open = false;
        s.settings.nowplaying_side_open = false;
        let mut player = s.player.clone().unwrap();
        player.playing = false;
        s.event(UiEvent::Player(player));
        let desk = Desk::new(&mut s);
        let Source::Fixtures(songs) = s.transport.catalog.source() else {
            panic!("no offline catalog");
        };
        let mut tracks = vec![s.current().unwrap().clone()];
        tracks.extend(s.player.as_ref().unwrap().upcoming.iter().cloned());
        let lines = tracks.iter().map(|t| {
            let sheet = songs.demo_lyrics(&t.id).unwrap();
            let first = sheet.and_then(|(lines, _)| Some(lines.first()?.text.clone()));
            (t.id.clone(), first)
        });
        let begun = Begun {
            page: s.page,
            settings: s.settings.clone(),
            player: s.player.clone().unwrap(),
            song: tracks.iter().map(|t| (t.id.clone(), t.like)).collect(),
            picture: Vec::new(),
        };
        let size = (WIDTH, HEIGHT);
        let mut rt = shell::app(s).headless_runtime(size, Env::new(true, 1.));
        rt.pointer_move(ASIDE.0, ASIDE.1);
        crate::probe::switches::rest(&mut rt);
        // The way back is compared with this, so all of it has to be there.
        desk::landed(&mut rt);
        // The kinds in the Library keep the order they arrived in, which the
        // workers decide anew on every visit.
        rt.update(|s, _| crate::browse::in_tab_order(s));
        crate::probe::switches::rest(&mut rt);
        let tasks = desk::landed(&mut rt);
        let mut w = Self {
            look: Look::new(&rt, size),
            rt,
            desk,
            gate: None,
            paint: false,
            moving: false,
            chose: false,
            size,
            tasks,
            lines: lines.collect(),
            begun,
            _scope: scope,
        };
        w.look = Look::new(&w.rt, size);
        w.begun.picture = audit::picture(&w.look);
        w
    }

    fn tick(&mut self, dt: f64) -> Result<bool, audit::Broken> {
        let commits = self.rt.stats.commits;
        // A live offset moves without a commit, and Rune calls that no change.
        let due = self.rt.wake_deadline();
        let due = due.is_some_and(|at| at <= self.rt.clock() + dt);
        // Whether anything is painted only matters once it should be still.
        let drew = due
            | if self.paint {
                self.rt.frame(dt)
            } else {
                self.rt.step_headless(dt)
            };
        // The frame a movement lands on paints its end, but asks for no other.
        let landed = std::mem::replace(&mut self.moving, drew) && !drew;
        if !drew && !landed && self.rt.stats.commits == commits {
            // The same picture as before, which has been looked at.
            return Ok(false);
        }
        let now = Look::new(&self.rt, self.size);
        audit::frame(&self.rt, &now, &self.look)?;
        if let Some(song) = self.rt.state.current()
            && let Some(first) = self.lines.get(&song.id)
        {
            audit::lines(&now, first.as_deref(), &song.title)?;
        }
        self.look = now;
        Ok(drew)
    }

    /// One frame, and unless they are held, the answers to what it asked for.
    fn frame(&mut self) -> Result<bool, audit::Broken> {
        let drew = self.tick(FRAME)?;
        if self.gate.is_none() {
            self.answer()?;
        }
        Ok(drew)
    }

    fn frames(&mut self, count: usize) -> Verdict {
        for _ in 0..count {
            self.frame()?;
        }
        Ok(())
    }

    fn answer(&mut self) -> Verdict {
        for _ in 0..8 {
            let runtime = &self.rt.state.transport.runtime;
            let busy = runtime.metrics().num_alive_tasks() > self.tasks;
            if busy {
                desk::answered(&self.rt.state, &mut self.tasks);
            }
            if !self.desk.answer(&self.rt.state) && !busy {
                break;
            }
            self.tick(0.)?;
        }
        Ok(())
    }

    fn step(&mut self, step: Step) -> Verdict {
        // A play button from before may have waited for its list until now.
        self.desk.take();
        match step {
            Step::Click(key) => self.press(key, false),
            Step::Menu(key) => self.press(key, true),
            Step::Any(n) => self.any(n.into()),
            Step::Tab(back) => self.key(Key::Tab, if back { Mods::SHIFT } else { Mods::default() }),
            Step::Enter(key) => self.enter(key),
            Step::Escape => self.key(Key::Escape, Mods::default()),
            Step::Ctrl(c) => self.key(Key::Command(c), Mods::CMD),
            Step::Space => self.key(Key::Text(" ".into()), Mods::default()),
            Step::Back => self.key(Key::Left, Mods::ALT),
            Step::Forward => self.key(Key::Right, Mods::ALT),
            Step::Skip => self.key(Key::Right, Mods::CMD),
            Step::Wheel(by) => {
                let at = (self.size.0 / 2., self.size.1 / 2.);
                let event = WheelEvent::new(0., by.into()).at(at.0, at.1);
                self.rt.wheel_event(event);
                self.frame()?;
                self.asked(&[]).map(drop)
            }
            Step::Width(width) => {
                self.size.0 = width.into();
                self.rt.set_viewport(self.size, 1.);
                self.frame().map(drop)
            }
            Step::Next | Step::Fade => {
                self.desk.next(step == Step::Fade);
                self.frame().map(drop)
            }
            Step::Hold => {
                if self.gate.is_none() {
                    self.gate = Some(Gate::close(&self.rt.state.transport.runtime));
                }
                Ok(())
            }
            Step::Answer => self.late(),
            Step::Account => {
                desk::another_account(&self.rt.state);
                // It has read its covers again, and may have more of them.
                self.chose = true;
                self.frame().map(drop)
            }
        }
    }

    /// What was asked for arrives, all of it after the window has moved on.
    fn late(&mut self) -> Verdict {
        if self.gate.take().is_none() {
            return Ok(());
        }
        let page = (self.rt.state.page, self.rt.state.library());
        self.answer()?;
        let now = (self.rt.state.page, self.rt.state.library());
        if page != now {
            return broken("late answer", format!("it went from {page:?} to {now:?}"));
        }
        Ok(())
    }

    /// What the gesture before asked for: one thing at most, and one of these
    /// if there are any.
    fn asked(&mut self, allowed: &[&str]) -> Result<Vec<Action>, audit::Broken> {
        let sent = self.desk.take();
        let names: Vec<_> = sent.iter().map(name).collect();
        let wrong = |what: String| audit::Broken {
            rule: "acted once",
            what,
        };
        // A song that is disliked is skipped too.
        if names.len() > 1 && names != ["RateFrom", "Next"] {
            return Err(wrong(format!("asked for {names:?}")));
        }
        if !allowed.is_empty() && names.iter().any(|n| !allowed.contains(&n.as_str())) {
            return Err(wrong(format!("asked for {names:?}, not {allowed:?}")));
        }
        Ok(sent)
    }

    fn target(&self, key: &str) -> Option<audit::Item> {
        let mut all = self.look.items.iter().filter(|e| e.is(key) && !e.exiting);
        let first = all.clone().find(|e| audit::reachable(&self.rt, e));
        first.or_else(|| all.find(|e| e.drawn())).cloned()
    }

    fn any(&mut self, n: usize) -> Verdict {
        // These change what the way back is compared with, or end the journey.
        const LASTING: [&str; 13] = [
            "pin", "delete", "remove", "rename", "create", "save", "clear", "block", "quit",
            "hide", "add", "mini", "zoom",
        ];
        let forms = [Page::Settings, Page::Account, Page::Room];
        let forms = !self.rt.state.page.is_stage() && forms.contains(&self.rt.state.page);
        let all: Vec<_> = self
            .look
            .items
            .iter()
            .filter(|e| e.press && e.drawn() && !(forms && e.within("page-content")))
            .filter(|e| {
                e.key
                    .as_deref()
                    .is_some_and(|key| !LASTING.iter().any(|word| key.contains(word)))
            })
            .filter(|e| audit::reachable(&self.rt, e))
            .cloned()
            .collect();
        match all.get(n % all.len().max(1)) {
            Some(target) => {
                let key = target.key.as_deref().unwrap_or_default();
                self.chose |= target.within("page-content")
                    || ["sidebar-", "queue-tab", "search", "lyrics-", "preferences-"]
                        .iter()
                        .any(|part| key.starts_with(part));
                self.press_on(target.clone(), false)
            }
            None => Ok(()),
        }
    }

    fn press(&mut self, key: &'static str, second: bool) -> Verdict {
        self.target(key)
            .map_or(Ok(()), |target| self.press_on(target, second))
    }

    fn press_on(&mut self, target: audit::Item, second: bool) -> Verdict {
        let key = target.key.clone().unwrap_or_default();
        let key = key.as_str();
        let reached = audit::reachable(&self.rt, &target);
        let blocked = audit::blocked(&self.rt.state) && !reached;
        let song = self.rt.state.current().map(|t| t.id.clone());
        let page = self.rt.state.page;
        let (x, y) = target.middle();
        let hit = audit::takes(&self.rt, (x, y)).unwrap_or_default();
        self.rt.pointer_move(x, y);
        if second {
            self.rt.secondary_down(x, y);
        } else {
            self.rt.pointer_down(x, y);
        }
        self.frame()?;
        let still = self.look.items.iter().any(|e| {
            // A button gives a little while it is pressed.
            let near = |(a, b): (f32, f32)| (a - b).abs() < 2.;
            let ((ax, ay), (bx, by)) = (e.middle(), target.middle());
            e.id == target.id && near((ax, bx)) && near((ay, by))
        });
        if second {
            self.rt.secondary_up(x, y);
        } else {
            self.rt.pointer_up(x, y);
        }
        self.frame()?;
        let sent = self.asked(if reached && !second { wanted(key) } else { &[] })?;
        // The dialog itself may lie there, and its buttons act.
        if blocked && !hit.contains("/dialog-layer/") && !sent.is_empty() {
            let what = format!("{key} under a dialog asked for {sent:?}, by {hit}");
            return broken("blocked", what);
        }
        // Another song came while it was down, and the press was for the one before.
        let turned = self.rt.state.current().map(|t| &t.id) != song.as_ref();
        if !reached || !still || second || (turned && sent.is_empty()) {
            return Ok(());
        }
        self.did(key, &sent, song.as_ref(), page)
    }

    /// A control that was reached did its work, and on the song it showed.
    fn did(&self, key: &str, sent: &[Action], song: Option<&TrackId>, page: Page) -> Verdict {
        if !wanted(key).is_empty() && sent.is_empty() {
            return broken("acted once", format!("{key} did nothing"));
        }
        if let [Action::RateFrom(id, ..)] = sent
            && key == "like"
            && Some(id) != song
        {
            return broken("acted once", format!("{key} rated {id:?}, not {song:?}"));
        }
        let goes = match key {
            "home" => Page::Home,
            "library" => Page::Library,
            "explore" => Page::Explore,
            "history" => Page::History,
            "stats" => Page::Stats,
            "settings" => Page::Settings,
            "liked-songs" => Page::List,
            // Whoever is signed in gets the menu of the accounts. In its first
            // frames it has not grown as far as what is in it.
            "account"
                if (self.look.items.iter()).any(|e| e.is("account-menu-out") && !e.exiting) =>
            {
                return Ok(());
            }
            "account" => Page::Account,
            _ => return Ok(()),
        };
        match self.rt.state.page {
            now if now == goes => Ok(()),
            now => broken("acted once", format!("{key} went from {page:?} to {now:?}")),
        }
    }

    fn enter(&mut self, key: &'static str) -> Verdict {
        let Some(target) = self.target(key) else {
            return Ok(());
        };
        if !audit::reachable(&self.rt, &target) {
            return Ok(());
        }
        self.rt.update(move |_, tx| tx.focus(key, true));
        self.frame()?;
        let focused = self.look.items.iter().any(|e| e.focused && e.is(key));
        let song = self.rt.state.current().map(|t| t.id.clone());
        let page = self.rt.state.page;
        self.tap(Key::Enter, Mods::default());
        self.frame()?;
        let sent = self.asked(if focused { wanted(key) } else { &[] })?;
        if !focused {
            return Ok(());
        }
        self.did(key, &sent, song.as_ref(), page)
    }

    fn tap(&mut self, key: Key, mods: Mods) {
        crate::probe::tap(&mut self.rt, KeyEvent { key, mods });
    }

    fn key(&mut self, key: Key, mods: Mods) -> Verdict {
        let blocked = audit::blocked(&self.rt.state) && key != Key::Escape;
        let page = self.rt.state.page;
        // Space also presses the button that has the focus.
        let shortcut = !mods.is_empty();
        self.tap(key.clone(), mods);
        self.frame()?;
        let sent = self.asked(&[])?;
        if blocked && shortcut && (!sent.is_empty() || self.rt.state.page != page) {
            let now = self.rt.state.page;
            let what = format!("{key:?} under a dialog: {page:?} to {now:?}, asked for {sent:?}");
            return broken("blocked", what);
        }
        Ok(())
    }

    fn end(&mut self) -> Verdict {
        self.late()?;
        self.desk.pause();
        self.rests("at the end")?;
        self.go_back()?;
        self.rests("back at the start")?;
        if self.chose {
            return Ok(());
        }
        audit::same(&self.begun.picture, &audit::picture(&self.look))
    }

    /// Nothing moves after 90 frames. A notice may still wait for its time.
    fn rests(&mut self, when: &str) -> Verdict {
        const QUIET: usize = 12;
        self.paint = true;
        // Covers decode in real time, and all windows of a search share the workers.
        let begun = std::time::Instant::now();
        while !art::perf_ready(&self.rt.state) {
            assert!(begun.elapsed().as_secs() < 20, "the covers never came");
            std::thread::park_timeout(std::time::Duration::from_millis(1));
            self.frame()?;
        }
        let mut quiet = 0;
        for _ in 0..REST {
            // A late list can ask the player to start even after the last gesture.
            self.desk.take();
            let commits = self.rt.stats.commits;
            let drew = self.frame()?;
            let waits = desk::waits(&self.rt.state);
            quiet = if drew || waits || self.rt.stats.commits != commits {
                0
            } else {
                quiet + 1
            };
            if quiet == QUIET {
                break;
            }
        }
        if quiet < QUIET {
            return broken("rest", format!("{when}: quiet for {quiet} frames"));
        }
        audit::layout(&self.look, true)?;
        for _ in 0..4 {
            let Some(at) = self.rt.wake_deadline() else {
                break;
            };
            // A notice, a note on the lyrics, or controls that hide.
            self.tick((at - self.rt.clock()).max(0.) + 0.001)?;
            for _ in 0..QUIET {
                self.tick(0.05)?;
            }
        }
        if let Some(at) = self.rt.wake_deadline() {
            let left = at - self.rt.clock();
            return broken("rest", format!("{when}: a wake {left:.2} s ahead"));
        }
        let commits = self.rt.stats.commits;
        self.frames(QUIET)?;
        if self.rt.stats.commits != commits {
            return broken("rest", format!("{when}: built after its rest"));
        }
        Ok(())
    }

    fn go_back(&mut self) -> Verdict {
        self.paint = false;
        // Close whatever is open, as a person would.
        for _ in 0..4 {
            self.tap(Key::Escape, Mods::default());
            self.frame()?;
        }
        self.size = (WIDTH, HEIGHT);
        self.rt.set_viewport(self.size, 1.);
        self.rt.pointer_move(ASIDE.0, ASIDE.1);
        self.frame()?;
        let settings = self.begun.settings.clone();
        let song = self.begun.song.iter();
        let ratings: Vec<_> = song
            .filter(|(id, _)| self.desk.rated.contains(id))
            .map(|(id, like)| UiEvent::RatingResult(id.clone(), Some(*like)))
            .collect();
        let player = UiEvent::Player(self.begun.player.clone());
        let page = self.begun.page;
        self.rt.state.post().send(move |s: &mut State| {
            s.settings = settings;
            s.sidebar.open = false;
            for event in ratings {
                s.event(event);
            }
            s.event(player);
            if page == Page::List {
                let Source::Fixtures(set) = s.transport.catalog.source() else {
                    panic!("no offline catalog");
                };
                let list = set.library_playlists().unwrap().swap_remove(0);
                let place = featherplay_controller::place::Place::Playlist(list.id);
                crate::browse::open_place(s, place);
            } else {
                s.navigate(page);
                crate::browse::in_tab_order(s);
            }
        });
        self.frame()?;
        // The list keeps its place while its page stays.
        self.rt.update(|s, tx| {
            let list = crate::scene::list(s);
            tx.scroll_to_instant(list, 0., 0.);
        });
        // A click on nothing takes the focus away.
        self.rt.pointer_down(ASIDE.0, ASIDE.1);
        self.rt.pointer_up(ASIDE.0, ASIDE.1);
        self.frame().map(drop)
    }
}

/// Its name alone, without what it carries.
fn name(action: &Action) -> String {
    let all = format!("{action:?}");
    let end = all.find(|c: char| !c.is_alphanumeric());
    all[..end.unwrap_or(all.len())].to_owned()
}

/// What this control asks the player for.
fn wanted(key: &str) -> &'static [&'static str] {
    match key {
        "play" => &["Toggle"],
        "next" => &["Next"],
        "previous" => &["Previous"],
        "like" => &["RateFrom"],
        "browse-play-0" => &["QueueFrom"],
        _ => &[],
    }
}
