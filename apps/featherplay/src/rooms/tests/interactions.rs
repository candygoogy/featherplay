use featherplay_integrations::together::Member;
use rune::{Env, Key, Runtime, tooling::HeadlessScopeGuard};

use super::*;

fn press(rt: &mut Runtime<State>, key: Key) {
    crate::probe::press(rt, key);
    rt.frame(0.25);
}

fn shows(rt: &Runtime<State>, text: &str) -> bool {
    rt.elements()
        .iter()
        .any(|e| !e.exiting && e.text.as_deref() == Some(text))
}

fn invite(rt: &mut Runtime<State>) {
    rt.update(|s, _| {
        let code = RoomCode::parse("ABCD-2345").unwrap();
        s.rooms.lookup(code.clone()).unwrap();
        s.event(UiEvent::TogetherNotice(Notice::Ask(Peek {
            code: code.to_string(),
            host: Some("Ana".into()),
            members: 2,
            locked: false,
        })));
    });
    rt.frame(0.);
    rt.frame(0.25);
}

#[test]
fn room_entry_uses_the_saved_name_and_keeps_the_first_preview() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-room", true).unwrap();
    s.settings.listen_together_name = "Alex".into();
    let actions = s.transport.capture_actions();
    let mut rt = crate::probe::mount(s, (1100., 760.));
    rt.set_viewport(crate::ui::size::LEAST, 1.);
    rt.frame(0.25);
    for key in ["room-start", "room-code", "room-preview", "room-host"] {
        let [_, y, _, h] = rt.presented(key).expect(key).0;
        assert!(
            y + h <= rt.state.wheel.bar_top.get(),
            "{key} ends at {}",
            y + h
        );
    }
    rt.set_viewport((1100., 760.), 1.);
    rt.frame(0.25);
    assert!(shows(&rt, "Alex"));
    rt.click("room-edit-name");
    assert_eq!(rt.state.rooms.name.as_ref().unwrap().text, "Alex");
    assert!(rt.state.asking(), "the name is asked over the page");
    rt.click("room-cancel-name");
    rt.frame(0.25);
    rt.frame(0.25);
    assert!(!rt.state.asking());
    let wrong = "No room with that code. Check it with your friend, or ask for the link.";
    rt.click("room-code");
    press(&mut rt, Key::Text("! ".into()));
    rt.click("room-preview");
    assert!(shows(&rt, wrong) && rt.find("notice").is_none());
    rt.click("room-code");
    for _ in 0..90 {
        rt.frame(1. / 60.);
    }
    assert!(shows(&rt, wrong), "it goes before anything is typed");
    press(&mut rt, Key::Text("A".into()));
    assert!(!shows(&rt, wrong));
    rt.update(|s, _| {
        s.rooms
            .lookup(RoomCode::parse("EFGH-4567").unwrap())
            .unwrap();
        s.event(UiEvent::TogetherNotice(Notice::NoRoom));
    });
    rt.frame(0.);
    assert!(shows(&rt, wrong) && rt.find("notice").is_none());
    assert!(rt.find("room-code").is_some());
    rt.update(|s, _| {
        let code = RoomCode::parse("ABCD-2345").unwrap();
        s.rooms.lookup(code.clone()).unwrap();
        for host in ["Ana", "Other"] {
            s.event(UiEvent::TogetherNotice(Notice::Ask(Peek {
                code: code.to_string(),
                host: Some(host.into()),
                members: 2,
                locked: false,
            })));
        }
    });
    rt.frame(0.);
    assert!(!shows(&rt, wrong));
    assert!(shows(&rt, "Join Ana's room?"));
    assert!(shows(&rt, "2 listening"));
    let name = rt.state.rooms.name.as_ref();
    assert_eq!(name.map(|edit| edit.text.as_str()), Some("Alex"));
    assert!(rt.find("room-join").is_some());
    rt.click("room-cancel");
    rt.frame(0.25);
    rt.frame(0.25);
    assert!(rt.find("room-join").is_none());
    assert!(rt.find("room-code").is_some());
    assert!(actions.is_empty());
}

