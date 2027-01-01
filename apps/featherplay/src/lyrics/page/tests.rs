use std::time::Duration;

use featherplay_lyrics::{Line, Part, tap::Timing};
use rune::tooling::HeadlessScopeGuard;
use rune::{KeyEvent, Runtime};

use super::plan::{Item, What, plan};
use super::preview::{Preview, body, runtime, state};
use super::sets::{Share, Turn};
use super::travel::Trips;
use super::*;
use crate::ui::motion::Tick;

mod phrases;

#[test]
fn original_reading_and_meaning_keep_their_order_and_room_when_wrapped() {
    let _scope = HeadlessScopeGuard::enter();
    let verse = Line {
        start: Duration::ZERO,
        text: "داخل الطرد محطة صغيرة".into(),
    };
    let romanized = Some("Dākhil aṭ-ṭard maḥaṭṭa ṣaghīra ".repeat(3));
    let translated = Some("The parcel holds a tiny station. ".repeat(3));
    let words = Words::new("a", &[verse], &[], Timing::default(), None)
        .with_added(&[romanized], &[translated]);
    let view = state("quick-both-0", true, [480., 400.]).unwrap();
    let mut place = view.place();
    place.w = 260.;
    place.pair = None;
    for size in [19., 32., 48.] {
        place.size = size;
        let layout = place::Layout::new(&words, &place, true, true);
        let block = &layout.blocks[0];
        let a = &block.words;
        let b = block.romanized.as_ref().unwrap();
        let c = block.translated.as_ref().unwrap();
        assert!(a.size > c.size && c.size > b.size);
        assert_eq!(b.size, (size * 0.42).max(14.));
        assert!(b.list.len() > 1 && c.list.len() > 1);
        assert!(a.end() < b.y && b.end() < c.y && c.end() < block.h);
        let between = block.h - c.end() + a.y;
        assert!(b.y - a.end() < between && c.y - b.end() < between);
        let [reading, meaning] = song::additions(size, false);
        assert_eq!((reading.weight, meaning.weight), (600., 600.));
        let [small_reading, small_meaning] = song::additions(size, true);
        assert!(meaning.size > reading.size && meaning.size > small_meaning.size);
        assert!(small_reading.size > small_meaning.size);

        // The extra rows may run off the foot, but never push the voice into a fade.
        let [top, bottom] = place.fades();
        let y = block.y - layout.offset(0, &place) as f32;
        let room = place.h - top - bottom;
        let high = (a.end() - a.y).min((room / a.height).floor() * a.height);
        assert!(
            y + a.y >= top && y + a.y + high <= place.h - bottom,
            "{size}: {y}"
        );
    }
}

#[test]
fn tall_voices_seek_both_ways_even_when_their_meaning_cannot_fit() {
    let _scope = HeadlessScopeGuard::enter();
    for (look, reduced, by_word) in [
        ("quick-both-0-paused", false, true),
        ("quick-both-0-paused", true, true),
        ("quick-alone-0-paused-full-ro-tr", false, true),
        ("quick-alone-0-paused-full-ro-tr", true, true),
        ("quick-alone-0-paused-full-ro-tr", false, false),
    ] {
        let mut view = state(look, true, [480., 400.]).unwrap();
        view.words = None;
        view.reduced = reduced;
        let text = format!(
            "Start {}now the parcel arrives",
            "the parcel is ready ".repeat(40)
        );
        let end = text.len();
        let parts = if by_word {
            preview::parts(0, 20_000, &text)
        } else {
            Vec::new()
        };
        let line = Line {
            start: Duration::ZERO,
            text,
        };
        let words = Words::new("long", &[line], &[parts], Timing::default(), None)
            .with_added(&[Some("Reading".into())], &[Some("Meaning".into())]);
        view.page.show(Body::Words(Rc::new(words)));
        let mut rt = runtime(view);
        let last = if by_word { 19_950. } else { 5_900. };
        for at in [0., last, 0.] {
            rt.update(|s, _| s.position = at);
            run(&mut rt, 0.75);
            let set = &rt.state.page.layer.as_ref().unwrap().sets[0];
            let [top, bottom] = set.place.fades();
            let block = &set.layout.blocks[0];
            let rows = &block.words;
            assert_eq!(rows.list.last().unwrap().end, end, "{look}");
            assert!(block.romanized.is_none() && block.translated.is_none());
            assert_eq!(set.lives[0].seen.get(), 1.);
            // Compare the row edges in the layout's coordinates. Subtracting a
            // scroll offset and a fractional row height and then adding the
            // height back can move an exact fit past the fade.
            let live = &set.lives[0];
            assert_eq!(live.scale.get(), 1.);
            let scroll = set.y as f32 - live.aside.get()[1];
            let [y, end] = if at == 0. {
                let y = block.y + rows.y;
                [y, y + rows.height]
            } else {
                let end = block.y + rows.end();
                [end - rows.height, end]
            };
            assert!(
                y >= scroll + top && end <= scroll + set.place.pair.unwrap_or(set.place.h - bottom),
                "{look} at {at}, reduced {reduced}: {y}..{end}, scroll {scroll}"
            );
        }
    }
}

/// Rows of a line, `max` letters wide, with every letter half an em.
fn rows(text: &str, max: f32) -> Vec<&str> {
    let width = |s: &str| s.chars().count() as f32 * 0.5;
    let atoms = breaks::atoms(text, std::iter::empty(), width);
    let rows = breaks::rows(text, &atoms, 0.5, max * 0.5);
    rows.into_iter().map(|r| &text[r]).collect()
}

