use std::sync::Arc;

use featherplay_controller::catalog::Source;
use featherplay_controller::controller::PlayingFrom;
use featherplay_core::model::{RepeatMode, TrackId};
use featherplay_core::queue::EntryId;
use featherplay_integrations::together::CODE_COUNT;
use proptest::prelude::*;

use super::*;

#[cfg(feature = "probe")]
mod interactions;

pub(crate) use super::preview as room;

#[cfg(feature = "probe")]
#[test]
fn now_playing_explains_a_skipped_song_only_to_the_following_guest() {
    use featherplay_controller::controller::SitOut;
    use rune::{Env, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("now-playing", true).unwrap();
    let mut guest = room(false, Phase::Open);
    guest.settings.control = Control::Host;
    guest.sitting_out = Some(SitOut::Looking);
    s.rooms.changed(Some(guest.clone()));
    let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), Env::new(true, 1.));
    rt.frame(0.);
    // Dimmed, with the reason, where only the host may skip.
    let skips = |rt: &mut rune::Runtime<State>, can| {
        let mut actions = rt.state.transport.capture_actions();
        for key in ["previous", "next"] {
            rt.click(key);
            let sent = std::iter::from_fn(|| actions.try_recv().ok())
                .any(|a| matches!(a, Action::Previous | Action::Next));
            assert_eq!(sent, can, "{key}");
        }
        rt.state.transport.restore_actions();
    };
    skips(&mut rt, false);
    assert!(rt.find("sit-out-looking").is_some());
    assert!(rt.find("info-sit-out").is_none());
    guest.settings.control = Control::Everyone;
    guest.sitting_out = Some(SitOut::NoCopy);
    guest.rejoin_due = Some(std::time::Instant::now() + Duration::from_secs(151));
    rt.update(|s, _| s.rooms.changed(Some(guest.clone())));
    rt.frame(0.);
    skips(&mut rt, true);
    let [_, album_y, _, album_h] = rt.presented("now-album").unwrap().0;
    let [_, why_y, _, why_h] = rt.presented("info-sit-out").unwrap().0;
    assert!(why_y > album_y + album_h);
    assert!(why_y + why_h < rt.presented("player-bar").unwrap().0[1]);
    rt.click("info-sit-out");
    rt.frame(0.);
    assert!(rt.accessibility_tree().nodes.iter().any(|(_, n)| {
        n.label() == Some("Not available in your country, and no other copy found.")
    }));
    guest.settings.control = Control::Host;
    for (host, following, phase) in [
        (false, false, Phase::Open),
        (true, true, Phase::Open),
        (false, true, Phase::Lost),
    ] {
        guest.host = host;
        guest.following = following;
        guest.phase = phase;
        rt.update(|s, _| s.rooms.changed(Some(guest.clone())));
        rt.frame(0.);
        assert!(rt.find("sit-out-line").is_none());
        assert!(rt.find("info-card").is_none());
        skips(&mut rt, host || phase == Phase::Lost);
    }
}

#[test]
fn an_avatar_shows_the_first_letter_or_digit() {
    for (name, shown) in [
        ("sam", "S"),
        ("  ✨ émile", "É"),
        ("✨", "?"),
        ("", "?"),
        ("(7 of 9)", "7"),
    ] {
        assert_eq!(page::letter(name), shown, "{name}");
    }
}

#[test]
fn desktop_invites_cannot_truncate_to_a_different_room() {
    let count = u64::from(CODE_COUNT);
    for number in [0, 1, count / 2, count - 1] {
        let code = desktop_code(number).unwrap();
        assert_eq!(u64::from(code.to_number()), number);
        assert_eq!(RoomCode::parse(&code.link()), Some(code));
        assert!(desktop_code(number + (1 << 32)).is_none());
    }
    assert!(desktop_code(count).is_none());
    assert!(desktop_code(u64::MAX).is_none());
}

