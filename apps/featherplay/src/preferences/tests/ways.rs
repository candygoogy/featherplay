//! The ways from section to section, out of the search and to keys that work in
//! any app.

use featherplay_controller::controller::{Action, ListenBrainzStatus, TogetherAction};

use super::*;

fn tab_key(tab: Tab) -> String {
    format!("preferences-tab-{}", tab as usize)
}

#[test]
fn search_words_can_span_headings_help_and_choices() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = sized(480., |_| {});
    for (query, name) in [
        ("discord timing delay", "Lyrics offset"),
        ("sound balance", "Balance"),
        ("premium 256", "Streaming quality"),
        ("between songs", "Skip silence"),
        ("adjust vocal", "Equalizer"),
        ("lyrics english", "Translation language"),
        ("keyboard", "Keyboard shortcuts"),
        ("language", "Language"),
    ] {
        press(
            &mut rt,
            KeyEvent {
                key: Key::Command('f'),
                mods: Mods::CMD,
            },
        );
        assert_eq!(rt.presented_focus_key(), Some("preferences-search"));
        press(&mut rt, Key::Text(query.into()));
        assert_eq!(rt.state.preferences.search.text, query);
        press(&mut rt, Key::Down);
        assert_eq!(
            rt.presented_focus_key(),
            Some(format!("pref-show-{name}").as_str()),
            "{query}"
        );
    }
    look_for(&mut rt, "sound translation");
    assert!(rt.find("preferences-none").is_some());
}

#[test]
fn a_section_opens_the_same_way_from_the_list_the_menu_and_its_key() {
    let _scope = HeadlessScopeGuard::enter();
    for (width, way) in [(1280., "list"), (1280., "key"), (720., "menu")] {
        let mut rt = sized(width, |_| {});
        look_for(&mut rt, "crossfade");
        assert_eq!(rt.scroll_offset_f64(FILTERED), Some((0., 0.)), "{way}");
        match way {
            "list" => rt.click(&tab_key(Tab::Sound)),
            "menu" => {
                rt.click(frame::PICKER);
                settle(&mut rt);
                rt.click(&format!("preferences-pick-{}", Tab::Sound as usize));
            }
            _ => second_section(&mut rt),
        }
        settle(&mut rt);
        assert_eq!(rt.state.preferences.search.text, "", "{way}");
        assert_eq!(rt.state.preferences.tab, Tab::Sound, "{way}");
        assert!(rt.presented("pref-Mono").is_some(), "{way}");
    }
}

