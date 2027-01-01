pub(crate) use super::time_words;
use super::*;
use rune::{Env, Key, KeyEvent, Mods, Runtime, TouchPhase, tooling::HeadlessScopeGuard};

/// The key of the first line that is built on the song's page.
pub(crate) fn line_key(rt: &Runtime<State>) -> Option<String> {
    let mut keys = rt.elements().into_iter().filter_map(|e| e.key);
    keys.find(|key| key.starts_with("lyrics-page-") && key.contains("-line-"))
}

/// The line that is sung, and how many of its words have begun.
pub(crate) fn sung(s: &State) -> (Option<usize>, usize) {
    let active = s.lyrics.active(s.position_ms);
    (active, s.lyrics.sung(active, s.position_ms))
}

fn timed_sheet(parts: &[(&str, u64, u64)]) -> Arc<Sheet> {
    let mut sheet = Sheet::default();
    sheet.lines.push(Line {
        start: Duration::ZERO,
        text: parts.iter().map(|p| p.0).collect::<Vec<_>>().join(" "),
    });
    sheet.words.push(
        parts
            .iter()
            .enumerate()
            .map(|(i, &(text, a, b))| featherplay_lyrics::Part {
                start: Duration::from_millis(a),
                end: Duration::from_millis(b),
                text: text.into(),
                spaced: i > 0,
            })
            .collect(),
    );
    Arc::new(sheet)
}

fn syllable_runtime() -> Runtime<State> {
    let mut s = crate::probe::start("still-now-playing", true).unwrap();
    s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    s.settings.lyrics_effects = false;
    s.lyrics.show(timed_sheet(&[("MMMMMMMM", 0, 2000)]), true);
    s.position_ms = 400;
    let size = (720., 540.);
    let mut spec = rune::AppSpec::without_init("lyrics", size, |s: &State, cx| {
        crate::song::sees(s, cx);
        rune::col().w_full().h_full().child(side(s, cx, 720.))
    });
    spec.poll = Some(|s, _, tx| {
        sweep::move_words(s, !s.hidden, tx);
        false
    });
    let mut rt = rune::App::new(spec)
        .with_state(s)
        .headless_runtime(size, Env::new(true, 1.));
    rt.frame(0.);
    rt.settle_all();
    rt.frame(0.);
    rt
}

#[test]
fn contrast_takes_the_glow_and_lift_off_the_same_side_line_and_gives_them_back() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = syllable_runtime();
    let pixels = |rt: &mut Runtime<State>| {
        rt.frame(0.);
        rt.settle_all();
        rt.frame(0.);
        rt.capture_subtree_pixels("lyric-0")
            .unwrap()
            .rgba()
            .to_vec()
    };
    let plain = pixels(&mut rt);
    rt.update(|s, _| {
        s.settings.renderer = featherplay_store::Renderer::Gpu;
        s.settings.lyrics_effects = true;
    });
    let lit = pixels(&mut rt);
    assert!(lit != plain, "the active line never lit up");
    // Keep the inks and line unchanged so the memo must notice the effect itself.
    rt.update(|s, _| s.theme.high_contrast = true);
    assert!(pixels(&mut rt) == plain, "the line kept its effects");
    assert!(rt.state.settings.lyrics_effects);
    rt.update(|s, _| s.theme.high_contrast = false);
    assert!(pixels(&mut rt) == lit, "the saved choice did not return");
}

fn sung_pixels(rt: &mut Runtime<State>, ms: u64) -> usize {
    rt.update(|s, _| s.position_ms = ms);
    rt.frame(0.);
    rt.capture_subtree_pixels("lyric-0")
        .unwrap()
        .rgba()
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0] > 235 && p[1] > 235 && p[2] > 235 && p[3] > 128)
        .count()
}

#[test]
fn words_still_advance_when_the_theme_leaves_only_one_ink() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = syllable_runtime();
    crate::ui::use_text(
        "grey",
        "extends = 'nord'
        dark = true
        ground = '#535353'
        bar = '#535353'
        card = '#535353'
        text1 = '#ffffff'
        text2 = '#aaaaaa'",
    );
    rt.set_system_reduced_motion(true);
    rt.update(|s, _| {
        s.settings.colour_theme = featherplay_store::ColourTheme::Custom;
        s.settings.custom_theme = Some("grey".into());
        s.settings.reduce_motion = featherplay_store::ReduceMotion::On;
        s.update_theme();
        s.lyrics.show(
            timed_sheet(&[("MMMM", 0, 1000), ("MMMM", 1000, 2000)]),
            true,
        );
    });
    rt.frame(0.);
    rt.settle_all();
    let first = sung_pixels(&mut rt, 400);
    assert_eq!(sung(&rt.state).1, 1);
    let both = sung_pixels(&mut rt, 1400);
    assert_eq!(sung(&rt.state).1, 2);
    assert!(both > first, "the second word never lit up");
}

#[test]
fn a_sung_word_starts_on_its_reading_edge_in_the_side_panel() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = syllable_runtime();
    for (first, next, right) in [
        ("الشاطئ", "نور", true),
        ("מגדל", "האור", true),
        ("12", "ميناء", false),
        ("Crossing", "הים", false),
    ] {
        rt.update(|s, _| {
            s.lyrics
                .show(timed_sheet(&[(first, 0, 1000), (next, 1400, 2300)]), true);
            s.position_ms = 0;
        });
        rt.frame(0.);
        rt.settle_all();
        rt.frame(0.);
        let mut lit = |ms| {
            rt.update(|s, _| s.position_ms = ms);
            rt.frame(0.);
            let px = rt.capture_subtree_pixels("lyric-0").unwrap();
            let width = px.size().0 as usize;
            let mut xs = Vec::new();
            for (i, p) in px.rgba().as_chunks::<4>().0.iter().enumerate() {
                if p[0] > 235 && p[1] > 235 && p[2] > 235 && p[3] > 128 {
                    xs.push(i % width);
                }
            }
            xs
        };
        assert!(lit(0).is_empty());
        let early = lit(450);
        let full = lit(1000);
        assert!(
            early.len() > 2 && early.len() < full.len(),
            "{first}: {early:?}, {full:?}"
        );
        let middle = |xs: &[usize]| xs.iter().sum::<usize>() as f32 / xs.len() as f32;
        let (a, b) = (middle(&early), middle(&full));
        assert!(if right { a > b } else { a < b }, "{first}: {a} to {b}");
        assert_eq!(lit(1399), full);
        assert!(lit(2150).len() > full.len(), "{next}");
        assert_eq!(lit(450), early);
    }
}

#[test]
fn a_syllable_sweeps_in_the_lyrics() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = syllable_runtime();
    let mut sung = |ms| sung_pixels(&mut rt, ms);
    assert_eq!(sung(0), 0);
    let early = sung(400);
    let late = sung(1600);
    let end = sung(2000);
    assert!(
        early > 0 && early < late && late < end,
        "{early} {late} {end}"
    );
    assert_eq!(sung(2300), end);
    assert_eq!(sung(400), early);
}

#[test]
fn syllable_sweep_replaces_the_clip_and_handles_overlaps_gaps_and_instant_words() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = syllable_runtime();
    rt.update(|s, _| {
        s.lyrics.show(
            timed_sheet(&[("MMMM", 600, 1800), ("MMMM", 200, 1100), ("é", 1900, 1900)]),
            true,
        );
    });
    rt.frame(0.);
    rt.frame(0.);
    assert_eq!(sung_pixels(&mut rt, 200), 0);
    assert_eq!(
        rt.state.lyrics.sweep.sample(Duration::ZERO),
        Some(Duration::from_millis(200))
    );
    let second = sung_pixels(&mut rt, 500);
    let both = sung_pixels(&mut rt, 850);
    let first = sung_pixels(&mut rt, 1150);
    let gap = sung_pixels(&mut rt, 1800);
    assert!(0 < second && second < both && both < first && first < gap);
    assert_eq!(sung_pixels(&mut rt, 1899), gap);
    assert!(sung_pixels(&mut rt, 1900) > gap);
}

#[test]
fn syllable_sweep_only_requests_frames_while_visible_and_playing() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = syllable_runtime();
    let sample = |rt: &mut Runtime<State>, ms, playing, hidden| {
        rt.state.position_ms = ms;
        rt.state.hidden = hidden;
        let player = rt.state.player.as_mut().unwrap();
        player.audible = true;
        player.playing = playing;
        rt.frame(0.01);
        rt.wake_deadline().is_some()
    };
    let commits = rt.stats.commits;
    assert_eq!(
        rt.state.lyrics.sweep.sample(Duration::from_millis(400)),
        Some(Duration::ZERO)
    );
    assert!(sample(&mut rt, 600, true, false));
    assert!(sample(&mut rt, 800, true, false));
    assert!(!sample(&mut rt, 800, false, false));
    assert!(!sample(&mut rt, 1000, true, true));
    assert!(sample(&mut rt, 1200, true, false));
    assert!(!sample(&mut rt, 2000, true, false));
    assert_eq!(rt.stats.commits, commits);
    rt.set_system_reduced_motion(true);
    rt.frame(0.);
    assert!(!sample(&mut rt, 900, true, false));
}

pub(super) fn press(rt: &mut Runtime<State>, key: impl Into<KeyEvent>) {
    crate::probe::tap(rt, key);
    rt.frame(0.01);
}

#[track_caller]
/// Let the stage travel to its end. Its first frame counts as a short one.
fn arrive(rt: &mut Runtime<State>) {
    rt.frame(0.02);
    rt.frame(0.5);
}

/// Other lines, and other matches.
pub(crate) fn turned(s: &mut State) {
    s.lyrics.turn_over();
    s.lyrics.generation += 1;
    s.lyrics.picker.turned();
}

fn with_lines(s: State, size: (f32, f32)) -> Runtime<State> {
    let mut rt = crate::probe::mount(s, size);
    wait_lines(&mut rt);
    rt
}

fn wait_lines(rt: &mut Runtime<State>) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    // Those of the last choice stay until the new ones come.
    while !ready(&rt.state) || rt.state.lyrics.lines().is_empty() {
        assert!(std::time::Instant::now() < deadline, "no lines came");
        std::thread::park_timeout(Duration::from_millis(5));
        rt.frame(0.01);
    }
}

fn wait_for(rt: &mut Runtime<State>, key: &str) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while rt.find(key).is_none() {
        assert!(
            !rt.state.quit && std::time::Instant::now() < deadline,
            "missing {key}"
        );
        std::thread::park_timeout(Duration::from_millis(5));
        rt.frame(0.01);
    }
}

#[test]
fn the_lyrics_picker_shows_matches_over_the_queue_sheet() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-queue", true).unwrap();
    assert!(featherplay_core::i18n::select("pt-BR"));
    s.settings.lyrics_lrclib = true;
    s.settings.zoom = 150;
    let mut rt = crate::probe::reduced(s, (480., 600.));
    rt.click("queue-tab-lyrics");
    wait_lines(&mut rt);
    rt.update(|s, _| install(s, Arc::new(Sheet::default()), true));
    rt.step_headless(0.25);
    rt.click("lyrics-choose");
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while rt.presented("lyrics-match-0").is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "no visible lyric match"
        );
        std::thread::park_timeout(Duration::from_millis(5));
        rt.frame(0.005);
    }
    rt.step_headless(0.25);
    let list = rt.presented("lyrics-matches").unwrap().0;
    let first = rt.presented("lyrics-match-0").unwrap().0;
    assert!(list[3] >= first[3] - 1., "only {list:?} for {first:?}");
    assert_eq!(rt.presented_focus_key(), Some("lyrics-query"));
    press(&mut rt, Key::Tab);
    press(&mut rt, Key::Tab);
    rt.step_headless(0.1);
    assert_eq!(rt.presented_focus_key(), Some("lyrics-match-0"));
    press(&mut rt, Key::Escape);
    rt.step_headless(0.1);
    assert!(rt.presented("lyrics-chooser").is_none());
    assert_eq!(rt.presented_focus_key(), Some("lyrics-choose"));
}

#[test]
fn the_lyrics_picker_leaves_room_for_the_choice_and_a_complete_match() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-lyrics", true).unwrap();
    assert!(featherplay_core::i18n::select("pt-BR"));
    s.settings.lyrics_lrclib = true;
    sync(&mut s);
    let mut rt = with_lines(s, (480., 600.));
    for action in ["lyrics-none", "lyrics-auto"] {
        rt.click("lyrics-menu");
        rt.click("lyrics-choose");
        wait_for(&mut rt, "lyrics-match-1");
        rt.update(|s, _| s.settings.zoom = 150);
        rt.step_headless(0.25);
        let area = |key| rt.presented(key).unwrap().0;
        let [x, y, w, h] = area("lyrics-chooser");
        for key in [action, "lyrics-close"] {
            let [l, t, width, height] = area(key);
            assert!(
                l >= x && t >= y && l + width <= x + w + 1. && t + height <= y + h + 1.,
                "{key} at {:?} over {:?}",
                area(key),
                area("lyrics-chooser")
            );
        }
        let room = area("lyrics-matches")[3];
        let first = area("lyrics-match-0")[3];
        assert!(room >= first - 1., "{room} for a match {first} high");
        if action == "lyrics-none" {
            rt.update(|s, _| s.settings.zoom = 100);
            rt.step_headless(0.25);
            rt.click("lyrics-match-1");
            wait_lines(&mut rt);
        }
    }
}

#[test]
fn timing_controls_and_tapping_instructions_fit_at_full_zoom() {
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-lyrics", true).unwrap();
    assert!(featherplay_core::i18n::select("pt-BR"));
    let mut rt = with_lines(s, (480., 600.));
    rt.click("lyrics-menu");
    rt.click("lyrics-timing-open");
    rt.update(|s, _| s.settings.zoom = 150);
    for taps in [false, true] {
        if taps {
            rt.click("lyrics-tap");
        }
        rt.step_headless(0.25);
        assert_eq!(rt.state.lyrics.taps.is_some(), taps);
        let [x, y, w, h] = rt.presented("lyrics-timing").unwrap().0;
        assert!(y + h <= rt.presented("player-bar").unwrap().0[1]);
        let mut keys = vec!["lyrics-tap-help", "lyrics-reset", "lyrics-tap-done"];
        if !taps {
            keys.extend(["lyrics-sooner", "lyrics-later", "lyrics-tap"]);
        }
        for key in keys {
            let [left, top, width, height] = rt.presented(key).unwrap().0;
            assert!(
                left >= x && left + width <= x + w + 1. && top >= y && top + height <= y + h + 1.,
                "{key} at {left} + {width} in {x} + {w}"
            );
        }
        let help = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("lyrics-tap-help"))
            .unwrap();
        assert!(!help.text_cut);
    }
}

