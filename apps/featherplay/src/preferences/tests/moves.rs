//! What moves in Settings, with the movement on.

use super::*;

/// A dialog that comes in the same frame has the view built a second time in it.
#[test]
fn a_row_opens_and_closes_as_far_with_a_second_view_in_the_frame() {
    use featherplay_store::Equalizer::{Custom, Treble};

    let _scope = HeadlessScopeGuard::enter();
    let run = |twice: bool| {
        let mut rt = moving(Tab::Sound, |s| {
            s.settings.equalizer = Treble;
            s.settings.equalizer_bands = [2; 5];
        });
        rt.set_viewport((480., 800.), 1.);
        settle(&mut rt);
        let mut highs = Vec::new();
        // Open, closed, and turned round on the way there and on the way back.
        for (turns, to) in [
            (60, Custom),
            (60, Treble),
            (3, Custom),
            (3, Treble),
            (60, Custom),
        ] {
            let views = rt.stats.commits;
            rt.update(|s, _| {
                s.settings.equalizer = to;
                s.confirm_close = twice;
            });
            for n in 0..turns {
                rt.frame(1. / 60.);
                if n == 0 {
                    assert_eq!(rt.stats.commits - views, 1 + u64::from(twice));
                    if twice {
                        rt.update(|s, _| s.confirm_close = false);
                    }
                }
                highs.push(
                    rt.presented("pref-eq-actions-room")
                        .map_or(0., |at| at.0[3]),
                );
            }
            if turns == 60 {
                // The change, the dialog coming and going, and that it is open.
                let views = rt.stats.commits - views;
                assert!(views <= 2 + 2 * u64::from(twice), "{views} views");
                let own = rt.presented("pref-eq-actions").unwrap().0[3];
                assert_eq!(highs.last(), Some(&if to == Custom { own } else { 0. }));
                let views = rt.stats.commits;
                assert!(!rt.frame(0.1) && rt.stats.commits == views, "still at work");
            }
        }
        highs
    };
    let once = run(false);
    assert!(once[0] < 14., "it jumped open to {}", once[0]);
    assert_eq!(once, run(true));
}

const FRAME: f64 = 1. / 60.;

fn moving(tab: Tab, set: impl FnOnce(&mut State)) -> Runtime<State> {
    let mut rt = window(|s| {
        s.settings.reduce_motion = ReduceMotion::Off;
        s.preferences.tab = tab;
        set(s);
    });
    // The page comes in by itself first, and `frame` does not count that.
    for _ in 0..60 {
        rt.frame(FRAME);
    }
    covers_landed(&mut rt);
    while rt.frame(FRAME) {}
    rt
}

/// A press while something moves. `click` would let it come to rest first.
fn tap(rt: &mut Runtime<State>, key: &str) {
    let [x, y, w, h] = rt.presented(key).unwrap().0;
    let (x, y) = (x + w / 2., y + h / 2.);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
}

#[test]
fn a_double_click_on_an_answer_only_chooses_it() {
    let _scope = HeadlessScopeGuard::enter();
    for (tab, name, answer) in [
        (Tab::Playback, "Volume step", 3),
        (Tab::Sound, "Output device", 2),
        (Tab::General, "Language", 0),
    ] {
        let button = format!("pref-{name}");
        let row = format!("{button}-{answer}");
        let choose = |clicks: usize, gap: usize| {
            let mut rt = moving(tab, |s| {
                super::super::plugged(s, &["One", "Two", "Three", "Four"]);
            });
            let at = button.clone();
            rt.update(move |_, tx| tx.scroll_key_to(&*at, 250.));
            while rt.frame(FRAME) {}
            tap(&mut rt, &button);
            for _ in 0..120 {
                rt.frame(FRAME);
            }
            let [x, y, w, h] = rt.presented(&row).unwrap().0;
            let (x, y) = (x + w * 0.8, y + h / 2.);
            rt.pointer_move(x, y);
            for _ in 0..clicks {
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
                for _ in 0..gap {
                    rt.frame(FRAME);
                }
            }
            for _ in 0..120 {
                rt.frame(FRAME);
            }
            assert!(rt.find("dropdown-spent").is_none(), "{name}");
            rt
        };
        let once = choose(1, 3).state.settings.clone();
        for gap in [3, 10] {
            let mut rt = choose(2, gap);
            assert!(rt.state.settings == once, "{name} after {gap} frames");
            assert_eq!(rt.state.preferences.dropdown, None, "{name}");
            // Its place is free again.
            tap(&mut rt, &button);
            rt.frame(FRAME);
            assert_eq!(rt.state.preferences.dropdown, Some(name));
        }
    }
}

