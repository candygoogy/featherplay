use std::time::{Duration, SystemTime};

use featherplay_core::failure::{FailKind, Failure, HelperFault, StopCause};
use featherplay_core::model::{LikeStatus, RepeatMode, Session, Track, VideoType};
use featherplay_core::player::{
    Effect, Input, LeftBy, PlaybackPrefs, Player, Status, Stop, StreamInfo,
};

use crate::support::{current, id, ok, resolves, run, t0, track, tracks, upcoming};

const HOUR: Duration = Duration::from_secs(3600);

fn secs(s: u64) -> Duration {
    Duration::from_secs(s)
}

fn play(tracks: Vec<Track>) -> Input {
    Input::PlayTracks {
        tracks,
        start: 0,
        radio: false,
    }
}

fn radio(tracks: Vec<Track>) -> Input {
    Input::PlayTracks {
        tracks,
        start: 0,
        radio: true,
    }
}

fn load_at(s: &str, start: Duration) -> Effect {
    Effect::Load { id: id(s), start }
}

fn typed(s: &str, video_type: VideoType) -> Track {
    Track {
        video_type,
        ..track(s)
    }
}

fn prefs(prefer_song_versions: bool, skip_non_music_in_radio: bool) -> PlaybackPrefs {
    PlaybackPrefs {
        prefer_song_versions,
        skip_non_music_in_radio,
        ..crate::support::prefs()
    }
}

/// `s` resolved to a 200 s stream that stays good until `expires_at`.
fn ok_until(s: &str, expires_at: SystemTime) -> Input {
    Input::Resolved {
        id: id(s),
        result: Ok(StreamInfo {
            expires_at,
            duration: Some(secs(200)),
        }),
    }
}

fn err(s: &str) -> Input {
    failed(s, FailKind::Unavailable)
}

fn failed(s: &str, kind: FailKind) -> Input {
    Input::Resolved {
        id: id(s),
        result: Err(Failure {
            kind,
            detail: format!("{kind:?} {s}"),
        }),
    }
}

/// The `ShowError` among `fx`.
fn stop_of(fx: &[Effect]) -> Option<&Stop> {
    fx.iter().find_map(|e| match e {
        Effect::ShowError(stop) => Some(stop),
        _ => None,
    })
}

fn tick(position: Duration, now: SystemTime) -> Input {
    Input::Tick {
        position,
        now,
        music_end: None,
    }
}

/// A player with `ids` queued (not radio), the first track resolved, loaded and audible.
fn playing(ids: &[&str]) -> Player {
    let mut p = Player::new(prefs(true, true));
    run(&mut p, play(tracks(ids)));
    run(&mut p, ok(ids[0]));
    run(&mut p, Input::AudioStarted);
    p
}

#[test]
fn episode_resume_uses_the_last_audible_position_and_clears_at_completion() {
    let mut p = Player::new(prefs(true, true));
    p.set_episode_owner(Some("2"));
    let episodes = || {
        play(vec![
            typed("a", VideoType::Episode),
            typed("b", VideoType::Episode),
        ])
    };
    run(&mut p, tick(Duration::ZERO, t0()));
    run(&mut p, episodes());
    run(&mut p, ok("a"));
    run(&mut p, Input::AudioStarted);
    // With the save of the episode chosen, then every ten seconds.
    for n in 1..12 {
        run(&mut p, tick(secs(n), t0() + secs(n)));
        assert_eq!(p.changed_episode_marks().is_some(), n == 2, "{n} s");
    }
    run(&mut p, tick(secs(12), t0() + secs(12)));
    let checkpoint = p.changed_episode_marks().expect("session checkpoint");
    run(&mut p, tick(secs(31), t0() + secs(13)));
    run(&mut p, Input::Next);
    assert!(p.changed_episode_marks().is_some(), "save before switching");
    run(&mut p, ok("b"));
    run(&mut p, Input::AudioStarted);
    run(&mut p, tick(secs(62), t0() + secs(14)));
    let loaded = run(&mut p, episodes());
    assert!(loaded.contains(&load_at("a", secs(31))));
    run(&mut p, Input::AudioStarted);
    let next = run(&mut p, Input::AudioEnded);
    assert!(next.contains(&load_at("b", secs(62))));
    run(&mut p, Input::AudioStarted);
    run(&mut p, Input::AudioEnded);
    assert_eq!(p.session().position_ms, 0);
    let saved = p.changed_episode_marks().unwrap().progress("2");
    assert!(saved.played(&id("a")) && saved.played(&id("b")));
    assert!(saved.recent.is_empty());
    run(&mut p, episodes());
    assert_eq!(p.position(), Duration::ZERO);

    // A background writer may still hold the original checkpoint at completion.
    let mut previous = Player::new(prefs(true, true));
    previous.restore_episode_marks(checkpoint);
    previous.set_episode_owner(Some("2"));
    run(&mut previous, episodes());
    assert_eq!(previous.position(), secs(12));
}

#[test]
fn episode_manual_edits_are_local_reversible_and_survive_the_running_entry() {
    let mut p = bookmarked_episode();
    run(&mut p, episode());
    run(&mut p, ok("a"));
    run(&mut p, Input::AudioStarted);
    run(&mut p, tick(secs(58), t0()));
    let before = (p.position(), p.status().clone(), p.session());
    let edit = p.mark_episode(id("a"), true).unwrap();
    assert_eq!((p.position(), p.status().clone(), p.session()), before);
    assert!(p.changed_episode_progress().unwrap().played(&id("a")));
    assert!(p.undo_episode(edit));
    assert_eq!(
        p.changed_episode_progress().unwrap().position(&id("a")),
        Some(secs(58))
    );
    assert!(!p.undo_episode(edit));
    p.mark_episode(id("a"), false).unwrap();
    assert!(p.changed_episode_marks().is_some());
    run(&mut p, tick(secs(76), t0() + secs(18)));
    run(&mut p, Input::AudioEnded);
    assert!(p.changed_episode_marks().is_none());
    assert_eq!(
        p.changed_episode_progress().unwrap().position(&id("a")),
        None
    );
    run(&mut p, episode());
    assert_eq!(p.position(), Duration::ZERO);
    let edit = p.mark_episode(id("a"), true).unwrap();
    run(&mut p, ok("a"));
    run(&mut p, Input::AudioStarted);
    run(&mut p, tick(secs(23), t0() + secs(41)));
    p.leave();
    assert!(
        p.changed_episode_marks()
            .unwrap()
            .progress("2")
            .played(&id("a"))
    );
    p.set_episode_owner(None);
    assert!(!p.undo_episode(edit));
    assert!(p.mark_episode(id("a"), false).is_none());
    p.set_episode_owner(Some("2"));
    run(&mut p, episode());
    run(&mut p, ok("a"));
    run(&mut p, Input::AudioStarted);
    run(&mut p, tick(secs(14), t0() + secs(55)));
    p.leave();
    let replay = p.changed_episode_marks().unwrap().progress("2");
    assert_eq!(replay.position(&id("a")), Some(secs(14)));
}

fn bookmarked_episode() -> Player {
    let mut p = Player::new(prefs(true, true));
    p.set_episode_owner(Some("2"));
    run(&mut p, episode());
    run(&mut p, ok("a"));
    run(&mut p, Input::AudioStarted);
    run(&mut p, tick(secs(42), t0()));
    p.leave();
    let mut fresh = Player::new(prefs(true, true));
    fresh.restore_episode_marks(p.changed_episode_marks().unwrap());
    fresh.set_episode_owner(Some("2"));
    fresh
}

#[test]
fn old_positions_gain_cards_only_for_this_listener_and_keep_their_order() {
    let mut p = Player::new(prefs(true, true));
    p.set_episode_owner(Some("a"));
    for (name, at) in [("one", 42), ("two", 89)] {
        let mut old = typed(name, VideoType::Episode);
        old.title.clear();
        run(&mut p, play(vec![old]));
        run(&mut p, ok(name));
        run(&mut p, Input::AudioStarted);
        run(&mut p, tick(secs(at), t0()));
        p.leave();
    }
    let old = p.changed_episode_marks().unwrap();
    let mut p = Player::new(prefs(true, true));
    p.restore_episode_marks(old);
    p.set_episode_owner(Some("b"));
    let first = typed("one", VideoType::Episode);
    p.supply_episode_cards(std::slice::from_ref(&first));
    assert!(p.changed_episode_marks().is_none());
    p.set_episode_owner(Some("a"));
    assert_eq!(p.changed_episode_progress().unwrap().missing.len(), 2);
    p.supply_episode_cards(&[
        typed("two", VideoType::Episode),
        first,
        typed("three", VideoType::Episode),
    ]);
    let progress = p.changed_episode_progress().unwrap();
    assert!(progress.missing.is_empty());
    assert_eq!(
        progress
            .recent
            .iter()
            .map(|t| t.id.0.as_str())
            .collect::<Vec<_>>(),
        ["two", "one"]
    );
    assert_eq!(progress.position(&progress.recent[1].id), Some(secs(42)));
    assert!(p.changed_episode_marks().is_some());
    p.supply_episode_cards(&[typed("one", VideoType::Episode)]);
    assert!(p.changed_episode_marks().is_none());
}

fn episode_of(name: &str, show: &str) -> Track {
    use featherplay_core::model::{EpisodeRef, PlaylistId, ShowRef};
    let mut t = typed(name, VideoType::Episode);
    t.episode = Some(
        EpisodeRef {
            show: Some(
                ShowRef {
                    id: PlaylistId(show.into()),
                    title: "Same title".into(),
                    thumbnail: None,
                }
                .into(),
            ),
            date: None,
        }
        .into(),
    );
    t
}

#[test]
fn episode_speed_does_not_change_under_a_song_on_a_faded_skip() {
    use featherplay_core::model::PlaylistId;
    let show = PlaylistId("MPSPPLfirst".into());
    let mut p = Player::new(PlaybackPrefs {
        crossfade: Some(secs(5)),
        fade_on_skip: true,
        ..prefs(true, true)
    });
    p.set_episode_owner(Some(""));
    run(&mut p, play(vec![episode_of("a", &show.0), track("b")]));
    assert!(p.set_show_speed(&show, Some(150)));
    p.update_speed(150);
    run(&mut p, ok("a"));
    run(&mut p, Input::AudioStarted);
    run(&mut p, ok("b"));
    run(&mut p, tick(secs(199), t0()));
    assert_eq!(current(&p).as_deref(), Some("a"));
    let cut = |name, start| [Effect::Pause, load_at(name, start), Effect::Play];
    assert_eq!(run(&mut p, Input::Next), cut("b", Duration::ZERO));
    p.update_speed(100);
    run(&mut p, Input::AudioStarted);
    assert_eq!(run(&mut p, Input::Previous), cut("a", secs(199)));
    p.update_speed(150);
    run(&mut p, Input::AudioStarted);
    assert_eq!(
        run(&mut p, play(vec![track("c")])),
        [Effect::Pause, Effect::Resolve(id("c"))]
    );
    assert_eq!(
        run(&mut p, ok("c")),
        [load_at("c", Duration::ZERO), Effect::Play]
    );

    run(
        &mut p,
        play(vec![episode_of("d", &show.0), episode_of("e", &show.0)]),
    );
    run(&mut p, ok("d"));
    run(&mut p, Input::AudioStarted);
    run(&mut p, ok("e"));
    let fade = secs(2);
    assert_eq!(
        run(&mut p, Input::SkipTo(0)),
        [
            Effect::FadeOut(fade),
            Effect::Crossfade { id: id("e"), fade }
        ]
    );
}

#[test]
fn episode_speed_follows_the_show_and_listener_even_before_a_checkpoint() {
    use featherplay_core::model::PlaylistId;
    let id = PlaylistId("MPSPPLfirst".into());
    let other = PlaylistId("MPSPPLsecond".into());
    let mut p = Player::new(prefs(true, true));
    p.set_episode_owner(Some(""));
    run(
        &mut p,
        play(vec![
            episode_of("one", &id.0),
            episode_of("two", &other.0),
            episode_of("three", &id.0),
            track("song"),
        ]),
    );
    assert!(!p.set_show_speed(&other, Some(125)));
    assert!(!p.set_show_speed(&id, Some(255)));
    assert!(p.set_show_speed(&id, Some(150)));
    let marks = p.changed_episode_marks().unwrap();
    assert_eq!(p.show_speed(), Some(150));
    assert!(marks.progress("").recent.is_empty());
    assert_eq!(
        marks
            .progress("")
            .position(&p.queue().current().unwrap().id),
        None
    );
    run(&mut p, Input::Next);
    assert_eq!(p.show_speed(), None);
    assert!(p.set_show_speed(&other, Some(75)));
    run(&mut p, Input::Next);
    assert_eq!(p.show_speed(), Some(150));
    p.set_episode_owner(None);
    assert_eq!(p.show_speed(), None);
    assert!(!p.set_show_speed(&id, Some(100)));
    p.set_episode_owner(Some("2"));
    assert_eq!(p.show_speed(), None);
    p.set_episode_owner(Some(""));
    assert_eq!(p.show_speed(), Some(150));
    assert!(p.set_show_speed(&id, None));
    assert_eq!(p.show_speed(), None);
    p.restore_episode_marks(marks);
    assert_eq!(p.show_speed(), Some(150));
    run(&mut p, Input::Next);
    assert_eq!(p.show_speed(), None);
    assert!(!p.set_show_speed(&id, Some(100)));
    p.forget_signed_in_episodes();
    assert!(
        p.changed_episode_marks()
            .unwrap()
            .progress("")
            .speeds
            .is_empty()
    );
}

#[test]
fn episode_never_seeds_a_music_continuation() {
    let mut settings = prefs(true, true);
    settings.list_end = featherplay_core::model::ListEnd::Autoplay;
    let mut p = Player::new(settings);
    let fx = run(&mut p, episode());
    assert!(!fx.iter().any(|e| matches!(e, Effect::FetchContinuation(_))));
}

fn episode() -> Input {
    play(vec![typed("a", VideoType::Episode)])
}

#[test]
fn episode_resume_keeps_the_last_minute_of_a_rounded_listing() {
    let listed = || {
        let mut t = typed("a", VideoType::Episode);
        t.duration = Some(secs(600));
        play(vec![t])
    };
    let stream = |end| Input::Resolved {
        id: id("a"),
        result: Ok(StreamInfo {
            expires_at: t0() + HOUR,
            duration: Some(secs(end)),
        }),
    };
    let mut p = Player::new(prefs(true, true));
    p.set_episode_owner(Some("2"));
    run(&mut p, listed());
    run(&mut p, stream(650));
    run(&mut p, Input::AudioStarted);
    run(&mut p, tick(secs(620), t0()));
    p.leave();
    let marks = p.changed_episode_marks().unwrap();

    for (end, start) in [(650, 620), (620, 0), (600, 0)] {
        let mut fresh = Player::new(prefs(true, true));
        fresh.restore_episode_marks(marks.clone());
        fresh.set_episode_owner(Some("2"));
        run(&mut fresh, listed());
        let loaded = run(&mut fresh, stream(end));
        assert!(
            loaded.contains(&load_at("a", secs(start))),
            "{end}: {loaded:?}"
        );
        run(&mut fresh, Input::AudioStarted);
        run(&mut fresh, tick(secs(start + 5), t0()));
        fresh.leave();
        let saved = fresh.changed_episode_marks().unwrap().progress("2");
        assert_eq!(saved.position(&id("a")), Some(secs(start + 5)));
        assert_eq!(saved.recent[0].duration, Some(secs(end)));
    }
}

