//! What a hand brings from a page, over Up next and its button.
use std::cell::RefCell;

use featherplay_controller::catalog::Source;
use featherplay_controller::controller::{Action, Change, Gap, QueueAction};
use featherplay_core::model::{Track, TrackId};
use featherplay_core::queue::EntryId;
use rune::{Env, Runtime, tooling::HeadlessScopeGuard};

use super::super::picks;
use super::{ROW, put, put_items};
use crate::carry::{Carry, Lifted};
use crate::messages::undoes;
use crate::{State, probe, shell};

struct Desk {
    rt: Runtime<State>,
    _scope: HeadlessScopeGuard,
}

impl Desk {
    /// A page beside Up next, which has the songs of a radio.
    fn new(page: &str, open: bool) -> Self {
        Self::with(page, open, usize::MAX)
    }

    /// The first of these plays. None are no queue.
    fn with(page: &str, open: bool, most: usize) -> Self {
        let scope = HeadlessScopeGuard::enter();
        let mut state = probe::start(page, true).unwrap();
        // Nothing is to come but these.
        crate::preferences::save(&mut state, Change::Autoplay(false));
        let source = state.source();
        let Source::Fixtures(fixtures) = &*source else {
            unreachable!()
        };
        let mut songs = fixtures.radio().unwrap();
        songs.truncate(most);
        let n = songs.len();
        if n > 0 {
            assert!(state.play_tracks(songs, 0, state.source()));
            let ready =
                |s: &State| Ok(s.player.as_ref().is_some_and(|p| p.upcoming.len() + 1 == n));
            probe::wait(&mut state, ready).unwrap();
            // They end after 10 s, and a slow run takes longer than that.
            state.send(Action::Toggle);
            probe::wait(&mut state, |s| Ok(!s.player.as_ref().unwrap().playing)).unwrap();
        }
        state.settings.queue_open = open;
        let mut rt = shell::app(state).headless_runtime((1280., 900.), Env::new(true, 1.));
        rt.set_system_reduced_motion(true);
        rt.frame(0.);
        let mut d = Self { rt, _scope: scope };
        d.settle();
        d
    }

    fn settle(&mut self) {
        self.rt.update(|_, _| {});
        self.rt.frame(0.15);
        self.rt.frame(0.15);
    }

    fn coming(&self) -> (Vec<EntryId>, Vec<TrackId>) {
        let coming = &self.rt.state.player.as_ref().unwrap().upcoming;
        let songs = coming.iter().map(|t: &Track| t.id.clone());
        (coming.ids().to_vec(), songs.collect())
    }

    fn until(&mut self, ready: impl Fn(&State) -> bool) {
        probe::wait(&mut self.rt.state, |s| Ok(ready(s))).unwrap();
        self.settle();
    }

    fn answered(&mut self) {
        self.until(|s| s.player.as_ref().unwrap().queue.answered == s.queue.asked);
    }

    fn middle(&self, key: &str) -> (f32, f32) {
        let [x, y, w, h] = self.rt.presented(key).unwrap().0;
        (x + w * 0.5, y + h * 0.5)
    }

    fn top(&self, row: usize) -> f32 {
        self.rt.presented(&format!("upcoming-{row}")).unwrap().0[1]
    }

    /// Takes hold of this and holds it there.
    fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.rt.pointer_down(from.0, from.1);
        self.rt.pointer_move(from.0 + 12., from.1);
        self.rt.frame(1. / 60.);
        self.over(to);
    }

    fn over(&mut self, to: (f32, f32)) {
        self.rt.pointer_move(to.0, to.1);
        self.rt.frame(0.1);
        self.rt.frame(0.1);
    }

    fn let_go(&mut self, at: (f32, f32)) {
        self.rt.pointer_up(at.0, at.1);
        self.rt.frame(0.1);
    }

    /// Changes the list as something else than this hand would.
    fn edit(&mut self, edit: QueueAction) -> Vec<EntryId> {
        let source = self.rt.state.source();
        assert!(self.rt.state.edit_queue(edit, source));
        self.answered();
        self.coming().0
    }

    /// Where in the list the one new song is, once it is there.
    fn new_one(&mut self, was: &[EntryId]) -> usize {
        self.until(|s| s.player.as_ref().unwrap().upcoming.len() == was.len() + 1);
        let (new, _) = self.coming();
        let at = new.iter().position(|id| !was.contains(id)).unwrap();
        assert_eq!([&new[..at], &new[at + 1..]].concat(), was);
        at
    }

    fn said(&mut self) -> Option<String> {
        self.settle();
        self.settle();
        crate::messages::read(&self.rt)
    }

    /// The first song of the playlist, where a hand takes it.
    fn song(&self) -> (f32, f32) {
        let ([left, ..], _) = self.rt.presented("playlist-pick-0").unwrap();
        (left + 100., self.middle("playlist-pick-0").1)
    }
}