#[test]
fn an_invitation_is_asked_about_where_one_is() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-home", true).unwrap();
    s.settings.listen_together_name = "Alex".into();
    let actions = s.transport.capture_actions();
    let mut rt = crate::probe::mount(s, (1100., 760.));
    invite(&mut rt);
    assert_eq!(rt.state.page, Page::Home);
    assert!(rt.presented("room-join").is_some());
    assert_eq!(rt.presented_focus_key(), Some("room-name"));
    let name = rt.state.rooms.name.as_ref();
    assert_eq!(name.map(|edit| edit.text.as_str()), Some("Alex"));
    press(&mut rt, Key::Escape);
    rt.frame(0.25);
    assert!(!rt.state.asking() && rt.find("room-join").is_none());
    assert_eq!(rt.state.page, Page::Home);
    assert!(matches!(rt.state.rooms.entry, Entry::Ready));
    assert!(actions.is_empty(), "nothing is sent for a no");
}

#[test]
fn the_menu_of_a_seat_stays_for_news_and_goes_with_its_person() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-room", true).unwrap();
    s.event(UiEvent::Together(Some(room(true, Phase::Open))));
    let mut actions = s.transport.capture_actions();
    let mut rt = crate::probe::mount(s, (1100., 760.));
    let seat = |rt: &Runtime<State>, i| format!("room-more-{}-{i}", rt.state.rooms.roster);
    let first = seat(&rt, 1);
    rt.click(&first);
    rt.frame(0.25);
    let mut news = room(true, Phase::Open);
    news.cant_hear = vec!["c".into()];
    rt.update(move |s, _| s.event(UiEvent::Together(Some(news))));
    rt.frame(0.25);
    assert!(
        rt.presented("room-remove").is_some(),
        "news of the room closed it"
    );
    // The one it was opened for goes. The next one now has that place.
    let mut left = room(true, Phase::Open);
    left.members.remove(1);
    rt.update(move |s, _| s.event(UiEvent::Together(Some(left))));
    rt.frame(0.25);
    rt.frame(0.25);
    assert!(rt.find("room-remove").is_none());
    assert!(actions.is_empty());
    let next = seat(&rt, 1);
    rt.click(&next);
    rt.frame(0.25);
    rt.click("room-remove");
    assert!(
        matches!(actions.try_recv().unwrap(), Action::Together(RoomAction::Remove(id)) if id == "c")
    );
}

/// A dialog that comes in the same frame has the view built a second time in it.
#[test]
fn the_seats_get_as_high_with_a_second_view_in_the_frame() {
    let _scope = HeadlessScopeGuard::enter();
    let few = room(true, Phase::Open);
    let mut many = few.clone();
    for i in 0..4 {
        let mut one = many.members[1].clone();
        one.id = format!("more-{i}");
        many.members.push(one);
    }
    let run = |twice: bool| {
        let mut s = crate::probe::start("still-room", true).unwrap();
        s.event(UiEvent::Together(Some(few.clone())));
        let mut rt = crate::probe::mount(s, (480., 760.));
        rt.frame(0.5);
        let high = |rt: &Runtime<State>| rt.presented("room-seats").unwrap().0[3];
        let mut highs = vec![high(&rt)];
        // More, fewer, and turned round on the way there and on the way back.
        for (turns, to) in [(60, &many), (60, &few), (3, &many), (3, &few), (60, &many)] {
            let views = rt.stats.commits;
            let to = to.clone();
            rt.update(|s, _| {
                s.event(UiEvent::Together(Some(to)));
                s.confirm_close = twice;
            });
            for n in 0..turns {
                rt.frame(1. / 60.);
                if n == 0 {
                    assert_eq!(rt.stats.commits - views, 1 + u64::from(twice));
                    rt.update(|s, _| s.confirm_close = false);
                }
                highs.push(high(&rt));
            }
        }
        highs
    };
    let once = run(false);
    assert!(once[60] > once[0] + 50. && once[120] == once[0]);
    assert_eq!(once, run(true));
}

