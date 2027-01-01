use super::{
    Controller, Input, Instant, Player, ResolveError, Streams, SystemTime, TrackId, waits_to_play,
};
use crate::controller::notice;

/// Queue movement only. Picking a song and retrying it both ask afresh.
#[derive(Clone, Copy)]
pub(in crate::controller) enum Direction {
    Forward,
    Back,
}

impl Direction {
    pub(in crate::controller) fn for_input(input: &Input) -> Option<Self> {
        match input {
            Input::Previous => Some(Self::Back),
            Input::Next
            | Input::SkipUnplayable
            | Input::AudioEnded
            | Input::AudioJoined
            | Input::AudioFailed { .. }
            | Input::Resolved { result: Err(_), .. }
            | Input::ContinuationLoaded(..)
            | Input::RadioLoaded(..) => Some(Self::Forward),
            _ => None,
        }
    }
}

impl Streams {
    /// Preloads and paused loads can use the same answer. A direct play asks again.
    pub(super) fn unavailable_for(&self, player: &Player, id: &TrackId) -> Option<ResolveError> {
        if waits_to_play(player, id) {
            return None;
        }
        let why = self.known_unavailable(id, Instant::now())?;
        Some(ResolveError::Unavailable(why.to_string()))
    }
}

impl Controller {
    /// Let the player count the failure and decide whether to stop. A guest
    /// follows the host and may still find another copy of the room's song.
    pub(in crate::controller) fn unavailable_on_move(
        &self,
        id: &TrackId,
        direction: Direction,
    ) -> Option<Input> {
        if !waits_to_play(&self.player, id)
            || self.together.guest_in_room()
            || self.player.rate_limit(id, SystemTime::now()).is_some()
        {
            return None;
        }
        let why = self.streams.known_unavailable(id, Instant::now())?;
        if matches!(direction, Direction::Back)
            && self.player.queue().goes_back(self.player.position())
        {
            return Some(Input::Previous);
        }
        let failure = ResolveError::Unavailable(why.to_owned());
        Some(Input::Resolved {
            id: id.clone(),
            result: Err(notice::failure(&failure)),
        })
    }
}

#[cfg(all(test, feature = "test-support"))]
mod tests {
    use super::super::tests::{HOURS, id, stream};
    use crate::controller::{
        Controller, Msg, stream_info,
        tests::{offline, track},
    };
    use featherplay_core::model::RepeatMode;
    use featherplay_core::player::{Input, Status};
    use featherplay_streams::ResolveError;
    use std::time::SystemTime;

    const COUNTRY: &str =
        "UNPLAYABLE: The uploader has not made this video available in your country";
    const PROCESSING: &str = "UNPLAYABLE: We're processing this video. Check back later.";

    async fn queue(start: usize, answer: ResolveError) -> (crate::TestHome, Controller) {
        let home = crate::test_home("skip-unavailable");
        let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
        let tracks = ["a", "b", "c"].map(track);
        let first = tracks[start].id.clone();
        c.player.handle(Input::PlayTracks {
            tracks: tracks.into(),
            start,
            radio: false,
        });
        c.player.handle(Input::Resolved {
            id: first,
            result: Ok(stream_info(&stream(HOURS))),
        });
        c.player.handle(Input::AudioStarted);
        c.streams.want(&id("b"), SystemTime::now());
        let resolve = c.streams.resolve_of(&id("b")).unwrap();
        c.message(Msg::Resolved(id("b"), resolve, Err(answer)));
        (home, c)
    }

    #[tokio::test]
    async fn next_and_the_end_pass_a_recent_refusal_but_a_pick_retries() {
        for action in [
            Input::Next,
            Input::AudioEnded,
            Input::SkipUnplayable,
            Input::SkipTo(0),
            Input::PlayTracks {
                tracks: vec![track("b")],
                start: 0,
                radio: false,
            },
        ] {
            let (_home, mut c) = queue(0, ResolveError::Unavailable(COUNTRY.into())).await;
            let picked = matches!(action, Input::SkipTo(_) | Input::PlayTracks { .. });
            c.input(action);
            assert_eq!(c.streams.resolve_of(&id("b")).is_some(), picked);
            assert_eq!(
                c.player.resolving(),
                Some(&id(if picked { "b" } else { "c" }))
            );
        }
        let (_home, mut c) = queue(0, ResolveError::Unavailable(COUNTRY.into())).await;
        c.streams.unavailable.front_mut().unwrap().1 -= super::super::UNAVAILABLE_FOR;
        c.input(Input::Next);
        assert!(c.streams.resolve_of(&id("b")).is_some());

        for error in [
            ResolveError::Network("connection reset".into()),
            ResolveError::Network("HTTP 429".into()),
            ResolveError::BotCheck {
                signed_in: true,
                message: "Sign in".into(),
            },
            ResolveError::AgeRestricted {
                signed_in: false,
                message: "Sign in".into(),
            },
        ] {
            let (_home, c) = queue(0, error).await;
            assert!(
                c.streams
                    .known_unavailable(&id("b"), std::time::Instant::now())
                    .is_none()
            );
        }
    }

    #[tokio::test]
    async fn previous_continues_backwards_over_an_unfinished_upload() {
        let (_home, mut c) = queue(2, ResolveError::Unavailable(PROCESSING.into())).await;
        c.input(Input::Previous);
        assert_eq!(c.player.resolving(), Some(&id("a")));
        assert!(c.streams.resolve_of(&id("b")).is_none());
    }

    #[tokio::test]
    async fn a_refused_queue_stops_and_play_retries_even_with_repeat() {
        for repeat in [RepeatMode::Off, RepeatMode::One, RepeatMode::All] {
            let (_home, mut c) = queue(0, ResolveError::Unavailable(COUNTRY.into())).await;
            c.player.handle(Input::SetRepeat(repeat));
            for name in ["a", "c"] {
                c.streams.unavailable(&id(name), PROCESSING);
            }
            c.input(Input::Next);
            assert!(
                matches!(c.player.status(), Status::Stopped(_)),
                "{repeat:?}"
            );
            let stopped = c.player.queue().current().unwrap().id.clone();
            assert!(c.streams.resolve_of(&stopped).is_none());
            c.input(Input::Toggle);
            assert!(c.streams.resolve_of(&stopped).is_some());
        }
    }
}