#[test]
fn chooser_marks_the_picked_version_and_offers_both_ways_back_after_none() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-lyrics", true).unwrap();
    s.settings.lyrics_lrclib = true;
    sync(&mut s);
    let mut rt = with_lines(s, (1280., 800.));
    let original = rt.state.lyrics.lines().to_vec();
    rt.click("lyrics-menu");
    rt.click("lyrics-choose");
    wait_for(&mut rt, "lyrics-match-3");
    assert_eq!(rt.presented_focus_key(), Some("lyrics-query"));
    rt.set_viewport(crate::ui::size::LEAST, 1.);
    rt.frame(0.6);
    let elements = rt.elements();
    let description = elements
        .iter()
        .find(|e| {
            e.parent
                .is_some_and(|p| elements[p].key.as_deref() == Some("lyrics-chooser"))
                && e.text.is_some()
                && e.role != "heading"
        })
        .unwrap();
    assert!(
        !description.text_cut,
        "the explanation must wrap in a small window"
    );
    rt.set_viewport((1280., 800.), 1.);
    rt.frame(0.6);
    assert!(rt.find("lyrics-auto").is_none());
    assert_eq!(
        rt.state.lyrics.sheet.as_ref().unwrap().record,
        Some(lookup::DEMO_RECORD)
    );
    rt.click("lyrics-match-1");
    wait_lines(&mut rt);
    assert_ne!(rt.state.lyrics.lines()[0].text, original[0].text);
    assert_eq!(rt.state.lyrics.sheet.as_ref().unwrap().record, Some(2));
    assert!(matches!(
        rt.state.lyrics.choice().pick,
        Some(LyricsPick::Lrclib { id: 2, .. })
    ));
    rt.click("lyrics-menu");
    rt.click("lyrics-choose");
    assert!(rt.find("lyrics-none").is_none());
    rt.click("lyrics-auto");
    wait_lines(&mut rt);
    assert_eq!(rt.state.lyrics.lines(), original);
    rt.click("lyrics-menu");
    rt.click("lyrics-choose");
    rt.click("lyrics-none");
    crate::probe::wait(&mut rt.state, |s| Ok(none(s))).unwrap();
    arrive(&mut rt);
    assert!(rt.find("now-none").is_none());
    assert_eq!(rt.state.lyrics.choice().pick, Some(LyricsPick::None));
    assert!(rt.state.lyrics.lines().is_empty());
    rt.click("lyrics-menu");
    rt.click("lyrics-choose");
    press(&mut rt, Key::Escape);
    assert_eq!(rt.presented_focus_key(), Some("lyrics-menu"));
    assert!(rt.find("lyrics-chooser").is_none());
    rt.click("lyrics-menu");
    rt.click("lyrics-choose");
    rt.click("lyrics-auto");
    wait_lines(&mut rt);
    assert_eq!(rt.state.lyrics.lines(), original);
    assert_eq!(rt.state.lyrics.choice().pick, None);
}

/// What hides the panel that the tab lies on, which has the cover's colour.
fn grounds(rt: &Runtime<State>) -> Vec<String> {
    let solid = rt.state.look.solid;
    let all = rt.elements().into_iter();
    let on = all.filter(|e| !e.exiting && e.path.contains("lyrics-side"));
    let on = on.map(|e| (e.effective_fill.unwrap_or(e.fill), e.path));
    let hides = on.filter(|(fill, _)| fill.a > 0.5 && *fill != solid);
    hides
        .map(|(fill, path)| format!("{path} {fill:?}"))
        .collect()
}

#[test]
fn song_lyrics_stays_put_and_opens_the_words_in_one_press() {
    let _scope = HeadlessScopeGuard::enter();
    for size in [(480., 600.), (1100., 760.), (1920., 1080.)] {
        let mut s = crate::probe::start("still-now-playing", true).unwrap();
        s.settings.nowplaying_side_open = false;
        s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
        let mut rt = with_lines(s, size);
        rt.update(|s, _| preview_words(s, "original"));
        arrive(&mut rt);
        let button = "song-lyrics";
        let at = |rt: &Runtime<State>| rt.presented(button).expect("Lyrics beside Back").0;
        let first = at(&rt);
        for full in [false, true] {
            if full {
                press(&mut rt, Key::Function(11));
                rt.set_full_screen(true);
                arrive(&mut rt);
            }
            for (open, frames) in [
                (true, 32),
                (false, 32),
                (true, 6),
                (false, 6),
                (true, 32),
                (false, 32),
            ] {
                let top = |rt: &Runtime<State>| rt.presented("now-tools").unwrap().0[1];
                let mut last = top(&rt);
                // Reverse mid-flight without letting the click helper settle it.
                let [x, y, w, h] = first;
                let (x, y) = (x + w * 0.5, y + h * 0.5);
                rt.pointer_move(x, y);
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
                for _ in 0..frames {
                    rt.frame(1. / 60.);
                    assert_eq!(at(&rt), first);
                    let y = top(&rt);
                    assert!(
                        (y - last).abs() < 20.,
                        "the tools jumped from {last} to {y}"
                    );
                    last = y;
                }
                assert_eq!(on_page(&rt.state), open);
                if frames == 32 {
                    assert_eq!(line_key(&rt).is_some(), open);
                }
                assert_eq!(immersive(&rt.state), full);
            }
        }
        rt.update(|s, _| install(s, Arc::new(Sheet::default()), true));
        arrive(&mut rt);
        assert!(rt.find("now-none").is_none());
        rt.click(button);
        assert_eq!(rt.state.page, Page::NowPlaying);
    }
}

#[test]
fn side_lyrics_leave_the_cover_alone_and_can_open_large() {
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-now-playing", true).unwrap();
    let mut rt = with_lines(s, (1568., 980.));
    rt.update(|s, _| preview_words(s, "original"));
    arrive(&mut rt);
    let around = |rt: &Runtime<State>| {
        ["now-title", "now-cover", "now-tools"].map(|key| rt.presented(key).unwrap().0)
    };
    let before = around(&rt);
    assert!(rt.find("now-line").is_none());
    for tab in ["queue-tab-lyrics", "queue-tab-up-next", "queue-tab-lyrics"] {
        rt.click(tab);
        rt.frame(0.);
        assert_eq!(on_side(&rt.state), tab == "queue-tab-lyrics");
        assert!(rt.find("now-line").is_none());
        let label = if on_side(&rt.state) {
            "Show large lyrics"
        } else {
            "Show lyrics"
        };
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("bar-lyrics")
                    && e.accessible_name.as_deref() == Some(label))
        );
        assert_eq!(around(&rt), before);
        arrive(&mut rt);
        assert_eq!(around(&rt), before);
    }
    rt.click("song-lyrics");
    arrive(&mut rt);
    assert!(on_page(&rt.state) && !rt.state.queue_visible());
    rt.click("bar-lyrics");
    arrive(&mut rt);
    assert!(rt.find("now-line").is_none() && !on_side(&rt.state));
}

#[test]
fn a_better_answer_keeps_the_line_being_read_and_only_fades_the_correction() {
    use featherplay_store::ReduceMotion;
    let _scope = HeadlessScopeGuard::enter();
    for (side, plain, reduced) in [
        (true, false, false),
        (false, false, false),
        (true, true, false),
        (false, true, false),
        (true, true, true),
        (false, true, true),
        (true, false, true),
        (false, false, true),
    ] {
        let start = if side {
            "still-library"
        } else {
            "still-lyrics"
        };
        let mut s = crate::probe::start(start, true).unwrap();
        s.settings.nowplaying_side_open = false;
        s.settings.queue_open = side;
        s.settings.reduce_motion = if reduced {
            ReduceMotion::On
        } else {
            ReduceMotion::Off
        };
        s.settings.lyrics_effects = false;
        if side {
            crate::queue::preview_lyrics(&mut s);
        }
        let mut rt = with_lines(s, (1100., 800.));
        rt.update(move |s, _| {
            s.player.as_mut().unwrap().playing = false;
            motion::long_lines(s);
            s.position_ms = 11_000;
            if plain {
                let mut sheet = Sheet::default();
                sheet.plain = (0..60).map(|i| format!("Verse {i}")).collect();
                s.lyrics.show(sheet.into(), true);
            }
        });
        arrive(&mut rt);
        let list = if side { "lyrics-lines" } else { "lyrics-page" };
        let (x, y) = rt.find(list).unwrap();
        rt.wheel(x, y, if plain { -700. } else { -320. });
        arrive(&mut rt);
        let mark = if side {
            rt.state.lyrics.follow.bookmark()
        } else {
            rt.state.lyrics.mount.bookmark()
        }
        .unwrap();
        let line = mark.line;
        let here = format!("Verse {line}");
        let other = format!("Verse {}", line + 1);
        let seen = |rt: &Runtime<State>, name: &str| {
            rt.elements()
                .into_iter()
                // Rune reports a text role's accessible label as text too.
                // Measure the letters inside that persistent target.
                .filter(|e| {
                    e.path.contains(list) && e.label.is_none() && e.text.as_deref() == Some(name)
                })
                .map(|e| (e.opacity * e.layer_opacity, e.rect[1]))
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .unwrap_or_default()
        };
        let (_, before) = seen(&rt, &here);
        assert!(before > 0.);
        let sheet = rt.state.lyrics.sheet.as_ref().unwrap();
        let mut answer = sheet.as_ref().clone();
        if plain {
            answer.plain[line - 1] = "A longer line about a boat on the water ".repeat(3);
            answer.plain[line + 1] = "The open sea".into();
        } else {
            answer.lines[line - 1].text = "A longer line about a boat on the water ".repeat(3);
            answer.lines[line + 1].text = "The open sea".into();
        }
        rt.state
            .post()
            .send(move |s: &mut State| s.lyrics.show(answer.into(), true));
        let mut arriving = 0;
        let mut leaving = 0;
        for frame in 0..54 {
            rt.frame(1. / 120.);
            let (ink, top) = seen(&rt, &here);
            assert!(
                ink > 0.99 && (before - top).abs() < 1.,
                "{side} {plain} {frame} {line}: {before} to {top}, ink {ink}"
            );
            let previous = seen(&rt, &other).0;
            let next = seen(&rt, "The open sea").0;
            assert!(
                previous.min(next) < 0.1,
                "{side} {plain} {reduced} {frame}: {previous} and {next}"
            );
            leaving += i32::from((0.01..0.99).contains(&previous));
            arriving += i32::from((0.01..0.99).contains(&next));
        }
        assert!(
            leaving >= 3 && arriving >= 4,
            "{side} {plain} {reduced}: {leaving} out, {arriving} in"
        );
        assert_eq!(seen(&rt, &other).0, 0.);
        assert_eq!(seen(&rt, "The open sea").0, 1.);
        if plain {
            continue;
        }
        // Insert a line above the reader and leave the other lines alone.
        rt.state.post().send(move |s: &mut State| {
            let mut answer = s.lyrics.sheet.as_ref().unwrap().as_ref().clone();
            let at = answer.lines[line - 2].start - Duration::from_millis(250);
            answer.lines.insert(
                line - 2,
                Line {
                    start: at,
                    text: "The next train".into(),
                },
            );
            s.lyrics.show(answer.into(), true);
        });
        for _ in 0..30 {
            rt.frame(1. / 120.);
            let (ink, y) = seen(&rt, &here);
            assert!(ink == 1. && (y - before).abs() < 1., "{ink} {y} {before}");
        }
        // Same printed words, other cue times: no new entrance.
        rt.state.post().send(move |s: &mut State| {
            let mut answer = s.lyrics.sheet.as_ref().unwrap().as_ref().clone();
            for row in &mut answer.lines {
                row.start += Duration::from_millis(60);
            }
            s.lyrics.show(answer.into(), true);
        });
        for _ in 0..24 {
            rt.frame(1. / 120.);
            let (ink, y) = seen(&rt, &here);
            assert!(ink == 1. && (y - before).abs() < 1., "{ink} {y} {before}");
        }
        // With two rows the line scales around a lower point. The outgoing
        // letters still belong on the first row until the new ones take over.
        if !side && !reduced {
            let (_, top) = seen(&rt, &here);
            rt.state.post().send(move |s: &mut State| {
                let mut answer = s.lyrics.sheet.as_ref().unwrap().as_ref().clone();
                answer.lines[line + 1].text =
                    "The small boat by the headland, turning in the sunlight".into();
                s.lyrics.show(answer.into(), true);
            });
            let mut steps = 0;
            for _ in 0..15 {
                rt.frame(1. / 120.);
                let (ink, y) = seen(&rt, &here);
                if ink > 0.05 {
                    assert!((top - y).abs() < 0.03, "{top} to {y} at {ink}");
                    steps += 1;
                }
            }
            assert!(steps > 2);
        }
    }
}

#[test]
fn only_the_same_sheet_can_carry_a_manual_line_to_the_page_and_back() {
    use featherplay_store::ReduceMotion;
    let _scope = HeadlessScopeGuard::enter();
    for (reduced, replace, plain) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (false, false, true),
        (true, false, true),
    ] {
        let mut s = crate::probe::start("still-library", true).unwrap();
        s.settings.nowplaying_side_open = false;
        s.settings.queue_open = true;
        s.settings.reduce_motion = if reduced {
            ReduceMotion::On
        } else {
            ReduceMotion::Off
        };
        s.player.as_mut().unwrap().playing = false;
        crate::queue::preview_lyrics(&mut s);
        let mut rt = with_lines(s, (1100., 800.));
        rt.update(move |s, _| {
            if plain {
                let mut sheet = Sheet::default();
                sheet.plain = (0..60).map(|i| format!("Verse {i}")).collect();
                install(s, sheet.into(), true);
            } else {
                motion::long_lines(s);
            }
            s.position_ms = 11_000;
        });
        arrive(&mut rt);
        let list = "lyrics-lines";
        let (x, y) = rt.find(list).unwrap();
        rt.wheel(x, y, if plain { -780. } else { -270. });
        arrive(&mut rt);
        assert_eq!(rt.find("lyrics-follow").is_some(), !plain);
        let mark = |rt: &Runtime<State>| {
            let [_, y, _, h] = rt.presented(list).unwrap().0;
            let rows = rt.elements().into_iter().filter_map(|e| {
                if !e.path.contains("/lyrics-lines/")
                    || e.exiting
                    || e.opacity * e.layer_opacity <= 0.
                {
                    return None;
                }
                let t = e.text?.strip_prefix("Verse ")?.parse::<usize>().ok()?;
                Some((t, e.rect[1] - y - h / 3.))
            });
            rows.min_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).unwrap()
        };
        let (line, dy) = mark(&rt);
        let snapshot = |rt: &Runtime<State>| {
            (
                rt.presented(list),
                rt.scroll_offset_f64(list),
                rt.state.lyrics.follow.bookmark(),
            )
        };
        let before = snapshot(&rt);
        assert!(line >= 14);
        rt.state.post().send(move |s: &mut State| {
            toggle(s);
            if replace {
                // In the same poll, another source wins the lookup.
                turned(s);
            }
        });
        arrive(&mut rt);
        assert!(on_page(&rt.state));
        assert_eq!(rt.find("lyrics-page-back").is_some(), !replace && !plain);
        if replace {
            continue;
        }
        let place = page_place(&rt.state).unwrap();
        let name = format!("Verse {line}");
        // A plain line also has an accessible label around the text and
        // its vertical padding. Compare the drawn text in both places.
        let at = rt
            .elements()
            .into_iter()
            .find(|e| {
                e.key.is_none()
                    && e.path.contains("/lyrics-page/")
                    && e.text.as_ref() == Some(&name)
            })
            .unwrap();
        let now = at.rect[1] - place.y - place.h * place.hold;
        assert!((now - dy).abs() < 1., "line {line}: {dy} to {now}");
        rt.frame(6.);
        assert_eq!(
            rt.find("lyrics-page-back").is_some(),
            !plain,
            "page resumed on a timer"
        );
        let large = rt.state.lyrics.mount.bookmark();
        rt.state.post().send(State::back);
        arrive(&mut rt);
        // The panel can start its own entrance after the song has left.
        for _ in 0..45 {
            if rt.presented(list).is_some_and(|(_, ink)| ink == 1.) {
                break;
            }
            rt.frame(1. / 60.);
        }
        assert_eq!(rt.presented(list).unwrap().1, 1.);
        assert_eq!(rt.find("lyrics-follow").is_some(), !plain);
        let (back, offset) = mark(&rt);
        let after = snapshot(&rt);
        assert!(
            back == line && (offset - dy).abs() < 1.,
            "line {line} at {dy} to {back} at {offset}, {before:?} via {large:?} to {after:?}, reduced {reduced}, plain {plain}"
        );
        rt.frame(5.1);
        arrive(&mut rt);
        assert!(rt.find("lyrics-follow").is_none());

        // Reopening the preferred page also works from the song on
        // the bar and its keyboard shortcut.
        if !plain {
            let (x, y) = rt.find(list).unwrap();
            rt.wheel(x, y, -430.);
            arrive(&mut rt);
            let (line, offset) = mark(&rt);
            assert_ne!(line, back, "must have left the page's old line");
            assert!(rt.find("lyrics-follow").is_some());
            if reduced {
                rt.click("bar-current");
            } else {
                press(&mut rt, Key::Text("f".into()));
            }
            arrive(&mut rt);
            assert!(on_page(&rt.state));
            assert!(rt.find("lyrics-page-back").is_some(), "resumed the voice");
            let via = rt.state.lyrics.mount.bookmark().unwrap();
            assert_eq!(via.line, line);
            assert!((via.offset - offset).abs() < 1.);
        }
    }
}

