use super::*;
use crate::probe::press;
use rune::{Env, Key, KeyEvent, Mods, Runtime, tooling::HeadlessScopeGuard};

#[test]
fn removing_the_second_copy_from_its_menu_follows_it_through_a_reorder() {
    use crate::browse::tests::wait_for;
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-playlist", true).unwrap();
    s.browse
        .edit_order(|p| {
            p.tracks[1] = p.tracks[0].clone();
            Some(())
        })
        .unwrap();
    let mut rt = crate::probe::reduced(s, (1280., 900.));
    for (editable, owned) in [(false, true), (true, false)] {
        rt.update(|s, _| {
            s.browse.edit_order(|p| {
                (p.editable, p.summary.owned) = (editable, owned);
                Some(())
            });
        });
        rt.frame(0.);
        let (x, y) = rt.find("browse-track-0-1").unwrap();
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(0.);
        assert!(rt.find("song-add").is_some());
        if !editable {
            assert!(rt.find("song-remove-playlist").is_none());
            press(&mut rt, Key::Escape);
        }
    }
    assert!(rt.find("song-remove-playlist").is_some());
    rt.update(|s, _| {
        s.browse.edit_order(|p| {
            p.entries.swap(0, 1);
            Some(())
        });
    });
    rt.frame(0.);
    let before = browse::playlist(&rt.state).unwrap().entries.clone();
    rt.click("song-remove-playlist");
    wait_for(&mut rt, "Undo", |rt| rt.find("notice-act").is_some());
    assert_eq!(browse::playlist(&rt.state).unwrap().entries, before[1..]);
    rt.click("notice-act");
    wait_for(&mut rt, "both copies", |rt| {
        browse::playlist(&rt.state).unwrap().entries == before
    });
}

#[test]
fn the_title_and_song_menu_copy_the_same_name_and_artists() {
    let _scope = HeadlessScopeGuard::enter();
    let mut state = crate::probe::start("still-now-playing", true).unwrap();
    let track = state.player.as_mut().unwrap().current.as_mut().unwrap();
    track.title = "Quiet\r\nnight".into();
    let mut second = track.artists[0].clone();
    second.name = "𝙈ia\u{2028}Rose".into();
    track.artists.push(second);
    let mut rt = crate::probe::reduced(state, (1100., 760.));
    for key in ["now-title", "menu-copy-name"] {
        if key == "menu-copy-name" {
            crate::lyrics::open_song_menu(&mut rt);
        }
        rt.click(key);
        let write = rt.take_copy_request().expect("song name");
        assert_eq!(&*write, "Josh Woodward, Mia Rose - Quiet night");
        assert!(rt.complete_copy(write.id().unwrap(), Ok(())));
        rt.frame(0.02);
        assert!(!visible(&rt.state));
        assert_eq!(rt.state.said().as_deref(), Some("Copied"));
        rt.state.dismiss_notice();
    }
}

#[test]
fn copying_an_episode_link_reopens_its_notes() {
    let _scope = HeadlessScopeGuard::enter();
    let state = crate::probe::start("still-podcast", true).unwrap();
    let mut rt = crate::probe::reduced(state, (1280., 900.));
    rt.click("browse-menu-0-0");
    rt.frame(0.);
    rt.click("menu-copy");
    let link = rt.take_copy_request().unwrap();
    assert_eq!(&*link, "https://music.youtube.com/browse/MPEDsoundings00");
    rt.update(|s, _| crate::search::search(s, link.to_string()));
    let deadline = Instant::now() + std::time::Duration::from_secs(3);
    while rt.state.browse.loading() {
        assert!(Instant::now() < deadline, "waiting for episode notes");
        std::thread::park_timeout(std::time::Duration::from_millis(5));
        rt.frame(0.005);
    }
    rt.frame(0.1);
    assert!(rt.find("episode-time-1").is_some());
}

#[test]
fn copying_a_song_with_missing_names_uses_only_what_is_there() {
    let _scope = HeadlessScopeGuard::enter();
    let mut state = crate::probe::start("still-now-playing", true).unwrap();
    let track = state.player.as_mut().unwrap().current.as_mut().unwrap();
    track.title.clear();
    let mut rt = crate::probe::reduced(state, (1100., 760.));
    assert!(rt.presented("now-title").is_none());
    crate::lyrics::open_song_menu(&mut rt);
    rt.click("menu-copy-name");
    assert_eq!(&*rt.take_copy_request().unwrap(), "Josh Woodward");
    rt.update(|s, _| {
        let track = s.player.as_mut().unwrap().current.as_mut().unwrap();
        track.artists.clear();
    });
    rt.frame(0.);
    crate::lyrics::open_song_menu(&mut rt);
    assert!(rt.find("menu-copy-name").is_none());
    let mut track = rt.state.current().unwrap().clone();
    track.title = "Quiet night".into();
    assert_eq!(song_name(&track).as_deref(), Some("Quiet night"));
}

#[test]
fn a_sparse_song_keeps_only_its_own_accounts_latest_pair_of_library_actions() {
    use featherplay_core::model::LibraryToggle;
    let mut s = crate::probe::start("still-home", true).unwrap();
    let source = s.source();
    let mut track = s.current().unwrap().clone();
    track.library = None;
    let pair = |add: &str, remove: &str, saved| {
        Arc::new(LibraryToggle {
            add: add.into(),
            remove: remove.into(),
            saved,
        })
    };
    let shown = |s: &State| s.menus.open.song.as_ref().unwrap().0.library.clone();
    let mut old = track.clone();
    old.library = Some(pair("add1", "remove1", false));
    let mut fresh = track.clone();
    fresh.library = Some(pair("add2", "remove2", true));
    let at = Instant::now();
    let later = at + std::time::Duration::from_secs(1);
    let mut page = vec![old.clone(); LIMIT + 1];
    for (i, row) in page[..LIMIT].iter_mut().enumerate() {
        row.id = TrackId(format!("other-{i}"));
    }
    s.menus.received(&page, Some(at), None);
    open(&mut s, old.clone(), source.clone());
    close(&mut s);
    s.menus.received(&page[..LIMIT], Some(later), None);
    open(&mut s, track.clone(), source.clone());
    assert_eq!(shown(&s), old.library);
    assert_eq!(s.menus.library.len(), LIMIT);
    s.menus
        .received(std::slice::from_ref(&fresh), Some(later), None);
    open(&mut s, old.clone(), source.clone());
    assert_eq!(shown(&s), fresh.library);
    open(&mut s, fresh.clone(), source.clone());
    fresh.library = Some(pair("add3", "remove3", false));
    s.menus.received(
        std::slice::from_ref(&fresh),
        Some(later + std::time::Duration::from_secs(1)),
        None,
    );
    assert_eq!(shown(&s), fresh.library);
    s.menus.received(std::slice::from_ref(&old), Some(at), None);
    let mut sparse = track.clone();
    sparse.library = Some(pair("partial", "", false));
    for row in [old, sparse, track.clone()] {
        open(&mut s, row, source.clone());
        assert_eq!(shown(&s), fresh.library);
    }
    let mut other = track.clone();
    other.id.0.push_str("-other");
    open(&mut s, other, source);
    assert!(shown(&s).is_none());
    s.event(UiEvent::Identity(featherplay_ytm::Identity::default()));
    let source = s.source();
    open(&mut s, track, source);
    assert!(shown(&s).is_none());
}

