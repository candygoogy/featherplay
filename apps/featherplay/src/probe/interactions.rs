//! Drive the same window and controller as the desktop app, with demo media and null output.
use std::time::{Duration, Instant};

use rune::{Key, KeyEvent, Mods, Runtime, tooling::HeadlessScopeGuard};

use crate::{Page, State, browse};

fn home() -> Runtime<State> {
    let state = super::start("home", true).expect("start the offline player");
    super::mount(state, (1280., 800.))
}

pub(super) fn press(rt: &mut Runtime<State>, key: impl Into<KeyEvent>) {
    super::tap(rt, key);
    rt.frame(1. / 60.);
}

fn shortcut(rt: &mut Runtime<State>, key: char) {
    press(
        rt,
        KeyEvent {
            key: Key::Command(key),
            mods: Mods::CMD,
        },
    );
}

// The decoder and catalog workers run on wall time. Let Rune deliver their
// replies through the app's normal poll hook, including frames without input.
#[track_caller]
fn wait(rt: &mut Runtime<State>, what: &str, ready: impl Fn(&Runtime<State>) -> bool) {
    let mut last = Instant::now();
    let deadline = last + Duration::from_secs(10);
    while !ready(rt) {
        let s = &rt.state;
        assert!(!s.quit, "controller stopped while waiting for {what}");
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what} on {:?}, focus {:?}, track {:?}, playing/audible/upcoming {:?}, notice {:?}",
            s.page,
            rt.presented_focus_key(),
            s.current().map(|t| &t.title),
            s.player
                .as_ref()
                .map(|p| (p.playing, p.audible, p.upcoming.len())),
            s.said(),
        );
        std::thread::park_timeout(Duration::from_millis(10));
        let now = Instant::now();
        rt.frame((now - last).as_secs_f64());
        last = now;
    }
}

/// Kept under the song: not drawn, and out of reach.
fn covered(rt: &Runtime<State>, key: &str) -> bool {
    let elements = rt.elements();
    let found: Vec<_> = elements
        .iter()
        .filter(|e| e.key.as_deref() == Some(key))
        .collect();
    !found.is_empty()
        && found
            .iter()
            .all(|e| e.visible[2] * e.visible[3] == 0. && !e.focused)
}

#[test]
fn space_controls_playback_after_clicking_next_or_a_setting() {
    let _scope = HeadlessScopeGuard::enter();
    let state = super::start("queue", true).unwrap();
    let mut rt = super::mount(state, (1280., 800.));
    let second = rt.state.player.as_ref().unwrap().upcoming[0].id.clone();
    rt.click("play");
    wait(&mut rt, "play", |rt| {
        rt.state.player.as_ref().unwrap().audible
    });
    rt.click("next");
    wait(&mut rt, "next song", |rt| {
        rt.state.current().is_some_and(|t| t.id == second)
            && rt.state.player.as_ref().unwrap().audible
    });
    assert_eq!(rt.presented_focus_key(), Some("next"));
    let space = Key::Text(" ".into());
    let event = KeyEvent::from(space.clone());
    rt.key(event.clone());
    rt.repeat_key(event.clone());
    rt.key_up(event);
    rt.frame(1. / 60.);
    wait(&mut rt, "pause after Next", |rt| {
        assert_eq!(
            rt.state.current().unwrap().id,
            second,
            "Space skipped a song"
        );
        !rt.state.player.as_ref().unwrap().playing
    });

    rt.repeat_key(KeyEvent {
        key: Key::Right,
        mods: Mods::CMD,
    });
    rt.frame(1. / 60.);
    rt.click("settings");
    rt.click_by_role("switch", &rt.state.tr("Prefer song versions"));
    let preference = rt.state.settings.prefer_song_versions;
    press(&mut rt, space);
    assert_eq!(rt.state.settings.prefer_song_versions, preference);
    wait(&mut rt, "resume from Settings", |rt| {
        rt.state.player.as_ref().unwrap().audible
    });
    assert_eq!(
        rt.state.current().unwrap().id,
        second,
        "held Ctrl+Right skipped a song"
    );
    press(&mut rt, Key::Enter);
    assert_ne!(rt.state.settings.prefer_song_versions, preference);

    // Spaces in a filter stay in the text field. Disabling tooltips keeps
    // the same accessible name and removes only the pointer hint.
    shortcut(&mut rt, 'f');
    for text in ["Show", " ", "tooltips"] {
        press(&mut rt, Key::Text(text.into()));
    }
    let next = rt.state.tr("Next");
    let hint = |rt: &Runtime<State>| {
        rt.find_by_role_in("player-bar", "button", &next)
            .unwrap()
            .help
    };
    assert!(hint(&rt).is_some_and(|tip| tip.starts_with(&next)));
    rt.click_by_role("switch", &rt.state.tr("Show tooltips"));
    assert_eq!(hint(&rt), None);
    assert!(rt.state.player.as_ref().unwrap().playing);

    rt.focus_by_role("switch", &rt.state.tr("Show tooltips"));
    let space = KeyEvent::from(Key::Text(" ".into()));
    rt.key(space.clone());
    rt.repeat_key(space.clone());
    rt.key_up(space);
    rt.frame(1. / 60.);
    assert!(
        hint(&rt).is_some(),
        "Space should turn tooltips back on once"
    );
    assert!(rt.state.player.as_ref().unwrap().playing);
}

