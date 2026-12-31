use std::cell::RefCell;

use rune::{Env, Key, Runtime, tooling::HeadlessScopeGuard};

use super::moves::Part;
use super::*;

const FRAME: f64 = 1. / 60.;

fn window(size: (f32, f32)) -> Runtime<State> {
    let s = crate::probe::start("still-home", true).unwrap();
    let mut rt = crate::shell::app(s).headless_runtime(size, Env::new(true, 1.));
    rt.set_system_reduced_motion(true);
    rt.frame(0.);
    rt
}

fn rest(rt: &mut Runtime<State>) {
    for _ in 0..4 {
        rt.frame(FRAME);
    }
}

fn place(rt: &Runtime<State>, key: &str) -> [f32; 4] {
    rt.presented(key).unwrap_or_else(|| panic!("no {key}")).0
}

#[test]
fn deleting_a_playlist_keeps_its_picture_on_the_message() {
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("playlist", true).unwrap();
    let mut rt = crate::browse::tests::still(s, (1280., 800.));
    let url = crate::browse::playlist(&rt.state)
        .unwrap()
        .summary
        .thumbnail
        .clone()
        .unwrap();
    crate::browse::tests::wait_for(&mut rt, "cover", |rt| {
        art::held(&rt.state, &url, card::COVER).is_some()
    });
    rt.click("playlist-tools");
    rt.click("playlist-delete");
    rt.click("playlist-delete-confirm");
    crate::browse::tests::wait_for(&mut rt, "deleted", |rt| rt.state.messages.short.is_some());
    let message = &rt.state.messages.short.as_ref().unwrap().message;
    assert_eq!(message.mark, Mark::Gone);
    assert!(message.covers.iter().any(|c| c.url == url));
}

#[test]
fn clicking_undo_leaves_no_keyboard_ring() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window((1100., 760.));
    rt.update(|s, _| s.tell(Message::of("A song", "Added").undo("Undo".into(), |_| {})));
    rest(&mut rt);
    rt.click("notice-undo");
    rest(&mut rt);
    assert!(rt.find("notice").is_none());
    assert!(
        !rt.elements().iter().any(|e| e.focused && e.focus_visible),
        "{:?}",
        rt.presented_focus_key()
    );
}

#[test]
fn the_next_undo_cannot_take_a_press_for_the_last_one() {
    let _scope = HeadlessScopeGuard::enter();
    for still in [true, false] {
        for way in ["before", "after", "enter", "reader", "stall"] {
            let mut rt = window((1100., 760.));
            let done = Rc::new(RefCell::new(Vec::new()));
            let tell = |s: &mut State, title, id| {
                let done = done.clone();
                s.tell(
                    Message::of(title, "Playlist renamed")
                        .done()
                        .act("Undo", move |_| done.borrow_mut().push(id)),
                );
            };
            rt.set_system_reduced_motion(still);
            rt.update(|s, _| tell(s, "One", 1));
            rest(&mut rt);
            let (x, y) = rt.find("notice-act").unwrap();
            rt.pointer_move(x, y);
            rt.update(|_, tx| tx.focus("notice-act", true));
            rt.frame(0.);
            rt.update(|s, _| tell(s, "Two", 2));
            // Before the first frame with the new words, or just after it.
            if way == "before" {
                rt.pointer_down(x, y);
            }
            if way == "enter" {
                rt.key(Key::Enter.into());
                rt.key_up(Key::Enter.into());
            }
            rt.frame(0.);
            rt.frame(0.012);
            match way {
                "after" => rt.pointer_down(x, y),
                "enter" | "stall" => {
                    crate::probe::tap(&mut rt, Key::Enter);
                }
                "reader" => {
                    let click = rune::a11y::Action::Click;
                    rt.accessibility_action("notice-act", click, None);
                }
                _ => {}
            }
            rt.frame(if way == "stall" { 0.720 } else { 0.066 });
            // Even a long press belongs to the message it began on.
            rt.frame(TURN);
            if matches!(way, "before" | "after") {
                rt.pointer_up(x, y);
            }
            rt.frame(0.);
            assert!(done.borrow().is_empty(), "{way}, still: {still}");
            // Then the same place works without moving away first.
            rt.click("notice-act");
            assert_eq!(done.take(), [2], "{way}, still: {still}");
        }
    }
}

