#[cfg(feature = "probe")]
use super::marks::Holds;
use super::*;
use featherplay_core::model::{LikeStatus, Track, VideoType};
use featherplay_ytm::EntryId;

#[cfg(feature = "probe")]
fn refresh_picker(rt: &mut rune::Runtime<State>, rows: impl IntoIterator<Item = usize>) {
    rt.update(|s, _| {
        let rows = rows
            .into_iter()
            .map(|i| summary(&format!("PL{i}"), true))
            .collect();
        destinations_read(
            s,
            s.playlists.revision,
            std::time::Instant::now(),
            Ok(LibraryRead::complete(rows)),
        );
    });
    rt.frame(0.);
}

#[cfg(feature = "probe")]
fn fail_picker(rt: &mut rune::Runtime<State>, error: featherplay_ytm::ApiError) {
    rt.update(|s, _| {
        destinations_read(
            s,
            s.playlists.revision,
            std::time::Instant::now(),
            Err(error),
        )
    });
}

#[cfg(feature = "probe")]
fn tap(rt: &mut rune::Runtime<State>, (x, y): (f32, f32)) {
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.);
}

#[cfg(feature = "probe")]
#[test]
fn the_ownership_read_names_the_playlist_before_deleting() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("playlist", true).unwrap();
    browse::tests::page_sample(&mut s, "linked");
    let mut row = browse::playlist(&s).unwrap().summary.clone();
    row.owned = true;
    s.browse.renamed(&row.id, "Before", &row.title);
    s.home.playlist_answers(std::iter::once(&row));
    row.title = "Renamed on phone".into();
    let service = s.transport.catalog.fixtures().unwrap();
    service.answer_playlist_head(Ok(row.clone()));
    let mut rt = browse::tests::still(s, (1100., 760.));
    rt.click("playlist-tools");
    rt.click("playlist-delete");
    rt.frame(0.);
    assert!(rt.find_by_role("dialog", "Delete “Quiet hours”?").is_ok());
    assert_eq!(service.reads("playlist_head"), 0);
    rt.click("playlist-delete-confirm");
    rt.frame(0.);
    browse::tests::wait_for(&mut rt, "first check", |rt| !editing(&rt.state, &row.id.0));
    assert_eq!(service.reads("playlist_head"), 1);
    assert!(!rt.state.browse.saves.gone(&row.id.0));
    assert!(
        rt.find_by_role("dialog", "Delete “Renamed on phone”?")
            .is_ok()
    );
    assert_eq!(rt.presented_focus_key(), Some("playlist-keep"));
    rt.click("playlist-delete-confirm");
    assert!(!editing(&rt.state, &row.id.0), "the same double click");
    rt.frame(0.6);
    rt.click("playlist-delete-confirm");
    probe_wait(&mut rt, |s| !editing(s, &row.id.0));
    assert_eq!(service.reads("playlist_head"), 2);
    assert!(rt.state.browse.saves.gone(&row.id.0));
}

#[cfg(feature = "probe")]
#[test]
fn a_delete_check_ends_with_the_question_or_the_login() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for end in ["keep", "escape", "login"] {
        let mut s = crate::probe::start("playlist", true).unwrap();
        let row = browse::playlist(&s).unwrap().summary.clone();
        let service = s.transport.catalog.fixtures().unwrap();
        sidebar_edit(&mut s, &row.id.0, true);
        let reply = s.hold_reply(|s| {
            let target = EditTarget {
                id: row.id.clone(),
                title: row.title,
            };
            dialog::check(s, s.source(), target, dialog::Change::Delete);
        });
        let mut rt = browse::tests::still(s, (1100., 760.));
        assert!(rt.find_by_role("button", "Checking…").unwrap().disabled);
        assert!(editing(&rt.state, &row.id.0));
        rt.click("playlist-delete-confirm");
        assert_eq!(service.reads("playlist_head"), 1);
        match end {
            "login" => rt.state.event(UiEvent::Account { signed_in: true }),
            "escape" => crate::probe::press(&mut rt, Key::Escape),
            _ => rt.click("playlist-keep"),
        }
        assert!(!dialog_open(&rt.state));
        assert!(!editing(&rt.state, &row.id.0));
        if end == "login" {
            reply(&mut rt.state);
        } else {
            rt.click("playlist-tools");
            rt.frame(0.);
            assert!(rt.find("playlist-rename").is_some());
            assert!(rt.find("playlist-delete").is_some());
            rt.click("playlist-rename");
            rt.state.playlists.draft = TextEdit::new("After");
            let next = rt.state.hold_reply(dialog::submit);
            reply(&mut rt.state);
            assert!(editing(&rt.state, &row.id.0));
            next(&mut rt.state);
            probe_wait(&mut rt, |s| owned(s, &row.id.0) == Some("After"));
        }
        assert!(!editing(&rt.state, &row.id.0));
        assert!(!rt.state.browse.saves.gone(&row.id.0));
    }
}

#[cfg(feature = "probe")]
#[test]
fn retrying_an_unknown_delete_permission_still_needs_a_confirmation() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("playlist", true).unwrap();
    let row = browse::playlist(&s).unwrap().summary.clone();
    let service = s.transport.catalog.fixtures().unwrap();
    service.answer_playlist_head(Err(featherplay_ytm::ApiError::Parse(
        "missing command".into(),
    )));
    sidebar_edit(&mut s, &row.id.0, true);
    let mut rt = browse::tests::still(s, (1100., 760.));
    rt.click("playlist-delete-confirm");
    browse::tests::wait_for(&mut rt, "try again", |rt| rt.find("notice-act").is_some());
    assert!(
        rt.state
            .said()
            .unwrap()
            .contains("Couldn't delete the playlist.")
    );
    service.answer_playlist_head(Ok(row.clone()));
    rt.click("notice-act");
    rt.frame(0.);
    assert!(rt.find("playlist-delete-confirm").is_some());
    assert_eq!(service.reads("playlist_head"), 1);
    assert!(!rt.state.browse.saves.gone(&row.id.0));
    rt.click("playlist-delete-confirm");
    probe_wait(&mut rt, |s| s.browse.saves.gone(&row.id.0));
    assert_eq!(service.reads("playlist_head"), 2);
}

#[cfg(feature = "probe")]
#[test]
fn a_library_change_reaches_the_open_delete_question() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("playlist", true).unwrap();
    let mut row = browse::playlist(&s).unwrap().summary.clone();
    let service = s.transport.catalog.fixtures().unwrap();
    let mut rt = browse::tests::still(s, (1100., 760.));
    rt.click("playlist-tools");
    rt.frame(0.);
    rt.click("playlist-delete");
    rt.frame(0.);
    row.title = "New name".into();
    for owned in [true, false] {
        row.owned = owned;
        service.answer_playlist_head(Ok(row.clone()));
        rt.update(|s, _| {
            crate::home::library(
                &mut s.home,
                &[featherplay_ytm::HomeItem::Playlist(row.clone())],
                featherplay_store::LibraryList::Playlists,
            )
        });
        rt.frame(0.6);
        rt.click("playlist-delete-confirm");
        rt.frame(0.);
        browse::tests::wait_for(&mut rt, "ownership check", |rt| {
            !editing(&rt.state, &row.id.0)
        });
        assert_eq!(
            rt.find_by_role("dialog", "Delete “New name”?").is_ok(),
            owned
        );
    }
    assert!(!rt.state.browse.saves.gone(&row.id.0));
}

#[cfg(feature = "probe")]
#[test]
fn rename_asks_again_for_a_new_name_and_stops_for_a_missing_playlist() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("playlist", true).unwrap();
    let mut row = browse::playlist(&s).unwrap().summary.clone();
    sidebar_edit(&mut s, bare_playlist_id(&row.id.0), false);
    row.title = "Phone".into();
    row.owned = true;
    let service = s.transport.catalog.fixtures().unwrap();
    for answer in [&[row.clone()][..], &[][..]] {
        assert!(dialog_open(&s));
        s.playlists.draft = TextEdit::new("Laptop");
        s.home.playlist_answers(answer.iter());
        let head = answer
            .first()
            .cloned()
            .ok_or(featherplay_ytm::ApiError::NotFound);
        service.answer_playlist_head(head);
        dialog::submit(&mut s);
        crate::probe::wait(&mut s, |s| Ok(!editing(s, &row.id.0))).unwrap();
        if !answer.is_empty() {
            assert_eq!(s.playlists.draft.text.trim(), "Phone");
        } else {
            assert!(s.said().unwrap().contains("Couldn't rename it to “Laptop”"));
        }
    }
    assert!(!dialog_open(&s));
}

#[cfg(feature = "probe")]
#[test]
fn a_late_rename_question_leaves_the_next_draft_alone() {
    let mut s = crate::probe::start("playlist", true).unwrap();
    let mut row = browse::playlist(&s).unwrap().summary.clone();
    let source = s.source();
    sidebar_edit(&mut s, &row.id.0, false);
    s.playlists.draft = TextEdit::new("Laptop");
    row.title = "Phone".into();
    let service = s.transport.catalog.fixtures().unwrap();
    service.answer_playlist_head(Ok(row.clone()));
    let reply = s.hold_reply(dialog::submit);
    show(&mut s, source, Mode::Create(vec![]), "Still typing");
    reply(&mut s);
    assert_eq!(s.playlists.draft.text.trim(), "Still typing");
    assert_eq!(s.home.sidebar_playlist(&row.id.0), Some(("Phone", true)));
    assert!(s.said().unwrap().contains("Phone"));
}

#[cfg(feature = "probe")]
#[test]
fn the_cached_picker_skips_an_overlapping_page() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("playlist", true).unwrap();
    let rows = ["PL0", "PL1", "VLPL1", "PL2"]
        .map(|id| featherplay_ytm::HomeItem::Playlist(summary(id, true)));
    crate::home::library(
        &mut s.home,
        &rows,
        featherplay_store::LibraryList::Playlists,
    );
    let song = browse::playlist(&s).unwrap().tracks[0].clone();
    drop(s.hold_reply(|s| add(s, s.source(), vec![song])));
    let mut rt = browse::tests::still(s, (1100., 760.));
    crate::probe::press(&mut rt, Key::Home);
    for _ in 0..4 {
        crate::probe::press(&mut rt, Key::Down);
    }
    assert_eq!(rt.presented_focus_key(), Some("destination:PL2"));
}

#[cfg(feature = "probe")]
#[test]
fn refresh_at_eighty_percent_keeps_the_target() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, _) = adding(&["song"]);
    rt.update(|s, _| s.settings.zoom = 80);
    rt.set_viewport((1400., 1000.), 1.);
    rt.frame(0.);
    rt.settle_all();
    rt.frame(0.5);
    let (x, y) = rt.find("destination:PL1").unwrap();
    rt.pointer_move(x, y);
    rt.frame(0.02);
    refresh_picker(&mut rt, 1..3);
    assert_eq!(rt.find("destination:PL1"), Some((x, y)));
    tap(&mut rt, (x, y));
    probe_wait(&mut rt, |s| s.said().is_some());
    assert_eq!(written(&rt.state, "PL1"), ["song"]);
}

#[cfg(feature = "probe")]
#[test]
fn drifting_after_press_cannot_choose_another_playlist() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, _) = adding(&["song"]);
    let (x, y) = rt.find("destination:PL1").unwrap();
    rt.pointer_move(x, y);
    rt.frame(0.02);
    refresh_picker(&mut rt, 1..3);
    rt.frame(0.02);
    rt.pointer_down(x, y);
    rt.pointer_move(x + 1., y);
    rt.frame(0.01);
    rt.pointer_up(x + 1., y);
    rt.frame(0.);
    if !dialog_open(&rt.state) {
        probe_wait(&mut rt, |s| s.said().is_some());
    }
    assert!(written(&rt.state, "PL2").is_empty());
}

#[cfg(feature = "probe")]
#[test]
fn refreshing_at_the_wheel_limit_keeps_the_target() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, _) = adding(&["song"]);
    refresh_picker(&mut rt, 0..50);
    rt.settle_all();
    let (x, y) = rt.find("destination:PL1").unwrap();
    rt.pointer_move(x, y);
    rt.frame(0.);
    rt.wheel(x, y, 104.);
    refresh_picker(&mut rt, 1..50);
    assert_eq!(rt.find("destination:PL1"), Some((x, y)));
    tap(&mut rt, (x, y));
    probe_wait(&mut rt, |s| s.said().is_some());
    assert_eq!(written(&rt.state, "PL1"), ["song"]);
}

#[cfg(feature = "probe")]
#[test]
fn losing_another_row_does_not_cancel_a_held_press() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, _) = adding(&["song"]);
    let (x, y) = rt.find("destination:PL0").unwrap();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.);
    refresh_picker(&mut rt, 0..2);
    assert_eq!(rt.find("destination:PL0"), Some((x, y)));
    rt.pointer_up(x, y);
    rt.frame(0.);
    assert!(!dialog_open(&rt.state));
    probe_wait(&mut rt, |s| s.said().is_some());
    assert_eq!(written(&rt.state, "PL0"), ["song"]);
}

#[cfg(feature = "probe")]
#[test]
fn a_touch_at_the_mouse_position_selects_the_same_playlist() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, _) = adding(&["song"]);
    let (x, y) = rt.find("destination:PL1").unwrap();
    rt.pointer_move(x, y);
    rt.frame(0.);
    refresh_picker(&mut rt, 1..3);
    rt.touch(1, rune::TouchPhase::Started, x, y, rt.clock());
    rt.touch(1, rune::TouchPhase::Ended, x, y, rt.clock() + 0.05);
    rt.frame(0.);
    assert!(!dialog_open(&rt.state));
    probe_wait(&mut rt, |s| s.said().is_some());
    assert_eq!(written(&rt.state, "PL1"), ["song"]);
}