#[test]
fn play_daily_mix_and_replace_the_first_upcoming_row() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = home();
    rt.click_by_role("button", &rt.state.tr("Open playlist"));
    assert_eq!(rt.state.page, Page::List);
    wait(&mut rt, "Daily mix", |rt| {
        browse::perf_ready(&rt.state).unwrap()
    });
    rt.focus_by_role_in("browse-play-0", "button", &rt.state.tr("Play"));
    press(&mut rt, Key::Enter);
    wait(&mut rt, "decoded audio and a moving clock", |rt| {
        rt.state
            .player
            .as_ref()
            .is_some_and(|p| p.audible && rt.state.position_ms > 0)
    });
    let first = rt.state.current().unwrap();
    assert_eq!(first.title, "California Lullabye");
    assert_eq!(first.duration, Some(Duration::from_secs(10)));

    rt.click_by_role_in("player-bar", "button", &rt.state.tr("Pause"));
    wait(&mut rt, "pause", |rt| {
        !rt.state.player.as_ref().unwrap().playing
    });
    rt.click_by_role_in("player-bar", "button", &rt.state.tr("Up next"));
    // The first frame of a movement counts as a short one.
    rt.frame(0.02);
    rt.frame(0.5);
    let before = rt.state.player.as_ref().unwrap().upcoming.clone();
    // The second time it is still on its way.
    for (action, index, frames) in [("song-up", 1, 30), ("song-down", 0, 4)] {
        let (x, y) = rt.find(&format!("upcoming-{index}")).unwrap();
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        for _ in 0..frames {
            rt.frame(1. / 60.);
        }
        // Open, it lies whole on its surface.
        let panel = rt.presented("actions-panel").unwrap().0;
        let ground = rt.presented("actions-ground").unwrap().0;
        assert_eq!(panel == ground, frames == 30);
        rt.click(action);
        wait(&mut rt, action, |rt| {
            let rows = &rt.state.player.as_ref().unwrap().upcoming;
            rows[0].id == before[index].id && rows[1].id == before[1 - index].id
        });
    }
    let remove = rt.state.tr("Remove from queue");
    rt.click_by_role("button", &format!("{remove} · 1 · Origami · Scott Buckley"));
    wait(&mut rt, "queue removal", |rt| {
        rt.state.player.as_ref().unwrap().upcoming.len() == 4
    });

    // The slot kept its index. Its new label and handler must agree.
    rt.click_by_role_in(
        "queue-panel",
        "listitem",
        "She Dreams in Blue · Josh Woodward",
    );
    wait(&mut rt, "playback of the new first row", |rt| {
        rt.state
            .player
            .as_ref()
            .is_some_and(|p| p.audible && p.upcoming.len() == 3)
    });
    assert_eq!(rt.state.current().unwrap().title, "She Dreams in Blue");
}