#[test]
fn close_waits_for_the_words_of_the_new_message() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window((1100., 760.));
    rt.set_system_reduced_motion(false);
    let failed = |name| {
        Message::of(name, "Couldn't rename")
            .failed()
            .act("Try again", |_| {})
    };
    rt.update(|s, _| s.tell(failed("One")));
    rest(&mut rt);
    rt.update(|_, tx| tx.focus("dismiss-notice", true));
    rt.frame(0.5);
    rt.state.post().send(move |s| s.tell(failed("Two")));
    rt.frame(0.);
    rt.frame(0.012);
    crate::probe::press(&mut rt, Key::Enter);
    assert_eq!(rt.state.messages.failed.len(), 2);
    rt.frame(TURN);
    rest(&mut rt);
    crate::probe::press(&mut rt, Key::Enter);
    assert_eq!(rt.state.messages.failed.len(), 1);
}

#[test]
fn the_same_undo_returns_ready_after_a_brief_interruption() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window((480., 600.));
    rt.set_system_reduced_motion(false);
    rt.update(|s, _| s.tell(Message::of("A song", "Added").undo("Undo".into(), |_| {})));
    rest(&mut rt);
    rt.frame(0.5);
    rt.update(|s, _| s.sidebar.open = true);
    rt.frame(0.020);
    rt.update(|s, _| s.sidebar.open = false);
    rest(&mut rt);
    rt.click("notice-undo");
    assert!(rt.state.messages.short.is_none());
}

#[test]
fn a_press_is_for_its_own_message() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window((480., 700.));
    let done = Rc::new(RefCell::new(String::new()));
    let tell = |s: &mut State, text: &str, fails: bool| {
        let (name, done) = (text[..1].to_owned(), done.clone());
        let message = Message::of(text, "Saved");
        let message = if fails { message.failed() } else { message };
        s.tell(message.act("Undo", move |_| done.borrow_mut().push_str(&name)));
    };
    for (first, second, fails) in [("A", "C", false), ("B", "D", true)] {
        rt.update(|s, _| tell(s, first, fails));
        rest(&mut rt);
        let (x, y) = rt.find("notice-act").unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(0.);
        rt.update(|s, _| tell(s, second, fails));
        rest(&mut rt);
        assert!(rt.find("said-last").is_none());
        rt.pointer_up(x, y);
        rt.frame(0.);
        assert_eq!(done.borrow().as_str(), "", "it was pressed for {first}");
        rt.frame(TURN);
        rt.click("notice-act");
        assert_eq!(done.take(), second);
        rt.update(|s, _| s.dismiss_notice());
        rest(&mut rt);
    }
}

#[test]
fn a_message_waits_for_a_hand_and_goes_without_a_frame_in_between() {
    let _scope = HeadlessScopeGuard::enter();
    for width in [480., 860., 1100.] {
        let mut rt = window((width, 700.));
        // The page gets its covers first.
        let mut quiet = 0;
        for _ in 0..500 {
            quiet = if rt.next_wake().is_none() {
                quiet + 1
            } else {
                0
            };
            if quiet == 20 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
            rt.frame(FRAME);
        }
        assert_eq!(quiet, 20, "the page does not rest at {width}");
        rt.update(|s, _| s.tell(Message::of("A song", "Saved").act("Undo", |_| {})));
        rest(&mut rt);
        let [x, y, w, h] = place(&rt, "notice-act");
        assert!(w >= 44. && h >= 32., "{w} by {h} at {width}");
        // It only waits for its end now.
        let wake = rt.next_wake().unwrap().as_secs_f64();
        assert!((5.8..6.).contains(&wake), "a frame in {wake} at {width}");
        // Six seconds begin again when the pointer leaves.
        rt.frame(5.);
        rt.pointer_move(x + w * 0.5, y + 2.);
        rt.frame(0.);
        rt.frame(20.);
        rt.pointer_move(4., 4.);
        rt.frame(0.);
        rt.frame(5.5);
        assert!(rt.state.said().is_some(), "left early at {width}");
        rt.frame(0.6);
        rest(&mut rt);
        assert!(rt.find("notice").is_none(), "stayed at {width}");
        // The pointer's own fades are over too.
        rt.frame(1.);
        rt.frame(1.);
        assert_eq!(rt.wake_deadline(), None);
    }
}

