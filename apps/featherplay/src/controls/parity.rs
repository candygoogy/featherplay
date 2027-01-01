//! Main-window controls with frozen playback and the offline action recorder.
use std::time::Duration;

use featherplay_controller::controller::{Action, SleepAction, SleepKind, SleepState, UiEvent};
use featherplay_controller::place::Place;
use featherplay_core::model::{AlbumId, RepeatMode, TrackId};
use rune::{Env, Key, Runtime, WheelEvent, tooling::HeadlessScopeGuard};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::State;
use crate::probe::press;

fn window(width: f32) -> Runtime<State> {
    let s = crate::probe::start("still-home", true).unwrap();
    featherplay_core::i18n::select("en");
    crate::probe::reduced(s, (width, 680.))
}

fn report(rt: &mut Runtime<State>, event: UiEvent) {
    rt.update(|s, _| s.event(event));
    rt.frame(0.);
}

// Home may prepare visible songs while a gesture settles.
fn sent(actions: &mut UnboundedReceiver<Action>) -> Vec<Action> {
    std::iter::from_fn(|| actions.try_recv().ok())
        .filter(|a| !matches!(a, Action::Prepare(_)))
        .collect()
}

fn shows(rt: &Runtime<State>, text: &str) -> bool {
    rt.elements()
        .iter()
        .any(|e| !e.exiting && e.opacity > 0. && !e.text_cut && e.text.as_deref() == Some(text))
}

fn empty_window(width: f32) -> Runtime<State> {
    let mut rt = window(width);
    let mut empty = rt.state.player.clone().unwrap();
    empty.current = None;
    empty.playing = false;
    empty.upcoming = Default::default();
    report(&mut rt, UiEvent::Player(empty));
    rt
}

#[test]
fn empty_bar_keeps_status_when_zoomed() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = empty_window(480.);
    let mut results = Vec::new();
    for width in [480., 400., 360., 320.] {
        rt.set_viewport((width, 600.), 1.);
        rt.frame(0.);
        rt.frame(0.5);
        let label = rt
            .elements()
            .into_iter()
            .find(|e| e.path.contains("bar-empty") && e.text.as_deref() == Some("Nothing playing"));
        results.push((width, label.map(|e| (e.rect, e.text_cut, e.text_size))));
    }
    assert!(
        results
            .iter()
            .all(|(_, v)| v.is_some_and(|(r, cut, _)| r[2] > 0. && !cut)),
        "{results:?}"
    );
}

#[test]
fn empty_bar_leaves_room_for_more_in_each_language() {
    use featherplay_controller::{catalog::Source, controller::TogetherPhase};
    use featherplay_core::i18n;

    let _scope = HeadlessScopeGuard::enter();
    let mut rt = empty_window(320.);
    for action in ["bar-find", "bar-room", "bar-retry"] {
        if action == "bar-room" {
            let guest = crate::rooms::tests::room(false, TogetherPhase::Open);
            report(&mut rt, UiEvent::Together(Some(guest)));
        } else if action == "bar-retry" {
            report(&mut rt, UiEvent::Together(None));
            rt.state.transport.catalog.set(Source::Unreachable);
            report(&mut rt, UiEvent::Unreachable);
        }
        for language in std::iter::once("en").chain(i18n::languages().iter().map(|l| l.code)) {
            assert!(i18n::select(language));
            rt.update(|_, _| {});
            rt.frame(0.1);
            let status = rt.state.tr(if action == "bar-retry" {
                "Offline"
            } else {
                "Nothing playing"
            });
            let label = rt
                .elements()
                .into_iter()
                .find(|e| e.path.contains("bar-empty") && e.text.as_deref() == Some(&status))
                .unwrap();
            let [x, _, w, _] = rt.presented(action).unwrap().0;
            let more = rt.presented("more").unwrap().0[0];
            assert!(!label.text_cut && label.rect[2] > 0., "{status}");
            assert!(
                label.rect[0] + label.rect[2] < x && x + w < more,
                "{language} {action}"
            );
        }
    }
}

#[test]
fn an_empty_bar_finds_music_without_choosing_a_song() {
    use crate::Page;
    use featherplay_controller::catalog::Source;
    use featherplay_controller::controller::TogetherPhase;

    let _scope = HeadlessScopeGuard::enter();
    let mut rt = empty_window(480.);
    report(&mut rt, UiEvent::Account { signed_in: false });
    for page in [Page::Home, Page::Settings, Page::NowPlaying] {
        rt.update(|s, _| s.navigate(page));
        rt.frame(0.);
        let mut actions = rt.state.transport.capture_actions();
        rt.click("bar-find");
        rt.frame(0.);
        assert_eq!(rt.presented_focus_key(), Some("search"), "{page:?}");
        assert!(rt.state.current().is_none());
        assert!(!sent(&mut actions).iter().any(|a| matches!(
            a,
            Action::Toggle | Action::Play { .. } | Action::QueueFrom(..) | Action::Queue(_)
        )));
    }
    let guest = crate::rooms::tests::room(false, TogetherPhase::Open);
    report(&mut rt, UiEvent::Together(Some(guest)));
    assert!(rt.find("bar-find").is_none());
    rt.click("bar-room");
    assert_eq!(rt.state.page, Page::Room);
    assert!(rt.state.following());
    report(&mut rt, UiEvent::Together(None));
    rt.state.transport.catalog.set(Source::Unreachable);
    report(&mut rt, UiEvent::Unreachable);
    assert!(rt.find("bar-find").is_none());
    assert!(shows(&rt, "Offline"));
    let mut actions = rt.state.transport.capture_actions();
    rt.click("bar-retry");
    assert!(matches!(sent(&mut actions).as_slice(), [Action::Reconnect]));
}

#[test]
fn the_song_highlight_and_target_fit_both_names_with_the_page_open_or_closed() {
    use featherplay_core::model::{ArtistId, ArtistRef};
    let _scope = HeadlessScopeGuard::enter();
    for width in [480., 799., 800., 985., 1040., 1100., 1568., 2560.] {
        let mut rt = window(width);
        let mut player = rt.state.player.clone().unwrap();
        let track = player.current.as_mut().unwrap();
        track.title = "Idol".into();
        let id = ArtistId("band".into());
        track.artists = vec![ArtistRef {
            name: "YOASOBI".into(),
            id: Some(id.clone()),
        }];
        let rect = |rt: &Runtime<State>, key: &str| rt.presented(key).unwrap().0;
        let mut long = player.clone();
        long.current.as_mut().unwrap().title = "Long ".repeat(80);
        let click = |rt: &mut Runtime<State>, x, y| {
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.2);
        };
        let mut artist = player.clone();
        artist.current.as_mut().unwrap().artists[0].name = "Long ".repeat(80);
        let mut longest = 0.;
        let start = rect(&rt, "bar-title")[0];
        for song in [long, artist, player] {
            report(&mut rt, UiEvent::Player(song));
            let target = rect(&rt, "bar-current");
            // The names slide towards the arrow, the edge stays at rest.
            let [_, y, w, h] = rect(&rt, "bar-title");
            assert!(width < 800. || w <= 400., "{width}: {w}");
            let edge = start + w + 10.;
            let over = y + h * 0.5;
            rt.pointer_move(edge - 5., over);
            rt.frame(0.2);
            for open in [false, true] {
                assert_eq!(rt.state.page.is_stage(), open);
                // A previous song's name can travel eight points to the left.
                let [cover, _, side, _] = rect(&rt, "bar-cover");
                assert!(
                    cover + side + 8. <= rect(&rt, "bar-title")[0],
                    "{width}, open {open}"
                );
                let ground = rt
                    .elements()
                    .into_iter()
                    .find(|e| e.key.as_deref() == Some("bar-ground"))
                    .unwrap();
                assert!(
                    ground.effective_fill.is_some_and(|c| c.a > 0.),
                    "{width}, open {open}"
                );
                assert_eq!(ground.rect, target);
                assert_eq!(rect(&rt, "bar-current"), target);
                assert_eq!(target[0] + target[2], edge);
                click(&mut rt, edge - 5., over);
                assert_ne!(rt.state.page.is_stage(), open, "{width} {target:?}");
            }
            longest = target[2].max(longest);
        }
        rt.settle_all();
        let target = rect(&rt, "bar-current");
        assert!(target[2] < longest);
        let mut actions = rt.state.transport.capture_actions();
        let [_, y, _, h] = rect(&rt, "bar-title");
        let beside = target[0] + target[2] - 5.;
        click(&mut rt, beside + 8., y + h * 0.5);
        assert_eq!(rt.state.page, crate::Page::Home, "{width} {target:?}");
        rt.secondary_down(beside + 8., y + h * 0.5);
        rt.secondary_up(beside + 8., y + h * 0.5);
        rt.frame(0.2);
        assert!(rt.find("actions-panel").is_none());
        let key = if width < 800. { "play" } else { "like" };
        let [left, top, _, high] = rect(&rt, key);
        assert!(target[0] + target[2] + 6. <= left);
        click(&mut rt, left - 3., top + high * 0.5);
        assert_eq!(
            rt.state.page,
            crate::Page::Home,
            "gap at {width} {key} {left}"
        );
        assert!(sent(&mut actions).is_empty());
        click(&mut rt, left + 2., top + high * 0.5);
        assert_eq!(rt.state.page, crate::Page::Home);
        assert!(!sent(&mut actions).is_empty(), "{key} at {width}");
        let [artist, _, length, _] = rect(&rt, "bar-artist");
        assert!(artist + length < beside);
        rt.click("bar-artist");
        assert!(crate::browse::showing_place(&rt.state, &Place::Artist(id)));
        rt.secondary_down(beside, y + h * 0.5);
        rt.secondary_up(beside, y + h * 0.5);
        rt.frame(0.2);
        assert!(rt.find("actions-panel").is_some());
    }
}

#[test]
fn short_final_artist_keeps_a_link() {
    use featherplay_core::model::{ArtistId, ArtistRef};
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(1568.);
    for last in ["I", "J", "V", "i"] {
        let mut player = rt.state.player.clone().unwrap();
        player.current.as_mut().unwrap().artists = ["Jay", last]
            .into_iter()
            .map(|name| ArtistRef {
                name: name.into(),
                id: Some(ArtistId(name.into())),
            })
            .collect();
        report(&mut rt, UiEvent::Player(player));
        rt.frame(0.5);
        for area in ["home", "bar"] {
            assert!(rt.find(&format!("{area}-artist")).is_some(), "{area}: Jay");
            assert!(
                rt.find(&format!("{area}-artist-1")).is_some(),
                "{area}: {last}"
            );
        }
    }
}

