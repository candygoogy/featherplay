use super::*;
use crate::ui::light::{Cells, SIDE};
use crate::ui::look::Look as Colours;

#[test]
fn the_cover_keeps_moving_when_up_next_crosses_halfway() {
    for w in [800., 1100., 1568., 2560.] {
        let measures = [Look::Cover, Look::Both].map(|look| {
            [false, true].map(|card| {
                Measures::new(Room {
                    window: [w, 800.],
                    look,
                    letters: featherplay_store::LyricsSize::Medium,
                    full: false,
                    timing: 0.,
                    card,
                })
            })
        });
        let mut at = crate::scene::Scene::default().at();
        at.words = 0.3;
        at.cross = 0.8;
        let [before, after] = [0.5, 0.50001].map(|card| {
            at.card = card;
            pose(&measures, &at).0
        });
        for (start, end) in before.into_iter().zip(after) {
            assert!((end - start).abs() < 0.1, "at {w}: {start} to {end}");
        }
    }
}

#[test]
fn up_next_opens_beside_the_words_in_every_extra_wide_window() {
    use featherplay_store::LyricsSize::{Large, Medium, Small};
    for w in [1400., 1448., 1568., 1707., 1779., 1780., 2560.] {
        for (h, letters, full) in [700., 900., 1440.]
            .into_iter()
            .flat_map(|h| [Small, Medium, Large].map(|l| (h, l)))
            .flat_map(|(h, l)| [(h, l, false), (h, l, true)])
        {
            let what = format!("{w}x{h}, {letters:?}, full {full}");
            let m = Measures::new(Room {
                window: [w, h],
                look: Look::Both,
                letters,
                full,
                timing: 0.,
                card: true,
            });
            let words = m.words.x + m.words.pads[0];
            let end = m.words.x + m.words.w - m.words.pads[1];
            assert!(!m.hidden, "no words: {what}");
            assert!(
                words >= m.cover[0] + m.cover[2] + 20.,
                "on the cover: {what}"
            );
            assert!(end <= crate::stage::next_at(w), "under Up next: {what}");
        }
    }
}

