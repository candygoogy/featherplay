//! What happens when a list (not a radio) runs out: autoplay continues into a radio of its
//! last track, or the list restarts from the top.

use featherplay_core::failure::Failure;
use featherplay_core::model::{LikeStatus, RepeatMode, Session, Track};
use featherplay_core::player::{Effect, Input, ListEnd, More, PlaybackPrefs, Player, Status};

use crate::support::{current, id, ok, track, tracks, upcoming};

fn prefs(list_end: ListEnd) -> PlaybackPrefs {
    PlaybackPrefs {
        list_end,
        ..crate::support::prefs()
    }
}

fn list(ids: &[&str], start: usize) -> Input {
    Input::PlayTracks {
        tracks: tracks(ids),
        start,
        radio: false,
    }
}

fn fetches(fx: &[Effect]) -> Vec<String> {
    fx.iter()
        .filter_map(|e| match e {
            Effect::FetchContinuation(id) => Some(id.0.clone()),
            _ => None,
        })
        .collect()
}

/// A player in `list_end` mode, playing `ids` (a list) from `start`, audible.
fn playing(list_end: ListEnd, ids: &[&str], start: usize) -> (Player, Vec<Effect>) {
    let mut p = Player::new(prefs(list_end));
    let mut fx = p.handle(list(ids, start));
    fx.extend(p.handle(ok(ids[start])));
    fx.extend(p.handle(Input::AudioStarted));
    (p, fx)
}

#[test]
fn a_list_asks_for_autoplay_five_songs_before_its_end() {
    let (mut p, fx) = playing(ListEnd::Autoplay, &["a", "b", "c", "d", "e", "f", "g"], 0);
    assert!(fetches(&fx).is_empty());
    let fx = p.handle(Input::Next);
    assert_eq!(fetches(&fx), ["g"]);
}

#[test]
fn a_list_asks_for_autoplay_only_once() {
    let (mut p, mut fx) = playing(ListEnd::Autoplay, &["a", "b", "c"], 0);
    fx.extend(p.handle(Input::Next));
    fx.extend(p.handle(Input::Previous));
    fx.extend(p.handle(Input::Next));
    assert_eq!(fetches(&fx), ["c"]);
}

/// Next, or the end, on the last song of a list, by the list-end setting: autoplay goes on
/// into its radio (here already loaded), Restart to the top, Stop stays.
#[test]
fn the_last_song_of_a_list_leads_on_by_the_setting() {
    use Input::{AudioEnded, Next};
    let cases = [
        ("autoplay, Next", ListEnd::Autoplay, Next, "x"),
        ("autoplay, the end", ListEnd::Autoplay, AudioEnded, "x"),
        ("restart, Next", ListEnd::Restart, Next, "a"),
        ("restart, the end", ListEnd::Restart, AudioEnded, "a"),
        ("stop, Next", ListEnd::Stop, Next, "c"),
    ];
    for (case, list_end, input, want) in cases {
        let (mut p, fx) = playing(list_end, &["a", "b", "c"], 2);
        let autoplay = list_end == ListEnd::Autoplay;
        if autoplay {
            assert_eq!(fetches(&fx), ["c"], "{case}");
            p.handle(Input::ContinuationLoaded(id("c"), tracks(&["x", "y"])));
            assert_eq!(upcoming(&p), ["x", "y"], "{case}");
            assert_eq!(p.queue().autoplay_start(), Some(0), "{case}");
        } else {
            assert!(fetches(&fx).is_empty(), "{case}: fetched autoplay");
        }
        assert!(
            !p.queue().current_is_autoplay(),
            "{case}: still in the list"
        );
        p.handle(input);
        assert_eq!(current(&p).as_deref(), Some(want), "{case}");
        assert_eq!(p.queue().current_is_autoplay(), autoplay, "{case}");
        assert!(p.wants_play(), "{case}: plays on");
    }
}

#[test]
fn next_while_autoplay_is_on_its_way_waits_for_it() {
    let (mut p, _) = playing(ListEnd::Autoplay, &["a", "b", "c"], 2);
    p.handle(Input::Next);
    assert_eq!(p.status(), &Status::Loading);
    p.handle(Input::ContinuationLoaded(id("c"), tracks(&["x"])));
    assert_eq!(current(&p).as_deref(), Some("x"));
}

