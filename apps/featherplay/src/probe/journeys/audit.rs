//! What has to hold in every frame of a journey, and at its end.
use std::collections::{HashMap, HashSet};

use rune::{ElementInfo, NodeId, Pick, Runtime};

use super::world::FRAME;
use crate::scene::Place;
use crate::ui::motion::speed;
use crate::{Page, State, menus};

/// What went wrong. While a journey shrinks, only the same rule counts.
#[derive(Clone, Debug)]
pub(super) struct Broken {
    pub rule: &'static str,
    pub what: String,
}

pub(super) type Verdict = Result<(), Broken>;

pub(super) fn broken(rule: &'static str, what: String) -> Verdict {
    Err(Broken { rule, what })
}

/// The most the sidebar's edge goes in one frame: its spring covers 0.217 of 160 points.
const FOLD: f32 = 0.23 * 160.;
/// The song's own spring, which sets off with more of a push.
const RISE: f32 = 0.2;
/// Moved by `scene` and by the sidebar on their own clocks.
const LAYERS: [&str; 9] = [
    "now-field",
    "now-flight",
    "bar-page",
    "bar-cover",
    "bar-arrow",
    "queue-panel",
    "queue-overlay",
    "drawer",
    "page-body",
];
/// These lie over the window, one above the other, and hide what is below.
const COVERS: [&str; 5] = [
    "now-field",
    "lyrics-window",
    "queue-overlay",
    "drawer",
    "dialog-layer",
];
/// Nothing but a new size moves these.
const FIXED: [&str; 2] = ["player-bar", "library-layer"];

#[derive(Clone)]
pub(super) struct Item {
    e: ElementInfo,
    pub id: Option<NodeId>,
    /// What its lists and the window leave of it.
    pub visible: [f32; 4],
    pub opacity: f32,
    pub press: bool,
    asked: bool,
    loose: bool,
}

impl std::ops::Deref for Item {
    type Target = ElementInfo;

    fn deref(&self) -> &ElementInfo {
        &self.e
    }
}

impl Item {
    pub fn is(&self, key: &str) -> bool {
        self.key.as_deref() == Some(key)
    }

    pub fn within(&self, key: &str) -> bool {
        self.path.split('/').any(|part| part == key)
    }

    pub fn drawn(&self) -> bool {
        self.visible[2] > 0.5 && self.visible[3] > 0.5 && self.opacity > 0.
    }

    pub fn middle(&self) -> (f32, f32) {
        let [x, y, w, h] = self.visible;
        (x + w / 2., y + h / 2.)
    }

    /// The same element, or one inside the other.
    fn family(&self, path: &str) -> bool {
        inside(path, &self.path) || inside(&self.path, path)
    }

    fn cover(&self) -> Option<usize> {
        cover(&self.path)
    }
}