#[cfg(feature = "probe")]
#[test]
fn no_playlist_takes_the_place_of_sign_in_or_retry() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for reduced in [true, false] {
        let (mut rt, _) = adding(&["song"]);
        rt.set_system_reduced_motion(reduced);
        fail_picker(&mut rt, featherplay_ytm::ApiError::AuthExpired);
        rt.frame(0.);
        rt.settle_all();
        rt.frame(0.);
        let point = rt.find("playlist-help").unwrap();
        rt.update(|s, _| drop(s.hold_reply(read_destinations)));
        rt.frame(0.);
        assert_eq!(rt.find("playlist-help"), Some(point));
        let retry = rt.find("playlist-retry").unwrap();
        rt.pointer_move(point.0, point.1);
        refresh_picker(&mut rt, 0..50);
        for at in [point, retry] {
            rt.frame(0.02);
            tap(&mut rt, at);
            assert!(dialog_open(&rt.state));
            let [_, top, _, h] = rt.presented("playlist-destinations").unwrap().0;
            assert!(at.1 >= top + h);
        }
        crate::probe::press(&mut rt, Key::End);
        rt.settle_all();
        assert_eq!(rt.presented_focus_key(), Some("destination:PL49"));
    }
}

#[cfg(feature = "probe")]
#[test]
fn enter_follows_the_focused_playlist_when_an_earlier_row_disappears() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for removed in [0, 1] {
        let (mut rt, _) = adding(&["song"]);
        crate::probe::press(&mut rt, Key::End);
        crate::probe::press(&mut rt, Key::Up);
        assert!(rt.find_by_role("button", "PL1").unwrap().focused);
        let gone = format!("destination:PL{removed}");
        let at = rt.presented(&gone).unwrap().0;
        refresh_picker(&mut rt, (0..3).filter(|&i| i != removed));
        let (place, opacity) = rt.presented(&gone).unwrap();
        assert_eq!(at, place);
        assert!(opacity <= 0.5);
        assert!(
            rt.find_by_role("button", &format!("PL{removed}"))
                .unwrap()
                .disabled
        );
        if removed == 0 {
            assert!(rt.find_by_role("button", "PL1").unwrap().focused);
            crate::probe::press(&mut rt, Key::Enter);
            probe_wait(&mut rt, |s| s.said().is_some());
            assert_eq!(written(&rt.state, "PL1"), ["song"]);
        } else {
            assert_eq!(rt.presented_focus_key(), Some("actions-panel"));
            crate::probe::press(&mut rt, Key::Enter);
            assert!(
                rt.find("playlist-destinations").is_some(),
                "{:?}",
                rt.presented_focus_key()
            );
            assert!(written(&rt.state, "PL2").is_empty());
            crate::probe::press(&mut rt, Key::Home);
            for _ in 0..3 {
                crate::probe::press(&mut rt, Key::Down);
            }
            assert_eq!(rt.presented_focus_key(), Some("destination:PL2"));
            rt.update(|s, _| {
                let d = s.playlists.dialog.take().unwrap();
                drop(s.hold_reply(|s| show(s, d.source, d.mode, "")));
            });
            rt.frame(0.);
            assert!(rt.presented(&gone).is_none());
            assert!(rt.presented("destination:PL2").is_some());
        }
    }
}

#[cfg(feature = "probe")]
#[test]
fn scrolling_the_picker_by_hand_allows_an_immediate_click() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, _) = adding(&["song"]);
    refresh_picker(&mut rt, 0..100);
    let point = rt.find("destination:PL1").unwrap();
    rt.pointer_move(point.0, point.1);
    rt.frame(0.);
    rt.wheel(point.0, point.1, -104.);
    rt.frame(0.);
    assert_eq!(rt.find("destination:PL3"), Some(point));
    tap(&mut rt, point);
    probe_wait(&mut rt, |s| s.said().is_some());
    assert_eq!(written(&rt.state, "PL3"), ["song"]);
}

#[cfg(feature = "probe")]
#[test]
fn resizing_around_the_same_playlist_keeps_the_press() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, _) = adding(&["song"]);
    let point = rt.find("destination:PL1").unwrap();
    rt.pointer_move(point.0, point.1);
    rt.frame(0.5);
    rt.set_viewport((1100., 750.), 1.);
    rt.frame(0.);
    let [_, y, _, h] = rt.presented("destination:PL1").unwrap().0;
    assert!((y..y + h).contains(&point.1));
    tap(&mut rt, point);
    assert!(!dialog_open(&rt.state));
    probe_wait(&mut rt, |s| s.said().is_some());
    assert_eq!(written(&rt.state, "PL1"), ["song"]);
}

#[cfg(feature = "probe")]
#[test]
fn a_retry_after_wheeling_keeps_the_playlist_under_the_pointer() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = opening_picker(50);
    rt.frame(0.);
    rt.settle_all();
    let at = rt.find("destination:PL1").unwrap();
    rt.pointer_move(at.0, at.1);
    rt.frame(0.);
    rt.wheel(at.0, at.1, -208.);
    rt.frame(0.);
    assert_eq!(rt.find("destination:PL5"), Some(at));
    let before = rt.presented("playlist-destinations").unwrap().0;
    fail_picker(&mut rt, featherplay_ytm::ApiError::ConsentRequired);
    rt.frame(0.);
    assert_eq!(rt.presented("playlist-destinations").unwrap().0, before);
    tap(&mut rt, at);
    probe_wait(&mut rt, |s| s.said().is_some());
    assert!(written(&rt.state, "PL1").is_empty());
    assert_eq!(written(&rt.state, "PL5").len(), 1);
}

#[cfg(feature = "probe")]
#[test]
fn the_first_retry_strip_keeps_the_focused_playlist_visible() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = opening_picker(50);
    rt.frame(0.);
    crate::probe::press(&mut rt, Key::End);
    rt.settle_all();
    let last = "destination:PL49";
    assert_eq!(rt.presented_focus_key(), Some(last));
    fail_picker(&mut rt, featherplay_ytm::ApiError::ConsentRequired);
    rt.frame(0.);
    assert!(rt.find("playlist-retry").is_some());
    focused_in_picker(&rt, last);
}

#[cfg(feature = "probe")]
#[test]
fn the_playlist_picker_keeps_short_names_readable_after_zooming_in() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-playlist", true).unwrap();
    assert!(featherplay_core::i18n::select("pt-BR"));
    preview(&mut s, "add", "24").unwrap();
    preview(&mut s, "marks", "long").unwrap();
    let page = s
        .playlists
        .dialog
        .as_ref()
        .unwrap()
        .library
        .as_ref()
        .unwrap();
    let name = page.rows[0].title.clone();
    let mut rt = crate::probe::reduced(s, (480., 600.));
    for zoom in [100, 150, 100] {
        rt.update(move |s, _| s.settings.zoom = zoom);
        rt.step_headless(0.1);
        let title = rt
            .elements()
            .into_iter()
            .find(|e| e.path.contains("playlist-destinations") && e.text.as_deref() == Some(&name))
            .unwrap();
        assert!(!title.text_cut, "{name} at {zoom}% in {:?}", title.rect);
    }
}

#[cfg(feature = "probe")]
#[test]
fn shrinking_the_picker_keeps_the_focused_playlist_in_view() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, _) = adding(&["song"]);
    refresh_picker(&mut rt, 0..100);
    crate::probe::press(&mut rt, Key::End);
    rt.settle_all();
    rt.set_viewport((480., 400.), 1.);
    rt.frame(0.);
    rt.settle_all();
    focused_in_picker(&rt, "destination:PL99");
}

#[cfg(feature = "probe")]
fn focused_in_picker(rt: &rune::Runtime<State>, last: &str) {
    assert_eq!(rt.presented_focus_key(), Some(last));
    let [_, top, _, high] = rt.presented("playlist-destinations").unwrap().0;
    let [_, y, _, h] = rt.presented(last).unwrap().0;
    assert!(
        y >= top && y + h <= top + high,
        "{y} + {h} in {top} + {high}"
    );
}

#[cfg(feature = "probe")]
#[test]
fn consent_arriving_before_a_press_keeps_the_playlist_under_the_pointer() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, _) = adding(&["song"]);
    rt.settle_all();
    rt.frame(0.);
    let key = "destination:PL1";
    let before = rt.presented(key).unwrap().0;
    let (x, y) = rt.find(key).unwrap();
    rt.pointer_move(x, y);
    fail_picker(&mut rt, featherplay_ytm::ApiError::ConsentRequired);
    rt.settle_all();
    rt.frame(0.);
    let after = rt.presented(key).unwrap().0;
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.);
    probe_wait(&mut rt, |s| s.said().is_some());
    assert!(
        written(&rt.state, "PL2").is_empty(),
        "{before:?} to {after:?}"
    );
    assert_eq!(written(&rt.state, "PL1"), ["song"]);
    assert_eq!(before, after);
}

#[cfg(feature = "probe")]
fn cache_picker(s: &mut State, cached: usize) {
    let cards: Vec<_> = (0..cached)
        .map(|i| featherplay_ytm::HomeItem::Playlist(summary(&format!("PL{i}"), true)))
        .collect();
    s.home
        .playlist_cards(&cards, true, Some(std::time::Instant::now()));
}

#[cfg(feature = "probe")]
fn opening_picker(cached: usize) -> rune::Runtime<State> {
    let mut s = crate::probe::start("playlist", true).unwrap();
    cache_picker(&mut s, cached);
    let song = s.browse_visible_song(0).unwrap().clone();
    let mut rt = browse::tests::still(s, (1100., 760.));
    rt.update(|s, _| drop(s.hold_reply(|s| add(s, s.source(), vec![song]))));
    rt
}

#[cfg(feature = "probe")]
#[test]
fn the_picker_opens_in_the_same_place_for_fast_and_slow_replies() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (cached, fresh) in [(9, 3), (3, 9), (0, 9)] {
        let top = |early: bool| {
            let mut rt = opening_picker(cached);
            if !early {
                rt.frame(0.);
            }
            refresh_picker(&mut rt, 0..fresh);
            (
                rt.presented("actions-panel").unwrap().0[1],
                rt.presented("playlist-destinations").unwrap().0,
            )
        };
        assert_eq!(top(false), top(true), "{cached} to {fresh} playlists");
    }
}

#[cfg(feature = "probe")]
#[test]
fn the_picker_grows_below_new_playlist_and_scrolls_to_the_last_choices() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (size, reduced) in [
        ((1100., 760.), false),
        ((480., 400.), false),
        ((480., 400.), true),
    ] {
        let mut s = crate::probe::start("playlist", true).unwrap();
        // The library's own answer knows none of the playlists made up here.
        crate::probe::wait(&mut s, |s| Ok(crate::home::settled(s))).unwrap();
        s.settings.language = "pt-BR".into();
        crate::i18n::Language::new(&s.settings);
        let song = s.browse_visible_song(0).unwrap().clone();
        let mut rt = crate::shell::app(s).headless_runtime(size, rune::Env::new(true, 1.));
        rt.set_system_reduced_motion(reduced);
        rt.update(|s, _| {
            add(s, s.source(), vec![song]);
            s.playlists.revision += 1;
            s.playlists.dialog.as_mut().unwrap().library = None;
        });
        rt.frame(0.);
        rt.settle_all();
        rt.frame(0.);
        let revision = rt.state.playlists.revision;
        let new = rt.presented("destination-new").unwrap().0;
        for count in [3, 100] {
            rt.update(|s, _| {
                let rows = (0..count)
                    .map(|i| summary(&format!("PL{i}"), true))
                    .collect();
                let mut read = LibraryRead::partial(rows);
                read.error = Some(featherplay_ytm::ApiError::AuthExpired);
                destinations_read(s, revision, std::time::Instant::now(), Ok(read));
            });
            for _ in 0..15 {
                rt.frame(0.02);
                assert_eq!(rt.presented("destination-new").unwrap().0, new);
            }
        }
        let last = "destination:PL99";
        for (key, focus) in [
            (Key::End, "playlist-help"),
            (Key::Up, "playlist-retry"),
            (Key::Up, last),
            (Key::Tab, "playlist-retry"),
            (Key::Down, "playlist-help"),
        ] {
            crate::probe::press(&mut rt, key);
            rt.settle_all();
            rt.frame(0.);
            assert_eq!(rt.presented_focus_key(), Some(focus));
            let bounds = if focus == last {
                "playlist-destinations"
            } else {
                "actions-panel"
            };
            let [_, top, _, high] = rt.presented(bounds).unwrap().0;
            let [_, y, _, h] = rt.presented(focus).unwrap().0;
            assert!(
                y >= top && y + h <= top + high,
                "{focus} at {y} + {h} in {top} + {high}"
            );
        }
    }
}

#[cfg(feature = "probe")]
#[test]
fn the_zoomed_picker_keeps_both_recovery_buttons_on_screen() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-playlist", true).unwrap();
    assert!(featherplay_core::i18n::select("pt-BR"));
    s.settings.zoom = 150;
    preview(&mut s, "add", "24").unwrap();
    let mut rt = crate::probe::reduced(s, (480., 600.));
    crate::probe::press(&mut rt, Key::End);
    rt.settle_all();
    let last = rt.presented_focus_key().unwrap().to_owned();
    assert!(last.starts_with("destination:"));
    focused_in_picker(&rt, &last);
    let before = rt.presented("playlist-destinations").unwrap().0;
    fail_picker(&mut rt, featherplay_ytm::ApiError::ConsentRequired);
    rt.step_headless(0.1);
    assert_eq!(rt.presented("playlist-destinations").unwrap().0, before);
    focused_in_picker(&rt, &last);
    for key in ["playlist-retry", "review-consent"] {
        let [x, y, w, h] = rt.presented(key).unwrap().0;
        assert_eq!(h, menus::CHOICE, "{key}");
        assert!(
            x >= 0. && x + w <= 320. && y + h <= 400.,
            "{key} at {x},{y} is {w} by {h}"
        );
        let label = rt
            .elements()
            .into_iter()
            .find(|e| e.path.contains(key) && e.text.is_some())
            .unwrap();
        assert!(!label.text_cut, "{key} in {:?}", label.rect);
    }
}