#[test]
fn closing_a_saved_message_does_not_undo_it() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window((480., 600.));
    rt.update(|s, _| {
        s.tell(
            Message::of("A song", "Saved to favourites")
                .undo("Undo".into(), |_| panic!("Close must leave the song saved")),
        );
    });
    rest(&mut rt);
    rt.update(|_, tx| tx.focus("dismiss-notice", true));
    rest(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("dismiss-notice"));
    rt.frame(20.);
    assert!(rt.find("notice-undo").is_some());
    rt.key(Key::Enter.into());
    rt.key_up(Key::Enter.into());
    rest(&mut rt);
    assert!(rt.find("notice").is_none());
}

/// What was done is said first, and what failed is there again after it. Time in which
/// nobody can read it does not count.
#[test]
fn what_failed_comes_back_until_it_is_answered() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window((1100., 760.));
    let says = |rt: &Runtime<State>, what: &str| {
        let mut all = rt
            .elements()
            .into_iter()
            .filter(|e| e.path.contains("/said/"));
        all.any(|e| e.text.as_deref() == Some(what))
    };
    rt.update(|s, _| s.notice("Couldn't save it. Try again."));
    rest(&mut rt);
    assert!(says(&rt, "Couldn't save it"));
    rt.update(|s, _| s.tell(Message::of("A song", "Added").done()));
    rest(&mut rt);
    assert!(says(&rt, "A song"));
    rt.update(|s, _| s.confirm_close = true);
    rt.frame(60.);
    rt.update(|s, _| s.confirm_close = false);
    rest(&mut rt);
    assert!(says(&rt, "A song"), "it went under a dialog");
    rt.frame(4.);
    rest(&mut rt);
    assert!(says(&rt, "Couldn't save it"), "what failed is gone");
    rt.frame(600.);
    assert!(says(&rt, "Couldn't save it"));

    // Closed from the keyboard, the focus is where it was.
    rt.update(|_, tx| tx.focus("next", true));
    rt.frame(0.);
    rt.update(|_, tx| tx.focus("dismiss-notice", true));
    rt.frame(0.);
    rt.key(Key::Enter.into());
    rt.key_up(Key::Enter.into());
    rest(&mut rt);
    assert!(rt.find("notice").is_none());
    assert_eq!(rt.presented_focus_key(), Some("next"));
    assert!(rt.elements().iter().any(|e| e.focused && e.focus_visible));
}

#[test]
fn long_names_leave_room_for_the_actions_and_keep_their_full_label() {
    let _scope = HeadlessScopeGuard::enter();
    let list = "月明かりの中で静かに聴きたいピアノ曲集".repeat(6);
    let title = "東京の夜を歩くための音楽".repeat(7);
    for language in ["pt-BR", "en"] {
        let mut s = crate::probe::start("album", true).unwrap();
        s.settings.language = language.into();
        crate::i18n::Language::new(&s.settings);
        let mut song = s.browse_visible_song(0).unwrap().clone();
        song.title.clone_from(&title);
        s.transport
            .catalog
            .fixtures()
            .unwrap()
            .fail_next_add(featherplay_ytm::ApiError::Network("offline".into()));
        let reply = s.hold_reply(|s| {
            crate::playlists::put(
                s,
                s.source(),
                (
                    featherplay_core::model::PlaylistId("PL1".into()),
                    list.clone(),
                ),
                vec![song; 30],
                vec![],
            )
        });
        reply(&mut s);
        let mut rt = crate::browse::tests::still(s, (480., 600.));
        rt.set_viewport((320., 400.), 1.5);
        rest(&mut rt);
        let label = read(&rt).unwrap();
        assert!(label.contains(&list) && label.contains(&title) && label.contains("30"));
        let lines: f32 = rt
            .elements()
            .iter()
            .filter(|e| {
                e.path.contains("/said/")
                    && !e.path.contains("notice-act")
                    && !e.path.contains("dismiss-notice")
            })
            .filter_map(|e| {
                e.text_style
                    .as_ref()
                    .map(|font| e.rect[3] / font.line_height)
            })
            .sum();
        assert!((2.9..=3.1).contains(&lines), "{language}: {lines} lines");
        for key in ["dismiss-notice", "notice-act"] {
            let [x, y, w, h] = place(&rt, key);
            assert!(
                x >= 0. && y >= 0. && x + w <= 320. && y + h <= 400.,
                "{language} {key} at {x}, {y}"
            );
        }
    }
}

