use super::*;
use featherplay_controller::fixtures::{FixtureSet, Fixtures};
use featherplay_core::model::TrackId;

#[test]
fn home_art_requests_enough_pixels_on_scaled_displays() {
    assert_eq!(request_edge(224., 1.), 226);
    for (size, scale) in [(224., 1.5), (224., 2.), (168., 1.5), (300., 2.), (544., 2.)] {
        let edge = request_edge(size, scale);
        assert!(edge as f32 >= size * scale, "{size} at {scale}x got {edge}");
    }
    assert_eq!(request_edge(40., 2.), 120);
    assert_eq!(request_edge(544., 4.), 1200);
}

#[cfg(feature = "probe")]
#[test]
fn home_art_keeps_both_crops_visible_while_upgrading_scale() {
    use rune::{App, AppSpec, Env, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let state = crate::probe::start("still-queue", true).unwrap();
    let url = track_url(state.current().unwrap()).unwrap().into_owned();
    let size = (448., 224.);
    let spec = AppSpec::without_init("test", size, |s: &State, _| {
        let track = s.current().unwrap();
        rune::row()
            .child(s.cover(track, 224.))
            .child(s.video_cover(track, 224., 126.))
    });
    let mut rt = App::new(spec)
        .with_state(state)
        .headless_runtime(size, Env::new(true, 1.));
    rt.check_live_only(false);
    for scale in [1.5, 2.] {
        rt.update(|s, _| s.art.scale.set(scale));
        rt.frame(0.);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !perf_ready(&rt.state) {
            if scale == 2. {
                for crop in [Crop::Square, Crop::Video] {
                    assert!(rt.state.art.for_crop(crop)[url.as_str()].ready.is_some());
                }
            }
            assert!(Instant::now() < deadline);
            std::thread::park_timeout(Duration::from_millis(2));
            rt.update(|s, _| {
                s.drain();
            });
            rt.frame(0.);
        }
        let pixels = |crop| {
            rt.state.art.for_crop(crop)[url.as_str()]
                .ready
                .as_ref()
                .unwrap()
                .whole()
                .size()
        };
        let (w, h) = pixels(Crop::Square);
        assert_eq!(w, h);
        assert!(w as f32 >= 224. * scale);
        assert_eq!(pixels(Crop::Video), (w, w * 9 / 16));
        assert!(rt.panic_report().is_none());
    }
}

#[cfg(feature = "probe")]
#[test]
fn the_bar_inherits_a_late_crossfade_request_and_releases_it_on_unmount() {
    let mut s = crate::probe::start("still-home", true).unwrap();
    let outgoing = s.current().unwrap().clone();
    prime_field(&mut s, &outgoing);
    let incoming = s.player.as_ref().unwrap().upcoming[0].clone();
    let url: Arc<str> = track_url(&incoming).unwrap().as_ref().into();
    let mid = 1.;
    begin_turn(&mut s, &incoming, mid, Duration::from_secs(2));
    end_turn(&mut s, None);
    assert!(!s.art.entries.contains_key(&url), "cancel before crossing");

    use featherplay_controller::controller::{Action, UiEvent};
    let mut next = s.player.clone().unwrap();
    next.current = Some(incoming.clone());
    next.playing = true;
    next.crossfade = Some(Duration::from_secs(2));
    #[derive(Debug, Clone, Copy)]
    enum Cut {
        Midpoint,
        LocalPause,
        RemotePause,
    }
    use Cut::*;
    let _commands = s.transport.capture_actions();
    for (up_next, cut) in [
        (false, Midpoint),
        (true, Midpoint),
        (false, LocalPause),
        (false, RemotePause),
    ] {
        s.player.as_mut().unwrap().current = Some(outgoing.clone());
        if !matches!(cut, Midpoint) {
            s.event(UiEvent::Player(next.clone()));
        } else {
            begin_turn(&mut s, &incoming, mid, Duration::from_secs(2));
        }
        let ticket = s.art.entries[&url].loading.as_ref().unwrap().ticket;
        if up_next {
            request(&mut s, &url, Crop::Square, 120);
        }
        // Keep the worker reply queued. Rune removes the departing Up next
        // row before it mounts the new sleeve, all in the same frame.
        match cut {
            Midpoint => {
                s.player.as_mut().unwrap().current = Some(incoming.clone());
                advance_turn(&mut s, mid);
            }
            LocalPause => assert!(s.send(Action::Toggle)),
            RemotePause => {
                let mut paused = next.clone();
                paused.playing = false;
                s.event(UiEvent::Player(paused));
            }
        }
        assert_eq!(s.current(), Some(&incoming));
        if up_next {
            s.art.unmount(&url, Crop::Square);
        }
        request(&mut s, &url, Crop::Square, 120);
        let job = s.art.entries[&url].loading.as_ref().unwrap();
        assert_eq!(
            job.ticket, ticket,
            "mount restarted the cover request with Up next {up_next} at {cut:?}"
        );
        assert_eq!(job.tiles, 1);
        request(&mut s, &url, Crop::Square, 226);
        s.art.unmount(&url, Crop::Square);
        assert_eq!(s.art.entries[&url].loading.as_ref().unwrap().tiles, 1);
        s.art.unmount(&url, Crop::Square);
        assert!(!s.art.entries.contains_key(&url));
    }
}

#[test]
fn supplied_cover_precedes_the_room_fallback_and_invalid_ids_never_become_paths() {
    let fixtures = Fixtures::load_set(FixtureSet::Demo).unwrap();
    let mut track = fixtures
        .track(&TrackId("demo-origami".into()))
        .unwrap()
        .unwrap();
    track.id.0 = "abCD123_4-5".into();
    assert_eq!(track_url(&track).as_deref(), Some("demo://origami"));
    track.thumbnail = None;
    assert_eq!(
        track_url(&track).as_deref(),
        Some("https://i.ytimg.com/vi/abCD123_4-5/hqdefault.jpg")
    );
    track.id.0 = "demo-origami".into();
    assert_eq!(track_url(&track).as_deref(), Some("demo://origami"));
    for id in ["demo-", "demo-../bad", "abCD123/4-5", "demo-C:\\file"] {
        track.id.0 = id.into();
        assert!(track_url(&track).is_none());
    }
}

#[tokio::test]
async fn last_unmount_cancels_and_a_late_result_cannot_replace_the_next_load() {
    let mut art = Artwork::default();
    let url = "demo://origami";
    let start = |art: &mut Artwork| {
        let task = tokio::spawn(std::future::pending::<()>());
        let ticket = art.tick();
        art.entries.entry(url.into()).or_default().loading = Some(Loading {
            ticket,
            tiles: 1,
            handoff: false,
            task: task.abort_handle(),
        });
        (ticket, task)
    };
    let (old, first) = start(&mut art);
    assert!(art.join(url, Crop::Square, 226, false));
    assert!(!art.join(url, Crop::Video, 226, false));
    art.unmount(url, Crop::Square);
    assert!(!first.is_finished());
    art.unmount(url, Crop::Square);
    assert!(first.await.unwrap_err().is_cancelled());
    let (new, _second) = start(&mut art);
    assert!(
        art.finish(url, Crop::Square, old, Err(load::Failure::Retry))
            .is_err()
    );
    assert_eq!(art.entries[url].loading.as_ref().unwrap().ticket, new);
    assert!(art.entries[url].retry_at.is_none());
    let before = Instant::now();
    assert!(
        art.finish(url, Crop::Square, new, Err(load::Failure::Retry))
            .is_err()
    );
    assert!(!art.entries[url].needs(226, false));
    let retry = art.entries[url].retry_at.unwrap();
    let delay = Duration::from_secs(3);
    assert!((before + delay..=Instant::now() + delay).contains(&retry));
    // Age the failure without sleeping. The next tile must start a fresh request.
    art.entries.get_mut(url).unwrap().retry_at = Some(retry - Duration::from_secs(31));
    assert!(!art.join(url, Crop::Square, 226, false));

    let (repair, _third) = start(&mut art);
    assert!(
        art.finish(url, Crop::Square, repair, Err(load::Failure::Refused))
            .is_err()
    );
    let entry = art.entries.get_mut(url).unwrap();
    entry.retry_at = Some(Instant::now());
    assert!(entry.failed().is_none(), "no wake for an exhausted repair");
    assert!(!entry.needs(226, false), "no retry from a new view either");
}

#[test]
fn pressure_releases_the_oldest_pixels_before_the_recent_ones() {
    let mut art = Artwork::default();
    for (url, crop, bytes) in [("old", Crop::Video, 4), ("new", Crop::Square, PIXEL_BUDGET)] {
        let used = Cell::new(art.tick());
        art.for_crop_mut(crop).insert(
            url.into(),
            Entry {
                used,
                ready: Some(Cover {
                    edge: 120,
                    pixels: Pixels::new().into(),
                    file: RefCell::default(),
                    smaller: Vec::new(),
                    bytes,
                    accent: None,
                    dominant: rune::Color::BLACK,
                    fields: None,
                }),
                ..Entry::default()
            },
        );
    }
    art.begin_poll();
    art.begin_view();
    art.prune();
    assert!(!art.videos.contains_key("old"));
    assert!(art.entries["new"].ready.is_some());
}

#[cfg(feature = "probe")]
#[test]
fn resizing_waits_for_one_picture_per_cover_level() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let held = load::hold();
    let mut state = crate::probe::start("still-home-returning", true).unwrap();
    crate::home::lengthen(&mut state);
    let mut rt = crate::probe::reduced(state, (808., 1040.));
    for width in (808..=940).step_by(4) {
        rt.set_viewport((width as f32, 1040.), 1.);
        rt.step_headless(0.);
    }
    {
        let covers = rt.state.art.waiting[0].borrow();
        assert!(!covers.is_empty());
        for waiting in covers.values() {
            let large = waiting
                .pixels
                .iter()
                .filter(|(width, _)| (105..=224).contains(width))
                .count();
            assert_eq!(large, 1, "{large} placeholders for the same level");
        }
    }
    drop(held);
    rest(&mut rt);
    assert!(rt.state.art.waiting[0].borrow().is_empty());
}

