use std::sync::Mutex;
use std::time::Duration;

use rune::{Env, Runtime, tooling::HeadlessScopeGuard};

use super::*;

#[test]
fn a_copy_notice_cannot_delete_a_song_while_its_reply_is_on_the_way() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, _, songs) = page(Book::default());
    copied(&mut rt);
    let id = PlaylistId("PLcopy1".into());
    let mut extra = songs[0].clone();
    extra.id = TrackId("later".into());
    let reply = rt.state.hold_reply(|s| {
        let name = s.home.sidebar_playlist(&id.0).unwrap().0.to_owned();
        marks::put(s, s.source(), (id.clone(), name), vec![extra], vec![]);
    });
    assert_eq!(
        rt.state.transport.catalog.fixtures().unwrap().added(&id),
        [TrackId("later".into())]
    );
    rt.frame(0.1);
    rt.click("notice-act");
    until(&mut rt, |s| !editing(s, "PLcopy1"));
    assert!(!rt.state.browse.saves.gone("PLcopy1"));
    rt.click("playlist-keep");
    reply(&mut rt.state);
    rt.frame(0.1);
    assert!(rt.state.home.sidebar_playlist("PLcopy1").is_some());
    assert!(rt.find_by_role("button", "Undo").is_ok());
}

#[test]
fn a_copy_with_an_extra_song_asks_to_delete_by_its_current_name() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, book, songs) = page(Book {
        holds: true,
        ..Book::default()
    });
    rt.click("playlist-submit");
    until(&mut rt, |_| !book.lock().unwrap().made.is_empty());
    assert!(rt.state.playlists.copying.is_some());
    book.lock().unwrap().made[0]
        .2
        .push(TrackId("added-by-hand".into()));
    book.lock().unwrap().held = false;
    until(&mut rt, |s| s.playlists.copying.is_none());
    assert!(
        rt.state
            .said()
            .unwrap()
            .contains(&counted(songs.len() + 1, songs.len()))
    );
    let id = PlaylistId("PLcopy1".into());
    rt.update(|s, _| crate::home::playlist_changed(s, &id, Some("After hours")));
    rt.click("notice-act");
    until(&mut rt, |s| !editing(s, "PLcopy1"));
    assert!(!rt.state.browse.saves.gone("PLcopy1"));
    assert!(matches!(&rt.state.playlists.dialog.as_ref().unwrap().mode,
        Mode::Delete(target) if target.id == id && target.title == "After hours"));
}

/// The page of a playlist with doubles in it, and an account that writes down what it gets.
fn page(book: Book) -> (Runtime<State>, Arc<Mutex<Book>>, Vec<Track>) {
    let mut s = crate::probe::start("playlist", true).unwrap();
    let book = Arc::new(Mutex::new(book));
    s.playlists.pretend = Some(book.clone());
    let songs = browse::playlist(&s).unwrap().tracks.clone();
    let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), Env::new(true, 1.));
    rt.set_system_reduced_motion(true);
    rt.frame(0.1);
    rt.click("playlist-tools");
    rt.click("playlist-copy");
    until(&mut rt, |s| asked(s).unwrap().ready() == Ready::Yes);
    (rt, book, songs)
}

fn until(rt: &mut Runtime<State>, done: impl Fn(&State) -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !done(&rt.state) {
        assert!(std::time::Instant::now() < deadline, "it does not come");
        std::thread::park_timeout(Duration::from_millis(2));
        rt.frame(0.02);
    }
    rt.frame(0.1);
}

fn copied(rt: &mut Runtime<State>) -> String {
    rt.click("playlist-submit");
    until(rt, |s| s.playlists.copying.is_none());
    rt.state.said().unwrap()
}

