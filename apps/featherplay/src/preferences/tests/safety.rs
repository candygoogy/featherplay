//! What can take something away: steps that ask first, sign-ins, a curve of
//! one's own, and where the focus is after a search.

use featherplay_controller::controller::{
    AccountAction, Action, Change, LastfmStatus, ListenBrainzStatus, UiEvent,
};
use featherplay_controller::presence::Status;
use featherplay_store::{Equalizer, SkipSilence};
use tokio::sync::mpsc::UnboundedReceiver;

use super::*;

/// What would have gone to the player. Home may prepare its songs meanwhile.
pub(super) fn sent(actions: &mut UnboundedReceiver<Action>) -> Vec<String> {
    std::iter::from_fn(|| actions.try_recv().ok())
        .filter(|a| !matches!(a, Action::Prepare(_)))
        .map(|a| format!("{a:?}"))
        .collect()
}

/// Every account is there, and every value has something to reset.
pub(super) fn connected(s: &mut State) {
    open_all(s);
    // Only this process knows it.
    featherplay_proxy::set_custom("http://ada:secret@localhost:8080").unwrap();
    let services = &mut s.preferences.services;
    services.lastfm = Some(LastfmStatus::SignedIn);
    services.brainz = Some(ListenBrainzStatus::SignedIn);
    services.custom_keys = true;
    services.discord = Some(Status::NotConnected);
    let p = &mut s.settings;
    p.zoom = 110;
    p.equalizer = Equalizer::Custom;
    p.equalizer_bands = [3, 2, 1, -1, -2];
    p.quick_search_key = "Ctrl+Alt+Y".into();
    if let Some(keys) = &mut p.hotkeys {
        keys.next = "Ctrl+Alt+J".into();
    }
}

pub(super) fn to_row(rt: &mut Runtime<State>, name: &str) {
    let (tab, _) = table::find(name).unwrap();
    open(rt, tab);
    rt.update(|_, tx| tx.scroll_key_to(row(name), 200.));
    settle(rt);
}

/// A press and its release there, whatever the state says by now.
fn tap(rt: &mut Runtime<State>, (x, y): (f32, f32)) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

fn middle(rt: &Runtime<State>, key: &str) -> (f32, f32) {
    let [x, y, w, h] = rt.presented(key).unwrap().0;
    (x + w * 0.5, y + h * 0.5)
}

pub(super) fn is_there(rt: &Runtime<State>, key: &str) -> bool {
    rt.presented(key).is_some()
}

/// Its last four characters tell one token from another, and no more of it is
/// ever there.
#[test]
fn the_token_shows_its_last_four_characters_and_no_more() {
    use featherplay_controller::controller::{LocalApiNotice, LocalApiStatus};
    use featherplay_integrations::local_api::Token;

    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(connected);
    to_row(&mut rt, "Access token");
    for text in ["0123456789abcdef", "fedcba9876543210"] {
        rt.update(|s, _| {
            s.preferences.services.local = Some(LocalApiNotice {
                status: LocalApiStatus::Off,
                token: Token::new(text.repeat(4)),
                amuse: LocalApiStatus::Off,
            });
        });
        settle(&mut rt);
        let (rest, last) = text.split_at(12);
        let tree = format!("{:?}", rt.accessibility_tree());
        let mut all = format!("{:?} {tree}", rt.elements());
        assert!(tree.contains(&format!("Ends in {last}")), "{last}");
        assert!(all.contains(&format!("• {last}")), "{last}");
        // One more character would be too many.
        all = all.replace(char::is_whitespace, "");
        assert!(!all.contains(&format!("{}{last}", &rest[11..])));
        assert!(!format!("{:?}", rt.state.preferences.services.local).contains(last));
    }
}

