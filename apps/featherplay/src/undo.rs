//! "Not for me" can outlive the skipped song, but never its account or room.
use std::sync::Arc;
use std::time::Duration;

use featherplay_controller::{
    catalog::Source,
    controller::{Action, TogetherView},
};
use featherplay_core::model::{LikeStatus, Track};

use crate::{State, account, menus, messages};

pub(crate) struct Undo {
    track: Track,
    restore_rating: Option<LikeStatus>,
    return_to: Option<Duration>,
    source: Arc<Source>,
    room: Option<Room>,
    guest: bool,
}

struct Room {
    code: Option<String>,
    you: Option<String>,
    host: bool,
}

impl Room {
    fn matches(&self, view: &TogetherView) -> bool {
        self.code == view.code && self.you == view.you && self.host == view.host
    }
}

impl Undo {
    fn current(&self, s: &State) -> bool {
        s.signed_in
            && !account::pending(s)
            && Arc::ptr_eq(&self.source, &s.source())
            && menus::current(s, &self.source)
            && self.guest == s.following()
            && match (&self.room, &s.rooms.view) {
                (None, None) => true,
                (Some(room), Some(view)) => room.matches(view),
                _ => false,
            }
    }

    fn restore(self: &Arc<Self>, s: &mut State) {
        // The last one can be taken back, and only once.
        let last = s.undo.take_if(|(_, last)| Arc::ptr_eq(last, self));
        if last.is_none() || !self.current(s) {
            return;
        }
        // Whoever has rated it since has the last word.
        if let Some(status) = self.restore_rating
            && menus::rating(s, &self.track) == LikeStatus::Dislike
            && !s.rate(&self.track, status, self.source.clone())
        {
            return;
        }
        if let Some(at) = self.return_to {
            s.send(Action::BackTo {
                track: self.track.clone(),
                at,
                source: self.source.clone(),
            });
        }
    }
}

pub(crate) fn skip(s: &mut State, mut track: Track) {
    let source = s.source();
    // The tray has no checked dislike state. It always skips, even if the
    // song is already disliked, in which case neither direction needs a write.
    let restore_rating = (track.like != LikeStatus::Dislike).then_some(track.like);
    track.like = menus::queue_rating(s, &track);
    if restore_rating.is_some() {
        if !s.rate(&track, LikeStatus::Dislike, source.clone()) {
            return;
        }
    } else if !menus::account(s, &source, "Sign in to rate songs") {
        return;
    }
    let guest = s.following();
    let at = Duration::from_millis(s.position_ms);
    // Guest transport is forwarded separately by rooms::permit.
    let sent = s.send(Action::Next);
    if s.hidden || (!sent && restore_rating.is_none()) {
        return;
    }
    let undo = Arc::new(Undo {
        track,
        restore_rating,
        // A guest only owns the rating. With no successor the station never left.
        return_to: (sent && !guest).then_some(at),
        source,
        room: s.rooms.view.as_ref().map(|v| Room {
            code: v.code.clone(),
            you: v.you.clone(),
            host: v.host,
        }),
        guest,
    });
    let act = undo.clone();
    let song = std::slice::from_ref(&undo.track);
    let message = messages::of_songs(s, song, None, &s.tr("Marked as “Not for me”"));
    s.tell(message.undo(s.tr("Undo"), move |s| act.restore(s)));
    s.undo = Some((s.messages.last(), undo));
}