#[test]
fn a_copy_has_the_order_that_was_chosen_and_delete_asks_first() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, book, songs) = page(Book::default());
    let name = rt.state.playlists.draft.text.clone();
    assert!(rt.state.playlists.sheet.has_place());
    rt.click("playlist-order-1");
    let said = copied(&mut rt);
    let n = songs.len();
    assert_eq!(said, format!("{name}: In your library, {n} songs"));
    let back: Vec<_> = songs.iter().rev().map(|song| song.id.clone()).collect();
    let made = (name.clone(), PlaylistPrivacy::Private, back);
    assert_eq!(book.lock().unwrap().made, [made]);
    let new = PlaylistId("PLcopy1".into());
    assert!(rt.state.playlists.created.contains(&new));
    rt.frame(0.5);
    assert_eq!(
        rt.state.home.sidebar_playlist(&new.0),
        Some((name.as_str(), true))
    );
    assert!(rt.find("notice-open").is_some());
    rt.click("notice-open");
    rt.frame(0.5);
    assert_eq!(browse::playlist_id(&rt.state), Some(&new));
    assert!(rt.find_by_role("button", "Delete…").is_ok());
    rt.click("notice-act");
    rt.frame(0.1);
    assert!(rt.state.playlists.created.contains(&new));
    rt.click("playlist-delete-confirm");
    until(&mut rt, |s| !s.playlists.created.contains(&new));
    assert!(rt.state.home.sidebar_playlist(&new.0).is_none());
    let said = rt.state.said().unwrap();
    assert_eq!(said, format!("{name}: Playlist deleted"));
}

/// The number is the one that the playlist has, and a lost answer makes no second one.
#[test]
fn what_did_not_go_well_is_said() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, _, songs) = page(Book {
        dead: vec![0, 2],
        ..Book::default()
    });
    let n = songs.len();
    let said = copied(&mut rt);
    let end = format!("In your library, {} of {n} songs", n - 2);
    assert!(
        said.ends_with(&format!("{end}. Check which songs are missing.")),
        "{said}"
    );
    let (mut rt, book, _) = page(Book {
        loses: Some(1),
        ..Book::default()
    });
    let said = copied(&mut rt);
    assert!(said.contains("The music service didn't answer"), "{said}");
    assert_eq!(book.lock().unwrap().writes, 1);
}

fn interrupted_copy() -> (Runtime<State>, Arc<Mutex<Book>>, Vec<Track>) {
    let (mut rt, book, songs) = page(Book {
        loses: Some(2),
        ..Book::default()
    });
    rt.update(|s, _| {
        crate::home::library(&mut s.home, &[], featherplay_store::LibraryList::Playlists);
        let Songs::Whole(list) = &mut asked_mut(s).unwrap().songs else {
            panic!("the playlist is not ready");
        };
        list.tracks[1] = list.tracks[0].clone();
    });
    let line = copied(&mut rt);
    assert!(line.contains("No reply"), "{line}");
    assert!(rt.state.home.sidebar_playlist("PLcopy1").is_some());
    (rt, book, songs)
}

#[test]
fn resuming_a_copy_never_repeats_an_unanswered_append_or_offers_deletion() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, book, songs) = interrupted_copy();
    rt.click("notice-act");
    until(&mut rt, |s| s.playlists.copying.is_none());
    let rows = rt.state.home.destinations().unwrap();
    assert!(rows.complete && rows.rows.iter().any(|row| row.id.0 == "PLcopy1"));
    rt.update(|s, _| marks::ask(s, &s.source(), &songs[3..4]));
    assert_eq!(marks::of(&rt.state, &PlaylistId("PLcopy1".into())), None);
    let book = book.lock().unwrap();
    assert_eq!(book.writes, 2);
    let count = counted(book.made[0].2.len(), songs.len());
    assert!(rt.state.said().unwrap().contains(&count));
    assert!(rt.find_by_role("button", "Undo").is_err());
    assert!(rt.find_by_role("button", "Delete…").is_err());
}