#[test]
fn a_slow_double_click_on_the_button_closes_its_list() {
    let _scope = HeadlessScopeGuard::enter();
    for name in ["Output device", "Streaming quality"] {
        let mut rt = moving(Tab::Sound, |s| super::super::plugged(s, &["One", "Two"]));
        let button = format!("pref-{name}");
        let at = button.clone();
        rt.update(move |_, tx| tx.scroll_key_to(&*at, 250.));
        while rt.frame(FRAME) {}
        let was = rt.state.settings.clone();
        let [x, y, w, h] = rt.presented(&button).unwrap().0;
        let (x, y) = (x + w / 2., y + h / 2.);
        rt.pointer_move(x, y);
        for _ in 0..2 {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            for _ in 0..18 {
                rt.frame(FRAME);
            }
        }
        assert_eq!(rt.state.preferences.dropdown, None, "{name}");
        assert!(rt.state.settings == was, "{name}");
    }
}

#[test]
fn premium_stays_chosen_while_it_is_not_known() {
    let _scope = HeadlessScopeGuard::enter();
    for (premium, says) in [(None, "Premium"), (Some(false), "High")] {
        let rt = window(|s| {
            s.preferences.tab = Tab::Sound;
            s.signed_in = true;
            s.account.premium = premium;
            s.settings.streaming_quality = featherplay_store::StreamingQuality::Premium;
        });
        let tree = rt.accessibility_tree();
        let mut nodes = tree.nodes.iter().map(|(_, n)| n);
        let button = nodes.find(|n| n.author_id() == Some("pref-Streaming quality"));
        let said = button.and_then(|n| n.value().or(n.label())).unwrap();
        assert!(said.contains(says), "{premium:?}: {said}");
    }
}

#[test]
fn premium_explains_why_it_cannot_be_chosen_and_keeps_the_saved_choice() {
    use featherplay_store::StreamingQuality::{High, Premium};
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|s| {
        s.preferences.tab = Tab::Sound;
        s.signed_in = false;
    });
    let key = "pref-Streaming quality";
    let first = "pref-Streaming quality-0";
    rt.update(|_, tx| tx.focus(key, true));
    settle(&mut rt);
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.preferences.dropdown, Some("Streaming quality"));
    press(&mut rt, Key::Home);
    assert_eq!(rt.presented_focus_key(), Some(first));
    let nodes = rt.accessibility_tree().nodes;
    let (_, option) = nodes
        .iter()
        .find(|(_, n)| n.author_id() == Some(first))
        .unwrap();
    assert!(option.is_disabled());
    assert_eq!(option.description(), Some("Sign in with Premium"));
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.preferences.dropdown, Some("Streaming quality"));
    rt.click(first);
    assert_eq!(rt.state.settings.streaming_quality, High);
    assert_eq!(rt.state.preferences.dropdown, Some("Streaming quality"));
    rt.update(|s, _| {
        s.signed_in = true;
        s.account.premium = Some(true);
    });
    settle(&mut rt);
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.settings.streaming_quality, Premium);
    for (available, value) in [(false, "High"), (true, "Premium")] {
        rt.update(|s, _| s.account.premium = Some(available));
        settle(&mut rt);
        assert_eq!(rt.state.settings.streaming_quality, Premium);
        let nodes = rt.accessibility_tree().nodes;
        let (_, button) = nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some(key))
            .unwrap();
        assert_eq!(button.value(), Some(value));
    }
    // High is shown in its place, and choosing it is a choice.
    rt.update(|s, _| s.account.premium = Some(false));
    settle(&mut rt);
    for key in [Key::Enter, Key::Home, Key::Down, Key::Enter] {
        press(&mut rt, key);
    }
    assert_eq!(rt.state.preferences.dropdown, None);
    assert_eq!(rt.state.settings.streaming_quality, High);
}