#[test]
fn short_credits_show_every_letter() {
    use featherplay_core::model::ArtistRef;
    let _scope = HeadlessScopeGuard::enter();
    for names in [&["Jay", "Lou"][..], &["Ty", "Kay", "Roy", "Amy"]] {
        let mut rt = window(1568.);
        let mut player = rt.state.player.clone().unwrap();
        player.current.as_mut().unwrap().artists = names
            .iter()
            .map(|&name| ArtistRef {
                name: name.into(),
                id: None,
            })
            .collect();
        report(&mut rt, UiEvent::Player(player));
        let cut = rt.elements().iter().find_map(|e| {
            let start = e.text.as_deref()?.strip_suffix('…')?;
            let of = names.iter().any(|name| name.starts_with(start));
            of.then(|| e.text.clone())
        });
        assert_eq!(cut, None, "{names:?}");
        let all = rt.elements();
        for area in ["home-details", "bar-names"] {
            for &name in names {
                assert!(
                    all.iter().any(|e| {
                        e.path.contains(area) && e.text.as_deref() == Some(name) && !e.text_cut
                    }),
                    "missing {name} in {area}"
                );
            }
        }
    }
}

#[test]
fn every_credit_opens_its_own_page_without_playing() {
    use featherplay_core::model::{ArtistId, ArtistRef};
    let _scope = HeadlessScopeGuard::enter();
    for width in [480., 800., 1100., 1568.] {
        let mut rt = window(width);
        let mut player = rt.state.player.clone().unwrap();
        let track = player.current.as_mut().unwrap();
        track.artists = [("Guest", None), ("Ada", Some("a")), ("Lou", Some("b"))]
            .map(|(name, id)| ArtistRef {
                name: name.into(),
                id: id.map(|id| ArtistId(id.into())),
            })
            .into();
        report(&mut rt, UiEvent::Player(player));
        let mut actions = rt.state.transport.capture_actions();
        let link = |rt: &Runtime<State>, name: &str| rt.find_by_role_in("player-bar", "link", name);
        assert!(link(&rt, "Guest").is_err());
        for (name, id) in [("Ada", "a"), ("Lou", "b")] {
            assert!(link(&rt, name).is_ok(), "{width} {name}");
            if name == "Ada" {
                rt.click_by_role_in("player-bar", "link", name);
            } else {
                rt.focus_by_role_in("player-bar", "link", name);
                rt.key(Key::Enter.into());
                rt.key_up(Key::Enter.into());
            }
            rt.frame(0.);
            let page = Place::Artist(ArtistId(id.into()));
            assert!(
                crate::browse::showing_place(&rt.state, &page),
                "{width} {name}"
            );
            assert!(sent(&mut actions).is_empty());
        }
        // The page gives the focus to its Play button when it comes.
        crate::browse::tests::wait_for(&mut rt, "artist", |rt| !rt.state.browse.loading());
        let mut player = rt.state.player.clone().unwrap();
        let track = player.current.as_mut().unwrap();
        let names = [
            "Josh Woodward",
            "DoKashiteru",
            "Snowflake",
            "Scott Buckley",
            "Ada",
            "Lou",
            "Mia",
            "Ben",
            "Kim",
            "Sara",
            "Zoe",
            "Sam",
        ];
        track.artists = names
            .iter()
            .enumerate()
            .map(|(i, name)| ArtistRef {
                name: (*name).into(),
                id: Some(ArtistId(i.to_string())),
            })
            .collect();
        report(&mut rt, UiEvent::Player(player));
        assert!(link(&rt, "Josh Woodward").is_ok());
        assert!(
            link(&rt, "Sam").is_err(),
            "hidden artist is still a tab stop at {width}"
        );
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.rect[1] > 560. && e.text.as_deref().is_some_and(|t| t.ends_with('…'))),
            "no ellipsis at {width}"
        );
        if width == 480. {
            let (x, y) = rt.find("bar-cover").unwrap();
            rt.secondary_down(x, y);
            rt.secondary_up(x, y);
            rt.frame(0.2);
            let [x, y, w, h] = rt.presented("actions-panel").unwrap().0;
            rt.wheel_event(WheelEvent::new(0., -1000.).at(x + w / 2., y + h / 2.));
            rt.frame(0.3);
            rt.click("song-artist-11");
        } else {
            rt.update(|_, tx| tx.focus("bar-current", true));
            rt.frame(0.);
            press(&mut rt, Key::ContextMenu);
            for _ in 0..30 {
                if rt.presented_focus_key() == Some("song-artist-11") {
                    break;
                }
                press(&mut rt, Key::Down);
            }
            assert_eq!(rt.presented_focus_key(), Some("song-artist-11"));
            press(&mut rt, Key::Enter);
        }
        assert!(crate::browse::showing_place(
            &rt.state,
            &Place::Artist(ArtistId("11".into()))
        ));
        assert!(sent(&mut actions).is_empty());
    }
}

#[test]
fn home_names_the_release_only_for_the_song_it_belongs_to() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(1568.);
    let tracks = rt
        .state
        .transport
        .catalog
        .fixtures()
        .unwrap()
        .radio()
        .unwrap();
    let mut player = rt.state.player.clone().unwrap();
    for single in [false, true] {
        let mut track = tracks
            .iter()
            .find(|t| {
                t.album
                    .as_ref()
                    .is_some_and(|a| (a.title == t.title) == single)
            })
            .unwrap()
            .clone();
        let album = track.album.clone().unwrap();
        let artist = track.artists[0].name.clone();
        track.title.clone_from(&album.title);
        player.current = Some(track);
        report(&mut rt, UiEvent::Player(player.clone()));
        assert!(
            rt.elements().iter().any(|e| {
                e.path.contains("home-title") && e.text.as_deref() == Some(&album.title)
            }),
            "the song being credited must be named beside its artists"
        );
        if single {
            assert!(rt.find("home-year").is_none());
        }
        let positions = |rt: &Runtime<State>| {
            ["home-portrait", "home-artist", "home-album", "home-actions"]
                .map(|key| rt.presented(key).unwrap().0)
        };
        let before = positions(&rt);
        let start = std::time::Instant::now();
        while super::release(&rt.state, &album.id).is_none() {
            assert!(start.elapsed() < Duration::from_secs(5));
            rt.step_headless(0.);
        }
        rt.frame(0.);
        let after = positions(&rt);
        assert_eq!(before[0], after[0]);
        assert_eq!(before[1], after[1]);
        assert_eq!(before[2][..2], after[2][..2]);
        assert_eq!(before[3], after[3]);
        assert_eq!(rt.find("home-year").is_some(), !single);
        if !single {
            assert!(after[1][1] + after[1][3] <= after[2][1]);
            assert!(shows(&rt, &album.title));
            rt.set_viewport((480., 680.), 1.);
            rt.frame(0.);
            // The one-line credit keeps the artist and year first. Make room
            // for the album's minimum link between the two separators.
            let [x, _, room, _] = rt.presented("home-details").unwrap().0;
            let artist_x = rt.presented("home-artist").unwrap().0[0];
            let used = artist_x - x
                + super::measured(&artist, 13., 600.)
                + 2. * (super::measured("·", 13., 400.) + 12.)
                + super::measured("0000", 13., 400.);
            if room < used + 48. {
                assert!(rt.find("home-album").is_none());
                assert!(rt.find("home-year").is_some() && shows(&rt, &artist));
                rt.set_viewport((480. + used + 48. - room, 680.), 1.);
                rt.frame(0.);
            }
            let album_width = rt.presented("home-album").unwrap().0[2];
            assert!(album_width >= 48. && album_width < after[2][2]);
            assert!(rt.find("home-year").is_some());
            assert!(shows(&rt, &artist));
            rt.set_viewport((1568., 680.), 1.);
            let mut guests = player.clone();
            let artists = &mut guests.current.as_mut().unwrap().artists;
            artists.truncate(1);
            artists.push(featherplay_core::model::ArtistRef {
                id: Some(featherplay_core::model::ArtistId("guest".into())),
                name: "Guest".into(),
            });
            report(&mut rt, UiEvent::Player(guests));
            assert!(rt.find("home-artist-1").is_some());
            assert!(shows(&rt, "Guest"));
        }
        assert_eq!(
            rt.find_by_role_in("home-song", "button", "Single").is_ok(),
            single
        );
        if single {
            rt.click("home-album");
            assert!(crate::browse::showing_place(
                &rt.state,
                &Place::Album(album.id)
            ));
        }
    }
}

#[test]
fn like_toggles_twice_before_the_first_reply_and_recovers_on_failure() {
    use featherplay_core::model::LikeStatus::{Dislike, Indifferent, Like};

    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(1100.);
    let mut player = rt.state.player.clone().unwrap();
    let track = player.current.as_mut().unwrap();
    track.like = Indifferent;
    let id = track.id.clone();
    report(&mut rt, UiEvent::Player(player.clone()));
    let mut actions = rt.state.transport.capture_actions();
    rt.click("like");
    assert!(
        rt.find_by_role_in("player-bar", "button", "Remove like")
            .is_ok()
    );
    report(&mut rt, UiEvent::Player(player.clone()));
    rt.click("like");
    let requests = sent(&mut actions);
    assert!(
        matches!(requests.as_slice(),
            [Action::RateFrom(a, Like, _), Action::RateFrom(b, Indifferent, _)]
            if a == &id && b == &id),
        "expected Like then remove like, got {requests:?}"
    );
    assert!(rt.find_by_role_in("player-bar", "button", "Like").is_ok());
    report(&mut rt, UiEvent::RatingResult(id.clone(), Some(Like)));
    player.current.as_mut().unwrap().like = Like;
    report(&mut rt, UiEvent::Player(player));
    assert!(rt.find_by_role_in("player-bar", "button", "Like").is_ok());
    report(&mut rt, UiEvent::RatingResult(id, None));
    assert!(
        rt.find_by_role_in("player-bar", "button", "Remove like")
            .is_ok()
    );
    // Both are told as on or off, which Windows does not do for "selected".
    let on = |rt: &Runtime<State>, key: &str| {
        let tree = rt.accessibility_tree();
        let node = tree.nodes.iter().find(|(_, n)| n.author_id() == Some(key));
        let node = &node.unwrap_or_else(|| panic!("no {key}")).1;
        node.toggled().map(|on| format!("{on:?}"))
    };
    assert_eq!(on(&rt, "like").as_deref(), Some("True"));
    for (like, told) in [(Dislike, "True"), (Indifferent, "False")] {
        let mut s = crate::probe::start("still-home", true).unwrap();
        let track = s.player.as_mut().unwrap().current.as_mut().unwrap();
        track.like = like;
        fn view(s: &State, _: &mut rune::Cx<State>) -> rune::El {
            crate::mini::view(s)
        }
        let mut rt = Runtime::new(s, view, crate::mini::COMPACT, Env::new(true, 1.));
        rt.frame(0.);
        assert_eq!(on(&rt, "mini-dislike").as_deref(), Some(told));
    }
}

