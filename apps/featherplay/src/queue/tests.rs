use featherplay_core::model::{LikeStatus, TrackId, VideoType};

use super::*;
#[cfg(feature = "probe")]
use rune::tooling::HeadlessScopeGuard;

fn track(i: usize) -> Track {
    Track {
        id: TrackId(i.to_string()),
        title: format!("Song {i}"),
        artists: vec![],
        album: None,
        duration: None,
        video_type: VideoType::Song,
        thumbnail: None,
        like: LikeStatus::Indifferent,
        like_known: false,
        episode: None,
        counterpart: None,
        library: None,
        explicit: false,
    }
}

#[test]
fn repeats_are_distinct_starts_and_only_confirmed_ratings_follow_them() {
    let mut q = Queue::default();
    let song = track(1);
    let start = UiEvent::TrackStarted(Box::new(song.clone()));
    q.observe(&start);
    q.previous.refresh(&track(2));
    assert!(q.previous.tracks.is_empty());
    q.observe(&UiEvent::TrackStarted(Box::new(track(2))));
    q.observe(&start);
    q.observe(&UiEvent::RatingResult(
        song.id.clone(),
        Some(LikeStatus::Like),
    ));
    let mut credits = song.clone();
    credits.title = "Updated".into();
    credits.like = LikeStatus::Dislike;
    q.previous.refresh(&credits);
    q.observe(&UiEvent::RatingResult(song.id, None));
    q.observe(&UiEvent::TrackStarted(Box::new(track(3))));
    let p = &mut q.previous;
    let titles: Vec<_> = p.tracks.iter().map(|t| &*t.title).collect();
    assert_eq!(titles, ["Song 1", "Song 2", "Updated"]);
    p.toggle(p.revision);
    for i in [0, 2] {
        assert_eq!(p.shown(i, p.revision).unwrap().like, LikeStatus::Like);
    }
}

#[test]
fn an_evicted_row_or_a_collapsed_list_invalidates_the_press() {
    let mut p = Previous::default();
    for i in 0..=LIMIT {
        p.started(track(i));
    }
    p.toggle(p.revision);
    let before = p.revision;
    p.started(track(LIMIT + 1));
    assert_eq!(p.tracks.len(), 50);
    assert_eq!(p.tracks.front(), Some(&track(1)));
    assert_eq!(p.tracks.back(), Some(&track(LIMIT)));
    // A song on repeat takes no more places.
    p.started(track(LIMIT + 1));
    assert_eq!(p.tracks.back(), Some(&track(LIMIT)));
    assert!(p.shown(0, before).is_none());
    assert!(p.shown(LIMIT, p.revision).is_none());
    let before = p.revision;
    p.toggle(before);
    assert!(p.shown(0, p.revision).is_none());
    p.toggle(p.revision);
    assert!(p.shown(0, before).is_none());
}

#[test]
fn a_reconnect_preserves_plays_only_while_the_login_and_identity_match() {
    let mut q = Queue::default();
    q.account(Some(1));
    q.previous.started(track(0));
    q.observe(&UiEvent::Unreachable);
    q.account(Some(1));
    assert!(q.previous.last.is_some());
    q.account(Some(2));
    assert!(q.previous.last.is_none());
    for event in [UiEvent::AskIdentity, UiEvent::Identity(Default::default())] {
        q.previous.started(track(3));
        q.observe(&event);
        assert!(q.previous.last.is_none());
    }
    q.previous.started(track(4));
    q.account(None);
    assert!(q.previous.last.is_none());
}

pub(super) fn room(host: bool) -> TogetherView {
    TogetherView {
        host,
        phase: TogetherPhase::Open,
        code: Some("first".into()),
        link: None,
        you: None,
        members: vec![],
        settings: Default::default(),
        host_away: false,
        host_due: None,
        following: false,
        catching_up: false,
        sitting_out: None,
        other_copy: false,
        cant_hear: vec![],
        suggest_lock: false,
        rejoin_due: None,
        room_pace: false,
    }
}