#[test]
fn rows_are_few_and_even_and_break_where_the_voice_does() {
    for (max, want) in [
        (24., "She keeps it locked|up in her pale heart"),
        // After the pause, though the rows are less even.
        (22., "Wait for it,|it’s all she ever knew"),
        // No row ends on a tiny word, and none holds the last one alone.
        (20., "Down by the river|and over the hill"),
        (30., "Running through the|railway yard tonight"),
        (60., "One row is enough for this"),
        // Signs that can't begin or end a row stay with their neighbour.
        (6., "港の「灯り|」が揺れている"),
        (10., "너의 노래를|듣고 있어"),
        (13., "والقمر يمشي|معي إلى البيت"),
        // Longer than a row by itself.
        (10., "so|supercali|fragilist|ic"),
    ] {
        let joined = want.replace('|', if want.contains('港') { "" } else { " " });
        let joined = joined.replace("supercali fragilist ic", "supercalifragilistic");
        let found = rows(&joined, max);
        if want.contains('港') {
            assert!(
                found.len() == 3 && found.iter().all(|r| !r.starts_with('」')),
                "{found:?}"
            );
            assert!(found.iter().all(|r| !r.ends_with('「')), "{found:?}");
            assert_eq!(found.concat(), joined);
        } else if want.starts_with("so|") {
            assert!(found.iter().all(|r| r.len() <= 10), "{found:?}");
            assert_eq!(found[1..].concat(), "supercalifragilistic");
        } else {
            assert_eq!(found, want.split('|').collect::<Vec<_>>());
        }
    }
    // Longer than any line that is sung: every row is filled, without a look at
    // the others, and a word is not measured to its end.
    let many = ["la"; 4001].join(" ");
    let found = rows(&many, 24.);
    assert_eq!((found.len(), found[0].len(), found[500]), (501, 23, "la"));
    let measured = std::cell::Cell::new(0);
    let width = |s: &str| {
        measured.set(measured.get() + s.len());
        s.len() as f32 * 0.5
    };
    let word = "a".repeat(200_000);
    let atoms = breaks::atoms(&word, std::iter::empty(), width);
    let found = breaks::rows(&word, &atoms, 0.5, 12.);
    assert!(measured.get() <= 200 && found.iter().all(|r| r.len() <= 24));
    assert_eq!(found.iter().map(|r| r.len()).sum::<usize>(), word.len());
}

/// Lines as (start, end of the voice).
type Song = &'static [(f64, f64)];

#[test]
fn the_page_arrives_with_the_voice_and_never_hurries() {
    let calm: Song = &[
        (1000., 3000.),
        (4000., 6500.),
        (7000., 9000.),
        (9100., 12_000.),
    ];
    let quick: Song = &[
        (6000., 7900.),
        (7900., 8520.),
        (8520., 9500.),
        (9520., 11_600.),
        (11_620., 12_100.),
        (12_160., 13_000.),
        (13_120., 14_600.),
        (14_620., 15_100.),
        (15_120., 15_800.),
        (15_880., 17_300.),
    ];
    let over: Song = &[
        (1000., 4000.),
        (3200., 6000.),
        (6100., 8000.),
        (8050., 8400.),
    ];
    for (song, by_word) in [
        (calm, true),
        (calm, false),
        (quick, true),
        (quick, false),
        (over, true),
    ] {
        let items: Vec<_> = song
            .iter()
            .enumerate()
            .map(|(i, &(start, end))| Item {
                what: What::Line(i),
                start,
                end: by_word.then_some(end),
            })
            .collect();
        let stops = plan(&items, by_word);
        // Walk the plan as the page does, 100 points a line.
        let mut trips = Trips::default();
        let (mut last, mut stayed) = (f64::MIN, false);
        for (i, stop) in stops.iter().enumerate().skip(1) {
            let (start, _) = song[i];
            assert!(stop.enter <= start, "line {i} lights up late");
            if stop.stay {
                assert!(!stayed, "line {i}: two in a row stand still");
                stayed = true;
                continue;
            }
            assert!(stop.by - last >= 900., "line {i}: two moves within 0.9 s");
            (last, stayed) = (stop.by, false);
            let to = i as f64 * 100.;
            trips.go(stop.go, stop.by - stop.go, trips.target().unwrap_or(0.), to);
            assert_eq!(trips.place(stop.by), Some(to));
            if by_word {
                assert!(
                    (0. ..=140.).contains(&(stop.by - start)),
                    "line {i} by {}",
                    stop.by
                );
                assert!(
                    stop.go >= song[i - 1].1.min(start) - 160.,
                    "line {i} leaves early"
                );
            }
        }
    }

    // Sent back on the way: the page keeps its speed and never jumps.
    let mut trips = Trips::default();
    trips.go(0., 440., 0., 100.);
    let mut was = [0.; 2];
    for ms in 0..1200 {
        let now = f64::from(ms);
        if ms == 180 {
            trips.go(now, 440., 0., -40.);
        }
        let y = trips.place(now).unwrap();
        let bent = (y - 2. * was[1] + was[0]).abs();
        assert!(ms < 2 || bent < 0.02, "a kink of {bent} at {ms} ms");
        was = [was[1], y];
    }
    assert_eq!(was[1], -40.);
}

#[test]
fn a_change_of_place_turns_halfway_without_a_jump() {
    for turn_at in [None, Some(3), Some(6), Some(9), Some(14)] {
        for frame in [1. / 60., 1. / 144.] {
            let mut drive = Motion::default();
            let mut shares = [Share::FULL, Share::default()];
            let mut current = 1;
            let mut was = [1., 0.];
            let mut turn: Option<Turn> = None;
            for n in 0..240_u32 {
                let tick = Tick {
                    now: f64::from(n) * frame,
                    frame: u64::from(n) + 1,
                };
                let turned = turn_at == Some(n);
                if turned {
                    current = 0;
                }
                drive.step(current == 1, tick);
                if n == 0 || turned {
                    let all = shares.iter_mut().enumerate();
                    turn = Some(Turn::new(drive, all.map(|(i, s)| (i == current, s))));
                }
                let turn = turn.as_ref().unwrap();
                for (i, share) in shares.iter_mut().enumerate() {
                    turn.draw(drive, i == current, share);
                    let step = (share.now - was[i]).abs();
                    assert!(step < 0.2, "{step} at frame {n}, turned at {turn_at:?}");
                    was[i] = share.now;
                }
            }
            assert_eq!([was[current], was[1 - current]], [1., 0.]);
        }
    }
}

