//! Every song of Up next is one entry, also beside a copy of itself. What is
//! picked, focused, dragged or removed is that one, whatever the list does.
use std::time::Duration;

use featherplay_controller::controller::{Action, QueueAction, UiEvent};
use featherplay_core::model::TrackId;
use rune::{Env, Key, KeyEvent, Mods, Runtime, tooling::HeadlessScopeGuard};

use super::{Act, Edit};
use crate::{State, probe, shell};

const CTRL: Mods = Mods {
    cmd: true,
    ..Mods::NONE
};

struct Desk {
    rt: Runtime<State>,
    _scope: HeadlessScopeGuard,
}

impl Desk {
    fn new() -> Self {
        let scope = HeadlessScopeGuard::enter();
        let state = probe::start("queue", true).unwrap();
        let mut rt = shell::app(state).headless_runtime((1100., 760.), Env::new(true, 1.));
        rt.set_system_reduced_motion(true);
        rt.frame(0.);
        rt.frame(0.15);
        Self { rt, _scope: scope }
    }

    fn ids(&self) -> Vec<TrackId> {
        let coming = &self.rt.state.player.as_ref().unwrap().upcoming;
        coming.iter().map(|t| t.id.clone()).collect()
    }

    fn card() -> Self {
        let mut d = Self::new();
        let s = &mut d.rt.state;
        let song = s.current().unwrap().clone();
        assert!(s.edit_queue(QueueAction::Enqueue(vec![song; 20]), s.source()));
        d.answered();
        d.rt.set_viewport((720., 600.), 1.);
        d.settle();
        d
    }

    fn scroll_away(&mut self, list: &str, key: &str) {
        self.rt.update(|_, tx| tx.focus(key, true));
        self.settle();
        assert_eq!(self.rt.presented_focus_key(), Some(key));
        let (x, y) = self.rt.find(list).unwrap();
        self.rt.wheel(x, y, -700.);
        self.settle();
        assert!(self.rt.presented(key).is_none(), "{key} still mounted");
    }

    fn reveal(&mut self, list: &str, name: &str, key: Key, mods: Mods) {
        let asked = self.rt.state.queue.asked;
        self.press(key.clone(), mods);
        assert_eq!(self.rt.state.queue.asked, asked, "acted out of sight");
        assert_eq!(self.rt.state.queue.picks.count(), 0);
        assert_eq!(
            self.rt.presented_focus_key(),
            Some(name),
            "{key:?} {mods:?}"
        );
        let [_, y, _, h] = self.rt.presented(name).unwrap().0;
        let [_, top, _, high] = self.rt.presented(list).unwrap().0;
        assert!(y >= top && y + h <= top + high, "{name} at {y}");
    }

    /// Until the list is another one than this, and the edit that made it is through.
    /// The player can show the list first.
    fn changed(&mut self, was: &[TrackId]) {
        let ids = |s: &State| -> Vec<_> {
            let coming = &s.player.as_ref().unwrap().upcoming;
            coming.iter().map(|t| t.id.clone()).collect()
        };
        probe::wait(
            &mut self.rt.state,
            |s| Ok(ids(s) != was && Self::through(s)),
        )
        .unwrap();
        self.settle();
    }

    /// Until the last edit is through, whatever came of it.
    fn answered(&mut self) {
        probe::wait(&mut self.rt.state, |s| Ok(Self::through(s))).unwrap();
        self.settle();
    }

    fn through(s: &State) -> bool {
        s.player.as_ref().unwrap().queue.answered == s.queue.asked
    }

    /// The songs here end after 10 s, and a slow run takes longer than that.
    fn hold(&mut self) {
        self.rt.state.send(Action::Toggle);
    }

    /// What the card says, once what it said before has gone.
    fn said(&mut self) -> Option<String> {
        self.settle();
        self.settle();
        crate::messages::read(&self.rt)
    }

    fn settle(&mut self) {
        self.rt.update(|_, _| {});
        self.rt.frame(0.15);
        self.rt.frame(0.15);
    }

    fn press(&mut self, key: Key, mods: Mods) {
        probe::tap(&mut self.rt, KeyEvent { key, mods });
        self.rt.frame(0.15);
    }

    fn focus(&mut self, i: usize) {
        self.rt
            .update(move |_, tx| tx.focus(format!("upcoming-{i}"), true));
        self.rt.frame(0.15);
    }

    fn pick(&mut self, rows: &[usize]) {
        for &i in rows {
            self.focus(i);
            self.press(Key::Text(" ".into()), Mods::NONE);
        }
    }

    /// The rows that say they are picked.
    fn picked(&self) -> Vec<usize> {
        fn look(node: &rune::rune_json::Value, out: &mut Vec<usize>) {
            let states = node["states"].as_array();
            let on = states.is_some_and(|all| all.iter().any(|s| s.as_str() == Some("selected")));
            let key = node["key"]
                .as_str()
                .and_then(|k| k.strip_prefix("upcoming-"));
            out.extend(key.filter(|_| on).and_then(|i| i.parse::<usize>().ok()));
            for child in node["children"].as_array().into_iter().flatten() {
                look(child, out);
            }
        }
        let mut out = Vec::new();
        look(&self.rt.accessibility_json(), &mut out);
        out
    }
}