#[test]
fn dropdown_keys_move_the_focus_until_enter_commits() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|s| s.preferences.tab = Tab::General);
    rt.update(|_, tx| tx.focus("pref-Language", true));
    settle(&mut rt);
    let original = rt.state.settings.language.clone();
    for key in [Key::Up, Key::Down, Key::Text(" ".into()), Key::Enter] {
        press(&mut rt, key);
        assert_eq!(rt.state.preferences.dropdown, Some("Language"));
        press(&mut rt, Key::Home);
        assert_eq!(rt.presented_focus_key(), Some("pref-Language-0"));
        press(&mut rt, Key::Down);
        assert_eq!(rt.presented_focus_key(), Some("pref-Language-1"));
        press(&mut rt, Key::End);
        assert_ne!(rt.presented_focus_key(), Some("pref-Language-1"));
        press(&mut rt, Key::Text("e".into()));
        assert_eq!(rt.presented_focus_key(), Some("pref-Language-1"));
        press(&mut rt, Key::Escape);
        assert_eq!(rt.presented_focus_key(), Some("pref-Language"));
        assert_eq!(rt.state.settings.language, original);
    }
    press(&mut rt, Key::Enter);
    press(&mut rt, Key::Home);
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.settings.language, "en");
    assert_eq!(rt.presented_focus_key(), Some("pref-Language"));
}

#[test]
fn dropdown_press_is_for_the_device_where_it_began() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|s| {
        s.preferences.tab = Tab::Sound;
        s.settings.output_device = None;
        plugged(s, &["Studio", "Monitor"]);
        s.preferences.devices[1].name = "Studio".into();
    });
    rt.click("pref-Output device");
    settle(&mut rt);
    let (x, y) = rt.find("pref-Output device-1").unwrap();
    rt.pointer_move(x, y);
    for with_press in [false, true] {
        rt.pointer_down(x, y);
        if with_press {
            let swap = |s: &mut State| s.preferences.devices.swap(0, 1);
            rt.state.post().send(swap);
        } else {
            rt.update(|s, _| s.preferences.devices.swap(0, 1));
        }
        settle(&mut rt);
        rt.pointer_up(x, y);
        settle(&mut rt);
        assert_eq!(rt.state.preferences.dropdown, Some("Output device"));
        assert_eq!(rt.state.settings.output_device, None, "{with_press}");
    }
    rt.click("pref-Output device-2");
    settle(&mut rt);
    assert_eq!(rt.state.settings.output_device.as_deref(), Some("Monitor"));
}

#[test]
fn dropdown_takes_enter_on_a_row_in_view_as_the_page_changes() {
    let _scope = HeadlessScopeGuard::enter();
    for loading in [true, false] {
        let loads = move |s: &mut State, on| s.player.as_mut().unwrap().loading = on;
        let mut rt = window(|s| {
            s.preferences.tab = Tab::Sound;
            s.settings.output_device = None;
            plugged(s, &["Studio", "Monitor"]);
            loads(s, !loading);
        });
        rt.update(|_, tx| tx.focus("pref-Output device", true));
        settle(&mut rt);
        press(&mut rt, Key::Enter);
        rt.state.post().send(move |s| loads(s, loading));
        crate::probe::tap(&mut rt, Key::Down);
        crate::probe::tap(&mut rt, Key::Enter);
        settle(&mut rt);
        assert_eq!(rt.state.settings.output_device.as_deref(), Some("Studio"));
        assert_eq!(rt.state.preferences.dropdown, None);
    }
}

