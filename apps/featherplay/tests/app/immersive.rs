//! Immersive mode, from the lyrics menu or the header's modes menu: the window goes full
//! screen with the song and its lyrics, in Regular Fullscreen (the cover and every line) or
//! Karaoke (one line at a time, centred, no cover). Escape closes the modes menu first, then
//! leaves immersive mode, then Now playing; leaving the lyrics ends it, a song without lyrics
//! doesn't, and going to the tray does. The controls hide after three seconds, not while a
//! menu is open, and come back when the pointer moves or presses. On the offscreen platform
//! with the demo fixtures; no window is shown.

use std::time::Duration;

use featherplay::close;
use featherplay::lyrics::{self, SnapshotLyrics};
use featherplay::offscreen;
use featherplay::snapshot::Scene;
use featherplay::ui::{
    Frame, Immersive, ImmersiveMenu, ImmersiveMode, LyricPart, LyricWord, LyricWordLine,
    LyricsData, LyricsMenu, LyricsState, Nav, NowPlayingData, PageKind, SettingsData, Theme,
};
use i_slint_core::accessibility::{AccessibilityAction, AccessibleStringProperty};
use i_slint_core::items::AccessibleRole;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model, ModelRc, VecModel};

use crate::lyrics_view::{advance_ms, diff_pixels};
use crate::support;
use crate::support::{frame, label};

/// Now playing's full lyrics view on the demo set's first song.
fn scene() -> Scene {
    scene_at(1280, 800)
}

/// The same in a window `width` by `height`.
fn scene_at(width: u32, height: u32) -> Scene {
    // SAFETY: set before anything reads it, on the test's only thread so far (nextest runs
    // each test in its own process).
    unsafe { std::env::set_var("FEATHERPLAY_FIXTURES", "demo") };
    let scene = Scene::new(width, height, true, false).expect("scene");
    scene.play(false).expect("player");
    scene.open("now-playing").expect("now playing");
    scene.settle();
    scene.ui.global::<LyricsData>().invoke_toggle_view();
    scene.settle();
    assert!(
        scene.ui.global::<LyricsData>().get_showing(),
        "the full view didn't open"
    );
    // The ⋯ is made as a frame is.
    scene.ui.window().take_snapshot().expect("frame");
    scene
}

/// A press on the lyrics menu's ⋯, as a click makes it.
fn open_menu(scene: &Scene) {
    let more = label::shown_where(scene, |item, l| {
        l == "Lyrics menu" && item.accessible_role() == AccessibleRole::Button
    });
    assert_eq!(more.len(), 1, "the ⋯ isn't on screen");
    more[0].accessible_action(&AccessibilityAction::Default);
    scene.settle();
    assert!(
        scene.ui.global::<LyricsMenu>().get_open(),
        "the menu didn't open"
    );
}

/// A press on the header's immersive button, opening the modes menu.
fn open_modes(scene: &Scene) {
    let button = label::shown_where(scene, |item, l| {
        (l == "Immersive mode" || l == "Immersive: Regular Fullscreen" || l == "Immersive: Karaoke")
            && item.accessible_role() == AccessibleRole::Button
    });
    assert_eq!(
        button.len(),
        1,
        "the header's immersive button isn't on screen"
    );
    button[0].accessible_action(&AccessibilityAction::Default);
    scene.settle();
    assert!(
        scene.ui.global::<ImmersiveMenu>().get_open(),
        "the modes menu didn't open"
    );
}

/// A press on the shown button labelled `name`.
fn press(scene: &Scene, name: &str) {
    let found = label::shown_where(scene, |item, l| {
        l == name && item.accessible_role() == AccessibleRole::Button
    });
    assert_eq!(
        found.len(),
        1,
        "{} visible buttons say {name:?}",
        found.len()
    );
    found[0].accessible_action(&AccessibilityAction::Default);
    scene.settle();
}

fn key(scene: &Scene, key: Key) {
    let w = scene.ui.window();
    w.dispatch_event(WindowEvent::KeyPressed { text: key.into() });
    w.dispatch_event(WindowEvent::KeyReleased { text: key.into() });
    scene.settle();
}