#[test]
fn a_seat_goes_with_its_person_when_somebody_before_it_leaves() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-room", true).unwrap();
    s.event(UiEvent::Together(Some(room(true, Phase::Open))));
    let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), Env::new(true, 1.));
    // Where it is drawn, which is not yet where it will rest.
    let at = |rt: &Runtime<State>, id: &str| {
        let key = format!("room-seat-{id}");
        let mut all = rt.elements().into_iter();
        let seat = all.find(|e| !e.exiting && e.key.as_deref() == Some(&key));
        seat.unwrap().rect
    };
    let rest = |rt: &mut Runtime<State>| {
        for _ in 0..60 {
            rt.frame(1. / 60.);
        }
    };
    rt.frame(0.);
    rest(&mut rt);
    let (first, last) = (at(&rt, "b"), at(&rt, "c"));
    // As the relay tells it, with no press on that frame.
    let news = |rt: &mut Runtime<State>, view| {
        let post = rt.state.post();
        post.send(move |s| s.event(UiEvent::Together(Some(view))));
        rt.frame(1. / 60.);
        rt.frame(1. / 60.);
    };
    let mut left = room(true, Phase::Open);
    left.members.remove(1);
    news(&mut rt, left);
    let going = at(&rt, "c");
    assert!(
        going[0] < last[0] && going[0] > last[0] - 30.,
        "it was at {last:?} and is at {going:?}"
    );
    rest(&mut rt);
    let rests = at(&rt, "c");
    // Two stand where three did, half a place further in on either side.
    let half = (last[0] - first[0]) * 0.5;
    assert!((rests[0] - (last[0] - half)).abs() < 0.5, "{rests:?}");
    assert_eq!(rests[1], last[1]);
    // Up next takes some of the width, which is nobody's coming or going.
    rt.set_viewport((1300., 760.), 1.);
    rest(&mut rt);
    let wide = at(&rt, "c");
    rt.click("queue");
    rt.frame(1. / 60.);
    let beside = at(&rt, "c");
    assert!(beside[0] < wide[0] - 20., "{wide:?} {beside:?}");
    rest(&mut rt);
    assert_eq!(beside, at(&rt, "c"), "it went there after the panel");
}

#[test]
fn sharing_waits_for_an_open_room_and_keeps_the_hosts_skip_setting() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-room", true).unwrap();
    s.settings.listen_together_skip_unplayable = true;
    let mut actions = s.transport.capture_actions();
    s.event(UiEvent::Together(Some(room(true, Phase::Connecting))));
    let mut rt = crate::probe::mount(s, (1100., 900.));
    assert!(rt.find("room-copy").is_none());
    assert!(rt.find("room-reveal").is_none());
    rt.update(|s, _| {
        let mut host = room(true, Phase::Open);
        host.settings.skip_unplayable = s.settings.listen_together_skip_unplayable;
        s.event(UiEvent::Together(Some(host)));
    });
    rt.frame(0.);
    assert!(rt.find_by_role("button", "Copy invite link").is_ok());
    assert!(!rt.state.rooms.show_code);
    rt.click("room-reveal");
    assert!(rt.state.rooms.show_code);
    assert!(
        !shows(&rt, "ABCD-2345"),
        "inspection exposed the secure code"
    );
    rt.click("room-everyone");
    assert!(
        matches!(actions.try_recv().unwrap(), Action::Together(RoomAction::Settings(v))
        if v.control == Control::Everyone && v.skip_unplayable)
    );
    assert!(rt.state.settings.listen_together_everyone);
    assert!(rt.state.settings.listen_together_skip_unplayable);
    rt.click("room");
    assert!(!rt.state.rooms.show_code);
    assert!(rt.state.rooms.view.is_some());
    assert!(actions.is_empty());
}