/// Whether `path` is `within` or something in it.
fn inside(path: &str, within: &str) -> bool {
    path.strip_prefix(within)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn cover(path: &str) -> Option<usize> {
    COVERS
        .iter()
        .rposition(|key| path.split('/').any(|part| part == *key))
}

/// The window as one frame drew it.
pub(super) struct Look {
    pub items: Vec<Item>,
    size: (f32, f32),
    moving: bool,
    place: Place,
    rise: f32,
    page: Page,
    /// Changes with every entry of a page, also from one list to another.
    visit: u64,
    /// The ways of Up next, for what it may cover of them in one frame.
    ways: [[f32; 4]; 2],
}

impl Look {
    pub fn new(rt: &Runtime<State>, size: (f32, f32)) -> Self {
        let core = rt.core();
        let nodes = &core.tree.nodes;
        let at: HashMap<&str, usize> = (0..nodes.len())
            .map(|i| (nodes[i].path.as_str(), i))
            .collect();
        let moving = rt.state.scene.moving();
        let items = rt.elements().into_iter().map(|e| {
            let i = at.get(e.path.as_str()).copied();
            let layer = |key: &str| moving && LAYERS.contains(&key);
            let [x, y, w, h] = e.visible;
            let (left, top) = (x.max(0.), y.max(0.));
            let (right, foot) = ((x + w).min(size.0), (y + h).min(size.1));
            Item {
                id: i.map(|i| nodes[i].id),
                press: i.is_some_and(|i| nodes[i].handlers.on_press.is_some()),
                loose: !e.exiting
                    && i.is_some_and(|i| {
                        nodes[i].cold.trace_name.is_none() && !nodes[i].instant_changes()
                    }),
                asked: std::iter::successors(i, |&i| nodes[i].parent()).any(|i| {
                    nodes[i].cold.trace_name.is_some() || nodes[i].key.as_deref().is_some_and(layer)
                }),
                visible: [left, top, (right - left).max(0.), (foot - top).max(0.)],
                opacity: e.opacity * e.layer_opacity,
                e,
            }
        });
        Self {
            items: items.collect(),
            size,
            moving,
            place: rt.state.scene.place(),
            rise: rt.state.scene.rise().value(),
            page: rt.state.page,
            visit: rt.state.browse.visit,
            ways: crate::stage::ways(&rt.state, size, crate::ui::size::Class::of(size.0)),
        }
    }

    /// The most that each edge and side of Up next may move in one frame.
    fn most(&self) -> [f32; 4] {
        let [out, over] = self.ways;
        let [far, near] = [speed::CLOSE, speed::REVEAL].map(|s| speed::most(s, FRAME));
        // Whole pixels, and a little for the rounding of the springs.
        std::array::from_fn(|i| 1.01 * (far * out[i] + near * over[i]) + 1.)
    }

    pub fn find(&self, key: &str) -> Option<&Item> {
        self.items.iter().find(|e| e.is(key) && !e.exiting)
    }
}

/// What a press at this place would reach.
pub(super) fn takes(rt: &Runtime<State>, (x, y): (f32, f32)) -> Option<String> {
    rt.core()
        .element_at_with(x, y, Pick::new().interactive(true))
        .map(|p| p.path.as_str().to_owned())
}

/// Whether a press at its middle reaches this control.
pub(super) fn reachable(rt: &Runtime<State>, e: &Item) -> bool {
    e.drawn()
        && !e.inert
        && !e.disabled
        && takes(rt, e.middle()).is_some_and(|path| e.family(&path))
}

pub(super) fn frame(rt: &Runtime<State>, now: &Look, was: &Look) -> Verdict {
    if let Some(report) = rt.panic_report() {
        return broken("panic", format!("{report:?}"));
    }
    layout(now, false)?;
    one_scene(rt, now)?;
    focus(rt, now)?;
    reach(rt, now)?;
    beside(now)?;
    if now.size == was.size {
        jumps(now, was)?;
    }
    Ok(())
}

/// The page takes its new width as the sidebar sets off, so until that has
/// arrived it hangs over the edge.
pub(super) fn layout(now: &Look, rested: bool) -> Verdict {
    let (w, h) = now.size;
    let sliding = !rested
        && now
            .find("page-content")
            .is_some_and(|e| e.rect[0] + e.rect[2] > w + 1.);
    for e in &now.items {
        if !e.rect.iter().chain([&e.opacity]).all(|v| v.is_finite()) {
            return broken("a number", format!("{} is at {:?}", e.path, e.rect));
        }
        let [x, y, ew, eh] = e.rect;
        let out = x < -1. || y < -1. || x + ew > w + 1. || y + eh > h + 1.;
        // What scrolls is cut by its list, and what slides in is on its way.
        let slides = now.moving
            || e.asked
            || sliding && e.within("page-content")
            || !rested && e.within("drawer");
        let clipped = e.e.visible != e.rect;
        // Beside a page Up next has all its edges but the left one outside.
        let beyond = e.is("queue-ground") && x >= 0. && x + ew > w && y < 0. && y + eh > h;
        if out && e.press && !e.inert && !clipped && !slides && !beyond {
            return broken("outside", format!("{} is at {:?}", e.path, e.rect));
        }
    }
    Ok(())
}

fn one_scene(rt: &Runtime<State>, now: &Look) -> Verdict {
    // A dialog or the drawer takes all input from both.
    let free = rt.core().active_modal().is_none();
    let live = |key: &str| {
        now.find(key)
            .is_some_and(|e| !e.inert && e.rect[2] > 0. && e.rect[3] > 0.)
    };
    let views = ["library-layer", "now-field", "lyrics-window"].map(live);
    // The queue sheet lies over all three, and only counts if it answers.
    let sheet = now.find("queue-overlay").is_some_and(|e| {
        reachable(rt, e) && takes(rt, e.middle()).is_some_and(|path| inside(&path, &e.path))
    });
    let count = views.iter().filter(|&&v| v).count() + usize::from(sheet);
    if free && count != 1 && now.place != Place::Beside {
        return broken(
            "one scene",
            format!("library, song and lyrics take input: {views:?}, the queue sheet: {sheet}"),
        );
    }
    for e in &now.items {
        if e.exiting && !e.asked && e.drawn() {
            return broken("left behind", format!("{} is still drawn", e.path));
        }
        if e.loose {
            return broken("left behind", format!("{} would fade unasked", e.path));
        }
    }
    Ok(())
}

fn focus(rt: &Runtime<State>, now: &Look) -> Verdict {
    for e in now.items.iter().filter(|e| e.focused) {
        if e.inert || e.exiting || e.rect[2] <= 0. || e.rect[3] <= 0. {
            let state = (e.inert, e.exiting, e.rect);
            return broken("focus", format!("on {}, {state:?}", e.path));
        }
        // It may have been scrolled out of its list.
        if !e.drawn() {
            continue;
        }
        let (x, y) = e.middle();
        if let Some(top) = rt.core().element_at(x, y)
            && !e.family(top.path.as_str())
            && cover(top.path.as_str()) > e.cover()
            // Kept for the way back while the song sinks over it.
            && !now.moving
        {
            let top = top.path.as_str();
            return broken("focus", format!("on {}, under {top}", e.path));
        }
    }
    Ok(())
}

fn reach(rt: &Runtime<State>, now: &Look) -> Verdict {
    for e in &now.items {
        if !e.press || e.inert || e.disabled || e.exiting || !e.drawn() {
            continue;
        }
        let (x, y) = e.middle();
        let hit = takes(rt, (x, y));
        if hit.as_deref().is_some_and(|path| e.family(path)) {
            continue;
        }
        let front = rt.core().element_at(x, y);
        let front = front.as_ref().map(|p| p.path.as_str());
        // Something else is seen there, and that is what a person presses. The
        // scrim of a sheet that sets off is still clear.
        let empty = |path: &str| {
            // The first press on lyrics without controls only brings those back.
            if path.ends_with("/lyrics-reveal") {
                return false;
            }
            let mut all = now.items.iter().filter(|i| inside(&i.path, path));
            // It has no colour or text of its own, and nothing in it.
            all.next()
                .is_some_and(|e| e.fill.a <= 0. && e.text.is_none())
                && all.next().is_none()
        };
        if front.is_some_and(|path| !e.family(path))
            && (now.moving || !hit.as_deref().is_some_and(empty))
        {
            continue;
        }
        return broken("reach", format!("{} is seen, {hit:?} is pressed", e.path));
    }
    Ok(())
}

/// The page starts where its side ends, also while that folds.
fn beside(now: &Look) -> Verdict {
    let (Some(page), Some(body)) = (now.find("page-content"), now.find("page-body")) else {
        return Ok(());
    };
    // The room for the sidebar, for its rail under a drawer or for the list of
    // Settings. A narrow window has none.
    let side = now.items.iter().find(|e| {
        let parent = e.path.rsplit_once('/').map(|(parent, _)| parent);
        !e.exiting && !e.is("page-slot") && parent == Some(body.path.as_str())
    });
    // The sidebar goes over its room as it folds, and the page with it.
    let panel = |room: &Item| {
        let mut within = now.items.iter().filter(|e| inside(&e.path, &room.path));
        within.find(|e| e.is("sidebar-panel")).map(|e| e.rect)
    };
    let edge = side.map_or(0., |room| {
        let [x, _, w, _] = panel(room).unwrap_or(room.rect);
        x + w
    });
    if page.rect[2] > 0. && (page.rect[0] - edge).abs() > 1. {
        let what = format!(
            "the page starts at {}, its side ends at {edge}",
            page.rect[0]
        );
        return broken("beside", what);
    }
    Ok(())
}

#[test]
fn a_page_away_from_its_side_is_found() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    // The sidebar, its rail, none, and the list of Settings, whose page starts
    // where the search field does.
    for (start, width, edge) in [
        ("still-home", 1280., 232.),
        ("still-home", 1000., 72.),
        ("still-home", 480., 0.),
        ("still-settings", 1280., 368.),
    ] {
        let s = crate::probe::start(start, true).unwrap();
        let size = (width, 800.);
        let mut rt = crate::shell::app(s).headless_runtime(size, rune::Env::new(true, 1.));
        crate::probe::switches::rest(&mut rt);
        let mut look = Look::new(&rt, size);
        assert_eq!(look.find("page-content").unwrap().rect[0], edge, "{start}");
        beside(&look).unwrap();
        for off in [-100., 100.] {
            let page = look.items.iter_mut().find(|e| e.is("page-content"));
            page.unwrap().e.rect[0] = edge + off;
            assert_eq!(beside(&look).unwrap_err().rule, "beside", "{start} {width}");
        }
    }
}

