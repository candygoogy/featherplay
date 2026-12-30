//! A page ends at the panel of Up next, including its shelves.
use featherplay_store::CardSize;
use rune::{Env, Runtime, tooling::HeadlessScopeGuard};

use super::switches::{PAGES, visit};
use crate::scene::PANEL;
use crate::{Page, State, shell};

const SIZE: (f32, f32) = (1100., 760.);
const LINE: f32 = SIZE.0 - PANEL;

fn window(page: &str) -> Runtime<State> {
    let mut s = super::start(page, true).unwrap();
    s.settings.queue_open = true;
    let mut rt = shell::app(s).headless_runtime(SIZE, Env::new(true, 1.));
    rt.set_system_reduced_motion(true);
    rt.frame(0.);
    rt
}

/// The right edges of the page's controls, those in Home's shelves apart. A
/// shelf of another page is moved sideways, so that its own edge counts.
fn ends(rt: &Runtime<State>) -> [Vec<(f32, String)>; 2] {
    let mut out = [Vec::new(), Vec::new()];
    for e in rt.elements() {
        let page = e.path.split('/').any(|part| part == "page-content");
        let home = e.path.contains("/home-shelves/");
        let strip = !home && e.path.contains("/shelf-");
        let counts = if strip {
            let own = e.path.rsplit('/').next();
            own.is_some_and(|part| part.starts_with("shelf-"))
        } else {
            const HANDS: [&str; 7] = [
                "button", "switch", "slider", "link", "textbox", "combobox", "listitem",
            ];
            HANDS.contains(&e.role)
        };
        if page && counts && !e.exiting {
            // Only the visible part of a moving card belongs to the page.
            // Its window and all fixed controls must still fit in full.
            let rect = if e.path.contains("/shelf-window/") {
                if e.visible[2] == 0. {
                    continue;
                }
                e.visible
            } else {
                e.rect
            };
            out[usize::from(home)].push((rect[0] + rect[2], e.path));
        }
    }
    out
}

#[test]
fn nothing_stays_out_of_reach_behind_up_next() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window("still-home");
    let mut hidden = Vec::new();
    for page in PAGES.into_iter().filter(|page| !page.is_stage()) {
        visit(&mut rt, page);
        let [fixed, shelves] = ends(&rt);
        // Without an account its page has only words.
        let empty = fixed.is_empty() && shelves.is_empty();
        assert!(!empty || page == Page::Account, "{page:?} is empty");
        hidden.extend(
            fixed
                .into_iter()
                .chain(shelves)
                .filter(|(right, _)| *right > LINE),
        );
    }
    assert!(hidden.is_empty(), "behind the panel: {hidden:#?}");

    visit(&mut rt, Page::Home);
    let [_, shelf] = ends(&rt);
    assert!(
        !shelf.is_empty() && shelf.iter().all(|(right, _)| *right <= LINE),
        "a shelf ran under the panel"
    );
    // The arrow goes on until the last cover stands beside the panel.
    for _ in 0..20 {
        let next = rt.state.tr("Scroll right");
        let more = rt.elements().iter().any(|e| {
            e.path.contains("/shelf-0/") && e.label.as_ref() == Some(&next) && !e.disabled
        });
        if !more {
            break;
        }
        rt.click_by_role_in("shelf-0", "button", &next);
        rt.frame(0.5);
    }
    let songs = rt.state.home.shelves()[0].items.len();
    let last = format!("home-card-0-{}", songs - 1);
    let [x, _, w, _] = rt.presented(&last).expect("no last cover").0;
    assert!(w > 0. && x + w <= LINE, "the last cover ends at {}", x + w);
    // A press there is for it. The driver refuses one that is covered.
    rt.click(&last);
}

/// Its covers wrap, so it is laid out again when the panel comes and goes.
#[test]
fn a_page_of_covers_keeps_its_first_one_in_sight() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = super::start("still-library", true).unwrap();
    s.settings.queue_open = false;
    s.settings.card_size = CardSize::Large;
    let mut rt = shell::app(s).headless_runtime((1100., 460.), Env::new(true, 1.));
    rt.set_system_reduced_motion(true);
    rt.frame(0.);
    visit(&mut rt, Page::Library);
    // In a window this narrow the kinds are behind one name.
    rt.click("library-kinds");
    rt.frame(0.);
    rt.click("library-albums");
    crate::probe::wait(&mut rt.state, crate::browse::perf_ready).unwrap();
    rt.update(|_, _| {});
    rt.frame(0.);
    let list = crate::scene::list(&rt.state);
    rt.update(move |_, tx| tx.scroll_to_instant(&list, 0., 330.));
    rt.frame(0.1);
    rt.frame(0.1);
    // The first cover that begins below the window's own bar.
    let covers = |rt: &Runtime<State>| -> Vec<(String, f32)> {
        let top = crate::chrome::HEIGHT;
        let cover = |path: &str| {
            let inside = path.split_once("/library-grid-Albums/");
            inside.is_some_and(|(_, rest)| !rest.contains('/'))
        };
        let all = rt.elements().into_iter();
        all.filter(|e| cover(&e.path) && e.rect[1] >= top)
            .map(|e| (e.path, e.rect[1]))
            .collect()
    };
    for what in ["opened", "closed"] {
        let (first, before) = covers(&rt).remove(0);
        rt.update(|s, _| s.toggle_queue());
        for _ in 0..4 {
            rt.frame(0.1);
        }
        let now = covers(&rt);
        let at = now.iter().find(|(key, _)| *key == first);
        assert!(
            at.is_some_and(|(_, y)| (y - before).abs() < 1.),
            "{what}: {first} was at {before}, now {now:?}"
        );
    }
}