#[test]
fn dropdown_keeps_a_wrapped_name_whole_above_the_player() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = moving(Tab::Sound, |s| {
        s.settings.zoom = 150;
        s.settings.output_device =
            Some("The listening room wireless headphones with studio monitoring".into());
        plugged(s, &["Kitchen", "Desk", "Studio", "Monitor", "Speakers"]);
    });
    rt.set_viewport((480., 660.), 1.);
    rt.update(|_, tx| tx.scroll_key_to("pref-Output device", 115.));
    for _ in 0..60 {
        rt.frame(FRAME);
    }
    let [_, _, width, height] = rt.presented("dropdown-value").unwrap().0;
    assert!(height >= 40., "the name needs two or more lines");
    tap(&mut rt, "pref-Output device");
    let mut moving = 0;
    for _ in 0..60 {
        rt.frame(FRAME);
        if let Some(([_, _, w, h], a)) = rt.presented("dropdown-caption")
            && a > 0.9
        {
            assert!((width - w).abs() < 1. && (height - h).abs() < 1.);
            moving += 1;
        }
    }
    assert!(moving > 3, "the name should travel with the pill");
    let [x, y, w, h] = rt.presented(form::LIST).unwrap().0;
    let [_, bottom, _, _] = rt.presented("player-bar").unwrap().0;
    let [_, _, window, _] = rt.presented("page-body").unwrap().0;
    assert!(x >= 0. && x + w <= window && y >= crate::chrome::HEIGHT && y + h <= bottom);
    let [_, top, _, high] = rt.presented("pref-Output device-6").unwrap().0;
    assert!(top >= y && top + high <= y + h);
}

#[test]
fn dropdown_escape_keeps_the_name_where_it_was_midway() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = moving(Tab::General, |s| s.settings.language = "en".into());
    let top = rt.presented("dropdown-value").unwrap().0[1];
    tap(&mut rt, "pref-Language");
    for _ in 0..9 {
        rt.frame(FRAME / 2.);
    }
    let position = |rt: &Runtime<State>| rt.presented("dropdown-caption").unwrap().0[1];
    let turning = position(&rt);
    assert!(turning > top + 18., "the name never left the button");
    rt.key(Key::Escape.into());
    rt.key_up(Key::Escape.into());
    rt.frame(FRAME / 2.);
    let leaving = position(&rt);
    assert!((turning - leaving).abs() < 12., "{turning} to {leaving}");
}

#[test]
fn dropdown_reverses_without_rebuilding_the_page_as_it_moves() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = moving(Tab::General, |_| {});
    let key = "pref-Language";
    tap(&mut rt, key);
    for _ in 0..3 {
        rt.frame(FRAME);
    }
    tap(&mut rt, key);
    for _ in 0..3 {
        rt.frame(FRAME);
    }
    assert!(rt.state.preferences.dropdown.is_none());
    tap(&mut rt, key);
    for _ in 0..3 {
        rt.frame(FRAME);
    }
    let views = rt.stats.commits;
    for _ in 0..60 {
        rt.frame(FRAME);
    }
    assert_eq!(rt.stats.commits, views);
    assert_eq!(rt.state.preferences.dropdown, Some("Language"));
    assert!(!rt.frame(0.1));
    press(&mut rt, Key::Escape);
    for _ in 0..60 {
        rt.frame(FRAME);
    }
    assert!(!rt.frame(0.1));
    assert!(rt.state.front.dropdown.borrow().is_none());
}