#[test]
fn a_sideways_move_keeps_the_gap_when_the_song_ends() {
    use featherplay_controller::controller::{SharedTracks, UiEvent};
    let mut d = Desk::new("playlist", true);
    let (x, y) = d.middle("upcoming-2");
    d.drag(d.song(), (x, y));
    let shown = d.rt.state.queue.over.as_ref().unwrap().gap.unwrap();
    let mut sent = d.rt.state.transport.capture_actions();
    let mut p = d.rt.state.player.clone().unwrap();
    let ids = p.upcoming.ids().to_vec();
    p.current = Some(p.upcoming[0].clone());
    p.queue.current = Some(ids[0]);
    p.upcoming = SharedTracks::numbered(p.upcoming[1..].to_vec(), ids[1..].to_vec());
    p.position = std::time::Duration::ZERO;
    d.rt.state.post().send(move |s| s.event(UiEvent::Player(p)));
    d.rt.pointer_move(x + 1., y);
    d.let_go((x + 1., y));
    let gap = std::iter::from_fn(|| sent.try_recv().ok()).find_map(|a| match a {
        Action::QueueFrom(QueueAction::Insert { gap, .. }, ..) => gap,
        _ => None,
    });
    assert_eq!(gap, Some(shown));
}

/// The rows make room where the song is over them. It goes there and nowhere
/// else, and Undo takes it out again.
#[test]
fn a_song_goes_between_the_two_it_was_let_go_between() {
    let mut d = Desk::new("playlist", true);
    let (ids, songs) = d.coming();
    let rest = [1, 2, 3].map(|i| d.top(i));
    assert!(d.rt.presented("remove-2").is_some());
    let (from, to) = (d.song(), d.middle("upcoming-2"));
    d.drag(from, to);
    let now = [1, 2, 3].map(|i| d.top(i));
    assert_eq!(now, [rest[0], rest[1] + ROW, rest[2] + ROW]);
    // The row under it offers nothing: the pointer is there for the drop.
    assert!(d.rt.presented("remove-2").is_none());
    // Beside the list there is no room for it.
    d.over((from.0, from.1 + 8.));
    assert_eq!([1, 2, 3].map(|i| d.top(i)), rest);
    d.over(to);
    d.let_go(to);
    d.until(|s| s.player.as_ref().unwrap().upcoming.len() > ids.len());
    let (new, titles) = d.coming();
    assert_eq!(new.len(), ids.len() + 1);
    assert_eq!((&new[..2], &new[3..]), (&ids[..2], &ids[2..]));
    let first = crate::browse::playlist(&d.rt.state).unwrap().tracks[0]
        .id
        .clone();
    assert_eq!(titles[2], first);
    assert!(d.said().unwrap().contains("Added to queue"));
    d.rt.click("notice-act");
    d.until(|s| s.player.as_ref().unwrap().upcoming.len() == ids.len());
    assert_eq!(d.coming(), (ids, songs));
}