#[test]
fn episode_resume_yields_to_seeks_restore_and_the_resolved_length() {
    let mut p = bookmarked_episode();
    run(&mut p, episode());
    assert_eq!(p.position(), secs(42));
    run(&mut p, tick(Duration::ZERO, t0()));
    assert_eq!(p.position(), secs(42), "engine still loading");
    run(&mut p, Input::SeekTo(Duration::ZERO));
    let loaded = run(&mut p, ok("a"));
    assert!(loaded.contains(&load_at("a", Duration::ZERO)));
    let mut session = p.session();
    session.position_ms = 9_000;
    run(&mut p, Input::Restore(session));
    run(&mut p, Input::Toggle);
    let loaded = run(&mut p, ok("a"));
    assert!(loaded.contains(&load_at("a", secs(9))));
    assert!(p.changed_episode_marks().is_none(), "no audio started");

    let mut p = bookmarked_episode();
    run(&mut p, episode());
    run(
        &mut p,
        Input::Resolved {
            id: id("a"),
            result: Ok(StreamInfo {
                expires_at: t0() + HOUR,
                duration: Some(secs(25)),
            }),
        },
    );
    assert_eq!(p.position(), Duration::ZERO, "episode was shortened");
}

#[test]
fn episode_resume_is_private_to_the_listener_and_never_used_for_songs_or_rooms() {
    let mut p = bookmarked_episode();
    for owner in [
        None,
        Some(""),
        Some("2/123"),
        Some(featherplay_core::player::SIGNED_OUT),
    ] {
        p.set_episode_owner(owner);
        run(&mut p, episode());
        assert_eq!(p.position(), Duration::ZERO);
    }
    p.set_episode_owner(Some("2"));
    run(&mut p, play(tracks(&["a"])));
    assert_eq!(p.position(), Duration::ZERO);
    run(&mut p, episode());
    assert_eq!(p.position(), secs(42));
    p.set_episode_owner(None);
    assert_eq!(p.position(), Duration::ZERO, "room joined during resolve");
    let loaded = run(&mut p, ok("a"));
    assert!(loaded.contains(&load_at("a", Duration::ZERO)));
    run(&mut p, episode());
    run(&mut p, ok("a"));
    run(&mut p, Input::AudioStarted);
    run(&mut p, tick(secs(73), t0()));
    run(&mut p, Input::AudioEnded);
    assert!(p.changed_episode_marks().is_none());
    p.set_episode_owner(Some("2"));
    run(&mut p, episode());
    assert_eq!(p.position(), secs(42));
    p.forget_signed_in_episodes();
    assert_eq!(p.changed_episode_marks(), Some(Default::default()));
}

#[test]
fn episode_resume_never_replaces_a_restored_session_while_login_is_pending() {
    let mut p = bookmarked_episode();
    p.wait_for_episode_login();
    run(&mut p, episode());
    let mut session = p.session();
    session.position_ms = 9_000;
    run(&mut p, Input::Restore(session));
    p.leave();
    assert!(p.changed_episode_marks().is_none());
    p.set_episode_owner(Some("2"));
    run(&mut p, Input::Toggle);
    run(&mut p, ok("a"));
    assert_eq!(p.position(), secs(9));
    run(&mut p, Input::AudioStarted);
    run(&mut p, tick(secs(28), t0()));
    run(&mut p, episode());
    assert_eq!(p.position(), secs(28));
}

#[test]
fn episode_resume_tracks_a_fresh_pick_when_the_stored_login_is_confirmed() {
    let mut p = bookmarked_episode();
    p.wait_for_episode_login();
    run(&mut p, episode());
    run(&mut p, ok("a"));
    assert_eq!(p.position(), Duration::ZERO);
    run(&mut p, Input::AudioStarted);
    run(&mut p, tick(secs(11), t0()));
    p.wait_for_episode_login();
    run(&mut p, tick(secs(21), t0() + secs(10)));
    assert!(p.changed_episode_marks().is_none());
    p.set_episode_owner(Some("2"));
    assert_eq!(p.position(), secs(21), "don't jump after authentication");
    run(&mut p, tick(secs(24), t0() + secs(13)));
    run(&mut p, episode());
    assert_eq!(p.position(), secs(24));
}

#[test]
fn episode_resume_drops_a_pending_pick_if_the_listener_changes() {
    let mut p = bookmarked_episode();
    p.wait_for_episode_login();
    run(&mut p, episode());
    run(&mut p, ok("a"));
    run(&mut p, Input::AudioStarted);
    run(&mut p, tick(secs(11), t0()));
    p.set_episode_owner(None);
    p.wait_for_episode_login();
    p.set_episode_owner(Some(""));
    run(&mut p, tick(secs(24), t0() + secs(13)));
    run(&mut p, episode());
    assert_eq!(p.position(), Duration::ZERO);
    assert!(p.changed_episode_marks().is_none());
}

#[test]
fn episode_end_stops_without_a_music_continuation_unless_repeat_is_explicit() {
    use featherplay_core::model::ListEnd;
    for list_end in [ListEnd::Autoplay, ListEnd::Restart] {
        for repeat in [RepeatMode::Off, RepeatMode::All, RepeatMode::One] {
            let mut p = Player::new(PlaybackPrefs {
                list_end,
                ..prefs(true, true)
            });
            p.set_episode_owner(Some(""));
            let mut out = run(&mut p, episode());
            out.extend(run(&mut p, Input::SetRepeat(repeat)));
            out.extend(run(&mut p, ok("a")));
            out.extend(run(&mut p, Input::AudioStarted));
            out.extend(run(&mut p, Input::AudioEnded));
            assert!(
                !out.iter()
                    .any(|e| matches!(e, Effect::FetchContinuation(_)))
            );
            assert_eq!(
                p.status() == &Status::Idle,
                repeat == RepeatMode::Off,
                "{list_end:?} {repeat:?}"
            );
        }
    }
}

#[test]
fn episode_resume_waits_for_the_end_and_uses_the_preloaded_stream_at_its_bookmark() {
    let mut p = bookmarked_episode();
    run(
        &mut p,
        Input::SetPrefs(PlaybackPrefs {
            crossfade: Some(secs(5)),
            fade_on_skip: true,
            ..prefs(true, true)
        }),
    );
    run(
        &mut p,
        play(vec![track("music"), typed("a", VideoType::Episode)]),
    );
    run(&mut p, ok("music"));
    run(&mut p, Input::AudioStarted);
    run(&mut p, ok("a"));
    run(&mut p, tick(secs(199), t0()));
    assert_eq!(current(&p).as_deref(), Some("music"));
    let loaded = run(&mut p, Input::AudioEnded);
    assert!(loaded.contains(&load_at("a", secs(42))));
}

#[test]
fn play_tracks_resolves_then_loads() {
    let mut p = Player::new(prefs(true, true));
    let fx = run(&mut p, play(tracks(&["a", "b"])));
    assert_eq!(fx, [Effect::Resolve(id("a"))]);
    assert_eq!(p.status(), &Status::Loading);

    let fx = run(&mut p, ok("a"));
    assert_eq!(fx, [load_at("a", Duration::ZERO), Effect::Play]);

    // The next track is resolved as soon as this one is audible.
    let fx = run(&mut p, Input::AudioStarted);
    assert_eq!(
        fx,
        [Effect::TrackStarted(track("a")), Effect::Resolve(id("b"))]
    );
    assert_eq!(p.status(), &Status::Playing);
}

#[test]
fn next_on_the_last_station_neither_reloads_nor_pauses_it() {
    use featherplay_core::live::LiveState;
    for mode in [RepeatMode::Off, RepeatMode::All, RepeatMode::One] {
        let mut p = Player::new(prefs(true, false));
        run(&mut p, Input::SetRepeat(mode));
        run(&mut p, play(vec![typed("station", VideoType::Live)]));
        run(&mut p, Input::AudioStarted);
        assert!(!p.can_next());
        assert!(!p.can_previous());
        assert!(p.handle(Input::Previous).is_empty());
        assert!(p.handle(Input::Next).is_empty());
        assert_eq!(p.live(), Some(LiveState::Live));
        run(&mut p, Input::Toggle);
        assert!(p.handle(Input::Next).is_empty());
        assert_eq!(p.live(), Some(LiveState::Paused));
        assert_eq!(p.repeat(), mode);
        assert_ne!(mode.for_playback(true), RepeatMode::One);
        assert_ne!(mode.next_for(true), RepeatMode::One);
        assert_eq!(mode.for_playback(false), mode);
    }
}

#[test]
fn failed_autoplay_keeps_the_station_and_resumes_at_the_live_edge() {
    use featherplay_core::live::LiveState;
    let mut p = Player::new(PlaybackPrefs {
        list_end: featherplay_core::model::ListEnd::Autoplay,
        ..prefs(true, false)
    });
    run(
        &mut p,
        play(vec![typed("station", VideoType::Live), disliked("skip")]),
    );
    run(&mut p, Input::AudioStarted);
    run(&mut p, Input::PauseAtEnd(true));
    assert!(run(&mut p, Input::Next).contains(&Effect::FetchContinuation(id("skip"))));
    assert_eq!(p.live(), Some(LiveState::Paused));
    run(&mut p, Input::AudioEnded);
    assert!(p.wants_play());
    run(&mut p, Input::ContinuationLoaded(id("skip"), vec![]));
    assert_eq!(current(&p).as_deref(), Some("station"));
    assert_eq!(p.live(), Some(LiveState::Paused));
    assert_eq!(p.status(), &Status::Paused);
    assert!(p.pauses_at_end());
    assert!(run(&mut p, Input::SeekTo(secs(11))).is_empty());
    assert!(run(&mut p, Input::Toggle).contains(&Effect::StartLive(id("station"))));
}

#[test]
fn autoplay_after_a_station_respects_a_pause_while_waiting() {
    for pause in [false, true] {
        let mut p = Player::new(PlaybackPrefs {
            list_end: featherplay_core::model::ListEnd::Autoplay,
            ..prefs(true, false)
        });
        run(
            &mut p,
            play(vec![typed("station", VideoType::Live), disliked("skip")]),
        );
        run(&mut p, Input::Next);
        if pause {
            run(&mut p, Input::Toggle);
        }
        run(
            &mut p,
            Input::ContinuationLoaded(id("skip"), tracks(&["new"])),
        );
        assert_eq!(p.wants_play(), !pause);
        if pause {
            assert_eq!(p.live(), Some(featherplay_core::live::LiveState::Paused));
        } else {
            assert_eq!(p.live(), None);
            assert_eq!(current(&p).as_deref(), Some("new"));
        }
    }
}

#[test]
fn live_has_no_song_clock_preload_fade_or_saved_entry_and_next_restores_them() {
    use featherplay_core::live::LiveState;
    let mut p = Player::new(PlaybackPrefs {
        crossfade: Some(secs(5)),
        fade_on_skip: true,
        scrobble_other_media: true,
        ..prefs(true, false)
    });
    let mut station = typed("station", VideoType::Live);
    station.duration = None;
    run(
        &mut p,
        play(vec![track("a"), station, track("b"), track("c")]),
    );
    run(&mut p, ok("a"));
    assert_eq!(
        run(&mut p, Input::AudioStarted),
        [Effect::TrackStarted(track("a"))]
    );
    assert!(p.ahead(3).is_empty());
    assert!(!p.wants_resolve(&id("station")));
    let open = Effect::StartLive(id("station"));
    assert_eq!(
        run(&mut p, Input::Next),
        [Effect::Pause, open.clone(), Effect::Play]
    );
    assert_eq!(p.live(), Some(LiveState::Connecting));
    assert_eq!(run(&mut p, Input::Toggle), [Effect::Pause]);
    run(&mut p, Input::AudioStarted);
    assert_eq!(p.live(), Some(LiveState::Paused));
    assert_eq!(run(&mut p, Input::Toggle), [open.clone(), Effect::Play]);
    assert!(run(&mut p, Input::AudioStarted).is_empty());
    assert_eq!(p.live(), Some(LiveState::Live));
    assert!(run(&mut p, Input::StreamExpired).is_empty());
    assert!(run(&mut p, Input::SeekTo(secs(42))).is_empty());
    for i in 0..200 {
        let fx = run(&mut p, tick(secs(i), t0() + secs(i)));
        assert!(fx.iter().all(|e| *e == Effect::PersistSession));
    }
    assert_eq!(p.position(), Duration::ZERO);
    let saved = p.session();
    assert_eq!(*saved.queue, tracks(&["a", "b", "c"]));
    assert_eq!(saved.index, 1);
    assert_eq!(
        run(&mut p, Input::Live(LiveState::Offline)),
        [Effect::Pause]
    );
    assert_eq!(run(&mut p, Input::Toggle), [open, Effect::Play]);
    run(&mut p, Input::AudioStarted);
    assert_eq!(run(&mut p, Input::AudioEnded), [Effect::Pause]);
    assert_eq!(p.live(), Some(LiveState::Ended));
    assert!(run(&mut p, Input::Toggle).is_empty());
    assert_eq!(run(&mut p, Input::Next), [Effect::Resolve(id("b"))]);
    assert_eq!(p.live(), None);
    run(&mut p, ok("b"));
    assert!(run(&mut p, Input::AudioStarted).contains(&Effect::Resolve(id("c"))));
    assert_eq!(
        run(&mut p, Input::SeekTo(secs(17))),
        [Effect::Seek(secs(17))]
    );
    assert_eq!(p.session_position().index, 1);
}

#[test]
fn a_finished_broadcast_consumes_pause_at_end_while_pause_and_reconnect_keep_it() {
    use featherplay_core::live::LiveState;
    let live = || {
        let mut t = typed("station", VideoType::Live);
        t.duration = None;
        t
    };

    // Pause, reconnect and transient offline keep PauseAtEnd armed.
    let mut p = Player::new(prefs(true, false));
    run(&mut p, play(vec![live(), track("b"), track("c")]));
    run(&mut p, Input::AudioStarted);
    run(&mut p, Input::PauseAtEnd(true));
    run(&mut p, Input::Live(LiveState::Reconnecting));
    assert!(p.pauses_at_end());
    run(&mut p, Input::Live(LiveState::Live));
    assert!(p.pauses_at_end());
    run(&mut p, Input::Toggle);
    assert_eq!(p.live(), Some(LiveState::Paused));
    assert!(p.pauses_at_end());
    run(&mut p, Input::Toggle);
    run(&mut p, Input::AudioStarted);
    run(&mut p, Input::Live(LiveState::Offline));
    assert!(p.pauses_at_end());
    run(&mut p, Input::Toggle);
    run(&mut p, Input::AudioStarted);

    // Natural broadcast end consumes PauseAtEnd and keeps the station selected.
    assert_eq!(run(&mut p, Input::AudioEnded), [Effect::Pause]);
    assert_eq!(current(&p).as_deref(), Some("station"));
    assert_eq!(p.live(), Some(LiveState::Ended));
    assert_eq!(p.status(), &Status::Paused);
    assert!(!p.pauses_at_end());

    // Moving on to B must not stop again at B's end.
    assert_eq!(run(&mut p, Input::Next), [Effect::Resolve(id("b"))]);
    run(&mut p, ok("b"));
    run(&mut p, Input::AudioStarted);
    run(&mut p, ok("c"));
    assert_eq!(
        run(&mut p, Input::AudioEnded),
        [
            Effect::Load {
                id: id("c"),
                start: Duration::ZERO,
            },
            Effect::Play,
        ]
    );
    assert_eq!(current(&p).as_deref(), Some("c"));
    assert_eq!(p.status(), &Status::Loading);

    // A broadcast already over before audio starts also consumes PauseAtEnd.
    let mut p = Player::new(prefs(true, false));
    run(&mut p, play(vec![live(), track("b")]));
    run(&mut p, Input::PauseAtEnd(true));
    assert_eq!(
        run(&mut p, Input::Live(LiveState::NoLongerLive)),
        [Effect::Pause]
    );
    assert_eq!(current(&p).as_deref(), Some("station"));
    assert_eq!(p.live(), Some(LiveState::NoLongerLive));
    assert!(!p.pauses_at_end());
}

