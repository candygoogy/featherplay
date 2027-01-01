//! Check 6: cost of keeping the library mounted and hidden under the song
//! during 10 seconds of playback (Home, a long playlist and Settings).
use std::time::Duration;

use featherplay_controller::controller::{PlayerState, QueueInfo, UiEvent, playing_from};
use featherplay_store::ReduceMotion;
use rune::{Env, Key, KeyEvent, Mods, WheelEvent, a11y::Action, tooling::HeadlessScopeGuard};

use super::super::switches;
use super::{STEP, attach_demo_track, counting_window, library_nodes, play_ten_seconds, settle};
use crate::{Page, art, scene, shell};

const START_MS: u64 = 22_000;

fn measure_covered(
    start_page: &str,
    expected_library: Page,
    label: &str,
    expect_library_art: bool,
) {
    let _scope = HeadlessScopeGuard::enter();
    let mut state = super::super::start(start_page, true).unwrap();
    state.settings.reduce_motion = ReduceMotion::Off;
    state.settings.queue_open = false;
    state.settings.nowplaying_side_open = false;
    if state.current().is_none() {
        attach_demo_track(&mut state, START_MS);
    } else if let Some(p) = state.player.as_mut() {
        p.playing = false;
    }

    let mut rt = counting_window(state, (1280., 800.), true, 1.);
    assert_eq!(rt.state.page, expected_library);

    let (nodes, covers) = library_nodes(&rt);
    assert!(
        nodes > 0 && (covers > 0 || !expect_library_art),
        "{label}: {covers} covers"
    );

    // Raise the song over the library and settle until fully covered. Only
    // the press and what comes of it build the page.
    let builds = |rt: &rune::Runtime<crate::State>| rt.state.scene.builds.get();
    let before = builds(&rt);
    switches::Popup::press(&mut rt, "bar-cover", false);
    let mut frames = 0;
    while frames == 0 || rt.state.scene.moving() {
        assert!(frames < 180, "{label}: the song did not settle");
        rt.frame(STEP);
        frames += 1;
    }
    let opening = builds(&rt) - before;
    settle(&mut rt);
    let before = builds(&rt);
    let commits = rt.stats.commits;
    for width in 1..=20 {
        rt.set_viewport((1280. + width as f32, 800. - width as f32), 1.);
        rt.frame(STEP);
        // Include any second pass requested while measuring the song.
        rt.frame(0.);
    }
    let resizing = rt.stats.commits - commits;
    let resized = builds(&rt) - before;
    rt.set_viewport((1280., 800.), 1.);
    settle(&mut rt);
    assert!(
        frames > 20,
        "{label}: the song did not rise: {frames} frames"
    );
    assert!(
        opening <= 3,
        "{label}: {opening} builds while the song opened"
    );
    assert_eq!(resized, 0, "{label}: built while resizing under the song");
    assert_eq!(resizing, 20, "{label}: expected one commit per resize");
    assert_eq!(rt.state.page, Page::NowPlaying);
    assert_eq!(rt.state.library(), expected_library);
    assert_eq!(rt.state.scene.place(), scene::Place::Whole);
    let lib_el = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("library-layer"))
        .expect("library-layer left the tree");
    assert_eq!(lib_el.rect[2], 0., "{label}: library-layer is not hidden");
    let core = rt.core();
    let mut under = core
        .tree
        .nodes
        .iter()
        .zip(&core.paint.drawn)
        .filter(|(n, _)| {
            n.path
                .as_str()
                .split('/')
                .any(|part| part == "library-view")
        });
    assert!(
        under.all(|(_, drawn)| *drawn == [0.; 4]),
        "{label}: the covered library is worked out in every frame"
    );

    let library = |rt: &rune::Runtime<crate::State>| {
        let memo = &rt.core().commit.memo.entries;
        memo.get("library-view").map(|entry| entry.built.id)
    };
    let kept = library(&rt);
    assert!(
        kept.is_some(),
        "{label}: the library is not kept once covered"
    );
    play_ten_seconds(&mut rt, START_MS, label, |rt| {
        assert!(
            library(rt) == kept,
            "{label}: the library was built while covered"
        );
    });
    assert!(library_nodes(&rt).0 > 0, "{label}: the library is gone");
}