proptest! {
    #[test]
    fn a_foreign_reply_never_authorizes_a_join(number in 0..CODE_COUNT, offset in 1..CODE_COUNT) {
        let code = desktop_code(u64::from(number)).unwrap();
        let other = RoomCode::from_number((number + offset) % CODE_COUNT).unwrap();
        let mut rooms = Rooms::default();
        rooms.lookup(code.clone()).unwrap();
        let mut peek = Peek { code: other.to_string(), host: None, members: 0, locked: false };
        rooms.preview(&peek);
        prop_assert!(rooms.action(Intent::Join).is_none());
        peek.code = code.to_string();
        rooms.preview(&peek);
        prop_assert_eq!(rooms.action(Intent::Join), Some(RoomAction::Join(code.to_string())));
    }
}

#[test]
fn only_the_current_unlocked_preview_can_join_once() {
    let code = RoomCode::parse("featherplay://join/abcd-2345").unwrap();
    let peek = Peek {
        code: code.to_string(),
        host: Some("Ana".into()),
        members: 2,
        locked: false,
    };
    let mut rooms = Rooms::default();
    assert_eq!(
        rooms.lookup(code.clone()),
        Some(RoomAction::Look("ABCD-2345".into()))
    );
    assert!(!rooms.guest());
    assert!(rooms.action(Intent::Join).is_none());
    rooms.dismiss();
    rooms.preview(&peek);
    assert!(rooms.action(Intent::Join).is_none());

    rooms.lookup(code.clone()).unwrap();
    assert!(
        rooms
            .preview(&Peek {
                locked: true,
                ..peek.clone()
            })
            .is_some()
    );
    assert!(rooms.action(Intent::Join).is_none());
    rooms.lookup(code.clone()).unwrap();
    rooms.preview(&Peek {
        code: "ABCD-2346".into(),
        ..peek.clone()
    });
    assert!(rooms.action(Intent::Join).is_none());
    rooms.preview(&peek);
    assert!(rooms.lookup(code).is_none());
    rooms.preview(&Peek {
        host: Some("Other".into()),
        ..peek
    });
    assert!(matches!(&rooms.entry, Entry::Confirm(p) if p.host.as_deref() == Some("Ana")));
    assert_eq!(
        rooms.action(Intent::Join),
        Some(RoomAction::Join("ABCD-2345".into()))
    );
    assert!(rooms.action(Intent::Join).is_none());
    rooms.dismiss();
    assert_eq!(rooms.route(&Action::Toggle), Route::Ignore);
    assert_eq!(
        rooms.route(&Action::Queue(QueueAction::Clear)),
        Route::Details
    );
    rooms.changed(None);
    assert_eq!(rooms.route(&Action::Toggle), Route::Local);
}