#[test]
fn saving_from_a_sparse_menu_changes_its_next_action_and_keeps_the_pair_together() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-home", true).unwrap();
    let source = s.source();
    let mut track = s.current().unwrap().clone();
    track.library = Some(Arc::new(LibraryToggle {
        add: "add".into(),
        remove: "remove".into(),
        saved: false,
    }));
    open(&mut s, track.clone(), source.clone());
    close(&mut s);
    track.library = None;
    let mut rt = crate::probe::reduced(s, (1100., 760.));
    let mut first = None;
    for saved in [true, false] {
        rt.update(|s, _| open(s, track.clone(), source.clone()));
        // Separate presses of this same row, outside the double-click interval.
        rt.frame(0.7);
        let label = if saved {
            "Save to library"
        } else {
            "Remove from library"
        };
        assert!(rt.find_by_role("button", label).is_ok(), "{label}");
        if saved {
            rt.update(|s, tx| first = Some(s.hold_reply(|s| apply(s, tx, Pick::Save))));
        } else {
            rt.click("song-library");
        }
        assert!(!song_open(&rt.state), "{label} was not accepted");
        rt.update(|s, _| open(s, track.clone(), source.clone()));
        rt.frame(0.1);
        let pair = rt
            .state
            .menus
            .open
            .song
            .as_ref()
            .unwrap()
            .0
            .library
            .as_ref()
            .unwrap();
        assert_eq!(pair.token(), if saved { "remove" } else { "add" });
        press(&mut rt, Key::Escape);
    }
    // Remove must only be sent when Save answers. Its answer is held too.
    let remove = rt.state.hold_reply(first.unwrap());
    assert!(rt.state.menus.library[&track.id].value.saved);
    open(&mut rt.state, track.clone(), source);
    let shown = |s: &State| {
        s.menus
            .open
            .song
            .as_ref()
            .unwrap()
            .0
            .library
            .clone()
            .unwrap()
    };
    let asked = Instant::now();
    track.library = Some(rt.state.menus.library[&track.id].value.clone());
    rt.state
        .menus
        .received(std::slice::from_ref(&track), Some(asked), None);
    assert_eq!(shown(&rt.state).token(), "add");
    remove(&mut rt.state);
    rt.state
        .menus
        .received(std::slice::from_ref(&track), Some(asked), None);
    assert_eq!(shown(&rt.state).token(), "add");
    assert!(!rt.state.menus.library[&track.id].value.saved);
}

#[test]
fn remembered_choices_are_bounded_and_forgotten_together() {
    let mut s = crate::probe::start("still-home", true).unwrap();
    for i in 0..600 {
        let id = TrackId(i.to_string());
        confirm_rating(&mut s, &id, LikeStatus::Like);
        let pair = LibraryToggle {
            add: "a".into(),
            remove: "r".into(),
            saved: false,
        };
        remember(
            &mut s.menus.library,
            &id,
            Arc::new(pair),
            None,
            Some(Instant::now()),
        );
    }
    assert_eq!(s.menus.library.len(), 512);
    assert_eq!(s.menus.ratings.len(), 512);
    s.event(UiEvent::AskIdentity);
    assert!(s.menus.library.is_empty() && s.menus.ratings.is_empty());
}

#[test]
fn blocking_by_keyboard_returns_to_more_and_undo_names_the_same_artist() {
    let _scope = HeadlessScopeGuard::enter();
    let mut state = crate::probe::start("playlist", true).unwrap();
    let first = ArtistRef {
        name: "First".into(),
        id: None,
    };
    let second = ArtistRef {
        name: "Second".into(),
        id: Some(featherplay_core::model::ArtistId("second".into())),
    };
    state
        .browse
        .edit_order(|p| {
            p.tracks[0].artists = vec![first.clone(), second];
            Some(())
        })
        .unwrap();
    let mut rt = crate::probe::reduced(state, (1280., 900.));
    let more = "browse-menu-0-0";
    rt.update(|_, tx| tx.focus(more, true));
    rt.frame(0.);
    let mut sent = rt.state.transport.capture_actions();
    press(&mut rt, Key::Enter);
    for _ in 0..20 {
        if rt.presented_focus_key() == Some("song-block") {
            break;
        }
        press(&mut rt, Key::Down);
    }
    assert_eq!(rt.presented_focus_key(), Some("song-block"));
    press(&mut rt, Key::Enter);
    assert_eq!(rt.presented_focus_key(), Some(more));
    assert!(!visible(&rt.state));
    browse::tests::wait_for(&mut rt, "Undo", |rt| {
        rt.find_by_role("button", "Undo").is_ok()
    });
    assert!(messages::read(&rt).unwrap().contains("First"));
    press(
        &mut rt,
        KeyEvent {
            key: Key::Command('z'),
            mods: Mods::CMD,
        },
    );
    let blocks = std::iter::from_fn(|| sent.try_recv().ok()).filter_map(|a| match a {
        Action::BlockArtist(artist, on) => Some((artist, on)),
        _ => None,
    });
    assert_eq!(
        blocks.collect::<Vec<_>>(),
        [(first.clone(), true), (first, false)]
    );
}

pub(crate) fn own_list(name: &str) -> featherplay_ytm::PlaylistSummary {
    featherplay_ytm::PlaylistSummary {
        id: featherplay_core::model::PlaylistId(format!("PL{name}")),
        title: name.into(),
        author: None,
        count: None,
        views: None,
        avatar: None,
        thumbnail: None,
        web_only: false,
        owned: true,
    }
}

/// From the playlists beside the menu to the dialog with all of them, for an account with more
/// than fit there.
pub(crate) fn all_lists(rt: &mut Runtime<State>) {
    use featherplay_ytm::HomeItem;
    rt.update(|s, _| {
        let own = |i| HomeItem::Playlist(own_list(&format!("own{i}")));
        let lists: Vec<_> = (0..9).map(own).collect();
        crate::home::library(
            &mut s.home,
            &lists,
            featherplay_store::LibraryList::Playlists,
        );
    });
    rt.click("song-add");
    rt.frame(0.);
    rt.click("aside-all");
    rt.frame(0.);
}