pub(crate) fn invalidate(s: &mut State) {
    if let Some((told, undo)) = s.undo.take() {
        if undo.current(s) {
            s.undo = Some((told, undo));
        } else {
            s.withdraw(told);
        }
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_last_station_can_undo_not_for_me_without_restarting() {
    use LikeStatus::{Dislike, Like};
    use featherplay_core::{live::LiveState, model::VideoType};
    let mut s = crate::probe::start("mini-player", true).unwrap();
    let mut actions = s.transport.capture_actions();
    let p = s.player.as_mut().unwrap();
    p.upcoming = Default::default();
    p.queue.live = Some(LiveState::Live);
    let station = p.current.as_mut().unwrap();
    station.video_type = VideoType::Live;
    station.like = Like;
    let station = station.clone();
    skip(&mut s, station);
    assert!(matches!(
        actions.try_recv(),
        Ok(Action::RateFrom(_, Dislike, _))
    ));
    s.undo
        .clone()
        .expect("Undo for the rating")
        .1
        .restore(&mut s);
    assert!(matches!(
        actions.try_recv(),
        Ok(Action::RateFrom(_, Like, _))
    ));
    assert!(actions.is_empty());
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn undo_restores_the_original_rating_and_position_only_once_in_the_same_session() {
    use LikeStatus::{Dislike, Like};
    use featherplay_controller::controller::UiEvent;

    let mut s = crate::probe::start("mini-player", true).unwrap();
    let mut actions = s.transport.capture_actions();
    let mut song = s.current().unwrap().clone();
    song.like = Like;
    let source = s.source();
    s.position_ms = 2750;
    skip(&mut s, song.clone());
    assert!(
        matches!(actions.try_recv(), Ok(Action::RateFrom(id, Dislike, origin))
        if id == song.id && Arc::ptr_eq(&source, &origin))
    );
    assert!(matches!(actions.try_recv(), Ok(Action::Next)));
    let undo = s.undo.clone().unwrap().1;
    s.position_ms = 0;
    undo.restore(&mut s);
    undo.restore(&mut s);
    assert!(
        matches!(actions.try_recv(), Ok(Action::RateFrom(id, Like, origin))
        if id == song.id && Arc::ptr_eq(&source, &origin))
    );
    assert!(
        matches!(actions.try_recv(), Ok(Action::BackTo { track, at, source: origin })
        if track == song && at == Duration::from_millis(2750) && Arc::ptr_eq(&source, &origin))
    );
    assert!(actions.is_empty());

    // Whoever has liked it since keeps that, and gets the song back all the same.
    skip(&mut s, song.clone());
    s.event(UiEvent::RatingResult(song.id.clone(), Some(Dislike)));
    assert!(s.rate(&song, Like, s.source()));
    s.event(UiEvent::RatingResult(song.id.clone(), Some(Like)));
    s.undo.clone().unwrap().1.restore(&mut s);
    let rated = std::iter::from_fn(|| actions.try_recv().ok()).filter_map(|a| match a {
        Action::RateFrom(_, to, _) => Some(Some(to)),
        Action::BackTo { .. } => Some(None),
        _ => None,
    });
    assert_eq!(rated.collect::<Vec<_>>(), [Some(Dislike), Some(Like), None]);

    song.like = Dislike;
    s.event(UiEvent::RatingResult(song.id.clone(), Some(Dislike)));
    skip(&mut s, song.clone());
    assert!(matches!(actions.try_recv(), Ok(Action::Next)));
    undo.restore(&mut s);
    assert!(actions.is_empty());
    s.undo.clone().unwrap().1.restore(&mut s);
    assert!(
        matches!(actions.try_recv(), Ok(Action::BackTo { source: origin, .. })
        if Arc::ptr_eq(&source, &origin))
    );
    assert!(actions.is_empty());

    skip(&mut s, song);
    assert!(matches!(actions.try_recv(), Ok(Action::Next)));
    let stale = s.undo.clone().unwrap().1;
    // The catalogue can change before the window receives its account event.
    s.transport.catalog.set(Source::Unreachable);
    let request = s.transport.catalog.request_play();
    stale.restore(&mut s);
    assert!(s.transport.catalog.still_wanted(request));
    assert!(actions.is_empty());

    s.transport.catalog.set((*source).clone());
    s.event(UiEvent::Account { signed_in: true });
    stale.restore(&mut s);
    assert!(s.undo.is_none());
    assert!(actions.is_empty());
}