fn open(name: &str) -> Runtime<Preview> {
    let mut rt = runtime(state(name, true, [1100., 760.]).unwrap());
    rt.frame(0.);
    rt.frame(0.);
    rt
}

fn run(rt: &mut Runtime<Preview>, seconds: f64) {
    for _ in 0..(seconds * 60.).round() as usize {
        rt.frame(1. / 60.);
    }
}

fn top(rt: &Runtime<Preview>, line: usize) -> f32 {
    let set = rt.state.page.layer.as_ref().unwrap().sets.last().unwrap();
    let block = set.layout.find(Kind::Line(line)).unwrap();
    set.layout.blocks[block].y - set.y as f32
}

/// Whether the middle of a line stands where it is read.
fn held(rt: &Runtime<Preview>, line: usize) -> bool {
    let set = rt.state.page.layer.as_ref().unwrap().sets.last().unwrap();
    let block = &set.layout.blocks[set.layout.find(Kind::Line(line)).unwrap()];
    let place = rt.state.place();
    (top(rt, line) + block.h / 2. - place.h * place.hold).abs() < 1.
}

#[test]
fn resizing_across_a_type_size_keeps_the_words_in_sight() {
    let _scope = HeadlessScopeGuard::enter();
    for reduced in [false, true] {
        let wide = [1920., 1080.];
        let mut start = state("blue-both-35000-paused", true, wide).unwrap();
        start.reduced = reduced;
        let mut rt = runtime(start);
        run(&mut rt, 0.5);
        for size in [[799., 600.], wide, [480., 600.]] {
            rt.set_viewport((size[0], size[1]), 1.);
            rt.update(move |s, _| s.size = size);
            rt.frame(1. / 60.);
            let current = rt.state.page.layer.as_ref().unwrap().sets.last().unwrap();
            assert_eq!(current.place, rt.state.place());
            assert_eq!(current.alpha.get(), 1., "{size:?}, reduced {reduced}");
        }
    }
}

#[test]
fn the_words_start_and_end_level_with_the_cover() {
    let _scope = HeadlessScopeGuard::enter();
    for size in [[1100., 760.], [480., 760.]] {
        let at = |ms: u32| {
            let name = format!("blue-both-{ms}-paused");
            let mut rt = runtime(state(&name, true, size).unwrap());
            run(&mut rt, 0.1);
            rt
        };
        // The top of a line's first row, and the bottom of its last.
        let text = |rt: &Runtime<Preview>, line: usize| {
            let set = rt.state.page.layer.as_ref().unwrap().sets.last().unwrap();
            let words = &set.layout.blocks[set.layout.find(Kind::Line(line)).unwrap()].words;
            let from = top(rt, line) + words.y;
            [from, from + words.height * words.list.len() as f32]
        };
        let rt = at(0);
        let (h, [_, y, side]) = (rt.state.place().h, rt.state.measures().cover);
        let [first, _] = text(&rt, 0);
        let [_, last] = text(&at(112_000), 10);
        if size[0] > 800. {
            assert!((first - y).abs() < 1., "{first}, the cover at {y}");
            assert!(
                (last - y - side).abs() < 1.,
                "{last}, it ends at {}",
                y + side
            );
        } else {
            // Under the cover: at the top of the column, below the dots.
            assert!((52. ..60.).contains(&first), "{first}");
            assert!((last - h + 92.).abs() < 1., "{last} of {h}");
        }
        // The light walks down to where it is read, and only then they move.
        assert_eq!(text(&at(25_000), 0)[0], first, "{size:?}");
        assert!(held(&at(43_500), 4), "{size:?}");
    }
}

/// Where the first row of a line is drawn.
fn drawn(rt: &Runtime<Preview>, line: usize) -> f32 {
    let set = rt.state.page.layer.as_ref().unwrap().sets.last().unwrap();
    let n = set.layout.find(Kind::Line(line)).unwrap();
    let lives = &set.lives[n];
    set.top(n, lives.scale.get()) + lives.aside.get()[1]
}

#[test]
fn added_rows_come_softly_and_the_line_that_is_sung_stays() {
    let _scope = HeadlessScopeGuard::enter();
    for reduced in [false, true] {
        let mut rt = open("quick-both-6000-paused");
        rt.update(move |s, _| s.reduced = reduced);
        run(&mut rt, 0.6);
        let lead = rt.state.page.layer.as_ref().unwrap().lit.lead.unwrap();
        let [sung, next] = [lead, lead + 1].map(|i| drawn(&rt, i));
        rt.update(|s, _| {
            let Body::Words(words) = body("quick", false) else {
                unreachable!()
            };
            let extra = vec![Some("Additional information".to_owned()); words.verses.len()];
            let words = Rc::into_inner(words).unwrap().with_added(&[], &extra);
            s.page.show(Body::Words(Rc::new(words)));
            s.extras = [false, true];
        });
        let there = |rt: &Runtime<Preview>| {
            let set = &rt.state.page.layer.as_ref().unwrap().sets[0];
            let n = set.layout.find(Kind::Line(lead)).unwrap();
            set.lives[n].added[1].get()
        };
        rt.frame(0.);
        assert_eq!(there(&rt), 0.);
        assert!(reduced || (drawn(&rt, lead + 1) - next).abs() < 0.1);
        let mut last = 0.;
        for _ in 0..40 {
            rt.frame(1. / 60.);
            assert!((drawn(&rt, lead) - sung).abs() < 0.1, "it moved");
            assert!((last..=1.).contains(&there(&rt)) && there(&rt) - last < 0.5);
            last = there(&rt);
        }
        assert_eq!(last, 1.);
        assert!(drawn(&rt, lead + 1) > next + 10.);
        assert_eq!(rt.wake_deadline(), None);
    }
}