#[test]
fn page_menus_wait_until_the_row_clears_the_player() {
    let _scope = HeadlessScopeGuard::enter();
    for (page, key, height) in [
        ("home", "home-card-1-0", 520.),
        ("explore", "home-card-0-1", 430.),
        ("album", "browse-row-0-20", 520.),
        ("artist", "browse-row-0-20", 520.),
        ("history", "history-play-2", 360.),
        ("stats", "stats-play-1", 520.),
    ] {
        let mut state = crate::probe::start(page, true).unwrap();
        let slot = if matches!(page, "album" | "artist") {
            crate::browse::tests::long_songs(&mut state);
            format!("{}-0-20", state.browse.prepare_version().0)
        } else {
            key.to_owned()
        };
        let mut rt = crate::probe::reduced(state, (1100., 1280.));
        crate::browse::tests::wait_for(&mut rt, page, |rt| crate::home::settled(&rt.state));
        if page == "stats" {
            crate::browse::tests::wait_for(&mut rt, "periods", |rt| rt.find("stats-all").is_some());
            rt.click("stats-all");
            crate::browse::tests::wait_for(&mut rt, "all time", |rt| rt.state.stats.counted());
        }
        rt.settle_all();
        rt.set_viewport((1100., height), 1.);
        rt.frame(0.);
        rt.settle_all();
        let list = crate::scene::list(&rt.state);
        let bar = crate::browse::tests::behind_bar(&mut rt, &list, key, &slot);
        press(&mut rt, Key::ContextMenu);
        assert!(!visible(&rt.state));
        let [_, y, _, h] = rt.presented(key).unwrap().0;
        assert!(y + h <= bar);
        press(&mut rt, Key::ContextMenu);
        assert!(visible(&rt.state), "case {page} {key}");
    }
}

#[test]
fn card_menu_opens_on_home_and_queues_the_selected_playlist() {
    let _scope = HeadlessScopeGuard::enter();
    let state = crate::probe::start("home", true).unwrap();
    let mut rt = crate::probe::reduced(state, (1440., 1440.));
    rt.update(|_, tx| tx.focus("home-card-0-0", true));
    rt.frame(0.);
    press(&mut rt, Key::ContextMenu);
    assert_eq!(rt.presented_focus_key(), Some("card-play"));
    press(&mut rt, Key::End);
    assert_eq!(rt.presented_focus_key(), Some("menu-copy"));
    press(&mut rt, Key::Escape);
    assert_eq!(rt.presented_focus_key(), Some("home-card-0-0"));

    let (x, y) = rt.find("home-play-0-0").unwrap();
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.);
    assert!(rt.find("card-shuffle").is_some());
    assert!(rt.find("card-next").is_some());
    assert!(rt.find("card-pin").is_some());
    let mut actions = rt.state.transport.capture_actions();
    rt.click("card-enqueue");
    crate::probe::wait(&mut rt.state, |_| Ok(!actions.is_empty())).unwrap();
    rt.state.transport.restore_actions();
    let Ok(Action::QueueFrom(QueueAction::Enqueue(rows), source, _)) = actions.try_recv() else {
        panic!("expected Add to queue");
    };
    assert_eq!(rows.len(), 6);
    assert!(Arc::ptr_eq(&source, &rt.state.source()));
    assert_eq!(rt.state.page, Page::Home);
    assert!(!visible(&rt.state));
}

#[test]
fn card_menu_on_a_library_row_and_search_grid_preserves_the_primary_action() {
    let _scope = HeadlessScopeGuard::enter();
    for (page, tab, within, name, link) in [
        (
            "library",
            "library-albums",
            "library-cards",
            "The Wake",
            "card-artist",
        ),
        (
            "search",
            "search-artists",
            "page-content",
            "Scott Buckley",
            "card-block",
        ),
    ] {
        let mut state = crate::probe::start(page, true).unwrap();
        state.settings.library_list_view = true;
        let mut rt = crate::probe::reduced(state, (1200., 860.));
        rt.click(tab);
        crate::probe::wait(&mut rt.state, browse::perf_ready).unwrap();
        rt.update(|_, _| {});
        rt.frame(0.);
        // A virtual row gets its key from the data source. The sidebar
        // may show a button with the same label as the mounted card.
        rt.focus_by_role_in(within, "button", name);
        rt.frame(0.);
        let key = rt.presented_focus_key().unwrap().to_owned();
        let menu = KeyEvent {
            key: Key::Function(10),
            mods: Mods::SHIFT,
        };
        let [_, y, _, h] = rt.presented(&key).unwrap().0;
        let bar = rt.presented("player-bar").unwrap().0[1];
        if y + h > bar {
            press(&mut rt, menu.clone());
            assert!(!popup_open(&rt.state));
            assert!(rt.presented(&key).unwrap().0[1] + h <= bar);
        }
        press(&mut rt, menu);
        assert!(popup_open(&rt.state), "{page} menu missing");
        assert!(rt.find(link).is_some(), "{page} action missing");
        assert_eq!(rt.presented("actions-panel").unwrap().0[2], 288.);
        rt.click("card-pin");
        assert!(!visible(&rt.state));
        assert_eq!(rt.presented_focus_key(), Some(key.as_str()));
        press(&mut rt, Key::ContextMenu);
        assert!(rt.find_by_role("button", "Unpin").is_ok());
        press(&mut rt, Key::Escape);
        press(&mut rt, Key::Enter);
        assert_eq!(rt.state.page, Page::List);
    }
}

#[test]
fn card_menu_keeps_private_feeds_private_and_drops_playback_for_guests() {
    use featherplay_controller::controller::TogetherPhase;
    use featherplay_ytm::HomeItem;

    let _scope = HeadlessScopeGuard::enter();
    let state = crate::probe::start("home", true).unwrap();
    let mut list = state
        .transport
        .catalog
        .fixtures()
        .unwrap()
        .library_playlists()
        .unwrap()
        .remove(0);
    let mut rt = crate::probe::reduced(state, (1100., 760.));
    let mut open_list = |rt: &mut Runtime<State>, id: &str| {
        list.id.0 = id.into();
        rt.update(|s, _| {
            let origin = s.source();
            open_card(s, HomeItem::Playlist(list.clone()), origin);
        });
        rt.frame(0.);
        assert!(rt.find("menu-copy").is_none());
    };
    open_list(&mut rt, "VLLM");
    assert!(rt.find("card-shuffle").is_some());
    assert!(rt.find("card-next").is_none() && rt.find("card-pin").is_none());
    rt.update(|s, _| {
        s.event(UiEvent::Together(Some(crate::rooms::tests::room(
            false,
            TogetherPhase::Open,
        ))))
    });
    rt.frame(0.);
    assert!(!visible(&rt.state));
    for id in ["SE", "VLRDPN"] {
        open_list(&mut rt, id);
        assert!(rt.find("card-pin").is_some());
        for playback in ["card-play", "card-shuffle", "card-next", "card-enqueue"] {
            assert!(rt.find(playback).is_none());
        }
        press(&mut rt, Key::Escape);
    }
}