#[cfg(feature = "probe")]
#[test]
fn a_cover_fills_in_its_waiting_tile_and_the_playing_or_last_one_builds_a_view() {
    use rune::{App, AppSpec, Env, Runtime, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let held = Held::new();
    let state = quiet_home();
    let mut spec = AppSpec::without_init("test", (300., 100.), |s: &State, _| {
        let up = &s.player.as_ref().unwrap().upcoming;
        rune::row()
            .child(s.cover(&up[0], 96.))
            .child(s.cover(s.current().unwrap(), 96.))
            .child(s.cover(&up[1], 96.))
    });
    spec.poll = Some(|s: &mut State, _, _| s.drain());
    let mut rt = App::new(spec)
        .with_state(state)
        .headless_runtime((300., 100.), Env::new(true, 1.));
    rt.check_live_only(false);
    rt.frame(0.);
    let shown = |rt: &Runtime<State>| {
        let nodes = &rt.core().tree.nodes;
        let drawn = nodes.iter().filter_map(|n| n.vis.pixels.as_ref());
        // A waiting tile holds a clear dot; a cover is larger.
        drawn.filter(|p| p.size().0 > 1).count()
    };
    assert_eq!(shown(&rt), 0, "covers before they load");
    let up = &rt.state.player.as_ref().unwrap().upcoming;
    let urls: Vec<Arc<str>> = [&up[0], rt.state.current().unwrap(), &up[1]]
        .map(|track| track_url(track).unwrap().as_ref().into())
        .into();
    // The loader's own tasks must be gone before the permits are free.
    let tickets: Vec<u64> = urls
        .iter()
        .map(|url| {
            let job = rt.state.art.entries[url].loading.as_ref().unwrap();
            job.task.abort();
            job.ticket
        })
        .collect();
    drop(held);
    // Next song, playing song, last song.
    let mut landed = 0;
    for ((url, ticket), builds) in urls.iter().zip(tickets).zip([false, true, true]) {
        let s = &rt.state;
        let read = load::read(s.source(), url.clone(), Crop::Square, 120);
        let cover = s
            .transport
            .runtime
            .block_on(s.transport.runtime.spawn(read));
        let (key, cover) = (url.clone(), cover.unwrap());
        s.post()
            .send(move |s: &mut State| land(s, &key, Crop::Square, ticket, cover));
        let views = rt.stats.rebuilds;
        rt.frame(0.);
        assert_eq!(rt.stats.rebuilds > views, builds, "built a view for {url}");
        landed += 1;
        assert_eq!(shown(&rt), landed, "the tile shows its cover at once");
    }
    assert!(rt.state.art.waiting.iter().all(|w| w.borrow().is_empty()));
}

/// More covers than the cache takes, all asked for since the last view.
#[cfg(feature = "probe")]
fn crowd(s: &mut State) {
    for n in 0..CAPACITY {
        let used = Cell::new(s.art.tick());
        let entry = Entry {
            used,
            ..Entry::default()
        };
        s.art.entries.insert(format!("other-{n}").into(), entry);
    }
}

/// Home with all it asked for, which would build views of its own.
#[cfg(feature = "probe")]
fn quiet_home() -> State {
    let mut state = crate::probe::start("still-home", true).unwrap();
    crate::probe::wait(&mut state, |s| Ok(crate::home::settled(s))).unwrap();
    // It reads more about the song.
    state.signed_in = false;
    state
}

/// A row of covers that a view has asked for, each with its request. None has
/// arrived, nor will it by itself.
#[cfg(feature = "probe")]
fn waiting_row<const N: usize>() -> (rune::Runtime<State>, [(Arc<str>, u64); N]) {
    let held = Held::new();
    let state = quiet_home();
    let mut spec = rune::AppSpec::without_init("test", (400., 100.), |s: &State, _| {
        s.art.begin_view();
        let up = &s.player.as_ref().unwrap().upcoming;
        rune::row().children((0..N).map(|i| s.cover(&up[i], 96.)))
    });
    spec.poll = Some(|s: &mut State, _, tx| s.poll(tx));
    let mut rt = rune::App::new(spec)
        .with_state(state)
        .headless_runtime((400., 100.), rune::Env::new(true, 1.));
    rt.check_live_only(false);
    rt.frame(0.);
    let up = &rt.state.player.as_ref().unwrap().upcoming;
    let asked = std::array::from_fn(|i| {
        let url: Arc<str> = track_url(&up[i]).unwrap().as_ref().into();
        let job = rt.state.art.entries[&url].loading.as_ref().unwrap();
        job.task.abort();
        (url, job.ticket)
    });
    drop(held);
    (rt, asked)
}

/// Read this cover, for the next frame to take.
#[cfg(feature = "probe")]
fn arrive(s: &State, (url, ticket): &(Arc<str>, u64)) {
    let read = load::read(s.source(), url.clone(), Crop::Square, 120);
    let runtime = &s.transport.runtime;
    let cover = runtime.block_on(runtime.spawn(read)).unwrap();
    let (url, ticket) = (url.clone(), *ticket);
    s.post()
        .send(move |s: &mut State| land(s, &url, Crop::Square, ticket, cover));
}

#[cfg(feature = "probe")]
#[test]
fn a_full_cache_keeps_what_is_on_screen_without_a_view_to_tell_it() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, asked) = waiting_row::<3>();
    crowd(&mut rt.state);

    arrive(&rt.state, &asked[0]);
    let views = rt.stats.rebuilds;
    rt.frame(0.);
    assert_eq!(rt.stats.rebuilds, views, "the tile fills in place");
    assert!(rt.state.art.len() <= CAPACITY, "the limit holds at once");
    let nodes = &rt.core().tree.nodes;
    let mut drawn = nodes.iter().filter_map(|n| n.vis.pixels.as_ref());
    assert!(drawn.any(|p| p.size().0 > 1), "the tile shows its cover");

    let kept = &rt.state.art.entries;
    assert!(asked.iter().all(|(url, _)| kept.contains_key(url)));
    assert!(kept[&asked[0].0].ready.is_some());
}