#[test]
fn narrow_queue_dismisses_without_changing_the_desktop_panels() {
    let _scope = HeadlessScopeGuard::enter();
    let mut state = super::start("now-playing", true).unwrap();
    state.settings.nowplaying_side_open = true;
    state.settings.queue_open = true;
    let mut rt = super::mount(state, (900., 700.));
    assert!(rt.find("queue-panel").is_none(), "covered Now playing");
    // The page has its colours, and with them its title, from the next frame on.
    rt.frame(0.);
    let (_, album_y) = rt.find("now-album").expect("visible album link");
    assert!(
        album_y + 12. < 700. - 84.,
        "album overlaps player at {album_y}"
    );
    rt.click("queue");
    // The first frame of a movement counts as a short one.
    rt.frame(0.02);
    rt.frame(0.5);
    assert!(rt.find("queue-panel").is_some());
    assert!(covered(&rt, "library"), "sidebar over the song");
    press(&mut rt, Key::Escape);
    rt.frame(0.02);
    rt.frame(0.5);
    assert!(rt.find("queue-panel").is_none());
    assert_eq!(rt.state.page, Page::NowPlaying);
    rt.click("queue");
    rt.frame(0.02);
    rt.frame(0.5);
    rt.click("queue-beside");
    rt.frame(0.02);
    rt.frame(0.5);
    rt.click("song-back");
    rt.frame(0.02);
    rt.frame(0.5);
    rt.click("queue");
    rt.frame(0.02);
    rt.frame(0.5);
    assert!(rt.find("queue-panel").is_some());
    rt.click("bar-cover");
    rt.frame(0.01);
    assert_eq!(rt.state.page, Page::NowPlaying);
    assert!(
        rt.find("queue-overlay").is_none(),
        "previous page still covers the song"
    );
    rt.frame(0.02);
    rt.frame(0.5);
    rt.click("song-back");
    rt.frame(0.02);
    rt.frame(0.5);
    rt.click("library");
    assert!(rt.find("queue-panel").is_none());
    assert_eq!(rt.state.page, Page::Library);
    assert!(rt.state.settings.nowplaying_side_open && rt.state.settings.queue_open);
    shortcut(&mut rt, 'l');
    assert_eq!(rt.state.page, Page::Lyrics);
    shortcut(&mut rt, '/');
    assert!(rt.find("shortcut-list").is_some());
    press(&mut rt, Key::Escape);
    assert!(rt.find("shortcut-list").is_none());
    assert_eq!(rt.state.page, Page::Lyrics);
}

/// A page's own menus are drawn over every layer, so they go with the page
/// when the song covers it, and do not come back with it.
#[test]
fn the_song_closes_the_menus_of_the_page_it_covers() {
    let _scope = HeadlessScopeGuard::enter();
    for (page, anchor, secondary, menu) in [
        ("still-library", "browse-sort", false, "browse-sort-menu"),
        (
            "still-home",
            "home-shortcut-0",
            true,
            "home-shortcut-actions",
        ),
        ("still-home", "liked-songs", true, "sidebar-menu"),
        (
            "still-settings-discord",
            "pref-Time",
            false,
            "preferences-options",
        ),
    ] {
        let state = super::start(page, true).unwrap();
        let mut rt = super::mount(state, (1280., 800.));
        rt.frame(1.);
        // The one in Settings is far down its page.
        rt.update(|_, tx| tx.scroll_key_to(anchor, 200.));
        rt.frame(1.);
        if secondary {
            let (x, y) = rt.find(anchor).unwrap();
            rt.secondary_down(x, y);
            rt.secondary_up(x, y);
        } else {
            rt.click(anchor);
        }
        rt.frame(0.1);
        assert!(rt.find(menu).is_some(), "{menu} did not open");
        press(
            &mut rt,
            KeyEvent {
                key: Key::Command('l'),
                mods: Mods::CMD,
            },
        );
        rt.frame(0.1);
        rt.frame(1.);
        assert_eq!(rt.state.page, Page::Lyrics);
        assert!(rt.find(menu).is_none(), "{menu} is over the song");
        rt.update(|s, _| s.back());
        rt.frame(0.1);
        assert!(rt.find(menu).is_none(), "{menu} came back");
    }
}