#[test]
fn a_way_to_a_setting_ends_at_something_safe_and_changes_nothing() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = sized(1568., connected);
    let mut actions = rt.state.transport.capture_actions();
    let all: Vec<_> = table::all()
        .filter(|(_, e)| e.available(&rt.state) && e.name != "Licences")
        .collect();
    let was = rt.state.settings.clone();
    for (tab, e) in all {
        let asks_output = tab == Tab::Sound && !rt.state.preferences.seen[tab as usize];
        rt.update(|s, _| search(s, e.label(s)));
        settle(&mut rt);
        landed(&rt, tab, e);
        assert_eq!(rt.state.settings, was, "{}", e.name);
        // The first visit asks which output is live. No edits, no meter.
        let reads: &[&str] = if asks_output {
            &["Headphones(RefreshOutput)"]
        } else {
            &[]
        };
        assert_eq!(sent(&mut actions), reads, "{}", e.name);
    }
}

#[test]
fn clearing_stats_waits_for_the_controller() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(open_all);
    let mut actions = rt.state.transport.capture_actions();
    for ok in [false, true] {
        let s = &mut rt.state;
        crate::stats::clear(s);
        crate::stats::clear(s);
        assert_eq!(sent(&mut actions), ["ClearStats"]);
        assert!(crate::stats::busy(s));
        s.event(UiEvent::StatsCleared {
            from_settings: false,
            ok: true,
        });
        assert!(crate::stats::busy(s));
        s.event(UiEvent::StatsCleared {
            from_settings: true,
            ok,
        });
        assert!(!crate::stats::busy(s));
    }
}

#[test]
fn only_the_switch_being_explained_works_through_an_open_card() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(open_all);
    let info = "info-Autoplay similar songs when a list ends";
    let switch = middle(&rt, "pref-Autoplay similar songs when a list ends");
    let other = middle(&rt, "pref-Prefer song versions");
    let before = rt.state.settings.clone();
    rt.click(info);
    settle(&mut rt);
    tap(&mut rt, other);
    assert!(rt.state.info.is_none());
    assert_eq!(rt.state.settings, before);

    rt.click(info);
    settle(&mut rt);
    tap(&mut rt, switch);
    assert!(rt.state.info.is_none());
    assert_ne!(rt.state.settings.autoplay, before.autoplay);

    // Dismissal must never press a nearby action.
    to_row(&mut rt, "Access token");
    let regenerate = middle(&rt, "pref-Regenerate access token");
    rt.click("info-Access token");
    settle(&mut rt);
    assert!(rt.state.info.is_some());
    tap(&mut rt, regenerate);
    assert!(rt.state.info.is_none());
    assert!(!is_there(&rt, "pref-yes"));
    tap(&mut rt, regenerate);
    assert!(is_there(&rt, "pref-yes"));
}

#[test]
fn a_second_press_at_the_same_place_never_confirms() {
    let _scope = HeadlessScopeGuard::enter();
    for width in [720., 1280., 1568.] {
        let mut rt = sized(width, |s| {
            open_all(s);
            s.settings.lyrics_size = LyricsSize::Large;
        });
        let mut actions = rt.state.transport.capture_actions();
        let mut asked = 0;
        for name in [
            "Clear listening stats",
            "Regenerate access token",
            "Reset lyrics settings",
            "Forget suggestions",
        ] {
            let (tab, _) = table::find(name).unwrap();
            rt.update(|s, _| page::go(s, tab));
            settle(&mut rt);
            rt.update(|_, tx| tx.scroll_key_to(row(name), 200.));
            settle(&mut rt);
            let was = rt.state.settings.clone();
            let ask = format!("pref-{name}");
            let Some(([x, y, w, h], ..)) = rt.presented(&ask) else {
                continue;
            };
            asked += 1;
            for part in [0.03, 0.5, 0.97] {
                let at = (x + w * part, y + h * 0.5);
                for _ in 0..2 {
                    tap(&mut rt, at);
                }
                assert_eq!(rt.state.settings, was, "{name}");
                assert_eq!(sent(&mut actions), [""; 0], "{name} at {width}");
                rt.update(|s, _| s.preferences.open = None);
                settle(&mut rt);
            }
        }
        assert!(asked >= 3, "only {asked} rows ask");
    }
}