#[test]
fn all_connected_guests_share_the_queue_even_when_paused_or_allowed_to_skip() {
    let origin = Arc::new(Source::Unreachable);
    let picks = [
        Action::Play {
            tracks: vec![],
            start: 0,
            radio: false,
        },
        Action::Radio {
            seed: TrackId("seed".into()),
            origin: origin.clone(),
            request: 1,
        },
        Action::QueueFrom(QueueAction::Clear, origin.clone(), Default::default()),
        Action::Queue(QueueAction::SkipTo(EntryId(1))),
        Action::SetShuffle(true),
        Action::SetRepeat(RepeatMode::One),
    ];
    let mut rooms = Rooms::default();
    let seek = Duration::from_secs(31);
    for phase in [Phase::Connecting, Phase::Open, Phase::Reconnecting] {
        for control in [Control::Host, Control::Everyone] {
            for following in [false, true] {
                let mut v = room(false, phase);
                v.following = following;
                v.settings.control = control;
                rooms.changed(Some(v));
                for pick in &picks {
                    assert_eq!(rooms.route(pick), Route::Details);
                }
                assert_eq!(rooms.route(&Action::Toggle), Route::Toggle);
                assert_eq!(rooms.route(&Action::Previous), Route::Previous);
                assert_eq!(rooms.route(&Action::Next), Route::Next);
                assert_eq!(rooms.route(&Action::SeekTo(seek)), Route::Seek(seek));
                assert_eq!(
                    rooms.route(&Action::SetVolume {
                        value: 0.4,
                        save: true,
                        asked: 0,
                    }),
                    Route::Local
                );
                assert_eq!(
                    rooms.route(&Action::Queue(QueueAction::PanelOpen(true))),
                    Route::Local
                );
                assert_eq!(
                    rooms.route(&Action::QueueFrom(
                        QueueAction::SidePanelOpen(false),
                        origin.clone(),
                        Default::default()
                    )),
                    Route::Local
                );
                let page = QueueAction::Extend {
                    order: None,
                    tracks: vec![],
                    mix: false,
                    from: PlayingFrom::default(),
                };
                assert_eq!(rooms.route(&Action::Queue(page)), Route::Ignore);
                assert!(rooms.action(Intent::Remove(2)).is_none());
                assert!(rooms.action(Intent::Lock).is_none());
                assert_eq!(
                    rooms.action(Intent::CatchUp).is_some(),
                    phase == Phase::Open && !following
                );
            }
        }
    }
}

#[test]
fn lost_guests_play_alone_until_rejoin_and_stay_guarded_through_leave() {
    let mut rooms = Rooms::default();
    let pick = Action::Queue(QueueAction::Clear);
    rooms.changed(Some(room(false, Phase::Lost)));
    assert_eq!(rooms.route(&pick), Route::Local);
    assert_eq!(rooms.action(Intent::Rejoin), Some(RoomAction::Rejoin));
    assert_eq!(rooms.route(&pick), Route::Details);
    assert_eq!(rooms.route(&Action::Next), Route::Ignore);
    rooms.changed(Some(room(false, Phase::Reconnecting)));
    assert_eq!(rooms.action(Intent::Leave), Some(RoomAction::Leave));
    assert_eq!(rooms.route(&pick), Route::Details);
    rooms.changed(None);
    assert_eq!(rooms.route(&pick), Route::Local);
}

#[cfg(feature = "probe")]
#[test]
fn each_change_goes_onto_the_last_one_before_the_room_has_answered() {
    let mut s = crate::probe::start("still-settings", true).unwrap();
    let mut actions = s.transport.capture_actions();
    let mut last = move || {
        std::iter::from_fn(|| actions.try_recv().ok())
            .filter_map(|a| match a {
                Action::Together(RoomAction::Settings(v)) => {
                    Some((v.control == Control::Everyone, v.skip_unplayable, v.locked))
                }
                _ => None,
            })
            .last()
    };
    let everyone = |s: &mut State| set_defaults(s, |r| r.control = Control::Everyone);
    let skip = |s: &mut State| set_defaults(s, |r| r.skip_unplayable = !r.skip_unplayable);
    let open = room(true, Phase::Open);
    s.event(UiEvent::Together(Some(open.clone())));
    everyone(&mut s);
    assert_eq!(last(), Some((true, false, false)));
    skip(&mut s);
    assert_eq!(last(), Some((true, true, false)));
    perform(&mut s, Intent::Lock);
    assert_eq!(last(), Some((true, true, true)));
    // The answer to the first of them comes now.
    let mut answer = open.clone();
    answer.settings.control = Control::Everyone;
    s.event(UiEvent::Together(Some(answer)));
    perform(&mut s, Intent::Control(Control::Host));
    assert_eq!(last(), Some((false, true, true)));
    let set = &s.settings;
    assert!(!set.listen_together_everyone && set.listen_together_skip_unplayable);

    // All have been answered, and then another room is open.
    let mut answer = open.clone();
    answer.settings.skip_unplayable = true;
    answer.settings.locked = true;
    s.event(UiEvent::Together(Some(answer)));
    let mut other = open;
    other.code = Some("WXYZ-2345".into());
    s.event(UiEvent::Together(Some(other)));
    everyone(&mut s);
    assert_eq!(last(), Some((true, false, false)));
}