#[test]
fn play_next_does_not_wait_for_a_late_autoplay_page() {
    for paused in [false, true] {
        let (mut p, _) = playing(ListEnd::Autoplay, &["a"], 0);
        p.handle(Input::AudioEnded);
        if paused {
            p.handle(Input::Toggle);
        }
        let fx = p.handle(Input::PlayNext(track("mine")));
        assert!(fx.contains(&Effect::Resolve(id("mine"))), "{fx:?}");
        assert!(p.queue().undoable().is_none());
        assert_eq!(p.handle(ok("mine")).contains(&Effect::Play), !paused);
        p.handle(Input::ContinuationLoaded(id("a"), tracks(&["more"])));
        assert_eq!(current(&p).as_deref(), Some("mine"));
        assert_eq!(upcoming(&p), ["more"]);
    }
}

#[test]
fn ending_autoplay_while_waiting_also_pauses_the_output() {
    let (mut p, _) = playing(ListEnd::Autoplay, &["a"], 0);
    p.handle(Input::SetLike(id("a"), LikeStatus::Dislike));
    p.handle(Input::AudioEnded);
    let fx = p.handle(Input::SetPrefs(prefs(ListEnd::Restart)));
    assert_eq!(p.status(), &Status::Idle);
    assert!(fx.contains(&Effect::Pause), "{fx:?}");
}

#[test]
fn previous_can_restart_the_last_song_while_autoplay_is_late() {
    let (mut p, _) = playing(ListEnd::Autoplay, &["a"], 0);
    p.handle(Input::Next);
    let fx = p.handle(Input::Previous);
    assert!(fx.contains(&Effect::Play), "{fx:?}");
    p.handle(Input::ContinuationLoaded(id("a"), tracks(&["more"])));
    assert_eq!(current(&p).as_deref(), Some("a"));
    assert_eq!(upcoming(&p), ["more"]);
}

#[test]
fn a_failed_autoplay_leaves_the_end_as_it_was() {
    let (mut p, _) = playing(ListEnd::Autoplay, &["a", "b", "c"], 2);
    p.handle(Input::ContinuationLoaded(id("c"), Vec::new()));
    let fx = p.handle(Input::Next);
    assert_eq!((current(&p).as_deref(), fetches(&fx).len()), (Some("c"), 0));
}

#[test]
fn repeat_all_restarts_the_list_without_autoplay() {
    let mut p = Player::new(prefs(ListEnd::Autoplay));
    p.handle(Input::SetRepeat(RepeatMode::All));
    let fx = p.handle(list(&["a", "b", "c"], 2));
    assert!(fetches(&fx).is_empty());
}

#[test]
fn switching_to_repeat_all_or_restart_drops_unplayed_autoplay_songs() {
    for (case, input) in [
        ("repeat all", Input::SetRepeat(RepeatMode::All)),
        ("restart", Input::SetPrefs(prefs(ListEnd::Restart))),
    ] {
        let (mut p, _) = playing(ListEnd::Autoplay, &["a", "b", "c"], 2);
        p.handle(Input::ContinuationLoaded(id("c"), tracks(&["x", "y"])));
        assert_eq!(upcoming(&p), ["x", "y"], "{case}: before the switch");
        p.handle(input);
        assert!(upcoming(&p).is_empty(), "{case}: autoplay songs left");
        assert_eq!(p.ahead(1), [id("a")], "{case}");
    }
}

#[test]
fn shuffle_asks_for_autoplay_after_the_last_song_it_will_play() {
    let mut p = Player::new(prefs(ListEnd::Autoplay));
    p.handle(Input::SetShuffle(true));
    let mut fx = p.handle(list(&["a", "b", "c", "d"], 0));
    let first = current(&p).unwrap_or_default();
    fx.extend(p.handle(ok(&first)));
    fx.extend(p.handle(Input::AudioStarted));
    fx.extend(p.handle(Input::Next));
    let last = upcoming(&p).last().cloned();
    assert_eq!(fetches(&fx), Vec::from_iter(last));
}

#[test]
fn a_radio_continues_whatever_the_list_end_setting() {
    let mut p = Player::new(prefs(ListEnd::Restart));
    let fx = p.handle(Input::PlayTracks {
        tracks: tracks(&["a", "b"]),
        start: 0,
        radio: true,
    });
    assert_eq!(fetches(&fx), ["b"]);
}