/// The inks on a white, a black, a grey and a very colourful cover.
#[test]
fn every_ink_can_be_read_on_every_cover() {
    use featherplay_store::{ColourTheme, Settings};

    let bright: Cells = std::array::from_fn(|i| {
        let (x, y) = ((i % SIDE) as f32, (i / SIDE) as f32);
        let turn = (x + y) / SIDE as f32 * std::f32::consts::TAU;
        [
            0.45 + 0.4 * (y / SIDE as f32),
            0.26 * turn.cos(),
            0.26 * turn.sin(),
        ]
    });
    let covers = [
        ("white", Some([[1., 0., 0.]; SIDE * SIDE])),
        ("black", Some([[0., 0., 0.]; SIDE * SIDE])),
        ("grey", Some([[0.6, 0., 0.]; SIDE * SIDE])),
        ("bright", Some(bright)),
        ("none", None),
    ];
    crate::ui::use_text(
        "own",
        "extends = 'nord'\ndark = true\nground = '#6c6c6c'\ntext2 = '#aaaaaa'",
    );
    for dark in [true, false] {
        for colour_theme in ColourTheme::ALL.into_iter().chain([ColourTheme::Custom]) {
            let t = Theme::new(
                &Settings {
                    colour_theme,
                    custom_theme: Some("own".into()),
                    ..Default::default()
                },
                dark,
            );
            if colour_theme == ColourTheme::Custom {
                assert!(t.themed && !t.named);
            }
            if t.dark != dark {
                continue;
            }
            let look = Colours::new(&t);
            for (name, cover) in &covers {
                let ground = Ground::new(cover.as_ref(), &t, &look);
                let inks = inks(&ground, &t, &look);
                if !t.high_contrast && colour_theme != ColourTheme::Custom {
                    let ratio = ground.least(inks.ahead);
                    assert!(ratio >= 6., "{name} {colour_theme:?}, dark {dark}: {ratio}");
                }
                let mut last = None;
                for (paired, k) in [(0., 1.), (0., 2.), (1., 1.)] {
                    for ink in inks.line(k, 0., 0., paired) {
                        if last.replace(ink) == Some(ink) {
                            continue;
                        }
                        let ratio = ground.printed(ink);
                        assert!(
                            ratio >= 4.5,
                            "next line on {name}, {colour_theme:?}, dark {dark}, paired {paired}: {ratio:.2}"
                        );
                    }
                }
            }
        }
        let t = Theme::new(&Default::default(), dark);
        let look = Colours::new(&t);
        for (name, cover) in &covers {
            let ground = Ground::new(cover.as_ref(), &t, &look);
            let inks = inks(&ground, &t, &look);
            assert!(
                ui::contrast(inks.voice, inks.ahead) >= 1.65,
                "sung and unsung on {name}, dark {dark}"
            );
            assert!(ground.least(inks.ahead) >= ground.least(inks.near));
            for paired in [0., 1.] {
                for (sung, reading) in [(1., 0.), (0., 1.), (1., 1.)] {
                    let [voice, ahead, translation] = inks.line(-4., sung, reading, paired);
                    assert!(ground.least(voice) >= ground.least(ahead));
                    assert!(ground.least(ahead) >= ground.least(translation));
                    assert!(
                        ground.least(translation) >= 4.5,
                        "reading on {name}, dark {dark}"
                    );
                }
            }
            for (what, ink, least) in [
                ("sung", inks.voice, 10.),
                ("to come", inks.ahead, 6.),
                ("next", inks.near, 4.5),
                ("read", inks.read, 4.5),
                ("quiet", inks.quiet, 4.5),
                ("near", inks.soft, 3.),
                ("far", inks.softer, 2.3),
            ] {
                let found = ground.least(ink);
                assert!(found >= least, "{what} on {name}, dark {dark}: {found:.2}");
            }
        }
    }
}

#[cfg(feature = "probe")]
#[test]
fn the_two_line_title_under_the_cover_shares_the_words() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let words: Vec<_> = "lofi hip hop radio 📚 beats to relax and study to all night long"
        .split(' ')
        .collect();
    // The first title too long for one line, whatever the system's font: left alone, its last
    // word would have the second line to itself.
    for n in 4..=words.len() {
        let name = words[..n].join(" ");
        let mut s = crate::probe::start("still-now-playing", true).unwrap();
        s.player.as_mut().unwrap().current.as_mut().unwrap().title = name.as_str().into();
        s.settings.streaming_quality = featherplay_store::StreamingQuality::Premium;
        s.player.as_mut().unwrap().format =
            Some(featherplay_controller::controller::SoundPathFormat {
                quality: featherplay_store::StreamingQuality::High,
                itag: 251,
                kbps: 153,
            });
        let rt = crate::probe::reduced(s, (1100., 800.));
        let [_, _, width, height] = rt.presented("now-title").unwrap().0;
        if height < 1.5 * 28. {
            continue;
        }
        let tree = rt.accessibility_tree();
        let (_, title) = tree
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some("now-title"))
            .unwrap();
        assert_eq!(
            title.description(),
            Some("Copy name and artist\nHigh · Opus · 153\u{a0}kbps")
        );
        // (A pixel more: the width is the words' own, and rounding could break them again.)
        let lines = rune::text::measure_line_metrics(&name, heading(22., 28.), Some(width + 1.));
        assert_eq!(lines.len(), 2, "{name:?} at {width} x {height}");
        let last = &name[lines[1].range.clone()];
        assert!(
            last.split_whitespace().count() > 1,
            "{last:?} alone at {width}"
        );
        return;
    }
    panic!("no title took two lines");
}