/// How much of the ink of what has this key is there.
fn ink(rt: &Runtime<State>, key: &str) -> f32 {
    let leaves = format!("{key}-leaves");
    let mut all = rt.elements().into_iter();
    all.find(|e| e.path.ends_with(key) || e.path.ends_with(&leaves))
        .map_or(0., |e| e.opacity * e.layer_opacity)
}

#[test]
fn dropdown_shows_its_answers_as_it_grows_and_until_it_is_small() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = moving(Tab::General, |_| {});
    let row = "pref-Language-1";
    tap(&mut rt, "pref-Language");
    for _ in 0..4 {
        rt.frame(FRAME);
    }
    assert!(ink(&rt, row) > 0.8, "an empty surface: {}", ink(&rt, row));
    assert!(ink(&rt, "menu-cut") > 0.9);
    while rt.frame(FRAME) {}
    // At rest it would cut a hole into the page round the list.
    assert_eq!(ink(&rt, "menu-cut"), 0.);
    rt.key(Key::Escape.into());
    rt.key_up(Key::Escape.into());
    for _ in 0..3 {
        rt.frame(FRAME);
    }
    assert!(ink(&rt, row) > 0.5, "gone at once: {}", ink(&rt, row));
}

#[test]
fn dropdown_takes_an_answer_home_from_any_distance_as_fast() {
    let _scope = HeadlessScopeGuard::enter();
    let names = ["One", "Two", "Three", "Four", "Five", "Six", "Seven"];
    let mut took = Vec::new();
    for at in [1, 7] {
        let mut rt = moving(Tab::Sound, |s| {
            s.settings.output_device = None;
            plugged(s, &names);
        });
        tap(&mut rt, "pref-Output device");
        while rt.frame(FRAME) {}
        tap(&mut rt, &format!("pref-Output device-{at}"));
        let mut frames = 0;
        while rt.state.front.dropdown.borrow().is_some() {
            rt.frame(FRAME / 2.);
            frames += 1;
            assert!(frames < 120, "{at} never got home");
        }
        assert_eq!(
            rt.state.settings.output_device.as_deref(),
            Some(names[at - 1])
        );
        took.push(frames);
    }
    assert!(took[1] <= took[0] + 4, "{took:?}");
}

#[test]
fn a_second_tap_of_a_finger_beside_an_answer_changes_nothing() {
    use rune::TouchPhase::{Ended, Started};

    let _scope = HeadlessScopeGuard::enter();
    let choose = |taps: usize| {
        let mut rt = moving(Tab::Playback, |_| {});
        let button = "pref-Volume step";
        rt.update(move |_, tx| tx.scroll_key_to(button, 250.));
        while rt.frame(FRAME) {}
        tap(&mut rt, button);
        for _ in 0..120 {
            rt.frame(FRAME);
        }
        let [x, y, w, h] = rt.presented("pref-Volume step-3").unwrap().0;
        for n in 0..taps {
            let (x, y) = (x + w * 0.8, y + h / 2. + 12. * n as f32);
            rt.touch(1, Started, x, y, 1. + 0.2 * n as f64);
            rt.touch(1, Ended, x, y, 1.05 + 0.2 * n as f64);
            for _ in 0..12 {
                rt.frame(FRAME);
            }
        }
        for _ in 0..120 {
            rt.frame(FRAME);
        }
        rt.state.settings.clone()
    };
    let once = choose(1);
    assert_ne!(
        once.volume_step,
        featherplay_store::Settings::default().volume_step
    );
    assert!(choose(2) == once);
}