/// The credential store may never answer, and then this is the only way out.
#[test]
fn the_last_step_to_lastfm_can_be_cancelled_but_not_by_a_second_press() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|s| s.preferences.services.lastfm = Some(LastfmStatus::Waiting));
    let mut actions = rt.state.transport.capture_actions();
    to_row(&mut rt, "Scrobble to Last.fm");
    let done = middle(&rt, "pref-lastfm-approved");
    tap(&mut rt, done);
    assert_eq!(sent(&mut actions).len(), 1);
    rt.update(|s, _| s.preferences.services.lastfm = Some(LastfmStatus::Finishing));
    settle(&mut rt);
    tap(&mut rt, done);
    assert_eq!(sent(&mut actions), [""; 0]);
    rt.click("pref-lastfm-cancel");
    let sent = sent(&mut actions);
    assert!(
        sent.len() == 1 && sent[0].contains("LastfmCancel"),
        "{sent:?}"
    );
}

#[test]
fn nothing_is_done_once_what_it_needs_is_gone() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(open_all);
    let mut actions = rt.state.transport.capture_actions();
    type Goes = fn(&mut State);
    let gone: [(&str, Goes); 3] = [
        ("Regenerate access token", |s| s.settings.local_api = false),
        ("Forget suggestions", |s| {
            s.signed_in = false;
        }),
        ("Reset lyrics settings", |s| {
            // Nothing takes this one's place, so only Cancel and Escape do.
            s.preferences.open = None;
        }),
    ];
    for (name, goes) in gone {
        let ask = format!("pref-{name}");
        for soon in [true, false] {
            rt.update(|s, _| {
                open_all(s);
                s.signed_in = true;
            });
            to_row(&mut rt, name);
            // Cancel and Escape both lead back to what was pressed.
            for back in ["Cancel", "Escape"] {
                rt.click(&ask);
                settle(&mut rt);
                assert!(is_there(&rt, "pref-yes"), "{name}");
                if back == "Cancel" {
                    rt.click("pref-no");
                    settle(&mut rt);
                } else {
                    press(&mut rt, Key::Escape);
                }
                assert!(!is_there(&rt, "pref-yes"), "{name}: {back}");
                assert_eq!(rt.presented_focus_key(), Some(ask.as_str()), "{back}");
            }
            rt.click(&ask);
            settle(&mut rt);
            if soon {
                // Before the page has had a chance to follow.
                let yes = middle(&rt, "pref-yes");
                goes(&mut rt.state);
                tap(&mut rt, yes);
            } else {
                rt.update(|s, _| goes(s));
                settle(&mut rt);
                assert!(!is_there(&rt, "pref-yes"), "{name} still asks");
            }
            assert_eq!(rt.state.preferences.open, None, "{name}");
            assert_eq!(sent(&mut actions), [""; 0], "{name}");
        }
    }

    // A value that is typed, and then what it is for is turned off.
    rt.update(|s, _| preview_discord(s));
    to_row(&mut rt, "Minutes");
    rt.update(|_, tx| tx.focus("pref-edit-Minutes", true));
    settle(&mut rt);
    press(&mut rt, Key::Text("7".into()));
    assert!(is_there(&rt, "pref-save-Minutes"));
    let was = rt.state.settings.discord_options.clone();
    let save = middle(&rt, "pref-save-Minutes");
    rt.state.settings.discord = false;
    for _ in 0..2 {
        tap(&mut rt, save);
    }
    assert_eq!(rt.state.settings.discord_options, was);

    // A token that is not there yet.
    to_row(&mut rt, "Access token");
    let tree = rt.accessibility_tree();
    let mut copy = tree.nodes.iter();
    assert!(copy.any(|(_, n)| n.author_id() == Some("pref-token-copy") && n.is_disabled()));
}