#[test]
fn the_focused_control_follows_the_seats_as_a_room_shrinks() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-home", true).unwrap();
    s.settings.zoom = 150;
    crate::rooms::moment(&mut s, "many").unwrap();
    let mut rt = crate::probe::mount(s, (480., 600.));
    rt.set_system_reduced_motion(false);
    rt.step_headless(0.65);
    let last = format!("room-more-{}-9", rt.state.rooms.roster);
    rt.update(|_, tx| {
        tx.focus(last.clone(), true);
        tx.scroll_key_to(last, 64.);
    });
    rt.step_headless(0.5);
    press(&mut rt, Key::Enter);
    rt.step_headless(0.38);
    assert_eq!(rt.presented_focus_key(), Some("room-remove"));
    let mut view = rt.state.rooms.view.clone().unwrap();
    view.members.truncate(4);
    rt.state
        .post()
        .send(move |s| s.event(UiEvent::Together(Some(view))));
    rt.frame(0.);
    for _ in 0..54 {
        rt.step_headless(1. / 60.);
    }
    assert_eq!(rt.presented_focus_key(), Some("room-copy"));
    let top = rt.presented("room-page").unwrap().0[1];
    let [_, y, _, h] = rt.presented("room-copy").unwrap().0;
    assert!(
        y >= top && y + h <= rt.state.wheel.bar_top.get(),
        "Copy at {y}"
    );
}

#[test]
fn the_room_code_and_its_button_stay_above_the_player() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-home", true).unwrap();
    s.settings.zoom = 150;
    crate::rooms::moment(&mut s, "many").unwrap();
    let mut rt = crate::probe::mount(s, (480., 600.));
    for still in [true, false] {
        rt.set_system_reduced_motion(still);
        rt.step_headless(0.5);
        rt.update(|_, tx| tx.scroll_to_instant("room-page", 0., 0.));
        rt.frame(0.);
        rt.update(|_, tx| {
            tx.focus("room-copy", true);
            tx.scroll_into_view("room-copy");
        });
        rt.step_headless(0.5);
        press(&mut rt, Key::Down);
        rt.step_headless(0.5);
        assert_eq!(rt.presented_focus_key(), Some("room-reveal"));
        press(&mut rt, Key::Enter);
        for _ in 0..51 {
            rt.step_headless(1. / 60.);
        }
        let top = rt.presented("room-page").unwrap().0[1];
        let bottom = rt.state.wheel.bar_top.get();
        for key in ["room-code-shown-line", "room-reveal"] {
            let [_, at, _, height] = rt.presented(key).unwrap().0;
            assert!(at >= top && at + height <= bottom, "{key} is clipped");
        }

        // A later repaint must not take the next wheel back to the code.
        let [x, y, w, h] = rt.presented("room-page").unwrap().0;
        rt.wheel(x + w / 2., y + h / 2., -220.);
        rt.step_headless(0.7);
        let before = rt.scroll_offset_f64("room-page").unwrap().1;
        rt.update(|s, _| s.desktop.has_tray = !s.desktop.has_tray);
        rt.step_headless(0.5);
        rt.wheel(x + w / 2., y + h / 2., -108.);
        rt.step_headless(0.7);
        let after = rt.scroll_offset_f64("room-page").unwrap().1;
        assert!(
            after > before,
            "the page turned back from {before} to {after}"
        );
        press(&mut rt, Key::Enter);
    }
}

#[test]
fn a_rejected_room_code_shows_why_beside_the_field() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-room", true).unwrap();
    s.settings.zoom = 150;
    let mut rt = crate::probe::reduced(s, (480., 600.));
    rt.update(|_, tx| {
        tx.focus("room-code", true);
        tx.scroll_into_view("room-code");
    });
    rt.frame(0.25);
    press(&mut rt, Key::Text("!".into()));
    press(&mut rt, Key::Enter);
    rt.step_headless(0.4);
    assert_eq!(rt.presented_focus_key(), Some("room-code"));
    let bottom = rt.state.wheel.bar_top.get();
    let [_, at, _, height] = rt.presented("room-wrong").unwrap().0;
    assert!(at + height <= bottom, "the explanation is clipped");
}