/// Play on a playlist, then a room or another login before its songs are there: only an
/// answer that nothing came between plays, and that once.
#[test]
fn a_late_playlist_never_plays_into_a_room_or_another_login() {
    use featherplay_controller::controller::TogetherPhase;
    use featherplay_controller::fixtures::{FixtureSet, Fixtures};
    use featherplay_ytm::HomeItem;

    fn joins(s: &mut State) {
        let room = crate::rooms::tests::room(false, TogetherPhase::Open);
        s.event(UiEvent::Together(Some(room)));
    }
    fn visits(s: &mut State) {
        joins(s);
        s.event(UiEvent::Together(None));
    }
    fn changes_login(s: &mut State) {
        let other = Fixtures::load_set(FixtureSet::Demo).unwrap();
        s.transport.catalog.set(Source::Fixtures(other.into()));
        s.event(UiEvent::Account { signed_in: true });
    }
    let _scope = HeadlessScopeGuard::enter();
    type Between = fn(&mut State);
    let cases: [(&str, Between, usize); 4] = [
        ("nothing", |_| (), 1),
        ("a room", joins, 0),
        ("a room that was left again", visits, 0),
        ("another login", changes_login, 0),
    ];
    for (what, between, plays) in cases {
        let mut state = crate::probe::start("library", true).unwrap();
        let fixtures = state.transport.catalog.fixtures().unwrap();
        let list = fixtures.library_playlists().unwrap().remove(0);
        let mut actions = state.transport.capture_actions();
        let source = state.source();
        let reply = state.hold_reply(|s| {
            many(s, source, vec![HomeItem::Playlist(list)], Many::Play);
        });
        between(&mut state);
        reply(&mut state);
        let mut played = 0;
        while let Ok(action) = actions.try_recv() {
            let play = matches!(
                action,
                Action::QueueFrom(QueueAction::PlayFrom { .. }, ..) | Action::Play { .. }
            );
            played += usize::from(play);
        }
        assert_eq!(played, plays, "{what} came between");
    }
}

/// Of two presses the newer one plays, whichever is answered first, and a
/// reply leaves a form that was opened since as it is.
#[test]
fn a_late_answer_changes_nothing_newer() {
    use crate::playlists::{create, dialog_open};
    use featherplay_ytm::HomeItem;

    let _scope = HeadlessScopeGuard::enter();
    let mut state = crate::probe::start("library", true).unwrap();
    let fixtures = state.transport.catalog.fixtures().unwrap();
    let tracks = fixtures.radio().unwrap();
    let mut actions = state.transport.capture_actions();
    let mut rt = crate::probe::mount(state, (1280., 900.));
    // The album has to be read, so the answer comes later.
    let album = HomeItem::Album(featherplay_ytm::AlbumSummary {
        id: featherplay_core::model::AlbumId("MPREb_later".into()),
        title: "Later".into(),
        artists: Vec::new(),
        year: None,
        thumbnail: None,
        single: false,
        list: None,
    });
    let card = |i: usize| vec![HomeItem::Track(tracks[i].clone()), album.clone()];
    let source = rt.state.source();
    let first = rt
        .state
        .hold_reply(|s| many(s, source.clone(), card(0), Many::Play));
    let second = rt
        .state
        .hold_reply(|s| many(s, source.clone(), card(1), Many::Play));
    first(&mut rt.state);
    second(&mut rt.state);
    let mut played = Vec::new();
    while let Ok(action) = actions.try_recv() {
        if let Action::QueueFrom(QueueAction::PlayFrom { tracks, .. }, ..) = action {
            played.push(tracks[0].id.clone());
        }
    }
    assert_eq!(played, [tracks[1].id.clone()]);

    let add = rt.state.hold_reply(|s| many(s, source, card(0), Many::Add));
    rt.update(|s, tx| {
        create(s, tx);
        add(s);
    });
    // Let the dialog animate. The notice has its own timer, so the app isn't idle.
    rest(&mut rt);
    assert!(rt.find("playlist-submit").is_some(), "the form is gone");
    assert!(rt.find("notice-act").is_some(), "the songs are lost");
    press(&mut rt, Key::Escape);
    rest(&mut rt);
    assert!(!dialog_open(&rt.state));
    rt.click("notice-act");
    assert!(dialog_open(&rt.state));
}

#[test]
fn a_song_that_starts_while_its_play_command_has_focus() {
    let _scope = HeadlessScopeGuard::enter();
    let state = crate::probe::start("still-home", true).unwrap();
    let mut rt = crate::probe::reduced(state, (1100., 760.));
    let mut song = rt.state.current().unwrap().clone();
    song.id.0.push_str("-next");
    rt.update(|s, _| s.open_track_menu(song.clone(), s.source()));
    rt.frame(0.);
    rt.update(|_, tx| tx.focus("song-play", true));
    rt.frame(0.);
    assert_eq!(rt.presented_focus_key(), Some("song-play"));
    rt.update(|s, _| {
        let mut player = s.player.clone().unwrap();
        player.current = Some(song);
        s.event(UiEvent::Player(player));
    });
    rt.frame(0.);
    assert!(rt.presented("song-play").is_none());
    assert_eq!(rt.presented_focus_key(), Some("actions-panel"));
    press(&mut rt, Key::Enter);
    assert!(song_open(&rt.state));
    press(&mut rt, Key::Down);
    assert_eq!(rt.presented_focus_key(), Some("song-next"));
}