#[cfg(feature = "probe")]
#[test]
fn the_next_songs_colours_take_their_time_over_the_last_ones() {
    use featherplay_controller::controller::UiEvent;
    use rune::{Env, Runtime, tooling::HeadlessScopeGuard};
    use std::time::Duration;

    fn rest(rt: &mut Runtime<State>) {
        while !art::perf_ready(&rt.state) {
            std::thread::park_timeout(Duration::from_millis(2));
            rt.frame(0.);
        }
        // The first frame of a movement counts as a short one, however long it is.
        rt.frame(0.1);
        rt.frame(2.);
    }
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-lyrics", true).unwrap();
    // The accent follows the cover, so the theme changes with the song too.
    assert_eq!(s.settings.accent, featherplay_store::Accent::Cover);
    let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), Env::new(true, 1.));
    rt.frame(0.);
    rest(&mut rt);
    let tone = |rt: &Runtime<State>| *rt.state.song.bar().unwrap();
    // How much of the next one's the bar has at its left end and at its right.
    let ends = |from: &controls::Tones, at: &controls::Tones, to: &controls::Tones| {
        let far = |a: [f32; 3], b: [f32; 3]| {
            let d: [f32; 3] = std::array::from_fn(|i| a[i] - b[i]);
            d.iter().map(|v| v * v).sum::<f32>().sqrt()
        };
        [0, at.len() - 1].map(|i| 1. - far(at[i], to[i]) / far(from[i], to[i]))
    };
    let last = tone(&rt);
    let mut p = rt.state.player.clone().unwrap();
    p.current = p.upcoming.first().cloned();
    rt.update(|s, _| s.event(UiEvent::Player(p)));
    rt.frame(0.);
    for _ in 0..6 {
        rt.frame(1. / 60.);
    }
    let between = tone(&rt);
    rest(&mut rt);
    let next = tone(&rt);
    let [left, right] = ends(&last, &between, &next);
    assert!(left > right + 0.1 && right < 0.9, "{left} {right}");
    // Shuffle's wave goes over the bar alone, and all on it can be read meanwhile.
    let ground = |rt: &Runtime<State>| rt.state.song.light.pixels().unwrap().signature();
    let (page, rests) = (ground(&rt), controls::on_page(&rt.state));
    let shuffle = |rt: &mut Runtime<State>, on| {
        let mut p = rt.state.player.clone().unwrap();
        p.shuffle = on;
        rt.update(|s, _| s.event(UiEvent::Player(p)));
        rt.frame(0.);
    };
    shuffle(&mut rt, true);
    let mut waves = 0;
    for _ in 0..90 {
        rt.frame(1. / 60.);
        let bar = controls::on_page(&rt.state);
        waves += usize::from(bar != rests);
        let on = &rt.state.look.light;
        for ink in [on.ink, on.ink2] {
            let ink = ink.luminance() + 0.05;
            assert!(bar.iter().all(|c| ink / (c.luminance() + 0.05) >= 4.5));
        }
    }
    assert!((20..80).contains(&waves), "{waves} frames");
    assert_eq!((ground(&rt), controls::on_page(&rt.state)), (page, rests));
    // It gives way to another song, whose colours are still on their way then.
    shuffle(&mut rt, false);
    shuffle(&mut rt, true);
    let run = |rt: &mut Runtime<State>| {
        for _ in 0..10 {
            rt.frame(1. / 60.);
        }
    };
    // The tones without a wave, but for the rounding to bytes.
    let calm = |rt: &Runtime<State>| {
        let tones = tone(rt);
        let shown = controls::on_page(&rt.state);
        shown.iter().enumerate().all(|(i, c)| {
            let (c, want) = (c.to_oklab(), tones[i % tones.len()]);
            (0..3).all(|k| (c[k] - want[k]).abs() < 0.01)
        })
    };
    run(&mut rt);
    assert!(!calm(&rt));
    let mut p = rt.state.player.clone().unwrap();
    p.current = p.upcoming.get(1).cloned();
    rt.update(|s, _| s.event(UiEvent::Player(p)));
    rt.frame(0.);
    run(&mut rt);
    assert!(calm(&rt) && rt.state.song.turn.is_some());
    rest(&mut rt);
    let next = tone(&rt);
    // Faded into each other, the next one's come with its sound, before its name.
    let mut p = rt.state.player.clone().unwrap();
    p.current = p.upcoming.last().cloned();
    p.crossfade = Some(Duration::from_secs(4));
    let name = |rt: &Runtime<State>| rt.state.current().unwrap().id.clone();
    let playing = name(&rt);
    rt.update(|s, _| s.event(UiEvent::Player(p)));
    rt.frame(0.);
    while !art::perf_ready(&rt.state) {
        std::thread::park_timeout(Duration::from_millis(2));
        rt.frame(0.);
    }
    rt.frame(1.2);
    assert_eq!(name(&rt), playing);
    assert!(rt.state.song.turn.is_some());
    let to = controls::even(rt.state.song.bar.unwrap());
    let [left, right] = ends(&next, &tone(&rt), &to);
    assert!(left > right + 0.02 && right < 0.9, "{left} {right}");
}