/// Tab stays in the sheet and the player bar, whatever is under them, and the
/// focus goes back to what opened the sheet.
#[test]
fn the_queue_sheet_keeps_the_keyboard_from_what_it_covers() {
    let _scope = HeadlessScopeGuard::enter();
    // The layers Tab stops in on its way round.
    let walk = |rt: &mut Runtime<State>| {
        let mut layers = std::collections::BTreeSet::new();
        rt.update(|_, tx| tx.focus("queue", true));
        rt.frame(0.);
        for stops in 0.. {
            assert!(stops < 200, "Tab never came round");
            press(rt, Key::Tab);
            let elements = rt.elements();
            let Some(e) = elements.iter().find(|e| e.focused) else {
                continue;
            };
            for layer in ["library-layer", "now-field", "queue-overlay", "player-bar"] {
                if e.path.split('/').any(|part| part == layer) {
                    layers.insert(layer);
                }
            }
            if e.key.as_deref() == Some("queue") {
                break;
            }
        }
        layers.into_iter().collect::<Vec<_>>()
    };
    for (page, under) in [
        ("still-library", "library-layer"),
        ("still-now-playing", "now-field"),
    ] {
        let mut state = super::start(page, true).unwrap();
        state.settings.queue_open = false;
        state.settings.nowplaying_side_open = false;
        let mut rt = super::reduced(state, (1039., 700.));
        assert_eq!(walk(&mut rt), [under, "player-bar"], "{page}");
        for close in ["Escape", "beside", "resize"] {
            rt.update(|_, tx| tx.focus("queue", true));
            rt.frame(0.);
            press(&mut rt, Key::Enter);
            assert!(rt.state.queue_sheet_open(), "{page}");
            if close == "Escape" {
                assert_eq!(walk(&mut rt), ["player-bar", "queue-overlay"], "{page}");
            }
            rt.update(|_, tx| tx.focus("queue-tab-related", true));
            rt.frame(0.);
            match close {
                "Escape" => press(&mut rt, Key::Escape),
                "beside" => rt.click("queue-beside"),
                _ => {
                    rt.set_viewport((1040., 700.), 1.);
                    rt.frame(1. / 60.);
                }
            }
            rt.frame(1. / 60.);
            assert!(!rt.state.queue_sheet_open(), "{page}, {close}");
            // Beside the page it stays open, and has the focus as before.
            let stays = close == "resize";
            assert_eq!(rt.state.queue_visible(), stays, "{page}, {close}");
            let focus = if stays { "queue-tab-related" } else { "queue" };
            assert_eq!(rt.presented_focus_key(), Some(focus), "{page}, {close}");
        }
        rt.click("queue");
        rt.frame(0.5);
        assert_eq!(walk(&mut rt), [under, "player-bar"], "{page}, wider");
    }
}

#[test]
fn leaving_room_releases_secure_focus_and_library_filters_its_own_rows() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = home();
    rt.state.settings.library_list_view = true;
    rt.focus_by_role("button", &rt.state.tr("Listen together"));
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.page, Page::Room);
    rt.click("room-code");
    assert!(rt.has_secure_focus());

    rt.click_by_role("button", &rt.state.tr("Library"));
    assert_eq!(rt.state.page, Page::Library);
    assert!(!rt.has_secure_focus());
    rt.frame(0.25);
    rt.click("library-playlists");
    // The pinned sidebar has its own unfiltered buttons with the same names.
    let card = |rt: &Runtime<State>, name: &str| {
        let start = rt.presented("page-content")?.0[0];
        let mut matches = rt
            .find_all_by_role("button", name)
            .into_iter()
            .filter(|e| e.rect[0] >= start);
        let hit = matches.next()?;
        assert!(
            matches.next().is_none(),
            "multiple Library cards for {name}"
        );
        Some(hit.rect)
    };
    wait(&mut rt, "library playlists", |rt| {
        card(rt, "Road trip").is_some()
    });
    let first = card(&rt, "Road trip").unwrap();
    let second = card(&rt, "Quiet hours").unwrap();
    assert!(
        first[3] > 0.
            && second[3] > 0.
            && (first[1] + first[3] <= second[1] || second[1] + second[3] <= first[1]),
        "Library list items overlapped: {first:?}, {second:?}"
    );
    shortcut(&mut rt, 'f');
    assert!(
        rt.find_by_role("textbox", &rt.state.tr("Find in playlists"))
            .is_ok()
    );
    for text in ["quiet", " ", "hours"] {
        press(&mut rt, Key::Text(text.into()));
    }
    assert_eq!(rt.presented_focus_key(), Some("browse-find"));
    assert!(card(&rt, "Quiet hours").is_some());
    assert!(card(&rt, "Road trip").is_none());

    press(&mut rt, Key::Escape);
    assert_eq!(rt.presented_focus_key(), Some("library-find"));
    assert!(card(&rt, "Road trip").is_some());
    assert_eq!(rt.state.page, Page::Library);

    rt.click_by_role("button", &rt.state.tr("Back"));
    assert_eq!(rt.state.page, Page::Room);
    assert!(rt.find("room-code").is_some());
}