#[test]
fn the_reading_leaves_before_its_space_and_can_return_halfway() {
    let _scope = HeadlessScopeGuard::enter();
    for reduced in [false, true] {
        let mut rt = open("harbour-both-10000-ro-tr-paused");
        rt.update(move |s, _| s.reduced = reduced);
        run(&mut rt, 0.6);
        let lead = rt.state.page.layer.as_ref().unwrap().lit.lead.unwrap();
        let [voice, next] = [lead, lead + 1].map(|i| drawn(&rt, i));
        let ink = |rt: &Runtime<Preview>| {
            let set = &rt.state.page.layer.as_ref().unwrap().sets[0];
            let n = set.layout.find(Kind::Line(lead)).unwrap();
            set.layout.blocks[n]
                .romanized
                .as_ref()
                .map(|_| set.lives[n].added[0].get())
        };
        assert_eq!(ink(&rt), Some(1.));
        for reverse in [true, false] {
            rt.update(|s, _| s.extras = [false, true]);
            rt.frame(0.);
            let mut last = ink(&rt).expect("the reading was cut");
            assert_eq!(last, 1.);
            for _ in 0..3 {
                rt.frame(1. / 60.);
                let seen = ink(&rt).unwrap();
                assert!(seen > 0. && seen < last, "{last} to {seen}");
                assert!((drawn(&rt, lead + 1) - next).abs() < 0.1);
                last = seen;
            }
            if reverse {
                rt.update(|s, _| s.extras = [true, true]);
                rt.frame(0.);
                assert_eq!(ink(&rt), Some(last));
            }
            let meaning = |rt: &Runtime<Preview>| {
                let words = rt.state.page.layer.as_ref().unwrap().body.words().unwrap();
                let text = &words.verses[lead].translated.as_ref().unwrap().text;
                rt.elements()
                    .into_iter()
                    .find(|e| {
                        e.text
                            .as_deref()
                            .is_some_and(|s| !s.is_empty() && text.starts_with(s))
                    })
                    .unwrap()
                    .rect[1]
            };
            let mut last = meaning(&rt);
            for _ in 0..45 {
                rt.frame(1. / 60.);
                assert!((drawn(&rt, lead) - voice).abs() < 0.1);
                let top = meaning(&rt);
                assert!(
                    reduced || (top - last).abs() < 6.,
                    "meaning {last} to {top}"
                );
                last = top;
            }
            assert_eq!(ink(&rt), reverse.then_some(1.));
            assert_eq!(drawn(&rt, lead + 1) < next - 10., !reverse);
            assert_eq!(rt.wake_deadline(), None);
        }
    }
}

#[test]
fn the_latest_reading_wins_even_during_a_resize() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = open("harbour-both-10000-ro-tr-paused");
    run(&mut rt, 0.6);
    let lead = rt.state.page.layer.as_ref().unwrap().lit.lead.unwrap();
    let ink = |rt: &Runtime<Preview>| {
        let set = rt.state.page.layer.as_ref().unwrap().sets.last().unwrap();
        let n = set.layout.find(Kind::Line(lead)).unwrap();
        set.lives[n].added[0].get()
    };
    rt.update(|s, _| s.extras = [false, true]);
    rt.frame(0.);
    for answer in ["A far shore", "The harbour"] {
        rt.frame(1. / 30.);
        let last = ink(&rt);
        assert!(last > 0. && last < 1.);
        rt.set_viewport((480., 720.), 1.5);
        rt.update(move |s, _| {
            s.size = [480., 720.];
            s.letters = featherplay_store::LyricsSize::Large;
            let Body::Words(words) = body("harbour", false) else {
                unreachable!()
            };
            let extra = vec![Some(answer.to_owned()); words.verses.last().unwrap().line + 1];
            let words = Rc::into_inner(words).unwrap().with_added(&[], &extra);
            s.page.show(Body::Words(Rc::new(words)));
        });
        rt.frame(0.);
        assert_eq!(ink(&rt), last);
    }
    run(&mut rt, 0.8);
    let layer = rt.state.page.layer.as_ref().unwrap();
    let verse = &layer.body.words().unwrap().verses[lead];
    assert!(verse.romanized.is_none());
    assert_eq!(verse.translated.as_ref().unwrap().text, "The harbour");
    assert_eq!(rt.wake_deadline(), None);
}

#[test]
fn a_last_word_without_an_end_leaves_the_break_its_dots() {
    let sec = Duration::from_secs;
    let lines = [1, 31].map(|at| Line {
        start: sec(at),
        text: "One two".into(),
    });
    let part = |(text, from, to, spaced): (&str, u64, u64, bool)| Part {
        start: sec(from),
        end: sec(to),
        text: text.into(),
        spaced,
    };
    let line = |a: [u64; 2], b: [u64; 2]| {
        vec![
            part(("One", a[0], a[1], false)),
            part(("two", b[0], b[1], true)),
        ]
    };
    let words = |held: u64| {
        let parts = [line([1, 2], [2, held]), line([31, 32], [32, 33])];
        Words::new("", &lines, &parts, Timing::default(), None)
    };
    // It reaches up to the next line, or really is held for long.
    for (held, gaps) in [(31, vec![[7800., 31_000.]]), (29, vec![])] {
        let words = words(held);
        let found: Vec<_> = words.gaps.iter().map(|g| [g.start, g.end]).collect();
        assert_eq!(found, gaps);
        let leaves = words.plan(1.)[0].leave;
        assert_eq!(leaves < 10_000., held == 31, "{leaves}");
        let delay = words.plan(0.93)[0].enter - words.plan(1.)[0].enter;
        assert!((delay - (1000. / 0.93 - 1000.)).abs() < 0.001);
    }
}