#[test]
fn an_invitation_answer_keeps_the_next_control_in_view() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-room", true).unwrap();
    s.settings.zoom = 150;
    crate::rooms::moment(&mut s, "looking").unwrap();
    let mut rt = crate::probe::reduced(s, (480., 600.));
    rt.update(|_, tx| {
        tx.focus("room-privacy", true);
        tx.scroll_into_view("room-privacy");
    });
    rt.frame(0.25);
    rt.state
        .post()
        .send(|s| s.event(UiEvent::TogetherNotice(Notice::NoRoom)));
    rt.step_headless(0.4);
    assert_eq!(rt.presented_focus_key(), Some("room-privacy"));
    let [x, y, _, h] = rt.presented("room-privacy").unwrap().0;
    let [left, top, ..] = rt.presented("room-page").unwrap().0;
    assert!(x - 4. >= left, "the scroll view clips the outer focus ring");
    assert!(y >= top);
    assert!(y + h <= rt.state.wheel.bar_top.get());
}

#[test]
fn room_button_stays_beside_navigation_and_clear_of_the_window_controls() {
    let _scope = HeadlessScopeGuard::enter();
    for (page, width, system, folded) in [
        ("still-home", 860., false, true),
        ("still-home", 1100., true, false),
        ("still-now-playing", 1100., false, false),
        ("still-now-playing", 1568., true, true),
    ] {
        let mut s = crate::probe::start(page, true).unwrap();
        s.settings.system_title_bar = system;
        s.settings.sidebar_collapsed = folded;
        s.settings.queue_open = true;
        s.settings.nowplaying_side_open = true;
        s.event(UiEvent::Together(Some(room(false, Phase::Open))));
        let _actions = s.transport.capture_actions();
        let mut rt = crate::probe::mount(s, (width, 760.));
        // The narrow queue is a sheet whose backdrop consumes all header presses.
        assert_eq!(rt.state.queue_visible(), width > 860.);
        let (back, button) = if rt.state.page.is_stage() {
            ("song-back", "song-room")
        } else {
            ("back", "room")
        };
        let [x, _, w, _] = rt.presented(button).unwrap().0;
        let [back, _, bw, _] = rt.presented(back).unwrap().0;
        let right = rt.presented("caption").map_or(width, |(rect, _)| rect[0]);
        assert!(back + bw <= x && x + w <= right);
        rt.click(button);
        assert_eq!(rt.state.page, Page::Room);
    }
}

#[test]
fn full_room_keyboard_reveals_end_and_the_last_guest_in_a_short_window() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-home", true).unwrap();
    let mut host = room(true, Phase::Open);
    host.members.truncate(1);
    host.members.extend((1..10).map(|i| Member {
        id: format!("g{i}"),
        name: format!("Guest {i}"),
        host: false,
    }));
    s.event(UiEvent::Together(Some(host)));
    let mut actions = s.transport.capture_actions();
    let mut rt = crate::probe::mount(s, (1100., 600.));
    rt.update(|_, tx| tx.focus("room", true));
    press(&mut rt, Key::Enter);
    let focused = |rt: &Runtime<State>, name| {
        let button = rt.find_by_role("button", name).unwrap();
        let [_, top, _, height] = rt.presented("room-page").unwrap().0;
        let [_, y, _, h] = button.rect;
        assert!(
            button.focused && h > 0. && y >= top && y + h <= top + height,
            "{name} at {y} + {h}, focused {:?}",
            rt.presented_focus_key()
        );
    };
    focused(&rt, "Copy invite link");
    press(&mut rt, Key::End);
    focused(&rt, "End the room");
    // The code and the link stand between it and the people.
    let up = |rt: &mut Runtime<State>, times| {
        for _ in 0..times {
            press(rt, Key::Up);
        }
    };
    up(&mut rt, 3);
    focused(&rt, "More about Guest 9");
    press(&mut rt, Key::Down);
    focused(&rt, "Copy invite link");
    up(&mut rt, 2);
    focused(&rt, "More about Guest 8");
    // A replacement row must never inherit the departed listener's action.
    let mut changed = rt.state.rooms.view.clone().unwrap();
    changed.members.remove(8);
    rt.state
        .post()
        .send(move |s| s.event(UiEvent::Together(Some(changed))));
    rt.frame(0.);
    rt.frame(0.25);
    focused(&rt, "Copy invite link");
    up(&mut rt, 1);
    focused(&rt, "More about Guest 9");
    press(&mut rt, Key::Enter);
    assert!(rt.presented("room-remove").is_some());
    assert_eq!(rt.presented_focus_key(), Some("room-remove"));
    press(&mut rt, Key::Escape);
    focused(&rt, "More about Guest 9");
    press(&mut rt, Key::Enter);
    assert!(actions.is_empty());
    press(&mut rt, Key::Enter);
    rt.frame(0.25);
    assert!(
        matches!(actions.try_recv().unwrap(), Action::Together(RoomAction::Remove(id)) if id == "g9")
    );
    focused(&rt, "Copy invite link");
    press(&mut rt, Key::Escape);
    assert_eq!(rt.state.page, Page::Home);
    assert_eq!(rt.presented_focus_key(), Some("room"));
    assert!(actions.is_empty());
}