/// A music video's song version, and a song from some cards, come without their album. The
/// page asks for it once it is seen, and the player keeps the answer. The line then comes in
/// with nothing beside or under it moving, and a plain video never gets one.
#[cfg(feature = "probe")]
#[test]
fn a_song_that_came_without_its_album_still_shows_it() {
    use featherplay_controller::controller::{Action, UiEvent};
    use featherplay_core::player::More;
    use rune::{Env, Runtime, tooling::HeadlessScopeGuard};
    use std::time::{Duration, Instant};

    fn frames(rt: &mut Runtime<State>, n: usize) {
        for _ in 0..n {
            std::thread::park_timeout(Duration::from_millis(4));
            rt.frame(1. / 60.);
        }
    }
    let _scope = HeadlessScopeGuard::enter();
    // Wide, narrow, low and beside the words.
    for (size, words) in [
        ((1100., 760.), false),
        ((480., 760.), false),
        ((1100., 480.), false),
        ((1100., 760.), true),
        ((480., 760.), true),
    ] {
        let mut s = crate::probe::start("home", true).unwrap();
        s.settings.lyrics = true;
        s.settings.nowplaying_side_open = words;
        let source = s.source();
        let featherplay_controller::catalog::Source::Fixtures(fixtures) = &*source else {
            panic!("a live source");
        };
        let mut tracks = fixtures.radio().unwrap();
        let named = tracks[0].album.take().unwrap();
        tracks[1].album = None;
        tracks[1].video_type = VideoType::UserVideo;
        assert!(s.play_tracks(tracks.clone(), 0, source.clone()));
        crate::probe::wait(&mut s, |s| Ok(s.player.as_ref().is_some_and(|p| p.audible))).unwrap();
        // It is short, and must not end meanwhile.
        s.send(Action::Toggle);
        crate::probe::wait(&mut s, |s| {
            Ok(s.player.as_ref().is_some_and(|p| !p.playing))
        })
        .unwrap();
        let album = |s: &State| s.player.as_ref()?.current.as_ref()?.album.clone();
        let mut rt = crate::shell::app(s).headless_runtime(size, Env::new(true, 1.));
        frames(&mut rt, 30);
        assert_eq!(album(&rt.state), None, "asked for with the page closed");

        // The songs that go on after it are on their way, and they name it too.
        let mut p = rt.state.player.clone().unwrap();
        let rests = p.clone();
        p.upcoming = Vec::new().into();
        p.queue.more = More::Loading;
        rt.update(|s, _| {
            s.event(UiEvent::Player(p));
            s.navigate(crate::state::Page::NowPlaying);
        });
        frames(&mut rt, 60);
        assert!(rt.find("now-title").is_some() && rt.find("now-album").is_none());
        // What stands round the line, for as much of it as this window has.
        let round = |rt: &Runtime<State>| {
            let all = [
                "now-title",
                "now-artist",
                "now-cover",
                "now-tools",
                "lyrics-menu",
            ];
            all.map(|key| rt.presented(key).map(|e| e.0))
        };
        let before = round(&rt);
        rt.update(|s, _| s.event(UiEvent::Player(rests)));
        let deadline = Instant::now() + Duration::from_secs(10);
        while rt.find("now-year").is_none() {
            assert!(Instant::now() < deadline, "no album at {size:?}, {words}");
            frames(&mut rt, 1);
            assert_eq!(round(&rt), before, "at {size:?}, {words}");
        }
        assert!(rt.find("now-album").is_some(), "at {size:?}, {words}");
        assert_eq!(album(&rt.state), Some(named), "the player knows it too");

        rt.update(|s, _| assert!(s.play_tracks(tracks, 1, source)));
        let deadline = Instant::now() + Duration::from_secs(10);
        while rt.state.current().unwrap().video_type != VideoType::UserVideo {
            assert!(Instant::now() < deadline, "the video doesn't play");
            frames(&mut rt, 1);
        }
        frames(&mut rt, 30);
        assert!(rt.find("now-album").is_none() && rt.find("now-year").is_none());
        assert_eq!(album(&rt.state), None, "guessed for a video");
    }
}