fn escape(scene: &Scene) {
    key(scene, Key::Escape);
}

/// Immersive mode from the lyrics menu, by a click on its row.
fn enter(scene: &Scene) {
    open_menu(scene);
    // The menu's row: the header's button by the same name is under the menu, first.
    let row = *label::rects(scene, "Immersive mode")
        .last()
        .expect("the menu's row");
    support::click(scene, LogicalPosition::new(row.center().x, row.center().y));
    scene.settle();
    assert!(
        !scene.ui.global::<LyricsMenu>().get_open(),
        "the menu stayed open"
    );
    assert!(
        scene.ui.global::<Immersive>().get_active(),
        "immersive mode didn't start"
    );
    assert!(
        scene.ui.window().is_fullscreen(),
        "the window isn't full screen"
    );
}

/// Karaoke from the header's modes menu.
fn enter_karaoke(scene: &Scene) {
    open_modes(scene);
    press(scene, "Karaoke");
    assert!(
        scene.ui.global::<Immersive>().get_active(),
        "karaoke didn't start immersive mode"
    );
    assert_eq!(
        scene.ui.global::<Immersive>().get_mode(),
        ImmersiveMode::Karaoke
    );
}

/// A scene that draws frames on the offscreen platform, for the tests that step motion.
fn moving_scene() -> Scene {
    // SAFETY: as in `scene_at`.
    unsafe { std::env::set_var("FEATHERPLAY_FIXTURES", "demo") };
    let scene = Scene::new(1280, 800, false, true).expect("scene");
    scene.play(false).expect("player");
    scene.open("now-playing").expect("now playing");
    scene.settle();
    scene.ui.global::<LyricsData>().invoke_toggle_view();
    scene.settle();
    assert!(
        scene.ui.global::<LyricsData>().get_showing(),
        "the full view didn't open"
    );
    scene.ui.show().expect("show");
    scene.ui.window().take_snapshot().expect("frame");
    scene
}

fn controls(scene: &Scene) -> bool {
    scene.ui.global::<Immersive>().get_controls()
}

/// Whether the shown choice row `name` carries the check.
fn checked(scene: &Scene, name: &str) -> bool {
    let row = label::shown_where(scene, |item, l| {
        l == name && item.accessible_role() == AccessibleRole::Button
    })
    .into_iter()
    .next()
    .unwrap_or_else(|| panic!("no row {name:?}"));
    row.accessible_string_property(AccessibleStringProperty::Checked)
        .is_some_and(|c| c == "true")
}

/// The line being sung, found among the fixture's lines.
fn sung_line(scene: &Scene) -> usize {
    let data = scene.ui.global::<LyricsData>();
    let lines = data.get_lines();
    let from = data.get_current().max(0) as usize;
    (from..lines.row_count())
        .chain(0..from)
        .find(|&i| !lines.row_data(i).unwrap_or_default().is_empty())
        .expect("no sung line")
}

/// The shown lyric lines (their accessible rows), at rest.
fn visible_lines(scene: &Scene) -> Vec<label::LogicalRect> {
    let lines: Vec<String> = scene
        .ui
        .global::<LyricsData>()
        .get_lines()
        .iter()
        .filter(|l| !l.is_empty())
        .map(|l| l.to_string())
        .collect();
    label::shown_where(scene, |item, l| {
        item.accessible_role() == AccessibleRole::Button
            && lines
                .iter()
                .any(|line| l == line || l.starts_with(&format!("{line}. ")))
    })
    .iter()
    .map(label::rect)
    .collect()
}

/// The stage in physical pixels, for comparing frames.
fn stage_area(scene: &Scene) -> (u32, u32, u32, u32) {
    let s = scene.ui.global::<NowPlayingData>().get_stage_box();
    let k = scene.ui.window().scale_factor();
    (
        (s.x * k) as u32,
        (s.y * k) as u32,
        ((s.x + s.lw) * k) as u32,
        ((s.y + s.lh) * k) as u32,
    )
}