#[test]
fn picked_rows_dropped_across_a_heading_do_not_overlap() {
    for reduced in [true, false] {
        for (picked, target, order) in [
            (&[2, 3][..], 4, &[0, 1, 4, 2, 3, 5][..]),
            (&[1, 2, 3], 6, &[0, 4, 5, 6, 1, 2, 3]),
            (&[2, 4, 6], 0, &[2, 4, 6, 0, 1, 3, 5]),
        ] {
            let mut d = Desk::with("playlist", true, 3);
            let song = d.rt.state.player.as_ref().unwrap().upcoming[0].clone();
            d.edit(QueueAction::PlayNextAll(vec![song.clone(); 4]));
            if order.len() == 7 {
                d.edit(QueueAction::Enqueue(vec![song]));
            }
            if !reduced {
                d.rt.set_system_reduced_motion(false);
                d.rt.state.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
            }
            for &i in picked {
                picks::pick(&mut d.rt.state, i, true, false);
            }
            d.settle();
            let tops = |d: &Desk| (0..order.len()).map(|i| d.top(i)).collect::<Vec<_>>();
            let rest = tops(&d);
            let from = d.middle(&format!("upcoming-{}", picked[0]));
            let to = d.middle(&format!("upcoming-{target}"));
            let mut sent = d.rt.state.transport.capture_actions();
            d.drag(from, to);
            assert_eq!(d.rt.state.queue.dragging.as_ref().unwrap().rows, picked);
            d.let_go(to);
            assert!(std::iter::from_fn(|| sent.try_recv().ok()).any(|a| {
                matches!(a, Action::QueueFrom(QueueAction::Move { rows, .. }, ..) if rows.len() == picked.len())
            }));
            if !reduced {
                d.settle();
                d.settle();
            }
            let rows: Vec<_> = order
                .iter()
                .map(|i| d.rt.presented(&format!("upcoming-{i}")).unwrap())
                .collect();
            assert!(rows.iter().all(|(_, ink)| *ink > 0.9), "{rows:?}");
            for pair in rows.windows(2) {
                let [_, y, _, h] = pair[0].0;
                assert!(y + h <= pair[1].0[1] + 0.1, "overlap after drop: {rows:?}");
            }
            // The controller refused the move and returned the unchanged queue.
            d.rt.update(|s, _| {
                let mut player = s.player.clone().unwrap();
                player.queue.answered = s.queue.asked;
                player.queue.refused = Some(s.queue.asked);
                s.event(featherplay_controller::controller::UiEvent::Player(player));
            });
            d.settle();
            d.settle();
            assert_eq!(tops(&d), rest);
        }
    }
}

#[test]
fn headings_stay_with_their_songs_while_a_gap_is_open() {
    let mut d = Desk::with("playlist", true, 3);
    let song = d.rt.state.player.as_ref().unwrap().upcoming[0].clone();
    d.edit(QueueAction::PlayNextAll(vec![song.clone(); 4]));
    let ids = d.edit(QueueAction::Enqueue(vec![song]));
    let headings = |d: &Desk| {
        let mut ys: Vec<_> =
            d.rt.elements()
                .into_iter()
                .filter(|e| !e.exiting && e.role == "heading" && e.path.contains("queue-slot-"))
                .map(|e| e.rect[1])
                .collect();
        ys.sort_by(f32::total_cmp);
        <[f32; 3]>::try_from(ys).unwrap()
    };
    let [first, list, last] = headings(&d);
    let rest = [0, 1, 2, 3, 4, 5, 6].map(|i| d.top(i));
    let at = |i: usize| (d.middle("upcoming-2").0, rest[i] + ROW / 2.);
    let [start, middle, boundary, across, near_end] = [0, 2, 4, 5, 6].map(at);
    let cancel = |d: &mut Desk, to| {
        d.rt.key(rune::Key::Escape.into());
        d.rt.key_up(rune::Key::Escape.into());
        d.let_go(to);
        d.settle();
        assert_eq!(headings(d), [first, list, last]);
        assert_eq!(d.coming().0, ids);
    };
    d.drag(start, across);
    assert_eq!(headings(&d), [first, list - ROW, last]);
    assert_eq!(d.top(4), rest[4] - ROW);
    cancel(&mut d, across);

    d.drag(d.song(), middle);
    assert_eq!(headings(&d), [first, list + ROW, last + ROW]);
    assert_eq!(d.top(3), rest[3] + ROW);
    d.over(start);
    assert_eq!(headings(&d), [first, list + ROW, last + ROW]);
    d.over(boundary);
    assert_eq!(headings(&d), [first, list + ROW, last + ROW]);
    d.over(near_end);
    assert_eq!(headings(&d), [first, list, last]);
    assert_eq!(d.top(6), rest[6] + ROW);
    cancel(&mut d, near_end);

    d.drag(d.song(), middle);
    let held = headings(&d);
    d.let_go(middle);
    assert_eq!(d.new_one(&ids), 2);
    assert_eq!(headings(&d), held);
}

/// The songs of an album, and of any other list, are taken there too.
#[test]
fn a_song_of_an_album_goes_where_it_is_let_go() {
    let mut d = Desk::new("album", true);
    d.until(|s| crate::browse::perf_ready(s) == Ok(true));
    let (ids, _) = d.coming();
    let song = d.rt.state.browse_song(0, 0).unwrap().id.clone();
    let from = d.middle("browse-row-0-0");
    let to = d.middle("upcoming-2");
    d.drag(from, to);
    d.let_go(to);
    assert_eq!(d.new_one(&ids), 2);
    assert_eq!(d.coming().1[2], song);
}

