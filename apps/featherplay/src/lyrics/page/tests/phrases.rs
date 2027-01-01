use super::*;

#[test]
fn the_two_phrases_share_a_slot_and_a_translation() {
    let _scope = HeadlessScopeGuard::enter();
    let words = [
        "橋",
        "を",
        "渡りきる",
        "まで",
        "息",
        "を",
        "止めたら",
        "向こう岸",
        "で",
        "君",
        "が",
        "先",
        "に",
        "笑った",
    ];
    let line = Line {
        start: Duration::ZERO,
        text: words.concat(),
    };
    let part = |(i, text): (usize, &&str)| Part {
        start: Duration::from_millis(i as u64 * 600),
        end: Duration::from_millis(i as u64 * 600 + if i == 6 { 240 } else { 560 }),
        text: text.to_string(),
        spaced: false,
    };
    let timed: Vec<_> = words.iter().enumerate().map(part).collect();
    let reading = "Hashi o watarikiru made iki o tometara mukōgishi de kimi ga saki ni waratta";
    for (matched, parts, latin) in [
        (true, timed.clone(), reading),
        (false, Vec::new(), reading),
        (false, timed, "A reading with uncertain boundaries"),
    ] {
        let mut view = state("quick-both-0-paused-ro-tr", true, [1100., 760.]).unwrap();
        let line_timed = parts.is_empty();
        view.reduced = line_timed;
        let song = Words::new(
            "bridge",
            std::slice::from_ref(&line),
            &[parts],
            Timing::default(),
            None,
        )
        .with_added(&[Some(latin.into())], &[Some("You laughed first.".into())]);
        view.words = None;
        view.page.show(Body::Words(Rc::new(song)));
        let mut rt = runtime(view);
        let mut last = None;
        for at in [2500., 4140., 5000., 2500.] {
            rt.update(move |s, _| s.position = at);
            run(&mut rt, 0.2);
            let set = &rt.state.page.layer.as_ref().unwrap().sets[0];
            let n = set.layout.find(Kind::Line(0)).unwrap();
            let block = &set.layout.blocks[n];
            let plate = block.romanized.as_ref().unwrap();
            let tr = block.translated.as_ref().unwrap();
            assert_eq!(block.rolling, matched);
            if line_timed {
                // With no glow or sweep the row needs only its own ink.
                let first = &line.text[block.words.list[0].clone()];
                let copies = rt
                    .elements()
                    .into_iter()
                    .filter(|e| e.text.as_deref() == Some(first));
                assert_eq!(copies.count(), 1);
            }
            let geometry = [
                drawn(&rt, 0),
                block.h,
                block.voice_end(),
                plate.y,
                tr.y - block.shift(),
            ];
            if let Some(before) = last {
                assert_eq!(geometry, before);
            }
            last = Some(geometry);
            let [lyric, reading] = set.lives[n].roll.each_ref().map(|r| r.get()[1]);
            assert_eq!(lyric < 0., matched && at > 4000.);
            assert!((lyric / block.words.height - reading / plate.height).abs() < 0.001);
            assert!(!set.readings.is_empty());
            if !matched {
                assert!(block.words.list.len() > 1);
            }
        }
        if matched {
            let set = &rt.state.page.layer.as_ref().unwrap().sets[0];
            let key = format!("lyrics-page-{}-line-0", set.id);
            let block = &set.layout.blocks[set.layout.find(Kind::Line(0)).unwrap()];
            let top = block.words.y as usize;
            let pixels = rt.capture_subtree_pixels(&key).unwrap();
            let stride = pixels.size().0 as usize * 4;
            let above = &pixels.rgba()[(top - 5) * stride..(top - 2) * stride];
            let glow = above.as_chunks::<4>().0.iter().map(|p| p[3]).max().unwrap();
            assert!((1..80).contains(&glow), "above the lyric: {glow}");
        }
    }
}