#[test]
fn a_sign_in_belongs_to_the_address_it_was_typed_for() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(connected);
    let mut actions = rt.state.transport.capture_actions();
    let form = |rt: &mut Runtime<State>| {
        to_row(rt, "Proxy credentials");
        rt.click("pref-Proxy credentials");
        settle(rt);
    };
    let types = |rt: &mut Runtime<State>, field: &str, text: &str| {
        rt.update(|_, tx| tx.focus(format!("pref-edit-{field}"), true));
        settle(rt);
        press(rt, Key::Text(text.into()));
    };
    let shown = |rt: &Runtime<State>| format!("{:?}", rt.accessibility_tree());

    // A second press on Change must not remove the saved login.
    to_row(&mut rt, "Proxy credentials");
    let change = middle(&rt, "pref-Proxy credentials");
    tap(&mut rt, change);
    tap(&mut rt, change);
    assert_eq!(sent(&mut actions), [""; 0]);
    assert!(is_there(&rt, "pref-save"));

    // A new password alone keeps the name.
    types(&mut rt, "ProxyPassword", "new");
    rt.click("pref-save");
    settle(&mut rt);
    let auths: Vec<_> = std::iter::from_fn(|| actions.try_recv().ok())
        .filter_map(|a| match a {
            Action::Account(AccountAction::Set(Change::ProxyAuth { auth, .. })) => {
                Some(auth?.username())
            }
            _ => None,
        })
        .collect();
    assert_eq!(auths, ["ada"]);

    // Another address, before and after the page has followed.
    for soon in [true, false] {
        form(&mut rt);
        types(&mut rt, "ProxyPassword", "for-the-first");
        let other = |s: &mut State| {
            s.settings.proxy = format!("http://b{soon}.invalid:8080");
        };
        if soon {
            let save = middle(&rt, "pref-save");
            other(&mut rt.state);
            tap(&mut rt, save);
        } else {
            rt.update(|s, _| other(s));
            settle(&mut rt);
        }
        assert!(!is_there(&rt, "pref-save"), "the form stays");
        assert_eq!(sent(&mut actions), [""; 0]);
        form(&mut rt);
        rt.click("pref-cancel");
        settle(&mut rt);
        assert_eq!(rt.presented_focus_key(), Some("pref-Proxy credentials"));
    }

    // Nothing in either field.
    featherplay_proxy::set_custom("http://localhost:8080").unwrap();
    form(&mut rt);
    rt.click("pref-save");
    settle(&mut rt);
    assert!(shown(&rt).contains("Enter a username or password"));
    assert_eq!(sent(&mut actions), [""; 0]);

    // An address with a sign-in in it. Escape puts that back and leaves the form.
    to_row(&mut rt, "Proxy");
    rt.update(|_, tx| tx.focus("pref-edit-Proxy", true));
    settle(&mut rt);
    let all = KeyEvent {
        key: Key::Command('a'),
        mods: crate::probe::PRIMARY,
    };
    press(&mut rt, all);
    for part in ["http://ada:se", "cret@localhost:99999"] {
        press(&mut rt, Key::Text(part.into()));
        assert!(!shown(&rt).contains("ada:se"), "after {part}");
    }
    press(&mut rt, Key::Enter);
    assert!(
        shown(&rt).contains("That isn't a proxy address. Enter one like socks5://127.0.0.1:1080.")
    );
    assert!(!shown(&rt).contains("ada:se"), "after it was refused");
    press(&mut rt, Key::Escape);
    assert!(is_there(&rt, "pref-save"), "the other form went too");
    assert_eq!(sent(&mut actions), [""; 0]);
}