/// The hand rests while the list becomes another one. The place is the one
/// between the songs, and not the one on the screen.
#[test]
fn the_place_goes_with_its_songs_or_there_is_none() {
    for gone in [false, true] {
        let mut d = Desk::new("playlist", true);
        let (ids, _) = d.coming();
        let to = d.middle("upcoming-2");
        d.drag(d.song(), to);
        let edit = if gone {
            // Both of its neighbours.
            QueueAction::Remove(ids[1..3].to_vec())
        } else {
            QueueAction::PlayNextUpcoming(vec![ids[4]])
        };
        let source = d.rt.state.source();
        assert!(d.rt.state.edit_queue(edit, source));
        d.answered();
        let (now, _) = d.coming();
        let apart = |d: &Desk, i: usize| d.top(i + 1) - d.top(i);
        assert_eq!((1..now.len()).any(|i| apart(&d, i - 1) > ROW), !gone);
        d.let_go(to);
        if gone {
            assert!(d.said().unwrap().contains("Nothing was added"));
            assert_eq!(d.coming().0, now);
            continue;
        }
        d.until(|s| s.player.as_ref().unwrap().upcoming.len() > now.len());
        let (new, _) = d.coming();
        let at = new.iter().position(|id| *id == ids[2]).unwrap();
        assert_eq!((new[at - 2], at), (ids[1], 4));
        assert!(!ids.contains(&new[at - 1]));
    }
}

/// It rests below the last songs or on one of them, and the list goes away under
/// it or grows. What lies there now is not what was meant.
#[test]
fn a_hand_that_rests_keeps_its_place_at_the_end_of_the_list() {
    let mut d = Desk::with("playlist", true, 4);
    let (ids, _) = d.coming();
    let to = d.middle("upcoming-2");
    d.drag(d.song(), to);
    let left = d.edit(QueueAction::Remove(ids[1..].to_vec()));
    d.let_go(to);
    assert!(d.said().unwrap().contains("Nothing was added"));
    assert_eq!(d.coming().0, left);

    let below = (to.0, d.middle("upcoming-0").1 + 4.5 * ROW);
    d.drag(d.song(), below);
    let songs = d.rt.state.player.as_ref().unwrap().upcoming.to_vec();
    let more = d.edit(QueueAction::Enqueue([songs.clone(), songs].concat()));
    d.let_go(below);
    assert_eq!(d.new_one(&more), 1);

    // The same with nothing in it but what stands over the songs.
    let all = d.coming().0;
    d.edit(QueueAction::Remove(all));
    d.drag(d.song(), below);
    let songs = d.rt.state.player.as_ref().unwrap().current.clone();
    let more = d.edit(QueueAction::Enqueue(vec![songs.unwrap(); 2]));
    d.let_go(below);
    assert_eq!(d.new_one(&more), 0);
}

/// The list goes on under a hand that rests, by a wheel or by a touchpad. That
/// chooses another place, also once the list has changed under the hand.
#[test]
fn a_scroll_takes_the_place_along_with_the_hand() {
    for ticks in [Some(-1.), None] {
        let mut d = Desk::new("playlist", true);
        let songs = d.rt.state.player.as_ref().unwrap().upcoming.to_vec();
        let was = d.edit(QueueAction::Enqueue(vec![songs; 8].concat()));
        let to = d.middle("upcoming-3");
        d.drag(d.song(), to);
        for more in [false, true] {
            if more {
                let song = d.rt.state.current().unwrap().clone();
                d.edit(QueueAction::Enqueue(vec![song]));
            }
            for _ in 0..3 {
                let wheel = rune::WheelEvent::new(0., -60.).at(to.0, to.1);
                d.rt.wheel_event(wheel.ticks(ticks));
                d.settle();
            }
            // The room is under the hand, and no row.
            let rows = (0..was.len()).filter_map(|i| d.rt.presented(&format!("upcoming-{i}")));
            let under = |([_, y, _, h], _): &([f32; 4], f32)| (*y..y + h).contains(&to.1);
            assert!(!rows.into_iter().any(|row| under(&row)), "{ticks:?} {more}");
        }
        let was = d.coming().0;
        // The first one that made room.
        let row = |i: &usize| d.rt.presented(&format!("upcoming-{i}"));
        let below = |i: &usize| row(i).is_some_and(|([_, y, ..], _)| y > to.1);
        let at = (0..was.len()).find(below).unwrap();
        assert!(at > 8, "it did not scroll: {at}");
        d.let_go(to);
        assert_eq!(d.new_one(&was), at);
    }
}