#[test]
fn the_lyrics_beside_the_song_lie_on_its_colour() {
    let _scope = HeadlessScopeGuard::enter();
    for dark in [true, false] {
        let mut s = crate::probe::start("still-now-playing", dark).unwrap();
        s.settings.lyrics_lrclib = true;
        let mut rt = crate::shell::app(s).headless_runtime((1280., 800.), Env::new(dark, 1.));
        rt.frame(0.);
        rt.click("queue-tab-lyrics");
        wait_lines(&mut rt);
        for kind in ["timed", "plain", "looking", "failed", "none"] {
            rt.update(|s, _| preview_words(s, kind));
            rt.frame(0.6);
            assert!(rt.find("lyrics-side").is_some());
            assert_eq!(grounds(&rt), [""; 0], "{kind}, dark: {dark}");
        }
        rt.click_by_role_in("lyrics-side", "button", "Search LRCLIB yourself");
        wait_for(&mut rt, "lyrics-match-0");
        assert_eq!(grounds(&rt), [""; 0], "choosing, dark: {dark}");
    }
}

#[test]
fn a_miss_allows_manual_search_in_the_side_tab_and_only_a_choice_offers_recovery() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-now-playing", true).unwrap();
    s.settings.lyrics_lrclib = true;
    s.settings.lyrics_word_timed = true;
    let mut rt = crate::probe::mount(s, (1280., 800.));
    rt.click("queue-tab-lyrics");
    wait_lines(&mut rt);
    rt.frame(0.6);
    // The lines stay in place when the last word provider returns empty.
    rt.update(|s, _| {
        s.lyrics.loading = Some(Job(s.transport.runtime.spawn(std::future::pending())));
    });
    rt.frame(0.);
    assert!(rt.find("lyrics-status-slot").is_some());
    assert!(rt.find("lyrics-status").is_none());
    let before = rt.find("lyric-0").unwrap().1;
    rt.update(|s, _| s.lyrics.loading = None);
    rt.frame(0.);
    assert!(rt.find("lyrics-status").is_some());
    assert!((rt.find("lyric-0").unwrap().1 - before).abs() < 0.1);
    rt.state.post().send(|s| preview_words(s, "looking"));
    rt.frame(1. / 60.);
    assert_eq!(view::status_text(&rt.state), "Finding lyrics…");
    assert_eq!(rt.presented("lyrics-wait").unwrap().1, 0.);
    for _ in 0..40 {
        rt.frame(1. / 60.);
    }
    assert_eq!(rt.presented("lyrics-wait").unwrap().1, 1.);
    rt.update(|s, _| install(s, Arc::new(Sheet::default()), true));
    rt.frame(0.);
    assert!(rt.find("lyrics-auto").is_none());
    assert!(rt.find("lyrics-retry").is_none());
    rt.click_by_role_in("lyrics-side", "button", "Search LRCLIB yourself");
    wait_for(&mut rt, "lyrics-match-0");
    rt.click("lyrics-none");
    wait_for(&mut rt, "lyrics-auto");
    assert_eq!(rt.state.page, Page::NowPlaying);
    assert!(rt.find("lyrics-choose").is_some());
    rt.click_by_role_in("lyrics-side", "button", "Use the automatic match");
    wait_for(&mut rt, "lyric-0");
    assert_eq!(rt.state.lyrics.choice().pick, None);
}

#[test]
fn size_shortcuts_step_only_visible_lyrics_and_leave_window_zoom_alone() {
    use featherplay_store::LyricsSize::{Large, Medium, Small};
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-lyrics", true).unwrap();
    let zoom = s.settings.zoom;
    let mut rt = crate::probe::mount(s, (1280., 800.));
    let command = |c| KeyEvent {
        key: Key::Command(c),
        mods: Mods::CMD,
    };
    rt.click("lyrics-menu");
    press(&mut rt, command('-'));
    assert_eq!(rt.state.settings.lyrics_size, Medium);
    press(&mut rt, Key::Escape);
    for (key, size) in [
        ('-', Small),
        ('-', Small),
        ('=', Medium),
        ('+', Large),
        ('=', Large),
        ('0', Medium),
    ] {
        press(&mut rt, command(key));
        assert_eq!(rt.state.settings.lyrics_size, size);
        assert_eq!(rt.state.settings.zoom, zoom);
    }
}

#[test]
fn full_screen_leaving_the_menu_returns_focus_to_the_menu() {
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-now-playing", true).unwrap();
    let mut rt = crate::probe::reduced(s, (799., 760.));
    rt.click("lyrics-menu");
    rt.update(|_, tx| tx.focus("lyrics-immersive", true));
    rt.frame(0.);
    assert_eq!(rt.presented_focus_key(), Some("lyrics-immersive"));
    rt.set_viewport((800., 760.), 1.);
    rt.frame(0.);
    rt.settle_all();
    assert_eq!(rt.presented_focus_key(), Some("lyrics-settings"));
    crate::probe::press(&mut rt, Key::Enter);
    assert!(rt.presented("lyrics-settings").is_some());
    press(&mut rt, Key::Down);
    assert_eq!(rt.presented_focus_key(), Some("lyrics-look-cover"));
}

#[test]
fn language_controls_explain_requests_and_retry_once_without_disabling_the_switch() {
    use lookup::Progress;
    let _scope = HeadlessScopeGuard::enter();
    for (preview, kind, key) in [
        ("reading-failed", None, "lyrics-romanization-toggle"),
        (
            "translation-failed",
            Some("en"),
            "lyrics-translation-toggle",
        ),
    ] {
        let mut s = crate::probe::start("still-lyrics", true).unwrap();
        s.settings.nowplaying_side_open = false;
        let mut rt = crate::probe::mount(s, (1100., 800.));
        rt.update(|s, _| preview_words(s, preview));
        arrive(&mut rt);
        assert!(matches!(
            lookup::progress(&rt.state, kind),
            Progress::Retry(_)
        ));
        assert!(
            rt.state.said().is_some(),
            "{preview} should have a short explanation"
        );
        rt.click(key);
        arrive(&mut rt);
        assert_eq!(lookup::progress(&rt.state, kind), Progress::Idle);
        assert!(rt.state.said().is_none());
        assert!(rt.state.settings.lyrics_translation && rt.state.settings.lyrics_romanization);
        rt.update(|s, _| lookup::preview_request(s, kind, true));
        arrive(&mut rt);
        assert!(rt.state.said().is_none(), "one notice per song");
        assert_eq!(lookup::progress(&rt.state, kind), Progress::Unavailable);
        rt.click(key);
        arrive(&mut rt);
        assert_eq!(rt.state.settings.lyrics_translation, kind.is_none());
        assert_eq!(rt.state.settings.lyrics_romanization, kind.is_some());
    }
}

#[test]
fn reopening_lyrics_during_a_pause_only_notifies_once_per_song() {
    use featherplay_controller::controller::UiEvent;

    let mut s = crate::probe::start("still-lyrics", true).unwrap();
    s.settings.nowplaying_side_open = false;
    preview_words(&mut s, "reading-paused");
    assert!(s.said().unwrap().contains("limiting requests"));
    s.dismiss_notice();
    // The last lyric surface closed, then reopened on the same song.
    clear(&mut s);
    sync(&mut s);
    preview_words(&mut s, "reading-paused");
    assert!(s.said().is_none());
    assert!(matches!(
        lookup::progress(&s, None),
        lookup::Progress::Retry(_)
    ));

    let mut next = s.player.clone().unwrap();
    next.current.as_mut().unwrap().id = TrackId("another".into());
    s.event(UiEvent::Player(next));
    preview_words(&mut s, "reading-paused");
    assert!(s.said().unwrap().contains("limiting requests"));
}

#[test]
fn a_retry_during_a_pause_explains_the_wait_and_can_turn_romanize_off() {
    use lookup::Progress;
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-lyrics", true).unwrap();
    s.settings.nowplaying_side_open = false;
    let mut rt = crate::probe::mount(s, (480., 720.));
    // Let the notice enter and leave through its real frames. Reading
    // state.said() alone also finds a queued message before it is clickable.
    let settle = |rt: &mut Runtime<State>| {
        for _ in 0..45 {
            rt.frame(1. / 60.);
        }
    };
    rt.update(|s, _| preview_words(s, "reading-paused"));
    settle(&mut rt);
    let first = lookup::progress(&rt.state, None);
    assert!(matches!(first, Progress::Retry(_)));
    assert!(rt.state.said().unwrap().contains("limiting requests"));
    rt.click("dismiss-notice");
    settle(&mut rt);
    assert!(rt.state.said().is_none());
    rt.click("lyrics-romanization-toggle");
    settle(&mut rt);
    assert!(rt.state.said().unwrap().contains("limiting requests"));
    assert_eq!(lookup::progress(&rt.state, None), first);
    // Pressed in More, whose panel would cover the message.
    rt.update(|s, _| {
        let Progress::Retry(id) = first else {
            unreachable!()
        };
        s.lyrics.menu = true;
        lookup::retry_translation(s, None, id);
        assert!(!s.lyrics.menu);
    });
    settle(&mut rt);
    assert!(rt.presented("notice-act").is_some());
    rt.click("notice-act");
    settle(&mut rt);
    assert!(!rt.state.settings.lyrics_romanization);
    assert!(rt.state.settings.lyrics_translation);
    assert_eq!(lookup::progress(&rt.state, None), Progress::Idle);
}

#[test]
fn a_pending_reading_can_be_cancelled_and_an_echo_is_not_an_error() {
    use lookup::Progress;
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-lyrics", true).unwrap();
    s.settings.nowplaying_side_open = false;
    let mut rt = crate::probe::mount(s, (480., 720.));
    rt.update(|s, _| preview_words(s, "reading-wait"));
    let dots = |rt: &Runtime<State>| {
        rt.elements().into_iter().any(|e| {
            e.key.as_deref() == Some("lyrics-romanization-toggle-waiting")
                && e.opacity * e.layer_opacity > 0.01
        })
    };
    rt.frame(0.02);
    rt.frame(0.08);
    assert!(!dots(&rt), "a fast answer must not flash the dots");
    arrive(&mut rt);
    assert_eq!(lookup::progress(&rt.state, None), Progress::Waiting);
    assert!(dots(&rt));
    rt.click("lyrics-romanization-toggle");
    arrive(&mut rt);
    assert_eq!(lookup::progress(&rt.state, None), Progress::Idle);
    assert!(!rt.state.settings.lyrics_romanization);
    rt.update(|s, _| preview_words(s, "translation-same"));
    arrive(&mut rt);
    assert_eq!(lookup::progress(&rt.state, Some("en")), Progress::Unchanged);
    assert!(rt.state.said().is_none());
}

#[test]
fn disabling_lyrics_closes_the_view_and_blocks_buttons_and_shortcuts() {
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-now-playing", true).unwrap();
    let mut rt = crate::probe::mount(s, (1280., 800.));
    assert!(rt.find("queue-tab-lyrics").is_some());
    assert!(rt.find("bar-lyrics").is_some());
    rt.click("bar-lyrics");
    assert_eq!(rt.state.page, Page::Lyrics);
    assert!(rt.state.lyrics.request.is_some());
    rt.update(|s, _| change(s, Change::Lyrics(false)));
    rt.frame(0.);
    rt.frame(0.5);
    assert_eq!(rt.state.page, Page::NowPlaying);
    assert!(rt.find("queue-tab-up-next").is_some());
    // The menu stays for what the page can do with the song.
    rt.click("lyrics-menu");
    rt.frame(0.5);
    assert!(rt.find("now-menu").is_some());
    for key in [
        "queue-tab-lyrics",
        "lyrics-immersive",
        "lyrics-translation-toggle",
        "lyrics-look-both",
        "lyrics-choose",
        "lyrics-copy",
    ] {
        assert!(rt.find(key).is_none(), "{key} is still available");
    }
    rt.click("lyrics-menu");
    rt.frame(0.5);
    // It keeps its place in the bar, and says why it does nothing.
    rt.click("bar-lyrics");
    assert_eq!(rt.state.page, Page::NowPlaying);
    let shortcut = rune::KeyEvent {
        key: Key::Command('l'),
        mods: rune::Mods::CMD,
    };
    rt.key(shortcut.clone());
    rt.key_up(shortcut);
    rt.frame(0.01);
    assert_eq!(rt.state.page, Page::NowPlaying);
    assert!(rt.state.lyrics.request.is_none());
}

#[test]
fn a_failed_lookup_retries_on_reopen_but_an_explicit_none_waits_for_automatic() {
    fn loaded(s: &mut State) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !ready(s) {
            assert!(
                std::time::Instant::now() < deadline,
                "fixture lookup stalled"
            );
            s.drain();
            std::thread::park_timeout(Duration::from_millis(2));
        }
    }

    let mut s = crate::probe::start("lyrics", true).unwrap();
    let original = s.lyrics.lines().to_vec();
    assert!(!original.is_empty());
    s.lyrics.cache.clear();
    install(&mut s, Arc::new(Sheet::failed()), true);
    assert_eq!(view::status_text(&s), "Couldn't load lyrics");
    sync(&mut s);
    assert!(ready(&s));
    s.navigate(Page::Home);
    s.back();
    loaded(&mut s);
    assert_eq!(s.lyrics.lines(), original);

    s.lyrics.nudge(-1);
    pick(&mut s, Some(LyricsPick::None));
    loaded(&mut s);
    s.navigate(Page::Home);
    s.back();
    assert!(ready(&s));
    assert!(s.lyrics.lines().is_empty());
    assert_eq!(view::status_text(&s), "No lyrics for this song");
    assert_eq!(s.lyrics.choice().pick, Some(LyricsPick::None));
    pick(&mut s, None);
    loaded(&mut s);
    assert_eq!(s.lyrics.lines(), original);
    assert_eq!(s.lyrics.timing, Timing::shifted(-500));
}

#[test]
fn words_stay_while_they_are_looked_up_again_and_when_that_fails() {
    let mut s = crate::probe::start("lyrics", true).unwrap();
    let shown = |s: &State| s.lyrics.sheet.clone().map(|sheet| Arc::as_ptr(&sheet));
    let mut plain = Sheet::default();
    plain.plain.push("Untimed".into());
    (plain.failed, plain.outage) = (true, true);
    let plain = Arc::new(plain);
    // "Try again", and a setting that asks others.
    let other: fn(&mut State) = |s| {
        s.settings.lyrics_word_timed ^= true;
        sync(s);
    };
    for again in [reload, other] {
        install(&mut s, plain.clone(), true);
        assert!(s.lyrics.later.is_none());
        again(&mut s);
        assert!(!ready(&s) && s.lyrics.later.is_none());
        assert_eq!(panel::status(&s), Match::Found);
        install(&mut s, Arc::new(Sheet::failed()), true);
        assert!(ready(&s) && s.lyrics.later.is_none());
        assert_eq!(shown(&s), Some(Arc::as_ptr(&plain)));
    }
    // Now everyone answers, and nobody has any. A choice of none is meant.
    reload(&mut s);
    install(&mut s, Arc::new(Sheet::default()), true);
    let sheet = s.lyrics.sheet.clone().unwrap();
    assert!(sheet.plain == plain.plain && !sheet.failed);
    install(&mut s, plain.clone(), true);
    reload(&mut s);
    let mut none = Sheet::default();
    none.picked = true;
    install(&mut s, Arc::new(none), true);
    assert_eq!(panel::status(&s), Match::Missing);

    // Without word timing the lines light up as a whole from then on.
    s.settings.lyrics_word_timed = true;
    sync(&mut s);
    install(
        &mut s,
        timed_sheet(&[("One", 0, 900), ("two", 900, 2000)]),
        true,
    );
    s.settings.lyrics_word_timed = false;
    sync(&mut s);
    install(&mut s, Arc::new(Sheet::failed()), true);
    let sheet = s.lyrics.sheet.clone().unwrap();
    assert_eq!((sheet.lines.len(), sheet.words.len()), (1, 0));
    install(&mut s, plain.clone(), true);
    s.lyrics.later = None;

    // A late answer cannot replace visible words, even with timing.
    let mut found = Sheet::default();
    found.plain.push("Other words".into());
    lookup::came_back(&mut s, Some(found.clone()));
    let sheet = s.lyrics.sheet.clone().unwrap();
    assert!(Arc::ptr_eq(&sheet, &plain));
    found.lines.push(Line {
        start: Duration::ZERO,
        text: "Other words".into(),
    });
    lookup::came_back(&mut s, Some(found.clone()));
    assert_eq!(shown(&s), Some(Arc::as_ptr(&plain)));
    install(&mut s, Arc::new(Sheet::failed()), true);
    lookup::came_back(&mut s, Some(found));
    assert_eq!(s.lyrics.lines().len(), 1);

    // Without any words an outage is told apart, and ends with the song's page.
    install(&mut s, Arc::new(Sheet::failed()), true);
    assert_eq!(view::status_text(&s), "Couldn't load lyrics");
    assert!(s.lyrics.later.is_none());
    let mut outage = Sheet::failed();
    outage.outage = true;
    install(&mut s, Arc::new(outage), true);
    assert_eq!(view::status_text(&s), "Lyrics are unavailable right now");
    assert!(s.lyrics.later.is_some());
    s.navigate(Page::Home);
    assert!(s.lyrics.later.is_none());
}