#[test]
fn home_under_the_song() {
    measure_covered("still-home", Page::Home, "home", true);
}

#[test]
fn long_playlist_under_the_song() {
    measure_covered("long-playlist", Page::List, "long_playlist", true);
    prove_covered_library_unreachable();
}

/// Prove nothing inside the 0 x 0 clipped, inert, `a11y_hidden` covered library
/// can be reached by keyboard, pointer, wheel, tooltips, or assistive tech,
/// that late covers and a playing row's mark neither wake nor draw at rest, and
/// that going back restores scroll and focus exactly.
fn prove_covered_library_unreachable() {
    let _scope = HeadlessScopeGuard::enter();
    let covers = art::Held::new();
    let mut state = super::super::start("long-playlist", true).unwrap();
    state.settings.reduce_motion = ReduceMotion::Off;
    state.settings.queue_open = false;
    state.settings.nowplaying_side_open = false;
    state.settings.sidebar_collapsed = false;
    attach_demo_track(&mut state, START_MS);

    let mut rt = shell::app(state).headless_runtime((1280., 800.), Env::new(true, 1.));
    rt.check_live_only(false);
    rt.set_paint_keep_copies(true);
    rt.frame(0.);
    for _ in 0..6 {
        rt.frame(STEP);
    }
    assert!(!art::perf_ready(&rt.state), "held covers did not stay held");

    let list_key = scene::list(&rt.state);
    let list_pt = rt.find(&list_key).expect("playlist scroll list");
    rt.wheel_event(WheelEvent::new(0., -180.).at(list_pt.0, list_pt.1));
    for _ in 0..24 {
        rt.frame(STEP);
    }
    let scroll_before = rt.scroll_offset_f64(&list_key).expect("scroll offset").1;
    assert!(scroll_before > 80., "playlist did not scroll");

    let focus_key = rt
        .elements()
        .into_iter()
        .find(|e| {
            e.focusable
                && e.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("browse-track-0-"))
                && e.visible[3] == e.rect[3]
                && e.rect[1] > 180.
                && e.rect[1] < 560.
        })
        .and_then(|e| e.key)
        .expect("visible focusable playlist row");
    let fk = focus_key.clone();
    rt.update(move |_, tx| tx.focus(&fk, true));
    for _ in 0..3 {
        rt.frame(STEP);
    }
    let focus_now = |rt: &rune::Runtime<crate::State>| {
        rt.elements()
            .into_iter()
            .find(|e| e.focused)
            .and_then(|e| Some((e.key?, e.focus_visible)))
    };
    assert_eq!(focus_now(&rt), Some((focus_key.clone(), true)));

    let sidebar_pt = rt.find("sidebar").expect("sidebar button");
    let home_pt = rt.find("home").expect("home button");
    let row_pt = rt.find(&focus_key).expect("focused row");
    // The same row where the song's own cover, which goes back, won't lie over it.
    let index = focus_key.rsplit('-').next().unwrap();
    let pick = format!("playlist-pick-{index}");
    let rows = rt.elements();
    let row = rows.iter().find(|e| e.key.as_deref() == Some(&pick));
    let [x, y, w, h] = row.expect("the row itself").rect;
    let beside_pt = (x + w * 0.6, y + h * 0.5);
    rt.pointer_move(beside_pt.0, beside_pt.1);
    rt.frame(STEP);
    let hovered = rt.core().pointer.hovered.as_ref();
    assert!(
        hovered.is_some_and(|p| p.as_str().contains(&pick)),
        "nothing to press there while uncovered: {hovered:?}"
    );

    // Uncovered baseline: tooltip, a11y nodes, and playing row's 30 Hz mark.
    rt.pointer_move(sidebar_pt.0, sidebar_pt.1);
    rt.frame(STEP);
    let delay = rt.core().help_delay;
    rt.frame(delay + 0.5);
    rt.frame(0.5);
    assert!(
        rt.help_tooltip().is_some_and(|(t, _)| t.contains("Ctrl+B")),
        "expected Ctrl+B tooltip while uncovered, got {:?}",
        rt.help_tooltip()
    );
    rt.pointer_leave();
    rt.frame(STEP);

    let has_a11y = |rt: &rune::Runtime<crate::State>, key: &str| {
        rt.accessibility_tree()
            .nodes
            .iter()
            .any(|(_, n)| n.author_id() == Some(key))
    };
    assert!(has_a11y(&rt, "sidebar") && has_a11y(&rt, "home") && has_a11y(&rt, &focus_key));

    // Cover the library (keeping keyboard focus-visible state) and wait until
    // the opening rests.
    rt.update(|s, _| s.navigate(Page::NowPlaying));
    for _ in 0..50 {
        rt.frame(STEP);
        if !rt.state.scene.moving() {
            break;
        }
    }
    for _ in 0..4 {
        rt.frame(STEP);
    }
    assert_eq!(rt.state.page, Page::NowPlaying);
    assert_eq!(rt.state.scene.place(), scene::Place::Whole);
    let lib_el = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("library-layer"))
        .expect("library-layer left the tree");
    assert_eq!([lib_el.rect[2], lib_el.rect[3]], [0., 0.]);

    // 1. Accessibility tree and action.
    for key in [
        "sidebar",
        "home",
        "history",
        focus_key.as_str(),
        list_key.as_str(),
    ] {
        assert!(!has_a11y(&rt, key), "covered {key:?} leaked into a11y tree");
    }
    assert!(!rt.accessibility_action("home", Action::Click, None));
    assert_eq!(rt.state.page, Page::NowPlaying);

    // 2. Tab, Shift+Tab, and arrow keys never enter library-layer.
    let send_key = |rt: &mut rune::Runtime<crate::State>, ev: KeyEvent, what: &str| {
        rt.key(ev.clone());
        rt.key_up(ev);
        rt.frame(STEP);
        for e in rt.elements().into_iter().filter(|e| e.focused) {
            assert!(
                !e.path.split('/').any(|p| p == "library-layer"),
                "{what}: focus entered covered library at {}",
                e.path
            );
            assert!(!e.inert && e.rect[2] > 0. && e.rect[3] > 0.);
        }
        assert_eq!(rt.state.page, Page::NowPlaying, "{what}: left NowPlaying");
    };
    for _ in 0..30 {
        send_key(&mut rt, Key::Tab.into(), "Tab");
    }
    for _ in 0..10 {
        send_key(
            &mut rt,
            KeyEvent {
                key: Key::Tab,
                mods: Mods::SHIFT,
            },
            "Shift+Tab",
        );
    }
    for key in [Key::Up, Key::Down, Key::Left, Key::Right] {
        for _ in 0..4 {
            send_key(&mut rt, key.clone().into(), "Arrow");
        }
    }

    // 3. Pointer clicks, hover, and wheel never reach library controls or scroll.
    let hovered_in_library = |rt: &rune::Runtime<crate::State>| {
        rt.core()
            .pointer
            .hovered
            .as_ref()
            .is_some_and(|p| p.as_str().split('/').any(|seg| seg == "library-layer"))
    };
    for (label, (x, y)) in [
        ("home", home_pt),
        ("row", beside_pt),
        ("list", list_pt),
        ("origin", (0., 0.)),
        ("corner", (1., 1.)),
    ] {
        rt.pointer_move(x, y);
        rt.frame(STEP);
        assert!(!hovered_in_library(&rt), "{label}: hovered covered library");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(STEP);
        assert_eq!(rt.state.page, Page::NowPlaying, "{label}: click left song");
        assert!(!rt.state.settings.sidebar_collapsed);
        rt.wheel_event(WheelEvent::new(0., -240.).at(x, y));
        for _ in 0..6 {
            rt.frame(STEP);
        }
        assert_eq!(
            rt.scroll_offset_f64(&list_key).unwrap().1,
            scroll_before,
            "{label}: wheel moved covered library scroll"
        );
    }

    // 4. Tooltips on covered library controls never show.
    for (label, (x, y)) in [
        ("sidebar", sidebar_pt),
        ("row", row_pt),
        ("origin", (0., 0.)),
    ] {
        rt.pointer_move(x, y);
        rt.frame(STEP);
        rt.frame(delay + 0.5);
        rt.frame(0.5);
        assert!(!hovered_in_library(&rt), "{label}: hovered covered library");
        assert!(
            rt.help_tooltip().is_none_or(|(t, _)| !t.contains("Ctrl+B")),
            "{label}: covered tooltip showed: {:?}",
            rt.help_tooltip()
        );
    }
    rt.pointer_leave();
    rt.frame(STEP);

    // 5. Late cover arrival neither rebuilds the library nor wakes/draws at rest.
    for _ in 0..6 {
        rt.frame(0.1);
    }
    assert_eq!(rt.wake_deadline(), None, "covered library left a wake");
    let builds_before = rt.state.scene.builds.get();
    covers.land(&rt.state);
    rt.frame(STEP);
    for _ in 0..10 {
        rt.frame(0.1);
    }
    assert!(art::perf_ready(&rt.state), "late covers did not land");
    assert_eq!(rt.state.scene.builds.get(), builds_before);
    assert_eq!(rt.wake_deadline(), None, "late cover left a wake");
    for _ in 0..6 {
        assert!(!rt.frame(STEP), "late cover drew at rest");
    }

    // 6. Going back restores scroll, focus, and a11y exactly.
    rt.key(Key::Escape.into());
    rt.key_up(Key::Escape.into());
    for _ in 0..50 {
        rt.frame(STEP);
        if !rt.state.scene.moving() {
            break;
        }
    }
    for _ in 0..4 {
        rt.frame(STEP);
    }
    assert_eq!(rt.state.page, Page::List);
    assert_eq!(rt.scroll_offset_f64(&list_key).unwrap().1, scroll_before);
    assert_eq!(focus_now(&rt), Some((focus_key.clone(), true)));
    assert!(has_a11y(&rt, "sidebar") && has_a11y(&rt, "home") && has_a11y(&rt, &focus_key));

    // 7. The playing row's bars (`crate::playing`, on History) move for two seconds
    // at 30 Hz, stop waking and drawing while covered, and cost nothing once they
    // rest (`audible: false` isolates them from the 1 s clock).
    let mut hist = super::super::start("history", true).unwrap();
    super::super::wait(&mut hist, crate::home::perf_ready).unwrap();
    hist.settings.reduce_motion = ReduceMotion::Off;
    hist.settings.queue_open = false;
    hist.settings.nowplaying_side_open = false;
    let mut track = (0..16)
        .find_map(|g| crate::home::history_song(&hist, g, 0).map(|(_, t)| t.clone()))
        .expect("history row 0");
    track.duration = Some(Duration::from_secs(240));
    let q = [track.clone()];
    hist.event(UiEvent::Player(Box::new(PlayerState {
        format: None,
        current: Some(track),
        upcoming: Default::default(),
        playing: true,
        audible: false,
        loading: false,
        position: Duration::from_millis(START_MS),
        shuffle: false,
        repeat: Default::default(),
        radio: false,
        volume: 0.7,
        volume_asked: 0,
        queue: QueueInfo {
            playing_from: playing_from(&q, 0, false),
            ..Default::default()
        },
        speed: 1.,
        crossfade: None,
    })));
    let mut hrt = shell::app(hist).headless_runtime((1280., 800.), Env::new(true, 1.));
    hrt.check_live_only(false);
    hrt.set_paint_keep_copies(true);
    hrt.frame(0.);
    for _ in 0..6 {
        hrt.frame(STEP);
    }
    assert!(
        hrt.next_wake()
            .is_some_and(|d| d <= Duration::from_millis(50)),
        "the bars of the playing row did not move: {:?}",
        hrt.next_wake()
    );
    switches::Popup::press(&mut hrt, "bar-cover", false);
    for _ in 0..50 {
        hrt.frame(STEP);
        if !hrt.state.scene.moving() {
            break;
        }
    }
    for _ in 0..6 {
        hrt.frame(0.1);
    }
    assert_eq!(
        hrt.wake_deadline(),
        None,
        "the bars kept waking while covered"
    );
    for _ in 0..6 {
        assert!(!hrt.frame(STEP), "the bars kept drawing while covered");
    }
    hrt.key(Key::Escape.into());
    hrt.key_up(Key::Escape.into());
    for _ in 0..50 {
        hrt.frame(STEP);
        if !hrt.state.scene.moving() {
            break;
        }
    }
    for _ in 0..4 {
        hrt.frame(STEP);
    }
    assert_eq!(hrt.state.page, Page::History);
    for _ in 0..20 {
        hrt.frame(0.1);
    }
    assert_eq!(hrt.wake_deadline(), None, "the bars wake at rest");
    for _ in 0..6 {
        assert!(!hrt.frame(STEP), "the bars draw at rest");
    }
}