#[test]
fn escape_leaves_immersive_mode_first_and_now_playing_next() {
    let scene = scene();
    enter(&scene);
    escape(&scene);
    assert!(!scene.ui.global::<Immersive>().get_active());
    assert!(
        !scene.ui.window().is_fullscreen(),
        "the window stayed full screen"
    );
    assert_eq!(scene.ui.global::<Nav>().get_page(), PageKind::NowPlaying);
    escape(&scene);
    assert_ne!(scene.ui.global::<Nav>().get_page(), PageKind::NowPlaying);
}

#[test]
fn the_controls_hide_and_come_back_and_leaving_the_lyrics_ends_it() {
    let scene = scene();
    offscreen::freeze_clock();
    enter(&scene);
    let middle = LogicalPosition::new(640.0, 400.0);
    let wait = |ms: u64| {
        offscreen::advance(Duration::from_millis(ms));
        scene.settle();
    };

    // Three seconds after entering, the controls go; a move brings them back for three more.
    assert!(controls(&scene));
    wait(2_900);
    assert!(controls(&scene), "the controls went before three seconds");
    wait(200);
    assert!(!controls(&scene), "the controls stayed");
    assert!(
        !label::shows(&scene, "Back"),
        "Back shows without the controls"
    );
    support::point(&scene, middle);
    scene.settle();
    assert!(controls(&scene), "a move didn't bring the controls back");
    assert!(label::shows(&scene, "Back"));

    // A press with no move brings them back too (as the press ends), and does nothing else.
    wait(3_100);
    assert!(!controls(&scene));
    let w = scene.ui.window();
    w.dispatch_event(WindowEvent::PointerPressed {
        position: middle,
        button: PointerEventButton::Left,
    });
    w.dispatch_event(WindowEvent::PointerReleased {
        position: middle,
        button: PointerEventButton::Left,
    });
    scene.settle();
    assert!(controls(&scene), "a press didn't bring the controls back");
    assert!(scene.ui.global::<Immersive>().get_active());

    // A menu open keeps them, however long it stays.
    open_menu(&scene);
    wait(10_000);
    assert!(controls(&scene), "the controls went under the menu");
    escape(&scene);
    assert!(!scene.ui.global::<LyricsMenu>().get_open());
    assert!(
        scene.ui.global::<Immersive>().get_active(),
        "closing the menu left immersive mode"
    );

    // Leaving the lyrics for the cover ends it.
    scene.ui.global::<LyricsData>().invoke_toggle_view();
    scene.settle();
    assert!(!scene.ui.global::<Immersive>().get_active());
    assert!(!scene.ui.window().is_fullscreen());
}

#[test]
fn a_song_without_lyrics_keeps_it_and_going_to_the_tray_ends_it() {
    let scene = scene();
    enter(&scene);

    // The song has none: the cover shows, still full screen.
    lyrics::show_for_snapshot(&scene.ctx, SnapshotLyrics::None);
    scene.settle();
    assert!(!scene.ui.global::<LyricsData>().get_showing());
    assert!(
        scene.ui.global::<Immersive>().get_active(),
        "no lyrics ended immersive mode"
    );
    assert!(scene.ui.window().is_fullscreen());
    assert_eq!(
        scene.ui.global::<Immersive>().get_mode(),
        ImmersiveMode::Regular,
        "karaoke stayed on a song without lyrics"
    );
    // The header keeps its way out, through the modes menu, and it works.
    open_modes(&scene);
    press(&scene, "Exit immersive mode");
    assert!(
        !scene.ui.global::<Immersive>().get_active(),
        "the menu's exit didn't end it"
    );
    assert!(!scene.ui.window().is_fullscreen());
    // Back in, for the tray's case.
    scene.ui.global::<Immersive>().invoke_toggle();
    scene.settle();
    assert!(scene.ui.window().is_fullscreen());

    // Closed to the tray (no native window here, so it hides at once): it comes back as a
    // normal window.
    close::install(&scene.ctx, &scene.ui, || true);
    scene
        .ui
        .global::<SettingsData>()
        .invoke_pick_close_action(2);
    scene
        .ui
        .window()
        .dispatch_event(WindowEvent::CloseRequested);
    scene.settle();
    assert!(
        scene.ui.global::<Frame>().get_hidden(),
        "the window didn't go to the tray"
    );
    assert!(
        !scene.ui.window().is_fullscreen(),
        "the window went to the tray full screen"
    );
    assert!(!scene.ui.global::<Immersive>().get_active());
}