/// The list moves by itself when songs over it go. That comes right after a turn
/// of the wheel here, and is still not the hand's doing.
#[test]
fn a_list_that_changes_right_after_a_turn_chooses_no_place() {
    let mut d = Desk::new("playlist", true);
    let songs = d.rt.state.player.as_ref().unwrap().upcoming.to_vec();
    d.edit(QueueAction::Enqueue(vec![songs; 15].concat()));
    let to = d.middle("upcoming-3");
    d.drag(d.song(), to);
    let wheel = rune::WheelEvent::new(0., -240.).at(to.0, to.1);
    d.rt.wheel_event(wheel.ticks(Some(-4.)));
    d.rt.frame(0.016);
    let ids = d.coming().0;
    let gap = d.rt.state.queue.over.as_ref().unwrap().gap;
    assert_ne!(gap.unwrap().below, Some(ids[3]), "it did not scroll");
    let left = d.edit(QueueAction::Remove(ids[..2].to_vec()));
    d.let_go(to);
    let at = d.new_one(&left);
    assert_eq!(Some(left[at]), gap.unwrap().below);
}

/// The same point of the window means another place by then.
#[test]
fn a_new_drag_remembers_nothing_of_the_last_one() {
    let mut d = Desk::new("playlist", true);
    let songs = d.rt.state.player.as_ref().unwrap().upcoming.to_vec();
    let ids = d.edit(QueueAction::Enqueue([songs.clone(), songs].concat()));
    let (from, to) = (d.song(), d.middle("upcoming-2"));
    d.drag(from, to);
    d.rt.key(rune::Key::Escape.into());
    d.let_go(to);
    assert_eq!(d.coming().0, ids);
    let payloads = [d.rt.state.queue.over.is_some(), d.rt.state.press.holding()];
    assert_eq!(payloads, [false; 2], "cancelled drag still held");
    let left = d.edit(QueueAction::Remove(ids[..2].to_vec()));
    // It is let go before it is seen there.
    d.rt.pointer_down(from.0, from.1);
    d.rt.pointer_move(from.0 + 12., from.1);
    d.rt.frame(1. / 60.);
    d.rt.pointer_move(to.0, to.1);
    d.let_go(to);
    assert_eq!(d.new_one(&left), 2);
}

/// The window or the player finds that the place is gone. Both say so, and what
/// was removed there can still be brought back.
#[test]
fn a_drop_that_was_refused_says_so_and_leaves_the_last_undo() {
    for late in [false, true] {
        let mut d = Desk::new("playlist", true);
        let was = d.coming();
        let gone = was.0[1..3].to_vec();
        let gap = Gap {
            above: Some(gone[0]),
            below: Some(gone[1]),
        };
        let source = d.rt.state.source();
        assert!(picks::remove(&mut d.rt.state, gone, &source));
        let removal = d.rt.state.queue.asked;
        if !late {
            d.answered();
            assert_eq!(undoes(&d.rt.state), Some(removal));
        }
        let songs = d.rt.state.player.as_ref().unwrap().upcoming[..1].to_vec();
        put(&mut d.rt.state, &source, songs, None, &[], Some(gap));
        d.answered();
        assert!(d.said().unwrap().contains("Nothing was added"), "{late}");
        assert_eq!(undoes(&d.rt.state), Some(removal), "{late}");
        if late {
            // It comes back once that was said.
            d.rt.frame(4.);
            d.settle();
            d.settle();
            d.rt.click("notice-act");
        } else {
            let undo = rune::KeyEvent {
                key: rune::Key::Command('z'),
                mods: probe::PRIMARY,
            };
            d.rt.key(undo);
            d.rt.frame(0.1);
        }
        d.until(|s| s.player.as_ref().unwrap().upcoming.len() == was.0.len());
        assert_eq!(d.coming(), was);
        assert_eq!(undoes(&d.rt.state), None);
    }
}

/// The first one plays at once. That is said, and no Undo that would stop it.
#[test]
fn songs_for_an_empty_player_play() {
    let mut d = Desk::with("playlist", true, 0);
    let (from, to) = (d.song(), d.middle("queue"));
    d.drag(from, to);
    d.let_go(to);
    d.until(|s| s.current().is_some());
    d.answered();
    assert!(d.said().unwrap().ends_with(": Playing"));
    assert!(d.rt.find("notice-act").is_none());
}