#[cfg(feature = "probe")]
#[test]
fn a_partial_playlist_picker_offers_consent() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, _) = adding(&["song"]);
    rt.update(|s, _| {
        let mut read = LibraryRead::partial(vec![summary("PL0", true)]);
        read.error = Some(featherplay_ytm::ApiError::ConsentRequired);
        destinations_read(s, s.playlists.revision, std::time::Instant::now(), Ok(read));
    });
    rt.frame(0.1);
    assert!(rt.find("playlist-retry").is_some());
    crate::probe::press(&mut rt, Key::End);
    assert!(
        rt.find_by_role("button", "Open in browser")
            .unwrap()
            .focused
    );
    fail_picker(&mut rt, featherplay_ytm::ApiError::AuthExpired);
    rt.frame(0.1);
    assert_eq!(rt.presented_focus_key(), Some("actions-panel"));
    crate::probe::press(&mut rt, Key::End);
    assert!(rt.find_by_role("button", "Sign in").unwrap().focused);
    crate::probe::press(&mut rt, Key::Enter);
    assert_eq!(rt.state.page, Page::Account);
    assert!(!dialog_open(&rt.state));
}

#[cfg(feature = "probe")]
#[test]
fn pressing_during_a_change_from_delete_to_add_never_sends_a_song() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("playlist", true).unwrap();
    let service = s.transport.catalog.fixtures().unwrap();
    let row = browse::playlist(&s).unwrap().summary.clone();
    let id = row.id.0.clone();
    let song = s.browse_visible_song(0).unwrap().clone();
    let offline = featherplay_ytm::ApiError::Network("offline".into());
    service.fail_next_add(offline.clone());
    let late = s.hold_reply(|s| {
        put(
            s,
            s.source(),
            (row.id.clone(), row.title.clone()),
            vec![song],
            vec![],
        )
    });
    service.answer_playlist_head(Err(offline));
    sidebar_edit(&mut s, &id, true);
    let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), rune::Env::new(true, 1.));
    rt.frame(0.);
    rt.settle_all();
    rt.click("playlist-delete-confirm");
    browse::tests::wait_for(&mut rt, "failed delete", |rt| {
        rt.find("notice-act").is_some()
    });
    for _ in 0..50 {
        rt.frame(1. / 60.);
    }
    assert!(messages::read(&rt).unwrap().contains("Couldn't delete"));
    let (x, y) = rt.find("notice-act").unwrap();
    rt.pointer_move(x, y);
    rt.frame(0.);
    service.answer_playlist_head(Ok(row));
    rt.update(move |s, _| late(s));
    rt.frame(0.);
    rt.frame(0.012);
    rt.pointer_down(x, y);
    rt.frame(0.066);
    rt.pointer_up(x, y);
    rt.frame(0.);
    if !dialog_open(&rt.state) {
        probe_wait(&mut rt, |s| {
            !written(s, &id).is_empty() || s.said().is_some_and(|m| m.contains("Couldn't add"))
        });
    }
    assert!(written(&rt.state, &id).is_empty());
    assert_eq!(service.reads("playlist_head"), 1);
}

#[cfg(feature = "probe")]
#[test]
fn retrying_an_add_shows_only_the_missing_songs_before_choosing() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, list) = adding(&["anchor", "green"]);
    let service = rt.state.transport.catalog.fixtures().unwrap();
    let offline = featherplay_ytm::ApiError::Network("offline".into());
    service.fail_next_add(offline.clone());
    let s = &mut rt.state;
    let Mode::Add(songs) = &mut s.playlists.dialog.as_mut().unwrap().mode else {
        unreachable!()
    };
    songs[0].title = "Anchor".into();
    songs[1].title = "Green".into();
    let mut other = songs.clone();
    other[1].id = id("blue");
    other[1].title = "Blue".into();
    let late = s.hold_reply(|s| {
        marks::write(
            s,
            s.source(),
            (list.clone(), "PL1".into()),
            other,
            vec![],
            HashSet::from([id("anchor")]),
        )
    });
    service.fail_next_add(offline);
    rt.update(|s, _| marks::preview(s, vec![(list, Holds::Some)]));
    rt.frame(0.);
    choose(&mut rt, 1);
    browse::tests::wait_for(&mut rt, "failed add", |rt| rt.find("notice-act").is_some());
    let green = messages::read(&rt).unwrap();
    assert!(
        green.contains("Green") && !green.contains("Anchor"),
        "{green}"
    );
    let at = rt.find("notice-act").unwrap();
    rt.pointer_move(at.0, at.1);
    rt.frame(0.);
    rt.update(move |s, _| late(s));
    rt.frame(0.);
    let blue = messages::read(&rt).unwrap();
    assert!(blue.contains("Blue") && !blue.contains("Anchor"), "{blue}");
    tap(&mut rt, at);
    assert!(!dialog_open(&rt.state));
    rt.frame(0.6);
    rt.click("notice-act");
    rt.frame(0.);
    assert!(dialog_open(&rt.state));
    assert!(written(&rt.state, "PL1").is_empty());
    assert_eq!(service.reads("playlist_head"), 0);
    assert!(rt.elements().iter().any(|e| {
        e.text
            .as_deref()
            .is_some_and(|t| t.contains("Blue") && t.contains("1 song"))
    }));
    rt.update(|s, _| seed_picker(s, vec![summary("PL2", true)]));
    rt.frame(0.);
    choose(&mut rt, 0);
    assert!(!dialog_open(&rt.state));
    probe_wait(&mut rt, |s| !written(s, "PL2").is_empty());
    assert_eq!(written(&rt.state, "PL2"), ["blue"]);
}

#[cfg(feature = "probe")]
#[test]
fn retrying_a_rename_explains_why_it_stopped() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for missing in [true, false] {
        let (mut rt, mut row) = failed_rename();
        let reason = if missing {
            rt.update(|s, _| {
                s.home
                    .playlist_cards(&[], true, Some(std::time::Instant::now()))
            });
            "This playlist isn't in your library any more"
        } else {
            row.owned = false;
            rt.update(|s, _| s.home.playlist_answers(std::iter::once(&row)));
            "You don't own this playlist"
        };
        rt.frame(0.);
        rt.click("notice-act");
        rt.frame(0.);
        rt.settle_all();
        assert!(!dialog_open(&rt.state));
        assert_eq!(messages::read(&rt).as_deref(), Some(reason));
        let service = rt.state.transport.catalog.fixtures().unwrap();
        assert_eq!(service.reads("playlist_head"), 1);
    }
}

#[cfg(feature = "probe")]
fn failed_rename() -> (rune::Runtime<State>, PlaylistSummary) {
    let mut s = crate::probe::start("playlist", true).unwrap();
    let row = browse::playlist(&s).unwrap().summary.clone();
    let service = s.transport.catalog.fixtures().unwrap();
    service.answer_playlist_head(Err(featherplay_ytm::ApiError::Network("offline".into())));
    sidebar_edit(&mut s, &row.id.0, false);
    s.playlists.draft = TextEdit::new("Withdrawn proposal");
    dialog::submit(&mut s);
    // The library's own answer would bring the playlist back.
    let ready = |s: &State| Ok(!editing(s, &row.id.0) && crate::home::settled(s));
    crate::probe::wait(&mut s, ready).unwrap();
    (browse::tests::still(s, (1100., 760.)), row)
}

#[cfg(feature = "probe")]
#[test]
fn an_old_retry_cannot_overwrite_a_later_rename() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, row) = failed_rename();
    let id = row.id.0.clone();
    let service = rt.state.transport.catalog.fixtures().unwrap();
    let failed = rt.state.messages.last();
    service.answer_playlist_head(Ok(row));
    rt.click("playlist-tools");
    rt.click("playlist-rename");
    rt.update(|s, _| s.playlists.draft = TextEdit::new("Chosen instead"));
    rt.click("playlist-submit");
    probe_wait(&mut rt, |s| !editing(s, &id));
    assert_eq!(owned(&rt.state, &id), Some("Chosen instead"));
    let success = rt.state.messages.last();
    rt.update(|s, _| s.withdraw(success));
    rt.frame(0.7);
    rt.settle_all();
    let offered = rt.state.tells(failed);
    if offered {
        rt.click("notice-act");
        probe_wait(&mut rt, |s| !editing(s, &id));
    }
    assert!(!offered, "the old retry came back");
    assert_eq!(owned(&rt.state, &id), Some("Chosen instead"));
    assert_eq!(service.reads("playlist_head"), 2);
}

#[cfg(feature = "probe")]
#[test]
fn retrying_a_rename_shows_both_names_before_sending() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, mut row) = failed_rename();
    let service = rt.state.transport.catalog.fixtures().unwrap();
    let said = rt.state.said().unwrap();
    row.title = "Phone".into();
    rt.update(|s, _| s.home.playlist_answers(std::iter::once(&row)));
    service.answer_playlist_head(Ok(row.clone()));
    rt.click("notice-act");
    rt.frame(0.);
    rt.settle_all();
    assert_eq!(service.reads("playlist_head"), 1);
    assert!(said.contains("Couldn't rename it to “Withdrawn proposal”"));
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("Phone"))
    );
    assert_eq!(rt.state.playlists.draft.text, "Withdrawn proposal");
    rt.click("playlist-submit");
    probe_wait(&mut rt, |s| {
        owned(s, &row.id.0) == Some("Withdrawn proposal")
    });
    assert_eq!(service.reads("playlist_head"), 2);
}

#[cfg(feature = "probe")]
#[test]
fn playlist_change_waits_for_the_previous_name_before_undo() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("home-returning", true).unwrap();
    let rows = [featherplay_ytm::HomeItem::Playlist(summary("PLmine", true))];
    crate::home::library(
        &mut s.home,
        &rows,
        featherplay_store::LibraryList::Playlists,
    );
    let rename = |s: &mut State, name| {
        let mut head = summary("PLmine", true);
        head.title = s.home.sidebar_playlist("PLmine").unwrap().0.to_owned();
        s.transport
            .catalog
            .fixtures()
            .unwrap()
            .answer_playlist_head(Ok(head));
        sidebar_edit(s, "PLmine", false);
        assert!(dialog_open(s));
        s.playlists.draft = TextEdit::new(name);
        dialog::submit(s);
    };
    rename(&mut s, "Middle");
    // Neither action may get ahead of the acknowledgement still in the mailbox.
    for delete in [false, true] {
        sidebar_edit(&mut s, "PLmine", delete);
        assert!(!dialog_open(&s), "another edit started");
    }
    let mut rt = browse::tests::still(s, (1100., 760.));
    let named = |s: &State, title| s.home.sidebar_playlist("PLmine") == Some((title, true));
    probe_wait(&mut rt, |s| named(s, "Middle"));
    rt.update(|s, _| rename(s, "Last"));
    probe_wait(&mut rt, |s| named(s, "Last"));
    rt.click("notice-act");
    probe_wait(&mut rt, |s| named(s, "Middle"));
}

#[cfg(feature = "probe")]
#[test]
fn playlist_change_retires_the_pressed_destination_in_the_open_picker() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, _) = adding(&["song"]);
    let revision = rt.state.playlists.revision;
    let key = "destination:PL1";
    let [x, y, w, h] = rt.presented(key).unwrap().0;
    rt.pointer_move(x + w / 2., y + h / 2.);
    rt.pointer_down(x + w / 2., y + h / 2.);
    rt.update(|s, _| dialog::gone(s, &summary("VLPL1", true)));
    rt.pointer_up(x + w / 2., y + h / 2.);
    rt.frame(0.);
    let d = rt
        .state
        .playlists
        .dialog
        .as_ref()
        .expect("picker stays open");
    let rows = &d.library.as_ref().unwrap().rows;
    assert_eq!(
        rows.iter().map(|p| p.id.0.as_str()).collect::<Vec<_>>(),
        ["PL0", "PL1", "PL2"]
    );
    assert_eq!(rt.state.playlists.revision, revision);
    assert_eq!(rt.presented(key).unwrap().0, [x, y, w, h]);
    assert!(owned(&rt.state, "PL1").is_none());
    assert!(written(&rt.state, "PL1").is_empty());
}

#[cfg(feature = "probe")]
#[test]
fn deleting_the_playing_playlist_keeps_the_queue_without_its_source() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("playlist", true).unwrap();
    let mut rt = browse::tests::still(s, (1280., 800.));
    let list = browse::playlist(&rt.state).unwrap().summary.clone();
    rt.click("browse-play-0");
    probe_wait(&mut rt, |s| {
        s.player.as_ref().is_some_and(|p| {
            p.playing && p.queue.playing_from.label == list.title && !p.upcoming.is_empty()
        })
    });
    let before = rt.state.player.clone().unwrap();
    assert!(before.queue.playing_from.page.is_some());
    for answer in ["playlist-keep", "playlist-delete-confirm"] {
        rt.click("playlist-tools");
        rt.click("playlist-delete");
        assert_eq!(
            rt.state.player.as_ref().unwrap().queue.playing_from,
            before.queue.playing_from
        );
        rt.click(answer);
    }
    probe_wait(&mut rt, |s| s.browse.saves.gone(&list.id.0));
    let player = rt.state.player.as_ref().unwrap();
    assert!(player.playing);
    assert_eq!(player.queue.current, before.queue.current);
    // A song fetched ahead learns its real length, so only the songs are compared.
    let ids = |all: &[Track]| all.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&player.upcoming), ids(&before.upcoming));
    assert_eq!(player.queue.playing_from, Default::default());
    rt.state.event(UiEvent::Player(before.clone()));
    assert_eq!(
        rt.state.player.as_ref().unwrap().queue.playing_from,
        Default::default()
    );
    assert!(rt.state.send(Action::Next));
    probe_wait(&mut rt, |s| {
        s.player.as_ref().unwrap().queue.current != before.queue.current
    });
    let player = rt.state.player.as_ref().unwrap();
    assert_eq!(player.current.as_ref().unwrap().id, before.upcoming[0].id);
    assert_eq!(player.queue.playing_from, Default::default());
}