/// What can't be copied is said before, and a list that did not come whole is not copied.
#[test]
fn a_list_that_is_cut_or_did_not_come_is_told_before_the_copy() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, book, _) = page(Book::default());
    let mut says = |change: fn(&mut Copy)| {
        rt.update(move |s, _| change(asked_mut(s).unwrap()));
        rt.frame(0.1);
        let note = asked(&rt.state).unwrap().note().1;
        assert!(rt.find_by_role("status", &note).is_ok(), "{note}");
        if asked(&rt.state).unwrap().ready() == Ready::Again {
            assert!(rt.find_by_role("button", "Open in browser").is_ok());
        }
        rt.click("playlist-submit");
        (note, dialog_open(&rt.state))
    };
    let (note, stays) = says(|copy| copy.songs = Songs::Come(1200));
    assert_eq!((note.as_str(), stays), ("Reading the songs… 1,200", true));
    // The button reads it again.
    let (note, stays) = says(|copy| copy.songs = Songs::Failed(ApiError::ConsentRequired));
    let failed = "Couldn't read all of the playlist.";
    assert_eq!((note.as_str(), stays), (failed, true));
    until(&mut rt, |s| asked(s).unwrap().ready() == Ready::Yes);
    let mut says = |change: fn(&mut Playlist)| {
        rt.update(move |s, _| {
            let Songs::Whole(p) = &mut asked_mut(s).unwrap().songs else {
                panic!("it is not read");
            };
            change(p);
        });
        asked(&rt.state).unwrap().note().1
    };
    let gone = says(|p| {
        p.gone = 3;
        p.summary.count = Some(p.tracks.len() as u32 + 3);
    });
    assert_eq!(gone, "3 songs no longer play. They are left out.");
    let cut = says(|p| {
        let song = p.tracks[0].clone();
        p.tracks.resize(4997, song);
        (p.pages, p.summary.count) = (50, Some(7240));
    });
    assert_eq!(cut, "Only the first 5,000 of 7,240 songs can be copied.");
    assert_eq!(book.lock().unwrap().writes, 0);
}

/// Each question is one stop for Tab, and what the arrows reach is chosen.
#[test]
fn the_keys_choose_an_order_and_the_reader_hears_which() {
    use rune::Key;
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, _, _) = page(Book::default());
    rt.click("playlist-order-0");
    for (key, at) in [
        (Key::Right, 1),
        (Key::End, 3),
        (Key::Right, 0),
        (Key::Left, 3),
        (Key::Home, 0),
    ] {
        rt.key(key.into());
        rt.frame(0.1);
        let (order, name, _) = ORDERS[at];
        assert_eq!(asked(&rt.state).unwrap().order, order);
        assert!(rt.find_by_role("radio", name).unwrap().focused, "{name}");
        let tree = rt.accessibility_tree();
        let on = tree.nodes.iter().filter_map(|(_, node)| {
            let id = node.author_id()?.strip_prefix("playlist-order-")?;
            (format!("{:?}", node.toggled()) == "Some(True)").then(|| id.to_owned())
        });
        assert_eq!(on.collect::<Vec<_>>(), [at.to_string()]);
    }
    rt.key(Key::Tab.into());
    rt.frame(0.1);
    let tree = rt.accessibility_tree();
    let at = tree.nodes.iter().find(|(id, _)| *id == tree.focus).unwrap();
    assert_eq!(at.1.author_id(), Some("playlist-privacy-0"));
}

/// Escape breaks off a drag and not the question, and a question that goes away takes the
/// drag with it.
#[test]
fn a_drag_that_is_broken_off_chooses_nothing() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, _, _) = page(Book::default());
    let middle = |rt: &Runtime<State>, key: &str| {
        let [x, y, w, h] = rt.presented(key).unwrap().0;
        (x + w * 0.5, y + h * 0.5)
    };
    let (x, y) = middle(&rt, "playlist-order-0");
    let (far, _) = middle(&rt, "playlist-order-2");
    for closes in [false, true] {
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_move(far, y);
        rt.frame(0.1);
        assert!(rt.state.dragged_answer.is_some());
        if closes {
            rt.update(|s, _| s.playlists.dialog = None);
        } else {
            rt.key(rune::Key::Escape.into());
        }
        rt.frame(0.1);
        rt.pointer_up(far, y);
        rt.frame(0.1);
        assert_eq!(rt.state.dragged_answer, None);
        if !closes {
            assert_eq!(asked(&rt.state).unwrap().order, ORDERS[0].0);
        }
    }
}