fn jumps(now: &Look, was: &Look) -> Verdict {
    let both = |key: &str| Some((was.find(key)?.rect, now.find(key)?.rect));
    let shown = |key: &str| both(key).filter(|(a, b)| a[2] > 0. && b[2] > 0.);
    let song = [was.rise, now.rise];
    // The lyrics on their own replace the song at once.
    let swapped = [was, now].iter().any(|l| l.find("lyrics-window").is_some());
    if (song[0] - song[1]).abs() > RISE && !swapped {
        return broken("jump", format!("the song's light: {song:?}"));
    }
    let turned = (now.page, now.visit) != (was.page, was.visit);
    // Settings has a taller head than the other pages.
    let [before, after] = [was, now].map(|l| {
        let head = l.find("preferences-head");
        head.map_or(crate::chrome::HEIGHT, |e| e.rect[3])
    });
    // Settings has a list of its own in the sidebar's place, and is there at once,
    // also as that comes, goes or gets another width. `beside` looks at where it is.
    let settings = [was, now].iter().any(|l| l.find("settings-rail").is_some());
    let far = |key: &str| match (key, shown(key)) {
        // The next page may start on the other side of one still on its way.
        // Within a page only the way to its place is left, frame by frame.
        // Sideways it goes with the sidebar as that folds.
        ("page-content", Some((a, b))) => {
            let most = if turned { 24.5 } else { 4. };
            !settings && (a[0] - b[0]).abs() > FOLD || (a[1] - before - b[1] + after).abs() > most
        }
        (_, at) => at.is_some_and(|(a, b)| a != b),
    };
    if let Some(key) = [FIXED[0], FIXED[1], "page-content"]
        .into_iter()
        .find(|key| far(key))
    {
        return broken("jump", format!("{key}: {:?}", both(key)));
    }
    if let Some((a, b)) = both("queue-ground") {
        let most = now.most();
        if (0..4).any(|i| (a[i] - b[i]).abs() > most[i]) {
            return broken("jump", format!("Up next: {a:?} to {b:?}, at most {most:?}"));
        }
    }
    Ok(())
}