#[test]
fn cached_plain_lyrics_end_karaoke_without_leaving_immersive_or_restarting_it() {
    let mut s = crate::probe::start("lyrics", true).unwrap();
    s.lyrics.immersive = true;
    s.lyrics.karaoke = true;
    assert!(!s.lyrics.lines().is_empty());

    // Both results are already cached. No provider callback runs on either switch.
    let mut other = s.lyrics.request.clone().unwrap();
    other.words = !other.words;
    let mut plain = Sheet::default();
    plain.plain.push("Untimed".into());
    s.lyrics.cache.push_back((other.clone(), Arc::new(plain)));
    s.settings.lyrics_word_timed = other.words;
    sync(&mut s);
    assert!(ready(&s) && s.lyrics.lines().is_empty());
    assert!(immersive(&s));
    assert!(!s.lyrics.karaoke);
    s.settings.lyrics_word_timed = !other.words;
    sync(&mut s);
    assert!(ready(&s) && !s.lyrics.lines().is_empty());
    assert!(immersive(&s));
    assert!(!s.lyrics.karaoke);
}

#[test]
fn taps_fit_without_seeking_and_navigation_keeps_the_fit_for_line_clicks() {
    let mut s = crate::probe::start("lyrics", true).unwrap();
    motion::long_sheet(&mut s);
    s.lyrics.cache.clear();
    let sheet = s.lyrics.sheet.clone().unwrap();
    install(&mut s, sheet, true);
    s.lyrics.taps = Some(Vec::new());
    for (line, heard) in [(0, 2100), (30, 35100)] {
        s.position_ms = heard;
        let lyric = s.lyrics.lines()[line].start;
        tap_line(&mut s, lyric);
        assert_eq!(s.position_ms, heard);
        assert_eq!(s.lyrics.active(heard), Some(line));
    }
    let choice = s.lyrics.choice();
    assert!(choice.tapped);
    assert_eq!(choice.nudge_ms, 1000);
    assert!((choice.speed - 1.1).abs() < 1e-6);
    s.navigate(Page::Home);
    assert!(s.lyrics.taps.is_none());
    s.back();
    assert_eq!(s.page, Page::Lyrics);
    assert_eq!(s.lyrics.choice(), choice);
    press_line(&mut s, 2);
    assert_eq!(s.position_ms, 4330);
}

#[test]
fn a_late_replacement_waits_for_done_and_only_matching_anchors_keep_the_fit() {
    let mut s = crate::probe::start("lyrics", true).unwrap();
    for same_words in [true, false] {
        motion::long_sheet(&mut s);
        s.lyrics.taps = Some(Vec::new());
        s.position_ms = 2500;
        let lyric = s.lyrics.lines()[1].start;
        tap_line(&mut s, lyric);
        let mut replacement = Sheet::default();
        let mut anchor = s.lyrics.lines()[1].clone();
        if !same_words {
            anchor.text = "Different words".into();
        }
        replacement.lines.push(anchor);
        install(&mut s, Arc::new(replacement), true);
        assert_eq!(s.lyrics.lines().len(), 40);
        assert_eq!(s.lyrics.choice().nudge_ms, 500);
        finish_taps(&mut s);
        assert_eq!(s.lyrics.lines().len(), 1);
        assert_eq!(s.lyrics.choice().tapped, same_words);
        assert_eq!(s.lyrics.choice().nudge_ms, if same_words { 500 } else { 0 });
    }
}

#[test]
fn enter_taps_the_next_sung_line_and_escape_finishes_before_leaving_lyrics() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-lyrics", true).unwrap();
    s.settings.nowplaying_side_open = false;
    // Installing synthetic lines without a current request would exercise the
    // clock but silently skip the per-song save.
    let id = s.current().expect("frozen fixture track").id.clone();
    assert_eq!(s.lyrics.request.as_ref().unwrap().id, id);
    assert!(!s.lyrics.lines().is_empty());
    s.position_ms = 3200;
    let mut sheet = Sheet::default();
    let lines = [
        (1, "First"),
        (4, "  "),
        (5, "Second"),
        (8, ""),
        (30, "Third"),
    ];
    for (sec, value) in lines {
        sheet.lines.push(Line {
            start: Duration::from_secs(sec),
            text: value.into(),
        });
    }
    install(&mut s, Arc::new(sheet), true);
    let mut rt = crate::probe::mount(s, (1280., 800.));
    // The cover alone has no lines to tap, so they come.
    rt.click("bar-lyrics");
    arrive(&mut rt);
    assert_eq!(rt.state.page, Page::NowPlaying);
    rt.click("lyrics-menu");
    rt.click("lyrics-timing-open");
    rt.click("lyrics-tap");
    arrive(&mut rt);
    assert_eq!(rt.state.page, Page::Lyrics);
    assert!(rt.find("lyrics-tap-done").is_some());
    let heard = rt.state.position_ms;
    assert_eq!(heard, 3200);
    assert_eq!(rt.state.lyrics.active(heard), Some(0));
    press(&mut rt, Key::Enter);
    let taps = rt.state.lyrics.taps.as_ref().unwrap();
    assert_eq!(taps.len(), 1);
    assert_eq!(taps[0].lyric, Duration::from_secs(5));
    assert_eq!(taps[0].song, Duration::from_millis(heard));
    assert_eq!(rt.state.lyrics.timing, Timing::shifted(-1800));
    // A break is no line, and the button that the keyboard is on goes first.
    let keys = rt.elements().into_iter().filter_map(|e| e.key);
    let gap = keys.into_iter().find(|k| k.contains("-gap-")).unwrap();
    rt.click(&gap);
    assert_eq!(rt.state.position_ms, heard);
    rt.update(|_, tx| tx.focus("lyrics-reset", true));
    rt.frame(0.01);
    press(&mut rt, Key::Enter);
    assert!(rt.state.lyrics.taps.as_ref().unwrap().is_empty());
    let (page, _) = gap.split_once("-gap-").unwrap();
    rt.click(&format!("{page}-line-1"));
    assert_eq!(rt.state.lyrics.timing, Timing::shifted(-1800));
    press(&mut rt, Key::Escape);
    assert_eq!(rt.state.page, Page::Lyrics);
    assert_eq!(rt.state.current().unwrap().id, id);
    assert!(rt.state.lyrics.taps.is_none());
    assert_eq!(rt.state.position_ms, heard);
    assert_eq!(rt.state.lyrics.active(heard), Some(2));
    assert_eq!(rt.state.lyrics.choice().nudge_ms, heard as i32 - 5000);
    assert!(rt.state.lyrics.choice().tapped);
    rt.click("lyrics-menu");
    rt.click("lyrics-timing-open");
    rt.click("lyrics-reset");
    assert_eq!(rt.state.lyrics.choice(), LyricsChoice::default());
    rt.click("lyrics-tap");
    rt.click("lyrics-immersive");
    assert!(immersive(&rt.state) && rt.state.lyrics.taps.is_some());
    rt.click("lyrics-tap-done");
    assert!(immersive(&rt.state) && rt.state.lyrics.taps.is_none());
}

#[test]
fn a_miss_gives_the_page_to_the_cover_and_a_press_looks_again() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-lyrics", true).unwrap();
    s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    s.settings.nowplaying_side_open = false;
    let mut rt = with_lines(s, (1100., 760.));
    arrive(&mut rt);
    let cover = |rt: &Runtime<State>| rt.presented("now-cover").unwrap().0;
    let small = cover(&rt);

    rt.update(|s, _| install(s, Arc::new(Sheet::default()), true));
    rt.frame(0.);
    rt.frame(0.05);
    let half = cover(&rt);
    arrive(&mut rt);
    let large = cover(&rt);
    assert!(
        small[2] < half[2] && half[2] < large[2],
        "{small:?} {half:?} {large:?}"
    );
    let explains = |rt: &Runtime<State>, why: &str| {
        assert!(rt.find("now-none").is_none() && rt.find("now-line").is_none());
        assert!(
            rt.accessibility_tree().nodes.iter().any(|(_, node)| {
                node.author_id() == Some("song-lyrics") && node.description() == Some(why)
            }),
            "{why}"
        );
    };
    explains(&rt, "No lyrics for this song");
    // There is nothing to show, and the Lyrics button says so.
    rt.click("bar-lyrics");
    arrive(&mut rt);
    assert_eq!((rt.state.page, cover(&rt)), (Page::Lyrics, large));

    rt.update(|s, _| install(s, Arc::new(Sheet::failed()), true));
    rt.frame(0.);
    explains(&rt, "Couldn't load lyrics");
    rt.click("bar-lyrics");
    wait_lines(&mut rt);
    arrive(&mut rt);
    assert_eq!(cover(&rt), small);

    // A press on the cover goes back.
    rt.click("now-cover");
    arrive(&mut rt);
    assert_eq!(rt.state.page, Page::Home);
    // The Lyrics button opens the lines, and leaves you where you were.
    for page in [Page::Lyrics, Page::Home] {
        rt.click("bar-lyrics");
        arrive(&mut rt);
        assert_eq!(rt.state.page, page);
    }
    rt.click("bar-cover");
    arrive(&mut rt);
    assert!(showing(&rt.state), "returning forgot the session choice");
    let shortcut = KeyEvent {
        key: Key::Command('l'),
        mods: Mods::CMD,
    };
    press(&mut rt, shortcut.clone());
    arrive(&mut rt);
    assert_eq!(rt.state.page, Page::NowPlaying);
    assert_eq!(cover(&rt), large);
    let left = rt.elements();
    let left = left.iter().filter_map(|e| e.key.as_deref());
    let left: Vec<_> = left.filter(|k| k.starts_with("lyrics-page")).collect();
    assert!(left.is_empty(), "words over the cover: {left:?}");
    // The switch brings the words back.
    rt.click("song-lyrics");
    arrive(&mut rt);
    assert_eq!(rt.state.page, Page::Lyrics);

    // Up next takes their place in this window. The button and its key put it
    // away again, also from the library, and half-way.
    let words = |rt: &Runtime<State>| {
        let all = rt.elements();
        let mut keys = all.iter().filter_map(|e| e.key.as_deref());
        keys.any(|k| k.starts_with("lyrics-page-") && k.contains("-line-"))
    };
    assert!(words(&rt));
    rt.click("queue");
    arrive(&mut rt);
    assert!(!words(&rt) && rt.find("queue-panel").is_some());
    rt.click("bar-lyrics");
    arrive(&mut rt);
    assert!(words(&rt) && rt.find("queue-panel").is_none());
    rt.click("queue");
    rt.frame(0.02);
    rt.frame(0.05);
    press(&mut rt, shortcut.clone());
    arrive(&mut rt);
    assert!(words(&rt) && rt.find("queue-panel").is_none());
    rt.click("queue");
    arrive(&mut rt);
    rt.click("song-back");
    arrive(&mut rt);
    rt.click("bar-lyrics");
    rt.frame(0.02);
    assert_eq!(
        rt.state.scene.card().value(),
        0.,
        "Up next flew over the page"
    );
    arrive(&mut rt);
    assert!(words(&rt) && rt.state.page == Page::Lyrics);
}

#[test]
fn up_next_takes_the_language_controls_away_without_moving_more() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-lyrics", true).unwrap();
    s.settings.nowplaying_side_open = false;
    s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    let mut rt = with_lines(s, (1100., 760.));
    arrive(&mut rt);
    let button = "lyrics-translation-toggle";
    let at = rt.presented(button).unwrap().0;
    let group = |rt: &Runtime<State>| {
        let [x, y, w, h] = rt.presented("now-tools").unwrap().0;
        ["lyrics-immersive", "lyrics-menu"].map(|key| {
            let [a, b, ..] = rt.presented(key).unwrap().0;
            [a - x, b - y, w, h]
        })
    };
    let before = group(&rt);
    let turn = |rt: &mut Runtime<State>| {
        let [x, y, w, h] = rt.presented("queue").unwrap().0;
        let (x, y) = (x + w * 0.5, y + h * 0.5);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    };
    let ink = |rt: &Runtime<State>| {
        let node = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(button))?;
        assert_eq!(node.rect, at);
        Some(node.opacity)
    };
    turn(&mut rt);
    rt.frame(0.);
    let mut last = ink(&rt).unwrap();
    assert!(last > 0.9);
    for _ in 0..40 {
        rt.frame(1. / 60.);
        assert_eq!(group(&rt), before);
        let now = ink(&rt).unwrap_or_default();
        assert!(now <= last && last - now < 0.6, "exit {last} to {now}");
        last = now;
    }
    assert!(ink(&rt).is_none());
    assert!(rt.find(button).is_none());

    // Turn the card twice while it is moving, and let it go back.
    for n in 0..60 {
        if [0, 3, 6].contains(&n) {
            turn(&mut rt);
        }
        rt.frame(1. / 60.);
        assert_eq!(group(&rt), before, "at {n}");
        let now = ink(&rt).unwrap_or_default();
        assert!((now - last).abs() < 0.6, "at {n}: {last} to {now}");
        last = now;
    }
    assert_eq!((last, rt.state.scene.card().value()), (1., 0.));

    // An answer while the card leaves comes to the very same place.
    let sheet = rt.state.lyrics.sheet.clone().unwrap();
    rt.state.post().send(|s: &mut State| s.lyrics.sheet = None);
    rt.click("queue");
    arrive(&mut rt);
    turn(&mut rt);
    for n in 0..60 {
        if n == 3 {
            let sheet = sheet.clone();
            rt.state
                .post()
                .send(move |s: &mut State| s.lyrics.show(sheet, true));
        }
        rt.frame(1. / 60.);
        assert_eq!(group(&rt), before);
        let _ = ink(&rt);
    }
    assert_eq!(ink(&rt), Some(1.));
    let views = rt.stats.commits;
    arrive(&mut rt);
    assert_eq!(rt.stats.commits, views, "it goes on drawing");
}