#[test]
fn every_section_of_the_menu_is_reached_in_a_low_window() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-settings", true).unwrap();
    s.settings.reduce_motion = ReduceMotion::On;
    let mut rt = crate::browse::tests::window(s, (480., 400.));
    settle(&mut rt);
    rt.update(|_, tx| tx.focus(frame::PICKER, true));
    settle(&mut rt);
    crate::probe::press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    assert_eq!(rt.presented_focus_key(), Some(frame::PICKER));
    press(&mut rt, Key::Down);
    press(&mut rt, Key::End);
    let last = format!("preferences-pick-{}", Tab::About as usize);
    assert_eq!(rt.presented_focus_key(), Some(last.as_str()));
    let [_, y, _, h] = rt.presented(&last).unwrap().0;
    assert!(y > 0. && y + h < 400., "at {y}");
    let list = "preferences-picks-rows";
    let [x, top, w, high] = rt.presented(list).unwrap().0;
    rt.wheel(x + w * 0.5, top + high * 0.5, 800.);
    settle(&mut rt);
    assert!(rt.presented(&last).unwrap().0[1] >= top + high);
    press(&mut rt, Key::Enter);
    assert_eq!(rt.presented_focus_key(), Some(last.as_str()));
    assert!(rt.presented(&last).unwrap().0[1] + h <= top + high + 0.5);
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.preferences.tab, Tab::About);
    // Replacing an open menu with the list must close it for good.
    for (narrow, wide, zoom) in [(799., 800., 100), (840., 840., 110)] {
        let resize = |rt: &mut Runtime<State>, width, zoom| {
            rt.update(|s, _| s.settings.zoom = zoom);
            rt.set_viewport((width, 600.), 1.);
            settle(rt);
        };
        resize(&mut rt, narrow, zoom);
        rt.update(|_, tx| tx.focus(frame::PICKER, true));
        settle(&mut rt);
        press(&mut rt, Key::Down);
        assert_eq!(rt.presented_focus_key(), Some(last.as_str()));
        resize(&mut rt, wide, 100);
        assert_eq!(rt.presented_focus_key(), Some(tab_key(Tab::About).as_str()));
        rt.update(|_, tx| tx.focus("back", true));
        settle(&mut rt);
        assert_eq!(rt.presented_focus_key(), Some("back"));
        resize(&mut rt, narrow, zoom);
        assert!(rt.presented("preferences-picks").is_none());
        assert_eq!(rt.presented_focus_key(), Some("back"));
    }
    rt.update(|s, _| s.settings.zoom = 100);
    rt.set_viewport((480., 400.), 1.);
    settle(&mut rt);
    rt.update(|_, tx| tx.focus(frame::PICKER, true));
    settle(&mut rt);
    press(&mut rt, Key::Right);
    assert_ne!(rt.presented_focus_key(), Some(frame::PICKER));
    press(&mut rt, Key::Escape);
    assert_eq!(rt.presented_focus_key(), Some(frame::PICKER));
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Text("p".into()));
    let playback = format!("preferences-pick-{}", Tab::Playback as usize);
    assert_eq!(rt.presented_focus_key(), Some(playback.as_str()));
    // The row lies on the button, where a press right after it opened closes it again.
    rt.frame(0.25);
    let (x, y) = rt.find(&playback).unwrap();
    rt.touch(1, rune::TouchPhase::Started, x, y, rt.clock());
    rt.touch(1, rune::TouchPhase::Ended, x, y, rt.clock() + 0.05);
    settle(&mut rt);
    assert_eq!(rt.state.preferences.tab, Tab::Playback);
    assert_eq!(rt.presented_focus_key(), Some(frame::PICKER));
    press(&mut rt, Key::Escape);
    assert_ne!(rt.state.page, crate::Page::Settings);
}

/// The search stays above the page, with room for a whole setting even
/// in a low window. Focusing it must leave the rows where they are.
#[test]
fn a_low_window_has_room_for_a_whole_setting() {
    let _scope = HeadlessScopeGuard::enter();
    for (size, zoom) in [
        ((480., 600.), 100),
        ((480., 600.), 150),
        ((480., 600.), 200),
        ((720., 480.), 100),
    ] {
        let mut s = crate::probe::start("still-settings", true).unwrap();
        s.settings.reduce_motion = ReduceMotion::On;
        s.settings.zoom = zoom;
        s.preferences.tab = Tab::Playback;
        let mut rt = crate::browse::tests::window(s, size);
        settle(&mut rt);
        let at = |rt: &Runtime<State>, key: &str| rt.presented(key).unwrap().0;
        let first = row("Prefer song versions");
        let [_, y, _, _] = at(&rt, &first);
        let bar = at(&rt, "player-bar")[1];
        assert!(y + 40. < bar, "{size:?} at {zoom}: the first one is at {y}");
        rt.update(|_, tx| tx.scroll_key_to(row("Autoplay similar songs when a list ends"), 0.));
        settle(&mut rt);
        let next = row("Autoplay similar songs when a list ends");
        let [_, y, _, h] = at(&rt, &next);
        assert!(
            y + h <= bar,
            "{size:?} at {zoom}: {y} to {}, bar {bar}",
            y + h
        );

        let find = |rt: &Runtime<State>| rt.presented("preferences-search").map(|r| r.0[1]);
        assert_eq!(find(&rt), Some(crate::search::TOP), "{size:?} at {zoom}");
        press(
            &mut rt,
            KeyEvent {
                key: Key::Command('f'),
                mods: crate::probe::PRIMARY,
            },
        );
        assert_eq!(find(&rt), Some(crate::search::TOP), "{size:?} at {zoom}");
        assert_eq!(at(&rt, &next)[1], y, "{size:?} at {zoom}: the rows moved");
        // It is there for a press as well, and with what is found.
        rt.update(|_, tx| tx.blur());
        settle(&mut rt);
        rt.update(|_, tx| tx.scroll_to_instant(LIST, 0., 0.));
        settle(&mut rt);
        rt.click("preferences-search");
        settle(&mut rt);
        assert_eq!(rt.presented_focus_key(), Some("preferences-search"));
        press(&mut rt, Key::Text("song".into()));
        assert_eq!(rt.state.preferences.search.text, "song");
        assert!(rt.presented(FILTERED).is_some());
        assert_eq!(rt.presented_focus_key(), Some("preferences-search"));
    }
}