#[test]
fn one_request_can_pass_from_waiting_to_a_notice_and_back_without_a_cut() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = open("looking-both-0-paused");
    let show = |rt: &mut Runtime<Preview>, body| {
        rt.update(move |s, _| s.page.show(body));
        rt.frame(0.);
    };
    let level = |layer: &Layer| {
        let opacity = layer.sets[0].alpha.get();
        if matches!(layer.body, Body::Looking(_)) {
            opacity * layer.bars.1.get()
        } else {
            opacity
        }
    };
    let current = |rt: &Runtime<Preview>| level(rt.state.page.layer.as_ref().unwrap());
    show(&mut rt, Body::Looking("same".into()));
    run(&mut rt, 0.35);
    assert_eq!(current(&rt), 0.);
    run(&mut rt, 0.2);
    assert!((0.3..0.7).contains(&current(&rt)));
    run(&mut rt, 0.3);
    assert_eq!(current(&rt), 1.);
    for body in [
        Body::Down("same".into()),
        Body::Failed("same".into()),
        Body::Looking("same".into()),
        Body::Missing("same".into(), "No lyrics for this song"),
    ] {
        let waiting = matches!(body, Body::Looking(_));
        show(&mut rt, body);
        assert_eq!(current(&rt), 0.);
        let (mut out, mut entering) = (0, 0);
        let (mut old, mut new) = (1., 0.);
        for frame in 1..=96 {
            rt.frame(1. / 120.);
            let left = rt.state.page.leaving.as_ref().map_or(0., level);
            let ink = current(&rt);
            assert!(left <= old && ink >= new);
            if waiting && frame <= 47 {
                assert_eq!(ink, 0.);
                assert!(rt.find("lyrics-page-retry").is_none());
            }
            out += usize::from((0.01..0.99).contains(&left));
            entering += usize::from((0.01..0.99).contains(&ink));
            (old, new) = (left, ink);
        }
        assert!(out >= 3 && entering >= 4, "{out}, {entering}");
        assert_eq!((old, new), (0., 1.));
        assert!(rt.state.page.leaving.is_none());
        assert!(!rt.state.page.armed);
    }
}

#[test]
fn mixed_directions_light_only_the_spoken_word_from_its_own_edge() {
    let _scope = HeadlessScopeGuard::enter();
    for (first, rest, right) in [
        ("Crossing", "הים", false),
        ("לילה", "by the sea", true),
        ("12", "ميناء", false),
        ("ننطلق", "من الميناء", true),
    ] {
        let text = format!("{first} {rest}");
        let line = Line {
            start: Duration::ZERO,
            text: text.clone(),
        };
        let parts = preview::parts(0, 3600, &text);
        let start = parts[0].end.as_secs_f64() * 1000.;
        let mut rt = open("quick-both-0-paused");
        rt.update(move |s, _| {
            let words = Words::new("mixed", &[line], &[parts], Timing::default(), None);
            s.page.show(Body::Words(words.into()));
        });
        run(&mut rt, 0.6);
        let id = rt.state.page.layer.as_ref().unwrap().sets[0].id;
        let key = format!("lyrics-page-{id}-line-0");
        let mut white = |ms| {
            rt.update(|s, _| s.position = ms);
            // After a seek let the line's emphasis settle at this exact
            // song time, so the two visits have the same halo.
            run(&mut rt, 0.6);
            let px = rt.capture_subtree_pixels(&key).unwrap();
            let width = px.size().0 as usize;
            px.rgba()
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .filter(|(_, c)| c[0] > 235 && c[1] > 235 && c[2] > 235 && c[3] > 128)
                .map(|(i, _)| i % width)
                .collect::<Vec<_>>()
        };
        let initial = white(0.);
        let early = white(start * 0.5);
        let first_only = white(start - 1.);
        let all = white(3601.);
        assert!(
            initial.is_empty(),
            "{text}: {} pixels lit early",
            initial.len()
        );
        let counts = [early.len(), first_only.len(), all.len()];
        assert!(
            counts[0] > 0 && counts[0] < counts[1] && counts[1] < counts[2],
            "{text} {counts:?}"
        );
        let mean = |xs: &[usize]| xs.iter().sum::<usize>() as f32 / xs.len() as f32;
        let (a, b) = (mean(&early), mean(&first_only));
        assert!(if right { a > b } else { a < b }, "{text}: {a} to {b}");
        assert_eq!(white(start * 0.5), early, "{text} after seeking back");
    }
}

#[test]
fn nothing_wakes_at_rest_and_a_sung_word_builds_no_view() {
    let _scope = HeadlessScopeGuard::enter();
    for name in [
        "blue-both-38000-paused",
        "harbour-both-10000-ro-tr-paused",
        "blue-both-38000-plain",
        "missing-both-0",
    ] {
        let mut rt = open(name);
        run(&mut rt, 1.);
        assert_eq!(rt.wake_deadline(), None, "{name}");
    }

    // In the middle of a line: frames, but no new view.
    let mut annotated = open("harbour-both-10000-ro-tr");
    run(&mut annotated, 0.5);
    let set = &annotated.state.page.layer.as_ref().unwrap().sets[0];
    let first = &set.layout.blocks[set.layout.find(Kind::Line(0)).unwrap()];
    assert!(first.romanized.is_some() && first.translated.is_some());
    let built = annotated.stats.commits;
    run(&mut annotated, 1.);
    assert_eq!(annotated.stats.commits, built);
    let mut rt = open("blue-both-35000");
    run(&mut rt, 0.5);
    let commits = rt.stats.commits;
    run(&mut rt, 1.);
    assert_eq!(rt.stats.commits, commits);
    assert!(rt.wake_deadline().is_some());
    // Covered in the middle of it, and seen again five seconds on.
    rt.state.seen = false;
    rt.update(|_, _| {});
    rt.frame(0.);
    assert_eq!(rt.wake_deadline(), None, "covered");
    rt.state.position += 5000.;
    rt.state.seen = true;
    rt.update(|_, _| {});
    rt.frame(0.);
    assert!(held(&rt, 3));

    // Between two lines one timer waits, for the page to set off.
    let mut rt = open("blue-both-40500");
    run(&mut rt, 1.);
    let polls = rt.state.polls;
    let clock = 41_500.;
    let due = rt.wake_deadline().expect("the next line");
    assert!(
        (due - (42_770. - 440. - clock) / 1000. - 1.).abs() < 0.03,
        "{due}"
    );
    rt.frame(0.1);
    assert!(rt.state.polls <= polls + 1);
}