#[cfg(feature = "probe")]
#[test]
fn a_view_over_budget_does_not_rebuild_for_each_waiting_tile() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, asked) = waiting_row::<4>();
    arrive(&rt.state, &asked[0]);
    rt.frame(0.);
    // Let the first tile stand for a screenful of mounted covers.
    let first = rt.state.art.entries.get_mut(&asked[0].0).unwrap();
    first.ready.as_mut().unwrap().bytes = PIXEL_BUDGET;

    let views = rt.stats.rebuilds;
    for one in &asked[1..3] {
        arrive(&rt.state, one);
        rt.frame(0.);
        assert!(rt.state.art.full.is_some());
        assert_eq!(rt.stats.rebuilds, views, "the tile fills in place");
    }
    assert!(rt.state.art.entries[&asked[0].0].ready.is_some());
    let third = rt.state.art.entries[&asked[2].0].ready.as_ref().unwrap();
    let picture = third.for_size(96., 1.).signature();
    let nodes = &rt.core().tree.nodes;
    let mut shown = nodes.iter().filter_map(|n| n.vis.pixels.as_ref());
    assert!(shown.any(|p| p.signature() == picture && p.size().0 > 1));

    arrive(&rt.state, &asked[3]);
    rt.frame(0.);
    assert!(rt.stats.rebuilds > views, "retire all the placeholders");
    assert!(rt.state.art.entries.values().all(|e| e.asking == 0));
}

/// A list that scrolls draws new tiles and takes old ones away without a view.
#[test]
fn covers_that_left_the_screen_go_first_though_the_last_view_drew_them() {
    let mut art = Artwork::default();
    art.begin_poll();
    art.begin_view();
    let mut tiles = Vec::new();
    for i in 0..8 {
        let pixels = Pixels::from_rgba(1, 1, vec![0; 4]);
        // The full size may be the largest small one once more.
        let smaller = vec![(24, pixels.clone())];
        if i >= 4 {
            tiles.push(pixels.clone());
        }
        let entry = Entry {
            ready: Some(Cover {
                edge: 120,
                pixels: pixels.into(),
                file: RefCell::default(),
                smaller,
                bytes: PIXEL_BUDGET / 4,
                accent: None,
                dominant: rune::Color::BLACK,
                fields: None,
            }),
            ..Entry::default()
        };
        entry.used.set(art.tick());
        art.entries.insert(i.to_string().into(), entry);
    }
    // The light of a page comes from this one, though no tile shows it.
    art.entries["0"].lent.set(art.tick());
    let kept = |art: &Artwork| {
        let mut kept: Vec<_> = art.entries.keys().map(|url| url.to_string()).collect();
        kept.sort();
        kept
    };
    art.prune();
    assert_eq!(kept(&art), ["0", "4", "5", "6", "7"]);
    assert!(art.full.is_some(), "what is on screen is over the limit");

    tiles.clear();
    art.prune();
    assert_eq!(kept(&art), ["0", "5", "6", "7"], "the oldest first");
    assert!(art.full.is_none());
}

/// The view after the last cover changes nothing one can see.
#[cfg(feature = "probe")]
#[test]
fn the_last_cover_builds_no_view_until_a_list_that_scrolls_stands() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, asked) = waiting_row::<2>();
    let views = rt.stats.rebuilds;
    rt.state.art.scrolled = Some(rt.state.clock);
    for one in &asked {
        arrive(&rt.state, one);
        rt.frame(0.1);
    }
    let there = |url| rt.state.art.entries[url].ready.is_some();
    assert!(asked.iter().all(|(url, _)| there(url)));
    assert_eq!(rt.stats.rebuilds, views, "a view between two strokes");

    // It wakes for that by itself.
    let wait = rt.state.art.scrolled.unwrap() + STANDS - rt.state.clock;
    rt.frame(wait + 0.01);
    assert_eq!(rt.stats.rebuilds, views + 1, "retire the placeholders");
    assert!(rt.state.art.entries.values().all(|e| e.asking == 0));
    rt.frame(1.);
    assert_eq!(rt.stats.rebuilds, views + 1, "once");
}

#[cfg(feature = "probe")]
#[test]
fn a_cover_that_keeps_failing_waits_longer_until_one_loads_or_a_page_opens() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, asked) = waiting_row::<2>();
    let [(gone, _), (late, _)] = &asked;
    let s = &mut rt.state;
    let ask = |s: &mut State, url: &Arc<str>| {
        if let Some(entry) = s.art.entries.get_mut(url)
            && entry.loading.is_none()
        {
            entry.retry_at = Some(Instant::now());
            request(s, url, Crop::Square, 120);
        }
        let job = s.art.entries[url].loading.as_ref().unwrap();
        job.task.abort();
        job.ticket
    };
    // Counted from a moment within `during`, however long that takes.
    let waits = |s: &mut State, seconds, during: &dyn Fn(&mut State)| {
        let wait = Duration::from_secs(seconds);
        let before = Instant::now();
        during(s);
        let due = before + wait..=Instant::now() + wait;
        let at = s.art.entries[gone].failed().unwrap();
        assert!(
            due.contains(&at),
            "{at:?} is not {seconds} s later: {due:?}"
        );
    };
    for seconds in [3, 30, 60, 120, 240, 240] {
        let ticket = ask(s, gone);
        waits(s, seconds, &|s| {
            land(s, gone, Crop::Square, ticket, Err(load::Failure::Retry));
        });
    }

    // One that had failed loads. The others are not all due at once.
    let ticket = ask(s, late);
    land(s, late, Crop::Square, ticket, Err(load::Failure::Retry));
    let ticket = ask(s, late);
    arrive(s, &(late.clone(), ticket));
    waits(s, 3, &|s| {
        s.drain();
    });
    assert!(s.art.entries[late].ready.is_some());

    s.navigate(crate::Page::Home);
    assert!(!s.art.entries.contains_key(gone), "asked for as if new");
}