#[test]
fn the_focus_goes_back_to_where_it_was() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|s| s.preferences.tab = Tab::About);
    let focus = |rt: &Runtime<State>| rt.presented_focus_key().unwrap_or_default().to_owned();

    // The list folds away and comes back.
    rt.update(|_, tx| tx.focus(tab_key(Tab::About), true));
    settle(&mut rt);
    let fold = || KeyEvent {
        key: Key::Command('b'),
        mods: crate::probe::PRIMARY,
    };
    press(&mut rt, fold());
    assert_eq!(focus(&rt), frame::PICKER);
    press(&mut rt, fold());
    assert_eq!(focus(&rt), tab_key(Tab::About));

    // A press in the search, and Escape.
    open(&mut rt, Tab::Playback);
    rt.update(|_, tx| tx.focus("pref-SponsorBlock", true));
    settle(&mut rt);
    rt.click("preferences-search");
    settle(&mut rt);
    press(&mut rt, Key::Text("mono".into()));
    press(&mut rt, Key::Escape);
    assert_eq!(focus(&rt), "pref-SponsorBlock");

    // The list goes away while a search has the focus, which stays there.
    rt.update(|_, tx| tx.focus(tab_key(Tab::Playback), true));
    settle(&mut rt);
    rt.click("preferences-search");
    settle(&mut rt);
    press(&mut rt, Key::Text("mon".into()));
    rt.set_viewport((720., 800.), 1.);
    settle(&mut rt);
    assert_eq!(focus(&rt), "preferences-search");
    press(&mut rt, Key::Text("o".into()));
    assert_eq!(rt.state.preferences.search.text, "mono");
    press(&mut rt, Key::Escape);
    assert_eq!(focus(&rt), frame::PICKER);
    rt.set_viewport((1280., 800.), 1.);
    settle(&mut rt);
    assert_eq!(focus(&rt), tab_key(Tab::Playback));

    // Too few letters for a search have no first result to go to.
    rt.click("preferences-search");
    press(&mut rt, Key::Text("mo".into()));
    press(&mut rt, Key::Backspace);
    press(&mut rt, Key::Down);
    assert_eq!(focus(&rt), tab_key(Tab::Playback));

    // The licences are a list and no row.
    rt.update(|s, _| search(s, "Licences".into()));
    settle(&mut rt);
    assert_eq!(focus(&rt), row("Licences"));
    let [_, y, ..] = rt.presented(&row("Licences")).unwrap().0;
    assert!((0. ..700.).contains(&y), "at {y}");
}

#[test]
fn up_next_over_the_page_has_every_key_first() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = sized(720., |s| s.settings.queue_open = false);
    rt.click("preferences-search");
    settle(&mut rt);
    press(&mut rt, Key::Text("mono".into()));
    for focus in ["preferences-search", "queue"] {
        rt.update(|s, tx| {
            s.toggle_queue();
            tx.focus(focus, true);
        });
        settle(&mut rt);
        assert!(rt.state.queue_sheet_open());
        second_section(&mut rt);
        assert!(rt.state.queue_sheet_open(), "{focus}");
        assert_eq!(rt.state.preferences.tab, Tab::Playback, "{focus}");
        press(&mut rt, Key::Escape);
        assert!(!rt.state.queue_sheet_open(), "{focus}");
        assert_eq!(rt.state.preferences.search.text, "mono", "{focus}");
    }

    // Beside the page it leaves the page its keys.
    rt.set_viewport((1568., 800.), 1.);
    rt.update(|s, _| s.settings.queue_open = true);
    settle(&mut rt);
    assert!(rt.state.queue_visible() && !rt.state.queue_sheet_open());
    second_section(&mut rt);
    assert_eq!(rt.state.preferences.tab, Tab::Sound);
}