#[test]
fn pending_ratings_survive_earlier_failures_and_track_changes_but_not_account_changes() {
    use featherplay_core::model::LikeStatus::{Dislike, Indifferent, Like};

    let mut s = crate::probe::start("still-home", true).unwrap();
    let mut actions = s.transport.capture_actions();
    let mut player = s.player.clone().unwrap();
    let first = player.current.as_mut().unwrap();
    first.like = Dislike;
    let first = first.clone();
    s.event(UiEvent::Player(player.clone()));
    assert!(s.rate(&first, Like, s.source()));
    assert!(s.rate(&first, Indifferent, s.source()));
    s.event(UiEvent::RatingResult(first.id.clone(), None));
    assert_eq!(s.current().unwrap().like, Indifferent);
    assert_eq!(crate::menus::confirmed_rating(&s, &first.id), None);

    let mut other = player.clone();
    let second = other.current.as_mut().unwrap();
    second.id.0.push_str("-other");
    second.like = Indifferent;
    let second = second.clone();
    s.event(UiEvent::Player(other));
    assert!(s.rate(&second, Like, s.source()));
    // A concurrent album write is confirmed, but does not settle a click.
    crate::menus::confirm_rating(&mut s, &first.id, Like);
    assert_eq!(crate::menus::rating(&s, &first), Indifferent);
    s.event(UiEvent::RatingResult(first.id.clone(), None));
    assert_eq!(s.current().unwrap().like, Like);
    s.event(UiEvent::Player(player));
    assert_eq!(s.current().unwrap().like, Like);
    assert_eq!(sent(&mut actions).len(), 3);

    s.event(UiEvent::Identity(featherplay_ytm::Identity::default()));
    assert_eq!(s.current().unwrap().like, Dislike);
    assert_eq!(crate::menus::rating(&s, &second), Indifferent);
    drop(actions);
    assert!(!s.rate(&first, Like, s.source()));
    assert_eq!(s.current().unwrap().like, Dislike);
}

#[test]
fn the_sleep_timer_is_set_from_more_and_then_from_its_word() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(1100.);
    let more =
        |rt: &Runtime<State>, name: &str| rt.find_by_role_in("bar-popup", "menuitem", name).is_ok();
    rt.click("more");
    assert!(!more(&rt, "Sleep timer"), "off in Settings");
    rt.update(|s, _| s.settings.sleep_timer = true);
    rt.frame(0.);
    let mut actions = rt.state.transport.capture_actions();
    rt.click("more-sleep");
    assert!(rt.find("sleep-list").is_none(), "radio has no list end");
    rt.click("bar-popup-back");
    assert!(more(&rt, "Sleep timer"));
    rt.click("more-sleep");
    rt.click("sleep-30");
    assert!(rt.find("bar-popup").is_none());
    assert!(matches!(
        sent(&mut actions).as_slice(),
        [Action::Sleep(SleepAction::Minutes(30))]
    ));

    let mut player = rt.state.player.clone().unwrap();
    player.radio = false;
    player.queue.playing_from.page = Some(Place::Album(AlbumId("album".into())));
    report(&mut rt, UiEvent::Player(player));
    let timer = SleepState {
        kind: SleepKind::Time,
        minutes: 24,
        fading: false,
        left: Some(Duration::from_secs(23 * 60 + 10)),
    };
    report(&mut rt, UiEvent::Sleep(Some(timer)));
    let at = rt.state.controls.sleep_at.clone();
    assert!(!at.is_empty());
    rt.click_by_role_in("player-bar", "button", "Pauses in 24 min");
    assert!(shows(&rt, &format!("Pauses at {at} (in 24 min)")));
    assert!(shows(&rt, "End of album"));
    let list = SleepState {
        kind: SleepKind::ListEnd,
        minutes: 135,
        ..timer
    };
    report(&mut rt, UiEvent::Sleep(Some(list)));
    assert!(shows(&rt, "Pauses when this album ends (in 135 min)"));
    let add_disabled = |rt: &Runtime<State>| rt.find_by_role("button", "+15 min").unwrap().disabled;
    assert!(!add_disabled(&rt));
    for secs in [50_600, 43_200] {
        let long = SleepState {
            minutes: (secs as u32).div_ceil(60),
            left: Some(Duration::from_secs(secs)),
            ..list
        };
        report(&mut rt, UiEvent::Sleep(Some(long)));
        assert!(add_disabled(&rt));
    }
    assert!(rt.accessibility_tree().nodes.iter().any(|(_, n)| {
        n.author_id() == Some("sleep-add")
            && n.description().unwrap_or_default().contains("12 hours")
    }));
    rt.click("sleep-add");
    assert!(rt.find("bar-popup").is_some());
    report(
        &mut rt,
        UiEvent::Sleep(Some(SleepState {
            left: None,
            minutes: 1,
            ..list
        })),
    );
    assert!(add_disabled(&rt));
    assert!(shows(&rt, "No time estimate yet"));
    let fading = SleepState {
        fading: true,
        ..timer
    };
    report(&mut rt, UiEvent::Sleep(Some(fading)));
    assert!(shows(&rt, "Fading out"));
    assert!(!add_disabled(&rt));
    rt.key(Key::Tab.into());
    rt.click("sleep-off");
    assert!(rt.find("bar-popup").is_none());
    assert!(rt.find("word-sleep").is_some());
    rt.update(|_, tx| tx.focus("word-sleep", true));
    rt.frame(0.);
    report(&mut rt, UiEvent::Sleep(None));
    rt.frame(0.);
    assert!(rt.find("word-sleep").is_none());
    assert_eq!(rt.presented_focus_key(), Some("more"));
    assert!(matches!(
        sent(&mut actions).as_slice(),
        [Action::Sleep(SleepAction::Off)]
    ));
    report(&mut rt, UiEvent::Sleep(Some(list)));
    rt.click("more");
    assert!(shows(&rt, "End of album"));
}

#[test]
fn silence_tip_and_seek_target_follow_the_displayed_mark() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(1100.);
    let duration = rt.state.current().unwrap().duration.unwrap();
    let [x, y, w, h] = rt
        .find_by_role_in("player-bar", "slider", "Seek")
        .unwrap()
        .rect;
    let y = y + h / 2.;
    // Inside the least eight points of a mark, beyond its own silence. One at
    // an end of the line stays on the line.
    let middle = w / 2. + 3.;
    for (mark, at, fraction) in [
        (Some((0.499, 0.501)), middle, 0.501),
        (Some((0., 0.002)), 6., 0.002),
        (Some((0.998, 1.)), w - 6., 1.),
        (Some((0.499, 0.501)), w / 2. + 9., 0.5 + 9. / w),
        (None, middle, 0.5 + 3. / w),
    ] {
        let x = x + at;
        let marked = mark.is_some_and(|(_, end)| end == fraction);
        report(&mut rt, UiEvent::Silences(mark.into_iter().collect()));
        rt.pointer_move(x, y);
        rt.frame(0.);
        rt.frame(0.2);
        let tip = rt.elements().iter().any(|e| {
            e.opacity > 0.
                && !e.text_cut
                && e.text.as_deref().is_some_and(|t| t.ends_with("Silence"))
        });
        assert_eq!(tip, marked);
        let mut actions = rt.state.transport.capture_actions();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.);
        let requests = sent(&mut actions);
        let [Action::SeekTo(at)] = requests.as_slice() else {
            panic!("expected one seek, got {requests:?}")
        };
        assert!(at.abs_diff(duration.mul_f32(fraction)) <= Duration::from_millis(1));
    }
}

#[test]
fn seek_waits_for_stream_duration_and_drops_a_drag_on_track_change() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(1100.);
    let mut player = rt.state.player.clone().unwrap();
    player.current.as_mut().unwrap().duration = None;
    player.position = Duration::from_secs(67);
    report(&mut rt, UiEvent::Player(player.clone()));
    assert!(shows(&rt, "1:07"));
    let (x, y) = rt.find("seek").unwrap();
    let mut actions = rt.state.transport.capture_actions();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.);
    assert!(sent(&mut actions).is_empty(), "nowhere to go yet");
    player.current.as_mut().unwrap().duration = Some(Duration::from_secs(215));
    player.position = Duration::ZERO;
    report(&mut rt, UiEvent::Player(player.clone()));
    assert!(shows(&rt, "3:35") && shows(&rt, "0:00"));
    let (x, y) = rt.find("seek").unwrap();
    let mut actions = rt.state.transport.capture_actions();
    rt.pointer_down(x, y);
    rt.pointer_move(x + 24., y);
    rt.frame(0.);
    assert!(rt.state.controls.scrub.is_some());
    assert_eq!(rt.state.position_ms, 0);
    player.current = Some(player.upcoming[0].clone());
    report(&mut rt, UiEvent::Player(player));
    assert!(rt.state.controls.scrub.is_none());
    rt.pointer_up(x + 24., y);
    rt.frame(0.);
    assert!(sent(&mut actions).is_empty());
}

#[test]
fn a_seek_drag_stops_when_the_next_copy_of_the_song_starts() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(1100.);
    let (x, y) = rt.find("seek").unwrap();
    let mut actions = rt.state.transport.capture_actions();
    rt.pointer_down(x, y);
    rt.pointer_move(x + 24., y);
    rt.frame(0.02);
    assert!(rt.state.controls.scrub.is_some());
    let mut player = rt.state.player.clone().unwrap();
    player.queue.current = Some(featherplay_core::queue::EntryId(1 << 40));
    report(&mut rt, UiEvent::Player(player));
    rt.pointer_up(x + 24., y);
    rt.frame(0.02);
    let received = sent(&mut actions);
    assert!(received.is_empty(), "{received:?}");
}

#[test]
fn keyboard_mute_stops_a_volume_change_still_gliding() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-home", true).unwrap();
    s.settings.volume_step = 5;
    s.player.as_mut().unwrap().volume = 0.5;
    let mut rt = crate::probe::mount(s, (1100., 680.));
    let mut actions = rt.state.transport.capture_actions();
    rt.update(|_, tx| tx.focus("mute", true));
    rt.frame(0.);
    let (x, y) = rt.find("seek").unwrap();
    rt.wheel_event(
        WheelEvent::new(0., 60.)
            .notch(true)
            .ticks(Some(1.))
            .at(x, y),
    );
    rt.frame(0.);
    rt.frame(0.03);
    assert!(rt.state.wheel.volume_left() > 0.);

    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.player.as_ref().unwrap().volume, 0.);
    sent(&mut actions);
    rt.frame(0.3);
    assert_eq!(rt.state.player.as_ref().unwrap().volume, 0.);
    assert!(sent(&mut actions).is_empty());
}