/// The song's page covers the library, which no view draws then, while covers
/// that it waits for land and those of later songs come.
#[cfg(feature = "probe")]
#[test]
fn a_cover_that_filled_a_tile_no_view_has_drawn_yet_stays_until_one_does() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, asked) = waiting_row::<4>();
    let views = rt.stats.rebuilds;
    for one in &asked[..3] {
        arrive(&rt.state, one);
        rt.frame(0.);
    }
    assert_eq!(rt.stats.rebuilds, views, "they fill in place");
    let later_songs = |s: &mut State| {
        s.art.begin_poll();
        s.art.begin_view();
        crowd(s);
        s.art.prune();
        let kept = |(url, _): &&(Arc<str>, u64)| {
            let entry = s.art.entries.get(url);
            entry.is_some_and(|e| e.ready.is_some())
        };
        asked[..3].iter().filter(kept).count()
    };
    assert_eq!(later_songs(&mut rt.state), 3, "a tile would stay empty");

    rt.update(|_, _| {});
    rt.frame(0.);
    assert!(rt.stats.rebuilds > views);
    assert_eq!(later_songs(&mut rt.state), 0, "drawn once, they may go");
}

/// Run until every cover is there and nothing has moved for a second. It gives
/// up when no further cover comes, however long all of them take.
#[cfg(feature = "probe")]
fn rest(rt: &mut rune::Runtime<State>) {
    rt.check_live_only(false);
    let mut there = 0;
    let mut end = Instant::now() + Duration::from_secs(20);
    let mut calm = 0;
    while calm < 60 {
        rt.frame(1. / 60.);
        let covers = rt.state.art.iter();
        let now = covers.filter(|(_, _, e)| e.ready.is_some()).count();
        if now > there {
            there = now;
            end = Instant::now() + Duration::from_secs(20);
        }
        assert!(Instant::now() < end, "never settled");
        if perf_ready(&rt.state) {
            calm += 1;
        } else {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// The player at rest on Home, with its covers in place.
#[cfg(feature = "probe")]
fn resting_home() -> rune::Runtime<State> {
    let mut s = crate::probe::start("still-home", true).unwrap();
    s.player.as_mut().unwrap().playing = false;
    let mut rt = crate::shell::app(s).headless_runtime((1280., 800.), rune::Env::new(true, 1.));
    rest(&mut rt);
    rt
}

/// Tiles filled in place show their cover without a view that drew it. Under
/// the limits they lose it while the window is covered, and ask for it anew.
#[cfg(feature = "probe")]
#[test]
fn a_covered_window_keeps_to_the_limit_and_comes_back_with_every_cover() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, asked) = waiting_row::<4>();
    let views = rt.stats.rebuilds;
    for one in &asked[..3] {
        arrive(&rt.state, one);
        rt.frame(0.);
    }
    assert_eq!(rt.stats.rebuilds, views, "they fill in place");
    let there = |rt: &rune::Runtime<State>| {
        let kept = &rt.state.art.entries;
        let ready = |url: &Arc<str>| kept.get(url).is_some_and(|e: &Entry| e.ready.is_some());
        asked[..3].iter().filter(|(url, _)| ready(url)).count()
    };
    assert_eq!(there(&rt), 3);

    rt.set_live_visible(false);
    (rt.state.wake())();
    rt.frame(0.);
    crowd(&mut rt.state);
    // Songs that played since, each with its colours.
    for (url, entry) in &rt.state.art.entries {
        if url.starts_with("other-") {
            entry.lend(entry.used.get());
        }
    }
    rt.state.art.prune();
    (rt.state.wake())();
    rt.frame(0.);
    assert_eq!(rt.stats.rebuilds, views, "nobody sees a view");
    assert!(rt.state.art.len() <= CAPACITY);
    assert_eq!(there(&rt), 0, "the oldest went");

    rt.set_live_visible(true);
    rt.update(|_, _| {});
    let end = Instant::now() + Duration::from_secs(10);
    while there(&rt) < 3 {
        assert!(Instant::now() < end, "a tile stays empty");
        rt.frame(1. / 60.);
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// In the tray the page is built once more. Its covers stay away until the
/// window is asked for, and are on their way before it is there.
#[cfg(feature = "probe")]
#[test]
fn covers_go_with_the_graphics_and_are_asked_for_as_the_window_opens() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = resting_home();
    let before = rt.state.art.len();
    assert!(before > 3);

    rt.update(|s, _| s.desktop.hidden = true);
    for _ in 0..30 {
        rt.frame(1. / 60.);
    }
    assert_eq!(rt.state.art.len(), before, "it can come back at once");

    let views = rt.stats.rebuilds;
    rt.update(State::graphics_went);
    for _ in 0..30 {
        rt.frame(1. / 60.);
    }
    assert!(
        rt.stats.rebuilds > views,
        "a view is built after the covers went"
    );
    assert_eq!(rt.state.art.len(), 0);

    // The mini player has the song's cover, small.
    let url = track_url(rt.state.current().unwrap()).unwrap().into_owned();
    let mut mini = Overlay::default();
    while mini.pixels(&mut rt.state, Some(&url), 64).is_none() {
        std::thread::sleep(Duration::from_millis(1));
        rt.state.drain();
    }

    // `desktop::show`, before the window has opened.
    wake(&mut rt.state);
    assert_eq!(rt.state.art.len(), before);
    assert!(rt.state.art.iter().all(|(_, _, e)| e.loading.is_some()));
    rt.update(|s, _| s.desktop.hidden = false);
    rest(&mut rt);
    let ready = rt.state.art.iter().filter(|(_, _, e)| e.ready.is_some());
    assert_eq!(ready.count(), before);
}

/// With nothing playing, the first thing that wakes a minimised player is its graphics going.
#[cfg(feature = "probe")]
#[test]
fn covers_go_with_the_graphics_of_a_window_that_nothing_woke_since() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = resting_home();
    assert!(rt.state.art.len() > 3);
    rt.update(|s, tx| {
        s.desktop.hidden = true;
        s.graphics_went(tx);
    });
    for _ in 0..30 {
        rt.frame(1. / 60.);
    }
    assert_eq!(rt.state.art.len(), 0);
}

/// A row's cover goes with its file, and comes back as a row's cover.
#[cfg(feature = "probe")]
#[test]
fn a_cover_kept_in_its_file_goes_with_the_graphics_and_comes_back_so() {
    use featherplay_controller::{catalog::Source, controller::UiEvent};

    /// Not the song that plays: its colours need the full size.
    fn next(s: &State) -> &Track {
        &s.player.as_ref().unwrap().upcoming[0]
    }

    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let covers = tempfile::tempdir().unwrap();
    let file = covers.path().join("small.png");
    let image = image::RgbaImage::from_pixel(120, 120, image::Rgba([40, 90, 200, 255]));
    image.save(file).unwrap();
    // SAFETY: nextest runs each test in its own process, and this one has not
    // started another thread yet.
    unsafe { std::env::set_var("FEATHERPLAY_FIXTURE_COVERS", covers.path()) };
    let mut s = crate::probe::start("still-home", true).unwrap();
    // The recorded set gives every address this cover.
    let set = Arc::new(Fixtures::load_set(FixtureSet::Recorded).unwrap());
    s.transport.catalog.set(Source::Fixtures(set));
    s.event(UiEvent::Account { signed_in: true });
    let mut spec = rune::AppSpec::without_init("test", (100., 100.), |s: &State, _| {
        s.art.begin_view();
        s.cover(next(s), 40.)
    });
    spec.poll = Some(|s: &mut State, _, tx| s.poll(tx));
    let mut rt = rune::App::new(spec)
        .with_state(s)
        .headless_runtime((100., 100.), rune::Env::new(true, 1.));
    rest(&mut rt);
    let packed = |s: &State| {
        let url = track_url(next(s)).unwrap();
        let cover = s.art.entries[url.as_ref()].ready.as_ref().unwrap();
        cover.pixels.get().is_none() && cover.file.borrow().is_some()
    };
    assert!(packed(&rt.state));

    // On a denser screen the row draws the full size, and keeps it.
    for scale in [2., 1.] {
        rt.update(|s, _| s.art.scale.set(scale));
        rest(&mut rt);
        assert!(!packed(&rt.state));
    }

    rt.update(|s, _| s.desktop.hidden = true);
    rt.frame(1. / 60.);
    let views = rt.stats.rebuilds;
    rt.update(State::graphics_went);
    rt.frame(1. / 60.);
    assert!(rt.stats.rebuilds > views, "its tile asks again");
    assert_eq!(rt.state.art.len(), 0);

    wake(&mut rt.state);
    assert_eq!(rt.state.art.len(), 1);
    rt.update(|s, _| s.desktop.hidden = false);
    rest(&mut rt);
    assert!(packed(&rt.state), "it came back with its full size");
}

/// At rest on 240 albums whose covers alone are more than the limit.
#[cfg(feature = "probe")]
fn resting_albums(queue: bool) -> rune::Runtime<State> {
    use featherplay_controller::{catalog::Source, controller::UiEvent};

    let covers = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/controller/fixtures/demo/covers");
    assert!(covers.is_dir());
    // SAFETY: nextest runs each test in its own process, and this one has not
    // started another thread yet.
    unsafe { std::env::set_var("FEATHERPLAY_FIXTURE_COVERS", covers) };
    let mut s = crate::probe::start("still-library", true).unwrap();
    s.player.as_mut().unwrap().playing = false;
    s.settings.queue_open = queue;
    // The recorded set gives every address one of these covers.
    let set = Arc::new(Fixtures::load_set(FixtureSet::Recorded).unwrap());
    s.transport.catalog.set(Source::Fixtures(set));
    s.event(UiEvent::Account { signed_in: true });
    crate::browse::tests::open_albums(&mut s, 240);
    // A 5K screen at 200% needs large covers even with the page capped at 1600 pt.
    let mut rt = crate::shell::app(s).headless_runtime((2560., 1440.), rune::Env::new(true, 2.));
    rest(&mut rt);
    let shown = kept_bytes(&rt.state);
    assert!(shown > PIXEL_BUDGET, "{shown} bytes are too few to tell");
    rt
}

#[cfg(feature = "probe")]
#[test]
fn the_colours_turn_on_a_page_over_the_limit() {
    use featherplay_controller::controller::UiEvent;

    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = resting_albums(false);
    let mut player = rt.state.player.clone().unwrap();
    player.playing = true;
    let mut next = player.clone();
    let mut song = player.upcoming[0].clone();
    song.id = TrackId("the-next-song".into());
    song.thumbnail = Some("https://lh3.googleusercontent.com/the-next-song".into());
    next.current = Some(song.clone());
    next.crossfade = Some(Duration::from_secs(4));
    let mut paused = next.clone();
    (paused.playing, paused.crossfade) = (false, None);
    rt.update(|s, _| {
        s.event(UiEvent::Player(player));
        s.event(UiEvent::Player(next));
    });
    assert!(rt.state.art.turn.is_some());
    let mut turned = [0; 2];
    while rt.state.art.turn.is_some() {
        rt.frame(1. / 60.);
        std::thread::sleep(Duration::from_millis(16));
        let changed = rt.state.current().is_some_and(|now| now.id == song.id);
        turned[usize::from(changed)] += usize::from(turn::frame(&rt.state).is_some());
    }
    assert!(turned.iter().all(|n| *n > 0), "turned {turned:?}");

    rt.update(|s, _| s.event(UiEvent::Player(paused)));
    rest(&mut rt);
    let views = rt.stats.rebuilds;
    for _ in 0..30 {
        (rt.state.wake())();
        rt.frame(1. / 60.);
        assert!(perf_ready(&rt.state), "a cover is read again");
    }
    assert_eq!(rt.stats.rebuilds, views, "the page is at rest");
}

#[cfg(feature = "probe")]
thread_local! {
    /// The covers of Quick search, once it is open, and the requests they made.
    static QUICK: RefCell<Option<([Overlay; 5], HashSet<u64>)>> = const { RefCell::new(None) };
}

/// The probe draws Quick search in its own view. This asks for five covers in
/// the poll before one, as the real window does.
#[cfg(feature = "probe")]
pub(crate) fn quick(s: &mut State) {
    QUICK.with_borrow_mut(|quick| {
        let Some((images, asked)) = quick else {
            return;
        };
        for (i, image) in images.iter_mut().enumerate() {
            image.pixels(s, Some(&quick_url(i)), 120);
            asked.extend(image.pending.as_ref().map(|(_, ticket)| ticket));
        }
    });
}

#[cfg(feature = "probe")]
fn quick_url(i: usize) -> String {
    format!("https://lh3.googleusercontent.com/quick-{i}")
}

#[cfg(feature = "probe")]
#[test]
fn quick_search_over_a_page_over_the_limit_gets_its_covers_and_rests() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = resting_albums(true);
    let page = kept_bytes(&rt.state);
    QUICK.set(Some(Default::default()));
    rt.state.post().send(|_: &mut State| {});
    (rt.state.wake())();
    rest(&mut rt);

    let views = rt.stats.rebuilds;
    for _ in 0..30 {
        (rt.state.wake())();
        rt.frame(1. / 60.);
        assert!(perf_ready(&rt.state), "a cover is read again");
    }
    assert_eq!(rt.stats.rebuilds, views, "the page is at rest");
    let kept = &rt.state.art.entries;
    let there = |i: &usize| {
        kept.get(quick_url(*i).as_str())
            .is_some_and(|e| e.ready.is_some())
    };
    assert_eq!((0..5).filter(there).count(), 5, "a result has no cover");
    let asked = QUICK.with_borrow(|quick| quick.as_ref().unwrap().1.len());
    assert_eq!(asked, 5, "each is asked for once");
    assert!(kept_bytes(&rt.state) > page, "the page lost covers");
}