#[test]
fn keys_that_another_app_has_can_be_corrected() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|s| {
        s.preferences.wayland = Some(false);
        s.settings.hotkeys = None;
        s.settings.quick_search = false;
        s.settings.quick_search_key = "nonsense".into();
        s.preferences.taken = vec!["Ctrl+Alt+Right".into(), Settings::QUICK_SEARCH_KEY.into()];
    });
    open(&mut rt, Tab::Keyboard);
    let shown = |rt: &Runtime<State>| format!("{:?}", rt.accessibility_tree());
    let j = |mods| KeyEvent {
        key: Key::Command('j'),
        mods,
    };
    let two = Mods {
        ctrl: true,
        alt: true,
        ..Mods::default()
    };
    for (switch, row, why, mods) in [
        (
            "Global hotkeys",
            "Next",
            "Another app already uses Ctrl+Alt+→.",
            two,
        ),
        (
            "Quick search from anywhere",
            "Quick search",
            "Another app already uses Ctrl",
            Mods { shift: true, ..two },
        ),
    ] {
        rt.update(|_, tx| tx.scroll_key_to(super::row(switch), 100.));
        settle(&mut rt);
        rt.click(&format!("pref-{switch}"));
        settle(&mut rt);
        assert!(shown(&rt).contains(why), "{switch}");
        let keys = format!("pref-{row}");
        rt.update(|_, tx| tx.focus(keys.as_str(), true));
        settle(&mut rt);
        press(&mut rt, Key::Enter);
        assert!(
            rt.state.preferences.hushed,
            "our own keys would answer first"
        );
        press(&mut rt, j(mods));
        assert!(!rt.state.preferences.hushed);
        assert!(!shown(&rt).contains(why), "{switch}");
    }
    // The system keeps this one, and no other app has it.
    rt.update(|_, tx| tx.focus("pref-Next", true));
    settle(&mut rt);
    press(&mut rt, Key::Enter);
    let f12 = KeyEvent {
        key: Key::Function(12),
        mods: two,
    };
    press(&mut rt, f12);
    let said = shown(&rt);
    assert!(said.contains("Ctrl+Alt+F12 couldn't be set."));
    assert!(!said.contains("Another app"));
    let p = &rt.state.settings;
    assert_eq!(p.hotkeys.as_ref().unwrap().next, "Ctrl+Alt+J");
    assert_eq!(p.quick_search_key, "Ctrl+Alt+Shift+J");
}

#[test]
fn a_token_and_the_defaults_for_rooms_are_changed_in_place() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|s| {
        s.preferences.services.brainz = Some(ListenBrainzStatus::SignedIn);
    });
    let mut actions = rt.state.transport.capture_actions();
    open(&mut rt, Tab::Scrobbling);
    rt.update(|_, tx| tx.scroll_key_to("pref-brainz-change", 300.));
    settle(&mut rt);
    rt.click("pref-brainz-change");
    settle(&mut rt);
    press(&mut rt, Key::Text("another".into()));
    press(&mut rt, Key::Enter);
    let sent: Vec<_> = std::iter::from_fn(|| actions.try_recv().ok())
        .filter(|a| !matches!(a, Action::Prepare(_)))
        .map(|a| format!("{a:?}"))
        .collect();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].contains("ListenbrainzSave"), "{sent:?}");

    open(&mut rt, Tab::Playback);
    for key in [
        format!("pref-{}-1", table::ROOM_CONTROL),
        format!("pref-{}", table::ROOM_SKIP),
    ] {
        rt.update(|_, tx| tx.scroll_key_to(key.as_str(), 300.));
        settle(&mut rt);
        rt.click(&key);
        settle(&mut rt);
    }
    let rooms = std::iter::from_fn(|| actions.try_recv().ok()).filter_map(|a| match a {
        Action::Together(TogetherAction::Settings(value)) => Some(value),
        _ => None,
    });
    let last = rooms.last().unwrap();
    assert!(last.skip_unplayable && !last.locked);
    assert!(rt.state.settings.listen_together_everyone);
    assert!(rt.state.settings.listen_together_skip_unplayable);
}