/// The lines on screen belong to the song that is shown.
pub(super) fn lines(now: &Look, first: Option<&str>, song: &str) -> Verdict {
    let opening = |e: &&Item| {
        let key = e.key.as_deref().unwrap_or_default();
        key == "lyric-0" || key.starts_with("lyrics-page-") && key.ends_with("-line-0")
    };
    let Some(row) = now.items.iter().find(opening) else {
        return Ok(());
    };
    let text: String = now
        .items
        .iter()
        .filter(|e| row.family(&e.path) && !e.exiting)
        .filter_map(|e| e.text.as_deref())
        .collect();
    let plain = |s: &str| s.split_whitespace().collect::<String>();
    if text.is_empty() || first.is_some_and(|line| plain(&text).contains(&plain(line))) {
        return Ok(());
    }
    broken("late answer", format!("{song} shows the line {text:?}"))
}

/// Everything that is drawn, for a comparison.
pub(super) fn picture(now: &Look) -> Vec<String> {
    now.items
        .iter()
        .filter(|e| e.drawn())
        // Going somewhere and back leaves a history, and what was opened
        // stands in the sidebar's short list and Home's shortcuts. One more
        // there can turn their page into a row of pages in the same place.
        .filter(|e| {
            ![
                "navigation",
                "sidebar-list-name",
                "sidebar-list-3",
                "home-shortcuts",
            ]
            .iter()
            .any(|key| e.within(key))
        })
        .map(|e| {
            let rect = e.visible.map(|v| (v * 2.).round() / 2.);
            let text = e.text.as_deref().unwrap_or_default();
            format!("{} {rect:?} {:.2} {text}", unnumbered(&e.path), e.opacity)
        })
        .collect()
}