#[test]
fn the_headers_button_opens_the_modes_and_the_menu_is_the_way_out() {
    let scene = scene();
    let immersive = scene.ui.global::<Immersive>();
    let menu = scene.ui.global::<ImmersiveMenu>();
    open_modes(&scene);
    press(&scene, "Regular Fullscreen");
    assert!(
        immersive.get_active(),
        "the mode didn't start immersive mode"
    );
    assert!(scene.ui.window().is_fullscreen());
    assert!(!menu.get_open());
    // While on, the header says the mode and opens the menu with the way out.
    open_modes(&scene);
    press(&scene, "Exit immersive mode");
    assert!(!immersive.get_active(), "the menu's exit didn't end it");
    assert!(!scene.ui.window().is_fullscreen());
    assert!(label::shows(&scene, "Immersive mode"));
}

#[test]
fn the_modes_menu_lists_them_checks_the_one_on_and_switches_live() {
    let scene = scene();
    let immersive = scene.ui.global::<Immersive>();
    let menu = scene.ui.global::<ImmersiveMenu>();
    open_modes(&scene);
    assert!(label::shows(&scene, "Regular Fullscreen"));
    assert!(label::shows(&scene, "Karaoke"));
    assert!(!label::shows(&scene, "Exit immersive mode"));
    assert!(checked(&scene, "Regular Fullscreen"));
    assert!(!checked(&scene, "Karaoke"));

    // Down, Enter: Karaoke, and the window full screen.
    key(&scene, Key::DownArrow);
    key(&scene, Key::Return);
    assert!(!menu.get_open());
    assert!(immersive.get_active());
    assert_eq!(immersive.get_mode(), ImmersiveMode::Karaoke);
    assert!(scene.ui.window().is_fullscreen());

    // On again: Karaoke checked, and the exit row.
    open_modes(&scene);
    assert!(label::shows(&scene, "Exit immersive mode"));
    assert!(checked(&scene, "Karaoke"));
    assert!(!checked(&scene, "Regular Fullscreen"));
    // Picking the mode already on just closes the menu.
    press(&scene, "Karaoke");
    assert!(!menu.get_open());
    assert!(immersive.get_active(), "picking the active mode left it");
    assert_eq!(immersive.get_mode(), ImmersiveMode::Karaoke);

    // Home, Enter: Regular Fullscreen, still full screen: a live switch, not a leave and
    // re-enter.
    open_modes(&scene);
    let full = scene.ui.window().is_fullscreen();
    key(&scene, Key::Home);
    key(&scene, Key::Return);
    assert!(
        immersive.get_active(),
        "switching modes left immersive mode"
    );
    assert_eq!(immersive.get_mode(), ImmersiveMode::Regular);
    assert_eq!(
        scene.ui.window().is_fullscreen(),
        full,
        "the window left full screen to switch modes"
    );

    // End, Enter: the exit row leaves.
    open_modes(&scene);
    key(&scene, Key::End);
    key(&scene, Key::Return);
    assert!(!immersive.get_active());
    assert!(!scene.ui.window().is_fullscreen());
}

#[test]
fn escape_closes_the_modes_menu_first_then_immersive_then_now_playing() {
    let scene = scene();
    open_modes(&scene);
    press(&scene, "Regular Fullscreen");
    assert!(scene.ui.global::<Immersive>().get_active());
    open_modes(&scene);
    escape(&scene);
    assert!(!scene.ui.global::<ImmersiveMenu>().get_open());
    assert!(
        scene.ui.global::<Immersive>().get_active(),
        "Escape left immersive mode with the menu open"
    );
    escape(&scene);
    assert!(!scene.ui.global::<Immersive>().get_active());
    assert!(!scene.ui.window().is_fullscreen());
    assert_eq!(scene.ui.global::<Nav>().get_page(), PageKind::NowPlaying);
    escape(&scene);
    assert_ne!(scene.ui.global::<Nav>().get_page(), PageKind::NowPlaying);
}