#[test]
fn a_live_station_with_a_preloaded_songs_id_cannot_fade_or_join_early() {
    use featherplay_core::model::{AlbumId, AlbumRef};
    let album = |name: &str| AlbumRef {
        id: AlbumId(name.into()),
        title: name.into(),
    };
    let live = |name: &str, alb: Option<&str>| {
        let mut t = typed(name, VideoType::Live);
        t.duration = None;
        t.album = alb.map(album);
        t
    };

    // Crossfade: preloading finite B then inserting Live B next must drop the
    // stale preload instead of cutting off A early into StartLive(B).
    let mut p = Player::new(PlaybackPrefs {
        crossfade: Some(secs(8)),
        ..prefs(true, false)
    });
    run(&mut p, play(vec![track("a"), track("b")]));
    run(&mut p, ok("a"));
    run(&mut p, Input::AudioStarted);
    assert!(run(&mut p, ok("b")).contains(&Effect::Preload(id("b"))));
    run(&mut p, Input::PlayNext(live("b", None)));
    let fx = run(&mut p, tick(secs(192), t0() + secs(192)));
    assert!(
        !fx.iter().any(|e| matches!(e, Effect::StartLive(_))),
        "unexpected early live switch: {fx:?}"
    );
    assert_eq!(current(&p).as_deref(), Some("a"));
    assert_eq!(p.live(), None);

    // Gapless join: same album with a preloaded finite B replaced by Live B next
    // must not offer a join, and a late AudioJoined falls back to normal end.
    let mut a = track("a");
    a.album = Some(album("Shared"));
    let mut b = track("b");
    b.album = Some(album("Shared"));
    let mut p = Player::new(prefs(true, false));
    run(&mut p, play(vec![a, b]));
    run(&mut p, ok("a"));
    run(&mut p, Input::AudioStarted);
    assert!(run(&mut p, ok("b")).contains(&Effect::Preload(id("b"))));
    run(&mut p, Input::PlayNext(live("b", Some("Shared"))));
    let fx = run(&mut p, tick(secs(195), t0() + secs(195)));
    assert!(
        !fx.iter().any(|e| matches!(e, Effect::JoinNext(Some(_)))),
        "unexpected gapless join into live station: {fx:?}"
    );
    let fx = run(&mut p, Input::AudioJoined);
    assert!(!fx.iter().any(|e| matches!(e, Effect::Joined(_))));
    assert!(fx.contains(&Effect::StartLive(id("b"))));
}

#[test]
fn a_saved_shuffle_and_its_picks_skip_all_stations_after_an_edit() {
    let mut p = Player::new(prefs(true, false));
    let live = typed("x", VideoType::Live);
    run(&mut p, play(vec![track("a"), live.clone(), track("b")]));
    assert_eq!(p.session().queue.len(), 2);
    run(&mut p, Input::PlayNext(live));
    run(&mut p, Input::PlayNext(track("picked")));
    run(&mut p, Input::SetShuffle(true));
    let saved = p.session();
    assert_eq!(saved.picked.len(), 1);
    assert_eq!(saved.picked, saved.promised);
    assert_eq!(saved.queue[saved.picked[0]].id, id("picked"));
    let order: Vec<_> = saved.queued.iter().map(|&i| &saved.queue[i].id.0).collect();
    assert_eq!(order, ["a", "picked", "b"]);
}

#[test]
fn preload_once_when_the_track_starts() {
    let mut p = Player::new(prefs(true, true));
    run(&mut p, play(tracks(&["a", "b", "c"])));
    run(&mut p, ok("a"));
    let fx = run(&mut p, Input::AudioStarted);
    assert!(fx.contains(&Effect::Resolve(id("b"))));
    let fx = run(&mut p, ok("b"));
    assert_eq!(fx, [Effect::Preload(id("b"))]);

    // Once per track: ticks up to the end don't resolve it again.
    for i in 0..200 {
        let fx = run(&mut p, tick(secs(i), t0() + secs(i)));
        assert!(!fx.iter().any(|e| matches!(e, Effect::Resolve(_))));
    }

    // The preloaded stream is loaded at once when the track ends, without a second resolve,
    // after the song's listen.
    let mut fx = run(&mut p, Input::AudioEnded);
    assert!(matches!(fx.remove(0), Effect::Listened(l) if l.left_by == LeftBy::Ended));
    assert_eq!(fx, [load_at("b", Duration::ZERO), Effect::Play]);
    // And "c" as soon as "b" starts.
    assert!(run(&mut p, Input::AudioStarted).contains(&Effect::Resolve(id("c"))));
}

#[test]
fn a_rate_limit_just_before_the_next_song_waits_for_play() {
    for (age, pause) in [(0, false), (0, true), (5, false)] {
        let mut p = playing(&["a", "b"]);
        // A fast reply can arrive before the first clock tick.
        run(&mut p, failed("b", FailKind::RateLimited));
        assert_eq!(p.status(), &Status::Playing);
        if age > 0 {
            run(&mut p, tick(Duration::ZERO, t0()));
            run(&mut p, tick(secs(age), t0() + secs(age)));
        }
        run(&mut p, Input::PauseAtEnd(pause));
        let fx = run(&mut p, Input::AudioEnded);
        assert_eq!(current(&p).as_deref(), Some("b"));
        if age > 0 {
            assert_eq!(resolves(&fx), ["b"]);
            continue;
        }
        assert!(resolves(&fx).is_empty());
        if pause {
            assert_eq!(p.status(), &Status::Paused);
            assert!(stop_of(&fx).is_none());
        } else {
            assert_eq!(stop_of(&fx).map(|s| s.cause), Some(StopCause::RateLimited));
        }
        assert_eq!(resolves(&run(&mut p, Input::Toggle)), ["b"]);
    }
}

#[test]
fn undo_does_not_repeat_a_recently_refused_lookup() {
    let mut p = playing(&["a", "b"]);
    run(&mut p, failed("b", FailKind::RateLimited));
    assert_eq!(resolves(&run(&mut p, Input::PlayNext(track("x")))), ["x"]);
    run(&mut p, failed("x", FailKind::RateLimited));
    let undo = run(&mut p, Input::UndoUpcoming);
    assert_eq!(upcoming(&p), ["b"]);
    assert!(resolves(&undo).is_empty(), "{undo:?}");
    let end = run(&mut p, Input::AudioEnded);
    assert!(resolves(&end).is_empty());
    assert_eq!(stop_of(&end).unwrap().cause, StopCause::RateLimited);
    assert_eq!(resolves(&run(&mut p, Input::Toggle)), ["b"]);
}

#[test]
fn preload_near_expiry_is_resolved_again() {
    let mut p = playing(&["a", "b"]);
    // "b" was preloaded at the start of "a" with a URL that's expiring by its turn.
    run(&mut p, ok_until("b", t0() + secs(60)));
    run(&mut p, tick(secs(40), t0() + secs(40)));
    assert_eq!(
        run(&mut p, Input::Next),
        [Effect::Pause, Effect::Resolve(id("b"))]
    );
}

fn waiting_for_episode(timer: bool) -> (Player, Input) {
    let mut p = bookmarked_episode();
    run(&mut p, episode());
    run(&mut p, ok("a"));
    run(&mut p, Input::AudioStarted);
    run(&mut p, tick(secs(199), t0()));
    let last = p.queue().current_id().unwrap();
    let page = |reading| Input::ShowPage { last, reading };
    run(&mut p, page(true));
    run(&mut p, Input::PauseAtEnd(timer));
    run(&mut p, Input::AudioEnded);
    assert!(p.episode_progress().played(&id("a")));
    assert_eq!(p.session_position().position_ms, 0, "quit while waiting");
    let expected = if timer {
        Status::Paused
    } else {
        Status::Loading
    };
    assert_eq!(p.status(), &expected);
    (p, page(false))
}

#[test]
fn the_next_show_page_can_arrive_after_the_episode_ends() {
    for (timer, pause) in [(false, false), (true, false), (false, true)] {
        let (mut p, done) = waiting_for_episode(timer);
        if pause {
            run(&mut p, Input::Toggle);
        }
        assert_eq!(p.show_need(), featherplay_core::player::ShowNeed::Continue);
        let next = run(
            &mut p,
            Input::ExtendList {
                tracks: vec![typed("b", VideoType::Episode)],
                mix: false,
            },
        );
        assert_eq!(resolves(&next), ["b"], "{:?}", p.status());
        assert!(run(&mut p, done).is_empty());
        assert_eq!(current(&p).as_deref(), Some("b"));
        let loaded = run(&mut p, ok("b"));
        assert_eq!(loaded.contains(&Effect::Play), !(timer || pause));
        if timer || pause {
            assert_eq!(p.status(), &Status::Paused);
            assert!(run(&mut p, Input::Toggle).contains(&Effect::Play));
        }
    }
}

#[test]
fn a_refused_last_episode_does_not_strand_the_next_page() {
    let episode = |name| typed(name, VideoType::Episode);
    let refused = Input::SetRefused(id("b"), true);
    for ending in [
        vec![refused.clone(), Input::AudioEnded],
        vec![Input::AudioEnded, err("b")],
        vec![Input::AudioEnded, refused, failed("b", FailKind::Refused)],
    ] {
        for success in [true, false] {
            let mut p = Player::new(prefs(true, true));
            run(&mut p, play(vec![episode("a"), episode("b")]));
            run(&mut p, ok("a"));
            assert_eq!(resolves(&run(&mut p, Input::AudioStarted)), ["b"]);
            let last = *p.queue().entry_ids().last().unwrap();
            let page = |reading| Input::ShowPage { last, reading };
            run(&mut p, page(true));
            for input in &ending {
                let effects = run(&mut p, input.clone());
                assert!(stop_of(&effects).is_none(), "{ending:?}: {effects:?}");
            }
            assert_eq!(p.status(), &Status::Loading, "{ending:?}");
            if success {
                run(
                    &mut p,
                    Input::ExtendList {
                        tracks: vec![episode("c")],
                        mix: false,
                    },
                );
            }
            run(&mut p, page(false));
            if success {
                assert!(run(&mut p, ok("c")).contains(&Effect::Play), "{ending:?}");
            } else {
                assert_eq!(p.status(), &Status::Idle, "{ending:?}");
            }
        }
    }
}

#[test]
fn a_show_read_ends_on_failure_or_when_the_listener_takes_over() {
    let (mut p, done) = waiting_for_episode(false);
    assert!(run(&mut p, done).contains(&Effect::Pause));
    assert_eq!(p.status(), &Status::Idle);

    for edit in [Input::CancelLoad, Input::Empty, Input::PlayNext(track("x"))] {
        let (mut p, done) = waiting_for_episode(false);
        run(&mut p, edit.clone());
        assert!(run(&mut p, done).is_empty(), "{edit:?}");
        match edit {
            Input::CancelLoad => assert_eq!(p.status(), &Status::Paused),
            Input::Empty => assert_eq!(current(&p), None),
            _ => {
                assert_eq!(current(&p).as_deref(), Some("x"));
                assert!(run(&mut p, ok("x")).contains(&Effect::Play));
            }
        }
    }
}

#[test]
fn repeat_all_waits_for_a_loading_show_page_before_wrapping() {
    use featherplay_core::player::ShowNeed;

    let episode = |name| typed(name, VideoType::Episode);
    // B can be there at Play or arrive on a later page. The wait still
    // belongs to the entry that was last when the first read started.
    let page = |last, reading| Input::ShowPage { last, reading };
    let extend = |track| Input::ExtendList {
        tracks: vec![track],
        mix: false,
    };
    for repeat in [RepeatMode::Off, RepeatMode::All] {
        for (appended, reason, ended) in [
            (false, "refused", false),
            (false, "refused", true),
            (false, "late", false),
            (true, "refused", false),
            (true, "refused", true),
            (true, "late", false),
            (true, "disliked", false),
            (true, "disliked", true),
        ] {
            let mut p = Player::new(prefs(true, true));
            let tracks = if appended {
                vec![episode("a")]
            } else {
                vec![episode("a"), episode("b")]
            };
            run(&mut p, play(tracks));
            run(&mut p, Input::SetRepeat(repeat));
            run(&mut p, ok("a"));
            run(&mut p, Input::AudioStarted);
            let mut last = *p.queue().entry_ids().last().unwrap();
            run(&mut p, page(last, true));
            if !appended {
                assert_eq!(p.show_need(), ShowNeed::Prefetch);
            }
            if reason == "refused" {
                run(&mut p, Input::SetRefused(id("b"), true));
            }
            if ended {
                run(&mut p, Input::AudioEnded);
            }
            if appended {
                let mut b = episode("b");
                if reason == "disliked" {
                    b.like = LikeStatus::Dislike;
                }
                run(&mut p, extend(b));
            }
            if reason == "late" {
                assert_eq!(p.show_need(), ShowNeed::Prefetch);
                run(&mut p, page(last, false));
                run(&mut p, Input::SetRefused(id("b"), true));
                last = *p.queue().entry_ids().last().unwrap();
                run(&mut p, page(last, true));
            }
            assert_eq!(
                p.show_need(),
                ShowNeed::Continue,
                "{repeat:?} {reason} ended={ended}"
            );
            if !ended {
                run(&mut p, Input::AudioEnded);
            }
            assert_eq!(p.status(), &Status::Loading);
            assert!(p.wants_play());
            assert_eq!(current(&p).as_deref(), Some("a"));
            run(&mut p, extend(episode("c")));
            run(&mut p, page(last, false));
            assert_eq!(current(&p).as_deref(), Some("c"));
            assert!(run(&mut p, ok("c")).contains(&Effect::Play));
        }
    }

    for arrives in [true, false] {
        let mut p = Player::new(prefs(true, true));
        run(&mut p, play(vec![episode("a"), episode("b")]));
        run(&mut p, Input::SetRepeat(RepeatMode::All));
        run(&mut p, ok("a"));
        run(&mut p, Input::AudioStarted);
        let last = *p.queue().entry_ids().last().unwrap();
        let page = |reading| Input::ShowPage { last, reading };
        run(&mut p, page(true));

        let next = run(&mut p, Input::AudioEnded);
        assert_eq!(current(&p).as_deref(), Some("b"), "{next:?}");
        run(&mut p, ok("b"));
        run(&mut p, Input::AudioStarted);

        let ended = run(&mut p, Input::AudioEnded);
        assert_eq!(
            current(&p).as_deref(),
            Some("b"),
            "wrapped early: {ended:?}"
        );
        assert_eq!(p.status(), &Status::Loading, "{ended:?}");
        assert!(
            !ended
                .iter()
                .any(|e| matches!(e, Effect::Load { .. } | Effect::Resolve(_))),
            "wrapped before the show page settled: {ended:?}"
        );

        if arrives {
            let more = run(
                &mut p,
                Input::ExtendList {
                    tracks: vec![episode("c")],
                    mix: false,
                },
            );
            assert_eq!(current(&p).as_deref(), Some("c"));
            assert_eq!(resolves(&more), ["c"]);
            assert!(run(&mut p, page(false)).is_empty());
            assert!(run(&mut p, ok("c")).contains(&Effect::Play));
        } else {
            let wrapped = run(&mut p, page(false));
            assert_eq!(current(&p).as_deref(), Some("a"), "{wrapped:?}");
            assert!(
                wrapped
                    .iter()
                    .any(|e| matches!(e, Effect::Load { id: tid, .. } if *tid == id("a")))
                    || resolves(&wrapped) == ["a"],
                "did not wrap once no page came: {wrapped:?}"
            );
        }
    }

    let (mut p, done) = waiting_for_episode(false);
    let toggled = run(&mut p, Input::SetRepeat(RepeatMode::All));
    assert_eq!(p.status(), &Status::Loading, "{toggled:?}");
    assert!(
        !toggled
            .iter()
            .any(|e| matches!(e, Effect::Load { .. } | Effect::Resolve(_))),
        "wrapped while still waiting: {toggled:?}"
    );
    let wrapped = run(&mut p, done);
    assert_eq!(current(&p).as_deref(), Some("a"), "{wrapped:?}");
    assert!(wrapped.contains(&Effect::Play));
}