/// The two are the same recording, so only which one it is tells them apart.
#[test]
fn a_copy_does_not_take_over_the_pick_of_the_one_that_was_removed() {
    let mut d = Desk::new();
    let was = d.ids();
    let song = d.rt.state.player.as_ref().unwrap().upcoming[0].clone();
    d.rt.state.send(Action::PlayNext(song));
    d.changed(&was);
    let was = d.ids();
    assert_eq!(was[0], was[1]);
    d.pick(&[0]);
    assert_eq!(d.picked(), [0]);
    d.rt.click("picks-remove");
    d.changed(&was);
    assert_eq!(d.ids(), was[1..]);
    assert!(d.picked().is_empty(), "the copy is picked now");
}

#[test]
fn earlier_and_related_songs_under_the_bar_are_revealed_first() {
    let mut d = Desk::new();
    let song = d.rt.state.current().unwrap().clone();
    for i in 0..30 {
        let mut song = song.clone();
        song.id.0 = format!("earlier-{i}");
        d.rt.state.queue.previous.started(song);
    }
    d.rt.state.queue.previous.expanded = true;
    let earlier = format!("replay-{}-15", d.rt.state.queue.previous.revision);
    d.settle();
    crate::browse::tests::behind_bar(&mut d.rt, "queue-scroll", &earlier, "previous-slot-15");
    d.reveal("queue-scroll", &earlier, Key::Enter, Mods::NONE);
    super::related::fill(&mut d.rt.state, vec![song; 40]);
    d.rt.click("queue-tab-related");
    d.settle();
    let name = "related-15";
    let slot = format!("related-slot-{}-15", d.rt.state.queue.revision);
    crate::browse::tests::behind_bar(&mut d.rt, "related-scroll", name, &slot);
    d.reveal("related-scroll", name, Key::Text(" ".into()), Mods::NONE);
}

#[test]
fn a_song_behind_the_player_bar_is_revealed_before_removal() {
    let mut d = Desk::card();
    d.rt.set_viewport((1100., 760.), 1.);
    d.settle();
    d.focus(0);
    for _ in 0..12 {
        d.press(Key::Down, Mods::NONE);
    }
    let name = "upcoming-11";
    assert_eq!(d.rt.presented_focus_key(), Some(name));
    let bar = d.rt.presented("player-bar").unwrap().0[1];
    let (x, y) = d.rt.find("queue-scroll").unwrap();
    for key in [
        Key::Delete,
        Key::Backspace,
        Key::Enter,
        Key::Text(" ".into()),
        Key::ContextMenu,
    ] {
        let top = d.rt.presented(name).unwrap().0[1];
        d.rt.wheel(x, y, bar + 10. - top);
        d.settle();
        assert!(d.rt.presented(name).unwrap().0[1] >= bar);
        d.reveal("queue-scroll", name, key, Mods::NONE);
        assert!(!crate::menus::visible(&d.rt.state));
        let [_, y, _, h] = d.rt.presented(name).unwrap().0;
        assert!(y + h <= bar);
    }
    // A row just clear of the bar acts on the first press.
    let [_, y0, _, h] = d.rt.presented(name).unwrap().0;
    d.rt.wheel(x, y, bar - y0 - h - 1.);
    d.settle();
    let bottom = d.rt.presented(name).unwrap().0[1] + h;
    assert!((bar - bottom - 1.).abs() < 0.5);
    let old = d.ids();
    d.press(Key::Delete, Mods::NONE);
    d.changed(&old);
    assert_eq!(d.ids().len(), old.len() - 1);
}

#[test]
fn removal_keys_reveal_an_unmounted_song_before_removing_it() {
    let mut d = Desk::card();
    for key in [Key::Delete, Key::Backspace] {
        let old = d.ids();
        d.scroll_away("queue-scroll", "upcoming-0");
        d.reveal("queue-scroll", "upcoming-0", key.clone(), Mods::NONE);
        d.press(key, Mods::NONE);
        d.changed(&old);
        assert_eq!(d.ids(), old[1..]);
        assert_eq!(d.rt.presented_focus_key(), Some("upcoming-0"));
    }
}

#[test]
fn enter_and_space_reveal_an_unmounted_song_before_acting() {
    let mut d = Desk::card();
    let old = d.ids();
    for key in [Key::Text(" ".into()), Key::Enter] {
        d.scroll_away("queue-scroll", "upcoming-0");
        d.reveal("queue-scroll", "upcoming-0", key.clone(), Mods::NONE);
        d.press(key.clone(), Mods::NONE);
        if key == Key::Enter {
            d.changed(&old);
            assert_eq!(d.rt.state.current().unwrap().id, old[0]);
        } else {
            assert_eq!(d.picked(), [0]);
            d.press(Key::Escape, Mods::NONE);
        }
    }
}