#[test]
fn the_modes_menu_holds_the_controls_while_open() {
    let scene = scene();
    offscreen::freeze_clock();
    let wait = |ms: u64| {
        offscreen::advance(Duration::from_millis(ms));
        scene.settle();
    };
    open_modes(&scene);
    press(&scene, "Regular Fullscreen");
    assert!(controls(&scene));
    open_modes(&scene);
    wait(10_000);
    assert!(controls(&scene), "the controls went under the modes menu");
    escape(&scene);
    assert!(!scene.ui.global::<ImmersiveMenu>().get_open());
    assert!(scene.ui.global::<Immersive>().get_active());
    wait(3_100);
    assert!(
        !controls(&scene),
        "the controls stayed after the menu closed"
    );
}

#[test]
fn karaoke_shows_one_centred_line_without_the_cover() {
    let scene = scene();
    let data = scene.ui.global::<LyricsData>();
    data.set_current(sung_line(&scene) as i32);
    scene.settle();
    enter_karaoke(&scene);
    let stage = scene.ui.global::<NowPlayingData>().get_stage_box();
    let lines = visible_lines(&scene);
    assert_eq!(
        lines.len(),
        1,
        "not exactly one line at rest: {}",
        lines.len()
    );
    let line = lines[0];
    let c = line.center();
    assert!(
        (c.x - (stage.x + stage.lw / 2.0)).abs() <= 1.0,
        "the line isn't centred across: {c:?} in {stage:?}"
    );
    assert!(
        (c.y - (stage.y + stage.lh / 2.0)).abs() <= 1.0,
        "the line isn't centred down: {c:?} in {stage:?}"
    );
    assert!(
        line.size.width > stage.lw * 0.9,
        "the line doesn't take the stage: {line:?} in {stage:?}"
    );
}

#[test]
fn karaoke_fits_the_narrowest_window_at_large_text() {
    let scene = scene_at(480, 640);
    let data = scene.ui.global::<LyricsData>();
    data.invoke_pick_size(2);
    // The longest line, to make it wrap.
    let lines = data.get_lines();
    let longest = (0..lines.row_count())
        .max_by_key(|&i| lines.row_data(i).unwrap_or_default().chars().count())
        .expect("lines");
    data.set_current(longest as i32);
    scene.settle();
    enter_karaoke(&scene);
    let stage = scene.ui.global::<NowPlayingData>().get_stage_box();
    let line = *visible_lines(&scene).first().expect("no line");
    assert!(
        line.origin.x >= 0.0 && line.origin.x + line.size.width <= 480.0,
        "the line runs past the window: {line:?}"
    );
    assert!(
        line.size.height > 30.0,
        "the long line didn't wrap at Large: {line:?}"
    );
    let c = line.center();
    assert!(
        (c.x - stage.lw / 2.0).abs() <= 1.0,
        "off centre: {c:?} in {stage:?}"
    );
    assert!(
        (c.y - stage.lh / 2.0).abs() <= 1.0,
        "off centre: {c:?} in {stage:?}"
    );
}