#[test]
fn song_menu_wraps_restores_focus_and_only_picks_the_selected_action() {
    let _scope = HeadlessScopeGuard::enter();
    let state = crate::probe::start("now-playing", true).unwrap();
    let track = state.current().unwrap().id.clone();
    let mut rt = crate::probe::reduced(state, (1100., 760.));
    // It is the last row of the menu of "...", which it takes the place of.
    rt.update(|_, tx| tx.focus("lyrics-menu", true));
    rt.frame(0.);
    let mut actions = rt.state.transport.capture_actions();
    press(&mut rt, Key::Enter);
    press(&mut rt, Key::End);
    assert_eq!(rt.presented_focus_key(), Some("now-menu"));
    press(&mut rt, Key::Enter);
    assert_eq!(rt.presented_focus_key(), Some("song-next"));
    let [x, y, w, h] = rt.presented("actions-panel").unwrap().0;
    // It is too high to stand over the button, so it stands beside it.
    let button = rt.presented("lyrics-menu").unwrap().0;
    assert_eq!(x, button[0] + button[2]);
    assert_eq!(w, 256.);
    assert!(
        y >= crate::chrome::HEIGHT && y + h <= 760. - 84.,
        "{y} + {h}"
    );
    for (key, focus) in [
        (Key::Up, "menu-copy"),
        (Key::Down, "song-next"),
        (Key::End, "menu-copy"),
        (Key::Home, "song-next"),
        (Key::Tab, "song-enqueue"),
    ] {
        press(&mut rt, key);
        assert_eq!(rt.presented_focus_key(), Some(focus));
    }
    press(
        &mut rt,
        KeyEvent {
            key: Key::Tab,
            mods: Mods::SHIFT,
        },
    );
    assert_eq!(rt.presented_focus_key(), Some("song-next"));
    all_lists(&mut rt);
    press(&mut rt, Key::Down);
    assert_eq!(rt.presented_focus_key(), Some("destination-new"));
    press(&mut rt, Key::Escape);
    assert_eq!(rt.presented_focus_key(), Some("song-add"));
    press(&mut rt, Key::Down);
    assert_eq!(rt.presented_focus_key(), Some("song-radio"));
    press(&mut rt, Key::Escape);
    assert_eq!(rt.presented_focus_key(), Some("lyrics-menu"));
    crate::lyrics::open_song_menu(&mut rt);
    press(&mut rt, Key::Down);
    assert_eq!(rt.presented_focus_key(), Some("song-next"));
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    assert_eq!(rt.presented_focus_key(), Some("lyrics-menu"));
    assert!(!visible(&rt.state));
    rt.state.transport.restore_actions();
    let mut sent = std::iter::from_fn(|| actions.try_recv().ok())
        .filter(|action| !matches!(action, Action::Prepare(_) | Action::Prefetch { .. }));
    assert!(
        matches!(sent.next(), Some(Action::QueueFrom(QueueAction::Enqueue(rows), _, _))
        if rows.len() == 1 && rows[0].id == track)
    );
    assert!(sent.next().is_none());
}

/// The first press of a double click brings another surface under the pointer, by "Play
/// on..." or on the way back from the playlists. The second one does nothing there.
#[test]
fn a_double_click_out_of_a_song_menu_or_back_into_it_acts_once() {
    let _scope = HeadlessScopeGuard::enter();
    let middle = |rt: &Runtime<State>, key: &str| {
        let ([x, y, w, h], _) = rt.presented(key).unwrap_or_else(|| panic!("no {key}"));
        (x + w * 0.5, y + h * 0.5)
    };
    let settle = |rt: &mut Runtime<State>| {
        rt.frame(1.);
        rt.frame(1.);
    };
    // The menu, with one of these rows at a place in the window.
    let menu = |rt: &mut Runtime<State>, rows: &[&str], at: (f32, f32)| {
        // Near the edge it opens to the other side. It is nearly as tall as the window.
        let x = if at.0 > 800. { at.0 + 100. } else { at.0 - 60. };
        let over = [52., 60., 68., 76., 84., 92., 100.].into_iter().any(|y| {
            rt.update(move |s, _| {
                let track = s.current().unwrap().clone();
                s.open_track_menu(track, s.source());
                s.menus.open.anchor = Some(Anchor::Point(rune::PointerPress { x, y }));
            });
            settle(rt);
            rows.iter().any(|row| {
                rt.presented(row).is_some_and(|([x, y, w, h], _)| {
                    at.0 > x && at.0 < x + w && at.1 > y + 2. && at.1 < y + h - 2.
                })
            })
        });
        assert!(over, "none of {rows:?} over {at:?}");
    };
    let double = |rt: &mut Runtime<State>, (x, y): (f32, f32)| {
        rt.pointer_move(x, y);
        for _ in 0..2 {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.15);
        }
    };
    let mut s = crate::probe::start("still-home", true).unwrap();
    s.settings.find_speakers = false;
    s.settings.output_device = Some("another".into());
    let mut rt = crate::probe::reduced(s, (1100., 760.));

    rt.update(|s, _| crate::controls::play_on(s));
    settle(&mut rt);
    // The menu does not reach far enough down for the middle of it.
    let ([x, y, w, h], _) = rt.presented("play-local").unwrap();
    let output = (x + w * 0.5, y + h - 4.);
    rt.click("play-local");
    settle(&mut rt);
    rt.update(|s, _| s.settings.output_device = Some("another".into()));
    menu(&mut rt, &["song-speakers"], output);
    let mut sent = rt.state.transport.capture_actions();
    double(&mut rt, output);
    let set = std::iter::from_fn(|| sent.try_recv().ok())
        .filter(|action| matches!(action, Action::Account(_)))
        .count();
    let out = (set, rt.find("play-local").is_some());
    press(&mut rt, Key::Escape);
    settle(&mut rt);

    // Each of these closes the menu.
    let rows = [
        "song-next",
        "song-enqueue",
        "song-like",
        "song-dislike",
        "song-block",
        "song-album",
        "song-radio",
        "song-room",
    ];
    rt.update(|s, _| {
        let track = s.current().unwrap().clone();
        s.open_track_menu(track, s.source());
    });
    settle(&mut rt);
    all_lists(&mut rt);
    settle(&mut rt);
    let back = middle(&rt, "picker-back");
    press(&mut rt, Key::Escape);
    menu(&mut rt, &rows, back);
    all_lists(&mut rt);
    settle(&mut rt);
    assert_eq!(middle(&rt, "picker-back"), back);
    // The fresh account library supersedes the nine cached PLown rows.
    crate::browse::tests::wait_for(&mut rt, "fresh playlists", |rt| {
        rt.state.home.sidebar_playlist("PLown0").is_none()
    });
    let lists = rt
        .state
        .transport
        .catalog
        .fixtures()
        .unwrap()
        .library_playlists()
        .unwrap();
    let own = lists.iter().find(|p| p.owned).unwrap();
    let key = format!(
        "aside-list-{}",
        featherplay_ytm::convert::bare_playlist_id(&own.id.0)
    );
    settle(&mut rt);
    assert_eq!(middle(&rt, "picker-back"), back);
    let mut sent = rt.state.transport.capture_actions();
    double(&mut rt, back);
    let done = std::iter::from_fn(|| sent.try_recv().ok())
        .filter(|action| !matches!(action, Action::Prepare(_) | Action::Prefetch { .. }))
        .count();
    let back_in = (done, rt.find("song-add").is_some());
    assert_eq!((out, back_in), ((0, true), (0, true)));

    // After Escape it is no double click any more.
    let add = middle(&rt, "song-add");
    rt.pointer_move(add.0, add.1);
    for _ in 0..2 {
        rt.pointer_down(add.0, add.1);
        rt.pointer_up(add.0, add.1);
        rt.frame(0.1);
        assert!(rt.find(&key).is_some());
        assert!(rt.find("aside-list-PLown0").is_none());
        press(&mut rt, Key::Escape);
        assert!(rt.find("song-add").is_some());
    }
}