#[cfg(all(windows, feature = "probe"))]
#[test]
fn zooming_a_narrow_window_keeps_more_and_its_help_inside() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-lyrics", true).unwrap();
    s.settings.nowplaying_side_open = false;
    s.settings.system_title_bar = false;
    lyrics::preview_words(&mut s, "come");
    let mut rt = crate::probe::reduced(s, (480., 640.));
    for width in [480., 486., 560., 600., 720.] {
        rt.set_viewport((width, 640.), 2.);
        for zoom in featherplay_store::Settings::ZOOMS {
            rt.update(|s, _| s.settings.zoom = zoom);
            rt.step_headless(0.1);
            let [edge, ..] = rt.presented("caption").unwrap().0;
            let [x, y, w, _] = rt.presented("lyrics-menu").unwrap().0;
            assert!(
                y >= crate::chrome::HEIGHT || x + w <= edge,
                "More at {width}, {zoom}%"
            );
        }
    }
    rt.set_viewport((560., 640.), 2.);
    rt.frame(0.1);
    rt.click("lyrics-language");
    rt.frame(0.5);
    let (x, y) = rt.find("lyrics-translation-toggle").unwrap();
    rt.pointer_move(x, y);
    rt.frame(0.);
    rt.frame(rt.core().help_delay + 0.5);
    rt.frame(0.5);
    let (_, [x, _, w, _]) = rt.help_tooltip().unwrap();
    assert!(x + w <= 560. / 1.5, "Translate help at {x}, width {w}");
}