#[test]
fn karaoke_animates_the_line_change_and_the_word_sweep() {
    let scene = moving_scene();
    scene
        .ui
        .global::<Immersive>()
        .invoke_enter(ImmersiveMode::Karaoke);
    scene.settle();
    scene.ui.global::<Theme>().set_motion(true);
    offscreen::freeze_clock();
    let data = scene.ui.global::<LyricsData>();
    let current = sung_line(&scene);
    data.set_current(current as i32);
    let lines = data.get_lines();
    let word = |text: &str, start: i32, end: i32| LyricWord {
        parts: ModelRc::new(VecModel::from(vec![LyricPart {
            text: text.into(),
            start,
            end,
        }])),
        space: true,
    };
    let mut word_lines: Vec<LyricWordLine> = (0..lines.row_count())
        .map(|_| LyricWordLine::default())
        .collect();
    word_lines[current] = LyricWordLine {
        words: ModelRc::new(VecModel::from(vec![
            word("Ka", 0, 900),
            word("ra", 900, 1800),
        ])),
    };
    data.set_word_lines(ModelRc::new(VecModel::from(word_lines)));
    data.set_progress(300);
    advance_ms(&scene, 500);
    let area = stage_area(&scene);
    let early = frame(&scene);
    data.set_progress(1300);
    advance_ms(&scene, 100);
    let late = frame(&scene);
    assert!(
        diff_pixels(&early, &late, area) > 100,
        "the word sweep didn't move"
    );

    // A line change: the line sung fades out as the next comes in.
    data.set_current(current as i32 + 1);
    advance_ms(&scene, 64);
    let changing = frame(&scene);
    assert!(
        diff_pixels(&late, &changing, area) > 100,
        "nothing moved on a line change"
    );

    // It settles: two frames after it are the same.
    advance_ms(&scene, 1_000);
    let settled = frame(&scene);
    advance_ms(&scene, 100);
    let later = frame(&scene);
    assert_eq!(
        diff_pixels(&settled, &later, area),
        0,
        "the line change never settled"
    );
}

#[test]
fn karaoke_snaps_with_motion_off() {
    let scene = moving_scene();
    scene.ui.global::<Theme>().set_motion(false);
    scene
        .ui
        .global::<Immersive>()
        .invoke_enter(ImmersiveMode::Karaoke);
    scene.settle();
    offscreen::freeze_clock();
    let data = scene.ui.global::<LyricsData>();
    data.set_current(sung_line(&scene) as i32);
    advance_ms(&scene, 16);
    let lines = data.get_lines();
    let next = ((data.get_current() as usize + 1)..lines.row_count())
        .find(|&i| !lines.row_data(i).unwrap_or_default().is_empty())
        .expect("a line after it");
    data.set_current(next as i32);
    advance_ms(&scene, 16);
    let shown = visible_lines(&scene);
    assert_eq!(
        shown.len(),
        1,
        "the old line stayed without motion ({} lines)",
        shown.len()
    );
    let stage = scene.ui.global::<NowPlayingData>().get_stage_box();
    let c = shown[0].center();
    assert!(
        (c.x - stage.lw / 2.0).abs() <= 1.0 && (c.y - stage.lh / 2.0).abs() <= 1.0,
        "the line didn't land centred at once: {c:?} in {stage:?}"
    );
    advance_ms(&scene, 16);
    assert_eq!(
        visible_lines(&scene),
        shown,
        "the line moved after landing without motion"
    );
}

#[test]
fn karaoke_falls_back_to_regular_and_does_not_switch_back() {
    let scene = scene();
    enter_karaoke(&scene);
    let immersive = scene.ui.global::<Immersive>();
    let data = scene.ui.global::<LyricsData>();
    data.set_state(LyricsState::Plain);
    scene.settle();
    assert!(
        immersive.get_active(),
        "losing synced lyrics left immersive mode"
    );
    assert!(scene.ui.window().is_fullscreen());
    assert_eq!(
        immersive.get_mode(),
        ImmersiveMode::Regular,
        "karaoke stayed on plain lyrics"
    );
    data.set_state(LyricsState::Synced);
    scene.settle();
    assert_eq!(
        immersive.get_mode(),
        ImmersiveMode::Regular,
        "it switched back to karaoke on its own"
    );
}

#[test]
fn the_karaoke_row_says_why_it_cant_without_synced_lyrics() {
    let scene = scene();
    let data = scene.ui.global::<LyricsData>();
    data.set_state(LyricsState::Plain);
    scene.settle();
    open_modes(&scene);
    assert!(label::shows(&scene, "Needs synced lyrics"));
    key(&scene, Key::DownArrow);
    key(&scene, Key::Return);
    assert!(
        scene.ui.global::<ImmersiveMenu>().get_open(),
        "a disabled row started karaoke"
    );
    assert!(!scene.ui.global::<Immersive>().get_active());
    assert_eq!(
        scene.ui.global::<Immersive>().get_mode(),
        ImmersiveMode::Regular
    );
}