#[test]
fn a_show_page_wait_arriving_just_after_audio_ended_still_continues() {
    let episode = |name| typed(name, VideoType::Episode);
    let page = |last, reading| Input::ShowPage { last, reading };
    let extend = |track| Input::ExtendList {
        tracks: vec![track],
        mix: false,
    };

    // Sixth look: play A alone, append playable B, close the first wait,
    // mark B refused, then let AudioEnded arrive just before ShowPage(B, true).
    for succeeds in [true, false] {
        let mut p = Player::new(prefs(true, true));
        run(&mut p, play(vec![episode("a")]));
        run(&mut p, ok("a"));
        run(&mut p, Input::AudioStarted);
        let first_tail = *p.queue().entry_ids().last().unwrap();
        run(&mut p, page(first_tail, true));
        run(&mut p, extend(episode("b")));
        run(&mut p, page(first_tail, false));
        run(&mut p, Input::SetRefused(id("b"), true));
        let second_tail = *p.queue().entry_ids().last().unwrap();

        run(&mut p, Input::AudioEnded);
        run(&mut p, page(second_tail, true));
        assert_eq!(p.status(), &Status::Loading);
        assert!(p.wants_play());
        if succeeds {
            let next = run(&mut p, extend(episode("c")));
            assert_eq!(resolves(&next), ["c"]);
            assert_eq!(current(&p).as_deref(), Some("c"));
            assert!(run(&mut p, page(second_tail, false)).is_empty());
            assert!(run(&mut p, ok("c")).contains(&Effect::Play));
        } else {
            let done = run(&mut p, page(second_tail, false));
            assert!(done.contains(&Effect::Pause));
            assert_eq!(p.status(), &Status::Idle);
        }
    }

    // Sleep timer or a listener action after ending must not auto-resume.
    for blocker in ["timer", "seek", "edit"] {
        let mut p = Player::new(prefs(true, true));
        run(&mut p, play(vec![episode("a"), episode("b")]));
        run(&mut p, ok("a"));
        run(&mut p, Input::AudioStarted);
        run(&mut p, Input::SetRefused(id("b"), true));
        let tail = *p.queue().entry_ids().last().unwrap();
        if blocker == "timer" {
            run(&mut p, Input::PauseAtEnd(true));
        }
        run(&mut p, Input::AudioEnded);
        match blocker {
            "seek" => {
                run(&mut p, Input::SeekTo(secs(10)));
            }
            "edit" => {
                run(&mut p, Input::SetRepeat(RepeatMode::One));
            }
            _ => {}
        }
        run(&mut p, page(tail, true));
        assert_ne!(p.status(), &Status::Loading, "{blocker}");
        run(&mut p, extend(episode("c")));
        run(&mut p, page(tail, false));
        assert_eq!(current(&p).as_deref(), Some("a"), "{blocker}");
    }
}

#[test]
fn radio_fetches_continuation() {
    let mut p = Player::new(prefs(true, true));
    let fx = run(&mut p, radio(tracks(&["a", "b", "c"])));
    assert_eq!(
        fx,
        [Effect::Resolve(id("a")), Effect::FetchContinuation(id("c"))]
    );
    run(&mut p, ok("a"));
    run(&mut p, Input::AudioStarted);

    // Still waiting for the continuation: moving on doesn't ask again.
    let fx = run(&mut p, Input::Next);
    assert!(!fx.iter().any(|e| matches!(e, Effect::FetchContinuation(_))));

    run(
        &mut p,
        Input::ContinuationLoaded(id("c"), tracks(&["d", "e", "f", "g", "h", "i"])),
    );
    assert_eq!(upcoming(&p), ["c", "d", "e", "f", "g", "h", "i"]);

    // Five left again after two more tracks: the next batch follows the new last track.
    run(&mut p, Input::Next);
    let fx = run(&mut p, Input::Next);
    assert_eq!(
        fx.iter()
            .filter(|e| matches!(e, Effect::FetchContinuation(_)))
            .collect::<Vec<_>>(),
        [&Effect::FetchContinuation(id("i"))]
    );
}

#[test]
fn enqueue_goes_before_radio_autoplay_tracks() {
    let mut p = Player::new(prefs(true, true));
    run(&mut p, radio(tracks(&["a", "b", "c"])));
    run(
        &mut p,
        Input::ContinuationLoaded(id("c"), tracks(&["d", "e"])),
    );

    run(&mut p, Input::Enqueue(tracks(&["x", "y"])));

    assert_eq!(upcoming(&p), ["b", "c", "x", "y", "d", "e"]);
    assert_eq!(p.queue().autoplay_start(), Some(4));
}

fn song_version() -> Track {
    Track {
        title: "Song s".into(),
        thumbnail: Some("square".into()),
        ..track("s")
    }
}

/// Music video "v" whose song version is "s".
fn video_with_song() -> Track {
    let mut video = typed("v", VideoType::MusicVideo);
    video.counterpart = Some(Box::new(song_version()));
    video
}

fn found_song_version() -> Input {
    Input::SongVersion {
        video: id("v"),
        song: song_version(),
    }
}

/// What plays is the song, so what's resolved, shown and scrobbled is the song's; the entry
/// keeps the video, for the list it was started from. With videos preferred, the video.
#[test]
fn a_music_video_with_a_song_version_is_queued_as_the_song() {
    let play_video = |p: &mut Player| run(p, play(vec![video_with_song()]));

    let mut p = Player::new(prefs(true, true));
    assert_eq!(play_video(&mut p), [Effect::Resolve(id("s"))]);
    let current = p.queue().current().unwrap();
    assert_eq!(current.id, id("s"));
    assert_eq!(current.title, "Song s");
    assert_eq!(current.video_type, VideoType::Song);
    assert_eq!(current.video_version(), Some(&id("v")));

    let mut p = Player::new(prefs(false, true));
    assert_eq!(
        play_video(&mut p),
        [Effect::Resolve(id("v"))],
        "videos preferred"
    );
    let mut p = Player::new(prefs(false, true));
    run(&mut p, Input::Enqueue(vec![video_with_song()]));
    assert_eq!(p.queue().current().unwrap().id, id("v"), "videos preferred");
}

/// A song version found once the video is already playing: the entries to come play the
/// song; the current one plays on as it started, never switching mid-song.
#[test]
fn a_song_version_found_later_changes_only_the_entries_to_come() {
    let video = typed("v", VideoType::MusicVideo);
    let mut p = Player::new(prefs(true, true));
    run(&mut p, play(vec![video.clone(), track("x"), video]));
    run(&mut p, ok("v"));
    run(&mut p, Input::AudioStarted);
    let fx = p.handle(found_song_version());
    assert!(fx.contains(&Effect::StateChanged), "{fx:?}");
    assert_eq!(p.queue().current().unwrap().id, id("v"));
    assert_eq!(upcoming(&p), ["x", "s"]);
    assert_eq!(p.queue().upcoming()[1].video_version(), Some(&id("v")));
}

/// A song version found while the clicked video is still resolving (nothing has played yet):
/// switches to the song before playback starts and resolves it instead.
#[test]
fn a_song_version_found_while_resolving_switches_before_playback() {
    let video = typed("v", VideoType::MusicVideo);
    let mut p = Player::new(prefs(true, true));
    run(&mut p, play(vec![video]));
    let fx = p.handle(found_song_version());
    assert!(fx.contains(&Effect::Resolve(id("s"))), "{fx:?}");
    assert!(fx.contains(&Effect::StateChanged), "{fx:?}");
    assert_eq!(p.queue().current().unwrap().id, id("s"));
    assert_eq!(p.queue().current().unwrap().video_version(), Some(&id("v")));
}

/// Pausing while waiting for a song version still switches to the song when it lands, resolves
/// it, and stays paused until the user resumes.
#[test]
fn a_song_version_found_while_paused_during_initial_resolve_stays_paused() {
    let video = typed("v", VideoType::MusicVideo);
    let mut p = Player::new(prefs(true, true));
    run(&mut p, play(vec![video]));
    run(&mut p, Input::Toggle);
    assert_eq!(p.status(), &Status::Paused);
    assert_eq!(p.resolving(), Some(&id("v")));
    assert!(p.can_switch_current(&id("v")));

    let fx = p.handle(found_song_version());
    assert!(fx.contains(&Effect::Resolve(id("s"))), "{fx:?}");
    assert_eq!(p.queue().current().unwrap().id, id("s"));
    assert_eq!(p.status(), &Status::Paused);
    assert_eq!(p.resolving(), Some(&id("s")));

    // Resolving the song while paused loads it paused; resuming plays it.
    let fx = run(&mut p, ok("s"));
    assert!(fx.contains(&load_at("s", Duration::ZERO)));
    assert!(!fx.contains(&Effect::Play));
    assert_eq!(p.status(), &Status::Paused);

    let fx = run(&mut p, Input::Toggle);
    assert!(fx.contains(&Effect::Play), "{fx:?}");
    assert_eq!(p.status(), &Status::Loading);
}

/// Stream expiry re-enters `Phase::Resolving` mid-song: once a track has been announced or
/// played, a late `SongVersion` must never swap out the current track (which is already being
/// scrobbled and heard).
#[test]
fn stream_expiry_mid_song_never_switches_to_a_late_song_version() {
    // Expiry can hit just after AudioStarted, before the first tick, or partway through.
    for (stage, ticks) in [("announced", &[][..]), ("playing", &[0, 40][..])] {
        let mut p = Player::new(prefs(true, true));
        run(&mut p, play(vec![typed("v", VideoType::MusicVideo)]));
        run(&mut p, ok("v"));
        run(&mut p, Input::AudioStarted);
        for &s in ticks {
            run(&mut p, tick(secs(s), t0() + secs(s)));
        }
        run(&mut p, Input::StreamExpired);
        assert_eq!(p.resolving(), Some(&id("v")), "{stage}");
        assert!(
            !p.can_switch_current(&id("v")),
            "{stage} track must not switch on re-resolve"
        );
        let fx = p.handle(found_song_version());
        assert!(!fx.contains(&Effect::Resolve(id("s"))), "{stage}: {fx:?}");
        assert_eq!(p.queue().current().unwrap().id, id("v"), "{stage}");
    }
}

/// The video plays (its song version wasn't ready), and its radio starts with the video
/// again, as its song: that's the same recording, not the next song.
#[test]
fn a_continuation_does_not_repeat_the_video_playing_as_its_song() {
    let mut p = Player::new(prefs(true, true));
    run(&mut p, radio(vec![typed("v", VideoType::MusicVideo)]));
    run(
        &mut p,
        Input::ContinuationLoaded(id("v"), vec![video_with_song(), track("a")]),
    );
    assert_eq!(upcoming(&p), ["a"]);
}

/// The setting turned off: the entries to come play as the videos again; turned on, as
/// the songs.
#[test]
fn turning_song_versions_off_and_on_swaps_the_entries_to_come() {
    let mut p = Player::new(prefs(true, true));
    run(&mut p, play(vec![track("a"), video_with_song()]));
    assert_eq!(p.queue().upcoming()[0].id, id("s"));
    run(&mut p, Input::SetPrefs(prefs(false, true)));
    assert_eq!(p.queue().upcoming()[0].id, id("v"));
    assert_eq!(p.play_id(&p.queue().upcoming()[0]), id("v"));
    run(&mut p, Input::SetPrefs(prefs(true, true)));
    assert_eq!(p.queue().upcoming()[0].id, id("s"));
}

/// Even when the next video's stream started preloading as soon as the current song began,
/// a song version found for it replaces the upcoming entry and replans the preload to the
/// song so the explicit ATV plays instead of the video.
#[test]
fn a_song_version_found_while_next_video_is_preloaded_replaces_it() {
    let mut p = playing(&["a"]);
    run(
        &mut p,
        Input::Enqueue(vec![typed("v", VideoType::MusicVideo)]),
    );
    assert_eq!(p.ahead(1), [id("v")]);
    let fx = p.handle(found_song_version());
    assert_eq!(p.queue().upcoming()[0].id, id("s"));
    assert!(fx.contains(&Effect::Resolve(id("s"))), "{fx:?}");
}

/// A card can start a song without its album. The songs asked for after it begin with that
/// song again, and there it has one. What it is on already stays.
#[test]
fn a_continuation_names_the_album_of_the_song_it_follows() {
    use featherplay_core::model::{AlbumId, AlbumRef};

    let on = |s: &str, album: &str| Track {
        album: Some(AlbumRef {
            id: AlbumId(format!("MPREb_{album}")),
            title: album.into(),
        }),
        ..track(s)
    };
    let mut p = Player::new(prefs(true, true));
    run(&mut p, radio(vec![track("a")]));
    let fx = p.handle(Input::ContinuationLoaded(
        id("a"),
        vec![on("a", "First"), on("b", "Second")],
    ));
    assert_eq!(p.queue().current(), Some(&on("a", "First")));
    assert_eq!(upcoming(&p), ["b"]);
    assert!(fx.contains(&Effect::PersistSession), "{fx:?}");
    run(&mut p, Input::RetryContinuation);
    run(
        &mut p,
        Input::ContinuationLoaded(id("b"), vec![on("a", "Other"), track("c")]),
    );
    assert_eq!(p.queue().current(), Some(&on("a", "First")));
}

/// A radio's continuation comes in as song versions too.
#[test]
fn a_continuation_queues_song_versions() {
    let mut p = Player::new(prefs(true, true));
    run(&mut p, radio(vec![track("a")]));
    run(
        &mut p,
        Input::ContinuationLoaded(id("a"), vec![video_with_song()]),
    );
    assert_eq!(p.queue().upcoming()[0].id, id("s"));
}

#[test]
fn continuation_drops_non_music() {
    let mut p = Player::new(prefs(true, true));
    run(&mut p, radio(tracks(&["a"])));
    run(
        &mut p,
        Input::ContinuationLoaded(
            id("a"),
            vec![
                typed("u", VideoType::UserVideo),
                track("s1"),
                typed("e", VideoType::Episode),
                track("s2"),
            ],
        ),
    );
    assert_eq!(upcoming(&p), ["s1", "s2"]);

    // A user video the user picked plays anyway.
    let mut p = Player::new(prefs(true, true));
    let fx = run(
        &mut p,
        radio(vec![typed("u", VideoType::UserVideo), track("b")]),
    );
    assert_eq!(fx.first(), Some(&Effect::Resolve(id("u"))));
    assert_eq!(p.queue().current().map(|t| t.id.clone()), Some(id("u")));
}

#[test]
fn three_songs_that_are_gone_stop_as_unavailable() {
    let mut p = Player::new(prefs(true, true));
    run(&mut p, play(tracks(&["a", "b", "c", "d"])));
    assert_eq!(run(&mut p, err("a")), [Effect::Resolve(id("b"))]);
    assert_eq!(run(&mut p, err("b")), [Effect::Resolve(id("c"))]);

    let fx = run(&mut p, err("c"));
    assert!(matches!(p.status(), Status::Stopped(_)));
    assert_eq!(stop_of(&fx).map(|s| s.cause), Some(StopCause::Unavailable));
    assert!(!fx.iter().any(|e| matches!(e, Effect::Resolve(_))));
}

#[test]
fn a_broken_resolver_stops_as_broken_with_the_raw_text_for_the_log() {
    let mut p = Player::new(prefs(true, true));
    run(&mut p, play(tracks(&["a", "b", "c", "d"])));
    run(&mut p, failed("a", FailKind::Broken));
    run(&mut p, err("b"));
    let fx = run(&mut p, failed("c", FailKind::Broken));
    let stop = stop_of(&fx).expect("stopped");
    assert_eq!(stop.cause, StopCause::Broken);
    assert!(stop.detail.contains("Broken c"), "{}", stop.detail);
}

/// A person chose to leave B and D early. Only actual back-to-back failures count.
#[test]
fn a_manual_skip_after_first_sound_breaks_the_failure_streak() {
    let mut p = Player::new(prefs(true, true));
    run(&mut p, play(tracks(&["a", "b", "c", "d", "e", "f"])));
    for (broken, heard) in [("a", "b"), ("c", "d")] {
        run(&mut p, err(broken));
        run(&mut p, ok(heard));
        run(&mut p, Input::AudioStarted);
        run(&mut p, tick(secs(3), t0() + secs(3)));
        assert_eq!(p.status(), &Status::Playing);
        run(&mut p, Input::Next);
    }
    let fx = run(&mut p, err("e"));
    assert_eq!(resolves(&fx), ["f"]);
    assert!(stop_of(&fx).is_none());
}

