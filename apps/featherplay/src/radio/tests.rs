use featherplay_controller::controller::{Action, UiEvent};
use featherplay_core::{live::LiveState, model::VideoType};
use rune::tooling::HeadlessScopeGuard;

use crate::ui::parts::list::Now;
use crate::{State, probe};

fn broadcast(s: &mut State, state: LiveState) {
    let mut p = s.player.clone().unwrap();
    let track = p.current.as_mut().unwrap();
    track.video_type = VideoType::Live;
    track.duration = None;
    track.title = "Evening radio".into();
    track.album = None;
    p.position = Default::default();
    p.playing = state != LiveState::Paused && !state.stopped();
    p.loading = matches!(state, LiveState::Connecting | LiveState::Reconnecting);
    p.audible = p.playing && !p.loading;
    p.queue.live = Some(state);
    s.event(UiEvent::Player(p));
}

#[test]
fn the_station_replaces_the_clock_and_keeps_next_in_every_state() {
    use LiveState::*;
    let _scope = HeadlessScopeGuard::enter();
    for width in [480., 1100.] {
        let s = probe::start("still-queue", true).unwrap();
        let song = s.player.clone().unwrap();
        let mut rt = probe::reduced(s, (width, 800.));
        assert!(rt.find("seek").is_some());
        for (state, button) in [
            (Connecting, "Pause"),
            (Live, "Pause"),
            (WeakNetwork, "Pause"),
            (Reconnecting, "Pause"),
            (Paused, "Resume live"),
            (Offline, "Try again"),
            (Ended, "Station ended"),
            (NoLongerLive, "No longer live"),
            (Unavailable, "Try again"),
        ] {
            rt.update(|s, _| broadcast(s, state));
            rt.frame(1. / 60.);
            assert!(rt.find("seek").is_none());
            assert!(rt.find("bar-time").is_none());
            let name = super::status(state);
            let sign = crate::playing::song(&rt.state, rt.state.current().unwrap());
            let sign = crate::playing::state(sign);
            if state.stopped() {
                assert_eq!(sign, Now::No);
            } else if state == Paused {
                assert_eq!(name, "Paused");
                assert_eq!(sign, Now::Paused);
            }
            rt.find_by_role_in("player-bar", "text", name).unwrap();
            let button = rt.find_by_role_in("player-bar", "button", button).unwrap();
            assert_eq!(button.disabled, matches!(state, Ended | NoLongerLive));
            assert!(
                !rt.find_by_role_in("player-bar", "button", "Next")
                    .unwrap()
                    .disabled
            );
        }
        rt.update(move |s, _| s.event(UiEvent::Player(song)));
        rt.frame(1. / 60.);
        assert!(rt.find("seek").is_some());
        assert_eq!(rt.state.live(), None);
    }
}

#[test]
fn station_seek_is_inert_and_space_and_next_work_while_connecting() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = probe::start("still-queue", false).unwrap();
    broadcast(&mut s, LiveState::Connecting);
    let mut rt = probe::mount(s, (1100., 800.));
    let mut actions = rt.state.transport.capture_actions();
    rt.state.seek_by(15_000);
    rt.key(rune::Key::Text(" ".into()).into());
    rt.click("next");
    rt.state.transport.restore_actions();
    assert!(matches!(actions.try_recv(), Ok(Action::Toggle)));
    assert!(matches!(actions.try_recv(), Ok(Action::Next)));
}

#[test]
fn a_first_station_cannot_restart_but_a_song_can() {
    let _scope = HeadlessScopeGuard::enter();
    let s = probe::start("still-queue", true).unwrap();
    let mut rt = probe::reduced(s, (1100., 800.));
    assert!(
        !rt.find_by_role_in("player-bar", "button", "Previous")
            .unwrap()
            .disabled
    );
    rt.update(|s, _| broadcast(s, LiveState::Live));
    rt.frame(0.);
    assert!(
        rt.find_by_role_in("player-bar", "button", "Previous")
            .unwrap()
            .disabled
    );
    assert!(!rt.state.send(Action::Previous));
    rt.set_viewport((480., 800.), 1.);
    rt.frame(0.);
    rt.click("more");
    rt.frame(0.);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("more-previous") && e.disabled)
    );
    for page in ["still-mini-player", "still-large-mini-player"] {
        let mut s = probe::start(page, true).unwrap();
        broadcast(&mut s, LiveState::Paused);
        assert!(
            crate::mini::runtime(s)
                .find_by_role("button", "Previous")
                .unwrap()
                .disabled
        );
    }
}