#[cfg(feature = "probe")]
#[test]
fn renaming_keeps_the_rows_and_the_new_name_through_a_late_read() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("playlist", true).unwrap();
    let mut rt = browse::tests::still(s, (1280., 800.));
    let before = browse::playlist(&rt.state).unwrap().clone();
    let source = browse::playlist_source(&rt.state).unwrap();
    rt.click("browse-play-0");
    let playing = |s: &State, title: &str| {
        s.player
            .as_ref()
            .is_some_and(|p| p.queue.playing_from.label == title)
    };
    probe_wait(&mut rt, |s| playing(s, &before.summary.title));
    rt.click("playlist-tools");
    rt.click("playlist-rename");
    rt.update(|s, _| s.playlists.draft = TextEdit::new("After hours"));
    rt.click("playlist-submit");
    probe_wait(&mut rt, |s| s.said().is_some());
    assert!(browse::playlist_source(&rt.state).is_some_and(|p| Arc::ptr_eq(&p, &source)));
    let now = browse::playlist(&rt.state).unwrap();
    assert_eq!(now.tracks, before.tracks);
    assert_eq!(now.summary.title, "After hours");
    probe_wait(&mut rt, |s| playing(s, "After hours"));
    let mut stale = vec![featherplay_ytm::HomeItem::Playlist(before.summary.clone())];
    let list = featherplay_store::LibraryList::Playlists;
    rt.state
        .browse
        .saves
        .mend_kind(list, &mut stale, std::time::Instant::now(), true);
    crate::home::library(&mut rt.state.home, &stale, list);
    let id = bare_playlist_id(&before.summary.id.0);
    assert_eq!(
        rt.state.home.known(id),
        Some(("After hours", before.summary.thumbnail.as_deref()))
    );
    rt.update(|s, _| browse::refresh(s));
    probe_wait(&mut rt, |s| browse::perf_ready(s) == Ok(true));
    assert_eq!(
        browse::playlist(&rt.state).unwrap().summary.title,
        "After hours"
    );
    rt.frame(0.3);
    rt.click("playlist-tools");
    rt.click("playlist-delete");
    assert!(matches!(&rt.state.playlists.dialog.as_ref().unwrap().mode,
        Mode::Delete(target) if target.title == "After hours"));
    // The service still answers with the name this rename replaced.
    rt.frame(0.);
    rt.click("playlist-delete-confirm");
    probe_wait(&mut rt, |s| !editing(s, id));
    assert!(rt.state.browse.saves.gone(id));
}

#[cfg(feature = "probe")]
#[test]
fn dragging_playing_next_and_adding_use_the_same_liked_songs() {
    use rune::{PhysicalInput, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("home", true).unwrap();
    browse::liked(&mut s);
    crate::probe::wait(&mut s, browse::perf_ready).unwrap();
    let songs = [0, 2].map(|i| s.browse_visible_song(i).unwrap().id.clone());
    let mut rt = browse::tests::still(s, (1280., 900.));
    let pick_two = |rt: &mut rune::Runtime<State>| {
        rt.click("browse-row-0-0");
        rt.physical_input(PhysicalInput::Modifiers(Mods::CTRL));
        rt.click("browse-row-0-2");
        rt.physical_input(PhysicalInput::Modifiers(Mods::NONE));
        rt.frame(0.1);
        assert!(selected(&rt.state, 0) && selected(&rt.state, 2));
    };
    pick_two(&mut rt);
    let (x, y) = rt.find("browse-row-0-2").unwrap();
    let (to, top) = rt.find("sidebar-create").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(x + 12., y);
    rt.pointer_move(to, top);
    rt.frame(1. / 60.);
    rt.pointer_up(to, top);
    rt.frame(0.005);
    rt.frame(0.1);
    let ids = |tracks: &[Track]| tracks.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
    let Mode::Create(held) = &rt.state.playlists.dialog.as_ref().unwrap().mode else {
        panic!("expected a new playlist from the drop");
    };
    assert_eq!(ids(held), songs);
    crate::probe::press(&mut rt, Key::Escape);
    rt.frame(0.25);
    assert!(!dialog_open(&rt.state) && selected(&rt.state, 0) && selected(&rt.state, 2));

    let mut actions = rt.state.transport.capture_actions();
    rt.click("picked-next");
    rt.state.transport.restore_actions();
    assert!(!has_picks(&rt.state));
    let queued = std::iter::from_fn(|| actions.try_recv().ok()).filter_map(|action| match action {
        Action::QueueFrom(QueueAction::PlayNextAll(next), ..) => Some(ids(&next)),
        Action::QueueFrom(..) | Action::Queue(_) => panic!("unexpected queue edit"),
        _ => None,
    });
    assert_eq!(queued.collect::<Vec<_>>(), std::slice::from_ref(&songs));
    pick_two(&mut rt);
    rt.click("picked-add");
    rt.update(|s, _| {
        seed_picker(s, vec![summary("PLtarget", true)]);
    });
    rt.frame(0.1);
    choose(&mut rt, 0);
    probe_wait(&mut rt, |s| written(s, "PLtarget").len() == 2);
    assert_eq!(written(&rt.state, "PLtarget"), songs.map(|id| id.0));
    assert!(!has_picks(&rt.state));
}

#[cfg(feature = "probe")]
#[test]
fn cancelling_the_picker_returns_to_the_selection_until_it_is_sent() {
    use crate::probe::press;
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("playlist", true).unwrap();
    pick(&mut s, 0, 0, Mods::NONE);
    pick(&mut s, 1, 0, Mods::CTRL);
    let mut rt = browse::tests::still(s, (1100., 760.));
    rt.update(|_, tx| tx.focus("picked-add", true));
    rt.frame(0.);
    for new in [false, true] {
        press(&mut rt, Key::Enter);
        assert!(dialog_open(&rt.state));
        if new {
            rt.click("destination-new");
            rt.frame(0.25);
            assert!(rt.find("playlist-name").is_some());
        }
        press(&mut rt, Key::Escape);
        assert!(!dialog_open(&rt.state));
        assert!(selected(&rt.state, 0) && selected(&rt.state, 1));
        assert_eq!(rt.presented_focus_key(), Some("picked-add"));
        press(&mut rt, Key::Left);
        assert_eq!(rt.presented_focus_key(), Some("picked-next"));
        press(&mut rt, Key::Right);
        assert_eq!(rt.presented_focus_key(), Some("picked-add"));
    }
    press(&mut rt, Key::Enter);
    rt.update(|s, _| {
        seed_picker(s, vec![summary("PLtarget", true)]);
    });
    rt.frame(0.);
    choose(&mut rt, 0);
    assert!(!dialog_open(&rt.state) && !has_picks(&rt.state));
    probe_wait(&mut rt, |s| written(s, "PLtarget").len() == 2);
}

#[cfg(feature = "probe")]
#[test]
fn two_new_lists_survive_late_library_reads_once_each() {
    use featherplay_store::LibraryList;
    use featherplay_ytm::HomeItem;
    use std::time::Instant;
    let mut s = crate::probe::start("home-returning", true).unwrap();
    let first = Instant::now();
    for (id, name) in [("VLPLone", "First"), ("PLtwo", "Second")] {
        s.event(UiEvent::Playlist(PlaylistEvent::QueueSaved {
            title: name.into(),
            tracks: vec![TrackId("song".into())],
            result: Ok(PlaylistId(id.into())),
        }));
        assert_eq!(
            s.home.sidebar_playlist(bare_playlist_id(id)),
            Some((name, true))
        );
    }
    let read = |s: &mut State, ids: &[&str], at| {
        let mut rows: Vec<_> = ids
            .iter()
            .map(|id| HomeItem::Playlist(summary(id, true)))
            .collect();
        let list = LibraryList::Playlists;
        s.browse.saves.mend_kind(list, &mut rows, at, true);
        crate::home::library(&mut s.home, &rows, list);
        rows.len()
    };
    assert_eq!(read(&mut s, &[], first), 2);
    assert_eq!(read(&mut s, &["PLone"], Instant::now()), 2);
    assert_eq!(s.home.sidebar_playlist("PLtwo"), Some(("Second", true)));
    assert_eq!(read(&mut s, &["VLPLtwo"], Instant::now()), 1);
    assert!(s.home.sidebar_playlist("PLone").is_none());
    s.event(UiEvent::Identity(featherplay_ytm::Identity::default()));
    assert!(s.home.sidebar_playlist("PLtwo").is_none());
    assert!(!made(&s, "PLtwo"));
    assert_eq!(read(&mut s, &[], first), 0);
}

#[cfg(feature = "probe")]
#[test]
fn a_failed_playlist_write_names_its_target_without_the_service_details() {
    let mut s = crate::probe::start("home-returning", true).unwrap();
    s.event(UiEvent::Playlist(PlaylistEvent::QueueSaved {
        title: "First. Second".into(),
        tracks: vec![],
        result: Err(featherplay_ytm::ApiError::Network("private detail".into())),
    }));
    let said = s.said().unwrap();
    assert!(
        said.contains("First. Second") && said.contains("Check the connection"),
        "{said}"
    );
    assert!(!said.contains("private detail"));

    for (answer, refused) in [(r#"{"status":"STATUS_FAILED"}"#, true), ("{}", false)] {
        s.dismiss_notice();
        let error = featherplay_ytm::convert::edit_outcome(answer, "remove").unwrap_err();
        s.event(UiEvent::Playlist(PlaylistEvent::RemovalFinished {
            id: 7,
            playlist: PlaylistId("PL1".into()),
            items: vec![],
            error: Some(error),
        }));
        let said = s.said().unwrap();
        assert_eq!(
            said.contains("The music service said no"),
            refused,
            "{said}"
        );
        assert_eq!(said.contains("Couldn't tell whether"), !refused, "{said}");
    }
}

#[cfg(feature = "probe")]
#[test]
fn new_playlists_stand_in_the_sidebar_and_only_an_empty_one_opens_at_once() {
    use crate::browse::tests::{still, wait_for};
    use rune::tooling::HeadlessScopeGuard;

    let _scope = HeadlessScopeGuard::enter();
    for empty in [true, false] {
        let page = if empty { "home-returning" } else { "album" };
        let s = crate::probe::start(page, true).unwrap();
        let mut rt = still(s, (1280., 800.));
        if empty {
            rt.click("sidebar-create");
        } else {
            rt.update(|s, _| {
                let song = s.browse_visible_song(0).unwrap().clone();
                let source = browse::playlist_source(s).unwrap();
                create_with(s, source, vec![song], "browse-track-0-0");
            });
        }
        rt.update(|s, _| s.playlists.draft = TextEdit::new("After hours"));
        rt.frame(0.);
        rt.click("playlist-submit");
        let id = "PLfixturecreated";
        wait_for(&mut rt, "new playlist", |rt| made(&rt.state, id));
        assert_eq!(
            rt.state.home.sidebar_playlist(id),
            Some(("After hours", true))
        );
        assert_eq!(
            crate::home::sidebar_key(&rt.state, 0, 0),
            format!("sidebar-row-0-playlist:{id}")
        );
        if !empty {
            assert_eq!(rt.state.page, Page::List);
            assert!(browse::playlist_id(&rt.state).is_none());
            wait_for(&mut rt, "Open", |rt| rt.find("notice-act").is_some());
            rt.click("notice-act");
        }
        assert_eq!(browse::playlist_id(&rt.state), Some(&PlaylistId(id.into())));
    }
}

#[cfg(feature = "probe")]
#[test]
fn losing_the_create_reply_never_adopts_a_playlist() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for mute in [true, false] {
        let mut s = crate::probe::start("album", true).unwrap();
        let book = Arc::new(std::sync::Mutex::new(copy::Book {
            lost_create: true,
            made: vec![("First".into(), PlaylistPrivacy::Private, Vec::new())],
            check_failure: mute.then(|| featherplay_ytm::ApiError::Network("no answer".into())),
            ..Default::default()
        }));
        s.playlists.pretend = Some(book.clone());
        let song = s.browse_visible_song(0).unwrap().clone();
        let source = s.source();
        show(&mut s, source, Mode::Create(vec![song.clone()]), "First");
        let reply = s.hold_reply(dialog::submit);
        reply(&mut s);
        assert!(!made(&s, "PLcopy1"), "the older playlist of the same name");
        assert!(!made(&s, "PLcopy2"));
        let mut rt = browse::tests::still(s, (1100., 760.));
        rt.frame(0.3);
        rt.click("notice-open");
        browse::tests::wait_for(&mut rt, "check the library", |rt| {
            rt.state.page == Page::Library
        });
        let book = book.lock().unwrap();
        assert_eq!(book.writes, 1);
        assert_eq!(book.made[1].2, [song.id]);
    }
}

#[cfg(feature = "probe")]
#[test]
fn a_late_creation_leaves_the_next_draft_and_offers_open() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("home-returning", true).unwrap();
    let source = s.source();
    show(&mut s, source.clone(), Mode::Create(vec![]), "First");
    let reply = s.hold_reply(dialog::submit);
    show(&mut s, source, Mode::Create(vec![]), "Still typing");
    reply(&mut s);
    assert!(dialog_open(&s));
    assert_eq!(s.playlists.draft.text, "Still typing");
    assert!(browse::playlist_id(&s).is_none());
    close(&mut s);
    let mut rt = browse::tests::still(s, (1100., 760.));
    rt.frame(0.3);
    rt.click("notice-act");
    assert_eq!(
        browse::playlist_id(&rt.state),
        Some(&PlaylistId("PLfixturecreated".into()))
    );
}

#[cfg(feature = "probe")]
#[test]
fn add_keeps_known_destinations_while_asking_again() {
    let mut s = crate::probe::start("album", true).unwrap();
    let lists = [featherplay_ytm::HomeItem::Playlist(summary(
        "PLgarden", true,
    ))];
    crate::home::library(
        &mut s.home,
        &lists,
        featherplay_store::LibraryList::Playlists,
    );
    let song = s.browse_visible_song(0).unwrap().clone();
    let source = s.source();
    add(&mut s, source, vec![song]);
    let dialog = s.playlists.dialog.as_ref().unwrap();
    let page = dialog.library.as_ref().expect("a known playlist");
    assert_eq!(page.rows[0].id.0, "PLgarden");
    let revision = s.playlists.revision;
    let asked = std::time::Instant::now();
    let ids = |s: &State| {
        let dialog = s.playlists.dialog.as_ref().unwrap();
        let page = dialog.library.as_ref().unwrap();
        assert!(!dialog.refreshing && !page.complete);
        page.rows
            .iter()
            .map(|p| p.id.0.to_string())
            .collect::<Vec<_>>()
    };
    destinations_read(
        &mut s,
        revision,
        asked,
        Err(featherplay_ytm::ApiError::Network("offline".into())),
    );
    assert_eq!(ids(&s), ["PLgarden"]);
    for (name, owned) in [("PLriver", true), ("PLgarden", false)] {
        let rows = vec![summary(name, owned)];
        destinations_read(&mut s, revision, asked, Ok(LibraryRead::partial(rows)));
        assert_eq!(ids(&s), ["PLgarden", "PLriver"]);
        assert_eq!(s.playlists.revision, revision);
        assert_eq!(super::owned(&s, "PLgarden").is_some(), owned);
    }
}