/// Its songs have to be read first. What it says of that takes no Undo away.
#[test]
fn one_card_says_that_its_songs_are_on_their_way() {
    let mut d = Desk::new("playlist", true);
    let (ids, _) = d.coming();
    let source = d.rt.state.source();
    let Source::Fixtures(fixtures) = &*source else {
        unreachable!()
    };
    let album = fixtures.library_albums().unwrap().swap_remove(0);
    let items = vec![featherplay_ytm::HomeItem::Album(album)];
    let held = Carry::new(items, source.clone(), Lifted::Elsewhere);
    let songs = ids[..1].to_vec();
    assert!(picks::remove(&mut d.rt.state, songs, &source));
    d.answered();
    let removal = d.rt.state.queue.asked;
    d.rt.update(move |s, _| {
        put_items(s, &held, None);
        assert_eq!(s.said().as_deref(), Some("Getting the songs"));
        assert_eq!(undoes(s), Some(removal));
    });
    d.until(|s| s.queue.asked > removal);
    d.answered();
    assert!(d.said().unwrap().contains("Added to queue"));
}

#[test]
fn search_covers_go_to_the_queue_button_and_between_songs() {
    for (filter, target) in [
        ("search-albums", "queue"),
        ("search-playlists", "upcoming-2"),
    ] {
        let mut d = Desk::new("search", target != "queue");
        d.rt.click(filter);
        d.until(|s| crate::browse::perf_ready(s) == Ok(true));
        let [x, y, w, h] =
            d.rt.elements()
                .into_iter()
                .find(|e| {
                    !e.exiting
                        && e.key.as_deref() == Some("card-cover")
                        && e.path.contains("browse-group-0")
                })
                .expect("search cover")
                .rect;
        let to = d.middle(target);
        let (before, _) = d.coming();
        d.drag((x + w / 2., y + h / 2.), to);
        assert!(d.rt.state.press.holding(), "{filter}");
        d.let_go(to);
        d.until(|s| s.player.as_ref().unwrap().upcoming.len() > before.len());
        let (after, _) = d.coming();
        let at = if target == "queue" { before.len() } else { 2 };
        assert_eq!(&after[..at], &before[..at]);
        assert_eq!(&after[at + after.len() - before.len()..], &before[at..]);
        assert!(d.said().unwrap().contains("Added to queue"));
        assert!(d.rt.find("notice-act").is_some());
    }
}

/// Cards bring all their songs, in their order. On the button they go to the
/// end, whether Up next is open or not.
#[test]
fn picked_cards_go_to_the_end_by_the_button() {
    let mut d = Desk::new("library", false);
    d.rt.click("library-albums");
    d.until(|s| crate::browse::perf_ready(s) == Ok(true));
    let cards = d.rt.elements();
    let keys = cards.iter().filter_map(|e| e.key.as_deref());
    let keys: Vec<_> = keys
        .filter(|key| key.starts_with("card-demo-"))
        .take(2)
        .collect();
    let keys: Vec<_> = keys.into_iter().map(str::to_owned).collect();
    d.rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods::CTRL));
    for key in &keys {
        d.rt.click(key);
    }
    d.rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods::NONE));
    d.settle();
    let (ids, _) = d.coming();
    let to = d.middle("queue");
    let sent = RefCell::new(d.rt.state.transport.capture_actions());
    d.drag(d.middle(&keys[1]), to);
    d.let_go(to);
    let taken = RefCell::new(None);
    crate::browse::tests::wait_for(&mut d.rt, "the songs of both", |_| {
        while let Ok(action) = sent.borrow_mut().try_recv() {
            if matches!(&action, Action::QueueFrom(QueueAction::Insert { .. }, ..)) {
                taken.replace(Some(action));
            }
        }
        taken.borrow().is_some()
    });
    d.rt.state.transport.restore_actions();
    let action = taken.into_inner().unwrap();
    let Action::QueueFrom(QueueAction::Insert { tracks, gap }, ..) = &action else {
        unreachable!()
    };
    assert_eq!(*gap, None);
    let albums: std::collections::HashSet<_> = tracks
        .iter()
        .map(|t| t.album.as_ref().map(|a| &a.title))
        .collect();
    assert_eq!(albums.len(), 2, "only one of the cards came");
    let want: Vec<_> = tracks.iter().map(|t| t.id.clone()).collect();
    d.rt.state.send(action);
    d.until(|s| s.player.as_ref().unwrap().upcoming.len() > ids.len());
    let (new, songs) = d.coming();
    assert_eq!(
        (&new[..ids.len()], &songs[ids.len()..]),
        (&ids[..], &want[..])
    );
    assert!(d.said().is_some() && d.rt.find("notice-act").is_some());
}
