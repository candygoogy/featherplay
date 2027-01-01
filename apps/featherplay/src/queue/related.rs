//! The Related tab plays an ordered radio starting at the selected row.
use std::collections::VecDeque;
use std::sync::Arc;

use featherplay_controller::catalog::Source;
use featherplay_controller::controller::{PlayingFrom, QueueAction};
use featherplay_controller::task;
use featherplay_core::model::{Track, TrackId};
use featherplay_core::radio::RadioPage;
use tokio::task::JoinHandle;

use super::{State, Tab, tab};

const CAPACITY: usize = 32;

/// The songs this account asked for, the last one at the end. Each stays through tab
/// switches, skips and replays, so it is asked for once.
#[derive(Default)]
pub(super) struct Related {
    generation: u64,
    recent: VecDeque<(TrackId, Answer)>,
    /// How often failures were let go, for the part of Home that asks as it is mounted.
    turn: u64,
}

enum Answer {
    /// It goes on when another song plays, for the way back to this one.
    Coming(JoinHandle<()>),
    Here(RadioPage),
    /// Kept while its song plays on, so that player ticks never loop requests. It may be asked
    /// for again on a later visit, once the sound comes through again, or by hand.
    Failed,
}

impl Drop for Answer {
    fn drop(&mut self) {
        if let Self::Coming(task) = self {
            task.abort();
        }
    }
}

impl Related {
    pub(super) fn reset(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.recent.clear();
    }

    fn of(&self, seed: &TrackId) -> Option<&Answer> {
        let of = self.recent.iter().find(|(id, _)| id == seed);
        of.map(|(_, answer)| answer)
    }

    fn forget(&mut self, seed: &TrackId) {
        self.recent.retain(|(id, _)| id != seed);
    }

    /// What failed may be asked for once more.
    pub(super) fn forgive(&mut self) {
        let before = self.recent.len();
        self.recent
            .retain(|(_, answer)| !matches!(answer, Answer::Failed));
        if self.recent.len() != before {
            self.turn = self.turn.wrapping_add(1);
        }
    }

    pub(super) fn turn(&self) -> u64 {
        self.turn
    }

    fn cached(&self, seed: &TrackId) -> Option<&[Track]> {
        match self.of(seed)? {
            Answer::Here(page) => Some(&page.tracks),
            _ => None,
        }
    }
}

/// Whether the answer for the song that plays is on its way.
pub(super) fn loading(s: &State) -> bool {
    let answer = s.current().and_then(|t| s.queue.related.of(&t.id));
    matches!(answer, Some(Answer::Coming(_)))
}

pub(crate) fn sync(s: &mut State) {
    request(s, false);
}

// A Home card can fit the full column only after layout. Mounting the
// column shares the Related request and never asks for a full queue.
pub(crate) fn request_for_home(s: &mut State, tx: &mut rune::Tx) {
    request(s, true);
    tx.live_only();
}

pub(super) fn unrequested(s: &State) -> bool {
    crate::controls::order::is_episode(s.current()) && !s.browse.episode_related
}

fn request(s: &mut State, column: bool) {
    if unrequested(s) || (column && crate::controls::order::is_episode(s.current())) {
        return;
    }
    if s.hidden {
        return;
    }
    let panel = s.queue_visible();
    let short = s.page == crate::Page::Home
        && (panel || column)
        && s.player.as_ref().is_some_and(|p| p.upcoming.len() < 3);
    if !(short || panel && tab(s) == Tab::Related) {
        return;
    }
    let Some(seed) = s.current().map(|t| t.id.clone()) else {
        return;
    };
    match s.queue.related.of(&seed) {
        // It is mounted once a visit, and has no Try again.
        Some(Answer::Failed) if column => s.queue.related.forget(&seed),
        Some(_) => return,
        None => {}
    }
    let source = s.source();
    if !crate::menus::current(s, &source) {
        return;
    }
    let post = s.post();
    let related = &mut s.queue.related;
    let generation = related.generation;
    if related.recent.len() == CAPACITY {
        related.recent.pop_front();
    }
    let asked = seed.clone();
    let task = task::boxed_on(&s.transport.runtime, async move {
        let tracks = source.radio_page(&seed).await.ok();
        post.send(move |s| {
            if s.queue.related.generation != generation {
                return;
            }
            if !Arc::ptr_eq(&source, &s.source()) || !crate::menus::current(s, &source) {
                // The answer to another account. This one may ask for itself.
                s.queue.related.forget(&seed);
                return;
            }
            let recent = &mut s.queue.related.recent;
            if let Some((id, answer)) = recent.iter_mut().find(|(id, _)| *id == seed) {
                *answer = tracks.map_or(Answer::Failed, |mut tracks| {
                    tracks.tracks.retain(|t| t.id != *id);
                    Answer::Here(tracks)
                });
            }
        });
    });
    related.recent.push_back((asked, Answer::Coming(task)));
}