#[test]
fn a_paused_guest_keeps_history_until_the_host_changes_or_the_room_is_lost() {
    let mut q = Queue::default();
    let mut room = room(true);
    q.previous.started(track(0));
    q.room(None, Some(&room));
    assert!(q.previous.last.is_some());
    room.host = false;
    q.room(None, Some(&room));
    assert!(q.previous.last.is_none());
    q.previous.started(track(1));
    q.previous.started(track(2));
    q.previous.toggle(q.previous.revision);
    let shown = q.previous.revision;
    let mut reconnect = room.clone();
    reconnect.phase = TogetherPhase::Reconnecting;
    q.room(Some(&room), Some(&reconnect));
    assert!(q.previous.shown(0, shown).is_some());
    room.code = Some("second".into());
    q.room(Some(&reconnect), Some(&room));
    assert!(q.previous.last.is_none() && q.previous.tracks.is_empty());
    q.previous.started(track(1));
    q.previous.started(track(2));
    q.previous.toggle(q.previous.revision);
    assert!(q.previous.shown(0, shown).is_none());
    let mut lost = room.clone();
    lost.phase = TogetherPhase::Lost;
    q.room(Some(&room), Some(&lost));
    assert!(q.previous.last.is_none() && !q.previous.expanded);
}

#[cfg(feature = "probe")]
#[test]
fn earlier_plays_end_above_the_next_song_even_when_folded() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-queue", true).unwrap();
    s.queue.previous.tracks = (0..4).map(track).collect();
    s.queue.previous.tracks[0].video_type = featherplay_core::model::VideoType::Episode;
    let mut rt = crate::probe::reduced(s, (1100., 960.));
    for expanded in [false, true, false] {
        rt.frame(0.5);
        let top = |key: &str| {
            rt.presented(key)
                .unwrap_or_else(|| panic!("missing {key}"))
                .0[1]
        };
        assert!(rt.elements().iter().any(
            |e| e.path.contains("previous-toggle") && e.text.as_deref() == Some("Earlier · 4")
        ));
        let boundary = top("queue-next-label");
        assert!(top("current") < boundary && boundary < top("upcoming-0"));
        assert_eq!(rt.find("previous-clear").is_some(), expanded);
        if expanded {
            let revision = rt.state.queue.previous.revision;
            let first = top(&format!("replay-{revision}-0"));
            let last = top(&format!("replay-{revision}-3"));
            assert!(top("current") < first && first < last && last < boundary);
        } else {
            assert!(rt.find("previous-rows").is_none());
        }
        rt.click("previous-toggle");
    }
}

#[cfg(feature = "probe")]
#[test]
fn replay_uses_the_previous_occurrence_and_keeps_its_duplicate_up_next() {
    use std::time::{Duration, Instant};

    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("queue", true).unwrap();
    let upcoming = s.player.as_ref().unwrap().upcoming.clone();
    let mut past = upcoming[0].clone();
    past.title = "Earlier performance".into();
    let current = s.current().unwrap().clone();
    s.event(UiEvent::TrackStarted(Box::new(past.clone())));
    s.event(UiEvent::TrackStarted(Box::new(current)));
    s.event(UiEvent::RatingResult(
        past.id.clone(),
        Some(LikeStatus::Like),
    ));
    s.event(UiEvent::RatingResult(past.id.clone(), None));
    let mut rt = crate::probe::mount(s, (1100., 800.));
    assert!(rt.find("previous-rows").is_none());
    rt.click("previous-toggle");
    let history = &rt.state.queue.previous;
    let key = format!("replay-{}-{}", history.revision, history.tracks.len() - 1);
    rt.click(&key);
    let deadline = Instant::now() + Duration::from_secs(10);
    while rt.state.current().is_none_or(|t| t.title != past.title) {
        assert!(
            Instant::now() < deadline,
            "the chosen previous play never became current"
        );
        std::thread::park_timeout(Duration::from_millis(5));
        rt.frame(0.005);
    }
    let replayed = rt.state.current().unwrap();
    assert_eq!(replayed.id, past.id);
    assert_eq!(replayed.like, LikeStatus::Like);
    assert_eq!(rt.state.player.as_ref().unwrap().upcoming, upcoming);
}