#[cfg(feature = "probe")]
#[test]
fn an_empty_library_cannot_restore_a_denied_new_playlist() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for answer in [
        None,
        Some(Ok(summary("PL1", false))),
        Some(Err(featherplay_ytm::ApiError::NotFound)),
    ] {
        let mut s = crate::probe::start("album", true).unwrap();
        let song = s.browse_visible_song(0).unwrap().clone();
        s.event(UiEvent::Playlist(PlaylistEvent::QueueSaved {
            title: "First".into(),
            tracks: vec![id("song")],
            result: Ok(PlaylistId("PL1".into())),
        }));
        s.dismiss_notice();
        let mut rt = browse::tests::still(s, (1100., 760.));
        let partial = answer.is_none();
        if let Some(head) = answer {
            rt.state
                .transport
                .catalog
                .fixtures()
                .unwrap()
                .answer_playlist_head(head);
            rt.update(|s, _| sidebar_edit(s, "PL1", true));
            rt.frame(0.);
            rt.click("playlist-delete-confirm");
            probe_wait(&mut rt, |s| !editing(s, "PL1"));
            assert!(!made(&rt.state, "PL1"));
        }
        rt.update(|s, _| drop(s.hold_reply(|s| add(s, s.source(), vec![song]))));
        if partial {
            rt.update(|s, _| {
                destinations_read(
                    s,
                    s.playlists.revision,
                    std::time::Instant::now(),
                    Ok(LibraryRead::partial(vec![summary("PL1", false)])),
                )
            });
        }
        assert_eq!(owned(&rt.state, "PL1"), None);
        refresh_picker(&mut rt, 0..0);
        assert_eq!(owned(&rt.state, "PL1"), None);
        assert!(
            !rt.find_by_role("button", "First")
                .is_ok_and(|b| !b.disabled)
        );
        refresh_picker(&mut rt, 1..2);
        assert!(rt.find_by_role("button", "PL1").is_ok_and(|b| !b.disabled));
    }
}

#[cfg(feature = "probe")]
#[test]
fn a_saved_queue_is_a_destination_before_the_library_lists_it() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("album", true).unwrap();
    let song = s.browse_visible_song(0).unwrap().clone();
    s.event(UiEvent::Playlist(PlaylistEvent::QueueSaved {
        title: "First".into(),
        tracks: vec![TrackId("song".into())],
        result: Ok(PlaylistId("PLone".into())),
    }));
    let source = s.source();
    add(&mut s, source, vec![song]);
    let mut rt = browse::tests::still(s, (1100., 760.));
    probe_wait(&mut rt, |s| {
        s.playlists.dialog.as_ref().unwrap().library.is_some()
    });
    let page = rt
        .state
        .playlists
        .dialog
        .as_ref()
        .unwrap()
        .library
        .as_ref()
        .unwrap();
    assert_eq!(page.rows[0].id.0, "PLone");
    rt.update(|s, _| {
        close(s);
    });
    rt.frame(0.3);
    rt.click("notice-act");
    assert_eq!(
        browse::playlist_id(&rt.state),
        Some(&PlaylistId("PLone".into()))
    );
}

#[cfg(feature = "probe")]
#[test]
fn a_playlist_created_by_the_previous_login_never_arrives() {
    use featherplay_controller::fixtures::{FixtureSet, Fixtures};
    let mut s = crate::probe::start("library", true).unwrap();
    let source = s.source();
    show(&mut s, source, Mode::Create(vec![]), "After hours");
    let reply = s.hold_reply(dialog::submit);
    let next = Fixtures::load_set(FixtureSet::Demo).unwrap();
    s.transport.catalog.set(Source::Fixtures(Arc::new(next)));
    s.event(UiEvent::Account { signed_in: true });
    reply(&mut s);
    assert_eq!(s.page, Page::Library);
    assert!(s.playlists.created.is_empty());
    assert!(s.home.sidebar_playlist("PLfixturecreated").is_none());
}

#[cfg(feature = "probe")]
#[test]
fn losing_the_catalog_retires_pending_writes_and_their_replies() {
    let mut s = crate::probe::start("playlist", true).unwrap();
    let source = browse::playlist_source(&s).unwrap();
    let down = |s: &mut State| {
        pick(s, 0, 0, Mods::NONE);
        on_page(s, source.clone(), Bulk::Down);
        s.playlists.revision
    };
    let old = down(&mut s);
    // Keep the same page in the harness to make an old reply match even
    // the same playlist and catalog. Only the request number distinguishes it.
    event(&mut s, &UiEvent::Unreachable);
    let baseline = browse::playlist(&s).unwrap().clone();
    let new = down(&mut s);
    let refused = || Err(featherplay_ytm::ApiError::Network("offline".into()));
    reorder::finished(&mut s, old, refused());
    assert_ne!(browse::playlist(&s), Some(&baseline));
    reorder::finished(&mut s, new, refused());
    assert_eq!(browse::playlist(&s), Some(&baseline));
}

#[cfg(feature = "probe")]
#[test]
fn alt_moves_keep_duplicate_entries_and_dates_together_and_reveal_the_destination() {
    use rune::tooling::HeadlessScopeGuard;
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("long-playlist", true).unwrap();
    let source = browse::playlist_source(&s).unwrap();
    let len = s
        .browse
        .edit_order(|p| {
            p.tracks[2] = p.tracks[0].clone();
            let n = p.tracks.len();
            p.entries = (0..n).map(|i| Some(EntryId(i.to_string()))).collect();
            p.added = (0..n as u64).map(Some).collect();
            Some(n)
        })
        .unwrap();
    pick(&mut s, 0, 0, Mods::NONE);
    pick(&mut s, 2, 0, Mods::CTRL);
    let mut rt = crate::browse::tests::window(s, (1280., 900.));
    // Enter and the song menu should still act on the second copy.
    rt.update(|_, tx| tx.focus("playlist-pick-2", true));
    rt.frame(0.);
    assert_eq!(rt.presented_focus_key(), Some("playlist-pick-2"));
    for (key, first) in [
        (Key::Down, 2),
        (Key::Up, 1),
        (Key::End, len - 2),
        (Key::Home, 0),
    ] {
        browse::tests::type_key(&mut rt, key, Mods::ALT);
        let p = browse::playlist(&rt.state).unwrap();
        assert_eq!(
            rt.state.playlists.selection.visible(&source, None),
            [first, first + 1]
        );
        assert_eq!(p.tracks[first], p.tracks[first + 1]);
        assert_eq!(
            &p.entries[first..first + 2],
            &[Some(EntryId("0".into())), Some(EntryId("2".into()))]
        );
        assert_eq!(&p.added[first..first + 2], &[Some(0), Some(2)]);
        assert!(rt.find(&format!("playlist-pick-{first}")).is_some());
        let second = format!("playlist-pick-{}", first + 1);
        assert_eq!(rt.presented_focus_key(), Some(second.as_str()));
    }
}

#[cfg(feature = "probe")]
#[test]
fn a_clipped_credit_reveals_the_artists_without_picking_the_song() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("playlist", true).unwrap();
    let by = "The Orchestra of the City and the Choir from Across the River";
    s.browse
        .edit_order(|p| {
            p.tracks[0].artists[0].name = by.into();
            Some(())
        })
        .unwrap();
    let mut rt = browse::tests::still(s, (480., 600.));
    rt.frame(0.25);
    let [x, y, _, h] = rt.presented("playlist-pick-0").unwrap().0;
    rt.pointer_move(x + 100., y + h / 2. + 10.);
    rt.frame(0.01);
    rt.frame(rt.core().help_delay + 0.5);
    rt.frame(0.5);
    assert_eq!(rt.help_tooltip().map(|(text, _)| text), Some(by));
    assert!(!has_picks(&rt.state));
}

#[cfg(feature = "probe")]
#[test]
fn removing_an_incomplete_selection_explains_why_nothing_left() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("long-playlist", true).unwrap();
    pick(&mut s, 0, 0, Mods::NONE);
    pick(&mut s, 8, 0, Mods::CTRL);
    let mut rt = browse::tests::still(s, (480., 600.));
    rt.frame(0.25);
    let before = browse::playlist(&rt.state).unwrap().clone();
    rt.click("picked-remove");
    rt.frame(0.25);
    assert!(rt.find("notice").is_some());
    assert_eq!(
        crate::messages::read(&rt),
        Some(
            rt.state
                .tr("Some of these songs can't be removed here. Nothing was removed.")
        )
    );
    assert!(selected(&rt.state, 0) && selected(&rt.state, 8));
    assert_eq!(browse::playlist(&rt.state), Some(&before));
}

#[cfg(feature = "probe")]
#[test]
fn playlist_gutter_click_clears_the_selection_after_the_song_menu_closes() {
    use rune::{PhysicalInput, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("long-playlist", true).unwrap();
    let mut rt = crate::browse::tests::still(s, (1280., 900.));
    rt.click("playlist-pick-1");
    rt.physical_input(PhysicalInput::Modifiers(Mods::SHIFT));
    rt.click("playlist-pick-2");
    rt.physical_input(PhysicalInput::Modifiers(Mods::NONE));
    rt.frame(0.);
    assert!(selected(&rt.state, 1) && selected(&rt.state, 2));
    assert!(rt.find("playlist-selection").is_some());

    rt.click("browse-menu-0-2");
    assert!(menus::song_open(&rt.state));
    let [left, top, _, height] = rt.presented("playlist-pick-2").unwrap().0;
    let (x, y) = (left - 12., top + height / 2.);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.);
    assert!(!menus::song_open(&rt.state));
    assert!(selected(&rt.state, 1) && selected(&rt.state, 2));

    rt.wheel(x, y, -60.);
    rt.frame(0.);
    rt.frame(0.25);
    assert!(rt.presented("playlist-pick-2").unwrap().0[1] < top);
    rt.pointer_down(x, y);
    rt.frame(0.);
    assert!(selected(&rt.state, 1) && selected(&rt.state, 2));
    rt.pointer_up(x, y);
    rt.frame(0.);
    assert!(!has_picks(&rt.state));
    assert!(rt.state.playlists.selection.anchor.is_none());
    assert!(rt.find("playlist-selection").is_none());
}

#[cfg(feature = "probe")]
#[test]
fn playlist_drag_moves_the_group_and_escape_cancels_an_edge_scroll() {
    use rune::tooling::HeadlessScopeGuard;
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("long-playlist", true).unwrap();
    let source = browse::playlist_source(&s).unwrap();
    let (generation, revision) = s.browse.prepare_version();
    pick(&mut s, 1, revision, Mods::NONE);
    pick(&mut s, 2, revision, Mods::CTRL);
    // What is taken along to another place: every picked song.
    let held = lifted(&s, 2).unwrap();
    let songs = &browse::playlist(&s).unwrap().tracks[1..3];
    let songs = songs.iter().cloned().map(featherplay_ytm::HomeItem::Track);
    assert_eq!(held.items, songs.collect::<Vec<_>>());
    let mut rt = crate::browse::tests::window(s, (1280., 900.));
    rt.frame(0.25);
    let ([left, _, _, _], _) = rt.presented("playlist-pick-0").unwrap();
    let x = left + 100.;
    let (_, from) = rt.find("playlist-pick-2").unwrap();
    let (_, to) = rt.find("playlist-pick-0").unwrap();
    rt.pointer_down(x, from);
    rt.pointer_move(x, from - 8.);
    rt.pointer_move(x, to);
    rt.pointer_up(x, to);
    rt.frame(0.1);
    assert_eq!(rt.state.playlists.selection.visible(&source, None), [0, 1]);
    let before = browse::playlist(&rt.state).unwrap().entries.clone();
    let ([_, top, _, h], _) = rt.presented(&format!("browse-{generation}")).unwrap();
    let edge = top + h - 4.;
    let (_, from) = rt.find("playlist-pick-2").unwrap();
    rt.pointer_down(x, from);
    rt.pointer_move(x, from + 8.);
    rt.pointer_move(x, edge);
    for _ in 0..10 {
        rt.frame(1. / 60.);
    }
    assert!(rt.find("playlist-pick-2").unwrap().1 < from - 20.);
    rt.key(Key::Escape.into());
    rt.pointer_up(x, edge);
    rt.frame(0.1);
    assert_eq!(browse::playlist(&rt.state).unwrap().entries, before);
    assert_eq!(rt.state.playlists.selection.visible(&source, None), [2]);
}

#[cfg(feature = "probe")]
#[test]
fn a_cover_landing_on_release_keeps_the_drop_on_the_row_under_the_pointer() {
    drop_with_cover(false);
}

#[cfg(feature = "probe")]
#[test]
fn a_key_during_a_single_frame_drag_keeps_the_drop_as_a_cover_lands() {
    drop_with_cover(true);
}

#[cfg(feature = "probe")]
fn drop_with_cover(one_frame: bool) {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("long-playlist", true).unwrap();
    // Leave the fifth thumbnail and a larger copy of the first cover to
    // finish together. Their placeholders precede the rows in the view.
    for i in [0, 1, 2, 3, 5] {
        let track = browse::playlist(&s).unwrap().tracks[i].clone();
        crate::art::prime_field(&mut s, &track);
    }
    let covers = crate::art::Held::new();
    let source = browse::playlist_source(&s).unwrap();
    let mut rt = crate::browse::tests::window(s, (1280., 900.));
    rt.frame(0.25);
    rt.frame(0.5);
    let frame = 1. / 60.;
    let ([left, ..], _) = rt.presented("playlist-pick-0").unwrap();
    let x = left + 100.;
    let (_, from) = rt.find("playlist-pick-2").unwrap();
    let (_, over) = rt.find("playlist-pick-1").unwrap();
    let (_, to) = rt.find("playlist-pick-0").unwrap();
    rt.pointer_down(x, from);
    if !one_frame {
        rt.frame(frame);
    }
    rt.pointer_move(x, from - 8.);
    if !one_frame {
        rt.frame(frame);
    }
    rt.pointer_move(x, over);
    if !one_frame {
        rt.frame(frame);
    }
    // The last hover was over a different row.
    let fifth = &browse::playlist(&rt.state).unwrap().tracks[4];
    let url = crate::art::track_url(fifth).unwrap().into_owned();
    assert!(!crate::art::here(&rt.state, &url));
    covers.land(&rt.state);
    if one_frame {
        rt.key(rune::Key::Left.into());
    }
    rt.pointer_up(x, to);
    rt.frame(frame);
    assert_eq!(rt.state.playlists.selection.visible(&source, None), [0]);
    assert!(crate::art::here(&rt.state, &url));
}