#[test]
fn an_automatic_room_skip_keeps_the_hosts_failure_streak() {
    let mut p = Player::new(prefs(true, true));
    run(&mut p, play(tracks(&["a", "b", "c", "d", "e", "f"])));
    for broken in ["a", "c"] {
        run(&mut p, err(broken));
        run(&mut p, Input::SkipUnplayable);
    }
    let fx = run(&mut p, err("e"));
    assert_eq!(stop_of(&fx).map(|s| s.cause), Some(StopCause::Unavailable));
    assert!(resolves(&fx).is_empty());
}

/// A blocked helper download or a network outage affects the whole queue. Stop on the
/// requested song so Play retries it.
#[test]
fn setup_and_network_failures_stop_and_retry_the_same_song() {
    let blocked = HelperFault::Blocked;
    for (kind, cause) in [
        (FailKind::Setup(blocked), StopCause::Setup(blocked)),
        (FailKind::Network, StopCause::Network),
        (FailKind::RateLimited, StopCause::RateLimited),
    ] {
        let mut p = Player::new(prefs(true, true));
        run(&mut p, play(tracks(&["a", "b", "c"])));
        let fx = run(&mut p, failed("a", kind));
        assert_eq!(stop_of(&fx).map(|s| s.cause), Some(cause), "{kind:?}");
        assert!(resolves(&fx).is_empty(), "{kind:?} skipped ahead: {fx:?}");
        assert_eq!(current(&p).as_deref(), Some("a"), "{kind:?}");
        assert_eq!(resolves(&run(&mut p, Input::Toggle)), ["a"], "{kind:?}");
    }
}

#[test]
fn a_track_that_plays_ends_the_streak() {
    let mut p = Player::new(prefs(true, true));
    run(&mut p, play(tracks(&["a", "b", "c", "d", "e"])));
    run(&mut p, failed("a", FailKind::Broken));
    run(&mut p, ok("b"));
    run(&mut p, Input::AudioStarted);
    run(&mut p, Input::AudioEnded);
    run(&mut p, err("c"));
    run(&mut p, err("d"));
    let fx = run(&mut p, err("e"));
    // The broken one before the song that played doesn't count.
    assert_eq!(stop_of(&fx).map(|s| s.cause), Some(StopCause::Unavailable));
}

#[test]
fn the_last_song_gone_stops_as_unavailable() {
    let mut p = Player::new(prefs(true, true));
    run(&mut p, play(tracks(&["a"])));
    let fx = run(&mut p, err("a"));
    assert_eq!(stop_of(&fx).map(|s| s.cause), Some(StopCause::Unavailable));
}

#[test]
fn expired_url_re_resolves_at_position() {
    let mut p = playing(&["a", "b"]);
    run(&mut p, tick(secs(120), t0()));
    assert_eq!(run(&mut p, Input::Toggle), [Effect::Pause]);
    assert_eq!(p.status(), &Status::Paused);

    // Paused overnight: the URL from the first resolve has expired.
    run(&mut p, tick(secs(120), t0() + 8 * HOUR));
    let fx = run(&mut p, Input::Toggle);
    assert_eq!(fx.first(), Some(&Effect::Resolve(id("a"))));
    assert!(
        !fx.iter()
            .any(|e| matches!(e, Effect::Play | Effect::Load { .. }))
    );

    let fx = run(&mut p, ok_until("a", t0() + 14 * HOUR));
    assert_eq!(fx, [load_at("a", secs(120)), Effect::Play]);
    // Same track, so no second TrackStarted.
    assert_eq!(run(&mut p, Input::AudioStarted), []);
    assert_eq!(p.status(), &Status::Playing);
}

#[test]
fn a_stream_refused_while_paused_waits_for_play() {
    let mut p = playing(&["a", "b"]);
    run(&mut p, tick(secs(28), t0()));
    run(&mut p, Input::Toggle);
    assert!(run(&mut p, Input::StreamExpired).is_empty());
    assert_eq!(p.status(), &Status::Paused);
    assert_eq!(run(&mut p, Input::Toggle), [Effect::Resolve(id("a"))]);
    assert_eq!(run(&mut p, ok("a")), [load_at("a", secs(28)), Effect::Play]);
}

#[test]
fn a_failed_lookup_after_pause_keeps_the_song_and_position() {
    let mut p = playing(&["a", "b"]);
    run(&mut p, tick(secs(28), t0()));
    run(&mut p, Input::StreamExpired);
    run(&mut p, Input::Toggle);
    let fx = run(&mut p, err("a"));
    assert_eq!(current(&p).as_deref(), Some("a"));
    assert_eq!(p.position(), secs(28));
    assert_eq!(stop_of(&fx).map(|s| s.cause), Some(StopCause::Unavailable));
    run(&mut p, Input::Next);
    assert_eq!(current(&p).as_deref(), Some("b"));
}

/// A URL refused partway through the song (2026-12-14: at byte 262144, ~16 s in) is
/// resolved again, and the new one plays on from where the sound stopped, not from 0.
#[test]
fn a_url_refused_midway_resumes_where_the_sound_stopped() {
    let mut p = playing(&["a", "b"]);
    run(&mut p, tick(secs(14), t0()));
    let fx = run(&mut p, Input::StreamExpired);
    assert_eq!(fx.first(), Some(&Effect::Pause));
    assert!(fx.contains(&Effect::Resolve(id("a"))), "{fx:?}");
    // Ticks from the paused engine meanwhile don't move it.
    run(&mut p, tick(secs(15), t0() + secs(5)));
    let fx = run(&mut p, ok_until("a", t0() + 6 * HOUR));
    assert_eq!(fx, [load_at("a", secs(14)), Effect::Play]);
    // Both routes failed. Play should try the same song at the last audible position.
    run(&mut p, Input::StreamExpired);
    let fx = run(&mut p, err("a"));
    assert!(stop_of(&fx).is_some(), "{fx:?}");
    assert_eq!(current(&p).as_deref(), Some("a"));
    run(&mut p, Input::Toggle);
    assert!(run(&mut p, ok("a")).contains(&load_at("a", secs(14))));

    let mut p = playing(&["a", "b"]);
    run(&mut p, tick(secs(14), t0()));
    run(&mut p, Input::FormatRefused);
    assert!(stop_of(&run(&mut p, err("a"))).is_some());
    assert_eq!(current(&p).as_deref(), Some("a"));
}

/// The new stream of a song refused at 14 s is refused too before it sounds (its load
/// seek, or its first request): the engine's voice is still at 0, but the next stream is
/// loaded at 14 s again, not from the start (2026-12-14, a reload at 0.0 s).
#[test]
fn a_reload_refused_before_it_sounds_keeps_its_start() {
    let mut p = playing(&["a", "b"]);
    run(&mut p, tick(secs(14), t0()));
    // Both Premium formats refused. High still has its ordinary retries.
    for _ in 0..2 {
        let fx = run(&mut p, Input::FormatRefused);
        assert!(fx.contains(&Effect::Resolve(id("a"))));
        let fx = run(&mut p, ok_until("a", t0() + 6 * HOUR));
        assert!(fx.contains(&load_at("a", secs(14))));
    }
    run(&mut p, Input::StreamExpired);
    let fx = run(&mut p, ok_until("a", t0() + 6 * HOUR));
    assert!(fx.contains(&load_at("a", secs(14))), "{fx:?}");
    // The engine reads its new voice, which never got there.
    run(&mut p, tick(Duration::ZERO, t0() + secs(1)));
    let fx = run(&mut p, Input::StreamExpired);
    assert!(fx.contains(&Effect::Resolve(id("a"))), "{fx:?}");
    let fx = run(&mut p, ok_until("a", t0() + 6 * HOUR));
    assert!(fx.contains(&load_at("a", secs(14))), "{fx:?}");
    // Once it sounds, the engine's position is the player's again.
    run(&mut p, Input::AudioStarted);
    run(&mut p, tick(secs(15), t0() + secs(2)));
    assert_eq!(p.position(), secs(15));
}

#[test]
fn auth_expired_keeps_current_track() {
    let mut p = playing(&["a", "b"]);
    let fx = run(&mut p, Input::AuthExpired);
    assert_eq!(fx, [Effect::ShowReauth]);
    assert_eq!(p.status(), &Status::Playing);
    assert_eq!(p.queue().current().map(|t| t.id.clone()), Some(id("a")));

    // A second 401 doesn't prompt again.
    assert_eq!(run(&mut p, Input::AuthExpired), []);

    // Signed in again, the next expiry prompts again.
    assert_eq!(run(&mut p, Input::SignedIn), []);
    assert_eq!(run(&mut p, Input::AuthExpired), [Effect::ShowReauth]);
}

#[test]
fn device_lost_pauses() {
    let mut p = playing(&["a", "b"]);
    run(&mut p, tick(secs(42), t0()));
    let fx = run(&mut p, Input::DeviceLost);
    assert_eq!(p.status(), &Status::Paused);
    assert!(!fx.iter().any(|e| matches!(e, Effect::ShowError(_))));
    assert_eq!(p.position(), secs(42));
    assert_eq!(p.queue().current().map(|t| t.id.clone()), Some(id("a")));
}

#[test]
fn restore_is_paused_at_position() {
    let mut p = Player::new(prefs(true, true));
    let fx = run(
        &mut p,
        Input::Restore(Session {
            tuning: None,
            queue: tracks(&["a", "b", "c"]).into(),
            continued: Vec::new(),
            picked: Vec::new(),
            promised: Vec::new(),
            queued: Vec::new(),
            index: 1,
            position_ms: 61_500,
            radio: false,
            shuffle: false,
            repeat: RepeatMode::All,
        }),
    );
    assert!(fx.is_empty(), "restore must not start anything: {fx:?}");
    assert_eq!(p.status(), &Status::Paused);
    assert_eq!(p.position(), Duration::from_millis(61_500));
    assert_eq!(p.queue().current().map(|t| t.id.clone()), Some(id("b")));

    // The session round-trips, history included.
    let s = p.session();
    assert_eq!(s.index, 1);
    assert_eq!(s.queue.len(), 3);
    assert_eq!(s.position_ms, 61_500);
    assert_eq!(s.repeat, RepeatMode::All);

    // Play resolves and loads at the saved position.
    assert_eq!(run(&mut p, Input::Toggle), [Effect::Resolve(id("b"))]);
    assert_eq!(
        run(&mut p, ok("b")),
        [load_at("b", Duration::from_millis(61_500)), Effect::Play]
    );
}

/// A 600 s song (its threshold is 240 s of play time) ticked once a second of wall time:
/// the scrobble fires once, when the time played crosses the threshold, wherever the
/// position has got to.
#[test]
fn scrobbles_once_on_play_time_not_the_position() {
    // (case, speed, seek first, ticks, the position at wall second i, the tick it fires on)
    type Case = (
        &'static str,
        u16,
        Option<Duration>,
        u64,
        fn(u64) -> Duration,
        u64,
    );
    let cases: [Case; 3] = [
        // The 300 s jump is more than the threshold, and doesn't count.
        ("a seek", 100, Some(secs(300)), 300, |i| secs(300 + i), 240),
        // 240 s of the song heard in 120 s.
        ("2x speed", 200, None, 200, |i| secs(2 * i), 120),
        // The engine skipped 30 s of silence at 10 s: the position runs 30 s ahead.
        (
            "skipped silence",
            100,
            None,
            300,
            |i| if i < 10 { secs(i) } else { secs(i + 30) },
            240,
        ),
    ];
    for (case, speed_percent, seek, ticks, position, want) in cases {
        let mut long = track("a");
        long.duration = Some(secs(600));
        let mut p = Player::new(PlaybackPrefs {
            speed_percent,
            ..prefs(true, true)
        });
        run(&mut p, play(vec![long, track("b")]));
        run(&mut p, ok_len("a", secs(600)));
        run(&mut p, Input::AudioStarted);
        run(&mut p, tick(Duration::ZERO, t0()));
        if let Some(to) = seek {
            run(&mut p, Input::SeekTo(to));
        }

        let mut fired = Vec::new();
        for i in 1..=ticks {
            for e in run(&mut p, tick(position(i), t0() + secs(i))) {
                if let Effect::Scrobble(t, started) = e {
                    fired.push((i, t.id, started));
                }
            }
        }
        assert_eq!(fired, [(want, id("a"), t0())], "{case}");
    }
}

#[test]
fn stale_continuation_is_ignored() {
    let mut p = Player::new(prefs(true, true));
    let radio = |ids: &[&str]| radio(tracks(ids));
    run(&mut p, radio(&["a", "b", "c"]));
    let fx = run(&mut p, radio(&["x", "y", "z"]));
    assert!(fx.contains(&Effect::FetchContinuation(id("z"))));

    // The first queue's answer lands late: it isn't mixed into the new queue.
    run(
        &mut p,
        Input::ContinuationLoaded(id("c"), tracks(&["d", "e"])),
    );
    assert_eq!(upcoming(&p), ["y", "z"]);

    run(&mut p, Input::ContinuationLoaded(id("z"), tracks(&["w"])));
    assert_eq!(upcoming(&p), ["y", "z", "w"]);
}

#[test]
fn next_and_previous_silence_the_old_track_while_resolving() {
    let mut p = playing(&["a", "b", "c"]);
    // The preload of "b" failed, so Next has to resolve it.
    run(&mut p, err("b"));

    // The resolve takes ~10 s: the old track must not keep playing meanwhile.
    let fx = run(&mut p, Input::Next);
    assert_eq!(fx, [Effect::Pause, Effect::Resolve(id("b"))]);
    assert_eq!(p.status(), &Status::Loading);
    assert_eq!(p.queue().current().map(|t| &t.id), Some(&id("b")));

    run(&mut p, ok("b"));
    run(&mut p, Input::AudioStarted);
    run(&mut p, tick(secs(10), t0()));

    // More than 3 s in: Previous restarts the track.
    assert_eq!(run(&mut p, Input::Previous), [Effect::Seek(Duration::ZERO)]);
    // At the start: Previous goes back to "a", silencing "b" first.
    let fx = run(&mut p, Input::Previous);
    assert_eq!(fx.first(), Some(&Effect::Pause));
    assert_eq!(p.queue().current().map(|t| &t.id), Some(&id("a")));
}

#[test]
fn previous_reuses_the_stream_of_the_track_left() {
    let mut p = playing(&["a", "b", "c"]);
    run(&mut p, ok("b"));
    run(&mut p, tick(secs(1), t0() + secs(1)));
    run(&mut p, Input::Next);
    run(&mut p, Input::AudioStarted);

    // Back to "a" at once: its stream was kept, no resolve.
    let load = |s: &str| Effect::Load {
        id: id(s),
        start: Duration::ZERO,
    };
    assert_eq!(
        run(&mut p, Input::Previous),
        [Effect::Pause, load("a"), Effect::Play]
    );
    // "b" is next again: its stream is the spare, so it's buffered without a resolve.
    let fx = run(&mut p, Input::AudioStarted);
    assert!(fx.contains(&Effect::Preload(id("b"))));
    assert!(!fx.iter().any(|e| matches!(e, Effect::Resolve(_))));
    // And forward to "b" again, at once.
    assert_eq!(
        run(&mut p, Input::Next),
        [Effect::Pause, load("b"), Effect::Play]
    );
    run(&mut p, Input::AudioStarted);

    // Only one spare, and only while it's fresh: hours later "a" is resolved again.
    run(&mut p, tick(secs(1), t0() + 6 * HOUR - secs(10)));
    assert_eq!(
        run(&mut p, Input::Previous),
        [Effect::Pause, Effect::Resolve(id("a"))]
    );
}