#[cfg(feature = "probe")]
#[test]
fn a_guest_press_on_history_opens_the_song_menu_without_replaying() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("queue", true).unwrap();
    s.event(UiEvent::Together(Some(Box::new(room(false)))));
    let current = s.current().unwrap().clone();
    s.event(UiEvent::TrackStarted(Box::new(track(7))));
    s.event(UiEvent::TrackStarted(Box::new(current)));
    let mut rt = crate::probe::mount(s, (1100., 800.));
    rt.click("previous-toggle");
    let key = format!("replay-{}-0", rt.state.queue.previous.revision);
    let actions = rt.state.transport.capture_actions();
    rt.click(&key);
    rt.state.transport.restore_actions();
    assert!(
        actions.is_empty(),
        "a guest must leave the host's queue alone"
    );
    assert!(rt.find_by_role("dialog", "Song 7").is_ok());
    assert!(rt.find("song-play").is_none());
}

#[cfg(feature = "probe")]
#[test]
fn saving_up_next_sends_the_source_name_and_chosen_privacy() {
    use featherplay_controller::controller::{Action, PlaylistAction};
    use featherplay_ytm::PlaylistPrivacy;

    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-queue", true).unwrap();
    s.player.as_mut().unwrap().queue.playing_from.label = "My road trip".into();
    let mut rt = crate::probe::mount(s, (1100., 800.));
    rt.click("save-queue");
    rt.click_by_role("radio", &rt.state.tr("Unlisted"));
    let mut actions = rt.state.transport.capture_actions();
    rt.click("playlist-submit");
    rt.state.transport.restore_actions();
    assert!(matches!(
        actions.try_recv(),
        Ok(Action::PlaylistFrom(
            PlaylistAction::SaveQueueAsPlaylist {
                title: Some(name),
                privacy: PlaylistPrivacy::Unlisted,
            }, source
        )) if name == "My road trip" && rt.state.transport.catalog.accepts_write(&source)
    ));
    assert!(!crate::playlists::dialog_open(&rt.state));
}

#[cfg(feature = "probe")]
#[test]
fn long_queue_metadata_leaves_room_for_the_duration() {
    use std::time::Duration;

    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-queue", true).unwrap();
    s.settings.zoom = 150;
    let mut song = track(42);
    song.title = "Concert recording".repeat(12);
    song.duration = Some(Duration::from_secs(36_000));
    let title = song.title.clone();
    s.player.as_mut().unwrap().upcoming = vec![song].into();
    let rt = crate::probe::reduced(s, (860., 750.));
    let elements = rt.elements();
    let text = |value: &str| {
        elements
            .iter()
            .find(|e| e.text.as_deref() == Some(value))
            .unwrap()
    };
    let name = text(&title);
    let clock = text("10:00:00");
    assert!(name.text_cut && !clock.text_cut);
    assert_eq!(name.help.as_ref(), Some(&title));
    let right = clock.rect[0] + clock.rect[2] - clock.inset[2];
    assert!(name.rect[0] + name.rect[2] + 8. <= right - clock.text_size.unwrap()[0]);
}