#[test]
fn wheel_over_narrow_song_area_leaves_home_still_and_mute_restores_the_preview() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(480.);
    rt.state.settings.volume_step = 5;
    rt.state.player.as_mut().unwrap().volume = 0.5;
    let mut actions = rt.state.transport.capture_actions();
    let offset = rt.scroll_offset_f64("home-feed").unwrap();
    let (x, y) = rt.find("bar-current").unwrap();
    rt.wheel_event(
        WheelEvent::new(0., -60.)
            .notch(true)
            .ticks(Some(-1.))
            .at(x, y),
    );
    rt.frame(0.);
    assert_eq!(rt.scroll_offset_f64("home-feed").unwrap(), offset);
    assert_eq!(
        (rt.state.player.as_ref().unwrap().volume * 100.).round() as u8,
        45,
        "wheel at ({x}, {y}), bar {:?}, cover {:?}",
        rt.presented("player-bar"),
        rt.presented("bar-current")
    );
    assert!(shows(&rt, "Volume 45 %"));
    rt.click("more");
    // The slider in More takes the keys, and More stays.
    rt.update(|_, tx| tx.focus("more-volume", true));
    rt.frame(0.);
    press(&mut rt, Key::Up);
    assert!(rt.find("bar-popup").is_some());
    assert_eq!(rt.presented_focus_key(), Some("more-volume"));
    let rail = rt.presented("more-volume").unwrap().0;
    assert!(rail[2] >= 140.);
    rt.click_by_role_in("bar-popup", "button", "Mute");
    assert_eq!(rt.presented("more-volume").unwrap().0, rail);
    assert!(rt.accessibility_tree().nodes.iter().any(|(_, node)| {
        node.author_id() == Some("more-volume") && node.value() == Some("Muted")
    }));
    rt.click_by_role_in("bar-popup", "button", "Unmute");
    rt.frame(1.5);
    let levels: Vec<_> = sent(&mut actions)
        .into_iter()
        .map(|a| match a {
            Action::SetVolume { value, save, .. } => ((value * 100.).round() as u8, save),
            _ => panic!("unexpected action {a:?}"),
        })
        .collect();
    assert_eq!(levels, [(45, false), (50, false), (0, true), (50, true)]);
    rt.key(Key::Escape.into());
    rt.frame(0.);
    assert!(rt.find("bar-popup").is_none());
    assert_eq!(rt.presented_focus_key(), Some("more"));
}

#[test]
fn episode_jumps_use_the_song_slots_and_leave_order_in_more() {
    let _scope = HeadlessScopeGuard::enter();
    let toggle = |rt: &Runtime<State>, key: &str| {
        rt.accessibility_tree()
            .nodes
            .into_iter()
            .find(|(_, n)| n.author_id() == Some(key))
            .unwrap_or_else(|| panic!("no {key}"))
            .1
            .toggled()
            .is_some()
    };
    for width in [480., 1100.] {
        let mut rt = window(width);
        let at = |rt: &Runtime<State>, key: &str| rt.presented(key).map(|p| p.0);
        let slots = [
            at(&rt, "shuffle"),
            at(&rt, "repeat"),
            at(&rt, "like"),
            at(&rt, "play"),
            at(&rt, "next"),
        ];
        if slots[0].is_some() {
            assert!(toggle(&rt, "shuffle") && toggle(&rt, "repeat"));
        }
        let mut episode = rt.state.player.clone().unwrap();
        let track = episode.current.as_mut().unwrap();
        track.video_type = featherplay_core::model::VideoType::Episode;
        track.duration = Some(Duration::from_secs(24));
        episode.position = Duration::from_secs(12);
        episode.playing = false;
        report(&mut rt, UiEvent::Player(episode));
        assert_eq!(
            slots,
            [
                at(&rt, "back-15"),
                at(&rt, "forward-30"),
                at(&rt, "like"),
                at(&rt, "play"),
                at(&rt, "next")
            ]
        );
        let mut actions = rt.state.transport.capture_actions();
        for (key, seconds) in [("back-15", 0), ("forward-30", 24)] {
            let button = if width < 800. {
                rt.click("more");
                rt.frame(0.);
                format!("more-{key}")
            } else {
                key.to_owned()
            };
            assert!(!toggle(&rt, &button), "{button} is a single jump");
            rt.click(&button);
            rt.frame(0.);
            let sent = sent(&mut actions);
            assert!(
                matches!(sent.as_slice(), [Action::SeekTo(to)] if to.as_secs()==seconds),
                "{width} {key} {sent:?}"
            );
        }
        rt.click("more");
        rt.frame(0.);
        assert!(rt.find("more-shuffle").is_some() && rt.find("more-repeat").is_some());
    }
}

#[test]
fn repeat_button_cycles_all_three_modes_once_per_click() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(1100.);
    let mut actions = rt.state.transport.capture_actions();
    for (label, mode) in [
        ("Repeat off", RepeatMode::All),
        ("Repeat the list", RepeatMode::One),
        ("Repeat this song", RepeatMode::Off),
    ] {
        rt.click_by_role_in("player-bar", "button", label);
        let requests = sent(&mut actions);
        assert!(
            matches!(requests.as_slice(), [Action::SetRepeat(m)] if *m == mode),
            "{label} at {:?}, focus {:?}, got {requests:?}",
            rt.presented("repeat"),
            rt.presented_focus_key(),
        );
        assert_eq!(rt.state.player.as_ref().unwrap().repeat, mode);
    }
}

#[test]
fn repeat_press_survives_the_arrival_of_cover_art() {
    let _scope = HeadlessScopeGuard::enter();
    // Let the cover load but control exactly when the result reaches the bar.
    let s = crate::probe::start("still-home", true).unwrap();
    let mut rt = Runtime::new(
        s,
        |s, cx| super::bar(s, cx, None),
        (1100., 104.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    let mut actions = rt.state.transport.capture_actions();
    let (x, y) = rt.find("repeat").unwrap();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.);
    assert!(crate::art::sleeve(&rt.state).is_none());
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !crate::art::perf_ready(&rt.state) {
        assert!(std::time::Instant::now() < deadline, "missing cover");
        std::thread::park_timeout(Duration::from_millis(2));
        rt.state.drain();
    }
    rt.update(|s, _| s.update_theme());
    rt.frame(0.);
    assert!(crate::art::sleeve(&rt.state).is_some());
    assert_eq!(rt.find("repeat"), Some((x, y)));
    assert!(sent(&mut actions).is_empty());
    rt.pointer_up(x, y);
    rt.frame(0.);
    assert!(matches!(
        sent(&mut actions).as_slice(),
        [Action::SetRepeat(RepeatMode::All)]
    ));
}

#[test]
fn the_keyboard_goes_into_a_menu_and_comes_back() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(1100.);
    // The first picture has the whole of it already, and nothing moves after.
    let press = |rt: &mut Runtime<State>, key: Key| {
        crate::probe::press(rt, key);
        let there = |rt: &Runtime<State>| {
            let key = rt.presented_focus_key().map(str::to_owned);
            let at = key.as_deref().and_then(|key| rt.presented(key));
            (key, at)
        };
        let (key, at) = there(rt);
        if let Some((_, ink)) = at {
            assert!(ink > 0.99, "{key:?} shows {ink}");
        }
        if rt.state.controls.panel.is_some() {
            let key = key.as_deref().unwrap();
            assert!(rt.find(key).is_some(), "{key} cannot be pressed yet");
        }
        rt.frame(0.3);
        assert_eq!(there(rt), (key.clone(), at));
        key
    };
    let at = |key: &str| Some(key.to_owned());
    rt.state.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    rt.state.settings.sleep_timer = true;
    rt.state.settings.output_device = None;
    rt.update(|_, tx| tx.focus("more", true));
    rt.frame(0.);
    assert_eq!(press(&mut rt, Key::Enter), at("more-dislike"));
    assert_eq!(press(&mut rt, Key::Down), at("more-play-on"));
    assert_eq!(press(&mut rt, Key::Down), at("more-speed"));
    assert_eq!(press(&mut rt, Key::Enter), at("speed-100"));
    crate::probe::menu_wraps(&mut rt, "bar-popup-back", "speed-pitch");
    assert_eq!(press(&mut rt, Key::Escape), at("more-speed"));
    // Another panel in its place, on what is chosen there or its first row. Back and
    // Escape both lead to the row it came from, also when a pointer took the ring away.
    for (row, first, ring) in [
        ("more-play-on", "play-local", true),
        ("more-speed", "speed-100", true),
        ("more-sleep", "sleep-15", true),
        ("more-speed", "speed-100", false),
    ] {
        for key in [Key::Enter, Key::Escape] {
            rt.update(move |_, tx| tx.focus(row, ring));
            rt.frame(0.);
            assert_eq!(press(&mut rt, Key::Enter), at(first));
            if key == Key::Enter {
                rt.update(|_, tx| tx.focus("bar-popup-back", true));
                rt.frame(0.);
            }
            assert_eq!(press(&mut rt, key.clone()), at(row), "{key:?}");
        }
    }
    assert_eq!(press(&mut rt, Key::Escape), at("more"));
    assert!(rt.find("bar-popup").is_none());
}

/// The first song too, whether it comes to an empty player or was left paused
/// by an earlier run and plays now.
#[test]
fn every_song_that_starts_is_told_once() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-home", true).unwrap();
    featherplay_core::i18n::select("en");
    let mut player = s.player.clone().unwrap();
    (player.playing, player.loading) = (false, false);
    s.player = Some(player.clone());
    let mut rt = crate::probe::mount(s, (1100., 680.));
    let told = |rt: &mut Runtime<State>| {
        let lines = rt.take_announcements().into_iter();
        lines
            .filter(|(line, _)| line.starts_with("Now playing"))
            .count()
    };
    assert_eq!(told(&mut rt), 0, "left paused");
    let song = player.current.clone();
    let mut other = song.clone().unwrap();
    other.id = featherplay_core::model::TrackId("another".into());
    for (what, current, playing, times) in [
        ("it plays", song.clone(), true, 1),
        ("it goes on", song.clone(), true, 0),
        ("it pauses", song.clone(), false, 0),
        ("the next one", Some(other), true, 1),
        ("nothing", None, false, 0),
        ("the first after nothing", song, true, 1),
    ] {
        (player.current, player.playing) = (current, playing);
        report(&mut rt, UiEvent::Player(player.clone()));
        assert_eq!(told(&mut rt), times, "{what}");
    }
}