#[test]
fn the_menu_and_selection_keys_also_reveal_the_song_first() {
    let mut d = Desk::card();
    for (key, mods) in [
        (Key::ContextMenu, Mods::NONE),
        (Key::Function(10), Mods::SHIFT),
        (Key::Down, Mods::ALT),
        (Key::Down, Mods::SHIFT),
        (Key::Command('a'), CTRL),
        (Key::Text(" ".into()), Mods::SHIFT),
    ] {
        d.scroll_away("queue-scroll", "upcoming-0");
        d.reveal("queue-scroll", "upcoming-0", key.clone(), mods);
        assert!(d.rt.find("actions-panel").is_none());
        let before = d.ids();
        d.press(key.clone(), mods);
        match key {
            Key::ContextMenu | Key::Function(_) => {
                assert!(d.rt.find("actions-panel").is_some());
                d.press(Key::Escape, Mods::NONE);
            }
            Key::Down if mods.alt => {
                d.changed(&before);
                assert_eq!(d.ids()[1], before[0]);
            }
            _ => {
                let count = match key {
                    Key::Down => 2,
                    Key::Text(_) => 1,
                    _ => d.ids().len(),
                };
                assert_eq!(d.rt.state.queue.picks.count(), count);
                d.press(Key::Escape, Mods::NONE);
            }
        }
    }
}

#[test]
fn modified_clicks_still_pick_individual_songs_and_ranges() {
    let mut d = Desk::card();
    let ctrl = Mods {
        cmd: true,
        ..Mods::CTRL
    };
    for (mods, row) in [(ctrl, 0), (ctrl, 2), (Mods::SHIFT, 3)] {
        d.rt.physical_input(rune::PhysicalInput::Modifiers(mods));
        d.rt.click(&format!("upcoming-{row}"));
        d.rt.physical_input(rune::PhysicalInput::Modifiers(Mods::NONE));
        d.settle();
        if row == 2 {
            assert_eq!(d.picked(), [0, 2]);
        }
    }
    assert_eq!(d.picked(), [2, 3]);
}

#[test]
fn earlier_and_related_reveal_an_unmounted_song_before_playing() {
    let mut d = Desk::card();
    let s = &mut d.rt.state;
    let song = s.player.as_ref().unwrap().upcoming[0].clone();
    for i in 0..30 {
        let mut song = song.clone();
        song.id.0 = format!("earlier-{i}");
        s.queue.previous.started(song);
    }
    s.queue.previous.expanded = true;
    let first = format!("replay-{}-0", s.queue.previous.revision);
    d.settle();
    d.rt.update(|_, tx| tx.scroll_to_instant("queue-scroll", 0., 0.));
    d.settle();
    d.scroll_away("queue-scroll", &first);
    d.reveal("queue-scroll", &first, Key::Enter, Mods::NONE);
    let asked = d.rt.state.queue.asked;
    d.press(Key::Enter, Mods::NONE);
    assert!(d.rt.state.queue.asked > asked);
    d.answered();
    super::related::fill(&mut d.rt.state, vec![song; 40]);
    d.rt.click("queue-tab-related");
    d.settle();
    d.scroll_away("related-scroll", "related-0");
    let space = Key::Text(" ".into());
    d.reveal("related-scroll", "related-0", space.clone(), Mods::NONE);
    let asked = d.rt.state.queue.asked;
    d.press(space, Mods::NONE);
    assert!(d.rt.state.queue.asked > asked);
}

#[test]
fn space_reveals_a_song_scrolled_out_of_the_card_before_picking_it() {
    let mut d = Desk::new();
    d.rt.set_viewport((720., 419.), 1.);
    d.settle();
    d.focus(0);
    let [x, y, w, h] = d.rt.presented("queue-scroll").unwrap().0;
    d.rt.wheel(x + w * 0.5, y + h * 0.5, -120.);
    d.settle();
    let row = || d.rt.presented("upcoming-0").unwrap().0;
    assert!(row()[1] < y, "{:?} in {y} + {h}", row());
    assert_eq!(d.rt.presented_focus_key(), Some("upcoming-0"));
    d.press(Key::Text(" ".into()), Mods::NONE);
    assert!(d.picked().is_empty());
    assert!(d.rt.presented("upcoming-0").unwrap().0[1] >= y);
}

/// Every key a row has, and the focus and the picks that go with their songs
/// when the list changes.
#[test]
fn up_next_can_be_played_picked_and_moved_from_the_keyboard() {
    let mut d = Desk::new();
    let old = d.ids();
    d.focus(1);
    d.press(Key::ContextMenu, Mods::NONE);
    assert!(d.rt.find("song-up").is_some() && d.rt.find("song-down").is_some());
    d.press(Key::Escape, Mods::NONE);
    assert_eq!(d.rt.presented_focus_key(), Some("upcoming-1"));

    d.press(Key::Text(" ".into()), Mods::NONE);
    assert!(!d.rt.state.player.as_ref().unwrap().playing);
    d.press(Key::Down, Mods::SHIFT);
    assert_eq!(d.picked(), [1, 2]);
    assert_eq!(d.rt.presented_focus_key(), Some("upcoming-2"));

    d.press(Key::Up, Mods::ALT);
    d.changed(&old);
    let moved = d.ids();
    assert_eq!(moved[..4], [1, 2, 0, 3].map(|i: usize| old[i].clone()));
    assert_eq!(d.picked(), [0, 1]);
    assert_eq!(d.rt.presented_focus_key(), Some("upcoming-1"));

    // Escape lets go of them, and only then of what is behind. Behind another
    // tab it is not for them.
    d.press(Key::Escape, Mods::NONE);
    assert!(d.picked().is_empty() && d.rt.state.queue_visible());
    d.pick(&[1]);
    d.rt.click("queue-tab-related");
    d.press(Key::Escape, Mods::NONE);
    assert_eq!(d.rt.state.queue.picks.count(), 1);
    d.rt.click("queue-tab-up-next");
    d.settle();
    d.focus(1);
    d.press(Key::Escape, Mods::NONE);

    d.press(Key::Enter, Mods::NONE);
    d.hold();
    d.changed(&moved);
    assert_eq!(d.rt.state.current().unwrap().id, moved[1]);
    assert_eq!(d.rt.presented_focus_key(), Some("upcoming-0"));
    let left = d.ids();
    d.press(Key::Delete, Mods::NONE);
    d.changed(&left);
    assert_eq!(d.ids(), left[1..]);
}