#[test]
fn full_screen_with_the_words_alone_shows_the_line_and_the_next() {
    let _scope = HeadlessScopeGuard::enter();
    let shown = |rt: &Runtime<Preview>| {
        let all = rt.elements().into_iter();
        let mut lines: Vec<_> = all
            .filter(|e| e.opacity > 0.01)
            .filter_map(|e| Some((e.key?, e.opacity)))
            .filter(|(key, _)| key.contains("-line-") || key.contains("-gap-"))
            .map(|(key, seen)| (key.splitn(4, '-').last().unwrap().to_owned(), seen))
            .collect();
        lines.sort_by(|a, b| b.1.total_cmp(&a.1));
        lines
    };
    let said = |rt: &Runtime<Preview>, text: &str| {
        let mut all = rt.elements().into_iter();
        all.any(|e| e.text.as_deref() == Some(text))
    };
    let mut rt = runtime(state("blue-alone-36000-full", true, [1568., 882.]).unwrap());
    run(&mut rt, 0.5);
    let two = |a: &str, b: &str| vec![(a.to_owned(), 1.), (b.to_owned(), 1.)];
    assert_eq!(shown(&rt), two("line-3", "line-4"));
    // The next one has an ink of its own, which can be read on every cover.
    let ink = |rt: &Runtime<Preview>, i: usize| {
        let set = rt.state.page.layer.as_ref().unwrap().sets.last().unwrap();
        let is = |b: &place::Block| matches!(b.kind, Kind::Line(l) if l == i);
        let n = set.layout.blocks.iter().position(is).unwrap();
        set.lives[n].ink[0].get()
    };
    assert_eq!(ink(&rt, 4), rt.state.inks().ahead);
    assert!(held(&rt, 3));
    // It always goes with the song.
    let (x, y) = (784., 370.);
    rt.pointer_move(x, y);
    rt.wheel(x, y, -240.);
    rt.key(KeyEvent::from(Key::Down));
    run(&mut rt, 0.3);
    assert!(rt.state.page.follows() && held(&rt, 3));
    // The next one takes over by fades, and none jumps.
    run(&mut rt, 5.);
    let mut was = shown(&rt);
    for _ in 0..120 {
        rt.frame(1. / 60.);
        let now = shown(&rt);
        for (key, seen) in &now {
            let last = was.iter().find(|l| l.0 == *key).map_or(0., |l| l.1);
            assert!((seen - last).abs() < 0.2, "{key}: {last} to {seen}");
        }
        was = now;
    }
    assert_eq!(was, two("line-4", "line-5"));
    // A break has its dots and its name in the place of a line.
    rt.state.position += 51_000.;
    rt.update(|_, _| {});
    run(&mut rt, 1.);
    let gap = shown(&rt)[0].0.clone();
    assert!(gap.starts_with("gap-"), "{gap}");
    assert_eq!(shown(&rt), two(&gap, "line-9"));
    assert!(said(&rt, "Instrumental"));

    // With reduced motion the row that is sung keeps its size.
    let still = |rt: &Runtime<Preview>| {
        let set = rt.state.page.layer.as_ref().unwrap().sets.last().unwrap();
        set.lives.iter().all(|l| l.scale.get() == 1.)
    };
    assert!(!still(&rt));
    let mut rt = open("harbour-both-10000-ro-tr-reduced");
    run(&mut rt, 0.5);
    assert!(still(&rt));
    let set = rt.state.page.layer.as_ref().unwrap().sets.last().unwrap();
    // A line says all that stands in it.
    let all = rt.elements();
    let line = key(set.id, Kind::Line(0));
    let line = all.iter().find(|e| e.key.as_ref() == Some(&line)).unwrap();
    let name = line.accessible_name.as_deref().unwrap_or_default();
    for part in ["Minato no akari", "The harbour lights"] {
        assert!(name.contains(part), "{name}");
    }
}

/// The lines at rest are drawn from values that hold until the next view. They
/// must look as if they followed them.
#[test]
fn lines_at_rest_are_drawn_as_if_they_followed_their_values() {
    let _scope = HeadlessScopeGuard::enter();
    for name in [
        "blue-both-36000",
        "blue-alone-36000-turn",
        "harbour-both-10000-ro-tr",
        "harbour-both-10000-ro-tr-reduced",
        "blue-alone-36000-full",
        "moss-both-20000-plain",
    ] {
        let mut both = [false, true].map(|live| {
            let mut rt = open(name);
            rt.state.page.live = live;
            rt
        });
        let mut rested = 0;
        for frame in 0..600 {
            for rt in &mut both {
                match frame {
                    // The reader looks, the song stops, goes on and jumps.
                    150 => rt.pointer_move(784., 370.),
                    300 | 360 => rt.update(|s, tx| {
                        s.position = s.now(tx.clock());
                        s.since = tx.clock();
                        s.running = !s.running;
                    }),
                    450 => rt.update(|s, _| s.position += 21_000.),
                    _ => {}
                }
                rt.frame(1. / 60.);
            }
            let [fixed, live] = &both;
            assert!(!live.state.page.still);
            if name == "blue-both-36000" {
                // With just the original, no extra rows should animate between verses.
                assert!(!fixed.state.page.layer.as_ref().unwrap().settles());
            }
            rested += usize::from(fixed.state.page.still);
            if frame % 5 != 0 {
                continue;
            }
            let [a, b] = [fixed, live].map(|rt| rt.instances());
            let drawn = [a, b].map(|all| all.iter().map(|i| format!("{i:?}")).collect::<Vec<_>>());
            let other = drawn[0].iter().zip(&drawn[1]).position(|(a, b)| a != b);
            assert!(!a.is_empty() && a.len() == b.len(), "{name}: frame {frame}");
            assert_eq!(other, None, "{name}: frame {frame}");
        }
        assert!(rested > 100, "{name}: at rest in {rested} frames");
    }
}