fn tips_stand_over_their_buttons(rt: &mut Runtime<State>) {
    // The words belong to the song's whole target, whose tip stands above all of it.
    for (key, on) in [
        ("bar-error", "bar-current"),
        ("like", "like"),
        ("bar-lyrics", "bar-lyrics"),
    ] {
        let (x, y) = rt.find(key).unwrap();
        rt.pointer_move(x, y);
        rt.frame(0.);
        rt.frame(rt.core().help_delay + 0.5);
        rt.frame(0.5);
        let (_, [left, top, w, h]) = rt
            .help_tooltip()
            .unwrap_or_else(|| panic!("no tip for {key}"));
        let gap = rt.presented(on).unwrap().0[1] - top - h;
        assert!((6. ..=10.).contains(&gap), "{key}: its tip is {gap} away");
        assert!(left <= x && x <= left + w, "{key}");
        rt.pointer_leave();
        rt.frame(0.5);
    }
}

/// The bar goes from the left, by eye and by Tab. Whatever happens and at any
/// zoom, nothing in it goes to another place, and what a width leaves out is in
/// More, in one order.
#[test]
fn every_state_keeps_the_places_and_more_holds_the_rest() {
    use featherplay_controller::controller::{SpeakerOutput, SpeakersState};
    use featherplay_core::model::{ArtistId, ArtistRef, LikeStatus};

    const FIXED: [&str; 6] = ["play", "next", "seek", "bar-current", "bar-lyrics", "more"];
    const ORDER: [&str; 12] = [
        "bar-current",
        "like",
        "shuffle",
        "previous",
        "play",
        "next",
        "repeat",
        "bar-lyrics",
        "seek",
        "mute",
        "queue",
        "more",
    ];
    const ALL: [(&str, &str); 12] = [
        ("queue", "more-queue"),
        ("like", "more-like"),
        ("", "more-dislike"),
        ("previous", "more-previous"),
        ("shuffle", "more-shuffle"),
        ("repeat", "more-repeat"),
        ("", "more-play-on"),
        ("", "more-speed"),
        ("", "more-sleep"),
        ("", "more-room"),
        ("", "bar-mini"),
        ("mute", "more-volume"),
    ];
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(1568.);
    rt.state.settings.sleep_timer = true;
    let playing = rt.state.player.clone().unwrap();
    for width in [
        480., 760., 800., 827., 860., 940., 1039., 1040., 1100., 1568., 2560.,
    ] {
        rt.set_viewport((width, 680.), 1.);
        rt.frame(0.);
        let places = |rt: &Runtime<State>| {
            let rect = |key| {
                rt.presented(key)
                    .unwrap_or_else(|| panic!("no {key} at {width}"))
                    .0
            };
            if width >= 800. {
                let [x, _, w, _] = rect("bar-current");
                let [left, y, wide, high] = rect("like");
                let [right, top, length, height] = rect("bar-lyrics");
                let [play, _, side, _] = rect("play");
                // At fractional zoom Rune rounds each edge to 1/64 of a pixel.
                let rounding = if rt.state.settings.zoom == 100 {
                    0.
                } else {
                    0.05
                };
                assert_eq!([y, wide, high], [top, length, height]);
                assert!(high >= 40. && x + w + 6. <= left + rounding, "at {width}");
                let centre = (left + right + length) * 0.5;
                assert!(
                    (centre - (play + side * 0.5)).abs() <= rounding,
                    "at {width}"
                );
            }
            FIXED.map(|key| {
                let [x, y, w, h] = rect(key);
                match key {
                    // The song grows only as far as its names.
                    "bar-current" => [x, y, w - rect("bar-title")[2], h],
                    // The line gives its times the room they take.
                    "seek" => [x + w * 0.5, y, 0., h],
                    _ => [x, y, w, h],
                }
            })
        };
        let first = places(&rt);
        if width == 800. {
            use featherplay_controller::{catalog::Source, controller::TogetherPhase};
            let mut compact = window(width);
            compact.click("queue");
            let guest = crate::rooms::tests::room(false, TogetherPhase::Open);
            report(&mut compact, UiEvent::Together(Some(guest)));
            assert_eq!(places(&compact), first);
            report(&mut compact, UiEvent::Together(None));
            compact.state.transport.catalog.set(Source::Unreachable);
            report(&mut compact, UiEvent::Unreachable);
            assert!(compact.find("word-offline").is_some());
            assert_eq!(places(&compact), first);
        }
        let tools = |rt: &Runtime<State>| {
            ["mute", "queue", "more"].map(|key| rt.presented(key).map(|p| p.0))
        };
        let shared = tools(&rt);
        let mut order = ORDER.to_vec();
        if width < 800. {
            // In the narrow bar Lyrics is still a tool, after the line.
            order.swap(7, 8);
        }
        order.retain(|key| rt.find(key).is_some());
        let boxes: Vec<_> = order
            .iter()
            .map(|key| (key, rt.presented(key).unwrap().0))
            .collect();
        for (i, (key, [x, y, w, h])) in boxes.iter().enumerate() {
            assert!(*x >= 0. && x + w <= width, "{key} at {width}");
            for (other, [x2, y2, w2, h2]) in &boxes[i + 1..] {
                let apart = x + w <= *x2 || x2 + w2 <= *x || y + h <= *y2 || y2 + h2 <= *y;
                assert!(apart, "{key} lies on {other} at {width}");
            }
        }
        rt.update(|_, tx| tx.focus("bar-current", true));
        rt.frame(0.);
        let mut walked = vec!["bar-current".to_owned()];
        while walked.len() < order.len() {
            press(&mut rt, Key::Tab);
            let at = rt.presented_focus_key().unwrap();
            // The artist's name, the words after it and the volume's slider
            // are stops too.
            if !["bar-artist", "volume"].contains(&at) && !at.starts_with("word-") {
                walked.push(at.to_owned());
            }
        }
        assert_eq!(walked, order, "{width}");
        // The line lies under the buttons.
        order.retain(|key| *key != "seek");
        assert!(
            order.is_sorted_by_key(|key| rt.presented(key).unwrap().0[0]),
            "{width}"
        );
        for zoom in [80, 150, 100] {
            let k = f32::from(zoom) / 100.;
            rt.update(|s, _| s.settings.zoom = zoom);
            rt.set_viewport((width * k, 680. * k), 1.);
            rt.frame(0.);
            for (now, first) in places(&rt).iter().zip(&first) {
                assert!(
                    now.iter().zip(first).all(|(a, b)| (a - b).abs() < 0.51),
                    "{now:?} was {first:?}, {zoom} % at {width}"
                );
            }
        }
        for state in 0..9 {
            let mut player = playing.clone();
            let track = player.current.as_mut().unwrap();
            match state {
                0 => {
                    track.title = "A very long title that goes on ".repeat(8);
                    track.artists = vec![ArtistRef {
                        id: Some(ArtistId("artist".into())),
                        name: "NoSpaceInThisName".repeat(9),
                    }];
                }
                1 => {
                    track.like = LikeStatus::Dislike;
                    player.repeat = RepeatMode::One;
                    player.shuffle = true;
                    player.volume = 0.;
                    rt.state.settings.playback_speed = 125;
                    let timer = SleepState {
                        kind: SleepKind::Time,
                        minutes: 135,
                        fading: false,
                        left: Some(Duration::from_secs(135 * 60)),
                    };
                    report(&mut rt, UiEvent::Sleep(Some(timer)));
                }
                2 => player.loading = true,
                3 => player.playing = false,
                4 => {
                    track.duration = Some(Duration::from_secs(7 * 3600));
                    rt.state.settings.bar_visualizer = featherplay_store::BarVisualizer::Blocks;
                }
                7 => player.current = None,
                _ => {}
            }
            report(&mut rt, UiEvent::Player(player));
            match state {
                2 if width < 800. => {
                    let [_, _, w, _] = rt.presented("word-loading").unwrap().0;
                    assert!(w > 0. && shows(&rt, "Buffering…"), "{width}");
                }
                5 => report(
                    &mut rt,
                    UiEvent::Speakers(SpeakersState {
                        output: SpeakerOutput::Connecting {
                            id: "tv".into(),
                            name: "The television in the living room".into(),
                        },
                        searching: false,
                        speakers: Vec::new(),
                    }),
                ),
                6 => {
                    let mut stopped = playing.clone();
                    stopped.playing = false;
                    let failed = UiEvent::Stopped {
                        text: "",
                        help: None,
                        network_song: None,
                    };
                    report(&mut rt, failed);
                    report(&mut rt, UiEvent::Player(stopped));
                    assert!(rt.find("word-act").is_some(), "{width}");
                    if width == 800. {
                        let failed = super::words::Trouble::Failed;
                        let needed = super::words::failure_width(&rt.state, failed, 0.);
                        assert!(shows(&rt, "Couldn't play it."), "needs {needed} points");
                    }
                    assert!(
                        rt.elements().iter().any(|e| {
                            e.path.contains("word-act")
                                && e.text.as_deref() == Some("Try again")
                                && !e.text_cut
                        }),
                        "cut retry at {width}"
                    );
                    rt.state.dismiss_notice();
                }
                8 => {
                    rt.click("bar-cover");
                    rt.settle_all();
                    assert!(rt.state.page.is_stage());
                }
                _ => {}
            }
            rt.frame(0.);
            assert_eq!(tools(&rt), shared, "state {state} at {width}");
            if state == 7 {
                assert!(rt.find("bar-find").is_some());
                for key in [
                    "bar-current",
                    "like",
                    "shuffle",
                    "previous",
                    "play",
                    "next",
                    "repeat",
                    "bar-lyrics",
                    "seek",
                ] {
                    assert!(rt.find(key).is_none(), "{key} at {width}");
                }
            } else {
                assert_eq!(places(&rt), first, "state {state} at {width}");
            }
            // More keeps the same rows when the song controls are put away.
            let bar = |key: &str| {
                !key.is_empty()
                    && if state == 7 {
                        order.contains(&key)
                    } else {
                        rt.find(key).is_some()
                    }
            };
            assert_eq!(bar("like"), width >= 800.);
            let rows = ALL.map(|(button, key)| (key, !bar(button)));
            rt.click("more");
            let mut below = f32::MIN;
            for (key, needed) in rows {
                if !needed {
                    assert!(rt.find(key).is_none(), "duplicate {key} at {width}");
                    continue;
                }
                let top = rt
                    .presented(key)
                    .unwrap_or_else(|| panic!("no {key}, state {state} at {width}"))
                    .0[1];
                assert!(top > below, "{key} at {width}");
                below = top;
            }
            rt.key(Key::Escape.into());
            rt.frame(0.);
            assert!(rt.find("bar-popup").is_none());
            if state == 8 {
                rt.click("bar-cover");
                rt.settle_all();
            }
            rt.state.settings.playback_speed = 100;
            rt.state.controls.speakers = None;
        }
    }
    featherplay_core::i18n::select("pt-BR");
    rt.state.settings.tooltips = true;
    rt.set_viewport((800., 680.), 1.);
    let mut stopped = playing.clone();
    stopped.playing = false;
    // Give the song a title that still needs a tip over the full Portuguese error.
    stopped.current.as_mut().unwrap().title = "A very long title ".repeat(6);
    report(
        &mut rt,
        UiEvent::Stopped {
            text: "",
            help: None,
            network_song: None,
        },
    );
    report(&mut rt, UiEvent::Player(stopped));
    assert!(shows(&rt, &rt.state.tr("Couldn't play it.")));
    rt.set_viewport((1040., 680.), 1.);
    rt.frame(0.);
    let needed =
        super::words::failure_width(&rt.state, super::words::Trouble::Failed, f32::INFINITY);
    let fits = |width| super::bar::Places::new(width).name >= needed;
    if !fits(1040.) {
        assert!(shows(&rt, &rt.state.tr("Couldn't play it.")));
        let width = (1041..=1568).map(|w| w as f32).find(|&w| fits(w)).unwrap();
        rt.set_viewport((width, 680.), 1.);
        rt.frame(0.);
    }
    assert!(shows(&rt, &rt.state.tr("Couldn't play this song.")));
    assert!(shows(&rt, &rt.state.tr("Try again")));
    tips_stand_over_their_buttons(&mut rt);
    let mut empty = playing;
    empty.current = None;
    for width in [800., 851., 852., 1040., 1100.] {
        rt.set_viewport((width, 680.), 1.);
        report(&mut rt, UiEvent::Player(empty.clone()));
        assert!(shows(&rt, &rt.state.tr("Nothing playing")), "{width}");
    }
}