#[test]
fn a_short_source_needs_a_second_read_before_copying() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, book, _) = page(Book::default());
    rt.update(|s, _| {
        let copy = asked_mut(s).unwrap();
        let Songs::Whole(list) = &mut copy.songs else {
            panic!()
        };
        list.tracks.truncate(1);
        list.summary.count = Some(20);
        list.gone = 0;
        let short = list.clone();
        assert!(copy.ready() == Ready::Again);
        assert_eq!(copy.note().1, "Couldn't read all of the playlist.");
        read(s);
        let copy = asked_mut(s).unwrap();
        copy.songs = Songs::Whole(short);
        assert!(copy.ready() == Ready::Yes);
        assert_eq!(copy.note().1, "You can copy 1 song. The playlist lists 20.");
    });
    assert_eq!(book.lock().unwrap().writes, 0);
}

#[test]
fn a_copy_keeps_its_id_when_the_first_count_cannot_find_it() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, book, _) = page(Book {
        check_failure: Some(ApiError::NotFound),
        ..Default::default()
    });
    rt.update(|s, _| {
        crate::home::library(&mut s.home, &[], featherplay_store::LibraryList::Playlists)
    });
    copied(&mut rt);
    assert_eq!(book.lock().unwrap().made.len(), 1);
    assert!(rt.state.home.sidebar_playlist("PLcopy1").is_some());
    assert!(
        rt.state
            .home
            .destinations()
            .unwrap()
            .rows
            .iter()
            .any(|row| row.id.0 == "PLcopy1")
    );
    assert!(rt.find_by_role("button", "Make a new one").is_err());
}

#[test]
fn a_late_count_on_resume_does_not_offer_another_copy() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, book, _) = interrupted_copy();
    book.lock().unwrap().takes = Duration::from_millis(400);
    rt.click("notice-act");
    until(&mut rt, |s| {
        s.said()
            .is_some_and(|line| line.contains("Checking the playlist"))
    });
    book.lock().unwrap().check_failure = Some(ApiError::NotFound);
    until(&mut rt, |s| s.playlists.copying.is_none());
    assert!(rt.find_by_role("button", "Make a new one").is_err());
    assert!(
        rt.state
            .said()
            .unwrap()
            .contains("The song count isn't available yet.")
    );
}

#[test]
fn a_missing_copy_cannot_take_a_song_from_an_open_picker() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, book, songs) = interrupted_copy();
    book.lock().unwrap().made.clear();
    book.lock().unwrap().takes = Duration::from_millis(400);
    rt.click("notice-act");
    rt.frame(0.);
    rt.update(|s, _| add(s, s.source(), vec![songs[0].clone()]));
    until(&mut rt, |s| {
        !s.playlists.dialog.as_ref().unwrap().refreshing
    });
    until(&mut rt, |s| s.playlists.copying.is_none());
    crate::browse::tests::absent_after_refresh(&mut rt.state, "PLcopy1");
    rt.frame(0.);
    let (x, y) = rt.find("destination:PLcopy1").unwrap();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.);
    assert!(dialog_open(&rt.state));
    assert!(
        rt.state
            .transport
            .catalog
            .fixtures()
            .unwrap()
            .added(&PlaylistId("PLcopy1".into()))
            .is_empty()
    );
}

#[test]
fn a_missing_copy_on_resume_offers_to_make_another() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, book, _) = interrupted_copy();
    book.lock().unwrap().check_failure = Some(ApiError::NotFound);
    rt.click("notice-act");
    until(&mut rt, |s| s.playlists.copying.is_none());
    assert!(rt.find_by_role("button", "Make a new one").is_ok());
    assert_eq!(book.lock().unwrap().writes, 2);
    crate::browse::tests::absent_after_refresh(&mut rt.state, "PLcopy1");
}