#[test]
fn timing_buttons_are_visible_with_glass() {
    let _scope = HeadlessScopeGuard::enter();
    for glass in [false, true] {
        let mut s = crate::probe::start("still-lyrics", true).unwrap();
        s.settings.nowplaying_side_open = false;
        s.settings.lyrics_lrclib = true;
        s.settings.frosted_glass = glass;
        sync(&mut s);
        let mut rt = with_lines(s, (1280., 800.));
        rt.set_renderer_kind(rune::RendererKind::Gpu);
        rt.set_render_tier(Some(rune::RenderTier::HardwareGpu));
        arrive(&mut rt);
        assert_eq!(rt.state.frosted.get(), glass);
        rt.click("lyrics-menu");
        arrive(&mut rt);
        rt.click("lyrics-timing-open");
        for _ in 0..60 {
            rt.frame(1. / 60.);
        }
        let buttons = [
            "lyrics-sooner",
            "lyrics-later",
            "lyrics-tap",
            "lyrics-reset",
            "lyrics-tap-done",
        ];
        let ink = buttons.map(|key| {
            let e = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap();
            e.opacity * e.layer_opacity
        });
        assert!(
            ink.iter().all(|i| *i > 0.9),
            "glass {glass}, buttons {ink:?}"
        );
    }
}

#[test]
fn the_title_and_the_timing_strip_stay_in_the_window() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-lyrics", true).unwrap();
    s.settings.nowplaying_side_open = false;
    let track = s.player.as_mut().unwrap().current.as_mut().unwrap();
    track.title = "A long name of a song ".repeat(14);
    track.artists[0].name = "A long name ".repeat(25);
    s.settings.lyrics_lrclib = true;
    sync(&mut s);
    let mut rt = with_lines(s, (1280., 800.));
    rt.click("lyrics-menu");
    rt.click("lyrics-timing-open");
    // With the words, with the cover alone, and where there are no words.
    for look in 0..3 {
        if look == 1 {
            rt.click("bar-lyrics");
        }
        for (w, h) in [
            (480., 600.),
            // The smallest window at 150 %.
            (480., 400.),
            (799., 600.),
            (800., 400.),
            (1100., 760.),
            (1568., 480.),
        ] {
            rt.set_viewport((w, h), 1.);
            arrive(&mut rt);
            if look == 2 {
                rt.update(|s, _| install(s, Arc::new(Sheet::default()), true));
                arrive(&mut rt);
            }
            let foot = rt.presented("player-bar").unwrap().0[1];
            let at = |key: &str| rt.presented(key).map(|at| at.0);
            let name = format!("look {look} at {w} by {h}");
            for key in [
                "now-title",
                "now-artist",
                "now-from",
                "now-tools",
                "lyrics-timing",
            ] {
                let Some([x, y, wide, tall]) = at(key) else {
                    continue;
                };
                let inside = x >= 0. && y >= 0. && x + wide <= w && y + tall <= foot;
                assert!(inside, "{key}, {name}: {:?}, the bar at {foot}", at(key));
            }
            assert!(at("now-title").is_some(), "{name}");
            assert!(
                at("now-line").is_none() && at("now-none").is_none(),
                "{name}"
            );
            let Some([x, y, wide, tall]) = at("lyrics-timing") else {
                assert!(look == 2, "no strip, {name}");
                rt.click("lyrics-menu");
                arrive(&mut rt);
                assert!(rt.find("lyrics-choose").is_some(), "{name}");
                press(&mut rt, Key::Escape);
                arrive(&mut rt);
                continue;
            };
            let [left, _, width, _] = at("play").unwrap();
            let offset = x + wide / 2. - (left + width / 2.);
            assert!(offset.abs() <= 1., "{name}: strip off Play by {offset}");
            if look == 0 {
                let page = page_place(&rt.state).unwrap();
                assert!(page.y + page.h <= y, "{name}: words under the strip at {y}");
            }
            // One row, or two with as much in each.
            let row = |key: &str| at(key).unwrap()[1];
            let rows = ["lyrics-later", "lyrics-tap", "lyrics-tap-done"].map(row);
            assert!(row("lyrics-sooner") == rows[0] && rows[1] == rows[2]);
            assert_eq!(rows[0] == rows[1], w >= 800., "{name}: {rows:?}");
            assert!(at("now-tools").is_some());
            for key in ["now-title", "now-artist", "now-from", "now-tools"] {
                let Some([a, b, c, d]) = at(key) else {
                    continue;
                };
                let apart = x + wide <= a || a + c <= x || y + tall <= b || b + d <= y;
                assert!(apart, "the strip lies on {key}, {name}");
            }
        }
    }
}

#[test]
fn answers_during_a_line_change_keep_the_sung_words_on_the_page_and_in_mini() {
    use featherplay_store::ReduceMotion;
    let _scope = HeadlessScopeGuard::enter();
    for mini in [false, true] {
        for reduced in [false, true] {
            let mut s = crate::probe::start("still-lyrics", true).unwrap();
            s.settings.reduce_motion = if reduced {
                ReduceMotion::On
            } else {
                ReduceMotion::Off
            };
            s.settings.lyrics_translation = true;
            s.settings.nowplaying_side_open = false;
            s.player.as_mut().unwrap().playing = false;
            let mut rt = if mini {
                s.hidden = true;
                s.settings.mini_lyrics = true;
                crate::mini::toggle(&mut s);
                crate::mini::runtime(s)
            } else {
                with_lines(s, (1100., 760.))
            };
            rt.update(|s, _| motion::long_lines(s));
            let top = |rt: &Runtime<State>| {
                rt.elements()
                    .into_iter()
                    .find(|e| e.text.as_deref() == Some("Verse 11"))
                    .unwrap()
                    .rect[1]
            };
            for ms in [20, 100, 300] {
                rt.update(|s, tx| {
                    s.position_ms = 10_000;
                    s.lyrics.extra.translated = Default::default();
                    s.lyrics.extra.revision += 1;
                    tx.request_poll();
                });
                arrive(&mut rt);
                rt.update(|s, tx| {
                    s.position_ms = 12_000;
                    tx.request_poll();
                });
                rt.frame(0.);
                let start = top(&rt);
                rt.frame(ms as f64 / 1000.);
                let before = top(&rt);
                let context = format!("mini={mini}, reduced={reduced}, {ms} ms");
                assert!(
                    reduced || before < start,
                    "{context}: no travel from {start} to {before}"
                );
                rt.update(|s, tx| {
                    s.lyrics.extra.translated = vec![Some("Meaning".into()); 40].into();
                    s.lyrics.extra.revision += 1;
                    tx.request_poll();
                });
                rt.frame(0.);
                let after = top(&rt);
                assert!(
                    (before - after).abs() < 0.1,
                    "{context}: {before} -> {after}"
                );
                arrive(&mut rt);
                assert!(
                    rt.elements()
                        .iter()
                        .any(|e| e.text.as_deref() == Some("Meaning"))
                );
            }
        }
    }
}

#[test]
fn cached_mini_lines_wait_only_for_a_quick_second_skip() {
    use featherplay_controller::controller::UiEvent;
    let _scope = HeadlessScopeGuard::enter();
    for reduced in [false, true] {
        let mut s = crate::probe::start("still-mini-player", true).unwrap();
        s.settings.mini_lyrics = true;
        sync(&mut s);
        crate::probe::wait(&mut s, |s| Ok(ready(s))).unwrap();
        let mut rt = crate::probe::mount(s, (1100., 800.));
        rt.set_system_reduced_motion(reduced);
        rt.frame(1.);
        assert_eq!(rt.state.wheel.reduced.get(), reduced);
        let skip = |rt: &mut Runtime<State>, text: &'static str| {
            rt.update(move |s, _| {
                let mut player = s.player.clone().unwrap();
                let track = player.current.as_mut().unwrap();
                track.id.0 = format!("cached-{text}");
                let mut request = s.lyrics.request.clone().unwrap();
                request.id = track.id.clone();
                let sheet = timed_sheet(&[(text, 0, 4_000)]);
                s.lyrics.cache.push_back((request, sheet));
                player.position = Duration::from_secs(1);
                s.event(UiEvent::Player(player));
                sync(s);
                assert!(ready(s));
                assert_eq!(s.lyrics.lines()[0].text, text);
            });
            rt.frame(0.);
        };
        let ink = |rt: &Runtime<State>, name: &str| {
            rt.elements()
                .into_iter()
                .filter(|e| {
                    e.path.contains("mini-player")
                        && e.text.as_deref() == Some(name)
                        && e.label.is_none()
                })
                .map(|e| e.opacity * e.layer_opacity)
                .fold(0., f32::max)
        };
        skip(&mut rt, "Harbour");
        let mut faded = false;
        for _ in 0..10 {
            rt.frame(0.01);
            faded |= (0.01..0.99).contains(&ink(&rt, "Harbour"));
        }
        assert!(faded, "cut to cached words, reduced {reduced}");
        assert!(ink(&rt, "Harbour") > 0.);
        rt.frame(0.09);
        skip(&mut rt, "North");
        rt.frame(0.10);
        assert_eq!(ink(&rt, "North"), 0., "quick skip, reduced {reduced}");
        rt.frame(0.05);
        rt.frame(0.06);
        assert!(ink(&rt, "North") > 0.);
        rt.frame(0.6);
        assert_eq!(ink(&rt, "North"), 1.);
        assert_eq!(ink(&rt, "Harbour"), 0.);
    }
}

#[test]
fn the_mini_player_glows_when_the_page_does() {
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-lyrics", true).unwrap();
    let mut rt = with_lines(s, (1100., 760.));
    let glows = |rt: &Runtime<State>| MiniLines::new(&rt.state).effects;
    assert!(glows(&rt));
    rt.update(|s, _| s.settings.lyrics_effects = false);
    assert!(!glows(&rt));
    rt.update(|s, _| {
        s.settings.lyrics_effects = true;
        s.settings.renderer = featherplay_store::Renderer::Software;
    });
    assert!(!glows(&rt));
}

#[test]
fn lines_are_only_sent_out_where_what_comes_back_can_be_read() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-lyrics", true).unwrap();
    s.settings.nowplaying_side_open = false;
    s.settings.lyrics_translation = true;
    let mut rt = with_lines(s, (1100., 760.));
    let asks = |rt: &Runtime<State>| lookup::wanted(&rt.state).is_some();
    assert!(asks(&rt));
    // Cover needs the lookup result, but never a translation of its own.
    rt.click("bar-lyrics");
    arrive(&mut rt);
    assert!(rt.state.lyrics.request.is_some() && !asks(&rt));
    rt.click("bar-lyrics");
    arrive(&mut rt);
    assert!(asks(&rt));
    // Up next has their place, until the window has room for both.
    rt.click("queue");
    arrive(&mut rt);
    assert!(!asks(&rt));
    rt.set_viewport((1600., 800.), 1.);
    arrive(&mut rt);
    assert!(asks(&rt));

    // As a sheet it lies over them, and no shortcut reaches through it. It
    // stays open as the window becomes narrow.
    rt.set_viewport((480., 600.), 1.);
    arrive(&mut rt);
    assert!(rt.state.queue_sheet_open() && !asks(&rt));
    let size = rt.state.settings.lyrics_size;
    for key in [
        Key::Text("t".into()),
        Key::Text("w".into()),
        Key::Function(11),
    ] {
        press(&mut rt, key);
    }
    let larger = KeyEvent {
        key: Key::Command('+'),
        mods: Mods::CMD,
    };
    press(&mut rt, larger);
    let s = &rt.state;
    assert!(s.settings.lyrics_translation && s.settings.lyrics_size == size);
    assert!(!s.lyrics.karaoke && !s.lyrics.immersive && s.queue_sheet_open());
    press(&mut rt, Key::Escape);
    assert!(!rt.state.queue_sheet_open() && rt.state.page == Page::Lyrics);
    arrive(&mut rt);
    assert!(asks(&rt));

    // The bar's button takes the sheet away too, and stays on the page.
    rt.update(|s, _| s.toggle_queue());
    arrive(&mut rt);
    rt.click("bar-lyrics");
    arrive(&mut rt);
    assert!(!rt.state.queue_sheet_open() && rt.state.page == Page::Lyrics);
    assert!(asks(&rt));

    // Opened in the narrow window it stays as that becomes wide, beside them.
    press(&mut rt, Key::Text("u".into()));
    arrive(&mut rt);
    assert!(rt.state.queue_sheet_open() && !asks(&rt));
    rt.set_viewport((1600., 800.), 1.);
    arrive(&mut rt);
    assert!(rt.state.queue_visible() && !rt.state.queue_sheet_open() && asks(&rt));
}

#[test]
fn the_first_frame_after_a_resize_has_the_words_in_the_new_window() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-lyrics", true).unwrap();
    s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    s.settings.nowplaying_side_open = false;
    let mut rt = with_lines(s, (1920., 1080.));
    arrive(&mut rt);
    for (size, full) in [
        ([799., 600.], false),
        ([1920., 1080.], false),
        ([1920., 760.], false),
        ([480., 600.], false),
        ([2560., 1440.], true),
        ([480., 600.], false),
    ] {
        if full != immersive(&rt.state) {
            press(&mut rt, Key::Function(11));
            assert_eq!(immersive(&rt.state), full);
        }
        rt.set_viewport(size.into(), 1.);
        rt.frame(1. / 60.);
        let place = page_place(&rt.state).unwrap();
        assert_eq!(place.window, size);
        let line = line_key(&rt).unwrap();
        let [x, _, width, _] = rt.presented(&line).unwrap().0;
        assert!(x < size[0] && x + width > 0., "{line} at {x} in {size:?}");
    }

    // At maximum zoom the header shares a short window with three scripts.
    for size in featherplay_store::LyricsSize::ALL {
        rt.set_viewport((1440., 900.), 1.);
        rt.update(|s, _| {
            s.settings.zoom = 150;
            s.settings.lyrics_size = size;
            preview_words(s, "scripts");
            s.position_ms = 29_500;
        });
        arrive(&mut rt);
        rt.set_viewport((720., 600.), 1.);
        rt.frame(1. / 60.);
        let place = page_place(&rt.state).unwrap();
        let i = sung(&rt.state).0.unwrap();
        let (key, _) = built(&rt, &format!("-line-{i}"));
        let original = &rt.state.lyrics.lines()[i].text;
        let mut rows = rt.elements().into_iter().filter(|e| {
            e.path.contains(&key)
                && e.text
                    .as_deref()
                    .is_some_and(|t| original.starts_with(t) && !t.is_empty())
        });
        let [_, y, _, h] = rows.next().expect("first sung row").rect;
        assert!(
            y >= place.y && y + h <= place.y + place.h,
            "{size:?}: {y} in {place:?}"
        );
    }
}

/// The song's page with Up next open on it.
fn with_next(size: (f32, f32)) -> Runtime<State> {
    let mut s = crate::probe::start("still-lyrics", true).unwrap();
    s.settings.nowplaying_side_open = false;
    s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    let mut rt = with_lines(s, size);
    rt.update(|s, _| s.toggle_queue());
    arrive(&mut rt);
    rt
}

#[test]
fn enter_taps_no_line_that_a_resize_took_away() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = with_next((1600., 800.));
    rt.update(|s, _| motion::long_lines(s));
    rt.update(|s, _| s.position_ms = 3200);
    rt.click("lyrics-menu");
    rt.click("lyrics-timing-open");
    rt.click("lyrics-tap");
    arrive(&mut rt);
    assert!(line_key(&rt).is_some() && rt.state.lyrics.taps.is_some());
    let choice = rt.state.lyrics.choice();
    rt.set_viewport((1100., 760.), 1.);
    rt.frame(0.);
    assert!(line_key(&rt).is_none());
    press(&mut rt, Key::Enter);
    arrive(&mut rt);
    assert_eq!(rt.state.lyrics.choice(), choice, "a tap on no line");
    assert!(rt.state.lyrics.taps.is_none() && rt.find("lyrics-sooner").is_some());
}

fn taps(rt: &Runtime<State>) -> usize {
    rt.state.lyrics.taps.as_ref().unwrap().len()
}

/// Romanized and translated rows for these lines, as if they had been asked for.
fn add(
    s: &mut State,
    latin: impl Fn(usize) -> Option<String>,
    other: impl Fn(usize) -> Option<String>,
) {
    s.settings.lyrics_romanization = true;
    s.settings.lyrics_translation = true;
    let target = lookup::language(&s.settings.lyrics_translation_target);
    lookup::answer(s, None, latin);
    lookup::answer(s, Some(target), other);
}