/// A sheet hides the song or leaves it whole. Check the boxes Rune draws,
/// including a two-line title, the room button and the window caption.
#[cfg(feature = "probe")]
#[test]
fn the_song_and_its_controls_stay_clear_of_up_next() {
    use featherplay_controller::controller::TogetherPhase;
    use rune::{Runtime, tooling::HeadlessScopeGuard};

    fn check(rt: &Runtime<State>, (w, h): (f32, f32), open: bool, case: &str) {
        let all = rt.elements();
        let rect = |key: &str| {
            all.iter()
                .find(|e| {
                    e.key.as_deref() == Some(key) && !e.exiting && e.opacity * e.layer_opacity > 0.
                })
                .map(|e| e.rect)
        };
        assert_eq!(rect("queue-ground").is_some(), open, "{case}");
        for key in [
            "song-back",
            "song-lyrics",
            "song-room",
            "now-tools",
            "player-bar",
            "bar-lyrics",
        ] {
            assert!(rect(key).is_some(), "missing {key}, {case}");
        }
        let visible = !open || w >= 800.;
        for key in ["now-cover", "now-title", "now-artist"] {
            assert_eq!(rect(key).is_some(), visible, "{key}, {case}");
        }
        let mut boxes: Vec<(&str, [f32; 4])> = Vec::new();
        for key in [
            "song-back",
            "song-lyrics",
            "song-room",
            "caption",
            "now-tools",
            "now-cover",
            "now-title",
            "now-artist",
            "now-from",
            "queue-ground",
            "player-bar",
        ] {
            let Some([x, y, width, height]) = rect(key) else {
                continue;
            };
            assert!(
                x >= 0. && y >= 0. && x + width <= w && y + height <= h,
                "{key} outside {case}"
            );
            for &(other, [a, b, c, d]) in &boxes {
                assert!(
                    x + width <= a || a + c <= x || y + height <= b || b + d <= y,
                    "{key} on {other}, {case}"
                );
            }
            boxes.push((key, [x, y, width, height]));
        }
        if rt.state.page == crate::Page::Lyrics && !open {
            let words = lyrics::page_place(&rt.state).expect("no lyrics");
            for key in ["now-title", "now-artist", "now-from"] {
                if let Some([x, y, width, height]) = rect(key) {
                    assert!(
                        x + width <= words.x + words.pads[0] || y + height <= words.y,
                        "{key} under lyrics, {case}"
                    );
                }
            }
        }
    }

    let _scope = HeadlessScopeGuard::enter();
    for page in ["still-now-playing", "still-lyrics"] {
        let mut s = crate::probe::start(page, true).unwrap();
        s.settings.nowplaying_side_open = true;
        if s.page == crate::Page::Lyrics {
            lyrics::preview_words(&mut s, "scripts");
        }
        s.rooms
            .changed(Some(crate::rooms::preview(true, TogetherPhase::Open)));
        let track = s.player.as_mut().unwrap().current.as_mut().unwrap();
        track.title = "An unusually long song title ".repeat(8);
        track.artists[0].name = "An unusually long artist name ".repeat(8);
        let mut rt = crate::probe::reduced(s, (1100., 640.));
        for open in [true, false] {
            for scale in [1., 1.5, 2.] {
                for h in [400., 640., 800.] {
                    for w in [
                        1100., 1040., 1039., 900., 800., 799., 760., 640., 560., 480., 420., 360.,
                        1100.,
                    ] {
                        rt.set_viewport((w, h), scale);
                        rt.step_headless(0.1);
                        check(
                            &rt,
                            (w, h),
                            open,
                            &format!("{page} {w}x{h} at {scale}, open {open}"),
                        );
                    }
                }
            }
            if open {
                rt.update(|s, _| s.toggle_queue());
                for _ in 0..4 {
                    rt.step_headless(0.1);
                }
            }
        }
        if rt.state.page == crate::Page::Lyrics {
            for language in ["pt-BR", "qps-ploc"] {
                if language == "qps-ploc" && !cfg!(debug_assertions) {
                    continue;
                }
                rt.update(move |s, _| {
                    s.settings.language = language.into();
                    crate::i18n::Language::new(&s.settings);
                });
                for scale in [1., 1.5, 2.] {
                    rt.set_viewport((480., 400.), scale);
                    rt.step_headless(0.1);
                    // One language menu sits before More at every width.
                    let [x, _, width, _] = rt.presented("song-lyrics").unwrap().0;
                    let caption = rt.presented("caption").map_or(0., |(r, _)| r[2]);
                    let boundary = x + width + 4. + 2. * BUTTONS + 40. + 2. + caption;
                    for w in [480., 420., 360., boundary, boundary - 1.] {
                        rt.set_viewport((w, 400.), scale);
                        rt.step_headless(0.1);
                        check(&rt, (w, 400.), false, &format!("{language} {w} at {scale}"));
                        let [x, y, width, _] = rt.presented("lyrics-language").unwrap().0;
                        let more = rt.presented("lyrics-menu").unwrap().0;
                        assert!(x + width <= more[0] && y == more[1]);
                        rt.click("lyrics-language");
                        rt.step_headless(0.1);
                        for key in ["lyrics-translation-toggle", "lyrics-romanization-toggle"] {
                            let [x, _, width, _] = rt.presented(key).unwrap().0;
                            assert!(x >= 0. && x + width <= w, "{key} at {w}");
                        }
                        rt.click("lyrics-language");
                        rt.step_headless(0.1);
                    }
                }
            }
        }
    }
}