/// Clear undone: the songs are back, the list's late page behind the rest of the list, and
/// once it was undone it cannot be again.
#[test]
fn a_cleared_queue_comes_back_with_its_late_page() {
    let mut player = Player::new(prefs(ListEnd::Stop));
    player.handle(Input::PlayTracks {
        tracks: tracks(&["a", "b", "c"]),
        start: 0,
        radio: false,
    });
    player.handle(Input::Enqueue(tracks(&["last"])));
    player.handle(Input::ClearUpcoming);
    player.handle(Input::ExtendList {
        tracks: tracks(&["d", "e"]),
        mix: false,
    });
    assert!(player.queue().upcoming().is_empty());
    player.handle(Input::UndoUpcoming);
    let back = ["b", "c", "d", "e", "last"];
    assert_eq!(upcoming(&player), back);
    player.handle(Input::UndoUpcoming);
    assert_eq!(upcoming(&player), back);

    // Another list has nothing of this one's.
    player.handle(Input::ClearUpcoming);
    player.handle(Input::PlayTracks {
        tracks: tracks(&["x", "y"]),
        start: 0,
        radio: false,
    });
    player.handle(Input::UndoUpcoming);
    assert_eq!(upcoming(&player), ["y"]);
}

/// Songs that could not be had are asked for again only when the user says so.
#[test]
fn a_continuation_that_failed_is_asked_for_again_on_request() {
    let mut p = Player::new(prefs(ListEnd::Stop));
    p.handle(Input::PlayTracks {
        tracks: tracks(&["a"]),
        start: 0,
        radio: true,
    });
    assert_eq!(p.more(), More::Loading);
    p.handle(Input::ContinuationLoaded(id("a"), Vec::new()));
    assert_eq!(p.more(), More::Failed);
    let asked = p.handle(Input::RetryContinuation);
    assert_eq!(fetches(&asked), ["a"]);
    assert_eq!(p.more(), More::Loading);
    let page: Vec<Track> = (0..9).map(|i| track(&format!("n{i}"))).collect();
    p.handle(Input::ContinuationLoaded(id("a"), page));
    assert_eq!(p.more(), More::Nothing);
}

fn numbered(prefix: &str, n: usize) -> Vec<Track> {
    (1..=n).map(|i| track(&format!("{prefix}{i}"))).collect()
}

/// A song picked in search is a radio of its own. With Repeat All it plays again and again.
#[test]
fn repeat_all_plays_a_picked_song_again_and_adds_nothing() {
    for early in [true, false] {
        let mut p = Player::new(prefs(ListEnd::Autoplay));
        if early {
            p.handle(Input::SetRepeat(RepeatMode::All));
        }
        let mut fx = p.handle(Input::PlayTracks {
            tracks: tracks(&["s"]),
            start: 0,
            radio: true,
        });
        fx.extend(p.handle(ok("s")));
        fx.extend(p.handle(Input::AudioStarted));
        assert_eq!(fetches(&fx).len(), usize::from(!early));
        if !early {
            // The answer is on its way when Repeat is pressed.
            p.handle(Input::SetRepeat(RepeatMode::All));
            p.handle(Input::ContinuationLoaded(id("s"), tracks(&["x", "y"])));
        }
        for _ in 0..3 {
            assert!(upcoming(&p).is_empty(), "{:?}", upcoming(&p));
            assert_eq!(p.ahead(1), [id("s")]);
            let mut fx = p.handle(Input::AudioEnded);
            fx.extend(p.handle(Input::AudioStarted));
            assert_eq!(current(&p).as_deref(), Some("s"));
            assert!(p.wants_play() && fetches(&fx).is_empty());
        }
    }
}

/// The button goes from Off over All to One. What was to come is there again after it, in the
/// same order: for a radio and a list, shuffled, and with a restart or a song in between.
#[test]
fn passing_repeat_all_keeps_the_songs_that_were_to_come() {
    for case in 0..16 {
        let [radio, shuffled, restarts, goes_on] = [1, 2, 4, 8].map(|bit| case & bit != 0);
        let mut p = Player::new(prefs(ListEnd::Autoplay));
        p.handle(Input::PlayTracks {
            tracks: tracks(&["a", "b", "c", "d"]),
            start: 0,
            radio,
        });
        p.handle(Input::ContinuationLoaded(id("d"), numbered("x", 9)));
        p.handle(Input::SetShuffle(shuffled));
        let mut before = upcoming(&p);
        assert_eq!(before.len(), 12);

        p.handle(Input::SetRepeat(RepeatMode::All));
        let own: Vec<_> = before.iter().filter(|s| !s.starts_with('x')).collect();
        assert_eq!(upcoming(&p).iter().collect::<Vec<_>>(), own);
        if goes_on {
            p.handle(Input::Next);
            let current = current(&p).unwrap();
            before.retain(|s| *s != current);
        }
        if restarts {
            let session = p.session();
            p = Player::new(prefs(ListEnd::Autoplay));
            p.handle(Input::Restore(session));
            assert!(upcoming(&p).iter().all(|s| !s.starts_with('x')));
        }
        for mode in [RepeatMode::One, RepeatMode::Off] {
            let fx = p.handle(Input::SetRepeat(mode));
            assert_eq!(upcoming(&p), before, "case {case}, {mode:?}");
            assert!(fetches(&fx).is_empty(), "case {case}, {mode:?}");
        }
        p.handle(Input::SetShuffle(false));
        let mut own = tracks(&["b", "c", "d"]);
        own.retain(|t| before.contains(&t.id.0));
        own.extend(numbered("x", 9));
        let own: Vec<_> = own.into_iter().map(|t| t.id.0).collect();
        assert_eq!(upcoming(&p), own, "case {case}: the queued order");
    }
}