#[test]
fn host_edits_preserve_unrelated_settings_and_member_identity() {
    let mut rooms = Rooms::default();
    assert_eq!(rooms.action(Intent::Start), Some(RoomAction::Start));
    assert!(rooms.action(Intent::Start).is_none());
    let mut v = room(true, Phase::Open);
    v.settings.skip_unplayable = true;
    rooms.changed(Some(v.clone()));
    rooms.show_code = true;
    assert_eq!(rooms.route(&Action::SetShuffle(true)), Route::Local);
    assert!(matches!(rooms.action(Intent::Lock),
        Some(RoomAction::Settings(s)) if s.locked && s.skip_unplayable && s.control == Control::Host));
    assert!(matches!(rooms.action(Intent::Control(Control::Everyone)),
        Some(RoomAction::Settings(s)) if !s.locked && s.skip_unplayable && s.control == Control::Everyone));
    assert!(rooms.action(Intent::Remove(0)).is_none());
    assert_eq!(
        rooms.action(Intent::Remove(1)),
        Some(RoomAction::Remove("b".into()))
    );
    let old = (rooms.revision, rooms.roster);
    v.members.remove(1);
    rooms.changed(Some(v));
    assert!(rooms.show_code);
    assert_ne!(rooms.revision, old.0);
    assert_ne!(rooms.roster, old.1);
    assert!(rooms.action(Intent::Remove(2)).is_none());
    assert!(rooms.lookup(desktop_code(0).unwrap()).is_none());
    rooms.changed(Some(room(true, Phase::Lost)));
    assert!(!rooms.show_code);
    assert!(rooms.action(Intent::Lock).is_none());
    assert_eq!(rooms.action(Intent::Rejoin), Some(RoomAction::Rejoin));
    assert!(!rooms.guest());
}

#[cfg(feature = "probe")]
#[test]
fn blocked_song_stays_in_the_playlist_until_details_are_requested() {
    use rune::{Env, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-playlist", true).unwrap();
    let guest = room(false, Phase::Open);
    s.event(UiEvent::Together(Some(guest.clone())));
    let current = s.current().unwrap().id.clone();
    assert_ne!(crate::browse::playlist(&s).unwrap().tracks[0].id, current);
    let upcoming = s.player.as_ref().unwrap().upcoming.clone();
    let actions = s.transport.capture_actions();
    let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), Env::new(true, 1.));
    rt.set_system_reduced_motion(true);
    rt.frame(0.);
    rt.frame(0.25);
    rt.click_by_role("button", "Play · She Dreams in Blue · Josh Woodward");
    rt.frame(1. / 60.);
    let blocked = |rt: &rune::Runtime<State>, step| {
        assert!(
            rt.state.said().is_some(),
            "no refusal after {step}, {} commands",
            actions.len()
        );
        assert_eq!(
            rt.state.page,
            Page::List,
            "blocked pick opened details without asking"
        );
        assert_eq!(
            rt.state.said().unwrap(),
            "Leave the room to play your own music"
        );
        assert!(rt.find("room-details").is_some(), "no card after {step}");
        assert_eq!(rt.state.current().unwrap().id, current);
        assert_eq!(rt.state.player.as_ref().unwrap().upcoming, upcoming);
        assert!(rt.state.following());
        assert!(
            actions.is_empty(),
            "guest pick sent a playback or room command"
        );
    };
    blocked(&rt, "song");
    // It goes by itself.
    rt.frame(9.1);
    rt.frame(0.);
    assert_eq!(rt.state.page, Page::List);
    assert!(rt.find("room-details").is_none());
    let refused =
        |s: &mut State, _: &mut rune::Tx| s.event(UiEvent::TogetherNotice(Notice::RoomQueue));
    rt.update(refused);
    rt.frame(0.);
    blocked(&rt, "controller refusal");
    let (x, y) = rt.find("room-details").unwrap();
    rt.pointer_down(x, y);
    rt.update(|s, _| {
        let mut next = guest.clone();
        next.code = Some("EFGH-4567".into());
        s.event(UiEvent::Together(Some(next)));
    });
    rt.frame(0.);
    rt.pointer_up(x, y);
    rt.frame(0.);
    assert_eq!(rt.state.page, Page::List);
    assert!(rt.find("room-details").is_none());
    // A card waits while the pointer rests where it comes.
    rt.pointer_move(0., 0.);
    rt.update(refused);
    rt.frame(0.);
    blocked(&rt, "room change");
    rt.click("room-details");
    rt.frame(0.25);
    assert_eq!(rt.state.page, Page::Room);
    assert!(rt.find("room-leave").is_some());
    assert!(rt.state.said().is_none());
    assert!(actions.is_empty());
}

