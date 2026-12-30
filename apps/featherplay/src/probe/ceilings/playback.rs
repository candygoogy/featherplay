//! Check 4: at most 2 view commits in 10 seconds of playback with the song in
//! the bar and over the window, as the bar's clock runs on without a view, and
//! 6 with synced lyrics on the song's page.
use std::collections::BTreeSet;

use featherplay_store::{BarVisualizer, ReduceMotion};
use rune::{Runtime, tooling::HeadlessScopeGuard};

use super::{STEP, clock_current, counting_window, play_ten_seconds, set_song_ms, start_playing};
use crate::{Page, State, lyrics};

const START_MS: u64 = 22_050;
const COMMIT_LIMIT: u64 = 2;
/// A line builds a view as it begins (its words, and the line Tab reaches) and
/// as it ends.
const LYRICS_LIMIT: u64 = 6;

/// How many views ten seconds of the song took.
fn views(start: &str, page: Page, words: bool, look: impl FnMut(&Runtime<State>)) -> u64 {
    let _scope = HeadlessScopeGuard::enter();
    let mut state = super::super::start(start, true).unwrap();
    state.settings.lyrics_word_timed = words;
    lyrics::sync(&mut state);
    super::super::wait(&mut state, |s| Ok(lyrics::ready(s))).unwrap();
    if words {
        lyrics::regressions::time_words(&mut state);
    }
    // Pause the frozen snapshot so the initial window settles (the playing wave
    // in Up next animates at 30 Hz whenever `playing` is true).
    state.player.as_mut().unwrap().playing = false;
    // Up next closed: nothing covers the words on the song's page.
    state.settings.nowplaying_side_open = false;
    let mut rt = counting_window(state, (1280., 800.), true, 1.);
    assert_eq!(rt.state.page, page);
    play_ten_seconds(&mut rt, START_MS, start, look)
}

#[test]
fn song_in_the_bar_commits_at_most_twice_in_10_seconds() {
    let commits = views("still-home", Page::Home, false, |_| ());
    assert!(commits <= COMMIT_LIMIT, "{commits} commits");
}

#[test]
fn song_over_the_window_commits_at_most_twice_in_10_seconds() {
    let commits = views("still-now-playing", Page::NowPlaying, false, |_| ());
    assert!(commits <= COMMIT_LIMIT, "{commits} commits");
}

#[test]
fn a_line_beside_home_follows_without_building_home_twice() {
    let _scope = HeadlessScopeGuard::enter();
    let mut state = super::super::start("still-home", true).unwrap();
    state.player.as_mut().unwrap().playing = false;
    state.settings.reduce_motion = ReduceMotion::Off;
    state.settings.queue_open = true;
    crate::queue::preview_lyrics(&mut state);
    super::super::wait(&mut state, |s| Ok(lyrics::ready(s))).unwrap();

    // In the middle of the song the next line must move the scroll position.
    let mut rt = counting_window(state, (1568., 980.), true, 1.);
    let start = 73_050;
    let started = start_playing(&mut rt, start);
    let cue = rt.state.lyrics.next_change(start, false).unwrap();
    let offset = |rt: &Runtime<State>| rt.scroll_offset_f64("lyrics-lines").unwrap().1;
    let before = offset(&rt);
    let builds = rt.state.scene.builds.get();
    set_song_ms(&mut rt, started, cue + 1);
    for _ in 0..12 {
        rt.frame(STEP);
    }
    assert!(offset(&rt) > before, "the next line did not move");
    let views = rt.state.scene.builds.get() - builds;
    assert!(views <= 1, "{views} Home builds at one lyric cue");
}

#[test]
fn synced_lyrics_commit_at_most_6_times_in_10_seconds() {
    for words in [false, true] {
        let (mut sung, mut drawn) = (BTreeSet::new(), true);
        let commits = views("still-lyrics", Page::Lyrics, words, |rt| {
            // Going through all that is drawn takes long, so once a word.
            if sung.insert(lyrics::regressions::sung(&rt.state)) {
                drawn &= lyrics::regressions::line_key(rt).is_some();
            }
        });
        assert!(drawn, "the words were not on the page, words: {words}");
        let lines: BTreeSet<_> = sung.iter().map(|(line, _)| line).collect();
        assert!(lines.len() > 1, "no line gave way to the next: {sung:?}");
        assert_eq!(sung.len() > lines.len(), words, "words: {sung:?}");
        assert!(commits <= LYRICS_LIMIT, "{commits} commits, words: {words}");
    }
}

/// How many times three seconds of the song woke the window.
fn three_seconds(rt: &mut Runtime<State>, started: std::time::Instant) -> usize {
    let mut wakes = BTreeSet::new();
    for frame in 1..=180 {
        set_song_ms(rt, started, START_MS + frame * 1_000 / 60);
        if let Some(at) = rt.wake_deadline().filter(|&at| at <= rt.clock() + STEP) {
            wakes.insert((at * 1e6) as u64);
        }
        rt.frame(STEP);
    }
    wakes.len()
}