/// The list that comes after a drop has every row where it was on the way, so
/// none of them jumps.
#[cfg(feature = "probe")]
#[test]
fn rows_give_way_to_a_dragged_song_and_stay_there_when_the_list_has_changed() {
    use rune::Runtime;

    let _scope = HeadlessScopeGuard::enter();
    let mut state = crate::probe::start("queue", true).unwrap();
    state.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    let mut rt = crate::probe::mount(state, (1100., 760.));
    rt.frame(0.5);
    let y = |rt: &Runtime<State>, i: usize| rt.presented(&format!("upcoming-{i}")).unwrap().0[1];
    let first = |s: &State| s.player.as_ref().unwrap().upcoming[0].id.clone();
    let button = |rt: &Runtime<State>| rt.presented("remove-0").unwrap().0[1] - y(rt, 0);
    let rest = [0, 1, 2, 3].map(|i| y(&rt, i));
    let apart = button(&rt);
    let song = first(&rt.state);
    let (x, from) = rt.find("upcoming-0").unwrap();
    rt.pointer_down(x, from);
    rt.pointer_move(x, from + 8.);
    rt.frame(1. / 60.);
    let over = from + rest[2] - rest[0];
    rt.pointer_move(x, over);
    let mut between = false;
    for _ in 0..40 {
        rt.frame(1. / 60.);
        between |= y(&rt, 2) < rest[2] && y(&rt, 2) > rest[1];
    }
    assert!(between, "it jumped aside");
    assert_eq!([1, 2, 3].map(|i| y(&rt, i)), [rest[0], rest[1], rest[3]]);

    // Let go below its place, before the list has changed.
    let mut asked = rt.state.transport.capture_actions();
    rt.pointer_up(x, over + 10.);
    rt.frame(0.);
    assert_eq!([1, 2, 3].map(|i| y(&rt, i)), [rest[0], rest[1], rest[3]]);
    let dropped = y(&rt, 0) - rest[2];
    assert!(dropped > 0. && dropped <= 10., "{dropped} from its place");
    assert_eq!(button(&rt), apart, "its buttons stayed behind");
    rt.state.transport.restore_actions();
    while let Ok(action) = asked.try_recv() {
        rt.state.send(action);
    }
    crate::probe::wait(&mut rt.state, |s| Ok(first(s) != song)).unwrap();
    rt.update(|_, _| {});
    rt.frame(1. / 60.);
    assert_eq!([0, 1, 3].map(|i| y(&rt, i)), [rest[0], rest[1], rest[3]]);
    let left = y(&rt, 2) - rest[2];
    assert!(left > 0. && left <= 10., "{left} from its place");
    rt.frame(0.1);
    for _ in 0..40 {
        rt.frame(1. / 60.);
    }
    assert_eq!(y(&rt, 2), rest[2]);
}

/// It goes to its place from the hand, also when it was let go before it was seen
/// over the row there.
#[cfg(feature = "probe")]
#[test]
fn a_song_that_is_let_go_at_once_comes_from_the_hand() {
    let _scope = HeadlessScopeGuard::enter();
    let mut state = crate::probe::start("queue", true).unwrap();
    state.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    let mut rt = crate::probe::mount(state, (1100., 760.));
    rt.frame(0.5);
    let (x, from) = rt.find("upcoming-0").unwrap();
    let place = rt.find("upcoming-2").unwrap().1;
    rt.pointer_down(x, from);
    rt.pointer_move(x, from + 8.);
    rt.frame(1. / 60.);
    let mut asked = rt.state.transport.capture_actions();
    rt.pointer_move(x, place + 10.);
    rt.pointer_up(x, place + 10.);
    rt.frame(0.);
    let y = |rt: &rune::Runtime<State>| {
        let [_, y, _, h] = rt.presented("upcoming-0").unwrap().0;
        y + h * 0.5
    };
    assert_eq!(y(&rt), place + 10.);
    let backing = |rt: &rune::Runtime<State>| rt.presented("queue-landing-0").map_or(0., |p| p.1);
    assert_eq!(backing(&rt), 1., "the other title shows through the drop");
    for _ in 0..40 {
        rt.frame(1. / 60.);
    }
    assert_eq!(y(&rt), place, "it did not wait there for the list");
    assert_eq!(backing(&rt), 0.);

    // The list answers long after it has landed.
    let first = |s: &State| s.player.as_ref().unwrap().upcoming[0].id.clone();
    let song = first(&rt.state);
    rt.state.transport.restore_actions();
    while let Ok(action) = asked.try_recv() {
        rt.state.send(action);
    }
    crate::probe::wait(&mut rt.state, |s| Ok(first(s) != song)).unwrap();
    rt.update(|_, _| {});
    rt.frame(1. / 60.);
    let flash = (0..5).map(|i| {
        rt.presented(&format!("queue-landing-{i}"))
            .map_or(0., |p| p.1)
    });
    assert_eq!(flash.fold(0., f32::max), 0., "it lit up again");
}