#[cfg(feature = "probe")]
#[test]
fn a_large_window_keeps_every_cover_it_shows_until_the_page_is_left() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = resting_albums(true);

    // Longer than a cover that was dropped waits before it is asked for.
    let views = rt.stats.rebuilds;
    for _ in 0..75 {
        std::thread::sleep(Duration::from_millis(16));
        (rt.state.wake())();
        rt.frame(1. / 60.);
        assert!(perf_ready(&rt.state), "a cover is read again");
    }
    assert_eq!(rt.stats.rebuilds, views, "the page is at rest");
    let art = &rt.state.art;
    let empty = |e: &Entry| e.ready.is_none() && e.used.get() >= art.view.get();
    assert!(!art.iter().any(|(_, _, e)| empty(e)), "a tile is empty");

    rt.update(|s, _| s.navigate(crate::Page::Home));
    rest(&mut rt);
    let left = kept_bytes(&rt.state);
    assert!(left <= PIXEL_BUDGET, "{left} bytes stay after the page");
}

/// Each view would else ask for it again, and its failure build one more.
#[cfg(feature = "probe")]
#[test]
fn a_cover_that_never_loads_is_asked_for_once() {
    const MISSING: &str = "demo://missing-cover";
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let state = quiet_home();
    let mut spec = rune::AppSpec::without_init("test", (100., 100.), |s: &State, _| {
        s.art.begin_view();
        s.image(Some(MISSING), 96.)
    });
    spec.poll = Some(|s: &mut State, _, tx| s.poll(tx));
    let mut rt = rune::App::new(spec)
        .with_state(state)
        .headless_runtime((100., 100.), rune::Env::new(true, 1.));
    rest(&mut rt);

    // Long after it failed.
    let entry = rt.state.art.entries.get_mut(MISSING).unwrap();
    assert!(entry.ready.is_none() && entry.retry_at.is_some());
    entry.retry_at = Some(Instant::now());
    let views = rt.stats.rebuilds;
    rt.update(|_, _| {});
    rest(&mut rt);
    assert_eq!(
        rt.stats.rebuilds,
        views + 1,
        "its failure built another view"
    );
}