/// Under the compact Up next sheet the words are out of sight and ask for no
/// frames: the window wakes for the clock, the seek line and the sheet's
/// playing wave (30 a second).
#[test]
fn words_under_the_sheet_ask_for_no_frames() {
    let _scope = HeadlessScopeGuard::enter();
    let mut state = super::super::start("still-lyrics", true).unwrap();
    state.settings.lyrics_word_timed = true;
    lyrics::sync(&mut state);
    super::super::wait(&mut state, |s| Ok(lyrics::ready(s))).unwrap();
    lyrics::regressions::time_words(&mut state);
    state.player.as_mut().unwrap().playing = false;
    let mut rt = counting_window(state, (480., 600.), true, 1.);
    rt.update(|s, _| s.toggle_queue());
    for _ in 0..60 {
        rt.frame(STEP);
    }
    assert!(rt.state.queue_sheet_open(), "the sheet did not open");
    let started = start_playing(&mut rt, START_MS);
    let wakes = three_seconds(&mut rt, started);
    assert!(wakes <= 110, "{wakes} wakes in 3 s under the sheet");
}

/// A covered window still follows whole seconds. Windows does not tell us
/// when it comes back into view. The line and visualizer can both rest.
#[test]
fn a_window_out_of_sight_rests_its_motion() {
    let _scope = HeadlessScopeGuard::enter();
    let mut state = super::super::start("still-now-playing", true).unwrap();
    state.settings.bar_visualizer = BarVisualizer::Blocks;
    state.player.as_mut().unwrap().playing = false;
    let mut rt = counting_window(state, (1280., 800.), true, 1.);
    let started = start_playing(&mut rt, START_MS);
    assert!(crate::controls::listens(&rt.state));
    rt.set_live_visible(false);
    let wakes = three_seconds(&mut rt, started);
    assert!(wakes <= 12, "{wakes} wakes in 3 s out of sight");
    assert!(
        !crate::controls::listens(&rt.state),
        "the output was still tapped"
    );
    rt.set_live_visible(true);
    rt.frame(STEP);
    assert!(
        clock_current(&rt),
        "the clock was behind when the window showed"
    );
    assert!(
        rt.wake_deadline().is_some_and(|at| at <= rt.clock() + 0.05),
        "the bars did not go on"
    );
    assert!(crate::controls::listens(&rt.state));
}

/// No motion or input to restart the line when the window comes back.
#[test]
fn the_clock_keeps_time_under_another_window_and_rests_in_the_tray() {
    let _scope = HeadlessScopeGuard::enter();
    let mut state = super::super::start("still-home", true).unwrap();
    state.player.as_mut().unwrap().playing = false;
    let mut rt = counting_window(state, (1280., 800.), true, 1.);
    let started = start_playing(&mut rt, START_MS);
    rt.set_live_visible(false);
    rt.frame(0.);
    // Run only when asked. Polling at 60 Hz would move the next deadline
    // past the whole second just before its timer fired.
    let start = rt.clock();
    let from = rt.state.position_ms;
    let mut covered = 0;
    while let Some(at) = rt.wake_deadline().filter(|at| *at <= start + 3.) {
        let wait = at - rt.clock();
        assert!(wait > 0. && covered < 30);
        set_song_ms(
            &mut rt,
            started,
            from + ((at - start) * 1000.).round() as u64,
        );
        rt.frame(wait);
        covered += 1;
    }
    assert_eq!(covered, 3);
    assert_eq!(rt.state.position_ms / 1000, from / 1000 + 3);
    rt.update(|s, _| s.desktop.hidden = true);
    rt.frame(0.);
    assert!(rt.wake_deadline().is_none());
    rt.set_live_visible(true);
    rt.update(|s, _| s.desktop.hidden = false);
    set_song_ms(&mut rt, started, START_MS + 6_000);
    rt.frame(STEP);
    assert!(clock_current(&rt));
    assert!(
        rt.wake_deadline().is_some_and(|at| at < rt.clock() + 0.9),
        "the seek line did not resume"
    );
}

/// The Discord card in Settings tells the song's time, which builds no view by
/// itself: the card asks for one each second.
#[test]
fn the_discord_card_keeps_the_time() {
    let _scope = HeadlessScopeGuard::enter();
    let mut state = super::super::start("still-settings-discord", true).unwrap();
    state.player.as_mut().unwrap().playing = false;
    let mut rt = counting_window(state, (1280., 800.), true, 1.);
    // The card's wakes keep to the wall clock: here it follows the frames.
    rt.set_wall_time(std::time::SystemTime::now());
    rt.update(|_, tx| tx.scroll_key_to("pref-discord-preview", 200.));
    let started = start_playing(&mut rt, START_MS);
    for frame in 1..=150 {
        set_song_ms(&mut rt, started, START_MS + frame * 1_000 / 60);
        rt.frame(STEP);
    }
    let sec = rt.state.position_ms / 1_000;
    let now = format!("{}:{:02}", sec / 60, sec % 60);
    let card: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| e.path.contains("pref-discord-preview"))
        .filter_map(|e| e.text)
        .collect();
    assert!(card.contains(&now), "the card shows {card:?} at {now}");
}