/// Over the middle of the bar, clear of the window's edges and of Up next, with room for
/// its button after the words of any language.
#[test]
fn the_card_keeps_to_its_place_at_every_width() {
    let _scope = HeadlessScopeGuard::enter();
    let texts = [
        (
            "Ein ziemlich langer Name einer Wiedergabeliste, und noch mehr davon",
            "Zur Warteschlange hinzugefügt, 128 Titel",
            "Rückgängig machen",
        ),
        (
            "No se han podido añadir las canciones a la lista de reproducción",
            "Comprueba la conexión y vuelve a intentarlo más tarde.",
            "Volver a intentarlo",
        ),
        ("Hi", "Saved", "Undo"),
    ];
    for (width, scale) in [
        (480., 1.),
        (480., 1.5),
        (860., 1.5),
        (1100., 1.),
        (1568., 1.),
    ] {
        for queue in [false, true] {
            let mut rt = window((width, 760.));
            rt.set_viewport((width, 760.), scale);
            rt.frame(0.);
            if rt.state.queue_visible() != queue {
                rt.update(|s, _| s.toggle_queue());
            }
            rest(&mut rt);
            for (thing, event, act) in texts {
                for fails in [false, true] {
                    let message = Message::of(thing, event);
                    let message = if fails {
                        message.failed()
                    } else {
                        message.done()
                    };
                    rt.update(|s, _| s.tell(message.act(act, |_| {})));
                    rest(&mut rt);
                    let at = format!("{thing}, {fails}, {width}, {queue}");
                    let Some(([x, y, w, h], _)) = rt.presented("notice") else {
                        // All of a narrow window is Up next.
                        assert!(queue && width < 600., "no card: {at}");
                        continue;
                    };
                    let bar = place(&rt, "player-bar");
                    let middle = bar[0] + bar[2] * 0.5;
                    assert!((x + w * 0.5 - middle).abs() <= 1., "{x}, {w}: {at}");
                    assert!((y + h + 10. - bar[1]).abs() <= 1., "{y}, {h}: {at}");
                    assert!(w <= 440. && x >= 12., "{w} wide: {at}");
                    if queue && width > 1000. {
                        let panel = place(&rt, "queue-content")[0];
                        assert!(x + w <= panel, "to {} of {panel}: {at}", x + w);
                    }
                    let [ax, ay, aw, ah] = place(&rt, "notice-act");
                    assert!(ax >= x + 8. && ax + aw <= x + w - 8., "{ax}, {aw}: {at}");
                    assert!(ay + ah <= y + h - 8., "{ay}, {ah}: {at}");
                    let [cx, cy, cw, ch] = place(&rt, "dismiss-notice");
                    assert!(cx + cw <= x + w && cy + ch <= y + h, "{at}");
                    assert!(ax + aw <= cx || cy + ch <= ay, "{at}");
                    let all = rt.elements().into_iter();
                    let words =
                        all.filter(|e| e.path.contains("/said/") && !e.path.contains("notice-act"));
                    for e in words.filter(|e| e.text.is_some()) {
                        let [tx, ty, tw, th] = e.rect;
                        let clear =
                            (tx + tw <= ax || ty + th <= ay) && (tx + tw <= cx || ty + th <= cy);
                        assert!(clear && ty >= y && ty + th <= y + h, "{:?}: {at}", e.text);
                    }
                    rt.update(|s, _| s.dismiss_notice());
                    rest(&mut rt);
                }
            }
        }
    }
}

/// One comes under a resting pointer only after a while, and at once when that goes.
#[test]
fn a_card_does_not_come_under_a_resting_pointer() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window((1100., 760.));
    let [x, y, w, _] = place(&rt, "player-bar");
    for leaves in [true, false] {
        rt.pointer_move(x + w * 0.5, y - 30.);
        rt.frame(0.);
        rt.update(|s, _| s.tell(Message::of("A song", "Saved")));
        for _ in 0..4 {
            rt.frame(0.5);
        }
        assert!(rt.find("notice").is_none(), "it came under the pointer");
        if leaves {
            rt.pointer_move(4., 300.);
            rt.frame(0.);
        } else {
            rt.frame(1.6);
        }
        rt.frame(FRAME);
        assert!(rt.find("notice").is_some(), "it waits after {leaves}");
        rt.update(|s, _| s.dismiss_notice());
        rest(&mut rt);
    }
}