#[cfg(feature = "probe")]
#[test]
fn failed_covers_on_screen_share_one_view_to_be_asked_for_again() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = resting_home();
    let up = &rt.state.player.as_ref().unwrap().upcoming;
    let shown: Vec<Arc<str>> = (0..2)
        .map(|i| track_url(&up[i]).unwrap().as_ref().into())
        .collect();
    let failed = |after: u64| Entry {
        retry_at: Some(Instant::now() + Duration::from_millis(after)),
        failures: 1,
        ..Entry::default()
    };
    let tickets = |rt: &rune::Runtime<State>| -> Vec<Option<u64>> {
        let job = |url: &Arc<str>| Some(rt.state.art.entries.get(url)?.loading.as_ref()?.ticket);
        shown.iter().map(job).collect()
    };
    let step = |rt: &mut rune::Runtime<State>| {
        (rt.state.wake())();
        rt.frame(1. / 60.);
    };

    // A cover of another page wakes nobody, though its time has come.
    rt.state.art.entries.insert("elsewhere".into(), failed(0));
    let views = rt.stats.rebuilds;
    for _ in 0..5 {
        step(&mut rt);
    }
    assert_eq!(rt.stats.rebuilds, views);

    // Only a cover with a picture somewhere is worth a wake.
    let source = rt.state.source();
    assert!(load::may_come(&source, &shown[0]));
    assert!(!load::may_come(&source, "demo://missing-cover"));

    // Two on screen are asked for again together, once the first may be.
    rt.state.art.entries.insert(shown[0].clone(), failed(1_500));
    rt.state.art.entries.insert(shown[1].clone(), failed(8_000));
    rt.update(|_, _| {});
    rt.frame(0.);
    rt.frame(0.);
    assert_eq!(tickets(&rt), [None, None], "it is not time yet");
    let held = Held::new();
    let views = rt.stats.rebuilds;
    assert!(rt.wake_deadline().is_some(), "it wakes for them");
    std::thread::sleep(Duration::from_millis(1_550));
    rt.frame(1.55);
    let asked = tickets(&rt);
    assert!(asked.iter().all(Option::is_some), "asked again: {asked:?}");
    assert_eq!(rt.stats.rebuilds, views + 1, "one view for both");

    // Failing once more changes nothing on screen.
    for (url, ticket) in shown.iter().cloned().zip(asked) {
        let ticket = ticket.unwrap();
        let entry = &rt.state.art.entries[&url];
        entry.loading.as_ref().unwrap().task.abort();
        rt.state.post().send(move |s: &mut State| {
            land(s, &url, Crop::Square, ticket, Err(load::Failure::Retry));
        });
    }
    drop(held);
    step(&mut rt);
    for url in &shown {
        let entry = rt.state.art.entries.get_mut(url).unwrap();
        entry.retry_at = Some(Instant::now());
    }
    for _ in 0..5 {
        step(&mut rt);
    }
    assert_eq!(rt.stats.rebuilds, views + 1, "one view in ten seconds");
    assert_eq!(tickets(&rt), [None, None]);

    // Out of sight they wait; back in sight, their time long come, they load.
    rt.state.art.asked_again = Instant::now().checked_sub(GAP);
    rt.set_live_visible(false);
    step(&mut rt);
    assert_eq!(tickets(&rt), [None, None], "nobody sees them");
    rt.set_live_visible(true);
    let end = Instant::now() + Duration::from_secs(20);
    while shown
        .iter()
        .any(|url| rt.state.art.entries[url].ready.is_none())
    {
        assert!(Instant::now() < end, "never loaded");
        rt.frame(1. / 60.);
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[cfg(feature = "probe")]
#[test]
fn opening_the_song_takes_its_colours_from_the_full_cover() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let start = |width| {
        let mut s = crate::probe::start("still-now-playing", true).unwrap();
        s.player.as_mut().unwrap().playing = false;
        let url: Arc<str> = track_url(s.current().unwrap()).unwrap().into();
        let cover = |s: &mut State, edge| s.hold_reply(|s| ask(s, &url, Crop::Square, edge, false));
        let first = cover(&mut s, width);
        first(&mut s);
        assert_eq!(s.art.entries[&url].ready.as_ref().unwrap().edge, width);
        let full = (width == 120).then(|| cover(&mut s, 226));
        let mut app = crate::shell::app(s);
        app.spec.view = |s, cx| {
            // Ask for another layout before mount, as a virtual queue can.
            let _ = cx.layout("panel");
            el().child(el().key("panel").size(120., 120.))
                .children(crate::song::sees(s, cx))
        };
        let mut rt = app.headless_runtime((1280., 800.), rune::Env::new(true, 1.));
        rt.frame(0.);
        assert!(rt.state.song.bar().is_some(), "no light on the first frame");
        if let Some(full) = full {
            full(&mut rt.state);
        }
        assert_eq!(rt.state.art.entries[&url].ready.as_ref().unwrap().edge, 226);
        rt.frame(1. / 60.);
        rt.state.song.bar().unwrap()[0]
    };
    assert_eq!(start(120), start(226), "kept the thumbnail's colours");
}

#[cfg(feature = "probe")]
#[test]
fn a_theme_that_changed_out_of_sight_takes_its_colours_once_the_cover_is_back() {
    use featherplay_store::settings::ThemeMode;

    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let shown = |first: ThemeMode| {
        let mut s = crate::probe::start("still-now-playing", true).unwrap();
        s.player.as_mut().unwrap().playing = false;
        let theme = |s: &mut State, mode| {
            s.settings.theme = mode;
            s.update_theme();
        };
        theme(&mut s, first);
        let url: Arc<str> = track_url(s.current().unwrap()).unwrap().into();
        let cover = |s: &mut State| s.hold_reply(|s| ask(s, &url, Crop::Square, 226, false));
        cover(&mut s)(&mut s);
        let mut app = crate::shell::app(s);
        app.spec.view = |s, cx| el().children(crate::song::sees(s, cx));
        let mut rt = app.headless_runtime((1280., 800.), rune::Env::new(true, 1.));
        rt.frame(0.);
        rt.frame(1. / 60.);
        // The covers went with the window's graphics.
        reset(&mut rt.state);
        rt.update(|s, _| theme(s, ThemeMode::Light));
        rt.frame(1. / 60.);
        let back = cover(&mut rt.state);
        back(&mut rt.state);
        rt.frame(1. / 60.);
        rt.frame(1.);
        rt.state.song.bar().unwrap()[0]
    };
    assert_eq!(shown(ThemeMode::Dark), shown(ThemeMode::Light));
}