/// The first two are to come next already. What is said of the edit before stays,
/// and what it undoes.
#[test]
fn an_edit_that_changed_nothing_has_no_part_in_the_next_one() {
    let mut d = Desk::new();
    let was = d.ids();
    d.pick(&[0, 1]);
    d.rt.click("picks-next");
    d.answered();
    assert_eq!((d.ids(), d.said()), (was.clone(), None));
    d.press(Key::Escape, Mods::NONE);
    d.focus(3);
    d.press(Key::Delete, Mods::NONE);
    d.changed(&was);
    let left = d.ids();
    let said = d.said();
    assert!(said.is_some());
    d.pick(&[0, 1]);
    d.rt.click("picks-next");
    d.answered();
    assert_eq!((d.ids(), d.said()), (left.clone(), said));
    d.rt.click("notice-act");
    d.changed(&left);
    assert_eq!(d.ids(), was);
    assert_eq!(d.said(), None);

    // Nothing is said of an edit that was refused: another song plays by then.
    d.rt.update(|s, _| {
        s.send(Action::Next);
        Edit::Clear.apply(s, &s.source());
    });
    d.hold();
    d.answered();
    assert_eq!((d.ids(), d.said()), (was[1..].to_vec(), None));

    d.press(Key::Escape, Mods::NONE);
    d.pick(&[2]);
    let was = d.ids();
    d.focus(1);
    d.press(Key::ContextMenu, Mods::NONE);
    d.rt.click("song-down");
    d.changed(&was);
    assert_eq!(d.ids()[1], was[2]);
    assert_eq!(d.picked(), [1]);
}

#[test]
fn picks_stay_on_their_songs_when_another_one_goes_to_the_front() {
    let mut d = Desk::new();
    d.pick(&[0, 2]);
    assert_eq!(d.picked(), [0, 2]);
    let was = d.ids();
    let (x, y) = d.rt.find("upcoming-3").unwrap();
    d.rt.pointer_move(x, y);
    d.rt.frame(0.15);
    d.rt.click("play-next-3");
    d.changed(&was);
    assert_eq!(d.picked(), [1, 3]);
}

/// Once, and not of one that is first already or that has gone meanwhile.
#[test]
fn one_song_that_plays_next_says_so() {
    let mut d = Desk::new();
    let id = |s: &State, i: usize| s.player.as_ref().unwrap().upcoming.ids()[i];
    let was = d.ids();
    d.rt.update(|s, _| Edit::One(id(s, 0), Act::Next).apply(s, &s.source()));
    d.answered();
    assert_eq!((d.ids(), d.said()), (was.clone(), None));

    d.rt.update(|s, _| {
        let gone = id(s, 2);
        Edit::One(gone, Act::Remove).apply(s, &s.source());
        Edit::One(gone, Act::Next).apply(s, &s.source());
    });
    d.answered();
    assert_eq!(d.ids().len(), was.len() - 1);
    assert!(!d.said().unwrap_or_default().contains("Playing next"));

    let was = d.ids();
    let last = d.rt.state.player.as_ref().unwrap().upcoming[3].clone();
    d.rt.update(|s, _| Edit::One(id(s, 3), Act::Next).apply(s, &s.source()));
    d.changed(&was);
    let said = d.said().unwrap();
    assert!(
        said.contains("Playing next") && said.contains(&*last.display_title()),
        "{said}"
    );
    assert!(d.rt.state.queue.telling.is_empty());
}

#[test]
fn the_focus_returns_from_a_menu_to_its_song_and_delete_removes_that_one() {
    let mut d = Desk::new();
    let was = d.ids();
    d.focus(1);
    d.press(Key::ContextMenu, Mods::NONE);
    assert!(d.rt.find("song-next").is_some());
    d.rt.state.send(Action::Next);
    d.hold();
    d.changed(&was);
    d.press(Key::Escape, Mods::NONE);
    d.rt.frame(0.15);
    assert_eq!(d.rt.presented_focus_key(), Some("upcoming-0"));
    d.press(Key::Delete, Mods::NONE);
    d.changed(&was[1..]);
    assert_eq!(d.ids(), was[2..], "another song was removed");
}