#[test]
fn loading_shows_playing_unless_paused() {
    let mut p = playing(&["a", "b"]);
    assert!(p.wants_play());
    run(&mut p, Input::Next);
    assert_eq!(p.status(), &Status::Loading);
    assert!(p.wants_play(), "loading after Next shows playing");
    run(&mut p, Input::Toggle);
    assert!(!p.wants_play(), "a pause while loading shows paused");
    run(&mut p, Input::Toggle);
    assert_eq!(p.status(), &Status::Loading);
    assert!(p.wants_play());
    run(&mut p, ok("b"));
    assert!(p.wants_play());
    run(&mut p, Input::AudioStarted);
    assert_eq!(p.status(), &Status::Playing);
    assert!(p.wants_play());
}

/// Whether the engine is making sound after `fx`, given whether it was before: `Play`
/// starts it, `Pause` and `Load` (which loads paused) stop it.
fn audible_after(mut audible: bool, fx: &[Effect]) -> bool {
    for e in fx {
        match e {
            Effect::Play => audible = true,
            Effect::Pause | Effect::Load { .. } => audible = false,
            _ => {}
        }
    }
    audible
}

#[test]
fn pause_while_next_resolves_is_silent() {
    let mut p = playing(&["a", "b"]);
    let mut audible = true;
    audible = audible_after(audible, &run(&mut p, Input::Next));

    // Play/pause during the resolve (the taskbar, tray or media card button): silence at
    // once, not when the new track loads, and the new track loads paused.
    audible = audible_after(audible, &run(&mut p, Input::Toggle));
    assert!(!audible, "the old track is still playing after pause");
    assert_eq!(p.status(), &Status::Paused);
    let fx = run(&mut p, ok("b"));
    assert_eq!(fx, [load_at("b", Duration::ZERO)]);
    assert!(!audible_after(audible, &fx));
    assert_eq!(p.status(), &Status::Paused);
}

#[test]
fn shuffle_and_repeat_are_saved_and_replan_the_preload() {
    let mut p = playing(&["a", "b", "c", "d", "e", "f", "g", "h"]);
    run(&mut p, ok("b"));

    // Repeat One: the next track is the current one, so nothing is preloaded.
    let fx = run(&mut p, Input::SetRepeat(RepeatMode::One));
    assert!(fx.contains(&Effect::PersistSession));
    assert_eq!(resolves(&fx), Vec::<String>::new());
    assert_eq!(p.session().repeat, RepeatMode::One);
    assert_eq!(p.ahead(1), [id("a")]);

    // Off again: "b" is next once more, and its stream is still good, so no resolve.
    let fx = run(&mut p, Input::SetRepeat(RepeatMode::Off));
    assert_eq!(fx, [Effect::Preload(id("b")), Effect::PersistSession]);

    // Shuffle reorders what's upcoming, keeps the current track, and is saved.
    let fx = run(&mut p, Input::SetShuffle(true));
    assert!(fx.contains(&Effect::PersistSession));
    assert!(p.session().shuffle);
    assert_eq!(p.queue().current().map(|t| t.id.clone()), Some(id("a")));
    let mut shuffled = upcoming(&p);
    assert_ne!(shuffled, ["b", "c", "d", "e", "f", "g", "h"]);
    shuffled.sort();
    assert_eq!(shuffled, ["b", "c", "d", "e", "f", "g", "h"]);
    // The new next track is the one preloaded.
    let next = p.queue().upcoming()[0].id.0.clone();
    if next != "b" {
        assert_eq!(resolves(&fx), [next]);
    }

    // Off restores the queued order.
    let fx = run(&mut p, Input::SetShuffle(false));
    assert!(!p.session().shuffle);
    assert!(fx.contains(&Effect::PersistSession));
    assert_eq!(upcoming(&p), ["b", "c", "d", "e", "f", "g", "h"]);

    // A new queue while shuffle is on is shuffled too.
    run(&mut p, Input::SetShuffle(true));
    run(&mut p, play(tracks(&["m", "n", "o", "p", "q", "r", "s"])));
    assert_ne!(upcoming(&p), ["n", "o", "p", "q", "r", "s"]);
}

#[test]
fn reorder_remove_and_clear_edit_upcoming() {
    let mut p = playing(&["a", "b", "c", "d"]);
    run(&mut p, ok("b"));

    let fx = run(
        &mut p,
        Input::MoveUpcoming {
            from: vec![0],
            to: 2,
        },
    );
    assert_eq!(upcoming(&p), ["c", "d", "b"]);
    assert!(fx.contains(&Effect::PersistSession));
    assert_eq!(resolves(&fx), ["c"]);

    let fx = run(&mut p, Input::RemoveUpcoming(vec![1]));
    assert_eq!(upcoming(&p), ["c", "b"]);
    assert!(fx.contains(&Effect::PersistSession));
    // "c" is still next: its resolve is already running.
    assert_eq!(resolves(&fx), Vec::<String>::new());

    // Out of range: nothing changes and nothing is saved.
    assert_eq!(run(&mut p, Input::RemoveUpcoming(vec![9])), []);
    assert_eq!(
        run(
            &mut p,
            Input::MoveUpcoming {
                from: vec![0],
                to: 9
            }
        ),
        []
    );

    let fx = run(&mut p, Input::ClearUpcoming);
    assert!(upcoming(&p).is_empty());
    assert!(fx.contains(&Effect::PersistSession));
    assert_eq!(p.queue().current().map(|t| t.id.clone()), Some(id("a")));
    // The answer for "c" comes in late: it isn't buffered, and Next has nowhere to go.
    assert_eq!(run(&mut p, ok("c")), []);
    assert_eq!(run(&mut p, Input::Next), []);
    assert_eq!(p.status(), &Status::Playing);

    // A radio asks for more as soon as it's cleared.
    let mut p = Player::new(prefs(true, true));
    run(&mut p, radio(tracks(&["a", "b", "c", "d", "e", "f", "g"])));
    let fx = run(&mut p, Input::ClearUpcoming);
    assert!(fx.contains(&Effect::FetchContinuation(id("a"))));
}

#[test]
fn replay_inserts_one_occurrence_without_consuming_the_upcoming_queue() {
    let mut p = playing(&["a", "b", "c"]);
    run(&mut p, Input::SetShuffle(true));
    run(&mut p, Input::SetRepeat(RepeatMode::One));
    let next = upcoming(&p);
    for pick in ["old", "old", "b"] {
        let fx = run(&mut p, Input::Replay(track(pick)));
        assert_eq!(current(&p).as_deref(), Some(pick));
        assert_eq!(upcoming(&p), next);
        assert!(p.wants_play());
        assert_eq!(p.session().repeat, RepeatMode::One);
        assert_eq!(
            fx.iter().filter(|e| **e == Effect::PersistSession).count(),
            1
        );
    }
    run(&mut p, Input::SetShuffle(false));
    assert_eq!(upcoming(&p), ["b", "c"]);

    let mut p = Player::new(prefs(true, true));
    run(&mut p, radio(tracks(&["a", "b", "c"])));
    run(
        &mut p,
        Input::ContinuationLoaded(id("c"), tracks(&["d", "e"])),
    );
    assert_eq!(upcoming(&p), ["b", "c", "d", "e"]);
    run(&mut p, Input::Replay(track("old")));
    assert_eq!(upcoming(&p), ["b", "c", "d", "e"]);
    assert_eq!(p.queue().autoplay_start(), Some(2));
}

#[test]
fn play_next_enqueue_and_skip_to() {
    let mut p = playing(&["a", "b"]);
    let fx = run(&mut p, Input::PlayNext(track("x")));
    assert_eq!(upcoming(&p), ["x", "b"]);
    assert!(fx.contains(&Effect::PersistSession));
    assert_eq!(resolves(&fx), ["x"]);

    let fx = run(&mut p, Input::Enqueue(tracks(&["y", "z"])));
    assert_eq!(upcoming(&p), ["x", "b", "y", "z"]);
    assert!(fx.contains(&Effect::PersistSession));
    assert_eq!(resolves(&fx), Vec::<String>::new());
    assert_eq!(p.session().queue.len(), 5);

    // Clicking an upcoming track plays it; the ones before it go to history.
    let fx = run(&mut p, Input::SkipTo(2));
    assert_eq!(fx.first(), Some(&Effect::Pause));
    assert_eq!(resolves(&fx), ["y"]);
    assert_eq!(p.queue().current().map(|t| t.id.clone()), Some(id("y")));
    assert_eq!(upcoming(&p), ["z"]);
    assert_eq!(p.session().index, 3);
    assert!(p.wants_play());
    assert_eq!(run(&mut p, Input::SkipTo(5)), []);

    // On an empty player, adding to the queue starts playing.
    let mut p = Player::new(prefs(true, true));
    let fx = run(&mut p, Input::Enqueue(tracks(&["a", "b"])));
    assert_eq!(resolves(&fx), ["a"]);
    assert!(p.wants_play());
    assert_eq!(upcoming(&p), ["b"]);
    let mut p = Player::new(prefs(true, true));
    let fx = run(&mut p, Input::PlayNext(track("a")));
    assert_eq!(resolves(&fx), ["a"]);
    assert_eq!(p.status(), &Status::Loading);
}

#[test]
fn session_shares_the_queue_and_keeps_its_entries_when_the_player_moves_on() {
    let mut p = playing(&["a", "b", "c"]);
    let saved = p.session();
    assert_eq!(saved.queue.as_ptr(), p.queue().all().0.as_ptr());

    run(&mut p, Input::RemoveUpcoming(vec![0]));
    assert_eq!(upcoming(&p), ["c"]);
    assert_eq!(&saved.queue[..], tracks(&["a", "b", "c"]));
    run(&mut p, Input::Restore(saved));
    assert_eq!(upcoming(&p), ["b", "c"]);
}

#[test]
fn play_next_all_goes_after_the_current_track_and_starts_an_empty_player() {
    let next = |ids: &[&str]| Input::PlayNextAll {
        tracks: tracks(ids),
        after: None,
    };
    let mut p = playing(&["a", "b"]);
    let fx = run(&mut p, next(&["x", "y"]));
    assert_eq!(upcoming(&p), ["x", "y", "b"]);
    assert!(fx.contains(&Effect::PersistSession));
    assert_eq!(resolves(&fx), ["x"]);
    assert_eq!(run(&mut p, next(&[])), []);

    let mut p = Player::new(prefs(true, true));
    let fx = run(&mut p, next(&["x", "y"]));
    assert_eq!(resolves(&fx), ["x"]);
    assert_eq!(upcoming(&p), ["y"]);
}

#[test]
fn a_replaced_preload_never_plays() {
    let mut p = playing(&["a", "b", "c"]);
    assert_eq!(run(&mut p, ok("b")), [Effect::Preload(id("b"))]);

    // "c" moves ahead of the buffered "b": it's resolved and buffered instead.
    let fx = run(
        &mut p,
        Input::MoveUpcoming {
            from: vec![1],
            to: 0,
        },
    );
    assert_eq!(resolves(&fx), ["c"]);
    assert!(!fx.contains(&Effect::Preload(id("b"))));
    assert_eq!(run(&mut p, ok("c")), [Effect::Preload(id("c"))]);

    // Next loads "c" at once, not "b".
    let load = |s: &str| Effect::Load {
        id: id(s),
        start: Duration::ZERO,
    };
    assert_eq!(
        run(&mut p, Input::Next),
        [Effect::Pause, load("c"), Effect::Play]
    );
    // "b" is next again; its stream was kept, so it's buffered without a resolve.
    let fx = run(&mut p, Input::AudioStarted);
    assert!(fx.contains(&Effect::Preload(id("b"))));
    assert_eq!(resolves(&fx), Vec::<String>::new());

    // While a resolve for the next track runs, a new next track takes its place: the
    // late answer for the old one is dropped.
    let mut p = playing(&["a", "b", "c"]);
    run(&mut p, Input::PlayNext(track("x")));
    assert_eq!(run(&mut p, ok("b")), []);
    assert_eq!(run(&mut p, ok("x")), [Effect::Preload(id("x"))]);
    assert_eq!(
        run(&mut p, Input::Next),
        [Effect::Pause, load("x"), Effect::Play]
    );
}

fn saves(fx: &[Effect]) -> usize {
    fx.iter().filter(|e| **e == Effect::PersistSession).count()
}

#[test]
fn ticks_save_only_a_changed_session() {
    let mut p = playing(&["a", "b"]);
    assert!(p.needs_ticks());
    // Playing: saved every 10 s of ticks, as the position moves.
    let mut saved = 0;
    for i in 0..=20 {
        saved += saves(&run(&mut p, tick(secs(i), t0() + secs(i))));
    }
    assert_eq!(saved, 2);

    // Paused: the ticks can stop, and the tick after the pause saves at once.
    run(&mut p, Input::Toggle);
    assert!(!p.needs_ticks());
    let fx = run(&mut p, tick(secs(20), t0() + secs(21)));
    assert_eq!(saves(&fx), 1);
    assert_eq!(p.session().position_ms, 20_000);

    // Nothing changed: no more saves, however late the ticks come.
    for i in 1..=5 {
        assert_eq!(run(&mut p, tick(secs(20), t0() + secs(21) + HOUR * i)), []);
    }

    // A seek while paused is saved by the next tick, once.
    run(&mut p, Input::SeekTo(secs(90)));
    assert_eq!(saves(&run(&mut p, tick(secs(90), t0() + 6 * HOUR))), 1);
    assert_eq!(p.session().position_ms, 90_000);
    assert_eq!(saves(&run(&mut p, tick(secs(90), t0() + 6 * HOUR))), 0);

    run(&mut p, Input::Toggle);
    assert!(p.needs_ticks());
}

/// Once a second in the middle of a song, and every 250 ms where something waits for the
/// position; its place is still saved every ten seconds.
#[test]
fn ticks_slow_down_in_the_middle_of_a_song() {
    const FAST: Duration = Duration::from_millis(250);
    let mut p = playing(&["a", "b"]);
    assert_eq!(p.next_tick(), FAST, "the choice waits for its save");
    // What was chosen before is saved by the second tick.
    let after = |p: &mut Player, at: u64| {
        for at in [secs(at) - Duration::from_millis(300), secs(at)] {
            run(p, tick(at, t0() + at));
        }
        p.next_tick()
    };
    assert_eq!(after(&mut p, 1), secs(1));

    let (mut ms, mut saved) = (1_000, Vec::new());
    while ms < 32_000 {
        // A timer is a little late.
        ms += u64::try_from(p.next_tick().as_millis()).unwrap() + 2;
        let at = Duration::from_millis(ms);
        if saves(&run(&mut p, tick(at, t0() + at))) == 1 {
            saved.push(ms / 100);
        }
    }
    assert_eq!(saved, [110, 210, 310]);

    p.stall(true);
    assert_eq!(p.next_tick(), FAST);
    p.stall(false);
    run(&mut p, Input::SeekTo(secs(100)));
    assert_eq!(p.next_tick(), FAST, "a seek waits for its save");
    assert_eq!(after(&mut p, 101), secs(1));

    // The end of the 200 s, and before it of the music, the fade and more of the song a
    // second at a higher speed.
    assert_eq!(after(&mut p, 197), secs(1));
    assert_eq!(after(&mut p, 198), FAST);
    let early = Input::Tick {
        position: secs(188),
        now: t0() + secs(199),
        music_end: Some(secs(190)),
    };
    run(&mut p, early);
    assert_eq!(p.next_tick(), FAST);
    run(
        &mut p,
        Input::SetPrefs(PlaybackPrefs {
            crossfade: Some(secs(5)),
            speed_percent: 200,
            ..prefs(true, true)
        }),
    );
    assert_eq!(after(&mut p, 185), secs(1));
    assert_eq!(after(&mut p, 186), FAST);

    // The last song, and one that repeats: nothing to get ready.
    let mut p = playing(&["a"]);
    assert_eq!(after(&mut p, 1), secs(1));
    run(&mut p, Input::SetRepeat(RepeatMode::One));
    assert_eq!(after(&mut p, 2), secs(1));

    let mut p = Player::new(prefs(true, true));
    run(&mut p, play(tracks(&["a"])));
    let info = StreamInfo {
        expires_at: t0() + HOUR,
        duration: None,
    };
    let result = Ok(info);
    run(
        &mut p,
        Input::Resolved {
            id: id("a"),
            result,
        },
    );
    run(&mut p, Input::AudioStarted);
    assert_eq!(after(&mut p, 1), FAST, "no length");
}

