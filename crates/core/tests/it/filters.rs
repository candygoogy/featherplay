//! Listening filters in the player: blocked artists and "Skip explicit songs" are passed
//! over when moving on, as disliked songs are; one started directly still plays.

use featherplay_core::filters::ListenFilters;
use featherplay_core::model::{ArtistRef, Track};
use featherplay_core::player::{Effect, Input, More, Player, Status};

use crate::support::{current, id, ok, prefs, resolves, run, track};

fn by(s: &str, artist: &str) -> Track {
    Track {
        artists: vec![ArtistRef {
            id: None,
            name: artist.into(),
        }],
        ..track(s)
    }
}

fn blocking(artist: &str) -> ListenFilters {
    let mut f = ListenFilters::default();
    f.block(ArtistRef {
        id: None,
        name: artist.into(),
    });
    f
}

fn playing(p: &mut Player, tracks: Vec<Track>, start: usize, radio: bool) {
    let first = tracks[start].id.0.clone();
    run(
        p,
        Input::PlayTracks {
            tracks,
            start,
            radio,
        },
    );
    run(p, ok(&first));
    run(p, Input::AudioStarted);
}

#[test]
fn moving_on_passes_over_a_blocked_artist_and_explicit_songs() {
    let mut p = Player::new(prefs());
    run(
        &mut p,
        Input::SetFilters(ListenFilters {
            skip_explicit: true,
            ..blocking("X")
        }),
    );
    let explicit = Track {
        explicit: true,
        ..track("c")
    };
    playing(
        &mut p,
        vec![track("a"), by("b", "x"), explicit, track("d")],
        0,
        false,
    );
    run(&mut p, Input::AudioEnded);
    assert_eq!(current(&p).as_deref(), Some("d"));
}

#[test]
fn a_blocked_song_started_directly_still_plays() {
    let mut p = Player::new(prefs());
    run(&mut p, Input::SetFilters(blocking("X")));
    let fx = run(
        &mut p,
        Input::PlayTracks {
            tracks: vec![track("a"), by("b", "X")],
            start: 1,
            radio: false,
        },
    );
    assert_eq!(resolves(&fx), ["b"]);
}

#[test]
fn blocking_the_next_tracks_artist_moves_the_preload_on() {
    let mut p = Player::new(prefs());
    playing(&mut p, vec![track("a"), by("b", "X"), track("c")], 0, false);
    let fx = run(&mut p, Input::SetFilters(blocking("X")));
    assert_eq!(resolves(&fx), ["c"]);
    let fx = run(&mut p, Input::SetFilters(ListenFilters::default()));
    assert_eq!(resolves(&fx), ["b"]);
}

#[test]
fn a_long_blocked_tail_does_not_end_the_radio_before_its_first_page() {
    for later in [false, true] {
        let mut p = Player::new(prefs());
        if !later {
            run(&mut p, Input::SetFilters(blocking("X")));
        }
        let mut songs = vec![track("a")];
        songs.extend((0..6).map(|i| by(&format!("x{i}"), "X")));
        playing(&mut p, songs, 0, true);
        if later {
            run(&mut p, Input::SetFilters(blocking("X")));
        }
        run(&mut p, Input::AudioEnded);
        assert_eq!(p.status(), &Status::Loading);
        let mut page = vec![track("b")];
        page.extend((6..11).map(|i| by(&format!("x{i}"), "X")));
        let fx = run(&mut p, Input::ContinuationLoaded(id("x5"), page));
        assert_eq!(current(&p).as_deref(), Some("b"));
        assert!(fx.contains(&Effect::FetchContinuation(id("x10"))));
    }
}