#[test]
fn skipping_again_preserves_the_ink_of_every_fading_voice() {
    let _scope = HeadlessScopeGuard::enter();
    // Two voices overlap briefly before the next line starts.
    for (start, voices) in [(34_400., 2), (36_000., 1)] {
        let mut rt = open("blue-both-36000-paused");
        rt.update(|s, _| s.position = start);
        run(&mut rt, 0.6);
        assert_eq!(
            rt.state.page.layer.as_ref().unwrap().lit.lines.len(),
            voices
        );
        let ink = |rt: &Runtime<Preview>| {
            let set = &rt.state.page.layer.as_ref().unwrap().sets[0];
            [2, 3].map(|i| {
                let n = set.layout.find(Kind::Line(i)).unwrap();
                set.lives[n].ink[0].get()
            })
        };
        rt.update(|s, _| s.position = 26_000.);
        run(&mut rt, 0.1);
        let fading = ink(&rt);
        if voices == 2 {
            assert_eq!(fading[0], fading[1]);
        }
        // Another skip without advancing the fade cannot change the unsung ink.
        rt.update(|s, _| s.position = 22_000.);
        rt.frame(0.);
        assert_eq!(ink(&rt), fading);
        run(&mut rt, 0.6);
        assert_eq!(rt.wake_deadline(), None);
    }
}

#[test]
fn a_reader_goes_ahead_and_comes_back_with_a_line() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = open("blue-both-36000");
    run(&mut rt, 0.2);
    let id = rt
        .state
        .page
        .layer
        .as_ref()
        .unwrap()
        .sets
        .last()
        .unwrap()
        .id;
    let line = |i: usize| key(id, Kind::Line(i));
    // The arrows let the page go and take the focus along.
    rt.update(move |_, tx| tx.focus_when_shown(key(id, Kind::Line(3)), true));
    rt.frame(0.);
    for _ in 0..8 {
        rt.key(KeyEvent::from(Key::Down));
        rt.frame(1. / 60.);
    }
    assert!(!rt.state.page.follows());
    run(&mut rt, 0.3);
    assert!(rt.find(&line(8)).is_some() && rt.find("lyrics-page-back").is_some());
    let away = top(&rt, 3);
    run(&mut rt, 7.5);
    assert_eq!(
        top(&rt, 3),
        away,
        "the page follows while the reader is ahead"
    );
    // A press on a line goes there in the song, and the page with it.
    let skipped = |rt: &Runtime<Preview>| {
        let set = &rt.state.page.layer.as_ref().unwrap().sets[0];
        let index = set.layout.find(Kind::Line(6)).unwrap();
        set.lives[index].scale.get()
    };
    let quiet = skipped(&rt);
    rt.click(&line(8));
    for _ in 0..60 {
        rt.frame(1. / 60.);
        assert_eq!(skipped(&rt), quiet, "a skipped line took the light");
    }
    assert!(rt.state.page.follows());
    assert!(rt.state.now(rt.clock()) >= 82_770.);
    assert!(held(&rt, 8));
    assert!(rt.find("lyrics-page-back").is_none());

    // The way back turns round halfway from what is seen of it.
    let back = |rt: &Runtime<Preview>| {
        let all = rt.elements();
        let button = all
            .iter()
            .find(|e| e.key.as_deref() == Some("lyrics-page-back"));
        button.map_or(0., |e| e.opacity)
    };
    rt.update(move |_, tx| tx.focus_when_shown(key(id, Kind::Line(8)), true));
    rt.frame(0.);
    rt.key(KeyEvent::from(Key::Home));
    rt.frame(1. / 60.);
    let mut was = back(&rt);
    for _ in 0..60 {
        if was >= 0.4 {
            break;
        }
        rt.frame(1. / 60.);
        was = back(&rt);
    }
    assert!((0.4..1.).contains(&was), "{was}");
    rt.state.page.follow();
    rt.update(|_, _| {});
    let mut most = 0_f32;
    for _ in 0..30 {
        rt.frame(1. / 60.);
        most = most.max((back(&rt) - was).abs());
        was = back(&rt);
    }
    assert!(was == 0. && most < 0.4, "{was}, by steps of {most}");

    // A second seek while the old light is still leaving it.
    let mut quick = open("quick-both-6000-paused");
    let scales = |rt: &Runtime<Preview>| {
        let set = &rt.state.page.layer.as_ref().unwrap().sets[0];
        set.lives.iter().map(|l| l.scale.get()).collect::<Vec<_>>()
    };
    let mut was_scale = scales(&quick);
    for position in [8300., 11_000., 7000., 8900.] {
        quick.update(move |s, _| s.position = position);
        quick.frame(0.);
        for _ in 0..14 {
            quick.frame(0.010);
            let now = scales(&quick);
            for (a, b) in was_scale.iter().zip(&now) {
                assert!((a - b).abs() < 0.007, "at {position} from {a} to {b}");
            }
            was_scale = now;
        }
    }

    // Another song takes over at its own place, with nothing left of the first.
    // One that is skipped before it is seen leaves the first one's words to go.
    for name in ["moss", "harbour"] {
        rt.state.page.show(body(name, false));
        rt.update(|_, _| {});
        run(&mut rt, 0.017);
        let leaving = rt.state.page.leaving.as_ref().unwrap();
        assert_eq!(leaving.sets.last().unwrap().id, id, "{name}");
    }
    run(&mut rt, 0.5);
    assert!(rt.find(&line(8)).is_none() && rt.state.page.leaving.is_none());
}