/// Far into a radio, what goes round is what the listener chose: the song it was started from
/// and those put in the queue. Up next has exactly those.
#[test]
fn repeat_all_in_a_radio_goes_round_what_was_chosen() {
    let mut p = Player::new(prefs(ListEnd::Stop));
    p.handle(Input::PlayTracks {
        tracks: tracks(&["s"]),
        start: 0,
        radio: true,
    });
    p.handle(Input::ContinuationLoaded(id("s"), numbered("x", 9)));
    p.handle(Input::Next);
    p.handle(Input::Next);
    p.handle(Input::Enqueue(tracks(&["put"])));
    p.handle(Input::SetRepeat(RepeatMode::All));
    assert_eq!(current(&p).as_deref(), Some("x2"), "it plays to its end");
    assert_eq!(upcoming(&p), ["put"]);
    assert_eq!(p.ahead(3), [id("put"), id("s")]);
    p.handle(Input::Previous);
    assert_eq!(current(&p).as_deref(), Some("x1"));
    assert_eq!(upcoming(&p), ["put"]);
    for want in ["put", "s", "put", "s"] {
        p.handle(Input::Next);
        assert_eq!(current(&p).as_deref(), Some(want));
    }
    assert_eq!(upcoming(&p), ["put"]);
    p.handle(Input::SetRepeat(RepeatMode::Off));
    let back = ["x2", "put", "x3", "x4", "x5", "x6", "x7", "x8", "x9"];
    assert_eq!(upcoming(&p), back);
}

/// One song that can't play, and nothing else to go on to: a few tries, and no requests.
#[test]
fn repeat_all_gives_up_on_a_picked_song_that_does_not_play() {
    let mut p = Player::new(prefs(ListEnd::Autoplay));
    p.handle(Input::SetRepeat(RepeatMode::All));
    let mut fx = p.handle(Input::PlayTracks {
        tracks: tracks(&["s"]),
        start: 0,
        radio: true,
    });
    let mut tries = 0;
    while fx.iter().any(|e| matches!(e, Effect::Resolve(_))) {
        assert!(fetches(&fx).is_empty());
        tries += 1;
        assert!(tries < 10, "tried for ever");
        fx = p.handle(Input::Resolved {
            id: id("s"),
            result: Err(Failure::other("no sound".to_owned())),
        });
    }
    assert!(matches!(p.status(), Status::Stopped(_)), "{:?}", p.status());
}

/// What the controller leaves on the disk: all of it after another revision, else the place.
fn save(p: &Player, disk: &mut Option<(u64, Session)>) {
    let revision = p.queue().revision();
    match disk {
        Some((saved, session)) if *saved == revision => {
            session.set_position(p.session_position());
        }
        _ => *disk = Some((revision, p.session())),
    }
}

/// Songs that rest are saved with the queue, so whatever changes them or their places does
/// so on the disk too: they don't come back after a restart once Autoplay went off.
#[test]
fn what_is_saved_has_the_songs_that_rest_as_they_are() {
    use Input::{Next, Previous, SetPrefs, SetRepeat, SetShuffle};
    let all = || SetRepeat(RepeatMode::All);
    let off = || SetRepeat(RepeatMode::Off);
    let cases = [
        vec![all(), SetPrefs(prefs(ListEnd::Restart)), off()],
        vec![SetShuffle(true), all(), Next, Previous, off()],
        vec![SetShuffle(true), all(), Next, Next, SetShuffle(false)],
        vec![all(), Next, Next, Next, Next, Previous],
    ];
    for (case, inputs) in cases.into_iter().enumerate() {
        let mut p = Player::new(prefs(ListEnd::Autoplay));
        p.handle(list(&["a", "b", "c"], 0));
        p.handle(Input::ContinuationLoaded(id("c"), numbered("x", 4)));
        let mut disk = None;
        save(&p, &mut disk);
        for (step, input) in inputs.into_iter().enumerate() {
            p.handle(input);
            save(&p, &mut disk);
            let (_, session) = disk.as_ref().unwrap();
            assert_eq!(*session, p.session(), "case {case}, step {step}");
        }
    }
}