#[test]
fn starting_and_ending_a_room_keep_focus_on_the_page() {
    let _scope = HeadlessScopeGuard::enter();
    for (width, keyboard) in [(480., false), (480., true), (1100., true)] {
        let mut s = crate::probe::start("still-room", true).unwrap();
        let mut actions = s.transport.capture_actions();
        let mut rt = crate::probe::mount(s, (width, 600.));
        let change = |rt: &mut Runtime<State>, phase: Option<Phase>| {
            rt.state
                .post()
                .send(move |s| s.event(UiEvent::Together(phase.map(|p| room(true, p)))));
            rt.frame(0.);
            rt.frame(0.25);
        };
        for (key, target) in [("room-start", "room-copy"), ("room-leave", "room-start")] {
            if keyboard {
                rt.update(|_, tx| tx.focus(key, true));
                rt.frame(0.);
                press(&mut rt, Key::Enter);
            } else {
                rt.click(key);
                rt.frame(0.25);
            }
            if key == "room-start" {
                // Offline Start is refused without sending. Enter must try again.
                if keyboard {
                    assert_eq!(rt.presented_focus_key(), Some("room-start"));
                    rt.update(|s, _| s.dismiss_notice());
                    press(&mut rt, Key::Enter);
                    assert!(rt.state.said().is_some());
                }
                change(&mut rt, Some(Phase::Connecting));
                let at = rt.elements().into_iter().find(|e| e.focused).unwrap();
                assert_ne!(at.key.as_deref(), Some("room-leave"));
                assert!(
                    at.rect[1] >= crate::chrome::HEIGHT
                        && at.rect[1] + at.rect[3] <= rt.state.wheel.bar_top.get(),
                    "waiting on {:?} at {:?}",
                    at.key,
                    at.rect
                );
                change(&mut rt, Some(Phase::Open));
            } else {
                change(&mut rt, None);
            }
            let at = rt.elements().into_iter().find(|e| e.focused).unwrap();
            assert_eq!(at.key.as_deref(), Some(target));
            assert!(at.rect[1] + at.rect[3] <= rt.state.wheel.bar_top.get());
            assert_eq!(at.focus_visible, keyboard);
            if !keyboard && key == "room-start" {
                press(&mut rt, Key::Text(" ".into()));
                assert!(
                    std::iter::from_fn(|| actions.try_recv().ok())
                        .any(|a| matches!(a, Action::Toggle))
                );
            }
        }
        rt.click("room-start");
        rt.frame(0.25);
        rt.update(|_, tx| tx.focus("search", true));
        rt.frame(0.);
        change(&mut rt, Some(Phase::Open));
        assert_eq!(rt.presented_focus_key(), Some("search"));
        // A second Enter on Rejoin is not one on what ends the room.
        change(&mut rt, Some(Phase::Lost));
        rt.update(|_, tx| tx.focus("room-rejoin", true));
        rt.frame(0.);
        press(&mut rt, Key::Enter);
        change(&mut rt, Some(Phase::Connecting));
        assert_eq!(rt.presented_focus_key(), Some("room"));
        change(&mut rt, None);
        rt.update(|s, tx| {
            s.rooms.entry = Entry::Starting;
            tx.focus("room-status", true);
        });
        rt.frame(0.);
        rt.state
            .post()
            .send(|s| s.event(UiEvent::TogetherNotice(Notice::Unavailable)));
        rt.frame(0.);
        rt.frame(0.25);
        assert_eq!(rt.presented_focus_key(), Some("room-start"));
        invite(&mut rt);
        press(&mut rt, Key::Enter);
        change(&mut rt, Some(Phase::Open));
        assert_eq!(rt.presented_focus_key(), Some("room-copy"));
    }
}