/// Neither the shortcuts nor the selection bar reach a list under the song or
/// under the queue sheet. The picks are there again when it is uncovered.
#[cfg(feature = "probe")]
#[test]
fn a_covered_playlist_keeps_its_rows_and_its_picks() {
    use rune::tooling::HeadlessScopeGuard;
    let _scope = HeadlessScopeGuard::enter();
    for (width, page) in [(1280., Page::NowPlaying), (900., Page::List)] {
        let mut s = crate::probe::start("still-playlist", true).unwrap();
        let source = browse::playlist_source(&s).unwrap();
        pick(&mut s, 1, 0, Mods::NONE);
        let rows = browse::playlist(&s).unwrap().clone();
        let mut rt = crate::browse::tests::still(s, (width, 800.));
        assert!(rt.find("playlist-selection").is_some());
        rt.update(move |s, _| {
            if page.is_stage() {
                s.navigate(page);
            } else {
                s.toggle_queue();
            }
        });
        rt.frame(0.);
        let press = browse::tests::type_key;
        // At once, and again when the change is over.
        for _ in 0..2 {
            press(&mut rt, Key::Down, Mods::ALT);
            press(&mut rt, Key::Command('a'), Mods::CMD);
            assert_eq!(browse::playlist(&rt.state), Some(&rows), "{page:?}");
            let picks = rt.state.playlists.selection.visible(&source, None);
            assert_eq!(picks, [1], "{page:?}");
            rt.frame(1.);
        }
        assert!(rt.find("playlist-selection").is_none(), "{page:?}");
        press(&mut rt, Key::Escape, Mods::NONE);
        assert_eq!(rt.state.page, Page::List);
        assert!(!rt.state.queue_sheet_open());
        assert!(rt.find("playlist-selection").is_some(), "{page:?}");
        press(&mut rt, Key::Down, Mods::ALT);
        let picks = rt.state.playlists.selection.visible(&source, None);
        assert_eq!(picks, [2], "{page:?}");
    }
}

#[cfg(feature = "probe")]
#[test]
fn a_removal_confirmed_under_the_song_is_gone_on_return() {
    let mut s = crate::probe::start("playlist", true).unwrap();
    let mut rows = browse::playlist(&s).unwrap().clone();
    let playlist = rows.summary.id.clone();
    let entry = rows.entries.remove(0).unwrap();
    rows.tracks.remove(0);
    // An earlier visit asked for it, so this one still shows the row.
    s.transport.catalog.removing(900, &playlist, vec![entry]);
    s.navigate(Page::NowPlaying);
    let pending = PendingRemovalState {
        id: 900,
        playlist,
        count: 1,
        hold: std::time::Duration::from_secs(5),
    };
    event(
        &mut s,
        &UiEvent::Playlist(PlaylistEvent::PendingRemoval(Some(pending))),
    );
    s.back();
    assert_eq!(browse::playlist(&s), Some(&rows));
}

#[test]
fn selection_follows_visible_order_and_expires_on_a_new_visit() {
    let source = Arc::new(Source::Unreachable);
    let next = Arc::new(Source::Unreachable);
    let mut picked = Selection::default();
    for i in [3, 0, 1] {
        picked = picked.pick(&source, None, 4, 0, i, Mods::CTRL);
    }
    assert_eq!(picked.visible(&source, None), [0, 1, 3]);
    assert_eq!(picked.visible(&source, Some(&[3, 2, 0])), [3, 0]);
    assert!(picked.visible(&next, None).is_empty());
    picked = picked.pick(&next, None, 4, 0, 1, Mods::CTRL);
    assert_eq!(picked.visible(&next, None), [1]);
    picked = picked.pick(&next, None, 4, 0, 1, Mods::CTRL);
    assert!(picked.visible(&next, None).is_empty());
}

#[test]
fn shift_picks_visible_occurrences_and_resets_after_sorting() {
    let source = Arc::new(Source::Unreachable);
    let order = Some([3, 0, 4, 2].as_slice());
    let mut picked = Selection::default().pick(&source, order, 5, 1, 0, Mods::NONE);
    picked = picked.pick(&source, order, 5, 1, 2, Mods::SHIFT);
    assert_eq!(picked.visible(&source, order), [0, 4, 2]);
    picked = picked.pick(&source, order, 5, 1, 3, Mods::SHIFT);
    assert_eq!(picked.visible(&source, order), [3, 0]);
    picked = picked.pick(&source, None, 5, 2, 4, Mods::SHIFT);
    assert_eq!(picked.visible(&source, None), [4]);
    picked = picked.pick(&source, None, 5, 2, 1, Mods::NONE);
    assert_eq!(picked.visible(&source, None), [1]);
}

fn summary(id: &str, owned: bool) -> PlaylistSummary {
    PlaylistSummary {
        id: PlaylistId(id.into()),
        title: id.into(),
        author: None,
        count: None,
        views: None,
        avatar: None,
        thumbnail: None,
        web_only: false,
        owned,
    }
}

#[cfg(feature = "probe")]
#[test]
fn song_picker_wraps_over_virtual_rows_and_back() {
    use rune::tooling::HeadlessScopeGuard;
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("now-playing", true).unwrap();
    let mut rt = crate::browse::tests::still(s, (1100., 760.));
    crate::lyrics::open_song_menu(&mut rt);
    menus::tests::all_lists(&mut rt);
    rt.update(|s, tx| {
        // Supersede any outstanding library request with a long destination list.
        seed_picker(
            s,
            (0..100).map(|i| summary(&format!("PL{i}"), true)).collect(),
        );
        tx.focus("picker-back", true);
    });
    rt.frame(0.);
    let first = "destination:PL0";
    let last = "destination:PL99";
    for (key, focus) in [
        (Key::Up, last),
        (Key::Down, "picker-back"),
        (Key::Down, "destination-new"),
        (Key::Down, first),
        (Key::End, last),
        (Key::Home, "picker-back"),
        (Key::Tab, "actions-dismiss"),
        (Key::Tab, "destination-new"),
    ] {
        rt.key(key.clone().into());
        rt.key_up(key.into());
        rt.frame(0.);
        rt.settle_all();
        assert_eq!(rt.presented_focus_key(), Some(focus));
    }

    // The fixed first option can scroll away while it still has focus.
    let (x, y) = rt.find("playlist-destinations").unwrap();
    rt.wheel(x, y, -800.);
    rt.frame(0.);
    rt.settle_all();
    assert!(rt.scroll_offset_f64("playlist-destinations").unwrap().1 > 52.);
    crate::probe::press(&mut rt, Key::Enter);
    rt.settle_all();
    assert_eq!(rt.presented_focus_key(), Some("destination-new"));
    assert_eq!(rt.scroll_offset_f64("playlist-destinations").unwrap().1, 0.);

    crate::probe::press(&mut rt, Key::Down);
    browse::tests::wait_for(&mut rt, "covers", |rt| crate::art::perf_ready(&rt.state));
    let top = rt.presented("playlist-destinations").unwrap().0[1];
    let loads = |s: &mut State, on| s.player.as_mut().unwrap().loading = on;
    for with_key in [false, true] {
        rt.update(|s, _| loads(s, with_key));
        rt.wheel(x, y, -110.);
        rt.frame(0.);
        rt.settle_all();
        assert!(rt.presented(first).unwrap().0[1] < top);
        if with_key {
            // The song is there in the frame of the key, and its spinner goes.
            rt.state.post().send(move |s| loads(s, false));
        }
        crate::probe::press(&mut rt, Key::Enter);
        rt.settle_all();
        assert_eq!(rt.presented_focus_key(), Some(first), "{with_key}");
        assert!(rt.presented(first).unwrap().0[1] >= top);
    }
    rt.wheel(x, y, -1500.);
    rt.frame(0.);
    rt.settle_all();
    assert!(rt.presented(first).is_none());
    crate::probe::press(&mut rt, Key::Enter);
    rt.settle_all();
    assert_eq!(rt.presented_focus_key(), Some(first));
    assert!(rt.presented(first).unwrap().0[1] >= top);

    // A partial answer leaves the retry after all the known destinations.
    rt.update(|s, _| {
        let dialog = s.playlists.dialog.as_mut().unwrap();
        dialog.refreshing = false;
        dialog.library.as_mut().unwrap().complete = false;
    });
    rt.frame(0.);
    for (key, focus) in [(Key::End, "playlist-retry"), (Key::Up, last)] {
        crate::probe::press(&mut rt, key);
        rt.settle_all();
        assert_eq!(rt.presented_focus_key(), Some(focus));
    }

    // It is as high as its rows, up to its most.
    let panel = |rt: &rune::Runtime<State>| rt.presented("actions-panel").unwrap().0;
    let [_, _, _, most] = panel(&rt);
    rt.update(|s, _| {
        let d = s.playlists.dialog.take().unwrap();
        cache_picker(s, 3);
        drop(s.hold_reply(|s| show(s, d.source, d.mode, "")));
    });
    rt.frame(0.);
    rt.settle_all();
    let last = "destination:PL2";
    let ([_, y, _, row], [_, top, _, high]) = (rt.presented(last).unwrap().0, panel(&rt));
    let under = top + high - y - row;
    assert!(
        high < most && (8. ..24.).contains(&under),
        "{high} of {most}, {under} under"
    );
}

#[test]
fn destination_picker_excludes_follows_and_special_lists() {
    assert!(destination(&summary("PLmine", true)));
    assert!(!destination(&summary("PLsaved", false)));
    for id in ["VLLM", "SE", "RDPN", "MPSPshow"] {
        assert!(!destination(&summary(id, true)));
    }
}

#[cfg(feature = "probe")]
#[test]
fn sidebar_refresh_between_end_and_up_cannot_turn_rename_into_delete() {
    use crate::probe::press;
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("home-returning", true).unwrap();
    let load = |s: &mut State, owned| {
        let rows = [featherplay_ytm::HomeItem::Playlist(summary(
            "PLmine", owned,
        ))];
        crate::home::library(
            &mut s.home,
            &rows,
            featherplay_store::LibraryList::Playlists,
        );
    };
    load(&mut s, true);
    let mut rt = browse::tests::window(s, (1280., 800.));
    for _ in 0..4 {
        rt.frame(0.1);
    }
    let (x, y) = rt.find("sidebar-row-0-playlist:PLmine").unwrap();
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.1);
    assert!(rt.find("sidebar-menu").is_some());
    press(&mut rt, Key::End);
    assert_eq!(rt.presented_focus_key(), Some("sidebar-delete"));
    // Two library reads disagree. Losing the focused row would return focus
    // to Play, where Up wraps around to Delete.
    for owned in [false, true] {
        rt.update(|s, _| load(s, owned));
        rt.frame(0.016);
    }
    press(&mut rt, Key::Up);
    assert_eq!(rt.presented_focus_key(), Some("sidebar-rename"));
    press(&mut rt, Key::Enter);
    assert_eq!(rt.presented_focus_key(), Some("playlist-name"));
    press(&mut rt, Key::Escape);
    assert!(!dialog_open(&rt.state));

    // A saved playlist must not acquire Delete while its menu is open.
    rt.update(|s, _| load(s, false));
    rt.frame(0.25);
    rt.frame(0.25);
    let (x, y) = rt.find("sidebar-row-0-playlist:PLmine").unwrap();
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.1);
    press(&mut rt, Key::End);
    assert_eq!(rt.presented_focus_key(), Some("sidebar-remove"));
    rt.update(|s, _| load(s, true));
    rt.frame(0.016);
    assert!(rt.find("sidebar-delete").is_none());
    press(&mut rt, Key::Enter);
    assert_eq!(rt.presented_focus_key(), Some("sidebar-remove"));
    assert!(!dialog_open(&rt.state));
    press(&mut rt, Key::Escape);
    assert!(rt.find("sidebar-menu").is_none());
}