#[test]
fn forwarded_search_leaves_immersive_lyrics_and_accepts_input() {
    let _scope = HeadlessScopeGuard::enter();
    let state = super::start("now-playing-lyrics-full", true).unwrap();
    let mut rt = super::mount(state, (1100., 760.));
    assert!(crate::lyrics::immersive(&rt.state));
    rt.state.focus_search = true;
    rt.frame(1. / 60.);
    assert!(!crate::lyrics::immersive(&rt.state));
    assert_eq!(rt.presented_focus_key(), Some("search"));
    press(&mut rt, Key::Text("josh".into()));
    wait(&mut rt, "completion after forwarded search", |rt| {
        rt.find_by_role("option", "josh woodward").is_ok()
    });
}

#[test]
fn a_suggestion_above_the_selection_bar_takes_the_click() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = super::start("long-playlist", true).unwrap();
    s.settings.queue_open = false;
    let mut rt = super::reduced(s, (1280., 900.));
    rt.click("playlist-pick-1");
    rt.set_viewport((1100., 575.), 1.);
    rt.frame(0.);
    shortcut(&mut rt, 'k');
    press(&mut rt, Key::Text("josh".into()));
    let last = "josh woodward invisible light";
    wait(&mut rt, "last suggestion", |rt| {
        rt.find_by_role("option", last).is_ok()
    });
    press(&mut rt, Key::Up);
    // Press the middle of what the two share: how much depends on the font.
    let button = rt.presented("picked-add").unwrap().0;
    let option = rt.find_by_role("option", last).unwrap().rect;
    let [x, y] = [0, 1].map(|side| {
        let from = button[side].max(option[side]);
        let to = (button[side] + button[side + 2]).min(option[side] + option[side + 2]);
        assert!(to - from > 8., "{button:?} and {option:?}");
        (from + to) * 0.5
    });
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.);
    assert_eq!(browse::query(&rt.state), Some(last));
}

#[test]
fn editing_or_refocusing_a_scrolled_search_brings_the_query_back_into_view() {
    let _scope = HeadlessScopeGuard::enter();
    let s = super::start("still-home", true).unwrap();
    let mut rt = super::reduced(s, (480., 419.));
    shortcut(&mut rt, 'k');
    press(&mut rt, Key::Text("josh".into()));
    wait(&mut rt, "completion", |rt| {
        rt.find_by_role("option", "josh woodward").is_ok()
    });
    let list = |rt: &Runtime<State>| {
        rt.find_by_role("listbox", "Search suggestions")
            .unwrap()
            .rect
    };
    let mark = |rt: &Runtime<State>| rt.presented("search-selection").unwrap().0;
    let mut check = |reset: fn(&mut Runtime<State>)| {
        press(&mut rt, Key::Up);
        let [_, top, _, h] = list(&rt);
        assert!(mark(&rt)[1] > top + h / 2.);
        reset(&mut rt);
        rt.settle_all();
        let query = rt.find_by_role("option", "Search for “josh”").unwrap();
        assert_eq!(mark(&rt), query.rect);
        assert_eq!(query.rect[1], list(&rt)[1]);
        assert_eq!(query.visible, query.rect);
    };
    check(|rt| press(rt, Key::Text(" ".into())));
    check(|rt| shortcut(rt, 'k'));
    assert_eq!(rt.presented_focus_key(), Some("search"));
    press(&mut rt, Key::Enter);
    assert_eq!(browse::query(&rt.state), Some("josh"));
}