#[test]
fn a_lost_or_ended_room_only_reports_music_that_is_playing() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-room", true).unwrap();
    s.rooms.changed(Some(room(false, Phase::Lost)));
    let mut rt = crate::probe::reduced(s, (1100., 760.));
    for (playing, audible) in [(false, false), (true, false), (true, true)] {
        rt.update(|s, _| {
            let mut p = s.player.clone().unwrap();
            (p.playing, p.audible, p.loading) = (playing, audible, playing && !audible);
            s.event(UiEvent::Player(p));
        });
        rt.frame(0.);
        assert_eq!(
            shows(&rt, "Lost the room. Your music keeps playing."),
            audible
        );
        for notice in [
            Notice::Lost,
            Notice::Gone,
            Notice::Ended {
                reason: "host_left".into(),
                host: "Sam".into(),
            },
        ] {
            rt.state.dismiss_notice();
            rt.state.event(UiEvent::TogetherNotice(notice));
            let message = rt.state.said().unwrap();
            assert_eq!(
                message.contains("music keeps playing"),
                audible,
                "{message}"
            );
        }
    }
}

#[test]
fn losing_the_connection_never_puts_leave_under_enter() {
    let _scope = HeadlessScopeGuard::enter();
    for (host, key) in [
        (true, "room-copy"),
        (false, "room-copy"),
        (false, "room-reveal"),
        (false, "room-catch"),
        (true, "room-host"),
        (true, "room-everyone"),
        (true, "room-skip"),
        (true, "room-lock"),
        (true, "room-rejoin"),
        (true, "seat"),
        (true, "room-remove"),
    ] {
        let mut s = crate::probe::start("still-room", true).unwrap();
        let mut v = room(
            host,
            if key == "room-rejoin" {
                Phase::Lost
            } else {
                Phase::Open
            },
        );
        if key == "room-everyone" {
            v.settings.control = Control::Everyone;
        }
        v.following = false;
        s.event(UiEvent::Together(Some(v)));
        let mut actions = s.transport.capture_actions();
        let mut rt = crate::probe::mount(s, (1100., 760.));
        let seat = format!("room-more-{}-1", rt.state.rooms.roster);
        let key = if key == "seat" { seat.as_str() } else { key };
        if key == "room-remove" {
            rt.click(&seat);
            rt.frame(0.25);
        }
        rt.update(|_, tx| tx.focus(key, host));
        rt.frame(0.);
        assert_eq!(rt.presented_focus_key(), Some(key));
        for phase in [Phase::Reconnecting, Phase::Open] {
            rt.state
                .post()
                .send(move |s| s.event(UiEvent::Together(Some(room(host, phase)))));
            rt.frame(0.);
            rt.frame(0.25);
            assert_ne!(
                rt.presented_focus_key(),
                Some("room-leave"),
                "{key} {phase:?}"
            );
            press(&mut rt, Key::Enter);
            assert!(
                !std::iter::from_fn(|| actions.try_recv().ok())
                    .any(|a| matches!(a, Action::Together(RoomAction::Leave))),
                "{key} {phase:?}"
            );
        }
    }
}