#[test]
fn a_late_copy_result_respects_a_confirmed_deletion() {
    after_deletion(None);
}

#[test]
fn a_late_missing_copy_does_not_offer_to_replace_a_deleted_playlist() {
    after_deletion(Some(ApiError::NotFound));
}

fn after_deletion(check_failure: Option<ApiError>) {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, book, _) = page(Book {
        check_failure,
        holds: true,
        ..Book::default()
    });
    rt.click("playlist-submit");
    until(&mut rt, |_| !book.lock().unwrap().made.is_empty());
    assert!(rt.state.playlists.copying.is_some());
    rt.update(|s, _| {
        let mut list = dialog::named("PLcopy1", "Quiet hours copy");
        list.owned = true;
        crate::home::library(
            &mut s.home,
            &[featherplay_ytm::HomeItem::Playlist(list)],
            featherplay_store::LibraryList::Playlists,
        );
        sidebar_edit(s, "PLcopy1", true);
    });
    rt.frame(0.1);
    rt.click("playlist-delete-confirm");
    until(&mut rt, |s| s.browse.saves.gone("PLcopy1"));
    assert!(rt.state.playlists.copying.is_some());
    assert!(rt.state.home.sidebar_playlist("PLcopy1").is_none());
    book.lock().unwrap().held = false;
    until(&mut rt, |s| s.playlists.copying.is_none());
    assert!(rt.state.browse.saves.gone("PLcopy1"));
    assert!(rt.state.home.sidebar_playlist("PLcopy1").is_none());
    assert!(!made(&rt.state, "PLcopy1"));
    assert!(rt.find_by_role("button", "Make a new one").is_err());
    assert!(
        !rt.state
            .said()
            .unwrap_or_default()
            .contains("In your library")
    );
}

#[test]
fn the_final_count_offers_consent_or_sign_in_without_another_write() {
    let _scope = HeadlessScopeGuard::enter();
    let actions = [
        (ApiError::ConsentRequired, "Open in browser"),
        (ApiError::AuthExpired, "Sign in"),
    ]
    .map(|(error, action)| {
        let (mut rt, book, _) = page(Book {
            check_failure: Some(error),
            ..Book::default()
        });
        copied(&mut rt);
        assert!(made(&rt.state, "PLcopy1"));
        assert_eq!(book.lock().unwrap().writes, 1);
        assert!(rt.find_by_role("button", "Add the rest").is_err());
        assert!(rt.find_by_role("button", "Open").is_ok());
        assert!(rt.find_by_role("button", "Undo").is_err());
        assert!(rt.find_by_role("button", "Delete…").is_err());
        rt.find_by_role("button", action).is_ok()
    });
    assert_eq!(actions, [true, true]);
}

#[test]
fn a_partial_ownership_denial_clears_made_and_copy_name_suffix() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, _, _) = page(Book::default());
    copied(&mut rt);
    assert!(made(&rt.state, "PLcopy1"));

    // A partial live library read lists the same playlist as not owned.
    let unowned = PlaylistSummary {
        owned: false,
        web_only: false,
        ..dialog::named("PLcopy1", "Shared list")
    };
    rt.update(|s, tx| {
        let mut items = vec![featherplay_ytm::HomeItem::Playlist(unowned.clone())];
        s.browse.saves.mend_kind(
            featherplay_store::LibraryList::Playlists,
            &mut items,
            std::time::Instant::now(),
            false,
        );
        s.home
            .playlist_cards(&items, false, Some(std::time::Instant::now()));
        assert!(!made(s, "PLcopy1"), "partial denial must clear made");
        let source = s.source();
        ask(s, tx, source, unowned.clone(), (None, false));
    });
    assert_eq!(rt.state.playlists.draft.text, "Shared list");
}