#[cfg(feature = "probe")]
#[test]
fn sidebar_playlist_edits_confirm_the_current_library_target_without_opening_it() {
    use featherplay_store::LibraryList;
    use featherplay_ytm::HomeItem;
    use rune::{Env, Runtime, tooling::HeadlessScopeGuard};
    use std::time::{Duration, Instant};

    fn open(rt: &mut Runtime<State>, key: &str) {
        let (x, y) = rt.find(key).unwrap();
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(0.);
        assert!(rt.find("sidebar-menu").is_some());
    }

    fn wait(rt: &mut Runtime<State>, id: &str, expected: Option<(&str, bool)>) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while rt.state.home.sidebar_playlist(id) != expected {
            assert!(Instant::now() < deadline, "waiting for {id}");
            std::thread::park_timeout(Duration::from_millis(2));
            // What leaves meanwhile must not get further for a slow answer.
            rt.frame(0.);
        }
        assert_eq!(rt.state.page, Page::Home);
    }

    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("home-returning", true).unwrap();
    let mut mine = summary("VLPLmine", true);
    mine.title = "𝙍𝙤𝙖𝙙 𝙩𝙧𝙞𝙥".into();
    s.transport
        .catalog
        .fixtures()
        .unwrap()
        .answer_playlist_head(Ok(mine.clone()));
    let rows = [
        HomeItem::Playlist(mine),
        HomeItem::Playlist(summary("PLsaved", false)),
    ];
    crate::home::library(&mut s.home, &rows, LibraryList::Playlists);
    let mut rt = crate::shell::app(s).headless_runtime((1280., 800.), Env::new(true, 1.));
    // These take the place of other rows, and come in.
    for _ in 0..4 {
        rt.frame(0.1);
    }
    let first = "sidebar-row-0-playlist:PLmine";
    open(&mut rt, first);
    assert!(rt.find("sidebar-remove").is_none());
    let ([_, top, _, h], _) = rt.presented("sidebar-menu").unwrap();
    let ([_, y, _, row], _) = rt.presented("sidebar-delete").unwrap();
    assert!(
        top >= 0. && y + row <= top + h && top + h <= 800.,
        "panel top {top}, height {h}, Delete top {y}, height {row}"
    );
    // The short sidebar remounts this menu. Keep the same command focused.
    crate::probe::press(&mut rt, Key::Down);
    assert_eq!(rt.presented_focus_key(), Some("sidebar-shuffle"));
    // The full menu cannot fit at 150% in a 600-point window. The wheel
    // and a wrap from Play to Delete must both reach the last command.
    rt.set_viewport((1045., 400.), 1.);
    rt.frame(0.);
    assert_eq!(rt.presented_focus_key(), Some("sidebar-shuffle"));
    rt.settle_all();
    rt.frame(0.);
    let [x, y, w, h] = rt.presented("sidebar-menu").unwrap().0;
    assert!(
        y >= crate::chrome::BELOW && y + h <= 400.,
        "menu at {y}, height {h}"
    );
    let before = rt.presented("sidebar-delete").unwrap().0[1];
    rt.wheel(x + w * 0.5, y + h * 0.5, -180.);
    rt.frame(0.);
    rt.settle_all();
    assert!(rt.presented("sidebar-delete").unwrap().0[1] < before);
    rt.update(|_, tx| tx.focus("sidebar-play", true));
    rt.frame(0.);
    for (direction, key) in [(Key::Up, "sidebar-delete"), (Key::Down, "sidebar-play")] {
        crate::probe::press(&mut rt, direction);
        rt.settle_all();
        assert_eq!(rt.presented_focus_key(), Some(key));
        let [_, top, _, high] = rt.presented(key).unwrap().0;
        assert!(top >= y && top + high <= y + h, "{key} at {top}");
    }
    rt.set_viewport((1045., 510.), 1.);
    rt.frame(0.);
    crate::probe::press(&mut rt, Key::Up);
    rt.frame(0.);
    #[track_caller]
    fn visible(rt: &Runtime<State>, key: &str) -> bool {
        assert_eq!(rt.presented_focus_key(), Some(key));
        let [_, y, _, h] = rt.presented("sidebar-menu-rows").unwrap().0;
        let [_, top, _, high] = rt.presented(key).unwrap().0;
        top >= y && top + high <= y + h
    }
    assert!(visible(&rt, "sidebar-delete"));
    rt.set_viewport((1045., 400.), 1.);
    rt.frame(0.);
    // The resized layout requests the reveal for the next frame.
    rt.frame(0.);
    assert!(visible(&rt, "sidebar-delete"), "Delete after shrinking");
    for key in [Key::Enter, Key::Text(" ".into())] {
        rt.wheel(x + w * 0.5, y + h * 0.5, 180.);
        rt.frame(0.);
        rt.frame(0.);
        assert!(!visible(&rt, "sidebar-delete"), "before {key:?}");
        crate::probe::press(&mut rt, key.clone());
        rt.frame(0.);
        assert!(
            !dialog_open(&rt.state) && visible(&rt, "sidebar-delete"),
            "after {key:?}"
        );
    }
    // A screen reader can ask for focus again on the same row.
    rt.wheel(x + w * 0.5, y + h * 0.5, 150.);
    rt.frame(0.);
    rt.frame(0.);
    assert!(!visible(&rt, "sidebar-delete"));
    assert!(rt.accessibility_action("sidebar-delete", rune::a11y::Action::Focus, None));
    rt.frame(0.);
    rt.frame(0.);
    assert!(
        visible(&rt, "sidebar-delete"),
        "Delete after accessibility focus"
    );
    assert!(rt.accessibility_action("sidebar-play", rune::a11y::Action::Focus, None));
    rt.frame(0.);
    rt.frame(0.);
    assert!(visible(&rt, "sidebar-play"));
    rt.update(|_, tx| tx.focus("sidebar-delete", true));
    rt.frame(0.);
    rt.frame(0.);
    assert!(
        visible(&rt, "sidebar-delete"),
        "Delete after programmatic focus"
    );
    // A press on the part of a row that shows doesn't move it away.
    rt.update(|_, tx| tx.focus("sidebar-play", true));
    let [left, top, wide, high] = rt.presented("sidebar-menu-rows").unwrap().0;
    let foot = top + high;
    let cut = |rt: &Runtime<State>| {
        let [_, y, _, h] = rt.presented("sidebar-delete").unwrap().0;
        (y < foot - 6. && y + h > foot + 6.).then_some(y)
    };
    let row = (0..60).find_map(|_| {
        rt.wheel(left + wide * 0.5, top + high * 0.5, -7.);
        rt.frame(0.);
        rt.frame(0.);
        cut(&rt)
    });
    let at = (left + wide * 0.5, (row.unwrap() + foot) * 0.5);
    rt.pointer_move(at.0, at.1);
    rt.pointer_down(at.0, at.1);
    rt.frame(0.);
    rt.frame(0.);
    assert_eq!(cut(&rt), row, "the row moved under the pointer");
    rt.pointer_up(at.0, at.1);
    rt.frame(0.);
    assert_eq!(rt.presented_focus_key(), Some("playlist-keep"));
    crate::probe::press(&mut rt, Key::Escape);
    rt.set_viewport((1280., 800.), 1.);
    rt.frame(0.);
    open(&mut rt, first);
    rt.set_viewport((1045., 400.), 1.);
    rt.frame(0.);
    rt.settle_all();
    assert!(visible(&rt, "sidebar-play"));
    assert!(rt.presented("sidebar-delete").unwrap().0[1] > y + h);
    // End and Enter arrive before the first frame showing Delete. Home no longer changes, which
    // would move the places where Rune looks up what was drawn.
    browse::tests::wait_for(&mut rt, "Home", |rt| {
        crate::home::settled(&rt.state) && crate::art::perf_ready(&rt.state)
    });
    rt.key(Key::End.into());
    rt.key_up(Key::End.into());
    crate::probe::press(&mut rt, Key::Enter);
    rt.frame(0.);
    assert!(!dialog_open(&rt.state) && visible(&rt, "sidebar-delete"));
    crate::probe::press(&mut rt, Key::Enter);
    assert_eq!(rt.presented_focus_key(), Some("playlist-keep"));
    crate::probe::press(&mut rt, Key::Escape);
    rt.set_viewport((1280., 800.), 1.);
    rt.frame(0.);
    rt.settle_all();
    open(&mut rt, first);
    rt.click("sidebar-pin");
    open(&mut rt, first);
    assert!(rt.find("sidebar-unpin").is_some());
    rt.click("sidebar-rename");
    assert_eq!(rt.state.playlists.draft.text.trim(), "𝙍𝙤𝙖𝙙 𝙩𝙧𝙞𝙥");
    rt.update(|s, _| s.playlists.draft = TextEdit::new("   "));
    rt.click("playlist-submit");
    assert!(dialog_open(&rt.state));
    rt.update(|s, _| s.playlists.draft = TextEdit::new("  New name  "));
    rt.click("playlist-submit");
    wait(&mut rt, "PLmine", Some(("New name", true)));
    // The form is still leaving when the card can be read.
    for _ in 0..4 {
        rt.frame(1. / 60.);
    }
    assert!(rt.presented("playlist-leaving").is_some());
    assert!(
        crate::messages::read(&rt)
            .unwrap()
            .contains("Playlist renamed")
    );
    rt.click("notice-act");
    wait(&mut rt, "PLmine", Some(("𝙍𝙤𝙖𝙙 𝙩𝙧𝙞𝙥", true)));

    open(&mut rt, first);
    assert!(rt.accessibility_action("sidebar-delete", rune::a11y::Action::Click, None));
    rt.frame(0.);
    assert!(rt.find("playlist-delete-confirm").is_some());
    assert_eq!(rt.presented_focus_key(), Some("playlist-keep"));
    rt.key(Key::Escape.into());
    rt.key_up(Key::Escape.into());
    rt.frame(0.);
    assert!(!dialog_open(&rt.state));
    assert!(rt.state.home.sidebar_playlist("PLmine").is_some());

    open(&mut rt, "sidebar-row-0-playlist:PLsaved");
    assert!(rt.find("sidebar-rename").is_none() && rt.find("sidebar-delete").is_none());
    rt.click("sidebar-remove");
    wait(&mut rt, "PLsaved", None);
    open(&mut rt, first);
    rt.click("sidebar-delete");
    rt.click("playlist-delete-confirm");
    wait(&mut rt, "PLmine", None);

    open(&mut rt, "liked-songs");
    for key in [
        "sidebar-play",
        "sidebar-shuffle",
        "sidebar-next",
        "sidebar-queue",
        "sidebar-link",
    ] {
        assert!(rt.find(key).is_some(), "{key}");
    }
    for key in [
        "sidebar-radio",
        "sidebar-pin",
        "sidebar-delete",
        "sidebar-rename",
        "sidebar-remove",
    ] {
        assert!(rt.find(key).is_none(), "{key}");
    }
    // Enter still works immediately on the opening selection.
    assert_eq!(rt.presented_focus_key(), Some("sidebar-play"));
    crate::probe::press(&mut rt, Key::Enter);
    assert!(rt.find("sidebar-menu").is_none());
}

#[cfg(feature = "probe")]
#[test]
fn sidebar_delete_expires_when_ownership_changes_under_the_confirmation() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    use featherplay_store::LibraryList;
    use featherplay_ytm::HomeItem;
    let mut s = crate::probe::start("home-returning", true).unwrap();
    let load = |s: &mut State, owned| {
        let rows = [HomeItem::Playlist(summary("PLmine", owned))];
        crate::home::library(&mut s.home, &rows, LibraryList::Playlists);
    };
    load(&mut s, true);
    sidebar_edit(&mut s, "PLmine", true);
    load(&mut s, false);
    s.transport
        .catalog
        .fixtures()
        .unwrap()
        .answer_playlist_head(Ok(summary("PLmine", false)));
    let mut rt = browse::tests::still(s, (1100., 760.));
    rt.click("playlist-delete-confirm");
    rt.frame(0.);
    probe_wait(&mut rt, |s| !editing(s, "PLmine"));
    assert!(!rt.state.browse.saves.gone("PLmine"));
    assert!(rt.state.said().unwrap().contains("don't own"));
}

#[test]
fn removals_name_occurrences_and_never_partially_submit_a_selection() {
    let track = Track {
        id: TrackId("repeat".into()),
        title: String::new(),
        artists: vec![],
        album: None,
        duration: None,
        video_type: VideoType::Song,
        thumbnail: None,
        like: LikeStatus::Indifferent,
        like_known: false,
        episode: None,
        counterpart: None,
        library: None,
        explicit: false,
    };
    let mut p = Playlist {
        summary: summary("PLmine", true),
        tracks: vec![track; 3],
        pages: 1,
        show_order: None,
        from_show_card: false,
        missing_shelf: false,
        entries: vec![Some(EntryId("a".into())), None, Some(EntryId("b".into()))],
        added: vec![],
        gone: 0,
        gone_at: vec![],
        editable: true,
        privacy: None,
        saved: None,
    };
    let removed = removals(&p, &[2, 0]).unwrap();
    assert_eq!(removed[0].entry.0, "b");
    assert_eq!(removed[1].entry.0, "a");
    assert_eq!(removed[0].track, removed[1].track);
    assert!(removals(&p, &[0, 1]).is_none());
    assert!(removals(&p, &[0, 3]).is_none());
    p.editable = false;
    assert!(removals(&p, &[0]).is_none());
}

/// A form, a question about a list and the picker all stand in one place, and
/// what a form says stays on it until it is gone.
#[cfg(feature = "probe")]
#[test]
fn what_is_asked_stands_over_the_bar_and_keeps_its_words_while_it_leaves() {
    use rune::{Env, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    for (what, key) in [
        ("rename", "playlist-ground"),
        ("make", "playlist-ground"),
        ("delete", "actions-panel"),
        ("add", "actions-panel"),
    ] {
        let mut s = crate::probe::start("still-library", true).unwrap();
        s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
        preview(&mut s, what, "").unwrap();
        let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), Env::new(true, 1.));
        for _ in 0..90 {
            rt.frame(1. / 60.);
        }
        let [_, y, _, h] = rt.presented(key).unwrap().0;
        let middle = rt.state.wheel.bar_top.get() * 0.5;
        assert!(middle < 360., "no bar: {middle}");
        assert!(
            (y + h * 0.5 - middle).abs() <= 1.,
            "{what}: {y} {h} {middle}"
        );
        if key != "playlist-ground" {
            continue;
        }
        let words = |rt: &rune::Runtime<State>| -> Vec<_> {
            let all = rt.elements().into_iter();
            all.filter(|e| e.path.contains("playlist-sheet"))
                .filter_map(|e| e.text)
                .collect()
        };
        let stood = words(&rt);
        assert!(stood.len() > 3, "{stood:?}");
        rt.update(|s, _| _ = menus::close(s));
        rt.frame(1. / 60.);
        assert!(rt.state.playlists.dialog.is_none());
        assert_eq!(words(&rt), stood, "{what} said something else");
    }
}

#[cfg(feature = "probe")]
fn seed_picker(s: &mut State, rows: Vec<PlaylistSummary>) {
    s.playlists.revision += 1;
    s.playlists.dialog.as_mut().unwrap().library = None;
    destinations_read(
        s,
        s.playlists.revision,
        std::time::Instant::now(),
        Ok(LibraryRead::complete(rows)),
    );
}

/// The dialog for `ids` over a page, with this many own playlists, and the second of them.
#[cfg(feature = "probe")]
fn adding(ids: &[&str]) -> (rune::Runtime<State>, PlaylistId) {
    let s = crate::probe::start("playlist", true).unwrap();
    let some = s.transport.catalog.fixtures().unwrap().library_songs();
    let some = some.unwrap().swap_remove(0);
    let named = |id: &&str| Track {
        id: TrackId((*id).into()),
        ..some.clone()
    };
    let songs = ids.iter().map(named).collect();
    let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), rune::Env::new(true, 1.));
    rt.set_system_reduced_motion(true);
    rt.update(move |s, _| {
        let source = s.source();
        add(s, source, songs);
        seed_picker(
            s,
            (0..3).map(|i| summary(&format!("PL{i}"), true)).collect(),
        );
    });
    // The offline library knows of none.
    probe_wait(&mut rt, |s| s.playlists.marks.seen() > 0);
    rt.frame(0.);
    (rt, PlaylistId("PL1".into()))
}