#[test]
fn a_level_is_heard_as_it_moves_and_home_is_the_middle() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|s| s.settings.balance = 1);
    let mut actions = rt.state.transport.capture_actions();
    to_row(&mut rt, "Balance");
    rt.update(|_, tx| tx.focus("pref-Balance", true));
    settle(&mut rt);
    press(&mut rt, Key::Home);
    assert_eq!(rt.state.settings.balance, 0);
    let tree = rt.accessibility_tree();
    assert!(tree.nodes.iter().any(|(_, node)| {
        node.author_id() == Some("pref-Balance")
            && node.value() == Some("Centre")
            && node.description().is_some_and(|d| d.contains("Home"))
    }));
    to_row(&mut rt, "Equalizer");
    rt.update(|_, tx| tx.focus("pref-60 Hz", true));
    settle(&mut rt);
    for (key, now) in [
        (Key::PageUp, 3),
        (Key::Up, 4),
        (Key::PageDown, 1),
        (Key::Home, 0),
    ] {
        press(&mut rt, key);
        assert_eq!(rt.state.settings.equalizer_bands[0], now);
    }

    to_row(&mut rt, "Balance");
    let _ = sent(&mut actions);
    let [x, y, w, h] = rt.presented("pref-Balance").unwrap().0;
    let middle = y + h * 0.5;
    rt.pointer_move(x + w * 0.5, middle);
    rt.pointer_down(x + w * 0.5, middle);
    for part in [0.6, 0.7, 0.8] {
        rt.pointer_move(x + w * part, middle);
        settle(&mut rt);
    }
    assert!(rt.state.settings.balance > 4, "not heard while it moves");
    assert!(sent(&mut actions).len() >= 3);
    rt.pointer_up(x + w * 0.8, middle);
}

#[test]
fn a_curve_of_ones_own_comes_back_until_the_page_is_left() {
    let _scope = HeadlessScopeGuard::enter();
    let own = [3, 2, 1, -1, -2];
    let mut rt = window(|s| {
        s.settings.equalizer = Equalizer::Bass;
        s.settings.equalizer_bands = own;
    });
    to_row(&mut rt, "Equalizer");
    assert!(!is_there(&rt, "pref-eq-back"));
    rt.update(|_, tx| tx.focus("pref-60 Hz", true));
    settle(&mut rt);
    let now = |rt: &Runtime<State>| {
        let p = &rt.state.settings;
        (p.equalizer, p.equalizer_bands)
    };
    // The others stay at what is heard.
    press(&mut rt, Key::Down);
    let edited = [7, 0, 0, 0, 0];
    assert_eq!(now(&rt), (Equalizer::Custom, edited));
    rt.click("pref-eq-back");
    settle(&mut rt);
    assert_eq!(now(&rt), (Equalizer::Custom, own));
    // And neither of the two is gone.
    rt.click("pref-eq-back");
    settle(&mut rt);
    assert_eq!(now(&rt), (Equalizer::Custom, edited));
    rt.click("pref-reset-eq");
    settle(&mut rt);
    assert_eq!(now(&rt), (Equalizer::Off, [0; 5]));
    rt.click("pref-eq-back");
    settle(&mut rt);
    assert_eq!(now(&rt), (Equalizer::Custom, edited));
    rt.update(|s, _| s.navigate(crate::Page::Home));
    settle(&mut rt);
    rt.update(|s, _| s.navigate(crate::Page::Settings));
    settle(&mut rt);
    to_row(&mut rt, "Equalizer");
    assert!(!is_there(&rt, "pref-eq-back"));
}