/// The song's page while it times these lines, a second apart from the first.
/// What is added to a line stands under it.
fn tapping(
    size: (f32, f32),
    at: u64,
    lines: &[&str],
    added: Option<(usize, [&str; 2])>,
) -> Runtime<State> {
    let mut s = crate::probe::start("still-lyrics", true).unwrap();
    s.settings.nowplaying_side_open = false;
    s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    s.settings.lyrics_size = featherplay_store::LyricsSize::Large;
    let mut rt = with_lines(s, size);
    let lines: Vec<_> = (1..).zip(lines.iter().copied()).collect();
    show_lines(&mut rt, &lines);
    rt.update(|s, _| {
        s.position_ms = at;
        if let Some((line, [latin, other])) = added {
            add(
                s,
                |i| (i == line).then(|| latin.into()),
                |i| (i == line).then(|| other.into()),
            );
        }
    });
    rt.frame(1.);
    rt.click("lyrics-menu");
    rt.click("lyrics-timing-open");
    rt.click("lyrics-tap");
    rt
}

#[test]
fn enter_taps_only_a_line_that_is_seen() {
    let _scope = HeadlessScopeGuard::enter();
    // The lines are still on their way in, from under Up next.
    let mut rt = with_next((1100., 760.));
    let lines: Vec<_> = (1..18).map(|at| (at, "Short")).collect();
    show_lines(&mut rt, &lines);
    rt.update(|s, _| s.position_ms = 3200);
    rt.click("lyrics-menu");
    rt.click("lyrics-timing-open");
    rt.click("lyrics-tap");
    let choice = rt.state.lyrics.choice();
    press(&mut rt, Key::Enter);
    assert_eq!((taps(&rt), rt.state.lyrics.choice()), (0, choice), "coming");
    arrive(&mut rt);
    press(&mut rt, Key::Enter);
    assert_eq!(taps(&rt), 1, "there");

    // They come under a small cover that is still in their place.
    let mut rt = tapping((480., 760.), 0, &["Short"; 17], None);
    rt.click("lyrics-tap-done");
    rt.click("bar-lyrics");
    arrive(&mut rt);
    rt.click("lyrics-menu");
    rt.click("lyrics-timing-open");
    rt.click("lyrics-tap");
    for frame in 0..12 {
        press(&mut rt, Key::Enter);
        assert_eq!(taps(&rt), 0, "frame {frame}");
        rt.frame(1. / 60.);
    }
    arrive(&mut rt);
    press(&mut rt, Key::Enter);
    assert_eq!(taps(&rt), 1, "under the cover's foot");

    // A long next line waits until it is sung.
    let mut rt = full_screen();
    let long = vec!["\u{643}\u{644}\u{645}\u{627}\u{62a}"; 150].join(" ");
    let lines = [(14, &*long), (18, &*long), (22, "Short"), (26, "Short")];
    show_lines(&mut rt, &lines);
    rt.update(|s, _| s.lyrics.taps = Some(Vec::new()));
    for (at, names, count) in [(15, "line-0", 0), (23, "line-2 line-3", 1)] {
        assert_eq!(names_at(&mut rt, at), names);
        press(&mut rt, Key::Enter);
        assert_eq!(taps(&rt), count, "at {at} s");
    }
}

/// A line that is built: its key and its place.
fn built(rt: &Runtime<State>, name: &str) -> (String, [f32; 4]) {
    let mut all = rt.elements().into_iter();
    let line = all.find(|e| e.key.as_ref().is_some_and(|k| k.ends_with(name)));
    line.map(|e| (e.key.unwrap(), e.rect)).unwrap()
}

#[test]
fn enter_taps_the_next_line_whichever_has_the_focus() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = tapping((480., 600.), 3200, &["Short"; 40], None);
    rt.frame(1.);
    rt.frame(1.);
    let (line, _) = built(&rt, "-line-2");
    rt.update(|_, tx| tx.focus(&line, true));
    for at in 4..=7 {
        rt.update(|s, _| s.position_ms = at * 1000 + 200);
        rt.frame(1.);
        rt.frame(1.);
    }
    rt.update(|_, tx| assert_eq!(tx.focused(), Some(&*line)));
    let enter = KeyEvent::from(Key::Enter);
    rt.key(enter.clone());
    rt.frame(0.01);
    // Held, it repeats, over the time of the line after that one too.
    rt.update(|s, _| s.position_ms = 8500);
    rt.repeat_key(enter.clone());
    rt.key_up(enter);
    rt.frame(0.01);
    let choice = rt.state.lyrics.choice();
    assert_eq!((taps(&rt), choice.nudge_ms), (1, -800), "the line at 8 s");
}

#[test]
fn a_press_that_changed_its_meaning_does_nothing() {
    use rune::a11y::Action::Click;
    let _scope = HeadlessScopeGuard::enter();
    for size in [(480., 600.), (1280., 720.)] {
        let mut rt = tapping(size, 6200, &["Short"; 20], None);
        // Hold the next line, once everything has come to rest.
        let hold = |rt: &mut Runtime<State>| {
            rt.frame(1.);
            rt.frame(1.);
            let (_, [x, y, _, h]) = built(rt, "-line-6");
            let at = (x + 15., y + h / 2.);
            rt.pointer_down(at.0, at.1);
            rt.frame(0.01);
            at
        };
        let let_go = |rt: &mut Runtime<State>, (x, y): (f32, f32)| {
            rt.pointer_up(x, y);
            rt.frame(0.01);
        };
        let at = hold(&mut rt);
        press(&mut rt, Key::Escape);
        let_go(&mut rt, at);
        assert_eq!(rt.state.position_ms, 6200, "a tap sought in {size:?}");

        // One that is let go elsewhere takes nothing from a screen reader.
        rt.update(|s, _| s.lyrics.taps = Some(Vec::new()));
        hold(&mut rt);
        press(&mut rt, Key::Escape);
        let_go(&mut rt, (1., 1.));
        let (line, _) = built(&rt, "-line-5");
        assert!(rt.accessibility_action(&line, Click, None));
        rt.frame(0.01);
        assert_eq!(rt.state.position_ms, 6030, "in {size:?}");

        rt.update(|s, _| s.position_ms = 6200);
        rt.click("lyrics-menu");
        rt.click("lyrics-timing-open");
        let at = hold(&mut rt);
        let sync = |rt: &mut Runtime<State>| {
            let mut there = false;
            rt.update(|_, tx| there = tx.focused() == Some("lyrics-tap"));
            there
        };
        for _ in 0..8 {
            if !sync(&mut rt) {
                press(&mut rt, Key::Tab);
            }
        }
        assert!(sync(&mut rt));
        press(&mut rt, Key::Enter);
        let_go(&mut rt, at);
        assert_eq!(taps(&rt), 0, "a seek was saved in {size:?}");

        // The next one counts, by finger too.
        for (phase, time) in [(TouchPhase::Started, 0.), (TouchPhase::Ended, 0.05)] {
            rt.touch(1, phase, at.0, at.1, rt.clock() + time);
            rt.frame(0.05);
        }
        assert_eq!(taps(&rt), 1, "in {size:?}");
    }
}

#[test]
fn only_lines_above_the_timing_strip_can_be_tapped() {
    let _scope = HeadlessScopeGuard::enter();
    let settle = |rt: &mut Runtime<State>| {
        for _ in 0..4 {
            rt.frame(1.);
        }
    };
    let mut lines = ["X"; 28];
    // Lines that say the same get the same rows.
    lines[6] = "Y";

    // Nothing level with the strip takes a tap, even beside it.
    let mut rt = tapping((740., 600.), 6200, &lines, None);
    settle(&mut rt);
    let strip = built(&rt, "lyrics-timing").1;
    assert!(strip[0] > 60.);
    rt.pointer_down(30., strip[1] + 16.);
    rt.pointer_up(30., strip[1] + 16.);
    rt.frame(0.01);
    assert_eq!(taps(&rt), 0);
    rt.click(&built(&rt, "-line-6").0);
    assert_eq!(taps(&rt), 1);

    // Enter reads the first row even if its translation runs past the clip.
    let added = [
        "one two three four five six seven eight nine",
        &["other"; 14].join(" "),
    ];
    let before = ["example"; 12].join(" ");
    lines[5] = &before;
    let mut rt = tapping((480., 600.), 6200, &lines, Some((6, added)));
    settle(&mut rt);
    let [_, y, _, h] = built(&rt, "-line-6").1;
    let edge = built(&rt, "lyrics-timing").1[1];
    assert!(y < edge && y + h > edge, "{y} + {h}, strip at {edge}");
    press(&mut rt, Key::Enter);
    assert_eq!(taps(&rt), 1);

    // Behind the strip it can't be read.
    let long = ["example"; 47].join(" ");
    (lines[5], lines[6]) = (&long, "example example example");
    let mut rt = tapping((680., 600.), 6200, &lines, None);
    settle(&mut rt);
    press(&mut rt, Key::Enter);
    assert_eq!(taps(&rt), 0, "behind the strip");
}

#[test]
fn words_come_where_they_belong_under_a_small_cover() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-lyrics", true).unwrap();
    s.settings.nowplaying_side_open = false;
    s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    let mut rt = with_lines(s, (480., 760.));
    rt.click("bar-lyrics");
    arrive(&mut rt);
    assert!(line_key(&rt).is_none());
    rt.click("bar-lyrics");
    // The page may still turn to the line, but not by the height of the cover.
    let mut tops = Vec::new();
    for _ in 0..40 {
        rt.frame(1. / 60.);
        if let Some(line) = line_key(&rt) {
            tops.push(rt.presented(&line).unwrap().0[1]);
        }
    }
    let end = *tops.last().unwrap();
    let off = tops.iter().map(|y| (y - end).abs()).fold(0., f32::max);
    assert!(tops.len() > 30 && off < 4., "{off}: {tops:?}");
}

/// How much is seen of every line that is built.
fn inks(rt: &Runtime<State>) -> std::collections::HashMap<String, f32> {
    let all = rt.elements().into_iter();
    let all = all.filter_map(|e| Some((e.key?, e.opacity)));
    all.filter(|(key, _)| key.starts_with("lyrics-page-") && key.contains("-line-"))
        .collect()
}

/// Whether two texts, or a text and the cover, lie in one place in this frame.
fn crossed(rt: &Runtime<State>) -> Option<String> {
    let all: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| e.opacity > 0.05)
        .collect();
    let find = |key: &str| all.iter().find(|e| e.key.as_deref() == Some(key));
    let cover = find("now-cover").map(|e| ("cover", e.rect));
    let names = ["now-title", "now-artist", "now-album"];
    let names = names.map(|key| find(key).map(|e| (key, e.rect)));
    let meet = |a: [f32; 4], b: [f32; 4]| {
        let over = |n: usize| (a[n] + a[n + 2]).min(b[n] + b[n + 2]) - a[n].max(b[n]);
        over(0) > 1. && over(1) > 1.
    };
    if let Some((_, cover)) = cover
        && let Some(name) = names.iter().flatten().find(|n| meet(n.1, cover))
    {
        return Some(format!("{name:?} on the cover {cover:?}"));
    }
    // What is seen of the rows. Every one of them says the same.
    let pages: Vec<_> = all
        .iter()
        .filter_map(|e| Some((e.key.as_deref()?, e.rect)))
        .filter(|(key, _)| key.starts_with("lyrics-page-") && key.matches('-').count() == 2)
        .collect();
    let rows = all
        .iter()
        .filter(|e| e.text.as_deref().is_some_and(|t| t.starts_with("quiet")));
    for row in rows {
        let page = pages.iter().find(|p| row.path.contains(p.0));
        let page = page.expect("a row on no page").1;
        let [x, y, w, h] = row.rect;
        let top = y.max(page[1]);
        let rect = [x, top, w, (y + h).min(page[1] + page[3]) - top];
        let mut others = names.iter().flatten().chain(&cover);
        if let Some(other) = others.find(|o| meet(o.1, rect)) {
            return Some(format!("a row {rect:?}, {} on {other:?}", row.opacity));
        }
    }
    None
}

#[test]
fn closing_the_lyrics_keeps_only_the_ink_until_it_has_faded() {
    use featherplay_store::ReduceMotion;
    let _scope = HeadlessScopeGuard::enter();
    for (width, hz, reduced) in [
        (480., 60, false),
        (1100., 240, false),
        (1100., 60, true),
        (480., 240, true),
    ] {
        let mut s = crate::probe::start("still-lyrics", true).unwrap();
        s.settings.nowplaying_side_open = false;
        s.settings.reduce_motion = if reduced {
            ReduceMotion::On
        } else {
            ReduceMotion::Off
        };
        s.player.as_mut().unwrap().playing = false;
        let mut rt = with_lines(s, (width, 760.));
        rt.update(|s, _| preview_words(s, "scripts"));
        arrive(&mut rt);
        let frame = 1. / f64::from(hz);
        let line = inks(&rt)
            .into_iter()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap()
            .0;
        let opacity = |rt: &Runtime<State>| inks(rt).get(&line).copied().unwrap_or_default();
        let start = opacity(&rt);
        assert!(start > 0.9);
        let rect = rt.presented(&line).unwrap().0;
        let cover = rt.presented("now-cover").unwrap().0;
        for reverse in [true, false] {
            rt.state.post().send(toggle);
            rt.frame(0.);
            let mut last = opacity(&rt);
            assert!(
                (last - start).abs() < 0.001,
                "first frame at {width} lost the words"
            );
            let mut fades = 0;
            for step in 0..hz / 3 {
                let tree = rt.accessibility_tree();
                let ids = tree.nodes.iter().filter_map(|(_, node)| node.author_id());
                let mut ids = ids.filter(|id| {
                    id.starts_with("lyrics-page-")
                        || id.ends_with("ization-toggle")
                        || *id == "lyrics-translation-toggle"
                });
                assert_eq!(ids.next(), None, "outgoing action at {step}");
                let rows = rt
                    .elements()
                    .into_iter()
                    .filter(|e| e.key.as_deref() == Some(&line));
                for row in rows {
                    assert!(row.inert || row.exiting, "pressable at {step}");
                    assert_eq!([row.rect[2], row.rect[3]], [rect[2], rect[3]]);
                }
                if reduced && last > 0. {
                    assert_eq!(rt.presented("now-cover").unwrap().0, cover);
                }
                rt.frame(frame);
                let next = opacity(&rt);
                assert!(next <= last + 0.001, "{step}: {last} to {next}");
                if next > 0. && next < last {
                    fades += 1;
                }
                last = next;
                if reverse && step + 1 == hz / 20 {
                    break;
                }
            }
            if reverse {
                assert!(last > 0.1 && last < start - 0.1);
                rt.state.post().send(toggle);
                rt.frame(0.);
                assert!(
                    (last - opacity(&rt)).abs() < 0.001,
                    "jump on reversal at {width}px and {hz}Hz, {line} from {last} to {} with {:?}",
                    opacity(&rt),
                    rt.state.scene.words().ink()
                );
                arrive(&mut rt);
                assert!((start - opacity(&rt)).abs() < 0.001);
            } else {
                assert!(fades >= hz / 10, "{fades} fading frames at {hz} Hz");
                assert!(line_key(&rt).is_none());
                assert!(rt.find("lyrics-translation-toggle").is_none());
                assert!(rt.find("lyrics-romanization-toggle").is_none());
            }
        }
    }
}