#[test]
fn the_last_station_keeps_its_state_when_next_is_pressed() {
    let _scope = HeadlessScopeGuard::enter();
    for state in [LiveState::Live, LiveState::Paused] {
        let mut s = probe::start("still-queue", false).unwrap();
        s.player.as_mut().unwrap().upcoming = Default::default();
        broadcast(&mut s, state);
        let mut rt = probe::reduced(s, (1100., 800.));
        assert!(
            rt.find_by_role_in("player-bar", "button", "Next")
                .unwrap()
                .disabled
        );
        assert!(rt.find("queue-autoplay-on").is_none());
        assert!(!rt.state.send(Action::Next));
        assert_eq!(rt.state.live(), Some(state));

        for page in ["still-mini-player", "still-large-mini-player"] {
            let mut s = probe::start(page, true).unwrap();
            s.player.as_mut().unwrap().upcoming = Default::default();
            broadcast(&mut s, state);
            let rt = crate::mini::runtime(s);
            assert!(rt.find_by_role("button", "Next").unwrap().disabled);
            assert!(rt.find("mini-seek").is_none());
        }
    }
}

fn disabled_lyrics(rt: &rune::Runtime<State>, key: &str) {
    let button = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap();
    assert!(button.disabled, "{key}");
    assert_eq!(button.help.as_deref(), Some(super::NO_LYRICS));
    assert_eq!(button.description.as_deref(), Some(super::NO_LYRICS));
}

#[test]
fn live_lyrics_explain_disabled_controls_and_keep_an_open_pane() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = probe::start("still-now-playing", true).unwrap();
    broadcast(&mut s, LiveState::Live);
    let rt = probe::reduced(s, (1100., 800.));
    disabled_lyrics(&rt, "bar-lyrics");
    disabled_lyrics(&rt, "song-lyrics");
    for open in [false, true] {
        let mut s = probe::start("still-mini-player", true).unwrap();
        s.settings.mini_lyrics = open;
        let song = s.player.clone().unwrap();
        broadcast(&mut s, LiveState::Paused);
        let mut rt = crate::mini::runtime(s);
        rt.find_by_role("text", "Paused").unwrap();
        rt.find_by_role("button", "Resume live").unwrap();
        disabled_lyrics(&rt, "mini-lyrics");
        assert_eq!(crate::mini::expanded(&rt.state), open);
        if open {
            assert!(
                rt.elements()
                    .iter()
                    .any(|e| e.text.as_deref() == Some(super::NO_LYRICS))
            );
            rt.click("mini-empty");
            assert!(!crate::mini::expanded(&rt.state));
        }
        rt.update(move |s, _| s.event(UiEvent::Player(song)));
        rt.frame(1. / 60.);
        assert_eq!(crate::mini::expanded(&rt.state), open);
    }
}

#[test]
fn a_station_offers_queue_ratings_outputs_and_public_links() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = probe::start("still-now-playing", true).unwrap();
    broadcast(&mut s, LiveState::Paused);
    let mut rt = probe::reduced(s, (1100., 800.));
    rt.click("more");
    rt.frame(0.);
    assert!(rt.find("more-room").is_none());
    assert!(rt.find("more-play-on").is_some());
    rt.click("more-play-on");
    rt.frame(0.);
    assert!(rt.find("play-room").is_none());

    let mut s = probe::start("still-now-playing", true).unwrap();
    broadcast(&mut s, LiveState::Paused);
    let mut rt = probe::reduced(s, (1100., 800.));
    crate::lyrics::open_song_menu(&mut rt);
    rt.frame(0.);
    for key in [
        "song-next",
        "song-enqueue",
        "song-like",
        "song-dislike",
        "song-speakers",
        "menu-copy",
        "song-browser",
    ] {
        assert!(rt.find(key).is_some(), "{key}");
    }
    for key in ["song-add", "song-room", "song-radio"] {
        assert!(rt.find(key).is_none(), "{key}");
    }
}