#[test]
fn a_song_menu_opened_by_right_click_takes_an_immediate_press() {
    let _scope = HeadlessScopeGuard::enter();
    let state = crate::probe::start("album", true).unwrap();
    let mut rt = crate::probe::reduced(state, (1100., 760.));
    let (x, y) = rt.find("browse-row-0-0").unwrap();
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.);
    let (x, y) = rt.find("song-enqueue").unwrap();
    let mut actions = rt.state.transport.capture_actions();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.);
    assert!(!visible(&rt.state));
    assert!(
        std::iter::from_fn(|| actions.try_recv().ok())
            .any(|act| matches!(act, Action::QueueFrom(QueueAction::Enqueue(_), _, _)))
    );
}

#[test]
fn album_row_menu_keys_restore_focus_without_playing_the_song() {
    let _scope = HeadlessScopeGuard::enter();
    let state = crate::probe::start("album", true).unwrap();
    let mut rt = crate::probe::mount(state, (1100., 760.));
    let row = "browse-row-0-0";
    for _ in 0..64 {
        press(&mut rt, Key::Tab);
        if matches!(
            rt.presented_focus_key(),
            Some("browse-row-0-0" | "browse-track-0-0")
        ) {
            break;
        }
    }
    assert_eq!(rt.presented_focus_key(), Some(row));
    let mut actions = rt.state.transport.capture_actions();
    for key in [
        Key::ContextMenu.into(),
        KeyEvent {
            key: Key::Down,
            mods: Mods::ALT,
        },
    ] {
        press(&mut rt, key);
        assert!(song_open(&rt.state));
        assert_eq!(rt.presented_focus_key(), Some("song-next"));
        press(&mut rt, Key::Escape);
        assert_eq!(rt.presented_focus_key(), Some(row));
    }
    for _ in 0..5 {
        press(&mut rt, Key::Tab);
        if rt.presented_focus_key() == Some("browse-menu-0-0") {
            break;
        }
    }
    assert_eq!(rt.presented_focus_key(), Some("browse-menu-0-0"));
    press(&mut rt, Key::Enter);
    assert!(song_open(&rt.state));
    press(&mut rt, Key::Escape);
    assert_eq!(rt.presented_focus_key(), Some("browse-menu-0-0"));
    rt.state.transport.restore_actions();
    while let Ok(action) = actions.try_recv() {
        assert!(
            !matches!(
                action,
                Action::Toggle | Action::Play { .. } | Action::Queue(_)
            ),
            "{action:?}"
        );
    }
}

#[test]
fn outside_wheel_dismisses_the_menu_without_turning_the_volume() {
    let _scope = HeadlessScopeGuard::enter();
    let state = crate::probe::start("now-playing", true).unwrap();
    let mut rt = crate::probe::reduced(state, (1100., 760.));
    crate::lyrics::open_song_menu(&mut rt);
    rt.frame(0.2);
    assert!(song_open(&rt.state));
    let before = rt.state.player.as_ref().unwrap().volume;
    let (x, y) = rt.find("seek").unwrap();
    let wheel = || rune::WheelEvent::new(0., -60.).at(x, y).ticks(Some(-1.));
    rt.wheel_event(wheel());
    rt.frame(0.3);
    assert!(!visible(&rt.state));
    assert_eq!(rt.state.player.as_ref().unwrap().volume, before);
    rt.wheel_event(wheel());
    rt.frame(0.3);
    assert!(rt.state.player.as_ref().unwrap().volume < before);
}

#[test]
fn menu_key_opens_the_selected_queue_row_and_its_links_leave_playback_alone() {
    let _scope = HeadlessScopeGuard::enter();
    let state = crate::probe::start("queue", true).unwrap();
    let upcoming = state.player.as_ref().unwrap().upcoming.clone();
    let current = state.current().unwrap().id.clone();
    let mut rt = crate::probe::reduced(state, (1100., 600.));
    rt.update(|_, tx| tx.focus("upcoming-1", true));
    rt.frame(0.);
    press(&mut rt, Key::ContextMenu);
    rt.frame(0.2);
    assert_eq!(rt.presented_focus_key(), Some("song-next"));
    let [_, y, _, h] = rt.presented("actions-panel").unwrap().0;
    assert!(y >= crate::chrome::HEIGHT && y + h <= 508., "{y} + {h}");
    press(&mut rt, Key::End);
    rt.frame(0.3);
    assert!(rt.presented("menu-copy").unwrap().0[3] >= 30.);
    let row = rt.state.menus.open.song.as_ref().unwrap().0.clone();
    assert_eq!(row.id, upcoming[1].id);
    let album = row.album.as_ref().unwrap().id.clone();
    rt.click("song-album");
    assert!(browse::showing_place(
        &rt.state,
        &Place::Album(album.clone())
    ));
    rt.update(|s, _| s.open_track_menu(row, s.source()));
    rt.frame(0.);
    assert!(rt.find("song-album").is_none());
    assert!(rt.find("song-add").is_some());
    // Under the song nobody sees that album, so the link is there again.
    let row = rt.state.menus.open.song.as_ref().unwrap().0.clone();
    rt.update(|s, _| {
        s.navigate(Page::NowPlaying);
        s.open_track_menu(row, s.source());
    });
    rt.frame(0.);
    rt.click("song-album");
    assert_eq!(rt.state.page, Page::List);
    assert!(browse::showing_place(&rt.state, &Place::Album(album)));
    assert_eq!(rt.state.current().unwrap().id, current);
    // The length of a song that is loaded ahead may be known by now.
    let left = &rt.state.player.as_ref().unwrap().upcoming;
    assert_eq!(left.ids(), upcoming.ids());
}