#[test]
fn turning_as_the_words_appear_keeps_the_line_still() {
    let _scope = HeadlessScopeGuard::enter();
    let size = (480., 720.);
    for hz in [60, 240] {
        let mut s = crate::probe::start("still-lyrics", true).unwrap();
        s.settings.nowplaying_side_open = false;
        s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
        s.player.as_mut().unwrap().playing = false;
        let mut rt = with_lines(s, size);
        let press = |rt: &mut Runtime<State>| {
            rt.state.post().send(toggle);
            rt.frame(0.);
        };
        press(&mut rt);
        arrive(&mut rt);
        press(&mut rt);
        let frame = 1. / f64::from(hz);
        for _ in 0..hz / 6 {
            rt.frame(frame);
        }
        let (line, ink) = inks(&rt)
            .into_iter()
            .find(|(key, _)| {
                let [_, y, _, h] = rt.presented(key).unwrap().0;
                (y..y + h).contains(&(size.1 / 2.))
            })
            .unwrap();
        assert!(
            (0.1..0.9).contains(&ink),
            "expected a fading line, got {ink}"
        );
        let top = rt.presented(&line).unwrap().0[1];
        let side = rt.presented("now-cover").unwrap().0[2];
        press(&mut rt);
        // For the first 50 ms the shrinking cover still has room to travel.
        // The words under it must not jump onto its moving edge.
        for step in 0..=hz / 20 {
            if step > 0 {
                rt.frame(frame);
            }
            let y = rt.presented(&line).unwrap().0[1];
            assert!((y - top).abs() < 1., "{hz} Hz, step {step}: {top} to {y}");
        }
        assert!(rt.presented("now-cover").unwrap().0[2] < side);
    }
}

#[test]
fn the_first_frame_of_lyrics_keeps_the_full_cover() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-now-playing", true).unwrap();
    s.settings.nowplaying_side_open = false;
    s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    let mut rt = with_lines(s, (480., 720.));
    arrive(&mut rt);
    let shown = rt.presented("now-cover").unwrap().0;
    assert!(shown[2] > 300.);
    let fill = |rt: &Runtime<State>| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("song-lyrics") && !e.exiting)
            .unwrap()
            .fill
    };
    let off = fill(&rt);
    rt.state.post().send(toggle);
    rt.frame(0.);
    assert_eq!(rt.presented("now-cover").unwrap().0, shown);
    // Compare against the picture before the live scale is applied.
    let core = rt.core();
    let i = core.presented_index("now-cover").unwrap();
    let image = core.scene.presented(core.tree.nodes[i].id).unwrap();
    assert!(image.rect.w >= shown[2]);
    // The label reverses its contrast as soon as the button is selected.
    let on = fill(&rt);
    assert_ne!(on, off);
    arrive(&mut rt);
    assert_eq!(on, fill(&rt));
    assert!(rt.presented("now-cover").unwrap().0[2] < 100.);
}

#[test]
fn languages_stand_beside_lyrics_and_more_keeps_its_place() {
    let _scope = HeadlessScopeGuard::enter();
    for width in [480., 1100., 2560.] {
        let mut s = crate::probe::start("still-now-playing", true).unwrap();
        s.settings.nowplaying_side_open = false;
        let mut rt = with_lines(s, (width, 760.));
        rt.update(|s, _| preview_words(s, "original"));
        arrive(&mut rt);
        let switch = "song-lyrics";
        let [translate, romanize] = ["lyrics-translation-toggle", "lyrics-romanization-toggle"];
        let more = "lyrics-menu";
        let before = rt.presented(more).unwrap().0;
        let lyrics = rt.presented(switch).unwrap().0;
        assert!(rt.find(translate).is_none() && rt.find(romanize).is_none());
        rt.click(switch);
        arrive(&mut rt);
        let [a, b, c] = [switch, translate, romanize].map(|key| rt.presented(key).unwrap().0);
        assert_eq!(a, lyrics);
        assert!(a[0] + a[2] <= b[0] && b[0] + b[2] <= c[0]);
        for r in [b, c] {
            assert_eq!(r[1] + r[3] / 2., a[1] + a[3] / 2.);
        }
        let open = rt.presented(more).unwrap().0;
        if width < 800. {
            assert_eq!(open, before);
            assert!(c[0] + c[2] <= open[0]);
        } else {
            assert!(open[1] > rt.presented("now-title").unwrap().0[1]);
        }
        let tools = rt.presented("now-tools").unwrap().0;
        for key in [translate, romanize] {
            rt.click(key);
            arrive(&mut rt);
            assert_eq!(rt.presented(more).unwrap().0, open);
            assert_eq!(rt.presented("now-tools").unwrap().0, tools);
        }
    }
}

#[test]
fn nothing_lies_over_the_cover_or_its_title_on_the_way() {
    let _scope = HeadlessScopeGuard::enter();
    let mut found = Vec::new();
    for (size, full) in [
        ((1100., 760.), false),
        ((480., 760.), false),
        ((1280., 720.), true),
    ] {
        let mut s = crate::probe::start("still-lyrics", true).unwrap();
        s.settings.nowplaying_side_open = false;
        s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
        let mut rt = with_lines(s, size);
        let lines: Vec<_> = (0..30)
            .map(|i| (i * 4, "quiet quiet quiet quiet quiet"))
            .collect();
        show_lines(&mut rt, &lines);
        rt.update(|s, _| (s.position_ms, s.lyrics.immersive) = (42_000, full));
        arrive(&mut rt);
        assert_eq!(crossed(&rt), None, "at rest in {size:?}");
        // Out of the words alone and into them, and the words of a cover, each
        // also turned round on its way.
        let ways: &[_] = if full { &["w"] } else { &["w", "bar-lyrics"] };
        for &way in ways {
            let mut rests = true;
            for (count, settles) in [
                (20, true),
                (20, true),
                (4, false),
                (20, true),
                (7, false),
                (20, true),
            ] {
                // Of the lines that are there now, the least that was seen.
                let mut least = inks(&rt);
                least.retain(|_, ink| *ink > 0.05 && rests);
                if way == "w" {
                    rt.key(Key::Text("w".into()).into());
                } else {
                    rt.click(way);
                }
                let mut faults = Vec::new();
                for frame in 0..count {
                    rt.frame(1. / 60.);
                    faults.extend(crossed(&rt).map(|what| (frame, what)));
                    let now = inks(&rt);
                    for (line, least) in &mut least {
                        let ink = now.get(line).copied().unwrap_or_default();
                        if ink > *least + 0.05 {
                            faults.push((frame, format!("{line} comes back")));
                        }
                        *least = least.min(ink);
                    }
                }
                found.extend(faults.first().map(|(frame, what)| {
                    format!("{size:?}, {way}, frame {frame} of {count}: {what}")
                }));
                rests = settles;
                if settles {
                    arrive(&mut rt);
                }
            }
        }
    }
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn the_words_alone_beside_up_next_are_translated() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = with_next((1100., 760.));
    rt.update(|s, _| s.settings.lyrics_translation = true);
    arrive(&mut rt);
    assert!(line_key(&rt).is_none() && lookup::wanted(&rt.state).is_none());
    press(&mut rt, Key::Text("w".into()));
    arrive(&mut rt);
    assert!(line_key(&rt).is_some() && rt.find("queue-panel").is_some());
    assert!(lookup::wanted(&rt.state).is_some());
}

#[test]
fn try_again_keeps_the_focus_until_the_answer() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-lyrics", true).unwrap();
    s.settings.nowplaying_side_open = false;
    let mut rt = with_lines(s, (1280., 800.));
    let fails = |rt: &mut Runtime<State>, plain: &'static str| {
        rt.update(move |s, _| {
            let mut sheet = Sheet::failed();
            sheet.plain = plain.lines().map(String::from).collect();
            install(s, sheet.into(), true);
        });
        arrive(rt);
    };

    // Beside words the button waits in its place.
    let key = Some("lyrics-retry");
    fails(&mut rt, "Untimed");
    rt.update(|_, tx| tx.focus("lyrics-retry", true));
    rt.update(|s, _| {
        reload(s);
        // The demo answers at once. This answer takes a while.
        s.lyrics.generation += 1;
        s.lyrics.loading = Some(Job(s.transport.runtime.spawn(std::future::pending())));
    });
    arrive(&mut rt);
    assert!(!ready(&rt.state));
    assert_eq!(rt.presented_focus_key(), key, "while it looks");
    fails(&mut rt, "Untimed");
    assert_eq!(rt.presented_focus_key(), key, "after it failed");
    press(&mut rt, Key::Enter);
    wait_lines(&mut rt);
    arrive(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("lyrics-menu"), "with lines");

    // With no words left, retry from More. Focus returns to the opener
    // and stays there even if the lookup fails again.
    rt.update(|s, _| s.lyrics.sheet = None);
    fails(&mut rt, "");
    rt.click("lyrics-menu");
    rt.update(|_, tx| tx.focus("lyrics-menu-retry", true));
    arrive(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("lyrics-menu-retry"));
    press(&mut rt, Key::Enter);
    wait_lines(&mut rt);
    arrive(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("lyrics-menu"));
    fails(&mut rt, "");
    assert_eq!(
        rt.presented_focus_key(),
        Some("lyrics-menu"),
        "after it failed"
    );
}

/// The words alone in full screen, in a song of one minute.
fn full_screen() -> Runtime<State> {
    let mut s = crate::probe::start("still-lyrics", true).unwrap();
    s.settings.nowplaying_side_open = false;
    let song = s.player.as_mut().unwrap().current.as_mut().unwrap();
    song.duration = Some(Duration::from_secs(60));
    let mut rt = with_lines(s, (1280., 720.));
    rt.update(|s, _| (s.lyrics.immersive, s.lyrics.karaoke) = (true, true));
    rt
}

/// Lines with nothing but the second each of them starts at.
fn show_lines(rt: &mut Runtime<State>, lines: &[(u64, &str)]) {
    let mut sheet = Sheet::default();
    let line = |&(at, text): &(u64, &str)| Line {
        start: Duration::from_secs(at),
        text: text.into(),
    };
    sheet.lines = lines.iter().map(line).collect();
    rt.update(|s, _| install(s, sheet.into(), true));
}

/// What is seen at this second: its name, its place and what it says.
fn seen_at(rt: &mut Runtime<State>, at: u64) -> Vec<(String, [f32; 4], String)> {
    rt.update(|s, _| s.position_ms = at * 1000);
    for time in [0.02, 0.5, 0.02, 1., 1.] {
        rt.frame(time);
    }
    let all = rt.elements().into_iter().filter(|e| e.opacity > 0.05);
    let all = all.filter_map(|e| {
        let key = e.key.filter(|k| k.starts_with("lyrics-page-"))?;
        let name = key.splitn(4, '-').nth(3)?.to_owned();
        let line = name.starts_with("line-") || name.starts_with("gap-");
        line.then_some((name, e.rect, e.accessible_name.unwrap_or_default()))
    });
    all.collect()
}

fn names_at(rt: &mut Runtime<State>, at: u64) -> String {
    let names: Vec<_> = seen_at(rt, at).into_iter().map(|l| l.0).collect();
    names.join(" ")
}

#[test]
fn the_cover_shows_no_lyrics_during_or_after_the_last_line() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-now-playing", true).unwrap();
    s.settings.nowplaying_side_open = false;
    let mut rt = with_lines(s, (1280., 800.));
    for lines in [
        &[(1, "First"), (10, "Last"), (12, "")][..],
        &[(1, "First"), (10, "Last")],
    ] {
        show_lines(&mut rt, lines);
        for (ms, line) in [(10_500, Some("Last")), (25_000, None)] {
            rt.update(|s, _| s.position_ms = ms);
            arrive(&mut rt);
            assert_eq!(super::sung(&rt.state).as_deref(), line);
            assert!(rt.find("now-line").is_none());
            assert!(
                !rt.elements()
                    .iter()
                    .any(|e| e.text.as_deref() == Some("Last"))
            );
        }
    }
}

#[test]
fn full_screen_lays_out_once_with_the_host_and_the_tools_land_with_it() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-lyrics", true).unwrap();
    s.settings.nowplaying_side_open = true;
    s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    // The host can report the new viewport a turn after the press.
    s.lyrics.native_full.set(Some(false));
    let window = (1100., 760.);
    let mut rt = with_lines(s, window);
    rt.update(|s, _| preview_words(s, "original"));
    arrive(&mut rt);
    let pose = |rt: &Runtime<State>| {
        [
            "now-cover",
            "now-tools",
            "lyrics-immersive",
            "queue-panel",
            "player-bar",
        ]
        .map(|key| rt.presented(key).map(|p| p.0))
    };
    let first = pose(&rt);
    for (full, size) in [(true, (1920., 1080.)), (false, window)] {
        let before = pose(&rt);
        press(&mut rt, Key::Function(11));
        assert_eq!(pose(&rt), before, "the old viewport changed on press");
        rt.set_full_screen(full);
        rt.set_viewport(size, 1.);
        rt.frame(1. / 120.);
        let landed = pose(&rt);
        assert_eq!(immersive(&rt.state), full);
        assert_eq!(rt.find("queue-panel").is_none(), full);
        assert_ne!(before, landed);
        for _ in 0..32 {
            rt.frame(1. / 60.);
            assert_eq!(pose(&rt), landed);
        }
    }
    assert_eq!(pose(&rt), first);
}

#[test]
fn the_full_screen_tip_stays_below_the_lyrics_tools() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-now-playing", true).unwrap();
    s.settings.nowplaying_side_open = false;
    let mut rt = with_lines(s, (1280., 800.));
    motion::long_lines(&mut rt.state);
    rt.update(|s, _| s.position_ms = 19_200);
    arrive(&mut rt);
    assert!(rt.find("now-line").is_none());
    let key = "lyrics-immersive";
    let (x, y) = rt.find(key).unwrap();
    rt.pointer_move(x, y);
    rt.frame(0.);
    rt.frame(rt.core().help_delay + 0.5);
    rt.frame(0.5);
    let (_, [_, top, _, _]) = rt.help_tooltip().unwrap();
    let [_, y, _, h] = rt.presented(key).unwrap().0;
    assert!(top >= y + h, "{top} vs {}", y + h);
}

#[test]
fn a_long_break_takes_the_light_from_a_line_without_an_end() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = full_screen();
    // A blank line ends the one before it, whatever is guessed for others.
    show_lines(
        &mut rt,
        &[(1, "First"), (2, "Second"), (3, ""), (14, "Third")],
    );
    let found = [5, 8, 11].map(|at| names_at(&mut rt, at));
    assert_eq!(found, ["gap-0 line-2"; 3]);
    show_lines(
        &mut rt,
        &[(1, "First"), (45, "Second"), (46, "Third"), (47, "")],
    );
    assert_eq!(names_at(&mut rt, 50), "gap-outro");

    // Six seconds of singing, then the break, also after the last line.
    show_lines(&mut rt, &[(1, "First"), (31, "Second")]);
    let want = [
        (4, "line-0 line-1"),
        (15, "gap-0 line-1"),
        (33, "line-1"),
        (50, "gap-outro"),
    ];
    let found = want.map(|(at, _)| (at, names_at(&mut rt, at)));
    assert_eq!(found, want.map(|(at, name)| (at, name.to_owned())));

    // It says what a press does, and to a guest only what it is.
    let gap = |rt: &mut Runtime<State>| seen_at(rt, 15).swap_remove(0).2;
    assert_eq!(gap(&mut rt), "Instrumental. Go to the next line");
    let mut guest = crate::rooms::tests::room(
        false,
        featherplay_controller::controller::TogetherPhase::Open,
    );
    guest.settings.control = featherplay_integrations::together::Control::Host;
    rt.update(|s, _| {
        s.event(featherplay_controller::controller::UiEvent::Together(Some(
            guest,
        )));
    });
    assert_eq!(gap(&mut rt), "Instrumental");
}

#[test]
fn the_last_line_and_the_dots_after_it_follow_one_another() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = full_screen();
    show_lines(&mut rt, &[(1, "First"), (31, "Second")]);
    assert_eq!(names_at(&mut rt, 50), "gap-outro");
    let mut frames = |to: u64, alone: bool, count: usize| {
        rt.update(|s, _| (s.position_ms, s.lyrics.karaoke) = (to * 1000, alone));
        for frame in 0..count {
            rt.frame(1. / 60.);
            let all = rt.elements().into_iter().filter(|e| e.opacity >= 0.02);
            let all: Vec<_> = all.filter_map(|e| Some((e.key?, e.opacity))).collect();
            for (dots, _) in &all {
                let Some(page) = dots.strip_suffix("-gap-outro") else {
                    continue;
                };
                let line = all.iter().find(|e| e.0 == format!("{page}-line-1"));
                assert!(line.is_none(), "to {to} s, {alone}, frame {frame}: {all:?}");
            }
        }
    };
    for (to, alone, count) in [
        (33, true, 60),
        (50, true, 60),
        (33, true, 60),
        // Turned round on the way.
        (50, true, 8),
        (33, true, 8),
        (50, true, 20),
        (33, true, 60),
        (50, true, 60),
        // The dots are only there where the line is alone.
        (50, false, 60),
        (50, true, 60),
    ] {
        frames(to, alone, count);
    }
    show_lines(&mut rt, &[(1, "First"), (50, "Last")]);
    assert_eq!(names_at(&mut rt, 59), "line-1");
}