#[test]
fn a_press_does_not_pass_to_the_song_that_took_its_place() {
    let mut d = Desk::new();
    let was = d.ids();
    let (x, y) = d.rt.find("upcoming-0").unwrap();
    d.rt.pointer_down(x, y);
    d.rt.update(|s, _| {
        let ids = s.player.as_ref().unwrap().upcoming.ids();
        let edit = QueueAction::Move {
            rows: vec![ids[1]],
            before: Some(ids[0]),
        };
        assert!(s.edit_queue(edit, s.source()));
    });
    d.answered();
    assert_eq!(d.ids()[0], was[1]);
    let asked = d.rt.state.queue.asked;
    d.rt.pointer_up(x, y);
    d.settle();
    assert_eq!(d.rt.state.queue.asked, asked);
}

#[test]
fn a_drag_moves_what_it_took_hold_of() {
    let mut d = Desk::new();
    d.pick(&[0, 1]);
    d.focus(0);
    let was = d.ids();
    let at = |d: &Desk, i: usize| d.rt.find(&format!("upcoming-{i}")).unwrap();
    let ((x, from), (_, to)) = (at(&d, 0), at(&d, 3));
    d.rt.pointer_down(x, from);
    d.rt.pointer_move(x, from + 8.);
    d.rt.frame(0.1);
    d.rt.pointer_move(x, to);
    d.rt.frame(0.1);
    d.press(Key::Text("a".into()), CTRL);
    d.rt.pointer_up(x, to);
    d.rt.frame(0.1);
    d.changed(&was);
    let moved = [2, 3, 0, 1].map(|i: usize| was[i].clone());
    assert_eq!(d.ids()[..4], moved);
    let order = d.ids();
    d.rt.click("notice-act");
    d.changed(&order);
    assert_eq!(d.ids(), was);
}

#[test]
fn cancelling_an_unfinished_drag_returns_from_the_hand_without_editing() {
    let mut d = Desk::new();
    d.rt.set_system_reduced_motion(false);
    d.rt.state.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    d.settle();
    let (x, start) = d.rt.find("upcoming-0").unwrap();
    let end = d.rt.find("upcoming-3").unwrap().1;
    let asked = d.rt.state.queue.asked;
    for outside in [false, true] {
        d.rt.pointer_down(x, start - 9.);
        d.rt.pointer_move(x, end - 9.);
        d.rt.frame(1. / 120.);
        if outside {
            d.rt.pointer_move(-8., end);
            d.rt.pointer_up(-8., end);
        } else {
            d.rt.key(Key::Escape.into());
            d.rt.frame(0.);
            let [_, y, _, h] = d.rt.presented("upcoming-0").unwrap().0;
            assert!((y + h * 0.5 - end).abs() <= 1., "returned from {y}");
            d.rt.key_up(Key::Escape.into());
            d.rt.pointer_up(x, end);
        }
        for _ in 0..4 {
            d.settle();
        }
        assert_eq!(d.rt.state.queue.asked, asked);
        assert_eq!(d.rt.find("upcoming-0").unwrap().1, start);
        assert!(!super::dragging(&d.rt.state));
    }
}

/// Windows sends moves without a movement too.
#[test]
fn a_second_click_does_not_remove_the_song_that_came_under_the_pointer() {
    let mut d = Desk::new();
    let was = d.ids();
    let (x, y) = d.rt.find("upcoming-1").unwrap();
    d.rt.pointer_move(x, y);
    d.rt.frame(0.15);
    let (x, y) = d.rt.find("remove-1").unwrap();
    let click = |d: &mut Desk, x: f32| {
        d.rt.pointer_move(x, y);
        d.rt.frame(0.15);
        d.rt.pointer_down(x, y);
        d.rt.pointer_up(x, y);
        d.rt.frame(0.15);
    };
    click(&mut d, x);
    d.changed(&was);
    let left = d.ids();
    assert_eq!(left.len(), was.len() - 1);
    click(&mut d, x);
    std::thread::sleep(std::time::Duration::from_millis(100));
    probe::wait(&mut d.rt.state, |_| Ok(true)).unwrap();
    d.settle();
    assert_eq!(d.ids(), left, "the next song went too");
    // Once the pointer has moved it is meant.
    click(&mut d, x + 2.);
    d.changed(&left);
    assert_eq!(d.ids().len(), left.len() - 1);
}

#[test]
fn picks_outlast_a_narrow_window_a_hidden_one_and_the_other_tab() {
    let mut d = Desk::new();
    d.pick(&[0, 2]);
    d.rt.set_viewport((1000., 760.), 1.);
    d.settle();
    assert!(d.rt.state.queue_sheet_open(), "it closed");
    assert_eq!(d.picked(), [0, 2]);
    d.rt.set_viewport((1100., 760.), 1.);
    d.settle();
    d.rt.update(|s, _| s.hidden = true);
    d.rt.frame(0.15);
    d.rt.update(|s, _| s.hidden = false);
    d.settle();
    d.rt.click("queue-tab-related");
    d.settle();
    d.rt.click("queue-tab-up-next");
    d.settle();
    assert_eq!(d.picked(), [0, 2]);
}