/// Someone listens along with the host: More says why the speed is off, and shows the one
/// that's heard. The host's own is back after.
#[test]
fn the_speed_is_off_while_someone_listens_along() {
    use featherplay_controller::controller::TogetherPhase;

    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(1100.);
    featherplay_core::i18n::select("en");
    rt.state.settings.playback_speed = 125;
    for paced in [false, true, false] {
        let mut room = crate::rooms::tests::room(true, TogetherPhase::Open);
        room.room_pace = paced;
        report(&mut rt, UiEvent::Together(Some(room)));
        rt.frame(0.);
        assert_eq!(rt.find("word-speed").is_some(), !paced);
        rt.click("more");
        rt.frame(0.);
        assert_eq!(shows(&rt, "Off while listening together"), paced);
        assert_eq!(shows(&rt, "1×"), paced);
        rt.click("more-speed");
        rt.frame(0.);
        assert_eq!(rt.find("speed-150").is_some(), !paced);
        rt.key(Key::Escape.into());
        rt.key(Key::Escape.into());
        rt.frame(0.);
        rt.settle_all();
        assert!(rt.find("bar-popup").is_none());
    }

    // Someone joins while the speeds are open: they close, as a list in Settings does.
    rt.click("more");
    rt.frame(0.);
    rt.click("more-speed");
    rt.frame(0.);
    assert!(rt.find("speed-150").is_some());
    let mut room = crate::rooms::tests::room(true, TogetherPhase::Open);
    room.room_pace = false;
    report(&mut rt, UiEvent::Together(Some(room.clone())));
    rt.frame(0.);
    assert!(rt.find("speed-150").is_some(), "nobody listens along yet");
    room.room_pace = true;
    report(&mut rt, UiEvent::Together(Some(room)));
    rt.frame(0.);
    rt.settle_all();
    assert!(rt.find("speed-150").is_none());
    assert!(rt.find("bar-popup").is_none());
}

/// Play, then the line with a time at either end, each on one middle. A time
/// has the room of the longest it will be, so nothing moves as a song goes on.
#[test]
fn the_line_and_its_times_share_a_row() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(1568.);
    for width in [800., 860., 1100., 1568., 2560.] {
        rt.set_viewport((width, 680.), 1.);
        let mut row = None;
        for (length, times) in [
            (225, vec![0, 224]),
            (754, vec![599, 600, 754]),
            (4530, vec![59, 3599, 3600]),
        ] {
            let mut player = rt.state.player.clone().unwrap();
            player.current.as_mut().unwrap().duration = Some(Duration::from_secs(length));
            let mut line = None;
            for at in times {
                player.position = Duration::from_secs(at);
                report(&mut rt, UiEvent::Player(player.clone()));
                let at = format!("{at} of {length} at {width}");
                let place = |key| {
                    rt.presented(key)
                        .unwrap_or_else(|| panic!("no {key}, {at}"))
                        .0
                };
                let [_, top, _, _] = place("player-bar");
                let middle = |[_, y, _, h]: [f32; 4]| y + h * 0.5 - top;
                let (play, seek) = (place("play"), place("seek"));
                let (now, end) = (place("bar-time"), place("bar-end"));
                assert_eq!(middle(play), 34., "{at}");
                assert_eq!([seek, now, end].map(middle), [73.; 3], "{at}");
                assert!(seek[3] >= 24. && seek[1] >= play[1] + play[3], "{at}");
                let gaps = [seek[0] - now[0] - now[2], end[0] - seek[0] - seek[2]];
                assert!(
                    gaps.iter().all(|gap| (gap - 12.).abs() < 0.51),
                    "{gaps:?}, {at}"
                );
                assert_eq!(*line.get_or_insert(seek), seek, "it moved, {at}");
                // The ends of the row and its middle do not go by the song.
                let ends = [end[0] + end[2], seek[0] + seek[2] * 0.5];
                let first = *row.get_or_insert(ends);
                let same = first.iter().zip(ends).all(|(a, b)| (a - b).abs() <= 1.);
                assert!(same, "{ends:?} was {first:?}, {at}");
            }
        }
    }
}

#[test]
fn losing_the_focused_row_of_more_cannot_rate_or_skip_the_song() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(799.);
    rt.update(|_, tx| tx.focus("more", true));
    rt.frame(0.);
    press(&mut rt, Key::Enter);
    assert_eq!(rt.presented_focus_key(), Some("more-queue"));
    press(&mut rt, Key::Down);
    rt.settle_all();
    assert_eq!(rt.presented_focus_key(), Some("more-like"));
    assert!(rt.find_by_role("menuitem", "Remove like").is_ok());

    let mut actions = rt.state.transport.capture_actions();
    rt.set_viewport((800., 680.), 1.);
    rt.frame(0.);
    rt.settle_all();
    let focus = rt.presented_focus_key().map(str::to_owned);
    press(&mut rt, Key::Enter);
    let sent = sent(&mut actions);
    assert!(sent.is_empty(), "focus {focus:?} sent {sent:?}");
    assert_eq!(focus.as_deref(), Some("bar-popup"));
    press(&mut rt, Key::Down);
    assert_eq!(rt.presented_focus_key(), Some("more-dislike"));
    // A row still there keeps the focus, even if other rows come before it.
    rt.set_viewport((799., 680.), 1.);
    rt.frame(0.);
    assert_eq!(rt.presented_focus_key(), Some("more-dislike"));
    rt.update(|_, tx| tx.focus("more-volume", true));
    rt.frame(0.);
    assert_eq!(rt.presented_focus_key(), Some("more-volume"));
    rt.set_viewport((800., 680.), 1.);
    rt.frame(0.);
    assert_eq!(rt.presented_focus_key(), Some("bar-popup"));
    press(&mut rt, Key::Up);
    assert_eq!(rt.presented_focus_key(), Some("bar-mini"));
    press(&mut rt, Key::Escape);
    assert_eq!(rt.presented_focus_key(), Some("more"));
}

#[test]
fn like_only_moves_to_more_in_the_narrow_bar() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(1039.);
    rt.set_system_reduced_motion(false);
    rt.update(|s, _| {
        s.player.as_mut().unwrap().current.as_mut().unwrap().title = "A very long title ".repeat(9);
    });
    rt.frame(0.);
    rt.click("more");
    rt.settle_all();
    let fixed = |rt: &Runtime<State>| {
        ["bar-title", "seek", "like", "play", "bar-lyrics", "mute"]
            .map(|key| rt.presented(key).unwrap().0)
    };
    let before = fixed(&rt);
    for width in [1040., 1039., 1040., 1039.] {
        rt.set_viewport((width, 680.), 1.);
        for _ in 0..3 {
            rt.frame(1. / 60.);
            assert!(rt.presented("bar-popup").is_some());
            assert!(rt.presented("more-like").is_none());
            for (now, was) in fixed(&rt).iter().zip(before) {
                assert!(
                    now.iter().zip(was).all(|(a, b)| (a - b).abs() <= 1.),
                    "{now:?} was {was:?}"
                );
            }
        }
    }
    for width in [800., 799., 800., 799.] {
        rt.set_viewport((width, 680.), 1.);
        for _ in 0..3 {
            rt.frame(1. / 60.);
            assert!(rt.presented("bar-popup").is_some());
            assert_eq!(rt.presented("like").is_some(), width >= 800.);
            assert_eq!(rt.presented("more-like").is_some(), width < 800.);
        }
    }
}