#[cfg(feature = "probe")]
#[test]
fn selection_keeps_guest_feedback_until_the_listener_can_act() {
    use rune::{Env, Key, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-playlist", true).unwrap();
    s.event(UiEvent::Together(Some(room(false, Phase::Open))));
    let mut rt = crate::shell::app(s).headless_runtime((900., 700.), Env::new(true, 1.));
    rt.set_system_reduced_motion(true);
    rt.frame(0.);
    rt.frame(0.25);
    rt.click("playlist-pick-1");
    assert!(rt.find("playlist-selection").is_some());
    rt.click("browse-track-0-0");
    rt.frame(0.);
    rt.frame(0.);
    // It stands on their tools.
    let [card, tools] = ["notice", "playlist-selection"].map(|key| rt.presented(key).unwrap().0);
    assert!(card[1] + card[3] <= tools[1], "{card:?} on {tools:?}");
    assert!(rt.find("room-details").is_some());
    // Longer than any notice stays by itself.
    let expire = |rt: &mut rune::Runtime<State>| {
        rt.frame(6.);
        assert!(rt.state.said().is_some(), "dismissed a held notice");
    };
    rt.key(Key::Escape.into());
    rt.frame(0.);
    let (x, y) = rt.find("room-details").unwrap();
    rt.pointer_move(x, y);
    rt.frame(0.);
    expire(&mut rt);
    rt.update(|_, tx| tx.focus("room-details", true));
    rt.pointer_move(0., 0.);
    rt.frame(0.);
    expire(&mut rt);
    let mut sent = rt.state.transport.capture_actions();
    let space = Key::Text(" ".into());
    rt.key(space.clone().into());
    rt.key_up(space.into());
    rt.frame(0.);
    assert_eq!(rt.state.page, Page::Room);
    assert!(rt.state.following());
    assert!(std::iter::from_fn(|| sent.try_recv().ok()).all(|a| !matches!(a, Action::Toggle)));
}

#[cfg(feature = "probe")]
#[test]
fn selection_keeps_its_rows_while_escape_closes_the_queue_sheet() {
    use rune::{Env, Key, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-playlist", true).unwrap();
    let mut rt = crate::shell::app(s).headless_runtime((900., 700.), Env::new(true, 1.));
    rt.frame(0.);
    rt.frame(0.25);
    rt.click("playlist-pick-1");
    assert!(crate::playlists::selected(&rt.state, 1));
    rt.update(|s, _| s.toggle_queue());
    rt.frame(0.25);
    assert!(rt.state.queue_sheet_open());
    rt.key(Key::Escape.into());
    rt.frame(0.);
    assert!(!rt.state.queue_sheet_open());
    assert!(crate::playlists::selected(&rt.state, 1));
}