/// The song that was there when the app closed is there as it opens. Its cover comes small
/// for the bar and then larger for Home, and neither may colour the window a second time.
#[cfg(feature = "probe")]
#[test]
fn the_song_at_the_start_colours_the_whole_window_once() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let held = Held::new();
    let mut state = crate::probe::start("still-home", true).unwrap();
    state.settings.accent = featherplay_store::Accent::Cover;
    state.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    let env = rune::Env::new(true, 1.);
    let mut rt = crate::shell::app(state).headless_runtime((1600., 1000.), env);
    let colours = |rt: &rune::Runtime<State>| {
        let s = &rt.state;
        let page = current_field(s).map(|field| field.mean);
        (page, s.theme.accent, crate::controls::tone(s))
    };
    rt.frame(0.);
    rt.frame(1.);
    let mut all = vec![colours(&rt)];
    assert!(all[0].0.is_none(), "the cover is not here yet");
    let url: Arc<str> = track_url(rt.state.current().unwrap()).unwrap().into();
    held.land_at(&rt.state, 120);
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut rests = 0;
    while rests < 60 {
        assert!(Instant::now() < deadline);
        rt.frame(1. / 60.);
        let now = colours(&rt);
        if all.last() != Some(&now) {
            all.push(now);
        }
        if perf_ready(&rt.state) {
            rests += 1;
        } else {
            std::thread::park_timeout(Duration::from_millis(2));
        }
    }
    assert!(rt.state.art.entries[&url].ready.as_ref().unwrap().edge > 120);
    assert_eq!(all.len(), 2, "{all:#?}");

    // One picture is known at both sizes, and no other is taken for it: a placeholder's
    // colours aren't the artwork's.
    let s = &rt.state;
    let songs = &s.player.as_ref().unwrap().upcoming;
    let mut urls: Vec<Arc<str>> = (songs.iter().filter_map(track_url))
        .map(|url| url.as_ref().into())
        .collect();
    urls.sort();
    urls.dedup();
    let read = |physical| -> Vec<Cover> {
        let one = |url: &Arc<str>| {
            let read = load::read(s.source(), url.clone(), Crop::Square, physical);
            Some(s.transport.runtime.block_on(read).ok()?.cover)
        };
        urls.iter().filter_map(one).collect()
    };
    let (small, large) = (read(120), read(640));
    assert!(small.len() > 1 && small.len() == large.len());
    for (i, a) in small.iter().enumerate() {
        for (j, b) in large.iter().enumerate() {
            assert_eq!(a.shows_what(b), i == j, "{} and {}", urls[i], urls[j]);
        }
    }
}

/// Its cover never came, and someone skipped on: the next song's colours are a change that
/// is seen to come, as after any other song.
#[cfg(feature = "probe")]
#[test]
fn a_song_after_one_without_a_cover_brings_its_colours_on_their_way() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let held = Held::new();
    let mut state = crate::probe::start("still-home", true).unwrap();
    state.settings.accent = featherplay_store::Accent::Cover;
    state.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    let env = rune::Env::new(true, 1.);
    let mut rt = crate::shell::app(state).headless_runtime((1600., 1000.), env);
    rt.frame(0.);
    rt.frame(1.);
    let player = rt.state.player.as_mut().unwrap();
    player.current = player.upcoming.first().cloned();
    rt.frame(1.);
    held.land(&rt.state);
    let deadline = Instant::now() + Duration::from_secs(10);
    while rt.state.controls.flow.sleeve().is_none() {
        assert!(Instant::now() < deadline);
        rt.frame(1. / 60.);
    }
    assert!(rt.state.controls.flow.way().is_some());
}

#[cfg(feature = "probe")]
#[test]
fn the_opening_sleeve_fades_only_once_the_thumbnail_looks_stretched() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (width, fade) in [(125, false), (180, true)] {
        let mut s = crate::probe::start("still-settings", true).unwrap();
        s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
        s.settings.queue_open = false;
        s.settings.lyrics = false;
        s.player.as_mut().unwrap().playing = false;
        let mut rt =
            crate::shell::app(s).headless_runtime((2560., 1440.), rune::Env::new(true, 1.5));
        rest(&mut rt);
        assert!(playing_thumbnail_only(&rt.state));
        let held = Held::new();
        rt.update(|s, _| s.navigate(crate::Page::NowPlaying));
        let side = (0..30)
            .find_map(|_| {
                rt.frame(1. / 120.);
                let ([_, _, side, _], _) = rt.presented("now-cover")?;
                let px = physical_width(side, 1.5);
                (px >= width).then_some(px)
            })
            .expect("the sleeve never left the bar");
        assert!(rt.state.scene.rise().moving());
        held.land_at(&rt.state, 780);
        rt.frame(1. / 120.);
        assert!(!playing_thumbnail_only(&rt.state));
        assert_eq!(rt.presented("cover-soft").is_some(), fade, "at {side} px");
    }
}

#[cfg(feature = "probe")]
#[test]
fn a_late_sleeve_fades_over_the_thumbnail_and_leaves_with_the_song_page() {
    use featherplay_store::ReduceMotion;
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for reduced in [false, true] {
        let mut s = crate::probe::start("still-settings", true).unwrap();
        s.settings.reduce_motion = if reduced {
            ReduceMotion::On
        } else {
            ReduceMotion::Off
        };
        s.player.as_mut().unwrap().playing = false;
        s.settings.queue_open = false;
        let mut rt = crate::probe::mount(s, (1100., 760.));
        rest(&mut rt);
        assert!(playing_thumbnail_only(&rt.state));
        let held = Held::new();
        rt.update(|s, _| s.navigate(crate::Page::NowPlaying));
        for _ in 0..45 {
            rt.frame(1. / 60.);
        }
        assert!(playing_thumbnail_only(&rt.state));
        held.land(&rt.state);
        rt.frame(1. / 60.);
        assert!(!playing_thumbnail_only(&rt.state));
        if !reduced {
            let first = rt.presented("cover-soft").expect("no fade").1;
            rt.frame(1. / 60.);
            let second = rt.presented("cover-soft").unwrap().1;
            assert!(0. < second && second < first && first <= 1.);
        } else {
            assert!(rt.presented("cover-soft").is_none());
        }
        rest(&mut rt);
        assert!(rt.presented("cover-soft").is_none());
        rt.update(|s, _| s.back());
        rest(&mut rt);
        assert!(playing_thumbnail_only(&rt.state));
    }
}

#[cfg(feature = "probe")]
const SEARCH: &str = "https://i.ytimg.com/vi/station-001/hqdefault.jpg?sqp=small";
#[cfg(feature = "probe")]
const LARGE: &str = "https://i.ytimg.com/vi/station-001/maxresdefault.jpg";

#[cfg(feature = "probe")]
fn station_covers() -> (tempfile::TempDir, std::path::PathBuf) {
    let covers = tempfile::tempdir().unwrap();
    for file in ["a.png", "b.png"] {
        std::fs::write(covers.path().join(file), []).unwrap();
    }
    // SAFETY: nextest runs this test alone, before the player starts its threads.
    unsafe { std::env::set_var("FEATHERPLAY_FIXTURE_COVERS", covers.path()) };
    let files = Fixtures::load_set(FixtureSet::Recorded).unwrap();
    let small = files.cover_file(SEARCH).unwrap();
    let big = files.cover_file(LARGE).unwrap();
    assert_ne!(small, big);
    image::RgbImage::new(400, 225).save(small).unwrap();
    (covers, big)
}