/// The first time the answer for this song is awaited again, the next time it is here.
#[cfg(feature = "probe")]
pub(crate) fn preview_wait(s: &mut State, kept: &mut Option<RadioPage>) {
    let Some(seed) = s.current().map(|t| t.id.clone()) else {
        return;
    };
    let task = s.transport.runtime.spawn(std::future::pending());
    let recent = &mut s.queue.related.recent;
    if let Some((_, answer)) = recent.iter_mut().find(|(id, _)| *id == seed) {
        let next = kept.take().map_or(Answer::Coming(task), Answer::Here);
        if let Answer::Here(page) = &std::mem::replace(answer, next) {
            *kept = Some(page.clone());
        }
    }
}

pub(super) fn retry(s: &mut State) {
    s.browse.episode_related = true;
    let Some(seed) = s.current().map(|t| t.id.clone()) else {
        return;
    };
    if matches!(s.queue.related.of(&seed), None | Some(Answer::Failed)) {
        s.queue.related.forget(&seed);
        sync(s);
    }
}

pub(crate) fn home_rows(s: &State) -> Option<&[Track]> {
    if crate::controls::order::is_episode(s.current()) {
        return None;
    }
    s.queue.related.cached(&s.current()?.id)
}

pub(super) fn rows(s: &State) -> Option<&[Track]> {
    if s.queue_visible() {
        if tab(s) != Tab::Related {
            return None;
        }
    } else if s.page != crate::Page::Home {
        return None;
    }
    if unrequested(s) {
        return None;
    }
    s.queue.related.cached(&s.current()?.id)
}

pub(super) fn play(s: &mut State, start: usize, source: Arc<Source>) {
    let Some(tracks) = rows(s) else { return };
    let Some(seed) = s.current() else { return };
    if start >= tracks.len() || s.following() {
        return;
    }
    let from = PlayingFrom::named(s.tr("{} radio").replace("{}", &seed.display_title()));
    let Some(Answer::Here(page)) = s.queue.related.of(&seed.id) else {
        return;
    };
    let edit = if page.tuning.is_some() {
        QueueAction::RadioFrom {
            page: page.clone(),
            start,
            from,
        }
    } else {
        QueueAction::PlayFrom {
            tracks: tracks.to_vec(),
            start,
            radio: true,
            from,
        }
    };
    s.edit_queue(edit, source);
}