/// With somebody along, skip silence, crossfade and speed are off for host and guests: their
/// rows say so, take nothing and keep what was chosen for afterwards. A list that was open is
/// gone.
#[test]
fn crossfade_and_speed_are_off_while_someone_listens_along() {
    use featherplay_controller::controller::{TogetherPhase, UiEvent};

    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|s| {
        connected(s);
        s.settings.skip_silence = SkipSilence::Everywhere;
        s.settings.crossfade = 5;
        s.settings.fade_on_skip = true;
        s.settings.playback_speed = 93;
        s.settings.pitch_follows_speed = true;
    });
    let mut actions = rt.state.transport.capture_actions();
    let was = rt.state.settings.clone();
    let enters = |rt: &mut Runtime<State>, room: Option<(bool, bool)>| {
        let room = room.map(|(host, paced)| {
            let mut room = crate::rooms::tests::room(host, TogetherPhase::Open);
            room.room_pace = paced;
            room
        });
        rt.update(|s, _| s.event(UiEvent::Together(room)));
        settle(rt);
    };
    let list = |rt: &Runtime<State>| is_there(rt, "preferences-options-rows");
    // Alone, then a host with nobody along, with company, and a guest.
    for (room, off) in [
        (None, false),
        (Some((true, false)), false),
        (Some((true, true)), true),
        (Some((false, true)), true),
    ] {
        enters(&mut rt, None);
        to_row(&mut rt, "Crossfade");
        rt.click("pref-Crossfade");
        settle(&mut rt);
        assert!(list(&rt), "{room:?}");
        enters(&mut rt, room);
        assert_eq!(list(&rt), !off, "{room:?}");
        if !off {
            press(&mut rt, Key::Escape);
        }
        let paced = [
            "Skip silence",
            "Crossfade",
            "Fade on skip",
            "Playback speed",
            "Pitch follows speed",
        ];
        for name in paced {
            to_row(&mut rt, name);
            let key = format!("pref-{name}");
            let nodes = rt.accessibility_tree().nodes;
            let node = nodes
                .iter()
                .find(|(_, n)| n.author_id() == Some(key.as_str()));
            let node = &node.unwrap().1;
            let why = "Off while listening together";
            assert_eq!(node.is_disabled(), off, "{name}, {room:?}");
            let said = node.description().unwrap_or_default().contains(why);
            assert_eq!(said, off, "{name}, {room:?}");
            // Under its name as well, to be seen.
            let seen = nodes
                .iter()
                .filter(|(_, n)| n.label() == Some(why) || n.value() == Some(why))
                .count();
            assert_eq!(seen, if off { paced.len() } else { 0 }, "{name}, {room:?}");
            if room.is_none() && name == "Playback speed" {
                rt.click(&key);
                settle(&mut rt);
                assert_eq!(rt.presented_focus_key(), Some("pref-Playback speed-2"));
                assert!(is_there(&rt, "pref-Playback speed-6"));
                press(&mut rt, Key::Escape);
            }
            if off {
                rt.click(&key);
                settle(&mut rt);
                assert!(!list(&rt), "{name}");
            }
        }
        enters(&mut rt, None);
        assert!(!list(&rt), "it stays shut after {room:?}");
    }
    assert_eq!(sent(&mut actions), [""; 0]);
    assert_eq!(rt.state.settings, was);
}

#[test]
fn a_switch_without_an_effect_says_so_and_stays_as_it_is() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|s| {
        connected(s);
        s.settings.scrobbling = false;
    });
    let mut actions = rt.state.transport.capture_actions();
    for (name, why) in [
        ("Scrobble to Last.fm", "Paused while Scrobble is off."),
        ("Scrobble to ListenBrainz", "Paused while Scrobble is off."),
        ("Look up YouTube directly", "this has no effect."),
    ] {
        to_row(&mut rt, name);
        rt.click(&format!("pref-{name}"));
        settle(&mut rt);
        assert_eq!(sent(&mut actions), [""; 0], "{name}");
        let tree = rt.accessibility_tree();
        let key = format!("pref-{name}");
        let node = tree
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some(key.as_str()));
        let node = &node.unwrap().1;
        assert!(node.is_disabled(), "{name}");
        assert!(
            node.description().unwrap_or_default().contains(why),
            "{name}"
        );
    }
    // High contrast takes the glow away, whatever its switch says.
    let glow = |rt: &mut Runtime<State>, colours| {
        rt.update(|s, _| {
            s.settings.lyrics = true;
            s.settings.lyrics_effects = true;
            s.settings.colour_theme = colours;
            s.update_theme();
        });
        to_row(rt, "Lyrics glow and depth");
        let why = "Off for now: high contrast is on.";
        let mut nodes = rt.accessibility_tree().nodes.into_iter();
        let said = nodes.any(|(_, n)| n.description().unwrap_or_default().contains(why));
        (crate::lyrics::effects(&rt.state), said)
    };
    assert_eq!(glow(&mut rt, ColourTheme::Default), (true, false));
    assert_eq!(glow(&mut rt, ColourTheme::HighContrastDark), (false, true));
    glow(&mut rt, ColourTheme::Default);
    // The accounts themselves are not paused.
    to_row(&mut rt, "Scrobble to ListenBrainz");
    rt.click("pref-brainz-disconnect");
    assert_eq!(sent(&mut actions).len(), 1);
}