/// What is open stays open, and what is saved for a wide window is not
/// changed by that.
#[test]
fn up_next_stays_open_when_the_window_becomes_wide() {
    let mut d = Desk::new();
    d.rt.click("queue");
    d.settle();
    assert!(!d.rt.state.queue_visible() && !d.rt.state.settings.queue_open);
    d.rt.set_viewport((860., 760.), 1.);
    d.settle();
    d.press(Key::Text("u".into()), Mods::NONE);
    d.focus(1);
    d.rt.set_viewport((1100., 760.), 1.);
    d.settle();
    assert!(d.rt.state.queue_visible() && !d.rt.state.settings.queue_open);
    assert_eq!(d.rt.presented_focus_key(), Some("upcoming-1"));
    d.rt.click("queue");
    d.settle();
    assert!(!d.rt.state.queue_visible());
}

/// No ring shows after a pointer, and still the key has it at once.
#[test]
fn a_key_opens_up_next_at_once_after_the_pointer_too() {
    let mut d = Desk::new();
    d.rt.set_system_reduced_motion(false);
    d.rt.state.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    for _ in 0..3 {
        let (x, y) = d.rt.find("queue").unwrap();
        d.rt.pointer_move(x, y);
        d.rt.pointer_down(x, y);
        d.rt.pointer_up(x, y);
        for _ in 0..7 {
            d.rt.frame(1. / 60.);
        }
    }
    d.rt.set_viewport((860., 700.), 1.);
    for _ in 0..60 {
        d.rt.frame(1. / 60.);
    }
    for news in [false, true] {
        assert!(!d.rt.state.queue_visible());
        if news {
            // What lands with it has motion of its own.
            d.rt.state.post().send(|_| ());
        }
        let key = KeyEvent::from(Key::Text("u".into()));
        d.rt.key(key.clone());
        d.rt.key_up(key.clone());
        d.rt.frame(0.05);
        let there = d.rt.presented("queue-tab-lyrics").unwrap();
        for _ in 0..60 {
            d.rt.frame(1. / 60.);
        }
        assert_eq!(Some(there), d.rt.presented("queue-tab-lyrics"), "{news}");
        assert!(d.rt.find("queue-tab-lyrics").is_some());
        d.rt.key(key.clone());
        d.rt.key_up(key);
        for _ in 0..60 {
            d.rt.frame(1. / 60.);
        }
    }
}

#[test]
fn what_was_removed_comes_back_with_undo() {
    let mut d = Desk::new();
    let was = d.ids();
    d.focus(1);
    d.press(Key::ContextMenu, Mods::NONE);
    assert!(d.rt.find("song-remove-queue").is_some());
    d.rt.click("song-remove-queue");
    d.changed(&was);
    let left = d.ids();
    assert_eq!(left, [&was[..1], &was[2..]].concat());
    d.rt.click("notice-act");
    d.changed(&left);
    assert_eq!(d.ids(), was);

    d.pick(&[1, 3]);
    d.press(Key::Delete, Mods::NONE);
    d.changed(&was);
    let left = d.ids();
    assert_eq!(left.len(), was.len() - 2);
    d.rt.click("notice-act");
    d.changed(&left);
    assert_eq!(d.ids(), was);

    // By its key too, but not from a field, which has an Undo of its own, and
    // not when nothing is said any more.
    let undo = Key::Command('z');
    d.focus(1);
    d.press(Key::Delete, Mods::NONE);
    d.changed(&was);
    let left = d.ids();
    let asked = d.rt.state.queue.asked;
    d.press(Key::Command('k'), CTRL);
    d.press(undo.clone(), CTRL);
    assert_eq!(d.rt.state.queue.asked, asked);
    d.press(Key::Escape, Mods::NONE);
    d.focus(1);
    d.press(undo.clone(), CTRL);
    d.changed(&left);
    assert_eq!((d.ids(), d.said()), (was.clone(), None));
    let asked = d.rt.state.queue.asked;
    d.press(undo.clone(), CTRL);
    assert_eq!(d.rt.state.queue.asked, asked);

    // Any other edit takes that away.
    d.press(Key::Delete, Mods::NONE);
    d.changed(&was);
    let left = d.ids();
    assert!(d.said().is_some());
    d.press(Key::Down, Mods::ALT);
    d.changed(&left);
    assert_eq!(d.said(), None);
    let was = d.ids();
    let asked = d.rt.state.queue.asked;
    d.press(undo, CTRL);
    assert_eq!(d.rt.state.queue.asked, asked);

    d.rt.click("clear-queue");
    d.changed(&was);
    // The answer can come with the click.
    let cleared = d.ids();
    d.rt.click("notice-act");
    d.changed(&cleared);
    assert_eq!(d.ids(), was);
}

/// Nothing is kept to undo once nobody can ask for it: the message had its time, another edit
/// can be undone, or a room is joined. What is only said leaves it.
#[test]
fn what_undo_needs_goes_with_its_message() {
    let mut d = Desk::new();
    for end in 0..3 {
        let was = d.ids();
        d.focus(1);
        d.press(Key::Delete, Mods::NONE);
        d.changed(&was);
        let left = d.ids();
        let kept = |s: &State| s.player.as_ref().unwrap().queue.undo.is_some();
        assert!(d.said().is_some() && kept(&d.rt.state));
        match end {
            0 => _ = d.rt.frame(10.),
            1 => {
                d.rt.state.tell("Saved");
                d.settle();
                assert!(kept(&d.rt.state), "the Undo went with a plain message");
                let other = crate::messages::Message::new("Other").undo("Undo".into(), |_| {});
                d.rt.state.tell(other);
            }
            _ => d.rt.state.rooms.view = Some(Box::new(super::tests::room(false))),
        }
        d.settle();
        probe::wait(&mut d.rt.state, |s| Ok(!kept(s))).unwrap();
        let said = d.said();
        assert!(said.is_none_or(|said| said == "Other"), "{end}");
        assert_eq!(d.ids(), left);
    }
}