#[cfg(feature = "probe")]
#[test]
fn the_menu_of_a_coming_song_stays_with_its_entry_until_that_is_gone() {
    use featherplay_controller::controller::{Action, PlayerState, SharedTracks};

    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-queue", true).unwrap();
    let mut player = s.player.clone().unwrap();
    // The last two are the same recording.
    let list = |from: usize| -> SharedTracks {
        let all = [(1, 11), (2, 12), (4, 13), (4, 14)];
        let ids = all[from..].iter().map(|(_, id)| EntryId(*id)).collect();
        SharedTracks::numbered(all[from..].iter().map(|(i, _)| track(*i)).collect(), ids)
    };
    player.current = Some(track(0));
    player.upcoming = list(0);
    s.event(UiEvent::Player(player.clone()));
    let mut rt = crate::probe::reduced(s, (1100., 760.));
    let open = |rt: &mut rune::Runtime<State>, player: &PlayerState, i: usize| {
        rt.update(|s, _| {
            s.event(UiEvent::Player(Box::new(player.clone())));
            let source = s.source();
            Song::Upcoming(i, player.upcoming.ids()[i]).menu(s, &source);
        });
        rt.frame(0.);
        assert!(rt.find("song-next").is_some());
    };
    let mut next = player.clone();
    next.current = Some(track(1));
    next.upcoming = list(1);
    open(&mut rt, &player, 3);
    assert!(rt.find("song-down").is_none());
    rt.update(|s, _| s.event(UiEvent::Player(next.clone())));
    rt.frame(0.);
    let mut actions = rt.state.transport.capture_actions();
    rt.click("song-next");
    let edits: Vec<_> = std::iter::from_fn(|| actions.try_recv().ok())
        .filter(|action| matches!(action, Action::QueueFrom(..) | Action::Queue(_)))
        .collect();
    assert!(matches!(edits.as_slice(),
        [Action::QueueFrom(QueueAction::PlayNextUpcoming(rows), _, asked)]
            if rows == &[EntryId(14)] && asked.shown == next.upcoming));

    // It plays now.
    open(&mut rt, &player, 0);
    rt.update(|s, _| s.event(UiEvent::Player(next.clone())));
    rt.frame(0.);
    assert!(rt.find("song-next").is_none());

    open(&mut rt, &player, 3);
    rt.state.transport.catalog.replace_queue();
    rt.update(|s, _| s.event(UiEvent::Player(next.clone())));
    rt.frame(0.);
    assert!(rt.find("song-next").is_none());

    open(&mut rt, &player, 3);
    rt.update(|s, _| {
        s.event(UiEvent::Together(Some(Box::new(room(false)))));
        s.event(UiEvent::Player(next));
    });
    rt.frame(0.);
    assert!(rt.find("song-next").is_none());
}