#[cfg(all(test, feature = "probe"))]
pub(super) fn fill(s: &mut State, songs: Vec<Track>) {
    let seed = s.current().unwrap().id.clone();
    s.queue.related.forget(&seed);
    s.queue
        .related
        .recent
        .push_back((seed, Answer::Here(songs.into())));
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use super::*;

    #[test]
    fn a_quick_radio_answer_never_flashes_a_loading_line() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-now-playing", true).unwrap();
        s.settings.nowplaying_side_open = true;
        let mut rt = crate::probe::mount(s, (1100., 800.));
        // A cover that lands lets go of the line slowly.
        crate::browse::tests::wait_for(&mut rt, "covers", |rt| crate::art::perf_ready(&rt.state));
        for reduced in [false, true] {
            rt.set_system_reduced_motion(reduced);
            rt.frame(0.);
            rt.state.post().send(|s| {
                let id = s.current().unwrap().id.clone();
                s.queue.tab = Tab::Related;
                let related = &mut s.queue.related;
                related.forget(&id);
                let task = s.transport.runtime.spawn(std::future::pending());
                related.recent.push_back((id, Answer::Coming(task)));
            });
            let key = "related-loading";
            for frame in 0..40 {
                rt.frame(1. / 60.);
                if frame < 8 {
                    assert!(
                        rt.presented(key).is_none_or(|(_, ink)| ink == 0.),
                        "reduced={reduced}, frame={frame}"
                    );
                }
            }
            assert_eq!(rt.presented(key).unwrap().1, 1.);
            rt.update(|s, _| fill(s, vec![]));
            rt.frame(1. / 60.);
            assert!(rt.presented(key).is_none());
        }
    }

    #[test]
    fn a_song_is_asked_about_once_also_on_the_way_back_to_it() {
        let mut s = crate::probe::start("now-playing", true).unwrap();
        s.settings.nowplaying_side_open = true;
        s.queue.tab = Tab::Related;
        let asked = |s: &State, seed: &TrackId| match s.queue.related.of(seed) {
            Some(Answer::Coming(task)) => task.id(),
            _ => panic!("nothing is on its way"),
        };
        let first = s.current().unwrap().clone();
        let other = s.player.as_ref().unwrap().upcoming[0].clone();
        sync(&mut s);
        let once = asked(&s, &first.id);
        for song in [&other, &first] {
            s.player.as_mut().unwrap().current = Some(song.clone());
            sync(&mut s);
            asked(&s, &song.id);
        }
        assert_eq!(asked(&s, &first.id), once);
        crate::probe::wait(&mut s, |s| Ok(!loading(s))).unwrap();
        assert!(rows(&s).is_some());

        // One that failed waits for a press.
        fail(&mut s, &first);
        sync(&mut s);
        assert!(!loading(&s) && rows(&s).is_none());
        retry(&mut s);
        crate::probe::wait(&mut s, |s| Ok(rows(s).is_some())).unwrap();
    }

    #[test]
    fn only_a_listener_can_ask_for_related_songs_on_this_episode() {
        let mut s = crate::probe::start("still-listening-now-playing", true).unwrap();
        s.settings.nowplaying_side_open = true;
        s.queue.tab = Tab::Related;
        let mut next = s.player.clone().unwrap();
        let first = s.current().unwrap().id.clone();
        sync(&mut s);
        request(&mut s, true);
        assert!(s.queue.related.of(&first).is_none());
        super::super::select(&mut s, Tab::Related);
        assert!(s.queue.related.of(&first).is_some());
        next.current = Some(next.upcoming[0].clone());
        s.event(featherplay_controller::controller::UiEvent::Player(next));
        sync(&mut s);
        assert!(s.queue.related.of(&s.current().unwrap().id).is_none());
    }

    fn fail(s: &mut State, song: &Track) {
        s.queue.related.forget(&song.id);
        let failed = (song.id.clone(), Answer::Failed);
        s.queue.related.recent.push_back(failed);
    }

    /// Home has no Try again. The states of a song that plays on ask for nothing.
    #[test]
    fn what_failed_is_asked_for_again_on_a_later_visit_or_when_the_sound_is_back() {
        use featherplay_controller::controller::UiEvent;

        let mut s = crate::probe::start("now-playing", true).unwrap();
        s.settings.nowplaying_side_open = true;
        s.queue.tab = Tab::Related;
        let player = s.player.clone().unwrap();
        let first = player.current.clone().unwrap();
        let report = |s: &mut State, song: &Track, loading: bool| {
            let mut next = player.clone();
            next.current = Some(song.clone());
            (next.playing, next.loading) = (true, loading);
            s.event(UiEvent::Player(next));
        };
        report(&mut s, &first, false);
        fail(&mut s, &first);
        for _ in 0..3 {
            report(&mut s, &first, false);
            assert!(!loading(&s));
        }
        report(&mut s, &first, true);
        assert!(!loading(&s));
        report(&mut s, &first, false);
        assert!(loading(&s));

        fail(&mut s, &first);
        report(&mut s, &player.upcoming[0], false);
        report(&mut s, &first, false);
        assert!(loading(&s));
    }
}