/// What becomes of an edit is said at once, also while a crossfade still shows the last
/// song, and the song that comes changes nothing about it.
#[test]
fn undo_does_not_wait_for_a_crossfade() {
    let mut d = Desk::new();
    let (mut sent, _news) = d.rt.state.transport.scripted();
    let mut next = d.rt.state.player.clone().unwrap();
    let remove = |d: &mut Desk| {
        d.focus(1);
        d.press(Key::Delete, Mods::NONE);
        d.rt.state.queue.asked
    };
    let edit = remove(&mut d);
    (next.queue.answered, next.queue.undo) = (edit, Some(edit));
    d.rt.state.event(UiEvent::Player(next.clone()));
    assert!(d.said().is_some());

    next.current = Some(next.upcoming[0].clone());
    (next.playing, next.audible) = (true, true);
    next.crossfade = Some(Duration::from_secs(8));
    d.rt.state.event(UiEvent::Player(next.clone()));
    assert!(d.said().is_some());
    (next.shuffle, next.queue.undo) = (true, None);
    d.rt.state.event(UiEvent::Player(next.clone()));
    assert_eq!(d.said(), None);

    let edit = remove(&mut d);
    (next.queue.answered, next.queue.undo) = (edit, Some(edit));
    d.rt.state.event(UiEvent::Player(next));
    assert!(d.said().is_some());
    assert!(d.rt.state.crosses(), "the last song still shows");
    d.rt.frame(4.);
    assert!(d.said().is_some());
    assert!(!d.rt.state.crosses());
    while sent.try_recv().is_ok() {}
    d.press(Key::Command('z'), CTRL);
    let undone = std::iter::from_fn(|| sent.try_recv().ok()).any(|action| {
        matches!(action, Action::Queue(QueueAction::Undo(n)) | Action::QueueFrom(QueueAction::Undo(n), ..) if n == edit)
    });
    assert!(undone);
}

/// The head stands in for the rows that are picked, with their keys.
#[test]
fn the_keys_of_the_rows_work_in_the_head_of_the_picks() {
    let mut d = Desk::new();
    d.pick(&[1]);
    let was = d.ids();
    let head = |d: &mut Desk| {
        d.rt.update(|_, tx| tx.focus("picks-remove", true));
        d.rt.frame(0.15);
    };
    head(&mut d);
    let alt = Mods {
        alt: true,
        ..Mods::NONE
    };
    d.press(Key::Down, alt);
    d.changed(&was);
    assert_eq!(d.ids()[2], was[1]);
    assert_eq!(d.picked(), [2]);
    head(&mut d);
    d.press(Key::Escape, Mods::NONE);
    assert!(d.picked().is_empty());
    assert_eq!(d.rt.presented_focus_key(), Some("upcoming-2"));
    d.press(Key::Text("u".into()), Mods::NONE);
    d.settle();
    assert!(!d.rt.state.queue_visible());
}

/// From a menu, a page or the keyboard, one song or several.
#[test]
fn songs_that_were_added_can_be_taken_out_again() {
    use featherplay_controller::controller::QueueAction;

    let mut d = Desk::new();
    let was = d.ids();
    let song = d.rt.state.player.as_ref().unwrap().upcoming[2].clone();
    let two = vec![song.clone(), song.clone()];
    for (edit, says) in [
        (QueueAction::PlayNext(song), "Playing next"),
        (QueueAction::PlayNextAll(two.clone()), "Playing next"),
        (QueueAction::Enqueue(two), "Added to queue"),
    ] {
        d.rt.update(move |s, _| {
            let source = s.source();
            assert!(crate::messages::queue(s, edit, None, &[], source));
        });
        d.answered();
        let now = d.ids();
        assert!(now.len() > was.len() && d.said().unwrap().contains(says));
        d.rt.click("notice-act");
        d.changed(&now);
        assert_eq!(d.ids(), was, "{says}");
    }
}