/// A path without the numbers that count visits.
fn unnumbered(path: &str) -> String {
    let parts = path.split('/').map(|part| {
        let visit = |rest: &str| rest.parse::<u64>().is_ok();
        if part.strip_prefix("browse-cover-").is_some_and(visit) {
            return "browse-cover-n".to_owned();
        }
        match part.split_once('-') {
            Some(("browse", rest)) if visit(rest) => "browse-n".to_owned(),
            Some((first, rest)) if visit(first) => format!("n-{rest}"),
            _ => part.to_owned(),
        }
    });
    parts.collect::<Vec<_>>().join("/")
}

pub(super) fn same(first: &[String], last: &[String]) -> Verdict {
    let [a, b]: [HashSet<_>; 2] = [first, last].map(|p| p.iter().collect());
    let gone: Vec<_> = first.iter().filter(|e| !b.contains(e)).take(3).collect();
    let new: Vec<_> = last.iter().filter(|e| !a.contains(e)).take(3).collect();
    if gone.is_empty() && new.is_empty() {
        return Ok(());
    }
    broken("the way back", format!("gone {gone:#?}, new {new:#?}"))
}

/// Whether a dialog, a menu or a panel of the bar keeps the shortcuts away.
pub(super) fn blocked(s: &State) -> bool {
    menus::visible(s) || crate::controls::busy(s)
}

/// Up next is on its way in every one of these frames, and none may break the
/// rule. The same frame with one edge out of line does.
#[test]
fn one_jump_of_up_next_is_found() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-home", true).unwrap();
    s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    s.settings.queue_open = false;
    s.settings.nowplaying_side_open = false;
    let size = (1280., 800.);
    let mut rt = crate::shell::app(s).headless_runtime(size, rune::Env::new(true, 1.));
    crate::probe::switches::rest(&mut rt);
    rt.update(|s, _| s.toggle_queue());
    let mut was = None;
    let mut seen = 0;
    for _ in 0..12 {
        rt.step_headless(FRAME);
        let mut now = Look::new(&rt, size);
        if let Some(was) = &was {
            jumps(&now, was).unwrap();
            let at = now.items.iter().position(|e| e.is("queue-ground")).unwrap();
            let most = now.most();
            // The left edge has the shortest way, and the least room.
            assert!(most[0] < 90., "{most:?}");
            for (edge, most) in most.into_iter().enumerate() {
                let is = now.items[at].e.rect[edge];
                for by in [2.1 * most, -2.1 * most] {
                    now.items[at].e.rect[edge] = is + by;
                    assert!(jumps(&now, was).is_err(), "{edge} by {by}");
                }
                now.items[at].e.rect[edge] = is;
            }
            seen += 1;
        }
        was = now.find("queue-ground").is_some().then_some(now);
    }
    assert!(seen > 6);
}