#[cfg(feature = "probe")]
#[test]
fn related_plays_the_chosen_radio_and_refreshes_for_the_new_song() {
    use std::time::{Duration, Instant};

    let _scope = HeadlessScopeGuard::enter();
    let mut state = crate::probe::start("now-playing", true).unwrap();
    state.settings.nowplaying_side_open = true;
    let seed = state.current().unwrap().clone();
    let mut rt = crate::probe::mount(state, (1100., 800.));
    assert!(rt.find("queue-scroll").is_some());
    rt.click("queue-tab-related");
    let deadline = Instant::now() + Duration::from_secs(10);
    while rt.find("related-1").is_none() {
        assert!(Instant::now() < deadline, "missing recommendations");
        std::thread::park_timeout(Duration::from_millis(5));
        rt.frame(0.005);
    }
    let rows = related::rows(&rt.state).unwrap();
    assert!(rows.iter().all(|t| t.id != seed.id));
    let chosen = rows[1].id.clone();
    rt.update(|_, tx| tx.focus("related-1", true));
    rt.frame(0.);
    assert_eq!(rt.presented_focus_key(), Some("related-1"));
    let before = rt.state.queue.asked;
    crate::probe::press(
        &mut rt,
        rune::KeyEvent {
            key: rune::Key::Text(" ".into()),
            mods: rune::Mods::SHIFT,
        },
    );
    assert_eq!(rt.state.queue.asked, before);
    rt.click("queue-tab-up-next");
    assert!(rt.find("queue-scroll").is_some());
    rt.click("queue-tab-related");
    assert!(!related::loading(&rt.state));
    rt.click("related-1");
    while rt.state.current().is_none_or(|t| t.id != chosen) || related::rows(&rt.state).is_none() {
        assert!(Instant::now() < deadline, "radio did not refresh");
        std::thread::park_timeout(Duration::from_millis(5));
        rt.frame(0.005);
    }
    let playing = rt.state.player.as_ref().unwrap();
    assert!(playing.radio);
    assert_eq!(
        playing.queue.playing_from.label,
        rt.state.tr("{} radio").replace("{}", &seed.display_title())
    );
    assert!(
        related::rows(&rt.state)
            .unwrap()
            .iter()
            .all(|t| t.id != chosen)
    );
    rt.state
        .post()
        .send(|s| s.event(UiEvent::Together(Some(Box::new(room(false))))));
    rt.frame(1. / 60.);
    assert!(rt.state.following());
    rt.click("related-0");
    assert!(crate::menus::visible(&rt.state));
    assert_eq!(rt.state.current().unwrap().id, chosen);
}

#[cfg(feature = "probe")]
#[test]
fn related_rejects_a_reply_when_the_catalog_changed_before_the_account_event() {
    use featherplay_controller::fixtures::{FixtureSet, Fixtures};
    use std::time::{Duration, Instant};

    let mut state = crate::probe::start("now-playing", true).unwrap();
    state.settings.nowplaying_side_open = true;
    state.queue.tab = Tab::Related;
    sync(&mut state);
    assert!(related::loading(&state));
    let next = Fixtures::load_set(FixtureSet::Demo).unwrap();
    state
        .transport
        .catalog
        .set(Source::Fixtures(Arc::new(next)));
    let deadline = Instant::now() + Duration::from_secs(10);
    while related::loading(&state) {
        assert!(Instant::now() < deadline, "radio lookup did not finish");
        std::thread::park_timeout(Duration::from_millis(5));
        state.drain();
    }
    assert!(related::rows(&state).is_none());
}

#[cfg(feature = "probe")]
#[test]
fn a_guest_hears_episode_menus_on_home_and_in_up_next() {
    let _scope = HeadlessScopeGuard::enter();
    for (page, keys) in [
        ("still-listening-home", ["home-now-more", "home-next-0"]),
        ("still-listening-queue", ["current", "upcoming-0"]),
    ] {
        let mut s = crate::probe::start(page, true).unwrap();
        s.rooms
            .changed(Some(crate::rooms::preview(false, TogetherPhase::Open)));
        let rt = crate::probe::reduced(s, (1600., 960.));
        let tree = rt.accessibility_tree();
        for key in keys {
            let name = tree
                .nodes
                .iter()
                .find(|(_, n)| n.author_id() == Some(key))
                .and_then(|(_, n)| n.label());
            assert!(
                name.is_some_and(|label| label.starts_with("Episode menu")),
                "{key}: {name:?}"
            );
        }
    }
}