#[test]
fn choosing_plain_words_starts_at_the_note() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = open("quick-both-19000-paused");
    assert!(top(&rt, 0) < 0.);
    rt.update(|s, _| s.page.show(body("quick", true)));
    run(&mut rt, 0.6);
    assert!(top(&rt, 0) > 0.);
}

#[test]
fn reading_ahead_survives_added_rows_and_the_song_catching_up() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = open("quick-both-6000-paused");
    let layer = rt.state.page.layer.as_ref().unwrap();
    let set = &layer.sets[0];
    let id = set.id;
    let y = set
        .layout
        .offset(set.layout.find(Kind::Line(10)).unwrap(), &set.place);
    rt.update(move |s, tx| {
        s.page.let_go(id, y, tx.clock() * 1000.);
        tx.scroll_to_instant(viewport(id), 0., y as f32);
    });
    run(&mut rt, 0.6);
    let at = top(&rt, 10);
    rt.update(|s, _| s.seen = false);
    run(&mut rt, 0.5);
    assert_eq!(rt.wake_deadline(), None);
    rt.update(|s, _| s.seen = true);
    run(&mut rt, 0.5);
    assert!(!rt.state.page.follows() && (top(&rt, 10) - at).abs() <= 1.);

    rt.update(|s, _| s.position = 17_600.);
    run(&mut rt, 0.6);
    assert!(
        !rt.state.page.follows(),
        "the song caught up without a gesture"
    );
    rt.update(|s, _| s.position = 6000.);
    run(&mut rt, 0.6);
    let original = drawn(&rt, 10);
    rt.update(|s, _| {
        let Body::Words(words) = body("quick", false) else {
            unreachable!()
        };
        let extra = vec![Some("Additional information".to_owned()); words.verses.len()];
        let words = Rc::into_inner(words).unwrap().with_added(&extra, &extra);
        s.page.show(Body::Words(Rc::new(words)));
        s.extras = [true; 2];
    });
    for turn in [false, true] {
        if turn {
            rt.update(|s, _| s.extras = [false; 2]);
        }
        for step in 0..36 {
            rt.frame(1. / 60.);
            let now = drawn(&rt, 10);
            assert!(
                (now - original).abs() < 0.1,
                "read line shifted from {original} to {now} at {step}"
            );
        }
        assert!((top(&rt, 10) - at).abs() <= 1.);
    }
    rt.update(|s, _| s.position = 17_600.);
    run(&mut rt, 0.6);
    assert!(!rt.state.page.follows());

    // Turn the wheel as the next line is coming up. Only the full player has
    // both the page's travel and the window's wheel handler.
    let mut s = crate::probe::start("still-lyrics", true).unwrap();
    s.settings.nowplaying_side_open = false;
    s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    let mut rt = crate::probe::mount(s, (1100., 760.));
    for _ in 0..10 {
        rt.frame(0.02);
    }
    rt.update(|s, _| {
        let mut sheet = crate::lyrics::Sheet::default();
        sheet.lines = (0..30)
            .map(|i| featherplay_lyrics::Line {
                start: std::time::Duration::from_secs(i * 4),
                text: format!("Sample {i:02}"),
            })
            .collect();
        crate::lyrics::install(s, sheet.into(), true);
        s.position_ms = 60_000;
    });
    rt.frame(0.01);
    rt.frame(1.);
    rt.update(|s, _| s.position_ms = 64_000);
    for _ in 0..12 {
        rt.frame(0.01);
    }
    let line = rt
        .elements()
        .into_iter()
        .filter_map(|e| e.key)
        .find(|key| key.starts_with("lyrics-page-") && key.ends_with("-line-15"))
        .unwrap();
    let y = rt.presented(&line).unwrap().0[1];
    rt.wheel(800., 350., -96.);
    for _ in 0..30 {
        rt.frame(0.01);
    }
    assert!(y - rt.presented(&line).unwrap().0[1] >= 95.);

    // The way back belongs to the page, even when it opens on a saved place.
    let back = |rt: &Runtime<crate::State>| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("lyrics-page-back"))
            .map_or(0., |e| e.opacity)
    };
    rt.frame(0.5);
    assert_eq!(back(&rt), 1.);
    rt.key(KeyEvent::from(Key::Escape));
    for _ in 0..24 {
        rt.frame(1. / 120.);
    }
    assert_eq!(back(&rt), 0.);
    for _ in 24..120 {
        rt.frame(1. / 120.);
    }
    rt.click("bar-cover");
    rt.frame(1. / 120.);
    assert_eq!(back(&rt), 0.);
    for _ in 0..120 {
        rt.frame(1. / 120.);
    }
    assert_eq!(back(&rt), 1.);
}

#[test]
fn a_break_only_wakes_for_dots_in_sight() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = open("blue-both-1000");
    let set = &rt.state.page.layer.as_ref().unwrap().sets[0];
    let (id, end) = (set.id, f64::from(set.layout.end(set.place.h)));
    rt.update(move |s, tx| {
        s.page.let_go(id, end, tx.clock() * 1000.);
        tx.scroll_to_instant(viewport(id), 0., end as f32);
    });
    run(&mut rt, 1.);
    assert!(top(&rt, 0) < 0.);
    let wait = rt.wake_deadline().unwrap() - rt.clock();
    assert!(wait > 1., "woke after {wait}");
    rt.update(|s, _| s.page.follow());
    run(&mut rt, 1.);
    assert!(rt.wake_deadline().unwrap() - rt.clock() < 0.12);
}