#[test]
fn settings_under_the_song() {
    measure_covered("still-settings", Page::Settings, "settings", false);
}

mod alloc_probe {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    struct CountingAlloc;

    static ACTIVE: AtomicBool = AtomicBool::new(false);
    static COUNT: AtomicU64 = AtomicU64::new(0);
    static BYTES: AtomicU64 = AtomicU64::new(0);

    thread_local! {
        static OWNED: Cell<bool> = const { Cell::new(false) };
    }

    #[inline]
    fn record(size: usize) {
        if ACTIVE.load(Ordering::Relaxed) && OWNED.try_with(Cell::get).unwrap_or(false) {
            COUNT.fetch_add(1, Ordering::Relaxed);
            BYTES.fetch_add(size as u64, Ordering::Relaxed);
        }
    }

    // SAFETY: delegates every allocation call directly to `std::alloc::System`.
    unsafe impl GlobalAlloc for CountingAlloc {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            record(layout.size());
            // SAFETY: forwarding unchanged layout to System allocator.
            unsafe { System.alloc(layout) }
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            // SAFETY: forwarding unchanged pointer and layout to System allocator.
            unsafe { System.dealloc(ptr, layout) }
        }
        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            record(layout.size());
            // SAFETY: forwarding unchanged layout to System allocator.
            unsafe { System.alloc_zeroed(layout) }
        }
        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            record(new_size);
            // SAFETY: forwarding unchanged arguments to System allocator.
            unsafe { System.realloc(ptr, layout, new_size) }
        }
    }

    #[global_allocator]
    static ALLOC: CountingAlloc = CountingAlloc;

    pub(super) fn measure<R>(f: impl FnOnce() -> R) -> (R, u64, u64) {
        COUNT.store(0, Ordering::Relaxed);
        BYTES.store(0, Ordering::Relaxed);
        OWNED.with(|c| c.set(true));
        ACTIVE.store(true, Ordering::Relaxed);
        let out = f();
        ACTIVE.store(false, Ordering::Relaxed);
        OWNED.with(|c| c.set(false));
        (
            out,
            COUNT.load(Ordering::Relaxed),
            BYTES.load(Ordering::Relaxed),
        )
    }
}