#[test]
fn keyboard_search_accepts_a_completion_and_releases_focus() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = home();
    shortcut(&mut rt, 'k');
    assert_eq!(rt.presented_focus_key(), Some("search"));
    let counted = |rt: &mut Runtime<State>| {
        let lines = rt.take_announcements().into_iter().map(|(line, _)| line);
        lines
            .filter(|line| line.contains("suggestion"))
            .collect::<Vec<_>>()
    };
    for letter in ["j", "o", "s", "h"] {
        press(&mut rt, Key::Text(letter.into()));
    }
    assert!(counted(&mut rt).is_empty());
    // It is there for fewer letters too, and those are not counted.
    wait(&mut rt, "artist completion", |rt| {
        crate::search::answered(&rt.state) && rt.find_by_role("option", "josh woodward").is_ok()
    });
    // Once the typing rests, and only once.
    let mut lines = counted(&mut rt);
    for _ in 0..3 {
        rt.frame(1.);
        lines.extend(counted(&mut rt));
    }
    let mut options = rt
        .elements()
        .into_iter()
        .filter(|e| e.role == "option" && !e.exiting)
        .collect::<Vec<_>>();
    options.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]));
    assert_eq!(options[0].label.as_deref(), Some("Search for “josh”"));
    assert_eq!(options[1].label.as_deref(), Some("Josh Woodward, Artist"));
    assert_eq!(lines, [format!("{} suggestions", options.len() - 1)]);
    // What a screen reader is told is chosen, while the field keeps the focus.
    let told = |rt: &Runtime<State>| {
        let tree = rt.accessibility_tree();
        let field = tree
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some("search"));
        let chosen = field.unwrap().1.active_descendant()?;
        let row = tree.nodes.iter().find(|(id, _)| *id == chosen);
        row.unwrap().1.author_id().map(str::to_owned)
    };
    assert_eq!(told(&rt), None);
    for (i, option) in options.into_iter().enumerate() {
        if i > 0 {
            press(&mut rt, Key::Down);
        }
        let tree = rt.accessibility_tree();
        let selected = tree
            .nodes
            .iter()
            .filter_map(|(_, node)| {
                let id = node.author_id()?;
                (id.starts_with("suggestion-") && node.is_selected() == Some(true)).then_some(id)
            })
            .collect::<Vec<_>>();
        assert_eq!(selected, [option.key.as_deref().unwrap()]);
        if i > 0 {
            assert_eq!(told(&rt), option.key);
        }
        assert_eq!(rt.presented_focus_key(), Some("search"));
        if option.label.as_deref() == Some("josh woodward") {
            break;
        }
    }
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.page, Page::Search);
    assert_eq!(browse::query(&rt.state), Some("josh woodward"));
    assert!(!rt.has_focus());
    assert!(rt.find_all_by_role("option", "josh woodward").is_empty());
    let result = format!(
        "{} · California Lullabye · Josh Woodward",
        rt.state.tr("Play")
    );
    wait(&mut rt, "search results", |rt| {
        rt.find_by_role("button", &result).is_ok()
    });
    rt.click_by_role("button", &result);
    wait(&mut rt, "radio from a single song", |rt| {
        rt.state
            .player
            .as_ref()
            .is_some_and(|p| p.radio && p.audible)
    });
    rt.click("bar-cover");
    assert_eq!(rt.state.page, Page::NowPlaying);
    // On its way out it is still drawn, and takes nothing.
    let elements = rt.elements();
    let library = elements.iter().find(|e| e.key.as_deref() == Some("search"));
    assert!(library.unwrap().inert);
    shortcut(&mut rt, 'k');
    assert_eq!(rt.presented_focus_key(), Some("search"));
    assert!(rt.find("bar-current").is_some());
}

/// The search field is short there. What it suggests has to be readable.
#[test]
fn suggestions_have_room_in_the_smallest_window() {
    let _scope = HeadlessScopeGuard::enter();
    let state = super::start("home", true).unwrap();
    let mut rt = super::mount(state, (480., 600.));
    shortcut(&mut rt, 'k');
    press(&mut rt, Key::Text("josh".into()));
    let label = rt.state.tr("Search suggestions");
    wait(&mut rt, "completion", |rt| {
        rt.find_by_role("listbox", &label).is_ok()
    });
    rt.frame(1.);
    let [x, _, w, _] = rt.find_by_role("listbox", &label).unwrap().rect;
    assert!(w >= 320. && x >= 0. && x + w <= 480., "from {x}, {w} wide");
}

/// Settings and the account are there, above the player.
fn footer_in_view(rt: &Runtime<State>) {
    let (_, settings_y) = rt.find("settings").expect("visible Settings");
    let (_, account_y) = rt.find("account").expect("visible account");
    let (_, player_y) = rt.find("play").unwrap_or((0., 600. / rt.zoom()));
    assert!(
        settings_y <= account_y && account_y < player_y,
        "footer {settings_y}, {account_y}, bar {player_y}"
    );
}