#[cfg(feature = "probe")]
fn choose(rt: &mut rune::Runtime<State>, index: usize) {
    let dialog = rt.state.playlists.dialog.as_ref().unwrap();
    let row = dialog::destination_key(&dialog.library.as_ref().unwrap().rows[index]);
    let [x, y, w, h] = rt.presented(&row).unwrap().0;
    rt.pointer_move(x + w * 0.5, y + h * 0.5);
    rt.pointer_down(x + w * 0.5, y + h * 0.5);
    rt.pointer_up(x + w * 0.5, y + h * 0.5);
    rt.frame(0.);
}

/// What the offline library was given for this playlist.
#[cfg(feature = "probe")]
fn written(s: &State, list: &str) -> Vec<String> {
    let fixtures = s.transport.catalog.fixtures().unwrap();
    let added = fixtures.added(&PlaylistId(list.into())).into_iter();
    added.map(|id| id.0).collect()
}

#[cfg(feature = "probe")]
fn id(id: &str) -> TrackId {
    TrackId(id.into())
}

#[cfg(feature = "probe")]
#[test]
fn a_playlist_that_has_the_song_is_only_told_of_and_another_can_be_chosen() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, list) = adding(&["song"]);
    rt.update(|s, _| marks::preview(s, vec![(list, Holds::All)]));
    rt.frame(0.);
    let name = "PL1, already added";
    assert!(rt.find_by_role("button", name).is_ok(), "nothing says so");
    choose(&mut rt, 1);
    assert!(dialog_open(&rt.state), "another can't be chosen");
    assert_eq!(rt.state.said(), None, "said twice");
    let lines: Vec<_> = rt
        .take_announcements()
        .into_iter()
        .map(|(line, _)| line)
        .collect();
    assert_eq!(lines, ["Already in PL1"]);
    let one = PlaylistId("PL1".into());
    assert!(rt.state.playlists.marks.tells(&one));
    for _ in 0..3 {
        rt.frame(1.);
    }
    assert!(!rt.state.playlists.marks.tells(&one), "it says so for ever");
    choose(&mut rt, 0);
    assert!(!dialog_open(&rt.state));
    probe_wait(&mut rt, |s| s.said().is_some());
    let said = rt.state.said().unwrap();
    assert!(said.ends_with(": Saved to PL0"), "{said}");
    assert_eq!(written(&rt.state, "PL0"), ["song"]);
    assert_eq!(written(&rt.state, "PL1").len(), 0);
    // The service is late with it, and Undo takes it away.
    let first = PlaylistId("PL0".into());
    assert_eq!(rt.state.playlists.marks.of(&first), Some(Holds::All));
    rt.state.playlists.marks.went(&first, [id("song")]);
    assert_eq!(rt.state.playlists.marks.of(&first), None);
}

#[cfg(feature = "probe")]
#[test]
fn an_answer_for_other_songs_and_one_that_cannot_be_read_mark_nothing() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, list) = adding(&["before"]);
    let before = rt.state.playlists.marks.asked();
    rt.update(|s, _| {
        let source = s.source();
        let mut now = s.transport.catalog.fixtures().unwrap().library_songs();
        let now = now.as_mut().unwrap().swap_remove(0);
        marks::ask(s, &source, &[now]);
        marks::answered(s, before, Ok(vec![vec![list.clone()]]));
        assert_eq!(s.playlists.marks.of(&list), None, "an earlier answer");
        let refused = featherplay_ytm::ApiError::Parse("no playlists to add to".into());
        marks::answered(s, s.playlists.marks.asked(), Err(refused));
        assert_eq!(s.playlists.marks.of(&list), None);
    });
    rt.frame(0.);
    assert!(dialog_open(&rt.state));
    assert_eq!(rt.state.said(), None);
}

#[cfg(feature = "probe")]
fn saves_but_one(rt: &mut rune::Runtime<State>) {
    choose(rt, 1);
    probe_wait(rt, |s| s.said().is_some());
    let said = rt.state.said().unwrap();
    assert!(
        said.ends_with(": Saved to PL1. 1 song was already there"),
        "{said}"
    );
}

#[cfg(feature = "probe")]
#[test]
fn a_playlist_with_some_of_the_songs_gets_only_the_others() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, list) = adding(&["there", "other"]);
    rt.update(|s, _| marks::preview(s, vec![(list, Holds::Some)]));
    rt.frame(0.);
    saves_but_one(&mut rt);
    assert_eq!(written(&rt.state, "PL1"), ["other"]);
}

/// The account lists a video with another id, so the list that is read doesn't name it. The
/// others go in all the same, and nothing is said to be there that isn't.
#[cfg(feature = "probe")]
#[test]
fn one_song_that_is_there_under_another_id_does_not_keep_the_others_out() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let songs = ["one", "video", "two", "three"];
    let (mut rt, list) = adding(&songs);
    let source = rt.state.source();
    let first = [id("video")];
    let there = rt.state.transport.runtime.clone();
    there
        .block_on(source.add_to_playlist(&list, &first))
        .unwrap();
    saves_but_one(&mut rt);
    assert_eq!(
        written(&rt.state, "PL1"),
        ["video", "one", "two", "three"],
        "in their order, each once"
    );
    assert_eq!(rt.state.playlists.marks.of(&list), Some(Holds::All));
}

/// The service is late with what was done here. That counts for a minute, and not longer.
#[cfg(feature = "probe")]
#[test]
fn what_was_done_here_counts_over_an_answer_that_cannot_know_it_yet() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, list) = adding(&["a", "b"]);
    let new = PlaylistId("PL2".into());
    let marks = &mut rt.state.playlists.marks;
    // Both came with a new playlist, and one was taken out of the other.
    marks.came(&new, ["a", "b"].map(id));
    marks.went(&list, [id("a")]);
    rt.update(|s, _| marks::preview(s, vec![(list.clone(), Holds::All)]));
    let marks = &mut rt.state.playlists.marks;
    assert_eq!(marks.of(&new), Some(Holds::All));
    assert_eq!(marks.of(&list), Some(Holds::Some));
    marks.later(marks::LATE * 5);
    assert_eq!(marks.of(&new), None);
    assert_eq!(marks.of(&list), Some(Holds::All));
}

/// A video that was put in is listed as its song, with another id. So nobody knows whether it
/// is the one that was taken out, and a mark could be wrong.
#[cfg(feature = "probe")]
#[test]
fn a_video_has_no_mark_after_something_was_taken_out() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, list) = adding(&["song"]);
    for (kind, there) in [
        (VideoType::Song, Some(Holds::All)),
        (VideoType::MusicVideo, None),
    ] {
        rt.update(|s, _| {
            s.playlists.marks = s.playlists.marks.cleared();
            let source = s.source();
            let mut song = s.transport.catalog.fixtures().unwrap().library_songs();
            let mut song = song.as_mut().unwrap().swap_remove(0);
            song.id = id("not on the page");
            song.video_type = kind;
            marks::ask(s, &source, &[song.clone()]);
            marks::preview(s, vec![(list.clone(), Holds::All)]);
            assert_eq!(s.playlists.marks.of(&list), Some(Holds::All));
            s.playlists
                .marks
                .leaves(7, &list, "List".into(), vec![id("listed")]);
            assert_eq!(s.playlists.marks.of(&list), there, "on its way out");
            s.playlists.marks.settled(7);
            s.playlists.marks.went(&list, [id("listed")]);
            assert_eq!(s.playlists.marks.of(&list), there);
            s.playlists.marks.came(&list, [song.id]);
            assert_eq!(s.playlists.marks.of(&list), Some(Holds::All));
        });
    }
}

/// The account lists a video that was put in as its song, and the service doesn't know it by
/// that id. A page that was just read shows it.
#[cfg(feature = "probe")]
#[test]
fn a_song_on_a_page_that_was_read_is_in_that_playlist() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, _) = adding(&["song"]);
    rt.update(|s, _| {
        let page = browse::playlist(s).unwrap();
        let (list, song) = (page.summary.id.clone(), page.tracks[1].clone());
        let source = s.source();
        marks::ask(s, &source, std::slice::from_ref(&song));
        marks::preview(s, vec![]);
        assert_eq!(s.playlists.marks.of(&list), Some(Holds::All));
        s.playlists.marks.went(&list, [song.id.clone()]);
        assert_eq!(s.playlists.marks.of(&list), None, "it was taken out since");
        // An edit makes what was read old.
        s.playlists.marks = s.playlists.marks.cleared();
        s.browse.forget_playlist(&list);
        marks::ask(s, &source, &[song]);
        marks::preview(s, vec![]);
        assert_eq!(s.playlists.marks.of(&list), None);
    });
}

#[cfg(feature = "probe")]
#[test]
fn lists_with_checks_open_and_kept_pages_for_several_songs() {
    let mut s = crate::probe::start("playlist", true).unwrap();
    let page = browse::playlist(&s).unwrap();
    let list_id = page.summary.id.clone();
    let bare = bare_playlist_id(&list_id.0).to_owned();
    let (t0, t1, missing) = (
        page.tracks[0].id.clone(),
        page.tracks[1].id.clone(),
        id("not-on-any-page"),
    );
    let expected = vec![
        HashSet::from([bare.clone()]),
        HashSet::from([bare]),
        HashSet::new(),
    ];
    assert!(s.browse.lists_with(&[]).is_empty());
    assert_eq!(s.browse.lists_with(&[&t0, &t1, &missing]), expected);
    // Navigating away moves the whole playlist page into Back/Forward history.
    browse::library(&mut s);
    crate::probe::wait(&mut s, browse::perf_ready).unwrap();
    assert_eq!(s.browse.lists_with(&[&t0, &t1, &missing]), expected);
    s.browse.forget_playlist(&list_id);
    assert_eq!(
        s.browse.lists_with(&[&t0, &t1]),
        vec![HashSet::new(), HashSet::new()]
    );
}

/// Taken out on the page, where Undo can still bring it back: it would be refused now, and
/// then be gone.
#[cfg(feature = "probe")]
#[test]
fn a_song_on_its_way_out_is_added_after_it_is_gone() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let (mut rt, list) = adding(&["song"]);
    rt.update(|s, _| {
        marks::preview(s, vec![(list.clone(), Holds::All)]);
        s.playlists
            .marks
            .leaves(7, &list, "List".into(), vec![id("song")]);
    });
    rt.frame(0.);
    choose(&mut rt, 1);
    assert!(!dialog_open(&rt.state), "it said that the song is there");
    rt.update(|s, _| {
        assert_eq!(s.playlists.after.len(), 1, "written too early");
        let gone = PlaylistEvent::RemovalFinished {
            id: 7,
            playlist: list.clone(),
            items: vec![PlaylistRemove {
                entry: featherplay_ytm::EntryId("e".into()),
                track: id("song"),
            }],
            error: None,
        };
        event(s, &UiEvent::Playlist(gone));
    });
    probe_wait(&mut rt, |s| s.said().is_some());
    assert_eq!(written(&rt.state, "PL1"), ["song"]);
    assert_eq!(rt.state.playlists.marks.of(&list), Some(Holds::All));
}

#[cfg(feature = "probe")]
fn probe_wait(rt: &mut rune::Runtime<State>, done: impl Fn(&State) -> bool) {
    crate::probe::wait(&mut rt.state, |s| Ok(done(s))).unwrap();
}

#[cfg(feature = "probe")]
#[test]
fn a_new_playlist_with_picks_counts_unnamed_rows_too() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("album", true).unwrap();
    s.playlists.pretend = Some(Arc::new(std::sync::Mutex::new(copy::Book {
        dead: vec![2],
        unnamed: Some(1),
        ..Default::default()
    })));
    let picks = ["a", "b", "c", "d"]
        .map(|id| {
            let mut track = s.browse_visible_song(0).unwrap().clone();
            track.id.0 = id.into();
            track
        })
        .to_vec();
    let source = s.source();
    show(&mut s, source, Mode::Create(picks), "Picks");
    let mut rt = browse::tests::still(s, (1100., 760.));
    rt.click("playlist-submit");
    browse::tests::wait_for(&mut rt, "created", |rt| made(&rt.state, "PLcopy1"));
    let line = rt.state.said().unwrap();
    assert!(line.contains("3 of 4 songs"), "{line}");
    assert!(line.contains("Check which songs are missing."), "{line}");
}

#[cfg(feature = "probe")]
#[test]
fn a_new_playlist_with_picks_keeps_doubles_and_reports_only_checked_counts() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for mute in [false, true] {
        let mut s = crate::probe::start("album", true).unwrap();
        let book = Arc::new(std::sync::Mutex::new(copy::Book {
            dead: vec![1],
            check_failure: mute.then(|| featherplay_ytm::ApiError::Network("no answer".into())),
            ..Default::default()
        }));
        s.playlists.pretend = Some(book.clone());
        let a = s.browse_visible_song(0).unwrap().clone();
        let mut b = a.clone();
        b.id.0.push_str("-other");
        let picks = vec![a.clone(), b.clone(), a.clone()];
        let source = s.source();
        show(&mut s, source, Mode::Create(picks), "Picks");
        let mut rt = browse::tests::still(s, (1100., 760.));
        rt.click("playlist-submit");
        browse::tests::wait_for(&mut rt, "created", |rt| made(&rt.state, "PLcopy1"));
        let book = book.lock().unwrap();
        assert_eq!(book.writes, 2);
        assert_eq!(book.made[0].2, [a.id.clone(), b.id, a.id]);
        let line = rt.state.said().unwrap();
        if mute {
            assert_eq!(line, "Picks: The song count isn't available yet.");
        } else {
            assert!(line.contains("2 of 3 songs"), "{line}");
        }
    }
}

#[cfg(feature = "probe")]
impl State {
    pub(crate) fn hold_copy(&mut self) {
        self.playlists.copying = Some(22);
    }
}