/// First song opening must not trigger the ~20k-allocation width-0 text
/// shaping spike when the library is covered for the first time.
#[test]
fn first_song_opening_allocations() {
    const MAX_ALLOCS: u64 = 6_000;
    let _scope = HeadlessScopeGuard::enter();
    for size in [(1100., 760.), (2560., 1440.)] {
        let mut state = super::super::start("still-home", true).unwrap();
        state.settings.reduce_motion = ReduceMotion::Off;
        state.settings.queue_open = false;
        state.settings.nowplaying_side_open = false;
        state.settings.sidebar_collapsed = false;
        if let Some(p) = state.player.as_mut() {
            p.playing = false;
        }
        let mut rt = counting_window(state, size, true, 1.);

        switches::Popup::press(&mut rt, "bar-cover", false);
        let mut max_allocs = 0u64;
        let mut frame = 0usize;
        while frame == 0 || rt.state.scene.moving() || frame < 42 {
            let (_, allocs, _) = alloc_probe::measure(|| rt.frame(STEP));
            max_allocs = max_allocs.max(allocs);
            frame += 1;
            if !rt.state.scene.moving() && frame >= 42 {
                break;
            }
        }
        let lib_el = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("library-layer"))
            .expect("library-layer left the tree");
        assert_eq!(lib_el.rect[2], 0., "{size:?}: library-layer is not covered");
        assert!(
            max_allocs <= MAX_ALLOCS,
            "{size:?}: first song opening peaked at {max_allocs} allocs (limit {MAX_ALLOCS})"
        );
    }
}