/// The controller's timer from `from` ms on, for `ticks` ticks at `at`: the saves it asks for.
fn saves_from(p: &mut Player, from: u64, ticks: u64, at: Duration) -> usize {
    (0..ticks)
        .map(|n| {
            let now = t0() + Duration::from_millis(from + n * 250);
            saves(&run(p, tick(at, now)))
        })
        .sum()
}

/// What was chosen is saved within two ticks, not with the next ten-second save: a crash
/// right after it took the choice away.
#[test]
fn a_choice_is_saved_at_once() {
    let mut p = Player::new(prefs(true, true));
    run(&mut p, tick(Duration::ZERO, t0()));
    let mut ms = 0;
    let mut saved = |p: &mut Player, what: &str| {
        ms += 1_000;
        let at = p.position();
        assert_eq!(saves_from(p, ms, 3, at), 1, "{what}");
    };
    run(&mut p, play(tracks(&["a", "b", "c", "d", "e"])));
    saved(&mut p, "a new list");
    run(&mut p, ok("a"));
    run(&mut p, Input::AudioStarted);
    run(&mut p, Input::Next);
    saved(&mut p, "Next");
    assert_eq!(p.session_position().index, 1);
    run(&mut p, ok("b"));
    run(&mut p, Input::AudioStarted);
    run(&mut p, Input::AudioEnded);
    saved(&mut p, "a song's end");
    assert_eq!(p.session_position().index, 2);
    run(&mut p, Input::SkipTo(1));
    saved(&mut p, "a click in the queue");
    assert_eq!(p.session_position().index, 4);
    run(&mut p, Input::Previous);
    saved(&mut p, "Previous");
    assert_eq!(p.session_position().index, 3);
    run(&mut p, Input::SeekTo(secs(90)));
    saved(&mut p, "a seek");
    assert_eq!(p.session_position().position_ms, 90_000);
    run(&mut p, Input::Previous);
    saved(&mut p, "back to the song's start");
    assert_eq!(p.session_position().position_ms, 0);
}

/// 50 presses of Next, five a second, are one save once they stop, plus the ten-second one.
#[test]
fn many_skips_in_a_row_are_saved_once() {
    let ids: Vec<String> = (0..60).map(|n| format!("s{n}")).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let mut p = playing(&ids);
    run(&mut p, tick(Duration::ZERO, t0()));
    assert_eq!(saves_from(&mut p, 250, 4, Duration::ZERO), 1);
    // Presses at 0, 200, 400 ms and on; ticks at 0, 250, 500 ms and on.
    let (start, mut saved, mut ticks) = (1_250, 0, 0);
    for n in 0..50 {
        run(&mut p, Input::Next);
        while ticks * 250 < (n + 1) * 200 {
            saved += saves_from(&mut p, start + ticks * 250, 1, Duration::ZERO);
            ticks += 1;
        }
    }
    assert!(saved <= 1, "{saved} saves during the skips");
    let after = saves_from(&mut p, start + ticks * 250, 8, Duration::ZERO);
    assert_eq!(after, 1);
    assert_eq!(p.session_position().index, 50);
}

fn restored(index: usize, position_ms: u64) -> Player {
    let mut p = Player::new(prefs(true, true));
    run(
        &mut p,
        Input::Restore(Session {
            tuning: None,
            queue: tracks(&["a", "b"]).into(),
            continued: Vec::new(),
            picked: Vec::new(),
            promised: Vec::new(),
            queued: Vec::new(),
            index,
            position_ms,
            radio: false,
            shuffle: false,
            repeat: RepeatMode::Off,
        }),
    );
    p
}

/// Shuffle turned off after a restart puts what's to come back in the order it was queued, as
/// it does without one: the songs added since, and what Play next put ahead, in their places.
#[test]
fn shuffle_off_after_a_restart_gives_the_lists_own_order_back() {
    let list: Vec<_> = (0..40).map(|i| track(&format!("t{i}"))).collect();
    let mut p = Player::new(prefs(true, true));
    p.handle(Input::PlayTracks {
        tracks: list,
        start: 3,
        radio: false,
    });
    p.handle(Input::SetShuffle(true));
    p.handle(Input::Enqueue(vec![track("added")]));
    p.handle(Input::PlayNext(track("next")));
    p.handle(Input::Next);
    p.handle(Input::Next);
    let mut back = Player::new(prefs(true, true));
    back.handle(Input::Restore(p.session()));
    assert!(back.shuffle());
    assert_eq!(back.queue().all(), p.queue().all());
    let coming = |p: &Player| -> Vec<String> {
        let upcoming = p.queue().upcoming().iter();
        upcoming.map(|t| t.id.0.clone()).collect()
    };
    let shuffled = coming(&back);
    for p in [&mut p, &mut back] {
        p.handle(Input::SetShuffle(false));
    }
    assert_ne!(coming(&p), shuffled);
    assert_eq!(coming(&back), coming(&p));
    // On again, it's shuffled as ever.
    back.handle(Input::SetShuffle(true));
    assert_ne!(coming(&back), coming(&p));
}

#[test]
fn a_restored_session_is_not_saved_again() {
    let mut p = restored(0, 5_000);
    assert!(!p.needs_ticks());
    for i in 0..30 {
        assert_eq!(run(&mut p, tick(Duration::ZERO, t0() + secs(i))), []);
    }
}

/// A Home shelf or artist top-song track: the catalog gives no length.
fn untimed(s: &str) -> Track {
    let mut t = track(s);
    t.duration = None;
    t
}

fn ok_len(s: &str, len: Duration) -> Input {
    Input::Resolved {
        id: id(s),
        result: Ok(StreamInfo {
            expires_at: t0() + 6 * HOUR,
            duration: Some(len),
        }),
    }
}

#[test]
fn the_stream_length_fills_in_a_missing_duration() {
    let mut p = Player::new(prefs(true, true));
    run(&mut p, play(vec![untimed("a"), untimed("b")]));
    assert_eq!(p.queue().current().unwrap().duration, None);

    // The bar, the media card and Discord read the queue's current track.
    let fx = p.handle(ok_len("a", secs(215)));
    assert!(fx.contains(&Effect::StateChanged), "{fx:?}");
    assert_eq!(p.queue().current().unwrap().duration, Some(secs(215)));

    // The scrobblers' now playing gets it too, and so does the saved session.
    let fx = run(&mut p, Input::AudioStarted);
    let started = fx.iter().find_map(|e| match e {
        Effect::TrackStarted(t) => Some(t.duration),
        _ => None,
    });
    assert_eq!(started, Some(Some(secs(215))));
    assert_eq!(p.session().queue[0].duration, Some(secs(215)));

    // The next track's preload fills in its length before it plays.
    assert_eq!(p.queue().upcoming()[0].duration, None);
    let fx = p.handle(ok_len("b", secs(180)));
    assert!(fx.contains(&Effect::Preload(id("b"))), "{fx:?}");
    assert!(fx.contains(&Effect::StateChanged), "{fx:?}");
    assert_eq!(p.queue().upcoming()[0].duration, Some(secs(180)));
    run(&mut p, Input::Next);
    assert_eq!(p.queue().current().unwrap().duration, Some(secs(180)));
}

#[test]
fn a_reused_stream_fills_in_the_duration_of_a_new_queue() {
    // Played once (its stream is kept), then queued again from a list without lengths.
    let mut p = Player::new(prefs(true, true));
    run(&mut p, play(vec![untimed("a")]));
    run(&mut p, ok_len("a", secs(215)));
    run(&mut p, Input::AudioStarted);
    let fx = run(&mut p, play(vec![untimed("a")]));
    assert!(!resolves(&fx).contains(&"a".to_string()), "{fx:?}");
    assert_eq!(p.queue().current().unwrap().duration, Some(secs(215)));
}

#[test]
fn the_song_versions_length_replaces_the_videos() {
    let mut video = video_with_song();
    video.duration = Some(secs(260));
    let mut p = Player::new(prefs(true, true));
    run(&mut p, play(vec![video]));
    // What plays is the song version, so its length is the one the bar runs to.
    run(&mut p, ok_len("s", secs(231)));
    assert_eq!(p.queue().current().unwrap().duration, Some(secs(231)));
}

#[test]
fn a_track_without_a_catalog_duration_scrobbles_at_half_the_stream_length() {
    let mut p = Player::new(prefs(true, true));
    run(&mut p, play(vec![untimed("a"), untimed("b")]));
    run(&mut p, ok_len("a", secs(200)));
    run(&mut p, Input::AudioStarted);
    run(&mut p, tick(Duration::ZERO, t0()));
    let mut fired = Vec::new();
    for i in 1..=150 {
        for e in run(&mut p, tick(secs(i), t0() + secs(i))) {
            if let Effect::Scrobble(t, _) = e {
                fired.push((i, t.id, t.duration));
            }
        }
    }
    assert_eq!(fired, [(100, id("a"), Some(secs(200)))]);
}

#[test]
fn previous_shows_the_restart_of_a_track_not_loaded() {
    // A restored session, paused at 61.5 s with nothing loaded: Previous restarts it, and
    // the bar must hear about it (the tick after the input doesn't push the state).
    let mut p = restored(1, 61_500);
    let fx = p.handle(Input::Previous);
    assert_eq!(p.position(), Duration::ZERO);
    assert!(fx.contains(&Effect::StateChanged), "{fx:?}");

    // The same while the current track is still resolving.
    let mut p = playing(&["a", "b"]);
    run(&mut p, Input::Next);
    run(&mut p, Input::SeekTo(secs(10)));
    let fx = p.handle(Input::Previous);
    assert_eq!(p.position(), Duration::ZERO);
    assert!(fx.contains(&Effect::StateChanged), "{fx:?}");
}

// "Skip songs marked Not for me".

fn disliked(s: &str) -> Track {
    Track {
        like: LikeStatus::Dislike,
        ..track(s)
    }
}

/// A player with `queue` (a list, not radio) and its `start` track audible, and the
/// effects of that start (the next track's preload).
fn audible_from(prefs: PlaybackPrefs, queue: Vec<Track>, start: usize) -> (Player, Vec<Effect>) {
    let mut p = Player::new(prefs);
    let first = queue[start].id.0.clone();
    run(
        &mut p,
        Input::PlayTracks {
            tracks: queue,
            start,
            radio: false,
        },
    );
    run(&mut p, ok(&first));
    let fx = run(&mut p, Input::AudioStarted);
    (p, fx)
}