/// The listener's edits, while autoplay's songs rest among theirs, leave those in their order.
#[test]
fn songs_that_rest_keep_their_order_through_edits() {
    let start = || {
        let mut p = Player::new(prefs(ListEnd::Autoplay));
        p.handle(Input::PlayTracks {
            tracks: tracks(&["a"]),
            start: 0,
            radio: true,
        });
        p.handle(Input::ContinuationLoaded(id("a"), numbered("x", 4)));
        for (song, row) in [("m1", 1), ("m2", 3)] {
            p.handle(Input::Insert {
                tracks: tracks(&[song]),
                row: Some(row),
            });
        }
        assert_eq!(upcoming(&p), ["x1", "m1", "x2", "m2", "x3", "x4"]);
        p.handle(Input::SetRepeat(RepeatMode::All));
        assert_eq!(upcoming(&p), ["m1", "m2"]);
        p
    };
    let back = |p: &mut Player| {
        p.handle(Input::SetRepeat(RepeatMode::Off));
        upcoming(p)
    };

    let mut p = start();
    p.handle(Input::RemoveUpcoming(vec![0]));
    p.handle(Input::UndoUpcoming);
    assert_eq!(back(&mut p), ["x1", "m1", "x2", "m2", "x3", "x4"]);

    let mut p = start();
    p.handle(Input::RemoveUpcoming(vec![0]));
    assert_eq!(back(&mut p), ["x1", "x2", "m2", "x3", "x4"]);

    let mut p = start();
    p.handle(Input::RemoveUpcoming(vec![0, 1]));
    assert_eq!(back(&mut p), ["x1", "x2", "x3", "x4"]);

    let mut p = start();
    p.handle(Input::MoveUpcoming {
        from: vec![0],
        to: 1,
    });
    assert_eq!(back(&mut p), ["x1", "m2", "x2", "m1", "x3", "x4"]);
}

/// Two damaged tracks in Repeat All must not take turns starting forever.
#[test]
fn short_starts_across_tracks_still_count_as_failures() {
    let mut p = Player::new(prefs(ListEnd::Restart));
    p.handle(Input::SetRepeat(RepeatMode::All));
    p.handle(list(&["a", "b"], 0));
    for song in ["a", "b", "a"] {
        assert_eq!(current(&p).as_deref(), Some(song));
        p.handle(ok(song));
        p.handle(Input::AudioStarted);
        assert_eq!(p.status(), &Status::Playing);
        p.handle(Input::AudioFailed {
            failure: Failure::other("broken audio"),
            position: std::time::Duration::from_secs(1),
        });
    }
    assert!(matches!(p.status(), Status::Stopped(_)), "{:?}", p.status());
    assert_eq!(current(&p).as_deref(), Some("a"));
}

/// A song that starts and breaks off at once is no better than one that never starts. One
/// that was really heard goes on however often it breaks off.
#[test]
fn a_song_that_only_ever_starts_does_not_loop() {
    use std::time::Duration;
    for repeat in [RepeatMode::All, RepeatMode::One] {
        for (heard, want) in [(1, 3), (6, 10)] {
            let mut p = Player::new(prefs(ListEnd::Autoplay));
            p.handle(Input::SetRepeat(repeat));
            let mut fx = p.handle(list(&["s"], 0));
            let (mut loads, mut now) = (0, crate::support::t0());
            while loads < 10 && fx.iter().any(|e| matches!(e, Effect::Resolve(_))) {
                loads += 1;
                p.handle(ok("s"));
                p.handle(Input::AudioStarted);
                for second in 0..=heard {
                    now += Duration::from_secs(1);
                    p.handle(Input::Tick {
                        position: Duration::from_secs(second),
                        now,
                        music_end: None,
                    });
                }
                fx = p.handle(Input::AudioFailed {
                    failure: Failure::other("broken"),
                    position: Duration::ZERO,
                });
            }
            assert_eq!(loads, want, "{repeat:?}, {heard} s heard");
        }
    }
}