#[cfg(feature = "probe")]
#[test]
fn a_station_played_from_the_top_result_upgrades_even_at_the_same_requested_size() {
    use crate::browse::tests::{station_search, wait_for};
    let (_covers, big) = station_covers();
    image::RgbImage::new(1280, 720).save(big).unwrap();
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    // This height makes the song's cover ask for the size that the search result has.
    let mut rt = crate::probe::mount(station_search(SEARCH), (1920., 818.));
    rest(&mut rt);
    let search = &rt.state.art.entries[SEARCH].ready.as_ref().unwrap();
    assert_eq!((search.edge, search.whole().size().0), (448, 225));
    let before = search.bytes;
    rt.click("search-open");
    wait_for(&mut rt, "station selected", |rt| rt.state.live().is_some());
    rt.settle_all();
    rt.click("bar-cover");
    rest(&mut rt);
    let side = crate::song::cover_side(&rt.state);
    assert!(
        (385. ..=448.).contains(&side),
        "asked for another size: {side}"
    );
    assert!(playing_pixels(&rt.state).unwrap().size().0 >= side as u32);
    rt.click("song-back");
    rest(&mut rt);
    assert_eq!(
        rt.state.art.entries[SEARCH].ready.as_ref().unwrap().bytes,
        before
    );
}

#[cfg(feature = "probe")]
#[test]
fn only_the_large_live_cover_tries_a_sharper_file_and_keeps_the_search_picture_on_failure() {
    use featherplay_core::model::VideoType;

    let (_covers, big) = station_covers();
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (kind, width, expected) in [
        (VideoType::Live, 1280, 448),
        (VideoType::Live, 120, 225),
        (VideoType::Live, 0, 225),
        (VideoType::Song, 1280, 225),
    ] {
        if width == 0 {
            std::fs::write(&big, b"missing").unwrap();
        } else {
            image::RgbImage::new(width, width * 9 / 16)
                .save(&big)
                .unwrap();
        }
        let mut s = crate::probe::start("still-recorded-settings", true).unwrap();
        let track = s.player.as_mut().unwrap().current.as_mut().unwrap();
        track.id = TrackId("station-001".into());
        track.video_type = kind;
        track.thumbnail = Some(SEARCH.into());
        let mut rt = crate::probe::mount(s, (1100., 800.));
        rest(&mut rt);
        let size = |rt: &rune::Runtime<State>| playing_pixels(&rt.state).unwrap().size().0;
        assert_eq!(size(&rt), 120);
        let before = rt.state.art.entries[SEARCH].ready.as_ref().unwrap().bytes;
        rt.update(|s, _| s.navigate(crate::Page::NowPlaying));
        rest(&mut rt);
        assert_eq!(size(&rt), expected, "{kind:?}, source width {width}");
        if width == 0 {
            // Any further attempt at the missing file would now succeed.
            image::RgbImage::new(1280, 720).save(&big).unwrap();
            rt.set_viewport((2560., 1440.), 1.);
            rest(&mut rt);
            assert_eq!(size(&rt), 225, "retried on resize");
            rt.update(|s, _| s.back());
            rest(&mut rt);
            rt.update(|s, _| s.navigate(crate::Page::NowPlaying));
            rest(&mut rt);
            assert_eq!(size(&rt), 225, "retried on reopening");
        }
        rt.update(|s, _| s.back());
        rest(&mut rt);
        assert_eq!(
            rt.state.art.entries[SEARCH].ready.as_ref().unwrap().bytes,
            before
        );
        assert!(!rt.state.art.entries.contains_key(LARGE));
    }
}

#[cfg(feature = "probe")]
#[test]
fn a_song_first_seen_on_the_open_page_leaves_only_row_pixels() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-settings", true).unwrap();
    s.player.as_mut().unwrap().playing = false;
    s.settings.queue_open = false;
    let mut rt = crate::probe::mount(s, (1100., 760.));
    rest(&mut rt);
    rt.update(|s, _| {
        reset(s);
        s.navigate(crate::Page::NowPlaying);
    });
    rest(&mut rt);
    assert!(playing_pixels(&rt.state).unwrap().size().0 > 120);
    rt.update(|s, _| s.back());
    rest(&mut rt);
    assert!(playing_thumbnail_only(&rt.state));
    assert!(playing_pixels(&rt.state).unwrap().size().0 <= 120);
}

#[cfg(feature = "probe")]
#[test]
fn a_larger_cover_fills_the_tile_already_showing_its_thumbnail() {
    check_upgrade::<300, 40>();
    check_upgrade::<350, 160>();
}

#[cfg(feature = "probe")]
fn check_upgrade<const WIDTH: u32, const SMALL: u32>() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-home", true).unwrap();
    let track = s.player.as_ref().unwrap().upcoming[0].clone();
    prime_field(&mut s, &track);
    let url = track_url(&track).unwrap();
    let held = Held::new();
    let mut spec = rune::AppSpec::without_init("test", (640., 400.), |s: &State, _| {
        let up = &s.player.as_ref().unwrap().upcoming;
        rune::row()
            .child(s.cover(&up[0], WIDTH as f32))
            .child(s.cover(&up[0], SMALL as f32))
            .child(s.cover(&up[1], 96.))
    });
    spec.poll = Some(|s: &mut State, _, _| s.drain());
    let mut rt = rune::App::new(spec)
        .with_state(s)
        .headless_runtime((640., 400.), rune::Env::new(true, 1.));
    rt.check_live_only(false);
    rt.frame(0.);
    let s = &rt.state;
    let (key, entry) = s.art.entries.get_key_value(url.as_ref()).unwrap();
    let thumb = entry.ready.as_ref().unwrap();
    let pixels = thumb.whole().clone();
    let small = thumb.for_pixels(40).clone();
    assert_eq!(pixels.size().0, 226);
    let ticket = entry.loading.as_ref().unwrap().ticket;
    for job in s.art.entries.values().filter_map(|e| e.loading.as_ref()) {
        job.task.abort();
    }
    drop(held);
    let key = key.clone();
    let read = load::read(s.source(), key.clone(), Crop::Square, WIDTH);
    let cover = s
        .transport
        .runtime
        .block_on(s.transport.runtime.spawn(read))
        .unwrap();
    s.post()
        .send(move |s: &mut State| land(s, &key, Crop::Square, ticket, cover));
    let before = rt.stats.commits;
    rt.frame(0.);
    let cover = rt.state.art.entries[url.as_ref()].ready.as_ref().unwrap();
    if SMALL == 160 {
        // The 160px tile now needs the new 224px level instead of the whole.
        assert!(rt.stats.commits > before);
        assert_eq!(cover.for_pixels(160).size().0, 224);
    } else {
        assert_eq!(rt.stats.commits, before);
        assert_eq!(pixels.size().0, 320);
        assert_eq!(small.signature(), cover.for_pixels(40).signature());
    }
}

/// The page takes the song's colours in the first frame of its movement, which
/// has no time to scale the whole cover.
#[cfg(feature = "probe")]
#[test]
fn a_song_that_opens_finds_its_colours_prepared() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut state = crate::probe::start("still-home", true).unwrap();
    state.player.as_mut().unwrap().playing = false;
    let mut rt = crate::browse::tests::window(state, (1280., 800.));
    crate::probe::ceilings::settle(&mut rt);
    // As when a sharper cover has come in since the bar took its light.
    *rt.state.art.sample.get_mut() = super::field::Sample::default();
    rt.update(|_, _| {});
    rt.frame(0.);
    let made = super::field::made();
    let (x, y) = rt.find("bar-cover").unwrap();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1. / 60.);
    assert!(rt.state.scene.song_there());
    assert!(rt.state.song.inks().is_some());
    assert_eq!(super::field::made(), made);
}