#[test]
fn another_play_offers_only_the_waiting_picks_once() {
    let mut d = Desk::new();
    let tracks = d.rt.state.player.as_ref().unwrap().upcoming[..4].to_vec();
    let picks = vec![tracks[2].clone(), tracks[3].clone(), tracks[2].clone()];
    let mut mixed = picks.clone();
    mixed[0].video_type = featherplay_core::model::VideoType::Episode;
    assert_eq!(super::added(&mixed[..1]), "1 episode you added");
    assert_eq!(super::added(&mixed), "3 items you added");
    let s = &mut d.rt.state;
    assert!(s.edit_queue(QueueAction::PlayNextAll(picks.clone()), s.source()));
    d.answered();
    let mut previous = None;
    for start in [0, 1] {
        let s = &mut d.rt.state;
        assert!(s.play_tracks(tracks.clone(), start, s.source()));
        d.answered();
        if let Some(station) = previous {
            let s = &mut d.rt.state;
            assert!(s.edit_queue(QueueAction::RestorePicks(station), s.source()));
            d.answered();
            assert_eq!(d.ids().len(), 2);
        }
        previous = Some(d.rt.state.player.as_ref().unwrap().queue.station);
        assert!(
            d.said()
                .is_some_and(|text| text.contains("3 songs you added"))
        );
    }
    let before = d.ids();
    d.rt.click("notice-undo");
    d.changed(&before);
    let mut expected = picks.into_iter().map(|t| t.id).collect::<Vec<_>>();
    expected.extend(before);
    assert_eq!(d.ids(), expected);
    assert!(
        matches!(d.rt.state.player.as_ref().unwrap().queue.added.as_slice(), [r] if *r == (0..3))
    );
    assert_eq!(d.said(), None);
    let s = &mut d.rt.state;
    assert!(s.edit_queue(QueueAction::Clear, s.source()));
    d.answered();
    let s = &mut d.rt.state;
    assert!(s.play_tracks(tracks, 0, s.source()));
    d.answered();
    assert_eq!(d.said(), None);
}

#[test]
fn a_part_the_user_added_is_cleared_on_its_own() {
    let mut d = Desk::new();
    let was = d.ids();
    let song = d.rt.state.player.as_ref().unwrap().upcoming[2].clone();
    d.rt.state.send(Action::Queue(
        featherplay_controller::controller::QueueAction::PlayNextAll(vec![song.clone(), song]),
    ));
    d.changed(&was);
    let now = d.ids();
    let first = d.rt.state.player.as_ref().unwrap().upcoming.ids()[0];
    d.rt.click(&format!("clear-added-{}", first.0));
    d.changed(&now);
    assert_eq!(d.ids(), was);
}

#[test]
fn playing_from_a_menu_keeps_its_rows_and_the_next_songs_in_place_at_first() {
    let mut d = Desk::new();
    d.rt.set_system_reduced_motion(false);
    d.rt.state.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    d.rt.set_viewport((1100., 970.), 1.);
    d.settle();
    let (x, y) = d.rt.find("upcoming-1").unwrap();
    d.rt.secondary_down(x, y);
    d.rt.secondary_up(x, y);
    for _ in 0..4 {
        d.settle();
    }
    let top = |d: &Desk, key: &str| d.rt.presented(key).unwrap().0[1];
    let (menu, song) = (top(&d, "song-like"), top(&d, "upcoming-2"));
    let (x, y) = d.rt.find("song-play").unwrap();
    d.rt.pointer_down(x, y);
    d.rt.pointer_up(x, y);
    d.rt.frame(0.);
    probe::wait(&mut d.rt.state, |s| Ok(!s.queue.previous.tracks.is_empty())).unwrap();
    d.rt.update(|_, _| {});
    d.rt.frame(0.);
    let now = (top(&d, "song-like"), top(&d, "upcoming-0"));
    assert_eq!(now, (menu, song));
}

/// Two names go with the only song that was put there by hand, and then two
/// songs that are apart. The others are first drawn where they were.
#[test]
fn every_song_sets_off_from_where_it_was() {
    let mut d = Desk::new();
    let was = d.ids();
    let song = d.rt.state.player.as_ref().unwrap().upcoming[2].clone();
    d.rt.state.send(Action::PlayNext(song));
    d.changed(&was);
    d.rt.set_system_reduced_motion(false);
    d.rt.state.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    let tops = |d: &Desk| -> std::collections::HashMap<_, _> {
        let ids = d.rt.state.player.as_ref().unwrap().upcoming.ids();
        let top = |i| Some(d.rt.presented(&format!("upcoming-{i}"))?.0[1]);
        let rows = ids.iter().enumerate();
        rows.filter_map(|(i, id)| Some((*id, top(i)?))).collect()
    };
    for (rows, names) in [(&[0][..], 2), (&[0, 2], 0)] {
        d.pick(rows);
        let (was, before) = (d.ids(), tops(&d));
        d.rt.click("picks-remove");
        probe::wait(&mut d.rt.state, |s| {
            Ok(s.player.as_ref().unwrap().upcoming.len() < was.len())
        })
        .unwrap();
        d.rt.update(|_, _| {});
        d.rt.frame(0.);
        let first = tops(&d);
        let kept: Vec<_> = first
            .iter()
            .filter_map(|(id, y)| Some((*y, *before.get(id)?)))
            .collect();
        assert!(kept.len() > 1, "{kept:?}");
        for (now, was) in &kept {
            assert!((now - was).abs() <= 1., "from {was} to {now}: {kept:?}");
        }
        let elements = d.rt.elements();
        let going = elements.iter().filter(|e| e.path.contains("/gone/"));
        let titles = ["Added by you", "From "];
        let shown = going.filter(|e| {
            let text = e.text.as_deref().unwrap_or_default();
            titles.iter().any(|title| text.starts_with(title))
        });
        assert_eq!(shown.count(), names);
        for _ in 0..4 {
            d.settle();
        }
        assert_ne!(tops(&d), first, "nothing moved");
        assert!(!d.rt.elements().iter().any(|e| e.path.contains("/gone")));
    }
}