/// Where Next and the end of a track go with disliked tracks in the queue, from its first
/// track playing.
#[test]
fn next_and_the_end_pass_over_disliked_tracks() {
    /// What the last input's effects must hold.
    enum Fx {
        Any,
        Nothing,
        Loads(&'static str),
    }
    struct Case {
        case: &'static str,
        queue: Vec<Track>,
        skip_disliked: bool,
        repeat: Option<RepeatMode>,
        inputs: Vec<Input>,
        /// What the first track's start resolves ahead, when it matters.
        preload: Option<Vec<&'static str>>,
        current: &'static str,
        status: Option<Status>,
        effects: Fx,
    }
    use Input::{AudioEnded, Next};
    let cases = [
        Case {
            case: "the end of a track passes over a disliked next one",
            queue: vec![track("a"), disliked("b"), track("c")],
            skip_disliked: true,
            repeat: None,
            inputs: vec![AudioEnded],
            preload: Some(vec!["c"]),
            current: "c",
            status: None,
            effects: Fx::Any,
        },
        Case {
            case: "Next passes over disliked tracks even from Repeat One",
            queue: vec![track("a"), disliked("b"), disliked("c"), track("d")],
            skip_disliked: true,
            repeat: Some(RepeatMode::One),
            inputs: vec![Next],
            preload: None,
            current: "d",
            status: None,
            effects: Fx::Any,
        },
        Case {
            case: "Repeat One keeps playing a disliked track",
            queue: vec![disliked("a"), track("b")],
            skip_disliked: true,
            repeat: Some(RepeatMode::One),
            inputs: vec![AudioEnded],
            preload: None,
            current: "a",
            status: None,
            effects: Fx::Loads("a"),
        },
        Case {
            case: "only disliked tracks left: Next does nothing, as on the last track",
            queue: vec![track("a"), disliked("b"), disliked("c")],
            skip_disliked: true,
            repeat: None,
            inputs: vec![Next],
            preload: Some(Vec::new()),
            current: "a",
            status: Some(Status::Playing),
            effects: Fx::Nothing,
        },
        Case {
            case: "only disliked tracks left: the end stops on the track that played",
            queue: vec![track("a"), disliked("b"), disliked("c")],
            skip_disliked: true,
            repeat: None,
            inputs: vec![Next, AudioEnded],
            preload: Some(Vec::new()),
            current: "a",
            status: Some(Status::Idle),
            effects: Fx::Any,
        },
        Case {
            case: "Repeat All over only disliked tracks, the first started directly, stops",
            queue: vec![disliked("a"), disliked("b")],
            skip_disliked: true,
            repeat: Some(RepeatMode::All),
            inputs: vec![AudioEnded],
            preload: None,
            current: "a",
            status: Some(Status::Idle),
            effects: Fx::Any,
        },
        Case {
            case: "Repeat All with one track left that isn't disliked plays it again",
            queue: vec![track("a"), disliked("b")],
            skip_disliked: true,
            repeat: Some(RepeatMode::All),
            inputs: vec![AudioEnded],
            preload: None,
            current: "a",
            status: None,
            effects: Fx::Loads("a"),
        },
        Case {
            case: "with the setting off a disliked track plays",
            queue: vec![track("a"), disliked("b"), track("c")],
            skip_disliked: false,
            repeat: None,
            inputs: vec![AudioEnded],
            preload: None,
            current: "b",
            status: None,
            effects: Fx::Any,
        },
    ];
    for c in cases {
        let case = c.case;
        let prefs = PlaybackPrefs {
            skip_disliked: c.skip_disliked,
            ..prefs(true, true)
        };
        let (mut p, started) = audible_from(prefs, c.queue, 0);
        if let Some(want) = c.preload {
            assert_eq!(resolves(&started), want, "{case}: the preload");
        }
        if let Some(mode) = c.repeat {
            run(&mut p, Input::SetRepeat(mode));
        }
        let mut fx = Vec::new();
        for input in c.inputs {
            fx = run(&mut p, input);
        }
        assert_eq!(current(&p).as_deref(), Some(c.current), "{case}");
        if let Some(want) = c.status {
            assert_eq!(p.status(), &want, "{case}");
        }
        assert!(stop_of(&fx).is_none(), "{case}: stopped as a failure");
        match c.effects {
            Fx::Any => {}
            Fx::Nothing => assert_eq!(fx, [], "{case}"),
            Fx::Loads(s) => assert!(
                fx.iter()
                    .any(|e| matches!(e, Effect::Load { id, .. } if id.0 == s)),
                "{case}: {fx:?}"
            ),
        }
    }
}

#[test]
fn a_disliked_track_started_directly_still_plays() {
    let queue = vec![track("a"), disliked("b"), track("c")];
    let mut p = Player::new(prefs(true, true));
    let fx = run(
        &mut p,
        Input::PlayTracks {
            tracks: queue.clone(),
            start: 1,
            radio: false,
        },
    );
    assert_eq!(resolves(&fx), ["b"]);

    // Picked from Up next.
    let (mut p, _) = audible_from(prefs(true, true), queue, 0);
    run(&mut p, Input::SkipTo(0));
    assert_eq!(current(&p).as_deref(), Some("b"));
}

#[test]
fn a_preload_waits_for_a_playable_track_then_starts_once() {
    let mut p = Player::new(prefs(true, true));
    run(&mut p, radio(vec![track("a")]));
    run(&mut p, ok("a"));
    run(&mut p, Input::AudioStarted);
    let step = |at| tick(secs(at), t0() + secs(at));
    assert!(resolves(&run(&mut p, step(1))).is_empty());
    run(
        &mut p,
        Input::ContinuationLoaded(id("a"), vec![disliked("b"), track("c")]),
    );
    assert_eq!(resolves(&run(&mut p, step(2))), ["c"]);
    assert!(resolves(&run(&mut p, step(3))).is_empty());

    let (mut p, _) = audible_from(prefs(true, true), vec![track("a"), disliked("b")], 0);
    assert!(resolves(&run(&mut p, step(1))).is_empty());
    let changed = run(&mut p, Input::SetLike(id("b"), LikeStatus::Like));
    assert_eq!(resolves(&changed), ["b"]);
}

#[test]
fn next_while_waiting_for_radio_ignores_the_skipped_songs_reply() {
    for late in [ok("a"), failed("a", FailKind::Network)] {
        let mut p = Player::new(prefs(true, true));
        run(&mut p, radio(tracks(&["a"])));
        run(&mut p, Input::Next);
        assert!(run(&mut p, late).is_empty());
        assert_eq!(p.status(), &Status::Loading);
        let fx = run(&mut p, Input::ContinuationLoaded(id("a"), tracks(&["b"])));
        assert_eq!(resolves(&fx), ["b"]);
        assert!(run(&mut p, ok("b")).contains(&Effect::Play));
    }
}

#[test]
fn next_leaves_repeat_one_even_when_the_radio_page_is_late() {
    let mut p = Player::new(prefs(true, true));
    run(&mut p, radio(tracks(&["a"])));
    run(&mut p, ok("a"));
    run(&mut p, Input::AudioStarted);
    run(&mut p, Input::SetRepeat(RepeatMode::One));
    run(&mut p, Input::Next);
    run(&mut p, Input::ContinuationLoaded(id("a"), tracks(&["b"])));
    assert_eq!(current(&p).as_deref(), Some("b"));
    assert_eq!(p.repeat(), RepeatMode::One);
}

#[test]
fn resuming_while_waiting_for_radio_never_restarts_the_last_song() {
    for leave in [Input::Next, Input::AudioEnded] {
        let mut p = Player::new(prefs(true, true));
        run(&mut p, radio(tracks(&["a"])));
        run(&mut p, ok("a"));
        run(&mut p, Input::AudioStarted);
        run(&mut p, leave);
        run(&mut p, Input::Toggle);
        assert_eq!(p.status(), &Status::Paused);
        assert!(run(&mut p, Input::Toggle).is_empty());
        assert_eq!(p.status(), &Status::Loading);
        run(&mut p, Input::ContinuationLoaded(id("a"), tracks(&["b"])));
        assert!(run(&mut p, ok("b")).contains(&Effect::Play));
    }
}

#[test]
fn one_press_resumes_a_paused_song_that_is_still_resolving() {
    let mut p = playing(&["a", "b"]);
    run(&mut p, Input::PauseAtEnd(true));
    run(&mut p, Input::AudioEnded);
    assert_eq!(current(&p).as_deref(), Some("b"));
    assert_eq!(p.status(), &Status::Paused);
    assert!(!p.needs_ticks());
    run(&mut p, Input::Toggle);
    assert!(p.wants_play());
    assert_eq!(
        run(&mut p, ok("b")),
        [load_at("b", Duration::ZERO), Effect::Play]
    );
}

#[test]
fn a_late_radio_page_cannot_move_off_a_replay() {
    for page in [vec![], tracks(&["more"])] {
        let mut p = Player::new(prefs(true, true));
        run(&mut p, radio(tracks(&["a"])));
        run(&mut p, ok("a"));
        run(&mut p, Input::AudioStarted);
        run(&mut p, Input::Next);
        assert_eq!(p.status(), &Status::Loading);
        run(&mut p, Input::Replay(track("old")));
        run(&mut p, ok("old"));
        run(&mut p, Input::AudioStarted);
        let expected = page.len();
        run(&mut p, Input::ContinuationLoaded(id("a"), page));
        assert_eq!(current(&p).as_deref(), Some("old"));
        assert_eq!(p.status(), &Status::Playing);
        assert_eq!(upcoming(&p).len(), expected);
    }
}

#[test]
fn a_continuation_waited_for_passes_over_its_disliked_tracks() {
    let mut p = Player::new(prefs(true, true));
    run(&mut p, radio(vec![track("a")]));
    run(&mut p, ok("a"));
    run(&mut p, Input::AudioStarted);
    run(&mut p, Input::AudioEnded);
    assert_eq!(p.status(), &Status::Loading);

    run(
        &mut p,
        Input::ContinuationLoaded(id("a"), vec![disliked("b"), track("c")]),
    );
    assert_eq!(current(&p).as_deref(), Some("c"));
}

#[test]
fn turning_the_setting_on_moves_the_preload_past_a_disliked_next_track() {
    let off = PlaybackPrefs {
        skip_disliked: false,
        ..prefs(true, true)
    };
    let (mut p, started) = audible_from(off, vec![track("a"), disliked("b"), track("c")], 0);
    assert_eq!(resolves(&started), ["b"]);

    let fx = run(&mut p, Input::SetPrefs(prefs(true, true)));
    assert_eq!(resolves(&fx), ["c"]);
}

#[test]
fn account_ratings_clear_together_without_interrupting_playback() {
    let mut current = track("a");
    current.like = LikeStatus::Like;
    current.counterpart = Some(Box::new(Track {
        video_type: VideoType::MusicVideo,
        library: Some(std::sync::Arc::new(
            featherplay_core::model::LibraryToggle {
                saved: true,
                add: "add".into(),
                remove: "remove".into(),
            },
        )),
        ..disliked("video")
    }));
    let queue = vec![disliked("previous"), current, disliked("b"), track("c")];
    let (mut p, started) = audible_from(prefs(true, true), queue, 1);
    assert_eq!(resolves(&started), ["c"]);
    run(&mut p, tick(secs(11), t0()));
    let before = p.session();
    let fx = p.handle(Input::ClearQueueAccountData);
    assert_eq!(resolves(&fx), ["b"]);
    assert!(fx.contains(&Effect::PersistSession));
    assert!(fx.contains(&Effect::StateChanged));
    assert_eq!(p.status(), &Status::Playing);
    let after = p.session();
    assert_eq!(after.position(), before.position());
    assert_eq!(before.queue[1].like, LikeStatus::Like);
    assert!(
        after
            .queue
            .iter()
            .all(|t| t.like == LikeStatus::Indifferent)
    );
    assert_eq!(
        after.queue[1].counterpart.as_ref().unwrap().like,
        LikeStatus::Indifferent
    );
    assert!(
        after.queue[1]
            .counterpart
            .as_ref()
            .unwrap()
            .library
            .is_none(),
        "previous login's library action"
    );
    let revision = p.queue().revision();
    assert!(p.handle(Input::ClearQueueAccountData).is_empty());
    assert_eq!(p.queue().revision(), revision);
    run(&mut p, Input::AudioEnded);
    assert_eq!(p.queue().current().unwrap().id, id("b"));
}

#[test]
fn a_track_disliked_while_queued_is_passed_over_when_it_comes_round() {
    let (mut p, _) = audible_from(prefs(true, true), tracks(&["a", "b", "c"]), 0);
    let fx = run(&mut p, Input::SetLike(id("b"), LikeStatus::Dislike));
    // The preload moves on to the track that will play, and the queue is saved.
    assert_eq!(resolves(&fx), ["c"]);
    assert!(fx.contains(&Effect::PersistSession));

    run(&mut p, Input::AudioEnded);
    assert_eq!(current(&p).as_deref(), Some("c"));
    assert_eq!(
        p.session().queue[1].like,
        LikeStatus::Dislike,
        "the rating is saved with the session"
    );
}

/// A song left after a second of play (a skip through the queue) hasn't really played; the
/// next one has after 5 s, once.
#[test]
fn heard_fires_after_five_seconds_not_on_a_skip() {
    let mut p = playing(&["a", "b"]);
    let mut heard = Vec::new();
    let mut note = |fx: Vec<Effect>, at: u64| {
        for e in fx {
            if let Effect::Heard(t) = e {
                heard.push((t.id.0, at));
            }
        }
    };
    note(run(&mut p, tick(secs(0), t0())), 0);
    note(run(&mut p, tick(secs(1), t0() + secs(1))), 1);
    run(&mut p, Input::Next);
    run(&mut p, ok("b"));
    run(&mut p, Input::AudioStarted);
    for i in 2..=12 {
        note(run(&mut p, tick(secs(i - 2), t0() + secs(i))), i);
    }
    // b started at the 1 s tick: heard 5 s at the 6 s one.
    assert_eq!(heard, [("b".to_string(), 6)]);
}

#[test]
fn stream_expired_pauses_before_re_resolving_and_toggle_while_resolving_pauses() {
    let mut p = playing(&["a", "b"]);
    run(&mut p, ok("b"));
    run(&mut p, Input::Next);
    assert_eq!(p.status(), &Status::Loading);

    // Load missed the cache: Player pauses before re-resolving "b".
    let fx = run(&mut p, Input::StreamExpired);
    assert_eq!(fx, [Effect::Pause, Effect::Resolve(id("b"))]);
    assert_eq!(p.status(), &Status::Loading);

    // Pressing Pause while resolving still emits Effect::Pause so audio cannot keep playing.
    let fx = run(&mut p, Input::Toggle);
    assert_eq!(fx, [Effect::Pause]);
    assert_eq!(p.status(), &Status::Paused);

    // StreamExpired while a track is actively playing also pauses before re-resolving.
    let mut p = playing(&["a"]);
    let fx = run(&mut p, Input::StreamExpired);
    assert_eq!(fx, [Effect::Pause, Effect::Resolve(id("a"))]);
}

#[test]
fn stop_emits_pause_when_playback_fails_while_loaded() {
    let mut p = playing(&["a"]);
    let fx = run(
        &mut p,
        Input::AudioFailed {
            failure: Failure::other("decode error"),
            position: Duration::ZERO,
        },
    );
    assert!(matches!(p.status(), Status::Stopped(_)));
    assert_eq!(stop_of(&fx).map(|s| s.cause), Some(StopCause::Other));
    let pause_at = fx.iter().position(|e| matches!(e, Effect::Pause));
    let error_at = fx.iter().position(|e| matches!(e, Effect::ShowError(_)));
    assert!(
        pause_at.is_some() && pause_at < error_at,
        "stop must pause before showing the error: {fx:?}"
    );
}

/// A song queued with only its id, title and artist names (a Listen together room's Up
/// next) takes the catalog's cover, album and artists when they come, in every entry of it,
/// without touching the playing or what it plays next.
#[test]
fn a_bare_song_takes_the_catalogs_details_in_every_entry() {
    use featherplay_core::model::{AlbumId, AlbumRef, ArtistId, ArtistRef};
    let bare = |s: &str| Track {
        duration: None,
        artists: vec![ArtistRef {
            id: None,
            name: "Sam".into(),
        }],
        ..track(s)
    };
    let mut p = playing(&["a"]);
    run(
        &mut p,
        Input::Enqueue(vec![bare("b"), bare("c"), bare("b")]),
    );
    let full = Track {
        thumbnail: Some("https://i.ytimg.com/vi/b/hq.jpg".into()),
        album: Some(AlbumRef {
            id: AlbumId("MPREb_x".into()),
            title: "Album".into(),
        }),
        artists: vec![ArtistRef {
            id: Some(ArtistId("UC_sam".into())),
            name: "Sam".into(),
        }],
        title: "Another title".into(),
        ..track("b")
    };
    let host = |tracks| Input::FillDetails {
        tracks,
        from_host: true,
    };
    let catalog = |song| Input::FillDetails {
        tracks: vec![song],
        from_host: false,
    };
    // While the catalog request is in flight, the host updates the existing copies.
    // Leaving the room must not make the older catalog image authoritative.
    let mut fresh = bare("b");
    fresh.thumbnail = Some("https://i.ytimg.com/vi/b/new.jpg".into());
    p.handle(host(vec![fresh.clone()]));
    p.handle(Input::Enqueue(vec![bare("b")]));
    let fx = p.handle(catalog(full.clone()));
    assert_eq!(
        fx,
        [Effect::PersistSession, Effect::StateChanged],
        "nothing more"
    );
    let up = p.queue().upcoming();
    for b in [&up[0], &up[2]] {
        assert_eq!(b.thumbnail, fresh.thumbnail, "late catalog cover");
        assert_eq!(b.album, full.album);
        assert_eq!(b.artists, full.artists);
        assert_eq!(b.duration, full.duration);
        assert_eq!(b.title, "Title b", "the room's title stays");
    }
    assert_eq!(up[1].thumbnail, None, "another song is left alone");
    assert_eq!(up[3].thumbnail, full.thumbnail, "bare repeat still fills");
    // Once filled, the same details change nothing. A replacement URL still applies.
    assert!(p.handle(catalog(full.clone())).is_empty());
    let mut updated = full;
    updated.thumbnail = Some("https://lh3.googleusercontent.com/replacement".into());
    let mut other = bare("c");
    other.thumbnail = Some("https://i.ytimg.com/vi/c/hq.jpg".into());
    assert_eq!(
        p.handle(host(vec![updated.clone(), other.clone()])),
        [Effect::PersistSession, Effect::StateChanged]
    );
    assert_eq!(p.queue().upcoming()[0].thumbnail, updated.thumbnail);
    assert_eq!(p.queue().upcoming()[1].thumbnail, other.thumbnail);
    assert_eq!(p.queue().upcoming()[2].thumbnail, updated.thumbnail);
}

#[test]
fn seeking_after_the_last_song_ends_sets_where_play_starts() {
    let mut p = playing(&["a"]);
    run(&mut p, tick(secs(199), t0()));
    run(&mut p, Input::AudioEnded);
    assert_eq!(p.status(), &Status::Idle);

    assert!(run(&mut p, Input::SeekTo(secs(42))).is_empty());
    // The controller ticks once more with the ended voice's position.
    run(&mut p, tick(secs(200), t0() + secs(1)));
    assert_eq!(p.session_position().position_ms, 42_000);
    assert!(!p.wants_play());
    let fx = run(&mut p, Input::Toggle);
    assert_eq!(fx, [load_at("a", secs(42)), Effect::Play]);
    assert!(run(&mut p, Input::AudioStarted).contains(&Effect::TrackStarted(track("a"))));
}

#[test]
fn ending_the_queue_or_pausing_at_track_end_emits_pause() {
    // Plain end of the last track: pauses the output (and any speaker) before going idle.
    let mut p = playing(&["a"]);
    let fx = run(&mut p, Input::AudioEnded);
    assert_eq!(p.status(), &Status::Idle);
    assert!(
        fx.contains(&Effect::Pause),
        "expected Effect::Pause: {fx:?}"
    );

    // Sleep timer's PauseAtEnd on the last track.
    let mut p = playing(&["a"]);
    run(&mut p, Input::PauseAtEnd(true));
    let fx = run(&mut p, Input::AudioEnded);
    assert_eq!(p.status(), &Status::Idle);
    assert!(
        fx.contains(&Effect::Pause),
        "expected Effect::Pause: {fx:?}"
    );

    // Sleep timer's PauseAtEnd at a radio's last song, its next page late: that page's first
    // song waits, and Play starts it, not the old one over.
    let mut p = Player::new(prefs(true, true));
    run(&mut p, radio(tracks(&["a"])));
    run(&mut p, ok("a"));
    run(&mut p, Input::AudioStarted);
    run(&mut p, Input::PauseAtEnd(true));
    run(&mut p, Input::AudioEnded);
    run(&mut p, Input::ContinuationLoaded(id("a"), tracks(&["b"])));
    assert_eq!(
        (p.status(), current(&p)),
        (&Status::Paused, Some("b".into()))
    );

    // Sleep timer's PauseAtEnd with a next track waiting.
    let mut p = playing(&["a", "b"]);
    run(&mut p, Input::PauseAtEnd(true));
    let fx = run(&mut p, Input::AudioEnded);
    assert!(
        fx.contains(&Effect::Pause),
        "expected Effect::Pause: {fx:?}"
    );
    assert!(!p.wants_play());
}