#[test]
fn like_stays_put_through_quick_skips_and_back() {
    let _scope = HeadlessScopeGuard::enter();
    for (width, room) in [
        (860., 154.),
        (1040., 244.),
        (1100., 244.),
        (1568., 352.),
        (2560., 400.),
    ] {
        let mut rt = window(width);
        rt.set_system_reduced_motion(false);
        let mut short = rt.state.player.clone().unwrap();
        short.current = Some(short.upcoming[0].clone());
        short.upcoming = short.upcoming[1..].to_vec().into();
        let song = short.current.as_mut().unwrap();
        song.title = "Go".into();
        song.artists.truncate(1);
        song.artists[0].name = "Duo".into();
        let mut long = short.clone();
        long.current = Some(short.upcoming[0].clone());
        long.upcoming = short.upcoming[1..].to_vec().into();
        let song = long.current.as_mut().unwrap();
        song.title = "A very long title ".repeat(10);
        song.artists = vec![song.artists[0].clone(); 8];
        song.duration = None;
        let heart = rt.presented("like").unwrap().0;
        let lyrics = rt.presented("bar-lyrics").unwrap().0;
        let play = rt.presented("play").unwrap().0;
        assert_eq!(play[0] + play[2] * 0.5, width * 0.5);
        assert_eq!(heart[0] + lyrics[0] + lyrics[2], width);
        assert_eq!(heart[1..], lyrics[1..]);
        assert_eq!(heart[1] + heart[3] * 0.5, play[1] + play[3] * 0.5);
        assert!(heart[0] + heart[2] + 8. <= rt.presented("shuffle").unwrap().0[0]);
        let long_id = long.current.as_ref().unwrap().id.clone();
        for (player, frames) in [(short.clone(), 5), (long, 5), (short, 40)] {
            let id = player.current.as_ref().unwrap().id.clone();
            rt.state
                .post()
                .send(move |s| s.event(UiEvent::Player(player)));
            for frame in 0..frames {
                rt.frame(1. / 60.);
                assert_eq!(rt.presented("like").unwrap().0, heart, "{width}, {frame}");
                let [left, _, wide, _] = rt.presented("bar-current").unwrap().0;
                assert!(left + wide + 6. <= heart[0], "tile at {width}, {frame}");
                for key in ["bar-title", "bar-beside"] {
                    let [x, _, w, _] = rt.presented(key).unwrap().0;
                    assert!(x + w <= heart[0], "{key} under Like at {width}, {frame}");
                }
            }
            assert_eq!(rt.state.current().unwrap().id, id);
            if id == long_id {
                assert_eq!(rt.presented("bar-title").unwrap().0[2], room, "{width}");
            }
        }
        let target = rt.presented("bar-current").unwrap().0;
        let [x, y, w, h] = rt.presented("bar-cover").unwrap().0;
        let (x, y) = (x + w * 0.5, y + h * 0.5);
        rt.pointer_move(x, y);
        rt.frame(0.3);
        for frames in [5, 40, 40, 40] {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            for frame in 0..frames {
                rt.frame(1. / 60.);
                assert_eq!(rt.presented("like").unwrap().0, heart, "{width}, {frame}");
                assert_eq!(rt.presented("bar-current").unwrap().0, target);
                assert_eq!(rt.presented("bar-ground").unwrap().0, target);
            }
        }
    }
}

/// The artist is cut first, then the last words go to More. The speed moves
/// smoothly when the output comes or goes, and the heart stays put.
#[test]
fn the_words_after_the_artist_make_room_for_each_other() {
    use featherplay_controller::controller::{SpeakerOutput, SpeakersState};

    let _scope = HeadlessScopeGuard::enter();
    let speaker = |name: Option<&str>| {
        UiEvent::Speakers(SpeakersState {
            output: name.map_or(SpeakerOutput::ThisPc, |name| SpeakerOutput::Playing {
                id: "a".into(),
                name: name.into(),
                volume: None,
            }),
            searching: false,
            speakers: Vec::new(),
        })
    };
    let timer = SleepState {
        kind: SleepKind::SongEnd,
        minutes: 3,
        fading: false,
        left: Some(Duration::from_secs(180)),
    };
    for width in [860., 1100., 1568.] {
        let mut rt = window(width);
        let mut player = rt.state.player.clone().unwrap();
        let track = player.current.as_mut().unwrap();
        track.title = "Song".into();
        track.artists.truncate(1);
        track.artists[0].name = "An orchestra with a very long name indeed".into();
        report(&mut rt, UiEvent::Player(player));
        let ends = |rt: &Runtime<State>, key: &str| {
            let [x, _, w, _] = rt
                .presented(key)
                .unwrap_or_else(|| panic!("{key}, {width}"))
                .0;
            [x, x + w]
        };
        let most = ends(&rt, "bar-artist")[1];
        report(&mut rt, speaker(Some("Kitchen")));
        report(&mut rt, UiEvent::Sleep(Some(timer)));
        rt.update(|s, _| s.dismiss_notice());
        rt.frame(0.1);
        let (artist, word) = (ends(&rt, "bar-artist"), ends(&rt, "word-out"));
        assert!(artist[1] < word[0] && word[1] <= most + 0.5, "{width}");
        assert!(artist[1] - artist[0] >= 40., "{width}");
        assert!(shows(&rt, "On Kitchen"), "it is cut at {width}");
        let told = rt.find("word-sleep").is_some();
        assert_eq!(rt.find("more-dot").is_some(), !told, "{width}");
        if width < 1100. {
            continue;
        }
        report(&mut rt, UiEvent::Sleep(None));
        rt.set_system_reduced_motion(false);
        rt.update(|s, _| {
            let track = s.player.as_mut().unwrap().current.as_mut().unwrap();
            track.artists[0].name = "Duo".into();
            s.settings.playback_speed = 125;
        });
        rt.frame(1.);
        rt.frame(1.);
        let heart = ends(&rt, "like");
        for name in [None, Some("Kitchen")] {
            let was = ends(&rt, "word-speed")[0];
            rt.update(|s, _| s.event(speaker(name)));
            let mut at = vec![was];
            for _ in 0..40 {
                rt.frame(1. / 60.);
                assert_eq!(ends(&rt, "like"), heart);
                at.push(ends(&rt, "word-speed")[0]);
            }
            let whole = at[40] - was;
            let step = |two: &[f32]| (two[1] - two[0]) / whole;
            assert!(whole.abs() > 20., "{name:?} at {width}");
            assert!(
                at.windows(2).all(|two| (-0.01..0.4).contains(&step(two))),
                "{at:?}"
            );
        }
        // Nothing is left on its way.
        rt.frame(1.);
        assert!(!rt.state.controls.beside.moving());
    }
}

/// Before a crossfade, with the change that begins it and the song that comes.
fn before(was: u64, comes: u64) -> (State, UiEvent, TrackId) {
    let mut s = crate::probe::start("still-home", true).unwrap();
    let mut a = s.player.clone().unwrap();
    a.current.as_mut().unwrap().duration = Some(Duration::from_secs(was));
    let mut b = a.clone();
    let mut next = a.upcoming[0].clone();
    next.duration = Some(Duration::from_secs(comes));
    b.current = Some(next.clone());
    b.crossfade = Some(Duration::from_secs(8));
    b.position = Duration::ZERO;
    s.event(UiEvent::Player(a));
    (s, UiEvent::Player(b), next.id)
}

fn crossing(was: u64, comes: u64) -> (State, TrackId) {
    let (mut s, change, next) = before(was, comes);
    s.event(change);
    assert_ne!(s.current().unwrap().id, next, "still in front");
    (s, next)
}

/// During a crossfade the last song is still shown, and the player is in the
/// next one. A seek is one in that, whichever of the two is longer.
#[test]
fn a_seek_in_a_crossfade_lands_in_the_song_that_comes() {
    let _scope = HeadlessScopeGuard::enter();
    for (was, comes) in [(90, 240), (240, 90)] {
        let mount = |s: State| crate::probe::reduced(s, (1100., 680.));
        let end = Duration::from_secs(comes);

        let (s, next) = crossing(was, comes);
        let mut rt = mount(s);
        let mut actions = rt.state.transport.capture_actions();
        rt.update(|_, tx| tx.focus("seek", true));
        rt.frame(0.);
        rt.key(Key::End.into());
        rt.frame(0.);
        let sent_end = sent(&mut actions);
        assert!(
            matches!(sent_end.as_slice(), [Action::SeekTo(at)] if *at == end),
            "{was} s to {comes} s: {sent_end:?}"
        );
        assert_eq!(rt.state.current().unwrap().id, next);

        // The time over the line before the press is the one it goes to.
        let (s, next) = crossing(was, comes);
        let mut rt = mount(s);
        let mut actions = rt.state.transport.capture_actions();
        let [x, y, w, h] = rt.presented("seek").unwrap().0;
        let (x, y) = (x + w * 0.5, y + h * 0.5);
        rt.pointer_move(x, y);
        rt.frame(0.2);
        let half = format!("{}:{:02}", comes / 120, comes / 2 % 60);
        assert!(shows(&rt, &half), "no {half}");
        rt.pointer_down(x, y);
        rt.frame(0.);
        assert_eq!(rt.state.current().unwrap().id, next);
        assert!(shows(&rt, &half));
        rt.pointer_up(x, y);
        rt.frame(0.);
        let sent = sent(&mut actions);
        let [Action::SeekTo(at)] = sent.as_slice() else {
            panic!("{sent:?}")
        };
        assert!(at.abs_diff(end / 2) < Duration::from_millis(300), "{at:?}");
    }
}

/// Mini has the last song's length then, and a press means the next one's too.
#[test]
fn a_seek_in_mini_lands_there_as_well_unless_the_song_changed_under_the_hand() {
    let _scope = HeadlessScopeGuard::enter();
    for (was, comes, case) in [
        (90, 240, "half"),
        (240, 90, "half"),
        (90, 240, "end"),
        (240, 90, "end"),
        (90, 240, "drag"),
        (90, 240, "reader"),
        (240, 90, "reader"),
    ] {
        let (mut s, change, _) = before(was, comes);
        let mut change = Some(change);
        if case != "drag" {
            s.event(change.take().unwrap());
        }
        crate::mini::toggle(&mut s);
        let mut rt = crate::mini::runtime(s);
        let mut actions = rt.state.transport.capture_actions();
        let [x, y, w, h] = rt.presented("mini-seek").unwrap().0;
        let (x, y) = (x + w * 0.5, y + h * 0.5);
        if case == "reader" {
            let tree = rt.accessibility_tree();
            let mut nodes = tree.nodes.iter();
            let line = nodes.find(|(_, node)| node.author_id() == Some("mini-seek"));
            let line = &line.unwrap().1;
            let numbers = (line.numeric_value(), line.max_numeric_value());
            // Where the song is that comes, and not the one still in front.
            assert_eq!(numbers, (Some(0.), Some(comes as f64)));
            assert_eq!(line.value(), Some("0:00"));
            let to = Some(rune::a11y::ActionData::NumericValue(45.));
            assert!(rt.accessibility_action("mini-seek", rune::a11y::Action::SetValue, to));
        } else if case == "end" {
            rt.update(|_, tx| tx.focus("mini-seek", true));
            rt.frame(0.);
            rt.key(Key::End.into());
        } else {
            rt.pointer_down(x - 60., y);
            rt.pointer_move(x, y);
            rt.frame(1. / 60.);
            if let Some(change) = change {
                rt.update(|s, tx| {
                    s.event(change);
                    tx.request_poll();
                });
                rt.frame(1. / 60.);
            }
            rt.pointer_up(x, y);
        }
        rt.frame(1. / 60.);
        let sent = sent(&mut actions);
        let end = Duration::from_secs(comes);
        let right = match sent.as_slice() {
            [] => case == "drag",
            [Action::SeekTo(at)] if case == "half" => {
                at.abs_diff(end / 2) < Duration::from_millis(300)
            }
            [Action::SeekTo(at)] if case == "reader" => {
                at.abs_diff(Duration::from_secs(45)) < Duration::from_millis(2)
            }
            [Action::SeekTo(at)] => case == "end" && *at == end,
            _ => false,
        };
        assert!(right, "{case}, {was} s to {comes} s: {sent:?}");
    }
}