/// A narrow window has no icons at its side. The button opens the whole
/// sidebar over the page, down to its last entry at the largest zoom.
#[test]
fn a_narrow_window_has_a_menu_for_a_sidebar() {
    let _scope = HeadlessScopeGuard::enter();
    for (width, zoom) in [(480., 100), (799., 100), (720., 150)] {
        let mut state = super::start("home", true).unwrap();
        state.settings.zoom = zoom;
        let mut rt = super::mount(state, (width, 600.));
        let page = |rt: &Runtime<State>| rt.presented("page-content").unwrap().0;
        let all = page(&rt);
        assert_eq!((all[0], all[2]), (0., width * 100. / f32::from(zoom)));
        assert!(rt.find("settings").is_none(), "a sidebar at {width}");
        rt.click("sidebar");
        for _ in 0..32 {
            rt.frame(1. / 60.);
        }
        assert_eq!(rt.presented("sidebar-panel").unwrap().0[2], 232.);
        assert_eq!(page(&rt), all, "the menu pushed the page at {width}");
        footer_in_view(&rt);
        rt.click("settings");
        for _ in 0..32 {
            rt.frame(1. / 60.);
        }
        assert_eq!(rt.state.page, Page::Settings);
        assert!(rt.find("settings").is_none(), "the menu stayed at {width}");
        assert_eq!((page(&rt)[0], page(&rt)[2]), (all[0], all[2]));
    }
}

#[test]
fn the_sidebar_folds_in_place_but_a_forced_rail_opens_a_temporary_drawer() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = home();
    let edge = |rt: &Runtime<State>| rt.presented("sidebar-panel").unwrap().0[2];
    let full = edge(&rt);
    assert_eq!(full, 232.);
    shortcut(&mut rt, 'b');
    assert!(rt.state.settings.sidebar_collapsed);
    rt.frame(0.01);
    let first = full - edge(&rt);
    assert!(first < 12., "the edge jumped off by {first}");
    rt.frame(0.1);
    let mid = edge(&rt);
    assert!((72. ..full).contains(&mid), "fold in progress at {mid}");
    // Runtime::click settles running animations before sending the click.
    // Send raw events at this exact time to exercise an actual reversal.
    let (x, y) = rt.find("sidebar").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.);
    assert!(!rt.state.settings.sidebar_collapsed);
    assert!(
        (edge(&rt) - mid).abs() < 1.,
        "reversal jumped from {mid} to {}",
        edge(&rt)
    );
    for _ in 0..32 {
        rt.frame(1. / 60.);
    }
    assert_eq!(edge(&rt), full);
    let initial = rt.presented("search").unwrap().0;
    shortcut(&mut rt, 'b');
    for _ in 0..32 {
        rt.frame(1. / 60.);
        let field = rt.presented("search").unwrap().0;
        assert_eq!(field[2], initial[2], "manual fold changed the search width");
    }
    drop(rt);

    let state = super::start("home", true).unwrap();
    let mut rt = super::mount(state, (860., 600.));
    footer_in_view(&rt);
    shortcut(&mut rt, 'b');
    for _ in 0..32 {
        rt.frame(1. / 60.);
    }
    assert!(rt.state.sidebar.open);
    assert!(!rt.state.settings.sidebar_collapsed);
    assert_eq!(edge(&rt), full);
    // By keyboard it travels in both directions, and all the way.
    let slide = |rt: &mut Runtime<State>| -> Vec<_> {
        (0..32)
            .map(|_| {
                rt.frame(1. / 60.);
                rt.presented("sidebar-panel").unwrap().0[2]
            })
            .collect()
    };
    press(&mut rt, Key::Escape);
    let out = slide(&mut rt);
    shortcut(&mut rt, 'b');
    let back = slide(&mut rt);
    for (way, opening) in [(&out, false), (&back, true)] {
        let steps = way.windows(2).filter(|w| w[0] != w[1]).count();
        assert!(steps > 10, "the drawer snapped: {way:?}");
        assert!(way.is_sorted_by(|a, b| if opening { a <= b } else { a >= b }));
    }
    assert_eq!(out.last(), Some(&72.));
    assert_eq!(back.last(), Some(&full));
    // Beside it.
    rt.pointer_down(700., 350.);
    rt.pointer_up(700., 350.);
    slide(&mut rt);
    assert!(!rt.state.sidebar.open);
    assert_eq!(edge(&rt), 72.);
    rt.set_system_reduced_motion(true);
    rt.frame(0.);
    rt.click("sidebar");
    rt.frame(0.);
    assert_eq!(edge(&rt), full);
    rt.click("settings");
    rt.frame(0.);
    assert_eq!(rt.state.page, Page::Settings);
    assert!(!rt.state.sidebar.open);
    // Its sections stand there instead.
    assert!(rt.find("home").is_none() && rt.find("preferences-tab-0").is_some());
}