#[test]
fn a_double_press_on_a_dropdown_takes_no_answer() {
    use featherplay_store::CloseAction::{Ask, Tray};

    let _scope = HeadlessScopeGuard::enter();
    let choose = |gap: f64, dx: f32| {
        let mut rt = moving(Tab::General, |s| s.settings.close_action = Ask);
        // So low that it opens upwards, with the tray answer over the button.
        rt.set_viewport((1100., 600.), 1.);
        let button = "pref-When I close the window";
        rt.update(move |_, tx| tx.scroll_key_to(button, 400.));
        for _ in 0..60 {
            rt.frame(FRAME);
        }
        let [x, y, w, h] = rt.presented(button).unwrap().0;
        let (x, y) = (x + w / 2., y + h / 2.);
        tap(&mut rt, button);
        for _ in 0..10 {
            rt.frame(gap / 10.);
        }
        rt.pointer_move(x + dx, y);
        rt.pointer_down(x + dx, y);
        rt.pointer_up(x + dx, y);
        while rt.frame(FRAME) {}
        assert_eq!(rt.state.preferences.dropdown, None);
        rt.state.settings.close_action
    };
    assert_eq!([0.07, 0.27, 0.45].map(|gap| choose(gap, 0.)), [Ask; 3]);
    assert_eq!(choose(0.07, 12.), Tray);
    assert_eq!(choose(0.55, 0.), Tray);
}

/// The arrow turns back while the list goes, whatever closes it.
#[test]
fn an_arrow_turns_back_with_its_list() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = moving(Tab::General, |_| {});
    let turned = |rt: &Runtime<State>| {
        // Its right arm goes from an eighth of a turn one way to one the other.
        let pose = rt.presented_pose("pref-Language/arrow").unwrap();
        0.5 + pose.rotation() / std::f32::consts::FRAC_PI_2
    };
    for how in ["outside", "after the press", "answer"] {
        tap(&mut rt, "pref-Language");
        while rt.frame(FRAME) {}
        assert!((turned(&rt) - 1.).abs() < 0.01, "{}", turned(&rt));
        match how {
            "outside" => {
                rt.pointer_down(640., 8.);
                rt.pointer_up(640., 8.);
            }
            // In a window the list is closed by a poll that no input belongs to.
            "after the press" => rt.update(|s, tx| {
                s.post().send(form::close_list);
                tx.live_only();
            }),
            _ => tap(&mut rt, "pref-Language-1"),
        }
        let mut between = 0;
        while rt.frame(FRAME) {
            between += usize::from((0.1..0.9).contains(&turned(&rt)));
        }
        assert!(between > 1, "{how}: {between} frames on the way");
        assert!(turned(&rt) < 0.01, "{}", turned(&rt));
    }
}

#[test]
fn a_list_dismissed_while_opening_returns_focus_and_takes_no_press() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = moving(Tab::General, |_| {});
    let button = "pref-Language";
    // What stays of it while it goes.
    let picture = format!("{}-leaves", form::LIST);
    for frames in [5, 10, 60] {
        tap(&mut rt, button);
        for _ in 0..frames {
            rt.frame(FRAME);
        }
        let [x, y, w, h] = rt.presented("pref-Language-1").unwrap().0;
        rt.pointer_down(640., 8.);
        rt.pointer_up(640., 8.);
        // The modal posts the dismissal. Check the first frame that applies it.
        for _ in 0..3 {
            rt.frame(FRAME);
            if rt.state.preferences.dropdown.is_none() {
                break;
            }
        }
        assert!(rt.state.preferences.dropdown.is_none());
        let leaving = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(picture.as_str()))
            .unwrap_or_else(|| panic!("list vanished after {frames} frames"));
        assert!(leaving.opacity * leaving.layer_opacity > 0.);
        let hit =
            rt.core()
                .element_at_with(x + w / 2., y + h / 2., rune::Pick::new().interactive(true));
        assert!(!hit.is_some_and(|e| e.path.contains("pref-Language-1")));
        while rt.frame(FRAME) {}
        assert_eq!(rt.presented_focus_key(), Some(button));
        assert!(rt.elements().iter().all(|e| !e.path.contains(form::LIST)));
    }

    // Escape closes it as well, and it goes in the same way.
    tap(&mut rt, button);
    settle(&mut rt);
    assert!(rt.find(form::LIST).is_some());
    rt.key(Key::Escape.into());
    rt.key_up(Key::Escape.into());
    rt.frame(FRAME);
    assert!(rt.state.preferences.dropdown.is_none());
    assert_eq!(rt.presented_focus_key(), Some(button));
    while rt.frame(FRAME) {}
    assert!(rt.presented(form::LIST).is_none());
}