/// The rating changes under the press: a like of several is answered, say.
#[test]
fn a_press_on_a_heart_does_what_it_showed_or_nothing() {
    use crate::mini::COMPACT;
    use LikeStatus::{Dislike, Indifferent, Like};
    let _scope = HeadlessScopeGuard::enter();
    let mut wrong = Vec::new();
    for (page, key, to) in [
        ("still-album", "like", Like),
        ("still-album", "more-dislike", Dislike),
        ("still-album", "browse-like-0-0", Like),
        ("still-album", "song-like", Like),
        ("still-album", "song-dislike", Dislike),
        ("still-home", "home-like", Like),
        ("mini", "mini-like", Like),
        ("mini", "mini-dislike", Dislike),
    ] {
        let env = Env::new(true, 1.);
        let mut rt = if page == "mini" {
            let mut s = crate::probe::start("still-home", true).unwrap();
            crate::mini::toggle(&mut s);
            Runtime::new(s, |s, _| crate::mini::view(s), COMPACT, env)
        } else {
            let s = crate::probe::start(page, true).unwrap();
            crate::shell::app(s).headless_runtime((1280., 900.), env)
        };
        rt.set_system_reduced_motion(true);
        rt.frame(0.);
        let mut track = rt.state.current().unwrap().clone();
        if key.starts_with("song") || key.starts_with("browse") {
            track = rt.state.browse.album().unwrap().tracks[0].clone();
        }
        if key == "home-like" {
            // Home has a heart for the song it picks when none plays.
            rt.update(|s, _| crate::home::picks(s, track.clone()));
        }
        rt.update(|s, _| confirm_rating(s, &track.id, Indifferent));
        rt.frame(0.1);
        if key.starts_with("song") {
            rt.update(|s, _| s.open_track_menu(track.clone(), s.source()));
        } else if key.starts_with("more") {
            rt.click("more");
        }
        rt.frame(1.);
        let mut actions = rt.state.transport.capture_actions();
        let mut rated = || {
            let all = std::iter::from_fn(|| actions.try_recv().ok());
            let all = all.filter_map(|a| match a {
                Action::RateFrom(id, to, _) => Some((id, to)),
                _ => None,
            });
            all.collect::<Vec<_>>()
        };
        let at = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
        rt.pointer_move(at.0, at.1);
        rt.pointer_down(at.0, at.1);
        rt.frame(0.02);
        rt.update(|s, _| confirm_rating(s, &track.id, to));
        rt.frame(0.02);
        rt.pointer_up(at.0, at.1);
        rt.frame(0.1);
        let sent = rated();
        if !sent.is_empty() {
            wrong.push((key, sent));
            continue;
        }
        // One of its own takes it back.
        rt.frame(1.);
        rt.pointer_down(at.0, at.1);
        rt.pointer_up(at.0, at.1);
        rt.frame(0.1);
        assert_eq!(rated(), [(track.id, Indifferent)], "{key}");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_held_not_for_me_does_not_go_over_to_the_next_copy_of_the_song() {
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-album", true).unwrap();
    let mut rt = crate::probe::reduced(s, (1280., 900.));
    rt.click("more");
    rt.frame(1.);
    let mut actions = rt.state.transport.capture_actions();
    let (x, y) = rt.find("more-dislike").unwrap();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.02);
    rt.update(|s, _| {
        let mut player = s.player.clone().unwrap();
        player.queue.current = Some(featherplay_core::queue::EntryId(1 << 40));
        s.event(UiEvent::Player(player));
    });
    rt.frame(0.02);
    rt.pointer_up(x, y);
    rt.frame(0.1);
    let sent: Vec<_> = std::iter::from_fn(|| actions.try_recv().ok()).collect();
    let skips = |a: &Action| matches!(a, Action::Next | Action::RateFrom(..));
    assert!(!sent.iter().any(skips), "{sent:?}");
}

/// Lets a panel arrive where it goes.
fn rest(rt: &mut Runtime<State>) {
    for _ in 0..40 {
        rt.frame(0.02);
    }
}

#[test]
fn a_playlist_command_scrolled_away_takes_two_presses() {
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-playlist", true).unwrap();
    let mut rt = crate::browse::tests::still(s, (1045., 419.));
    rt.update(|_, tx| tx.focus("playlist-tools", true));
    rest(&mut rt);
    press(&mut rt, Key::Enter);
    rest(&mut rt);
    press(&mut rt, Key::End);
    rest(&mut rt);
    let last = "playlist-delete";
    assert_eq!(rt.presented_focus_key(), Some(last));
    let [x, top, w, high] = rt.presented("playlist-menu").unwrap().0;
    for key in [Key::Enter, Key::Text(" ".into())] {
        rt.wheel(x + w * 0.5, top + high * 0.5, 800.);
        rest(&mut rt);
        assert!(rt.presented(last).unwrap().0[1] >= top + high);
        press(&mut rt, key);
        rest(&mut rt);
        assert_eq!(rt.presented_focus_key(), Some(last));
        let [_, y, _, h] = rt.presented(last).unwrap().0;
        assert!(y >= top && y + h <= top + high + 0.5);
    }
    press(&mut rt, Key::Enter);
    rest(&mut rt);
    assert!(rt.presented("playlist-delete-confirm").is_some());
}

/// The page behind may gain or lose elements between the last frame and the press.
#[test]
fn a_menu_takes_enter_in_the_turn_the_page_changes() {
    let _scope = HeadlessScopeGuard::enter();
    let state = crate::probe::start("still-now-playing", true).unwrap();
    let mut rt = crate::probe::reduced(state, (1100., 760.));
    rt.update(|_, tx| tx.focus("lyrics-menu", true));
    rt.frame(0.);
    press(&mut rt, Key::Enter);
    press(&mut rt, Key::End);
    assert_eq!(rt.presented_focus_key(), Some("now-menu"));
    rt.update(|s, _| {
        let player = s.player.as_mut().unwrap();
        player.playing = !player.playing;
    });
    press(&mut rt, Key::Enter);
    assert_eq!(rt.presented_focus_key(), Some("song-next"));
}

/// A menu that lay over its button gave the second press of a double click to a row.
#[test]
fn a_menu_stands_beside_the_button_it_came_from() {
    let _scope = HeadlessScopeGuard::enter();
    for size in [(800., 600.), (1040., 700.), (1280., 800.)] {
        let state = crate::probe::start("still-home", true).unwrap();
        let mut rt = crate::probe::mount(state, size);
        let [x, y, w, h] = rt.presented("home-now-more").unwrap().0;
        rt.click("home-now-more");
        rest(&mut rt);
        let [left, top, wide, high] = rt.presented("actions-panel").unwrap().0;
        let beside = left >= x + w || left + wide <= x;
        assert!(
            beside || top >= y + h || top + high <= y,
            "over it at {size:?}"
        );
        assert!(
            left >= 8. && left + wide <= size.0 - 8.,
            "{left} at {size:?}"
        );
    }
}

/// A button over a cover leaves the focus where it was, and its menu came out of that.
#[test]
fn a_menu_opens_at_the_button_pressed_and_not_at_the_one_with_the_focus() {
    let _scope = HeadlessScopeGuard::enter();
    for (page, tab, size) in [
        ("search", "search-albums", (961., 1021.)),
        ("library", "library-albums", (1200., 860.)),
    ] {
        let state = crate::probe::start(page, true).unwrap();
        let mut rt = crate::probe::mount(state, size);
        rt.click(tab);
        crate::probe::wait(&mut rt.state, browse::perf_ready).unwrap();
        rest(&mut rt);
        let more = match page {
            "search" => "browse-card-more-0-0".to_owned(),
            _ => {
                rt.focus_by_role_in("library-cards", "button", "The Wake");
                rt.frame(0.);
                format!("more-{}", rt.presented_focus_key().unwrap())
            }
        };
        rt.update(|_, tx| tx.focus(tab, false));
        rt.frame(0.);
        let [x, y, w, h] = rt.presented(&more).expect(&more).0;
        rt.click(&more);
        rest(&mut rt);
        let [left, top, wide, high] = rt.presented("actions-panel").unwrap().0;
        let apart =
            |from: f32, size: f32, at: f32, long: f32| (from - at - long).max(at - from - size);
        let gaps = [apart(left, wide, x, w), apart(top, high, y, h)];
        assert!(
            gaps.iter().all(|gap| *gap <= 1.),
            "{gaps:?} from {more} on {page}"
        );
    }
}

/// The window's own buttons lie in the upper band and take every press there.
#[test]
fn no_panel_and_no_dialog_lies_under_the_windows_buttons() {
    type Opens = fn(&mut Runtime<State>);
    let _scope = HeadlessScopeGuard::enter();
    let panels: [(&str, &str, Opens); 7] = [
        ("still-playlist", "bar-popup", |rt| {
            rt.click("more");
        }),
        ("still-playlist", "bar-popup", |rt| {
            rt.click("more");
            rest(rt);
            rt.update(|_, tx| tx.focus("more-play-on", true));
            press(rt, Key::Enter);
        }),
        ("still-playlist", "actions-panel", |rt| {
            rt.update(|s, _| s.menus.shortcuts = true);
        }),
        ("still-playlist", "playlist-menu", |rt| {
            rt.update(|_, tx| tx.focus("playlist-tools", true));
            rest(rt);
            press(rt, Key::Enter);
        }),
        ("still-playlist", "playlist-ground", |rt| {
            rt.update(crate::playlists::create);
        }),
        ("still-playlist", "confirm-quit", |rt| {
            rt.update(|s, _| s.confirm_close = true);
        }),
        ("still-lyrics", "lyrics-dialog", |rt| {
            rt.update(crate::lyrics::choose);
        }),
    ];
    for (size, zoom) in [
        ((1040., 700.), 140),
        ((720., 600.), 150),
        ((480., 600.), 100),
    ] {
        for (page, key, open) in panels {
            let mut state = crate::probe::start(page, true).unwrap();
            state.settings.zoom = zoom;
            let mut rt = crate::probe::mount(state, size);
            rt.frame(0.25);
            open(&mut rt);
            rest(&mut rt);
            let [_, y, _, h] = rt.presented(key).expect(key).0;
            let foot = size.1 / (f32::from(zoom) / 100.);
            let place = format!("{key} from {y}, {h} high, at {size:?} with {zoom} %");
            assert!(y >= crate::chrome::HEIGHT + 8., "{place}");
            assert!(y + h <= foot, "{place}");
        }
    }
}

/// A song's row and the player each have a heart. What the first one does is no news to the
/// other, also when the player's position comes in the same frame.
#[test]
fn both_hearts_of_a_song_answer_in_the_frame_of_news() {
    use LikeStatus::{Indifferent, Like};
    let _scope = HeadlessScopeGuard::enter();
    for hearts in [["browse-like-0-0", "like"], ["like", "browse-like-0-0"]] {
        let s = crate::probe::start("still-album", true).unwrap();
        let mut rt = crate::probe::reduced(s, (1280., 900.));
        rt.update(|s, _| {
            let id = s.current().unwrap().id.clone();
            assert_eq!(s.browse.album().unwrap().tracks[0].id, id);
            confirm_rating(s, &id, Indifferent);
        });
        rest(&mut rt);
        let mut actions = rt.state.transport.capture_actions();
        rt.state.post().send(|s| {
            s.player.as_mut().unwrap().position += std::time::Duration::from_secs(1);
        });
        for key in hearts {
            let (x, y) = rt.find(key).unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        }
        rt.frame(0.);
        let asked: Vec<_> = std::iter::from_fn(|| actions.try_recv().ok())
            .filter_map(|action| match action {
                Action::RateFrom(_, to, _) => Some(to),
                _ => None,
            })
            .collect();
        assert_eq!(asked, [Like, Indifferent], "{hearts:?}");
    }
}

/// Undo by the keyboard gives a song its old rating back. That is no news either, so the
/// heart pressed after it is for what undo left there.
#[test]
fn a_heart_pressed_after_undo_answers_in_the_frame_of_news() {
    use LikeStatus::{Dislike, Indifferent, Like};
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-album", true).unwrap();
    let mut rt = crate::probe::reduced(s, (1280., 900.));
    let song = rt.state.browse.album().unwrap().tracks[0].id.clone();
    rt.update(|s, _| confirm_rating(s, &song, Indifferent));
    rest(&mut rt);
    let mut actions = rt.state.transport.capture_actions();
    for key in ["more", "more-dislike"] {
        rt.click(key);
        rest(&mut rt);
    }
    // Playback goes on with another song, and the dislike is confirmed.
    rt.update(|s, _| {
        s.player.as_mut().unwrap().current.as_mut().unwrap().id = TrackId("another".into());
        confirm_rating(s, &song, Dislike);
    });
    rest(&mut rt);
    let (x, y) = rt.find("browse-like-0-0").unwrap();
    rt.state.post().send(|s| {
        s.player.as_mut().unwrap().position += std::time::Duration::from_secs(1);
    });
    crate::probe::tap(
        &mut rt,
        KeyEvent {
            key: Key::Command('z'),
            mods: Mods::CMD,
        },
    );
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.);
    let asked: Vec<_> = std::iter::from_fn(|| actions.try_recv().ok())
        .filter_map(|action| match action {
            Action::RateFrom(id, to, _) if id == song => Some(to),
            _ => None,
        })
        .collect();
    assert_eq!(asked, [Dislike, Indifferent, Like]);
}