/// At the largest zoom little of a page is left above the card. What Tab
/// reaches there stands clear of it, either way through the page.
#[test]
fn the_focus_stays_above_the_card_in_a_short_window() {
    let _scope = HeadlessScopeGuard::enter();
    for (start, height) in [("still-library", 600.), ("still-settings", 800.)] {
        let mut s = crate::probe::start(start, true).unwrap();
        s.settings.zoom = 200;
        let mut rt = crate::probe::reduced(s, (480., height));
        rt.settle_all();
        let list = crate::scene::list(&rt.state);
        let top = rt.presented(&list).unwrap().0[1];
        let card = rt.presented("player-bar").unwrap().0[1];
        let mut seen = 0;
        let (on, back) = (rune::Mods::default(), rune::Mods::SHIFT);
        for (mods, news) in [(on, false), (back, false), (on, true), (back, true)] {
            for _ in 0..20 {
                if news {
                    // A reply comes in the frame of the key.
                    rt.state.post().send(|_| ());
                }
                rt.key(rune::KeyEvent {
                    key: Key::Tab,
                    mods,
                });
                rt.frame(0.);
                rt.settle_all();
                // A row that was not drawn yet gets the focus as it comes.
                rt.frame(0.);
                rt.settle_all();
                let Some(e) = rt.elements().into_iter().find(|e| e.focused) else {
                    continue;
                };
                let [_, y, _, h] = e.rect;
                if !e.path.contains(&format!("/{list}/")) || h > card - top {
                    continue;
                }
                seen += 1;
                assert!(
                    y + h <= card && y + h > top,
                    "{start}: {} is at {y} to {}, between {top} and {card}",
                    e.path,
                    y + h
                );
            }
        }
        assert!(seen > 10, "{start}: only {seen}");
    }
}

/// Everything runs on under the card, so every list can be scrolled until its
/// last row stands clear of it, and one that takes the focus comes clear by
/// itself. A press in the gap round the card reaches nothing.
#[test]
fn the_last_rows_clear_the_card_and_the_gap_takes_no_press() {
    const RING: f32 = 4.;
    let _scope = HeadlessScopeGuard::enter();
    for (start, list, width) in [
        ("still-library", "", 480.),
        ("still-library", "", 1100.),
        ("still-album", "", 1100.),
        ("still-settings", "", 860.),
        ("still-queue", "queue-scroll", 1568.),
        ("still-home", "sidebar-pages", 1568.),
    ] {
        let s = crate::probe::start(start, true).unwrap();
        let mut rt = crate::probe::reduced(s, (width, 600.));
        rt.settle_all();
        let list = if list.is_empty() {
            crate::scene::list(&rt.state)
        } else {
            list.to_owned()
        };
        let what = format!("{list} at {width}");
        let [x, top, w, _] = rt.presented(&list).unwrap_or_else(|| panic!("no {what}")).0;
        let card = rt.presented("player-bar").unwrap().0;
        let last = |rt: &Runtime<State>| {
            let inside = format!("/{list}/");
            let rows = rt.elements().into_iter();
            let rows = rows.filter(|e| e.focusable && !e.exiting && e.path.contains(&inside));
            let row =
                rows.max_by(|a, b| (a.rect[1] + a.rect[3]).total_cmp(&(b.rect[1] + b.rect[3])));
            let row = row.unwrap_or_else(|| panic!("no rows in {what}"));
            (row.key.unwrap_or(row.path), row.rect[1] + row.rect[3])
        };
        let scroll = |rt: &mut Runtime<State>, by: f32| {
            rt.wheel_event(
                rune::WheelEvent::new(0., by)
                    .precise(true)
                    .at(x + w * 0.5, top + 12.),
            );
            rt.frame(0.);
            rt.settle_all();
        };
        for _ in 0..4 {
            scroll(&mut rt, -20_000.);
        }
        let (row, foot) = last(&rt);
        assert!(foot + RING <= card[1], "{what}: {row} ends at {foot}");
        // A little back, so that the card covers some of it.
        scroll(&mut rt, 40.);
        rt.update(|_, tx| tx.focus(row.clone(), true));
        rt.frame(0.);
        for mods in [rune::Mods::SHIFT, rune::Mods::default()] {
            rt.key(rune::KeyEvent {
                key: Key::Tab,
                mods,
            });
            rt.frame(0.);
        }
        rt.settle_all();
        let foot = rt
            .elements()
            .into_iter()
            .find(|e| e.focused)
            .map(|e| e.rect[1] + e.rect[3]);
        let foot = foot.unwrap_or_else(|| panic!("{row} takes no focus"));
        assert!(
            foot + RING <= card[1],
            "{what}: {row} has the focus at {foot}"
        );
        for at in [
            (card[0] * 0.5, card[1] + 30.),
            (width * 0.5, card[1] + card[3] + 4.),
        ] {
            let under = rt
                .core()
                .element_at_with(at.0, at.1, rune::Pick::new().interactive(true))
                .map(|p| p.path.as_str().to_owned());
            assert!(
                under.as_deref().is_some_and(|p| p.contains("/bar-around")),
                "a press at {at:?} reaches {under:?}"
            );
        }
    }
}

/// A press on the bar belongs to the song it began on.
#[test]
fn a_press_held_into_the_next_song_does_nothing_to_it() {
    let _scope = HeadlessScopeGuard::enter();
    for key in ["like", "more-dislike", "next", "forward-30"] {
        let mut rt = window(1100.);
        let mut player = rt.state.player.clone().unwrap();
        if key == "forward-30" {
            player.current.as_mut().unwrap().video_type =
                featherplay_core::model::VideoType::Episode;
            report(&mut rt, UiEvent::Player(player.clone()));
        }
        if key.starts_with("more") {
            super::toggle_more(&mut rt.state);
            rt.update(|_, _| {});
            rt.frame(0.2);
            rt.frame(0.2);
        }
        let mut actions = rt.state.transport.capture_actions();
        let (x, y) = rt.find(key).unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(0.);
        // The names are as wide, so nothing else moves.
        let next = player.current.as_mut().unwrap();
        if key == "forward-30" {
            player.queue.current = Some(featherplay_core::queue::EntryId(1 << 40));
        } else {
            next.id.0 = "another".into();
        }
        report(&mut rt, UiEvent::Player(player));
        rt.pointer_up(x, y);
        rt.frame(0.);
        let done = sent(&mut actions);
        assert!(done.is_empty(), "{key} sent {done:?}");
        rt.click(key);
        assert!(!sent(&mut actions).is_empty(), "{key} is dead");
    }
}

/// News can come in the frame of a press or a key. It goes first, so that one is for what it tells.
#[test]
fn news_in_the_frame_of_input_goes_before_it() {
    let _scope = HeadlessScopeGuard::enter();
    let opened = || {
        let mut rt = window(1100.);
        let (send, events) = std::sync::mpsc::channel();
        rt.state.transport.events = events;
        let actions = rt.state.transport.capture_actions();
        (rt, send, actions)
    };

    // The next song begins as Next is let go: it is not skipped.
    let (mut rt, send, mut actions) = opened();
    let (x, y) = rt.find("next").unwrap();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.);
    let mut player = rt.state.player.clone().unwrap();
    player.current = Some(player.upcoming[0].clone());
    player.queue.current = Some(featherplay_core::queue::EntryId(1 << 40));
    send.send(UiEvent::Player(player)).unwrap();
    rt.pointer_up(x, y);
    rt.frame(0.);
    assert!(sent(&mut actions).is_empty());

    // Where the song is now doesn't undo what was just asked for.
    let (mut rt, send, mut actions) = opened();
    let (x, y) = rt.find("repeat").unwrap();
    let mut player = rt.state.player.clone().unwrap();
    player.position += Duration::from_secs(1);
    send.send(UiEvent::Player(player)).unwrap();
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.04);
    }
    let asked = sent(&mut actions);
    assert!(
        matches!(
            asked[..],
            [
                Action::SetRepeat(RepeatMode::All),
                Action::SetRepeat(RepeatMode::One)
            ]
        ),
        "{asked:?}"
    );

    let (mut rt, send, mut actions) = opened();
    rt.update(|_, tx| tx.focus("seek", true));
    rt.frame(0.);
    let mut player = rt.state.player.clone().unwrap();
    player.position = Duration::from_secs(1);
    player.current.as_mut().unwrap().duration = Some(Duration::from_secs(200));
    report(&mut rt, UiEvent::Player(player.clone()));
    send.send(UiEvent::Player(player)).unwrap();
    press(&mut rt, Key::Right);
    press(&mut rt, Key::Right);
    let asked = sent(&mut actions);
    assert!(
        matches!(asked[..], [Action::SeekTo(a), Action::SeekTo(b)] if b == a + Duration::from_secs(5)),
        "{asked:?}"
    );
}

/// The like that came with the news is not taken back by a press meant to give it, also when
/// another button acted before it.
#[test]
fn a_like_that_comes_with_the_press_on_it_stays() {
    use featherplay_core::model::LikeStatus::{Indifferent, Like};
    let _scope = HeadlessScopeGuard::enter();
    for first in [None, Some("next"), Some("repeat")] {
        let mut rt = window(1100.);
        let mut player = rt.state.player.clone().unwrap();
        player.current.as_mut().unwrap().like = Indifferent;
        report(&mut rt, UiEvent::Player(player));
        let mut actions = rt.state.transport.capture_actions();
        let likes = |s: &mut State| {
            s.player.as_mut().unwrap().current.as_mut().unwrap().like = Like;
        };
        rt.state.post().send(likes);
        for key in first.into_iter().chain(["like"]) {
            let (x, y) = rt.find(key).unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        }
        rt.frame(0.);
        let done = sent(&mut actions);
        assert_eq!(
            done.len(),
            usize::from(first.is_some()),
            "{first:?}: {done:?}"
        );
        assert!(!done.iter().any(|a| matches!(a, Action::RateFrom(..))));
    }
}