#[cfg(feature = "probe")]
#[test]
fn wide_home_fills_a_short_queue_from_the_same_radio_without_replaying_queued_rows() {
    use featherplay_controller::controller::{Action, QueueAction};
    use std::time::{Duration, Instant};

    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-home", true).unwrap();
    let player = s.player.as_mut().unwrap();
    let first = player.upcoming[0].clone();
    let second = player.upcoming[1].id.clone();
    player.upcoming = Vec::new().into();
    let mut rt = crate::probe::mount(s, (2560., 1200.));
    let deadline = Instant::now() + Duration::from_secs(3);
    while rt.find("home-related-2").is_none() {
        assert!(
            Instant::now() < deadline,
            "missing recommendations for an empty queue"
        );
        std::thread::park_timeout(Duration::from_millis(5));
        rt.frame(0.005);
    }
    assert!(rt.find("home-next-0").is_none());
    rt.update(move |s, _| s.player.as_mut().unwrap().upcoming = vec![first].into());
    rt.frame(0.);
    assert!(rt.find("home-next-0").is_some());
    assert!(rt.find("home-related-1").is_some());
    assert!(rt.find("home-related-2").is_none());
    // Rune dispatches a released button by its path on the next frame.
    // Deliver the background on that frame, before the queued press.
    rt.update(|s, _| {
        crate::art::reset(s);
        s.update_theme();
    });
    rt.frame(0.);
    let mut actions = rt.state.transport.capture_actions();
    let (x, y) = rt.find("home-related-0").unwrap();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    assert!(rt.find("home-field").is_none());
    while crate::art::sleeve(&rt.state).is_none() {
        assert!(Instant::now() < deadline, "missing sleeve");
        std::thread::park_timeout(Duration::from_millis(2));
        rt.state.drain();
    }
    rt.state.post().send(|s| s.update_theme());
    rt.frame(0.);
    assert!(rt.find("home-field").is_some());
    assert_eq!(rt.find("home-related-0"), Some((x, y)));
    let sent: Vec<_> = std::iter::from_fn(|| actions.try_recv().ok())
        .filter(|action| !matches!(action, Action::Prepare(_)))
        .collect();
    assert!(
        matches!(sent.as_slice(),
        [Action::QueueFrom(QueueAction::PlayFrom { tracks, start: 1, radio: true, .. }, _, _)]
        if tracks[1].id == second),
        "expected one play at the first unqueued recommendation, got {sent:?}"
    );
}

/// Up next has the place of the words there, also when it was opened over them.
#[cfg(all(test, feature = "probe"))]
#[test]
fn the_lyrics_button_and_its_key_bring_the_words_back_from_under_up_next() {
    use crate::Page;
    use rune::{Env, Key, KeyEvent, Mods};
    let _scope = HeadlessScopeGuard::enter();
    for (width, pointer) in [(480., false), (860., false), (860., true), (1100., true)] {
        for origin in [Page::Home, Page::NowPlaying, Page::Lyrics] {
            let what = format!("{width} from {origin:?}, pointer {pointer}");
            let mut s = crate::probe::start("still-home", true).unwrap();
            s.settings.queue_open = false;
            s.settings.nowplaying_side_open = false;
            let mut rt = crate::shell::app(s).headless_runtime((width, 800.), Env::new(true, 1.));
            let rest = |rt: &mut rune::Runtime<State>| {
                for _ in 0..12 {
                    rt.update(|_, _| {});
                    rt.frame(0.1);
                }
            };
            let press = |rt: &mut rune::Runtime<State>| {
                if pointer {
                    rt.click("bar-lyrics");
                } else {
                    let event = KeyEvent {
                        key: Key::Command('l'),
                        mods: Mods::CMD,
                    };
                    rt.key(event.clone());
                    rt.key_up(event);
                }
            };
            rest(&mut rt);
            if origin == Page::Lyrics {
                press(&mut rt);
            } else {
                rt.update(move |s, _| s.navigate(origin));
            }
            rest(&mut rt);
            crate::probe::wait(&mut rt.state, |s| Ok(crate::lyrics::ready(s))).unwrap();
            rt.update(|s, _| s.toggle_queue());
            rest(&mut rt);
            assert!(rt.state.queue_visible(), "{what}: Up next did not open");
            press(&mut rt);
            rest(&mut rt);
            assert_eq!(rt.state.page, Page::Lyrics, "{what}");
            assert!(!rt.state.queue_visible(), "{what}: still under Up next");
            assert!(crate::lyrics::showing(&rt.state), "{what}: no words");
        }
    }
}