/// Nor is the card ever empty, also when several follow in no time.
#[test]
fn the_words_of_two_messages_are_never_read_at_once() {
    let mut stage = Stage::default();
    let mut now = 0.;
    let mut frame = 0;
    let (mut least, mut both) = (f32::MAX, 0f32);
    for (n, frames) in [(1, 60), (2, 30), (3, 2), (4, 3), (5, 1), (6, 5), (7, 60)] {
        let message = Rc::new(Message::of(format!("Song {n}"), "Saved"));
        let id = Id::Own(n);
        stage.take(Scene { id, message }, [300., 56.], now);
        for _ in 0..frames {
            (now, frame) = (now + FRAME, frame + 1);
            stage.step(crate::ui::motion::Tick { now, frame }, true);
            let moves = stage.moves();
            let ink = |part| [false, true].map(|last| moves.ink(part, last));
            let ([new, old], [cover, before]) = (ink(Part::Thing), ink(Part::Cover));
            if n > 1 {
                least = least.min(new.max(old).max(cover).max(before));
                both = both.max(new.min(old));
            }
        }
    }
    assert!(least > 0.25, "only {least} of the ink");
    assert!(both < 0.1, "{both} of both");
}

/// What can be said, one on top of the other. An act tells which one it was.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Said {
    /// As "Link copied".
    Plain,
    /// As the playlist that songs were added to.
    Open,
    /// An Undo with a time limit of its own, as of a renamed playlist.
    Timed,
    Undo,
    /// Of Up next.
    Edit,
    /// Of the library, which isn't for Ctrl+Z.
    Library,
    /// A folder that was renamed without a message.
    Folder,
    Failed,
    Work,
}

/// Every order of three: a message with anything to do about it takes the place of the last
/// one, one without gives it back, and Ctrl+Z is for the newest or for none.
#[test]
fn whatever_is_said_only_the_newest_can_be_undone() {
    use Said::*;
    let _scope = HeadlessScopeGuard::enter();
    let all = [
        Plain, Open, Timed, Undo, Edit, Library, Folder, Failed, Work,
    ];
    let s = crate::probe::start("home-returning", true).unwrap();
    let mut rt = crate::browse::tests::still(s, (1100., 760.));
    rt.update(|s, tx| {
        let folder = crate::folders::create_with(s, "Folder", &[], None).unwrap();
        let name = |s: &State| crate::folders::get(s, &folder).unwrap().name.clone();
        for case in 0..all.len().pow(3) {
            let orders = [case / 81, case / 9 % 9, case % 9].map(|i| all[i]);
            let done = Rc::new(RefCell::new(Vec::new()));
            let tell = |s: &mut State| {
                s.messages.hush();
                crate::folders::drop_quiet_undo(s);
                for (i, said) in orders.into_iter().enumerate() {
                    let done = done.clone();
                    let act = move |_: &mut State| done.borrow_mut().push(i);
                    let line = Message::line(format!("Message {i}"));
                    s.tell(match said {
                        Plain => line,
                        Open => line.act("Open", act),
                        Timed => line.act("Undo", act),
                        Undo => line.undo("Undo".into(), act),
                        Edit => line.of_edit(i as u64).act("Undo", act),
                        Library => line.act("Undo", act).lasts(),
                        Failed => line.failed().act("Try again", act),
                        Work => line.part(1, 3),
                        Folder => {
                            crate::folders::rename(s, &folder, &format!("{case} {i}")).unwrap();
                            continue;
                        }
                    });
                }
            };
            let at = |is: &[Said]| orders.iter().rposition(|said| is.contains(said));
            let front = at(&[Open, Timed, Undo, Edit, Library]);
            let quiet = at(&[Folder]).filter(|i| Some(*i) > front);

            tell(s);
            let named = name(s);
            let _ = crate::folders::undo_key(s) || undo(s, tx);
            let by_key = front.filter(|i| quiet.is_none() && matches!(orders[*i], Undo | Edit));
            assert_eq!(
                done.take(),
                Vec::from_iter(by_key),
                "Ctrl+Z after {orders:?}"
            );
            assert_eq!(name(s) != named, quiet.is_some(), "folder after {orders:?}");

            tell(s);
            let plain = |told: &mut Told| told.message.acts.is_empty();
            s.messages.short.take_if(plain);
            ends(s, tx);
            let left = s
                .messages
                .short
                .as_ref()
                .map(|told| told.message.thing.clone());
            let covered = front.is_some_and(|i| orders[i..].contains(&Plain));
            let back = front.filter(|i| !covered || !matches!(orders[*i], Open | Timed));
            let back = back.map(|i| format!("Message {i}"));
            assert_eq!(left, back, "what is left of {orders:?}");
        }
    });
}
