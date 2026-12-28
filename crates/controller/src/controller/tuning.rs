//! A press is an edit only once a usable answer has arrived.
use std::sync::Arc;

use super::{Controller, Msg};
use crate::catalog::Source;
use featherplay_core::player::Input;
use featherplay_core::radio::RadioPage;
use featherplay_ytm::ApiError;

#[derive(Clone, Copy)]
pub(super) struct Request {
    pub station: u64,
    pub choice: usize,
    pub number: u64,
    pub failed: bool,
}

impl Controller {
    pub(super) fn request_tune(
        &mut self,
        station: u64,
        choice: usize,
        number: u64,
        source: Arc<Source>,
    ) {
        let q = self.player.queue();
        let Some(tuning) = q.tuning().cloned() else {
            return;
        };
        if q.station() != station || choice >= tuning.choices.len() || self.together.guest_in_room()
        {
            return;
        }
        if choice == tuning.selected {
            self.tune = None;
            self.answered = self.answered.max(number);
        } else {
            self.tune = Some(Request {
                station,
                choice,
                number,
                failed: false,
            });
            let tx = self.tx.clone();
            crate::task::spawn_detached(async move {
                let result = source.tune_radio(&tuning.choices[choice], None).await;
                let _ = tx.send(Msg::Tuned(number, source, result));
            });
        }
        self.push_state();
    }

    pub(super) fn tuned(
        &mut self,
        number: u64,
        source: &Source,
        result: Result<RadioPage, ApiError>,
    ) {
        let Some(request) = self.tune.take_if(|r| r.number == number && !r.failed) else {
            return;
        };
        let queue = self.player.queue();
        if self.together.guest_in_room()
            || !self.ui.catalog.accepts_write(source)
            || queue.station() != request.station
            || queue.tuning().is_none()
        {
            self.push_state();
            return;
        }
        let before = queue.undoable();
        self.answered = self.answered.max(number);
        match result {
            Ok(page) => {
                self.learn_song_versions(&page.tracks);
                self.input(Input::TuneRadio(request.choice, page));
                if let Some(edit) = self
                    .player
                    .queue()
                    .undoable()
                    .filter(|id| Some(*id) != before)
                {
                    self.undoes = Some((edit, number));
                }
            }
            Err(ApiError::AuthExpired) => self.input(Input::AuthExpired),
            Err(_) => {}
        }
        if self
            .player
            .queue()
            .tuning()
            .is_some_and(|t| t.selected != request.choice)
        {
            self.tune = Some(Request {
                failed: true,
                ..request
            });
        }
        self.push_state();
    }
}

#[cfg(all(test, feature = "test-support"))]
#[tokio::test]
async fn tuning_accepts_only_the_latest_press_for_this_station() {
    use crate::controller::{
        QueueAction,
        tests::{offline, track},
    };
    use crate::fixtures::{FixtureSet, Fixtures};
    let home = crate::test_home("tune-late");
    let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
    let fixtures = Arc::new(Fixtures::load_set(FixtureSet::Recorded).unwrap());
    let src = Arc::new(Source::Fixtures(fixtures.clone()));
    c.ui.catalog.set((*src).clone());
    let radio = fixtures.radio_page().unwrap();
    c.input(Input::PlayRadio(radio.clone(), 0));
    let station = c.player.queue().station();
    c.request_tune(station, 1, 1, src.clone());
    c.request_tune(station, 2, 2, src.clone());
    c.input(Input::PlayNext(track("mine")));
    let next = |name| {
        Ok(RadioPage::from(
            (0..7)
                .map(|i| track(&format!("{name}{i}")))
                .collect::<Vec<_>>(),
        ))
    };
    c.tuned(2, &src, next("accepted"));
    c.tuned(1, &src, next("late"));
    assert_eq!(c.player.queue().upcoming()[0].id.0, "mine");
    assert_eq!(c.player.queue().upcoming()[1].id.0, "accepted0");
    assert_eq!(c.queue_info().undo, Some(2));
    c.request_tune(station, 3, 3, src.clone());
    c.tuned(3, &src, Ok(RadioPage::default()));
    assert_eq!(c.queue_info().tuning_failed, Some(3));
    assert_eq!(c.queue_info().undo, Some(2));
    c.request_tune(station, 3, 4, src.clone());
    c.queue_action(QueueAction::Undo(2));
    c.tuned(4, &src, next("undone"));
    assert_eq!(c.queue_info().tuning.unwrap().selected, 0);
    c.request_tune(station, 3, 5, src.clone());
    c.input(Input::PlayRadio(radio, 0));
    c.tuned(5, &src, next("other"));
    assert_eq!(c.queue_info().tuning.unwrap().selected, 0);
    assert_ne!(station, c.player.queue().station());
}

#[cfg(all(test, feature = "test-support"))]
#[tokio::test]
async fn tuning_rejects_a_page_for_the_same_last_song_of_an_old_choice() {
    use crate::controller::{
        QueueAction,
        tests::{offline, track},
    };
    use crate::fixtures::{FixtureSet, Fixtures};
    let home = crate::test_home("tune-pages");
    let mut c = offline(featherplay_store::Paths::from_home(&home)).await;
    let fixtures = Arc::new(Fixtures::load_set(FixtureSet::Recorded).unwrap());
    let src = Arc::new(Source::Fixtures(fixtures.clone()));
    c.ui.catalog.set((*src).clone());
    c.input(Input::PlayRadio(fixtures.radio_page().unwrap(), 0));
    let station = c.player.queue().station();
    let answer = |song: &str, cursor: &str| {
        Ok(RadioPage {
            tracks: vec![track(song), track("same")],
            continuation: Some(cursor.into()),
            tuning: None,
        })
    };
    c.request_tune(station, 1, 1, src.clone());
    c.tuned(1, &src, answer("first", "a"));
    let first = c.song_versions.continuation;
    c.request_tune(station, 2, 2, src.clone());
    c.tuned(2, &src, answer("second", "b"));
    let second = c.song_versions.continuation;
    let late = |request| Msg::Continuation(track("same").id, request, 0, answer("late", "c"));
    c.message(late(first));
    assert_eq!(c.player.queue().upcoming().len(), 2);
    assert_eq!(
        c.player.queue().tuning().unwrap().continuation.as_deref(),
        Some("b")
    );
    c.queue_action(QueueAction::Undo(2));
    c.message(late(second));
    assert_eq!(c.player.queue().upcoming().len(), 2);
    assert_eq!(
        c.player.queue().tuning().unwrap().continuation.as_deref(),
        Some("a")
    );

    // The last song runs out before the replacement arrives.
    let waiting = c.song_versions.continuation;
    for _ in 0..3 {
        c.input(Input::Next);
    }
    assert_eq!(c.player.queue().current().unwrap().id.0, "same");
    assert_eq!(c.player.more(), featherplay_core::player::More::Loading);
    c.request_tune(station, 2, 3, src.clone());
    c.tuned(3, &src, answer("replacement", "d"));
    c.message(late(waiting));
    assert_eq!(c.player.queue().current().unwrap().id.0, "replacement");
    assert!(c.player.wants_play());
    assert!(c.player.queue().upcoming().is_empty());
    assert_eq!(
        c.player.queue().tuning().unwrap().continuation.as_deref(),
        Some("d")
    );
}