#[test]
fn the_keys_stay_while_their_group_closes_and_turn_from_where_they_are() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = moving(Tab::Keyboard, |s| {
        s.preferences.wayland = Some(false);
        s.settings.hotkeys = Some(editor::default_keys());
    });
    let switch = "pref-Global hotkeys";
    let below = row("Quick search from anywhere");
    let at = |rt: &Runtime<State>| rt.presented(&below).unwrap().0[1];
    let open = at(&rt);
    let all = open - rt.presented(&row("Play or pause")).unwrap().0[1];
    assert!(all > 100.);
    let next = row("Next");
    let read = |rt: &Runtime<State>| {
        let said = format!("{:?}", rt.accessibility_tree());
        said.matches("Previous").count()
    };
    let every = read(&rt);
    let tall = |rt: &Runtime<State>| rt.presented(&next).unwrap().0[3];
    let whole = tall(&rt);
    let quick = |rt: &Runtime<State>| {
        let tree = rt.accessibility_tree();
        let mut nodes = tree.nodes.iter().map(|(_, node)| node);
        let key = nodes.find(|node| node.author_id() == Some("pref-Quick search"));
        key.unwrap().value().map(str::to_owned)
    };
    assert_eq!(quick(&rt).as_deref(), Some(Settings::QUICK_SEARCH_KEY));

    tap(&mut rt, switch);
    let mut now = open;
    for _ in 0..60 {
        rt.frame(FRAME);
        let then = at(&rt);
        assert!(
            then <= now + 0.5 && now - then < all * 0.3,
            "{now} to {then}"
        );
        now = then;
        assert_eq!(tall(&rt), whole, "a row changes as it goes");
        if now < open - all * 0.4 {
            break;
        }
        assert!(rt.find(&next).is_some(), "gone at {now} of {open}");
    }
    assert!(now < open - all * 0.4 && now > open - all, "at {now}");
    tap(&mut rt, switch);
    rt.frame(FRAME);
    assert!((at(&rt) - now).abs() < all * 0.2, "{now} to {}", at(&rt));
    while rt.frame(FRAME) {}
    assert_eq!(at(&rt), open);
    assert!(rt.presented(&next).is_some());

    // Closed, none of them can be reached.
    tap(&mut rt, switch);
    while rt.frame(FRAME) {}
    assert!((open - all - at(&rt)).abs() < 1.);
    assert!(read(&rt) < every, "a closed row is still read");
    assert_eq!(quick(&rt).as_deref(), Some(Settings::QUICK_SEARCH_KEY));
}

#[test]
fn a_section_that_comes_goes_on_from_where_it_is_and_rests_while_hidden() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = moving(Tab::General, |_| {});
    let body = |tab: Tab| format!("preferences-body-{}", tab as usize);
    let left = |s: &State| s.preferences.arrival.left()[1].abs();
    tap(&mut rt, &format!("preferences-tab-{}", Tab::Sound as usize));
    for _ in 0..4 {
        rt.frame(FRAME);
    }
    let was = left(&rt.state);
    assert!(was > 0.5, "{was}");
    tap(&mut rt, &format!("preferences-tab-{}", Tab::Look as usize));
    rt.frame(FRAME);
    assert!(left(&rt.state) <= was, "{was} to {}", left(&rt.state));
    assert!(rt.find(&body(Tab::Look)).is_some());

    rt.update(|s, _| s.desktop.hidden = true);
    rt.frame(FRAME);
    assert_eq!(left(&rt.state), 0., "it steps while nobody sees it");
}