fn blocked_autoplay() -> (Player, Vec<Effect>) {
    use featherplay_core::player::{ListEnd, PlaybackPrefs};
    let mut p = Player::new(PlaybackPrefs {
        list_end: ListEnd::Autoplay,
        ..prefs()
    });
    playing(&mut p, vec![track("a")], 0, false);
    let batch = (0..6).map(|i| by(&format!("x{i}"), "X")).collect();
    run(&mut p, Input::ContinuationLoaded(id("a"), batch));
    let mut fx = run(&mut p, Input::SetFilters(blocking("X")));
    fx.extend(run(&mut p, Input::AudioEnded));
    (p, fx)
}

#[test]
fn blocking_an_accepted_autoplay_page_asks_for_more() {
    let (mut p, fx) = blocked_autoplay();
    assert!(fx.contains(&Effect::FetchContinuation(id("x5"))), "{fx:?}");
    assert_eq!(p.more(), More::Loading);
    run(
        &mut p,
        Input::ContinuationLoaded(id("x5"), vec![track("b")]),
    );
    assert_eq!(current(&p).as_deref(), Some("b"));
    assert!(p.wants_play());
}

#[test]
fn one_more_blocked_page_stops_until_the_filters_change() {
    let (mut p, _) = blocked_autoplay();
    assert_eq!(p.status(), &Status::Loading);
    let mut fx = run(
        &mut p,
        Input::ContinuationLoaded(id("x5"), vec![by("z", "X")]),
    );
    assert!(fx.contains(&Effect::SongsSkipped));
    assert_eq!(p.status(), &Status::Idle);
    fx.extend(run(&mut p, Input::SetFilters(blocking("X"))));
    fx.extend(run(&mut p, Input::Next));
    assert!(
        !fx.iter().any(|e| matches!(e, Effect::FetchContinuation(_))),
        "{fx:?}"
    );
    assert_eq!(fx.iter().filter(|e| **e == Effect::SongsSkipped).count(), 1);
    run(&mut p, Input::SetFilters(ListenFilters::default()));
    run(&mut p, Input::SetFilters(blocking("X")));
    let fx = run(&mut p, Input::Next);
    assert!(fx.contains(&Effect::FetchContinuation(id("z"))), "{fx:?}");
}

#[test]
fn undoing_not_for_me_restores_a_song_and_lets_radio_continue() {
    use featherplay_core::model::LikeStatus;
    let mut p = Player::new(prefs());
    playing(&mut p, vec![track("a")], 0, true);
    let batch = (0..6)
        .map(|i| Track {
            like: LikeStatus::Dislike,
            ..track(&format!("x{i}"))
        })
        .collect();
    run(&mut p, Input::ContinuationLoaded(id("a"), batch));
    run(&mut p, Input::AudioEnded);
    assert_eq!(p.status(), &Status::Idle);

    run(&mut p, Input::SetLike(id("a"), LikeStatus::Like));
    assert_eq!(p.more(), More::Nothing);
    run(&mut p, Input::SetLike(id("x0"), LikeStatus::Indifferent));
    run(&mut p, Input::Next);
    assert_eq!(current(&p).as_deref(), Some("x0"));
    run(&mut p, ok("x0"));
    run(&mut p, Input::AudioStarted);
    run(&mut p, Input::AudioEnded);
    assert_eq!(p.more(), More::Loading);
}

/// A radio whose next batch is all blocked doesn't fetch batch after batch: it stops.
#[test]
fn a_radio_of_blocked_songs_stops_after_one_continuation() {
    for count in [1, 20] {
        let mut p = Player::new(prefs());
        run(&mut p, Input::SetFilters(blocking("X")));
        playing(&mut p, vec![track("a")], 0, true);
        run(&mut p, Input::AudioEnded);
        let batch = (0..count).map(|i| by(&format!("x{i}"), "X")).collect();
        let fx = run(&mut p, Input::ContinuationLoaded(id("a"), batch));
        assert_eq!(p.status(), &Status::Idle);
        assert_eq!(p.more(), More::Nothing, "{fx:?}");
        assert!(
            !fx.iter().any(|e| matches!(e, Effect::FetchContinuation(_))),
            "{fx:?}"
        );
    }
}