#[test]
fn the_dots_rest_at_the_end_of_the_song() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = full_screen();
    show_lines(&mut rt, &[(1, "First"), (31, "Second")]);
    // They ask for no more frames once the song's clock stands.
    let mut wake = |at: u64| {
        rt.update(|s, _| {
            let mut p = s.player.clone().unwrap();
            (p.playing, p.audible, p.loading) = (true, true, false);
            p.position = Duration::from_secs(at);
            s.event(featherplay_controller::controller::UiEvent::Player(p));
        });
        for time in [0.02, 1., 1., 0.02] {
            rt.frame(time);
        }
        rt.wake_deadline().map(|at| at - rt.clock())
    };
    assert!(wake(52).is_some_and(|at| at < 0.12));
    let end = wake(60);
    assert!(end.is_none_or(|at| at > 0.2), "{end:?} at the song's end");
}

#[test]
fn no_line_is_cut_in_full_screen() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = full_screen();
    rt.frame(0.02);
    let foot = rt.presented("player-bar").unwrap().0[1];
    // Long lines get smaller, and then the next one waits.
    for (words, counts) in [(2, [2; 3]), (32, [2; 3]), (48, [2; 3]), (150, [2, 1, 2])] {
        let long = vec!["\u{643}\u{644}\u{645}\u{627}\u{62a}"; words].join(" ");
        let long = long.as_str();
        let lines = [
            (6, "Short"),
            (10, "Short"),
            (14, long),
            (18, long),
            (22, "Short"),
        ];
        show_lines(&mut rt, &lines);
        let mut heights = [0.; 3];
        let mut shown = [0; 3];
        for (i, at) in [10, 15, 19].into_iter().enumerate() {
            let all = seen_at(&mut rt, at);
            let name: Vec<_> = all.iter().map(|l| (&l.0, l.1)).collect();
            let name = format!("{words} words at {at} s: {name:?}, the bar at {foot}");
            for (_, [_, y, _, h], _) in &all {
                assert!(*y >= 52. && y + h <= foot, "{name}");
            }
            assert_eq!(all[0].0, format!("line-{}", i + 1), "{name}");
            heights[i] = all[0].1[3];
            shown[i] = all.len();
        }
        // The system's Arabic face can wrap the longest line so far that
        // even a short line cannot share the screen with it.
        let expected = if cfg!(target_os = "macos") && words == 150 {
            let [top, bottom] = page_place(&rt.state).unwrap().room().unwrap();
            let fits = |long| 1 + usize::from(heights[0] + long <= bottom - top + 0.5);
            [fits(heights[1]), 1, fits(heights[2])]
        } else {
            counts
        };
        assert_eq!(shown, expected, "{words} words, {heights:?}");
        // Nor on their way.
        rt.update(|s, _| s.position_ms = 15_000);
        rt.frame(0.02);
        for frame in 0..40 {
            rt.frame(1. / 60.);
            let all = rt.elements().into_iter().filter(|e| e.opacity > 0.05);
            let line = |key: &str| key.starts_with("lyrics-page-") && key.contains("-line-");
            let mut all = all.filter(|e| e.key.as_deref().is_some_and(line));
            let under = all.find(|e| e.rect[1] + e.rect[3] > foot);
            assert!(under.is_none(), "{words} words, frame {frame}: {under:?}");
        }
    }
}

#[test]
fn the_line_that_is_sung_is_always_there() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = full_screen();
    rt.frame(0.02);
    let foot = rt.presented("player-bar").unwrap().0[1];
    // Of two voices that don't fit together, the one that began last.
    let long = vec!["example"; 85].join(" ");
    let mut sheet = Sheet::default();
    for (from, to) in
        [(14, 20), (18, 21)].map(|(a, b)| (Duration::from_secs(a), Duration::from_secs(b)))
    {
        sheet.lines.push(Line {
            start: from,
            text: long.clone(),
        });
        sheet.words.push(vec![featherplay_lyrics::Part {
            start: from,
            end: to,
            text: long.clone(),
            spaced: false,
        }]);
    }
    rt.update(|s, _| install(s, sheet.into(), true));
    let found = [16, 19, 20].map(|at| names_at(&mut rt, at).contains("line-1"));
    assert_eq!(found, [false, true, true], "the second voice");

    // Whatever stands under it, the line that is sung stays, or its beginning.
    let long = vec!["something"; 150].join(" ");
    rt.update(|s, _| {
        s.settings.lyrics_size = featherplay_store::LyricsSize::Large;
        s.settings.lyrics_romanization = true;
        s.settings.lyrics_translation = true;
    });
    show_lines(&mut rt, &[(14, &long), (18, &long), (22, "Short")]);
    rt.frame(0.02);
    rt.update(|s, _| {
        let rows = |i| (i < 2).then(|| long.clone());
        add(s, rows, rows);
    });
    let all = seen_at(&mut rt, 15);
    let [(name, [_, y, _, h], _)] = &all[..] else {
        panic!("{all:?}");
    };
    assert!(
        name == "line-0" && *y >= 52. && y + h <= foot,
        "{all:?}, {foot}"
    );
}

#[test]
fn what_was_opened_for_a_line_acts_on_no_other_song() {
    use featherplay_controller::controller::{Action, UiEvent};

    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-lyrics", true).unwrap();
    s.settings.nowplaying_side_open = false;
    let mut rt = with_lines(s, (1280., 800.));
    let rest = |rt: &mut Runtime<State>| {
        wait_lines(rt);
        arrive(rt);
        arrive(rt);
    };
    rest(&mut rt);
    let seen = |rt: &Runtime<State>| {
        let mut all = rt.elements().into_iter();
        let line = all.find(|e| {
            let key = e.key.as_deref().unwrap_or_default();
            (200. ..500.).contains(&e.rect[1]) && key.contains("-line-")
        });
        line.and_then(|e| e.key).expect("no line in the middle")
    };
    // The next song, over a crossfade or at once.
    let next = |rt: &mut Runtime<State>, fade: Option<u64>| {
        let mut p = rt.state.player.clone().unwrap();
        let mut queue: Vec<_> = p.upcoming.iter().cloned().collect();
        let last = p.current.replace(queue.remove(0)).unwrap();
        queue.push(last);
        (p.upcoming, p.playing, p.position) = (queue.into(), true, Duration::ZERO);
        p.crossfade = fade.map(Duration::from_secs);
        rt.state.event(UiEvent::Player(p));
        rt.frame(0.01);
    };
    let ask = |rt: &mut Runtime<State>| {
        let line = seen(rt);
        let (x, y) = rt.find(&line).unwrap();
        rt.pointer_move(x, y);
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(0.01);
        assert!(rt.find("line-copy").is_some());
        line
    };
    let mut sent = rt.state.transport.capture_actions();
    let mut seeks =
        || std::iter::from_fn(|| sent.try_recv().ok()).any(|a| matches!(a, Action::SeekTo(_)));

    // The next song plays already, under the words of this one.
    let song = rt.state.current().unwrap().id.clone();
    let before = rt.state.player.clone().unwrap();
    next(&mut rt, Some(8));
    assert_eq!(rt.state.current().unwrap().id, song);
    let line = seen(&rt);
    rt.click(&line);
    assert!(
        !seeks() && rt.state.current().unwrap().id == song,
        "a line in a crossfade"
    );
    ask(&mut rt);
    rt.click("line-play");
    assert!(!seeks(), "its menu in a crossfade");
    rt.state.event(UiEvent::Player(before));
    rt.frame(0.01);
    rest(&mut rt);

    // A menu and the strip close with their song, and act on no other.
    ask(&mut rt);
    crate::probe::menu_wraps(&mut rt, "line-play", "line-copy-all");
    let of = rt.state.lyrics.of;
    next(&mut rt, None);
    assert!(rt.find("line-copy").is_none(), "the menu of the last song");
    rest(&mut rt);
    press_line_of(&mut rt.state, of, 3);
    assert!(!seeks(), "a press on the last song's line");
    rt.click("lyrics-menu");
    rt.click("lyrics-timing-open");
    assert!(rt.find("lyrics-later").is_some());
    next(&mut rt, None);
    assert!(
        rt.find("lyrics-later").is_none(),
        "the strip of the last song"
    );
    rest(&mut rt);
    // Other lines for the same song close them too.
    ask(&mut rt);
    rt.update(|s, _| motion::long_lines(s));
    rt.frame(0.01);
    assert!(rt.find("line-copy").is_none(), "the menu of the last lines");
    rest(&mut rt);

    // Where only the host of the room seeks, a line can still be copied.
    let mut guest = crate::rooms::tests::room(
        false,
        featherplay_controller::controller::TogetherPhase::Open,
    );
    guest.settings.control = featherplay_integrations::together::Control::Host;
    rt.update(|s, _| s.event(UiEvent::Together(Some(guest))));
    rt.frame(0.01);
    let line = ask(&mut rt);
    assert!(rt.find("line-play").is_none(), "a guest goes nowhere");
    press(&mut rt, Key::Escape);
    rt.click(&line);
    assert!(!seeks(), "a guest's press on a line");

    // Another account finds nothing of them.
    let sheet = Arc::downgrade(rt.state.lyrics.sheet.as_ref().unwrap());
    rt.update(|s, _| s.navigate(Page::Home));
    arrive(&mut rt);
    arrive(&mut rt);
    rt.update(|s, _| reset(s));
    rt.frame(0.01);
    assert_eq!(sheet.strong_count(), 0, "the words of the last account");
}

const LOOKS: [&str; 3] = ["lyrics-look-both", "lyrics-look-alone", "lyrics-look-cover"];

fn more_open(size: (f32, f32)) -> Runtime<State> {
    let mut s = crate::probe::start("still-lyrics", true).unwrap();
    s.settings.nowplaying_side_open = false;
    s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    s.settings.lyrics_lrclib = true;
    sync(&mut s);
    let mut rt = with_lines(s, size);
    arrive(&mut rt);
    rt.click("lyrics-menu");
    arrive(&mut rt);
    rt
}

/// Two steps can come in one frame, and a cover can land in that frame too.
#[test]
fn both_steps_count_when_a_cover_lands_with_them() {
    let _scope = HeadlessScopeGuard::enter();
    for lands in [false, true] {
        let held = crate::art::Held::new();
        let mut rt = more_open((480., 760.));
        press(&mut rt, Key::Home);
        rt.frame(0.5);
        assert_eq!(rt.presented_focus_key(), Some("lyrics-look-both"));
        if lands {
            held.land(&rt.state);
        }
        crate::probe::tap(&mut rt, Key::Right);
        crate::probe::tap(&mut rt, Key::Right);
        rt.frame(1. / 60.);
        rt.frame(1. / 60.);
        assert_eq!(
            rt.presented_focus_key(),
            Some("lyrics-look-cover"),
            "{lands}"
        );
        assert!(!showing(&rt.state), "{lands}");
    }
}

/// The menu and every row in it, where they are drawn. Only the line under the
/// chosen layout goes with that.
fn more_rows(all: &[rune::ElementInfo]) -> Vec<(String, [f32; 4])> {
    let of_menu = |mut i: usize| loop {
        if all[i].key.as_deref() == Some("lyrics-settings") {
            return true;
        }
        match all[i].parent {
            Some(up) => i = up,
            None => return false,
        }
    };
    let key = |i: usize| all[i].key.clone().filter(|key| key != "tab-line");
    let seen = |i: usize| all[i].rect[2] > 0. && of_menu(i);
    let rows = (0..all.len()).filter(|&i| seen(i));
    rows.filter_map(|i| Some((key(i)?, all[i].rect))).collect()
}

#[test]
fn more_stays_where_it_opened_in_a_narrow_window() {
    more_stays((480., 760.));
}

#[test]
fn more_stays_where_it_opened_beside_the_words() {
    more_stays((1100., 760.));
}

#[test]
fn more_stays_where_it_opened_in_a_large_window() {
    more_stays((2560., 1440.));
}

/// Whichever layout is tried, by the pointer and by keys.
fn more_stays(size: (f32, f32)) {
    let _scope = HeadlessScopeGuard::enter();
    for keys in [false, true] {
        let mut rt = more_open(size);
        let opened = more_rows(&rt.elements());
        assert!(opened.iter().any(|(key, _)| key == "now-menu"));
        if keys {
            press(&mut rt, Key::Home);
        }
        // Every layout from every other one.
        for (at, to) in [(0, 1), (1, 2), (2, 1), (1, 0), (0, 2), (2, 0)] {
            let look = LOOKS[to];
            // Each layout asks for covers of its own.
            crate::probe::journeys::desk::landed(&mut rt);
            if !keys {
                rt.click(look);
            } else {
                let (way, steps) = if to > at {
                    (Key::Right, to - at)
                } else {
                    (Key::Left, at - to)
                };
                for _ in 0..steps {
                    crate::probe::tap(&mut rt, way.clone());
                }
            }
            // The first frames one by one, then on to the end.
            for n in 0..12 {
                rt.frame(if n < 8 { 1. / 60. } else { 0.1 });
                let of = format!("{look} at {size:?}, by keys {keys}, frame {n}");
                let all = rt.elements();
                assert_eq!(more_rows(&all), opened, "{of}");
                let ring = all.iter().find(|e| e.focused && e.focus_visible);
                let ring = ring.and_then(|e| e.key.as_deref());
                assert_eq!(ring, keys.then_some(look), "{of}");
            }
            let s = &rt.state;
            let now = [showing(s) && !karaoke(s), karaoke(s), !showing(s)];
            assert!(now[to], "{look}");
        }
        // It closes where it opened, and the focus goes to where More is now.
        if keys {
            press(&mut rt, Key::Right);
        } else {
            rt.click("lyrics-look-alone");
        }
        press(&mut rt, Key::Escape);
        arrive(&mut rt);
        assert!(rt.find("lyrics-settings").is_none());
        assert_eq!(rt.presented_focus_key(), Some("lyrics-menu"));
        // The next one opens at the button again.
        rt.click("lyrics-menu");
        arrive(&mut rt);
        let [x, y, w, h] = rt.presented("lyrics-menu").unwrap().0;
        let [left, top, wide, _] = rt.presented("lyrics-settings").unwrap().0;
        assert!((top - (y + h + 8.)).abs() < 1., "{top} under {y} + {h}");
        assert!(left < x + w && left + wide > x);
    }
}

#[test]
fn more_stays_in_a_window_that_changes_size() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = more_open((2560., 1440.));
    for (size, look) in [
        ((1100., 760.), LOOKS[1]),
        ((480., 600.), LOOKS[2]),
        ((1568., 480.), LOOKS[0]),
        ((2560., 1440.), LOOKS[1]),
    ] {
        // As the last layout left it, and once another one is tried.
        for look in [None, Some(look)] {
            match look {
                Some(look) => rt.click(look),
                None => rt.set_viewport(size, 1.),
            }
            let mut was = None;
            for n in 0..12 {
                rt.frame(if n < 8 { 1. / 60. } else { 0.1 });
                let now = rt.presented("lyrics-settings").unwrap().0;
                let [x, y, w, h] = now;
                assert!(
                    x >= 0. && y >= 0. && x + w <= size.0 && y + h <= size.1,
                    "{now:?} in {size:?}, {look:?}, frame {n}"
                );
                assert_eq!(*was.get_or_insert(now), now, "{size:?}, {look:?}, {n}");
            }
        }
    }
}