#[cfg(feature = "probe")]
#[test]
fn episode_counts_distinguish_mixed_queues_and_the_current_entry() {
    let s = crate::probe::start("still-listening-now-playing", true).unwrap();
    let p = s.player.as_deref().unwrap();
    assert_eq!(super::track_count(p.upcoming.iter(), false), "5 episodes");
    assert_eq!(
        super::track_count(p.current.iter().chain(p.upcoming.iter()), true),
        "Starts with 6 episodes"
    );
    let mut music = p.current.clone().unwrap();
    music.video_type = featherplay_core::model::VideoType::Song;
    assert_eq!(
        super::track_count([&music, &p.upcoming[0]].into_iter(), false),
        "2 items"
    );
    assert_eq!(
        super::track_count([&music, &p.upcoming[0]].into_iter(), true),
        "Starts with 2 items"
    );
    let mut station = music.clone();
    station.video_type = featherplay_core::model::VideoType::Live;
    let pair = [&station, &music];
    assert_eq!(super::track_count(pair.into_iter(), false), "2 items");
    assert_eq!(
        super::track_count(pair.into_iter(), true),
        "Starts with 1 song"
    );
}

#[cfg(feature = "probe")]
#[test]
fn disabled_queue_header_buttons_are_not_marked_busy() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-queue", true).unwrap();
    let player = s.player.as_mut().unwrap();
    player.current = None;
    player.upcoming = Vec::new().into();
    let rt = crate::probe::reduced(s, (1100., 800.));
    let tree = rt.accessibility_tree();
    for key in ["save-queue", "clear-queue"] {
        let (_, node) = tree
            .nodes
            .iter()
            .find(|(_, node)| node.author_id() == Some(key))
            .unwrap_or_else(|| panic!("{key} missing from accessibility tree"));
        assert!(node.is_disabled(), "{key} should be disabled");
        assert!(
            !node.is_busy(),
            "{key} is disabled, not loading, so it must not be marked busy"
        );
    }
}

#[cfg(feature = "probe")]
#[test]
fn the_way_back_rises_when_the_next_song_is_out_of_sight_and_sinks_on_a_press() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-queue", true).unwrap();
    s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    let mut player = s.player.clone().unwrap();
    player.upcoming = [&player.upcoming[..]; 8].concat().into();
    s.event(UiEvent::Player(player));
    let mut rt = crate::shell::app(s).headless_runtime((1440., 900.), rune::Env::new(true, 1.));
    rt.frame(0.);
    rt.settle_all();
    assert!(rt.presented("queue-back").is_none());
    let [x, y, w, h] = rt.presented("queue-scroll").unwrap().0;
    let wheel = rune::WheelEvent::new(0., -900.)
        .notch(true)
        .ticks(Some(-15.));
    rt.wheel_event(wheel.at(x + w / 2., y + h / 2.));
    let between = |rt: &mut rune::Runtime<State>| {
        (0..40).any(|_| {
            rt.frame(1. / 60.);
            let line = rt.elements().into_iter();
            line.filter(|e| e.key.as_deref() == Some("queue-back-line"))
                .any(|e| e.opacity > 0.05 && e.opacity < 0.95)
        })
    };
    assert!(between(&mut rt), "the way back came in one step");
    // `settle_all` leaves a list that glides where it is.
    let rest = |rt: &mut rune::Runtime<State>| (0..120).for_each(|_| _ = rt.frame(1. / 60.));
    rest(&mut rt);
    rt.update(|_, tx| tx.scroll_to_instant(super::travel::UP_NEXT, 0., f32::MAX));
    rest(&mut rt);
    let last = super::panel::upcoming_slot(rt.state.player.as_ref().unwrap().upcoming.len() - 1);
    let [_, y, _, h] = rt.presented(&last).expect("the last row").0;
    let back = rt.presented("queue-back").unwrap().0[1];
    assert!(
        y + h <= back,
        "the last row ends at {}, under the way back at {back}",
        y + h
    );
    let far = rt.state.queue.travel.offset();
    rt.click("queue-back");
    rt.frame(1. / 60.);
    rt.frame(1. / 60.);
    let near = rt.state.queue.travel.offset();
    assert!(near > 0. && near < far, "the list jumped: {far} to {near}");
    assert!(between(&mut rt), "the way back left in one step");
    rest(&mut rt);
    assert_eq!(rt.state.queue.travel.offset(), 0.);
    assert!(rt.presented("queue-back").is_none());
}
