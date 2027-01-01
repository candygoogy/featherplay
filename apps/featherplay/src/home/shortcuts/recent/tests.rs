use super::super::sidebar::sidebar_key;
use super::*;
use crate::browse::tests::{still, wait_for};
use crate::probe::press;
use rune::{Key, Runtime, tooling::HeadlessScopeGuard};

fn entry(kind: Kind, id: &str) -> Entry {
    Entry::new(kind, id, format!("Name of {id}"))
}

/// One album is pinned. Under it are a playlist and an album that nobody saved, and a
/// playlist that the library has.
fn state() -> State {
    let mut s = crate::probe::start("home-returning", true).unwrap();
    s.settings.sidebar_short = true;
    let lists = s.transport.catalog.fixtures().unwrap();
    let lists = lists.library_playlists().unwrap();
    let kept = Entry::card(&HomeItem::Playlist(lists[0].clone())).unwrap();
    let lists: Vec<_> = lists.into_iter().map(HomeItem::Playlist).collect();
    library(&mut s.home, &lists, LibraryList::Playlists);
    for list in [LibraryList::Albums, LibraryList::Artists] {
        library(&mut s.home, &[], list);
    }
    s.home.shortcuts.stored.recent.clear();
    s.home.shortcuts.stored.record.played.clear();
    s.home.shortcuts.visits = vec![
        entry(Kind::Playlist, "PLheard"),
        entry(Kind::Album, "seen"),
        kept,
    ];
    change(&mut s, entry(Kind::Album, "pin"), Command::Pin);
    visit(&mut s);
    s
}

fn ids(s: &State) -> Vec<String> {
    let sc = &s.home.shortcuts;
    let rows = 0..sc.sidebar_rows[SHORT].len();
    rows.map(|i| sc.sidebar_entry(SHORT, i).unwrap().0.id.clone())
        .collect()
}

fn window(width: f32) -> (Runtime<State>, String) {
    let s = state();
    let kept = s.home.shortcuts.visits[2].id.clone();
    let mut rt = still(s, (width, 900.));
    rt.frame(0.25);
    (rt, kept)
}

fn page_says(s: &mut State, item: &HomeItem, saved: bool) {
    page_shown(s, item, Some((saved, Instant::now())));
}

fn unsaved(s: &State, entry: &Entry) -> bool {
    has(s, entry) == Some(Has::No)
}

/// Nothing is known of the playlists yet.
fn unread(s: &mut State) {
    let sc = &mut s.home.shortcuts;
    let slot = Kind::Playlist as usize;
    (sc.said, sc.refreshed[slot]) = (said::Said::default(), false);
    sc.stored.library[slot].clear();
    sc.playlists.clear();
}

fn says(rt: &Runtime<State>, what: &str) -> usize {
    let all = rt.elements().into_iter().filter_map(|e| e.text);
    all.filter(|text| text.contains(what)).count()
}

#[test]
fn what_was_removed_stays_away_after_a_restart_until_it_is_opened_again() {
    let mut s = state();
    let dir = tempfile::tempdir().unwrap();
    let cache = LibraryCache::new(&featherplay_store::Paths::from_home(dir.path()));
    let runtime = s.transport.runtime.clone();
    let wrote = || assert!(runtime.block_on(task::writes_done(std::time::Duration::from_secs(10))));
    let seen = entry(Kind::Album, "seen");
    let rows = [seen.clone(), entry(Kind::Album, "other")];
    cache.save("2", LibraryList::Recent, &rows).unwrap();
    // Home and Stats go by what was played, which stays.
    cache
        .save("2", LibraryList::Played, &std::slice::from_ref(&seen))
        .unwrap();
    remove(&mut s, &seen);
    let disk = Some((cache.clone(), "2".into()));
    save(&s, disk.clone(), [seen.key()], true);
    wrote();

    let restart = || {
        let mut sc = Shortcuts {
            stored: Stored::load(&cache, "2"),
            ..Default::default()
        };
        sc.follow_recent();
        let ids: Vec<_> = sc.recent.iter().map(|e| e.id.clone()).collect();
        (ids, sc.stored.record.played.len())
    };
    assert_eq!(restart(), (vec!["other".into()], 1));
    save(&s, disk, [seen.key()], false);
    wrote();
    assert_eq!(restart(), (vec!["seen".into(), "other".into()], 1));
    // Another account keeps its own list.
    assert!(Stored::load(&cache, "0").away.is_empty());
}

#[test]
fn only_a_new_visit_or_a_new_play_brings_a_row_back() {
    let mut s = state();
    let track = s.transport.catalog.fixtures().unwrap().radio().unwrap();
    let list = entry(Kind::Playlist, "PLheard");
    let play = |s: &mut State| played(s, list.place(), list.title.clone(), &track[0]);
    let there = |s: &mut State| {
        s.home.shortcuts.follow_recent();
        s.home.shortcuts.recent.iter().any(|e| e.same(&list))
    };
    queue_started(&mut s.home, Some(list.place()));
    play(&mut s);
    remove(&mut s, &list);
    // The page is read again, and the queue goes on to its next song.
    page_says(&mut s, &list.item(), false);
    play(&mut s);
    assert!(!there(&mut s), "it came back by itself");
    queue_started(&mut s.home, Some(list.place()));
    play(&mut s);
    assert!(there(&mut s), "played again");

    remove(&mut s, &list);
    page_says(&mut s, &list.item(), false);
    assert!(!there(&mut s));
    s.navigate(Page::Library);
    page_says(&mut s, &list.item(), false);
    assert!(there(&mut s), "opened again");
}

#[test]
fn clearing_recent_keeps_a_recently_opened_pin_in_view() {
    let mut s = state();
    let pin = s.home.shortcuts.visits[0].clone();
    change(&mut s, pin.clone(), Command::Pin);
    clear(&mut s);
    let glide = &s.home.shortcuts.glide;
    assert!(glide.leaves("seen"));
    assert!(!glide.leaves(&pin.id), "the pin faded with Recent");
}

#[test]
fn undo_during_a_removal_turns_the_fade_around() {
    let mut s = state();
    let before = ids(&s);
    let recent = s.home.shortcuts.recent.clone();
    let rows: Vec<_> = recent.into_iter().enumerate().collect();
    clear(&mut s);
    assert!(s.home.shortcuts.glide.leaves("PLheard"));
    let keys = s.home.shortcuts.stored.away.clone();
    let visits: Vec<_> = s.home.shortcuts.visits.iter().map(Entry::key).collect();
    put_back(&mut s, &keys, &rows, &visits);
    assert!(!s.home.shortcuts.glide.leaves("PLheard"));
    assert!(!s.home.shortcuts.glide.leaves("seen"));
    assert_eq!(ids(&s), before);
}

#[test]
fn undo_is_available_while_the_sidebar_drawer_is_open() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, _) = window(480.);
    let before = ids(&rt.state);
    rt.click("sidebar");
    rt.settle_all();
    rt.click("clear-recent");
    wait_for(&mut rt, "an empty Recent", |rt| ids(&rt.state) == ["pin"]);
    rt.frame(0.25);
    assert_eq!(says(&rt, "Undo"), 1);
    rt.click_by_role("button", "Undo");
    rt.frame(0.25);
    assert_eq!(ids(&rt.state), before);
    assert!(rt.state.sidebar.open);
}

#[test]
fn a_row_leaves_by_its_button_and_undo_puts_it_where_it_was() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, kept) = window(1280.);
    let before = ids(&rt.state);
    assert_eq!(before, ["pin", "PLheard", "seen", kept.as_str()]);
    assert!(rt.find("sidebar-recent").is_some());
    // What the library has says nothing.
    assert_eq!(says(&rt, "Not saved"), 2);
    let tiles = rt.state.home.shortcuts.tiles.len();

    rt.click("away-sidebar-row-3-album:seen");
    wait_for(&mut rt, "the others to close up", |rt| {
        ids(&rt.state) == ["pin", "PLheard", kept.as_str()]
    });
    assert_eq!(says(&rt, "Removed from Recent"), 1);
    assert_eq!(rt.state.home.shortcuts.tiles.len(), tiles);
    wait_for(&mut rt, "Undo", |rt| rt.find("notice-undo").is_some());
    rt.click("notice-undo");
    rt.frame(0.25);
    assert_eq!(ids(&rt.state), before);
    assert!(rt.state.home.shortcuts.stored.away.is_empty());
}

#[test]
fn all_of_recent_is_cleared_from_its_heading_and_comes_back_whole() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, _) = window(1280.);
    let before = ids(&rt.state);
    rt.click("clear-recent");
    wait_for(&mut rt, "an empty Recent", |rt| ids(&rt.state) == ["pin"]);
    rt.frame(0.25);
    assert!(rt.find("sidebar-recent").is_none());
    assert!(rt.find("clear-recent").is_none());
    wait_for(&mut rt, "Undo", |rt| rt.find("notice-undo").is_some());
    rt.click("notice-undo");
    rt.frame(0.25);
    assert_eq!(ids(&rt.state), before);
}

#[test]
fn the_keyboard_takes_rows_out_and_stays_in_the_list() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, kept) = window(1280.);
    let key = |rt: &Runtime<State>, i| sidebar_key(&rt.state, SHORT, i);
    let pin = key(&rt, 0);
    rt.update(|_, tx| tx.focus(pin.clone(), true));
    rt.frame(0.);
    press(&mut rt, Key::Delete);
    rt.frame(0.25);
    assert_eq!(ids(&rt.state).len(), 4, "a pin was taken for a recent row");

    let (first, second) = (key(&rt, 1), key(&rt, 2));
    let away = format!("away-{first}");
    let seen = |rt: &Runtime<State>| rt.presented(&away).unwrap().1;
    assert_eq!(seen(&rt), 0.);
    rt.update(|_, tx| tx.focus(first, true));
    rt.frame(0.);
    rt.frame(0.25);
    assert_eq!(seen(&rt), 1., "the focused row has no ✕");
    press(&mut rt, Key::Delete);
    wait_for(&mut rt, "the row to go", |rt| ids(&rt.state).len() == 3);
    rt.frame(0.);
    assert_eq!(rt.presented_focus_key(), Some(&*second));

    // The same from the menu, and with the last row the one before it is next.
    let last = key(&rt, 2);
    rt.update(|_, tx| tx.focus(last, true));
    rt.frame(0.);
    press(&mut rt, Key::ContextMenu);
    assert!(rt.find("sidebar-away").is_some());
    assert!(rt.find("sidebar-delete").is_some(), "{kept} is their own");
    rt.update(|_, tx| tx.focus("sidebar-away", true));
    rt.frame(0.);
    press(&mut rt, Key::Enter);
    wait_for(&mut rt, "the last row to go", |rt| {
        ids(&rt.state).len() == 2
    });
    rt.frame(0.);
    assert_eq!(rt.presented_focus_key(), Some(&*second));
}

#[test]
fn a_playlist_saved_on_the_website_is_never_called_unsaved() {
    let mut s = state();
    let track = s.transport.catalog.fixtures().unwrap().radio().unwrap();
    let list = entry(Kind::Playlist, "PLweb");
    unread(&mut s);
    page_says(&mut s, &list.item(), true);
    queue_started(&mut s.home, Some(list.place()));
    played(&mut s, list.place(), list.title.clone(), &track[0]);
    let first = |s: &State| s.home.shortcuts.visits[0].clone();
    assert!(first(&s).same(&list));
    assert_eq!(has(&s, &list), Some(Has::Saved));
    // With all of the lists here it is known, and so it is once the page says otherwise.
    library(&mut s.home, &[], LibraryList::Playlists);
    assert!(unsaved(&s, &list));
    unread(&mut s);
    page_says(&mut s, &list.item(), false);
    assert!(unsaved(&s, &list));
}

#[test]
fn ctrl_z_takes_back_a_removal_before_an_older_folder_edit() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, _) = window(1280.);
    rt.update(|s, _| {
        crate::folders::preview(s);
        let id = crate::folders::list(s)[0].id.clone();
        crate::folders::rename(s, &id, "Snow").unwrap();
    });
    rt.frame(0.25);
    rt.click("away-sidebar-row-3-album:seen");
    wait_for(&mut rt, "removal", |rt| ids(&rt.state).len() == 3);
    assert_eq!(says(&rt, "Removed from Recent"), 1);
    crate::browse::tests::type_key(&mut rt, Key::Command('z'), rune::Mods::CMD);
    assert_eq!(
        (
            crate::folders::list(&rt.state)[0].name.as_str(),
            ids(&rt.state).len()
        ),
        ("Snow", 4)
    );
}

#[test]
fn what_is_only_mentioned_leaves_the_undo_of_recent() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, _) = window(1280.);
    rt.click("clear-recent");
    wait_for(&mut rt, "Undo", |rt| rt.find("notice-undo").is_some());
    rt.update(|s, _| s.tell("Getting the songs"));
    for _ in 0..50 {
        rt.frame(0.20);
        if rt
            .state
            .said()
            .as_deref()
            .is_some_and(|x| x.contains("Recent cleared"))
        {
            return;
        }
    }
    panic!("Undo never returned");
}

#[cfg(windows)]
#[test]
fn a_failed_read_leaves_the_removals_on_the_disk() {
    use std::os::windows::fs::OpenOptionsExt;
    let mut s = state();
    let dir = tempfile::tempdir().unwrap();
    let paths = featherplay_store::Paths::from_home(dir.path());
    let cache = LibraryCache::new(&paths);
    let list = LibraryList::Dismissed;
    let older = entry(Kind::Album, "older");
    let new = entry(Kind::Album, "seen");
    cache.save("2", list, &[older.key()]).unwrap();
    let held = std::fs::File::options()
        .read(true)
        .share_mode(6)
        .open(paths.cache.join("library/2/dismissed.json"))
        .unwrap();
    s.home.shortcuts.stored = Stored::load(&cache, "2");
    assert!(s.home.shortcuts.stored.away.is_empty());
    drop(held);
    remove(&mut s, &new);
    save(&s, Some((cache.clone(), "2".into())), [], true);
    assert!(
        s.transport
            .runtime
            .block_on(task::writes_done(std::time::Duration::from_secs(10)))
    );
    let after = Stored::load(&cache, "2").away;
    assert!(after.contains(&older.key()), "{:?}", after);
}

#[test]
fn a_sign_in_that_is_not_kept_removes_rows_in_memory() {
    use featherplay_controller::controller::UiEvent;
    let _scope = HeadlessScopeGuard::enter();
    let mut s = state();
    let idle = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let runtime = std::mem::replace(&mut s.transport.runtime, idle.handle().clone());
    let dir = tempfile::tempdir().unwrap();
    let cache = LibraryCache::new(&featherplay_store::Paths::from_home(dir.path()));
    s.transport.catalog.fixture_login(&cache, false);
    s.event(UiEvent::Account { signed_in: true });
    let album = entry(Kind::Album, "heard");
    opened(&mut s, &album.item());
    visit(&mut s);
    assert_eq!(ids(&s), ["heard"]);
    assert!(sidebar::removable(&s, &album.place()));
    remove(&mut s, &album);
    s.home.shortcuts.close_up(SHORT);
    s.transport.runtime = runtime;
    assert!(ids(&s).is_empty(), "still here: {:?}", ids(&s));
}

#[test]
fn many_pins_scroll_on_into_recent() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = state();
    for i in 1..16 {
        change(&mut s, entry(Kind::Album, &format!("pin{i}")), Command::Pin);
    }
    visit(&mut s);
    let rt = still(s, (1280., 900.));
    assert!(rt.find("sidebar-list-3").is_some());
    assert_eq!(rt.state.home.shortcuts.recent.len(), 3);
    assert!(
        rt.find("clear-recent").is_some(),
        "all of Recent omitted from scrolling list"
    );
}

#[test]
fn what_the_page_says_counts_for_the_row_that_is_there() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = state();
    let list = entry(Kind::Playlist, "PLheard");
    unread(&mut s);
    page_says(&mut s, &list.item(), true);
    let mut rt = still(s, (1280., 900.));
    rt.frame(0.25);
    let row = sidebar_key(&rt.state, SHORT, 1);
    rt.update(|_, tx| tx.focus(row, true));
    rt.frame(0.);
    press(&mut rt, Key::ContextMenu);
    rt.frame(0.25);
    assert!(rt.find("sidebar-away").is_some());
    assert_eq!(has(&rt.state, &list), Some(Has::Saved));
    assert!(
        rt.find("sidebar-save").is_none(),
        "already saved, still offers Save"
    );
}

#[test]
fn a_queue_that_goes_on_never_brings_a_row_back() {
    let mut s = state();
    let track = s.transport.catalog.fixtures().unwrap().radio().unwrap();
    let list = entry(Kind::Playlist, "PLheard");
    let play = |s: &mut State| played(s, list.place(), list.title.clone(), &track[0]);
    queue_started(&mut s.home, Some(list.place()));
    play(&mut s);
    remove(&mut s, &list);
    for batch in 0..7 {
        for i in 0..30 {
            opened(&mut s, &entry(Kind::Album, &format!("A{batch}_{i}")).item());
        }
        visit(&mut s);
        clear(&mut s);
    }
    play(&mut s);
    visit(&mut s);
    assert!(
        !ids(&s).contains(&list.id),
        "unchanged queue brought back {:?}",
        ids(&s)
    );
}

#[test]
fn what_older_plays_would_bring_back_stays_away() {
    let mut s = state();
    let a = entry(Kind::Playlist, "PLold");
    s.home.shortcuts.stored.record.played = vec![a.clone()];
    visit(&mut s);
    assert!(ids(&s).contains(&a.id));
    clear(&mut s);
    for batch in 0..7 {
        for i in 0..30 {
            opened(&mut s, &entry(Kind::Album, &format!("A{batch}_{i}")).item());
        }
        visit(&mut s);
        clear(&mut s);
    }
    visit(&mut s);
    assert_eq!(ids(&s), ["pin"]);
}

#[test]
fn what_was_opened_since_stays_before_what_undo_brings_back() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, _) = window(1280.);
    rt.click("clear-recent");
    wait_for(&mut rt, "empty list", |rt| ids(&rt.state) == ["pin"]);
    rt.update(|s, _| {
        opened(s, &entry(Kind::Album, "seen").item());
        visit(s);
    });
    rt.frame(0.25);
    assert_eq!(ids(&rt.state), ["pin", "seen"]);
    wait_for(&mut rt, "Undo", |rt| rt.find("notice-undo").is_some());
    rt.click("notice-undo");
    rt.frame(0.25);
    let restored = ids(&rt.state);
    rt.update(|s, _| visit(s));
    assert_eq!(restored, ids(&rt.state));
}

#[test]
fn starting_it_again_brings_it_back_without_suggestions_too() {
    let mut s = state();
    let track = s.transport.catalog.fixtures().unwrap().radio().unwrap();
    let list = entry(Kind::Playlist, "PLheard");
    s.settings.shortcut_suggestions = false;
    remove(&mut s, &list);
    visit(&mut s);
    assert!(!ids(&s).contains(&list.id));
    queue_started(&mut s.home, Some(list.place()));
    played(&mut s, list.place(), list.title.clone(), &track[0]);
    visit(&mut s);
    assert!(ids(&s).contains(&list.id));
    // The play itself isn't kept, and one of what was never removed changes nothing.
    assert!(s.home.shortcuts.learned.played.is_empty());
    let visits = s.home.shortcuts.visits.len();
    let other = entry(Kind::Album, "never");
    queue_started(&mut s.home, Some(other.place()));
    played(&mut s, other.place(), other.title.clone(), &track[0]);
    assert_eq!(s.home.shortcuts.visits.len(), visits);
}

#[test]
fn a_show_that_was_removed_is_not_saved() {
    let mut s = state();
    let show = entry(Kind::Playlist, "MPSPPLSoundings123");
    browse::changed(&mut s, &show.item(), None, true);
    assert!(!unsaved(&s, &show));
    browse::changed(&mut s, &show.item(), None, false);
    assert!(unsaved(&s, &show), "removed show still counted as saved");
}

#[test]
fn a_play_keeps_whose_playlist_it_is() {
    let mut s = state();
    let track = s.transport.catalog.fixtures().unwrap().radio().unwrap();
    let list = entry(Kind::Playlist, "PLheard");
    let HomeItem::Playlist(mut p) = list.item() else {
        unreachable!()
    };
    p.author = Some("Dana".into());
    page_says(&mut s, &HomeItem::Playlist(p), false);
    assert_eq!(s.home.shortcuts.visits[0].by, "Dana");
    queue_started(&mut s.home, Some(list.place()));
    played(&mut s, list.place(), list.title.clone(), &track[0]);
    visit(&mut s);
    assert_eq!(s.home.shortcuts.recent[0].by, "Dana");
}

#[test]
fn save_comes_into_the_open_menu_under_what_is_there() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = state();
    s.home.shortcuts.refreshed[Kind::Album as usize] = false;
    s.home.shortcuts.said = said::Said::default();
    s.home.shortcuts.stored.library[Kind::Album as usize].clear();
    let mut rt = still(s, (1280., 1100.));
    rt.frame(0.25);
    let row = sidebar_key(&rt.state, SHORT, 2);
    rt.update(|_, tx| tx.focus(row, true));
    rt.frame(0.);
    press(&mut rt, Key::ContextMenu);
    rt.frame(0.25);
    assert!(rt.find("sidebar-away").is_some());
    assert!(rt.find("sidebar-save").is_none());
    let before = rt.presented("sidebar-away").unwrap().0;
    rt.update(|s, _| library(&mut s.home, &[], LibraryList::Albums));
    rt.frame(0.25);
    assert!(unsaved(&rt.state, &entry(Kind::Album, "seen")));
    assert!(
        rt.find("sidebar-save").is_some(),
        "open menu never offers Save"
    );
    // The row that was there first hasn't moved away from the pointer.
    let at = |key| rt.presented(key).unwrap().0;
    assert_eq!(at("sidebar-away"), before);
    assert!(at("sidebar-save")[1] > before[1]);
}

#[test]
fn undo_ends_once_the_row_is_back_by_itself() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, _) = window(1280.);
    rt.click("away-sidebar-row-3-album:seen");
    wait_for(&mut rt, "Undo", |rt| rt.find("notice-undo").is_some());
    rt.update(|s, _| {
        assert!(s.messages.undo_number().is_some());
        opened(s, &entry(Kind::Album, "seen").item());
        assert_eq!(s.messages.undo_number(), None);
        assert!(s.home.shortcuts.stored.away.is_empty());
    });
}

/// With the list scrolled to its end, Recent rows have their name over them and Clear in
/// reach, whatever is above them.
#[test]
fn recent_keeps_its_name_and_clear_over_its_rows_when_scrolled() {
    let _scope = HeadlessScopeGuard::enter();
    for (pins, height) in [(7, 760.), (45, 760.), (7, 480.), (45, 480.)] {
        let mut s = state();
        for i in 1..pins {
            let pin = entry(Kind::Album, &format!("pin{i}"));
            change(&mut s, pin, Command::Pin);
        }
        for i in 0..6 {
            opened(&mut s, &entry(Kind::Album, &format!("more{i}")).item());
        }
        visit(&mut s);
        let mut rt = still(s, (1100., height));
        rt.frame(0.25);
        let scroller = if rt.scroll_offset_f64("sidebar-pages").is_some() {
            "sidebar-pages"
        } else {
            "sidebar-list-3"
        };
        rt.update(|_, tx| tx.scroll_to_bottom_instant(scroller));
        rt.frame(0.);
        rt.frame(0.25);
        let case = format!("{pins} pins at {height}, {scroller}");
        let at = |key: &str| {
            rt.presented(key)
                .unwrap_or_else(|| panic!("{case}: {key}"))
                .0
        };
        let [_, top, _, high] = at(scroller);
        let within = |[_, y, _, h]: [f32; 4]| y >= top - 0.5 && y + h <= top + high + 0.5;
        assert!(within(at("sidebar-recent")), "{case}: no name");
        assert!(within(at("clear-recent")), "{case}: no Clear");
        let last = sidebar_key(&rt.state, SHORT, pins + sidebar::RECENT - 1);
        assert!(within(at(&last)), "{case}: the last row");
        rt.click("clear-recent");
        wait_for(&mut rt, "an empty Recent", |rt| {
            ids(&rt.state).len() == pins
        });
    }
}

/// Something builds a view in the frame of the key, such as a cover.
#[test]
fn a_row_that_the_keyboard_reaches_with_news_is_not_left_under_the_heading() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = state();
    for i in 1..45 {
        let pin = entry(Kind::Album, &format!("pin{i}"));
        change(&mut s, pin, Command::Pin);
    }
    for i in 0..6 {
        opened(&mut s, &entry(Kind::Album, &format!("more{i}")).item());
    }
    visit(&mut s);
    let mut rt = still(s, (1100., 760.));
    wait_for(&mut rt, "Home and its covers", |rt| {
        crate::home::settled(&rt.state) && crate::art::perf_ready(&rt.state)
    });
    rt.frame(0.25);
    let first = sidebar_key(&rt.state, SHORT, 0);
    rt.update(|_, tx| tx.focus(first, true));
    rt.frame(0.);
    press(&mut rt, Key::End);
    rt.frame(0.25);
    for i in (45..45 + sidebar::RECENT - 1).rev() {
        if i == 45 {
            rt.state.post().send(|_| ());
        }
        press(&mut rt, Key::Up);
        rt.frame(0.5);
    }
    let there = sidebar_key(&rt.state, SHORT, 45);
    assert_eq!(rt.presented_focus_key(), Some(&*there));
    let row = rt.presented(&there).unwrap().0[1];
    let [_, over, _, high] = rt.presented("clear-recent").unwrap().0;
    assert!(row >= over + high, "{row} is under {}", over + high);
}

#[test]
fn the_keyboard_goes_on_from_the_pins_into_recent_and_a_pinned_row_keeps_it() {
    let _scope = HeadlessScopeGuard::enter();
    for pins in [7, 45] {
        let mut s = state();
        for i in 1..pins {
            let pin = entry(Kind::Album, &format!("pin{i}"));
            change(&mut s, pin, Command::Pin);
        }
        for i in 0..6 {
            opened(&mut s, &entry(Kind::Album, &format!("more{i}")).item());
        }
        visit(&mut s);
        let mut rt = still(s, (1100., 760.));
        rt.frame(0.25);
        let key = |rt: &Runtime<State>, i| sidebar_key(&rt.state, SHORT, i);
        let first = key(&rt, 0);
        rt.update(|_, tx| tx.focus(first.clone(), true));
        rt.frame(0.);
        for i in 1..pins + sidebar::RECENT {
            press(&mut rt, Key::Down);
            rt.frame(0.05);
            if i == pins {
                assert_eq!(
                    rt.presented_focus_key(),
                    Some("clear-recent"),
                    "{pins} pins"
                );
                press(&mut rt, Key::Down);
                rt.frame(0.05);
            }
            let there = key(&rt, i);
            assert_eq!(
                rt.presented_focus_key(),
                Some(&*there),
                "{pins} pins, row {i}"
            );
        }
        press(&mut rt, Key::Home);
        rt.frame(0.25);
        assert_eq!(rt.presented_focus_key(), Some(&*first), "{pins} pins, Home");
        press(&mut rt, Key::End);
        rt.frame(0.25);
        let last = key(&rt, pins + sidebar::RECENT - 1);
        assert_eq!(rt.presented_focus_key(), Some(&*last), "{pins} pins, End");
        for i in (pins..pins + sidebar::RECENT - 1).rev() {
            press(&mut rt, Key::Up);
            rt.frame(0.5);
            let there = key(&rt, i);
            assert_eq!(rt.presented_focus_key(), Some(&*there), "{pins} pins, up");
            let ([_, row, ..], [_, over, _, high]) = (
                rt.presented(&there).unwrap().0,
                rt.presented("clear-recent").unwrap().0,
            );
            assert!(row >= over + high, "{pins} pins, {i} is under the heading");
        }
        press(&mut rt, Key::End);
        rt.frame(0.25);

        press(&mut rt, Key::ContextMenu);
        rt.update(|_, tx| tx.focus("sidebar-pin", true));
        rt.frame(0.);
        press(&mut rt, Key::Enter);
        rt.frame(0.25);
        assert_eq!(rt.state.home.shortcuts.sidebar_pins[SHORT], pins + 1);
        rt.frame(0.25);
        assert_eq!(
            rt.presented_focus_key(),
            Some(&*last),
            "{pins} pins, pinned"
        );

        // And back, to the front of Recent.
        press(&mut rt, Key::ContextMenu);
        rt.update(|_, tx| tx.focus("sidebar-unpin", true));
        rt.frame(0.);
        press(&mut rt, Key::Enter);
        rt.frame(0.25);
        rt.frame(0.25);
        assert_eq!(rt.state.home.shortcuts.sidebar_pins[SHORT], pins);
        assert_eq!(rt.presented_focus_key(), Some(&*last), "{pins} pins, back");

        rt.update(|_, tx| tx.focus("clear-recent", true));
        rt.frame(0.);
        press(&mut rt, Key::Enter);
        wait_for(&mut rt, "an empty Recent", |rt| {
            ids(&rt.state).len() == pins
        });
        rt.frame(0.25);
        assert!(rt.presented_focus_key().is_some(), "{pins} pins, Clear");
    }
}

/// Where these rows are drawn, frame by frame, and never more than a little apart.
fn follow(rt: &mut Runtime<State>, keys: &[&str], case: &str) -> Vec<Vec<f32>> {
    let mut seen: Vec<Vec<f32>> = keys.iter().map(|_| Vec::new()).collect();
    for _ in 0..90 {
        rt.frame(1. / 120.);
        for (key, all) in keys.iter().zip(&mut seen) {
            let Some(([_, y, ..], _)) = rt.presented(key) else {
                continue;
            };
            if let Some(last) = all.last() {
                let step: f32 = y - last;
                assert!(step.abs() < 9., "{case}: {key} went {step} in a frame");
            }
            all.push(y);
        }
    }
    seen
}

/// So many pins and five recent rows, scrolled to its end or a little less far.
fn scrolled(pins: usize, height: f32, up: f32) -> (Runtime<State>, &'static str) {
    let mut s = state();
    for i in 1..pins {
        let pin = entry(Kind::Album, &format!("pin{i}"));
        change(&mut s, pin, Command::Pin);
    }
    let sc = &mut s.home.shortcuts;
    sc.visits.clear();
    sc.stored.recent.clear();
    sc.stored.record.played.clear();
    for i in 0..5 {
        opened(&mut s, &entry(Kind::Album, &format!("more{i}")).item());
    }
    visit(&mut s);
    assert_eq!(ids(&s).len(), pins + 5);
    let mut rt = crate::browse::tests::window(s, (1100., height));
    rt.frame(0.25);
    let pages = rt.scroll_offset_f64("sidebar-pages").is_some();
    let scroller = if pages {
        "sidebar-pages"
    } else {
        "sidebar-list-3"
    };
    // A long list knows its end once the last rows are built.
    for _ in 0..2 {
        rt.update(|_, tx| tx.scroll_to_bottom_instant(scroller));
        (0..30).for_each(|_| _ = rt.frame(1. / 60.));
    }
    let to = top(&rt, scroller) - up;
    rt.update(move |_, tx| tx.scroll_to_instant(scroller, 0., to));
    (0..30).for_each(|_| _ = rt.frame(1. / 60.));
    assert!(to > 0. && top(&rt, scroller) == to);
    (rt, scroller)
}

fn top(rt: &Runtime<State>, scroller: &str) -> f32 {
    rt.scroll_offset_f64(scroller).unwrap().1 as f32
}

fn place(rt: &Runtime<State>, key: &str) -> f32 {
    rt.presented(key).unwrap().0[1]
}

/// Takes out the last row, or the one in the middle, and brings it back.
fn glides(pins: usize, height: f32, gone: usize, up: f32) {
    let _scope = HeadlessScopeGuard::enter();
    let case = format!("{pins} pins at {height}, row {gone}, {up} up");
    let (mut rt, scroller) = scrolled(pins, height, up);
    let was = top(&rt, scroller);
    let keys: Vec<_> = (0..5)
        .map(|i| sidebar_key(&rt.state, SHORT, pins + i))
        .collect();
    let before = place(&rt, &keys[gone]);
    let rows = keys.iter().enumerate().filter(|(i, _)| *i != gone);
    let mut watched: Vec<_> = rows.map(|(_, key)| key.as_str()).collect();
    watched.push("sidebar-recent");
    let row = rt.state.home.shortcuts.recent[gone].clone();
    rt.update(move |s, _| remove(s, &row));
    let ways = follow(&mut rt, &watched, &case);
    assert_eq!(ids(&rt.state).len(), pins + 4, "{case}");
    // The list is a row shorter, and no room is left under it.
    let end = rt.state.home.shortcuts.slide.reach.get().end;
    assert_eq!(end, was + up - sidebar::ROW, "{case}");
    assert_eq!(top(&rt, scroller), end, "{case}");
    assert!(ways[0].last() > ways[0].first(), "{case}");
    if up == 0. {
        // The others close up as fast as the list comes down.
        for way in &ways[gone..4] {
            let off = way.iter().map(|y| (y - way[0]).abs()).fold(0., f32::max);
            assert!(off < 1.5, "{case}: what was in its place moved by {off}");
        }
    }

    rt.click("notice-undo");
    let back = follow(&mut rt, &watched, &case);
    assert_eq!(ids(&rt.state).len(), pins + 5, "{case}");
    assert_eq!(top(&rt, scroller), was, "{case}: Undo");
    assert!(
        (place(&rt, &keys[gone]) - before).abs() < 1.,
        "{case}: Undo"
    );
    for (there, back) in ways.iter().zip(&back) {
        assert!((there[0] - back[back.len() - 1]).abs() < 1., "{case}: Undo");
    }
}

#[test]
fn rows_glide_together_at_the_end_of_a_scrolled_list() {
    glides(7, 760., 4, 0.);
    glides(7, 760., 2, 0.);
    glides(7, 760., 2, 30.);
}

#[test]
fn rows_glide_together_at_the_end_of_a_long_list() {
    glides(45, 760., 4, 0.);
    glides(45, 760., 2, 0.);
}

#[test]
fn rows_glide_together_where_the_links_scroll_with_them() {
    glides(7, 480., 2, 0.);
}

#[test]
fn a_scrolled_list_comes_down_after_clear_and_goes_back_with_undo() {
    [7, 45].into_iter().for_each(clears);
}

fn clears(pins: usize) {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, scroller) = scrolled(pins, 760., 0.);
    let was = top(&rt, scroller);
    let pin = sidebar_key(&rt.state, SHORT, pins - 1);
    rt.click("clear-recent");
    follow_far(&mut rt, &pin);
    assert_eq!(ids(&rt.state).len(), pins);
    let end = rt.state.home.shortcuts.slide.reach.get().end;
    assert_eq!(end, was - 5. * sidebar::ROW - sidebar::gap(SHORT));
    assert_eq!(top(&rt, scroller), end);
    rt.click("notice-undo");
    follow_far(&mut rt, &pin);
    assert_eq!(top(&rt, scroller), was);
}

/// The whole of Recent is a longer way for the same time.
fn follow_far(rt: &mut Runtime<State>, key: &str) {
    let mut last = None;
    for _ in 0..90 {
        rt.frame(1. / 120.);
        let y = rt.presented(key).map(|(rect, _)| rect[1]);
        if let (Some(last), Some(y)) = (last, y) {
            let step: f32 = y - last;
            assert!(step.abs() < 40., "{key} went {step} in a frame");
        }
        last = y;
    }
}

#[test]
fn a_second_row_goes_while_the_first_gap_still_closes() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, scroller) = scrolled(7, 760., 0.);
    let was = top(&rt, scroller);
    let keys = [0, 1, 3].map(|i| sidebar_key(&rt.state, SHORT, 7 + i));
    let gone = [4, 2].map(|i| rt.state.home.shortcuts.recent[i].clone());
    let [first, second] = gone;
    rt.update(move |s, _| remove(s, &first));
    let mut frames = 0;
    while top(&rt, scroller) == was {
        rt.frame(1. / 120.);
        frames += 1;
        assert!(frames < 90);
    }
    rt.update(move |s, _| remove(s, &second));
    let keys = keys.each_ref().map(String::as_str);
    follow(&mut rt, &keys, "two rows");
    assert_eq!(ids(&rt.state).len(), 10);
    let end = rt.state.home.shortcuts.slide.reach.get().end;
    assert_eq!(end, was - 2. * sidebar::ROW);
    assert_eq!(top(&rt, scroller), end);
}

#[test]
fn whoever_scrolls_meanwhile_keeps_the_list() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, scroller) = scrolled(7, 760., 0.);
    let was = top(&rt, scroller);
    let row = rt.state.home.shortcuts.recent[4].clone();
    let slides = |rt: &Runtime<State>| rt.state.home.shortcuts.slide.moves();
    rt.update(move |s, _| remove(s, &row));
    for _ in 0..120 {
        rt.frame(1. / 120.);
        if slides(&rt) && top(&rt, scroller) < was {
            break;
        }
    }
    assert!(slides(&rt));
    let ([x, y, w, h], _) = rt.presented(scroller).unwrap();
    let up = rune::WheelEvent::new(0., 60.).ticks(Some(1.));
    rt.wheel_event(up.at(x + w / 2., y + h / 2.));
    (0..90).for_each(|_| _ = rt.frame(1. / 120.));
    let at = top(&rt, scroller);
    assert!(at < was - sidebar::ROW - 20., "{at} of {was}");
    // Undo doesn't take it from there either.
    rt.click("notice-undo");
    (0..90).for_each(|_| _ = rt.frame(1. / 120.));
    assert_eq!(ids(&rt.state).len(), 12);
    assert_eq!(top(&rt, scroller), at);
}

#[test]
fn with_reduced_motion_the_rows_are_just_there() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, scroller) = scrolled(7, 760., 0.);
    rt.state.wheel.reduced.set(true);
    let was = top(&rt, scroller);
    let row = rt.state.home.shortcuts.recent[2].clone();
    rt.update(move |s, _| remove(s, &row));
    let mut seen = Vec::new();
    for _ in 0..90 {
        rt.state.wheel.reduced.set(true);
        rt.frame(1. / 120.);
        seen.push(top(&rt, scroller));
    }
    seen.dedup();
    assert_eq!(seen, [was, was - sidebar::ROW]);
}

#[test]
fn before_the_first_read_nothing_offers_to_remove_a_row() {
    use featherplay_controller::controller::UiEvent;
    let _scope = HeadlessScopeGuard::enter();
    let mut s = state();
    let idle = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let runtime = std::mem::replace(&mut s.transport.runtime, idle.handle().clone());
    let dir = tempfile::tempdir().unwrap();
    let cache = LibraryCache::new(&featherplay_store::Paths::from_home(dir.path()));
    s.transport.catalog.fixture_login(&cache, true);
    s.event(UiEvent::Account { signed_in: true });
    let album = entry(Kind::Album, "heard");
    opened(&mut s, &album.item());
    visit(&mut s);
    s.transport.runtime = runtime;
    assert!(!s.home.shortcuts.loaded);
    assert_eq!(ids(&s), ["heard"]);
    assert!(!sidebar::removable(&s, &album.place()));
    s.home.shortcuts.loaded = true;
    assert!(sidebar::removable(&s, &album.place()));
}

#[test]
fn the_newest_word_on_the_library_wins() {
    let mut s = state();
    let list = entry(Kind::Playlist, "PLheard");
    let then = Instant::now();
    let lists = |s: &mut State, has: bool| {
        let rows: Vec<_> = has.then(|| list.item()).into_iter().collect();
        library(&mut s.home, &rows, LibraryList::Playlists);
    };
    lists(&mut s, true);
    assert!(!unsaved(&s, &list));
    page_says(&mut s, &list.item(), false);
    assert!(unsaved(&s, &list), "the page is newer than the list");
    lists(&mut s, true);
    assert!(!unsaved(&s, &list), "the list is newer than the page");
    browse::changed(&mut s, &list.item(), None, false);
    assert!(unsaved(&s, &list), "the answer is newer than both");
    // Back to a page that was read before all of that says nothing new.
    page_shown(&mut s, &list.item(), Some((true, then)));
    assert!(unsaved(&s, &list));
    // One that only its page knows of can be taken out of the library too.
    page_says(&mut s, &list.item(), true);
    assert_eq!(has(&s, &list), Some(Has::Saved));
}

#[test]
fn the_file_of_removals_stays_small_and_keeps_what_is_needed() {
    let s = state();
    let dir = tempfile::tempdir().unwrap();
    let cache = LibraryCache::new(&featherplay_store::Paths::from_home(dir.path()));
    let needed = [entry(Kind::Album, "visit"), entry(Kind::Album, "play")];
    let mut away: Vec<_> = (0..MOST + 50).map(|i| format!("album:{i}")).collect();
    away.extend(needed.iter().map(Entry::key));
    let list = LibraryList::Dismissed;
    cache.save("2", list, &away).unwrap();
    cache
        .save("2", LibraryList::Recent, &[needed[0].clone()])
        .unwrap();
    let written = |cache: &LibraryCache| {
        save(&s, Some((cache.clone(), "2".into())), [], true);
        let done = task::writes_done(std::time::Duration::from_secs(10));
        assert!(s.transport.runtime.block_on(done));
        Stored::load(cache, "2").away
    };
    cache
        .save("2", LibraryList::Played, &[needed[1].clone()])
        .unwrap();
    let left = written(&cache);
    assert_eq!(left.len(), MOST + 2);
    assert!(needed.iter().all(|e| left.contains(&e.key())));
    assert!(left.contains(&"album:0".into()) && !left.contains(&format!("album:{MOST}")));
}

#[test]
fn undo_after_two_quick_removals_puts_the_second_row_where_it_was() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, kept) = window(1280.);
    let first = sidebar_key(&rt.state, SHORT, 1);
    rt.update(|_, tx| tx.focus(first, true));
    rt.frame(0.);
    press(&mut rt, Key::Delete);
    rt.frame(0.05);
    assert_eq!(ids(&rt.state).len(), 4, "the first row has gone already");
    press(&mut rt, Key::Delete);
    wait_for(&mut rt, "both to go", |rt| {
        ids(&rt.state) == ["pin", kept.as_str()]
    });
    // The button of the second message took the place of the first one's a moment ago.
    for _ in 0..8 {
        rt.frame(0.1);
    }
    rt.click("notice-undo");
    rt.frame(0.25);
    assert_eq!(ids(&rt.state), ["pin", "seen", kept.as_str()]);
}

#[test]
fn a_later_answer_of_music_leaves_what_the_page_said() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = state();
    let list = entry(Kind::Playlist, "PLheard");
    let mut p = s
        .transport
        .catalog
        .fixtures()
        .unwrap()
        .playlist(&PlaylistId(list.id.clone()))
        .unwrap();
    p.summary.id = PlaylistId(list.id.clone());
    p.summary.owned = false;
    p.saved = Some(true);
    p.editable = false;
    unread(&mut s);
    let asked = Instant::now();
    std::thread::sleep(std::time::Duration::from_millis(1));
    s.home.playlist_cards(&[], true, Some(Instant::now()));
    s.home.playlist_page(&p);
    page_shown(
        &mut s,
        &HomeItem::Playlist(p.summary.clone()),
        Some((p.saved.unwrap(), asked)),
    );
    let mut rt = still(s, (1280., 900.));
    rt.frame(0.25);
    let row = sidebar_key(&rt.state, SHORT, 1);
    rt.update(|_, tx| tx.focus(row, true));
    rt.frame(0.);
    press(&mut rt, Key::ContextMenu);
    rt.frame(0.25);
    assert!(rt.find("sidebar-away").is_some());
    assert!(
        rt.find("sidebar-save").is_none(),
        "the page has it, the menu offers Save"
    );
}

#[test]
fn the_picker_says_nothing_about_a_playlist_of_the_website() {
    let mut s = state();
    let list = entry(Kind::Playlist, "PLheard");
    library(&mut s.home, &[], LibraryList::Playlists);
    page_says(&mut s, &list.item(), true);
    assert_eq!(has(&s, &list), Some(Has::Saved));
    s.home.playlist_cards(&[], true, Some(Instant::now()));
    assert_eq!(has(&s, &list), Some(Has::Saved));
}

#[test]
fn remove_in_the_menu_of_a_website_playlist_does_something() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = state();
    let list = entry(Kind::Playlist, "PLheard");
    page_says(&mut s, &list.item(), true);
    let HomeItem::Playlist(mut web) = list.item() else {
        unreachable!()
    };
    web.web_only = true;
    let asked = Some(Instant::now());
    s.home
        .playlist_cards(&[HomeItem::Playlist(web)], false, asked);
    assert!(s.home.web_playlist(&list.id));
    assert!(s.home.sidebar_playlist(&list.id).is_none());
    let idle = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut rt = still(s, (1280., 900.));
    rt.frame(0.25);
    let row = sidebar_key(&rt.state, SHORT, 1);
    rt.update(|s, tx| {
        s.transport.runtime = idle.handle().clone();
        tx.focus(row, true);
    });
    rt.frame(0.);
    press(&mut rt, Key::ContextMenu);
    rt.frame(0.25);
    let disabled = rt
        .accessibility_tree()
        .nodes
        .iter()
        .find(|(_, n)| n.author_id() == Some("sidebar-remove"))
        .map(|(_, n)| n.is_disabled());
    assert!(rt.state.home.sidebar_playlist(&list.id).is_none());
    if disabled != Some(false) {
        return;
    }
    let notice = rt.state.messages.last();
    rt.click("sidebar-remove");
    rt.frame(0.25);
    assert!(rt.find("sidebar-menu").is_none());
    assert!(
        browse::removes(&rt.state) || rt.state.messages.last() != notice,
        "Remove closed the menu and did nothing"
    );
}

#[test]
fn after_a_copied_link_the_row_still_comes_back() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, _) = window(1280.);
    let before = ids(&rt.state);
    rt.click("away-sidebar-row-3-album:seen");
    wait_for(&mut rt, "undo", |rt| {
        rt.find("notice-undo").is_some() && ids(&rt.state).len() == 3
    });
    let row = sidebar_key(&rt.state, SHORT, 1);
    rt.update(|_, tx| tx.focus(row, true));
    rt.frame(0.);
    press(&mut rt, Key::ContextMenu);
    rt.frame(0.25);
    rt.click("sidebar-link");
    let write = rt.take_copy_request().unwrap();
    assert!(rt.complete_copy(write.id().unwrap(), Ok(())));
    rt.frame(0.1);
    assert_eq!(rt.state.said().as_deref(), Some("Link copied"));
    crate::browse::tests::type_key(&mut rt, Key::Command('z'), rune::Mods::CMD);
    rt.frame(0.25);
    assert_eq!(ids(&rt.state), before);
}

#[test]
fn after_unpin_the_keyboard_goes_on_in_a_list_of_any_length() {
    let _scope = HeadlessScopeGuard::enter();
    let mut broken = Vec::new();
    for pins in [1, 7, 40, 41, 45] {
        let mut s = state();
        for i in 1..pins {
            change(&mut s, entry(Kind::Album, &format!("pin{i}")), Command::Pin);
        }
        visit(&mut s);
        let mut rt = still(s, (1100., 760.));
        rt.frame(0.25);
        let first = sidebar_key(&rt.state, SHORT, 0);
        rt.update(|_, tx| tx.focus(first, true));
        rt.frame(0.);
        press(&mut rt, Key::ContextMenu);
        rt.update(|_, tx| tx.focus("sidebar-unpin", true));
        rt.frame(0.);
        press(&mut rt, Key::Enter);
        for _ in 0..8 {
            rt.frame(0.075);
        }
        assert_eq!(rt.state.home.shortcuts.sidebar_pins[SHORT], pins - 1);
        let now = rt.presented_focus_key().map(str::to_string);
        press(&mut rt, Key::Down);
        rt.frame(0.25);
        let after = rt.presented_focus_key().map(str::to_string);
        if now.is_none() || after.is_none() {
            broken.push((pins, now, after));
        }
    }
    assert!(
        broken.is_empty(),
        "lost focus (pins, after unpin, Down): {broken:?}"
    );
}

#[test]
fn after_unpin_by_the_arrows_of_the_menu_they_go_on_in_the_list() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, _) = window(1280.);
    let first = sidebar_key(&rt.state, SHORT, 0);
    rt.update(|_, tx| tx.focus(first, true));
    rt.frame(0.);
    press(&mut rt, Key::ContextMenu);
    rt.frame(0.25);
    for _ in 0..12 {
        if rt.presented_focus_key() == Some("sidebar-unpin") {
            break;
        }
        press(&mut rt, Key::Down);
        rt.frame(0.04);
    }
    assert_eq!(rt.presented_focus_key(), Some("sidebar-unpin"));
    press(&mut rt, Key::Enter);
    for _ in 0..8 {
        rt.frame(0.075);
    }
    assert_eq!(rt.state.home.shortcuts.sidebar_pins[SHORT], 0);
    assert!(rt.find("sidebar-menu").is_none());
    press(&mut rt, Key::Down);
    rt.frame(0.25);
    assert!(
        rt.presented_focus_key().is_some(),
        "Down goes nowhere after Unpin"
    );
}

/// A window whose sign-in keeps its lists there. Nothing asks the network.
fn signed_in(
    paths: &featherplay_store::Paths,
    idle: &tokio::runtime::Runtime,
) -> (State, LibraryCache) {
    use featherplay_controller::controller::UiEvent;
    let mut s = state();
    s.transport.runtime = idle.handle().clone();
    let cache = LibraryCache::new(paths);
    s.transport.catalog.fixture_login(&cache, true);
    s.event(UiEvent::Account { signed_in: true });
    assert_eq!(storage(&s, &s.source()).unwrap().1, "");
    s.home.shortcuts.stored = Stored::load(&cache, "");
    s.home.shortcuts.loaded = true;
    s.home.shortcuts.loading = false;
    s.settings.sidebar_short = true;
    s.home.shortcuts.follow_recent();
    refresh(&mut s);
    (s, cache)
}

fn written() {
    assert!(task::finish_writes(std::time::Duration::from_secs(10)));
}

#[cfg(windows)]
#[test]
fn an_undo_that_could_not_be_written_goes_with_the_next_change() {
    use std::os::windows::fs::OpenOptionsExt;
    let _scope = HeadlessScopeGuard::enter();
    let idle = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let paths = featherplay_store::Paths::from_home(dir.path());
    let (mut s, cache) = signed_in(&paths, &idle);
    let album = entry(Kind::Album, "seen");
    let list = entry(Kind::Playlist, "PLheard");
    opened(&mut s, &album.item());
    opened(&mut s, &list.item());
    s.home.shortcuts.follow_recent();
    refresh(&mut s);
    let visits: Vec<_> = s.home.shortcuts.visits.iter().map(Entry::key).collect();
    remove(&mut s, &album);
    s.home.shortcuts.close_up(SHORT);
    written();
    assert_eq!(Stored::load(&cache, "").away, [album.key()]);
    let locked = std::fs::File::options()
        .read(true)
        .share_mode(6)
        .open(paths.cache.join("library/own/dismissed.json"))
        .unwrap();
    put_back(&mut s, &[album.key()], &[(1, album.clone())], &visits);
    written();
    assert!(ids(&s).contains(&album.id));
    drop(locked);
    remove(&mut s, &list);
    written();
    assert_eq!(Stored::load(&cache, "").away, [list.key()]);
}

#[test]
fn a_window_that_stood_open_writes_no_old_removal() {
    let _scope = HeadlessScopeGuard::enter();
    let idle = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let paths = featherplay_store::Paths::from_home(dir.path());
    let (mut a, cache) = signed_in(&paths, &idle);
    let album = entry(Kind::Album, "seen");
    let list = entry(Kind::Playlist, "PLheard");
    opened(&mut a, &album.item());
    opened(&mut a, &list.item());
    a.home.shortcuts.follow_recent();
    refresh(&mut a);
    remove(&mut a, &album);
    a.home.shortcuts.close_up(SHORT);
    written();
    let (mut b, cache2) = signed_in(&paths, &idle);
    assert_eq!(Stored::load(&cache2, "").away, [album.key()]);
    opened(&mut b, &album.item());
    written();
    assert!(Stored::load(&cache, "").away.is_empty());
    remove(&mut a, &list);
    written();
    let after = Stored::load(&cache2, "");
    assert_eq!(after.recent[0].key(), album.key());
    assert_eq!(after.away, [list.key()]);
}

#[test]
fn the_open_drawer_shows_what_is_said_and_the_undo_after_it() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, _) = window(480.);
    let before = ids(&rt.state);
    rt.update(|s, _| s.hold_copy());
    rt.click("sidebar");
    rt.settle_all();
    rt.click("away-sidebar-row-3-album:seen");
    wait_for(&mut rt, "removal", |rt| {
        ids(&rt.state).len() == 3 && rt.find("notice-undo").is_some()
    });
    rt.frame(0.25);
    let list = sidebar_key(&rt.state, SHORT, 1);
    rt.update(|_, tx| tx.focus(list, true));
    rt.frame(0.);
    press(&mut rt, Key::ContextMenu);
    rt.frame(0.25);
    assert!(rt.find("sidebar-copy").is_some());
    rt.click("sidebar-copy");
    rt.frame(0.25);
    assert!(rt.state.sidebar.open);
    assert_eq!(
        rt.state.said().as_deref(),
        Some("Wait until the last copy is done")
    );
    assert_eq!(says(&rt, "Wait until the last copy is done"), 1);
    // Once that was read the Undo is there again, before the drawer closes.
    for _ in 0..45 {
        rt.frame(0.20);
    }
    assert!(rt.find("notice-undo").is_some());
    press(&mut rt, Key::Escape);
    rt.frame(0.25);
    assert!(!rt.state.sidebar.open);
    assert_eq!(says(&rt, "Undo"), 1);
    rt.click("notice-undo");
    rt.frame(0.25);
    assert_eq!(ids(&rt.state), before);
}

#[test]
fn after_clear_by_key_the_keyboard_goes_to_the_last_pin() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, _) = window(1280.);
    let pin = sidebar_key(&rt.state, SHORT, 0);
    rt.update(|_, tx| tx.focus("clear-recent", true));
    rt.frame(0.);
    press(&mut rt, Key::Enter);
    wait_for(&mut rt, "an empty Recent", |rt| ids(&rt.state) == ["pin"]);
    rt.frame(0.25);
    assert_eq!(rt.presented_focus_key(), Some(&*pin));
}

#[test]
fn a_menu_that_the_pointer_opened_leaves_the_keyboard_in_the_list() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, _) = window(1280.);
    let (row, next) = (
        sidebar_key(&rt.state, SHORT, 0),
        sidebar_key(&rt.state, SHORT, 1),
    );
    let (x, y) = rt.find(&row).unwrap();
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.25);
    rt.update(|_, tx| tx.focus("sidebar-unpin", true));
    rt.frame(0.);
    press(&mut rt, Key::Enter);
    rt.frame(0.25);
    rt.frame(0.25);
    assert_eq!(rt.state.home.shortcuts.sidebar_pins[SHORT], 0);
    assert_eq!(rt.presented_focus_key(), Some(&*next));
}

#[test]
fn a_row_that_goes_takes_no_keyboard_from_elsewhere() {
    let _scope = HeadlessScopeGuard::enter();
    for wait in [0., 0.25] {
        let (mut rt, _) = window(1280.);
        let row = sidebar_key(&rt.state, SHORT, 2);
        rt.update(|_, tx| tx.focus(row, true));
        rt.frame(0.25);
        rt.update(|_, tx| tx.focus("sidebar", true));
        rt.frame(wait);
        rt.update(|s, _| remove(s, &entry(Kind::Album, "seen")));
        wait_for(&mut rt, "the row to go", |rt| ids(&rt.state).len() == 3);
        rt.frame(0.25);
        assert_eq!(rt.presented_focus_key(), Some("sidebar"), "{wait}");
    }
}

#[test]
fn what_pages_said_is_kept_until_a_whole_list_or_another_account_comes() {
    for list in [true, false] {
        let mut s = state();
        s.home.shortcuts.said = said::Said::default();
        let albums: Vec<_> = (0..320)
            .map(|i| entry(Kind::Album, &format!("a{i}")))
            .collect();
        for album in &albums {
            said::page_says(&mut s.home, &album.item(), false, Instant::now());
        }
        assert!(albums.iter().all(|album| unsaved(&s, album)));
        if list {
            library(&mut s.home, &[albums[0].item()], LibraryList::Albums);
            assert_eq!(has(&s, &albums[0]), Some(Has::Saved));
            assert!(unsaved(&s, &albums[1]));
            assert_eq!(s.home.shortcuts.said.len(), 0);
        } else {
            crate::home::reset(&mut s);
            assert!(albums.iter().all(|album| has(&s, album).is_none()));
        }
    }
}

/// Opens the menu of a row by its key.
fn menu_of(rt: &mut Runtime<State>, row: usize) {
    let key = sidebar_key(&rt.state, SHORT, row);
    rt.update(|_, tx| tx.focus(key, true));
    rt.frame(0.);
    press(rt, Key::ContextMenu);
    rt.frame(0.25);
    assert!(rt.find("sidebar-menu").is_some());
}

/// Removes the first shortcut of Home that isn't a pin, by its menu.
fn hide_first(rt: &mut Runtime<State>) -> String {
    let mut tiles = rt.state.home.shortcuts.tiles.iter();
    let first = tiles.position(|(_, pin)| !pin).unwrap();
    let key = rt.state.home.shortcuts.tiles[first].0.key();
    rt.update(|_, tx| tx.focus(format!("home-shortcut-{}", first + 1), true));
    rt.frame(0.);
    press(rt, Key::ContextMenu);
    rt.frame(0.25);
    rt.click("home-shortcut-action-Remove from Shortcuts");
    rt.frame(0.25);
    rt.frame(0.25);
    assert!(rt.state.said().unwrap().contains("Removed from Shortcuts"));
    assert!(hides(&rt.state, &key));
    key
}

fn hides(s: &State, key: &String) -> bool {
    s.home.shortcuts.stored.record.hidden.contains(key)
}

/// A row was taken out of Recent, which can be undone.
fn row_removed() -> Runtime<State> {
    let (mut rt, _) = window(1280.);
    rt.click("away-sidebar-row-3-album:seen");
    wait_for(&mut rt, "removal", |rt| {
        ids(&rt.state).len() == 3 && rt.find("notice-undo").is_some()
    });
    rt
}

#[test]
fn undo_by_key_is_for_the_newest_change_only() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = row_removed();
    let hidden = hide_first(&mut rt);
    for _ in 0..2 {
        crate::browse::tests::type_key(&mut rt, Key::Command('z'), rune::Mods::CMD);
        rt.frame(0.25);
        assert!(!hides(&rt.state, &hidden));
        assert_eq!(ids(&rt.state).len(), 3, "the older removal was undone");
    }
}

#[test]
fn undo_by_key_leaves_an_older_removal_behind_a_playlist_edit() {
    use featherplay_controller::controller::{PendingRemovalState, PlaylistEvent, UiEvent};
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = row_removed();
    let pending = PendingRemovalState {
        id: 900,
        playlist: PlaylistId("PLAfternoon123".into()),
        count: 1,
        hold: std::time::Duration::from_secs(5),
    };
    let event = PlaylistEvent::PendingRemoval(Some(pending));
    rt.update(|s, _| s.event(UiEvent::Playlist(event)));
    rt.frame(0.25);
    rt.frame(0.25);
    assert!(rt.find("notice-act").is_some());
    assert_eq!(says(&rt, "Undo"), 1);
    crate::browse::tests::type_key(&mut rt, Key::Command('z'), rune::Mods::CMD);
    assert_eq!(ids(&rt.state).len(), 3);
}

#[test]
fn after_a_copied_link_a_removed_shortcut_can_still_come_back() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut rt, _) = window(1280.);
    let hidden = hide_first(&mut rt);
    menu_of(&mut rt, 1);
    rt.click("sidebar-link");
    let write = rt.take_copy_request().unwrap();
    assert!(rt.complete_copy(write.id().unwrap(), Ok(())));
    rt.frame(0.25);
    assert_eq!(rt.state.said().as_deref(), Some("Link copied"));
    rt.pointer_move(1., 1.);
    for _ in 0..30 {
        rt.frame(0.20);
    }
    rt.click("notice-undo");
    assert!(!hides(&rt.state, &hidden));
}

#[test]
fn undo_goes_back_to_the_end_of_a_list_that_fitted_meanwhile() {
    let _scope = HeadlessScopeGuard::enter();
    for (pins, height, all) in [(4, 712., true), (1, 792., false)] {
        let (mut rt, scroller) = scrolled(pins, height, 0.);
        let (was, rows) = (top(&rt, scroller), ids(&rt.state));
        if all {
            rt.click("clear-recent");
        } else {
            let gone = rt.state.home.shortcuts.recent[4].clone();
            rt.update(move |s, _| remove(s, &gone));
        }
        for _ in 0..45 {
            rt.frame(1. / 60.);
        }
        assert!(was > 0. && ids(&rt.state).len() < rows.len());
        assert_eq!(rt.state.home.shortcuts.slide.reach.get().end, 0.);
        rt.click("notice-undo");
        for _ in 0..45 {
            rt.frame(1. / 60.);
        }
        assert_eq!(ids(&rt.state), rows);
        assert_eq!(top(&rt, scroller), was, "{pins} pins");
    }
}

#[cfg(windows)]
#[test]
fn an_undo_that_could_not_be_written_is_written_at_exit() {
    use std::os::windows::fs::OpenOptionsExt;
    let _scope = HeadlessScopeGuard::enter();
    let idle = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let paths = featherplay_store::Paths::from_home(dir.path());
    let (mut s, cache) = signed_in(&paths, &idle);
    let row = entry(Kind::Album, "seen");
    opened(&mut s, &row.item());
    s.home.shortcuts.follow_recent();
    refresh(&mut s);
    remove(&mut s, &row);
    s.home.shortcuts.close_up(SHORT);
    written();
    let locked = std::fs::File::options()
        .read(true)
        .share_mode(6)
        .open(paths.cache.join("library/own/dismissed.json"))
        .unwrap();
    put_back(&mut s, &[row.key()], &[(0, row.clone())], &[row.key()]);
    written();
    drop(locked);
    assert_eq!(Stored::load(&cache, "").away, [row.key()]);
    s.on_quit();
    written();
    assert!(Stored::load(&cache, "").away.is_empty());
}

/// A sign-in of this run alone, or one that is kept.
fn sign_in(
    kept: bool,
) -> (
    State,
    LibraryCache,
    tempfile::TempDir,
    tokio::runtime::Runtime,
) {
    use featherplay_controller::controller::UiEvent;
    let mut s = state();
    let idle = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    s.transport.runtime = idle.handle().clone();
    let dir = tempfile::tempdir().unwrap();
    let cache = LibraryCache::new(&featherplay_store::Paths::from_home(dir.path()));
    s.transport.catalog.fixture_login(&cache, kept);
    s.event(UiEvent::Account { signed_in: true });
    (s, cache, dir, idle)
}

#[test]
fn nothing_waits_for_a_disk_that_is_not_there() {
    let _scope = HeadlessScopeGuard::enter();
    let (mut s, _cache, _dir, _idle) = sign_in(false);
    assert!(reading(&s, &s.source()).is_none());
    for i in 0..300 {
        opened(&mut s, &entry(Kind::Album, &format!("album{i}")).item());
    }
    assert!(s.home.shortcuts.left.waits.lock().unwrap().is_empty());
}

#[test]
fn a_row_offers_pin_only_where_pins_can_be_kept() {
    use featherplay_controller::controller::UiEvent;
    let _scope = HeadlessScopeGuard::enter();
    for offline in [false, true] {
        let (mut s, cache, _dir, _idle) = sign_in(offline);
        let row = entry(Kind::Album, "heard");
        if offline {
            let list = LibraryList::Recent;
            cache.save("", list, &vec![row.clone()]).unwrap();
            s.transport.catalog.set(Source::Unreachable);
            s.event(UiEvent::Unreachable);
        } else {
            opened(&mut s, &row.item());
        }
        visit(&mut s);
        let mut rt = still(s, (1280., 900.));
        wait_for(&mut rt, "the row", |rt| ids(&rt.state) == ["heard"]);
        rt.frame(0.25);
        menu_of(&mut rt, 0);
        let tree = rt.accessibility_tree();
        let mut nodes = tree.nodes.iter();
        let pin = nodes.find(|(_, n)| n.author_id() == Some("sidebar-pin"));
        assert!(pin.unwrap().1.is_disabled(), "offline: {offline}");
        assert!(rt.find("sidebar-save").is_none());
    }
}

/// What can be told of a playlist, and by whom.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Word {
    /// Music's whole list, with it or without.
    Music(bool),
    /// The Library's: whether Music has it, and whether the website does. The website's part
    /// was asked for before the one before it, for another page.
    Both(bool, bool),
    /// What the sidebar asks the website for by itself.
    Website(bool),
    /// A list that broke off after it, by whose row it was.
    Part(bool),
    Page(bool),
    /// It was saved or removed here.
    Here(bool),
    Disk,
}

/// What the library has by all that was told, as (in it, whose it is was named).
#[derive(Default)]
struct Told {
    /// When, and whether each part has it.
    parts: [Option<(i32, bool)>; 2],
    yes: Option<(i32, bool)>,
    no: Option<i32>,
}

impl Told {
    fn part(&mut self, i: usize, at: i32, on: bool) {
        self.parts[i] = self.parts[i].max(Some((at, on)));
    }

    fn answer(&self) -> Option<(bool, bool)> {
        let listed = |i: usize| {
            self.parts[i]
                .filter(|(_, on)| *on)
                .map(|(at, _)| (at, i == 0))
        };
        let there = listed(0).max(listed(1));
        if let [Some((a, false)), Some((b, false))] = self.parts {
            let newer = |(at, _): &(i32, bool)| *at > a.min(b) && Some(*at) > self.no;
            return Some(
                self.yes
                    .filter(newer)
                    .map_or((false, true), |(_, who)| (true, who)),
            );
        }
        let last = self.yes.max(there);
        if self.no > last.map(|(at, _)| at) {
            return Some((false, true));
        }
        last.map(|(_, who)| (true, who))
    }
}

/// These were asked for in this order, and came in another one.
fn told(s: &mut State, words: &[Word], comes: &[usize]) {
    let list = entry(Kind::Playlist, "PLheard");
    let HomeItem::Playlist(card) = list.item() else {
        unreachable!()
    };
    let row = |web_only| {
        let card = card.clone();
        vec![HomeItem::Playlist(PlaylistSummary { web_only, ..card })]
    };
    let own = |on: bool| if on { vec![card.clone()] } else { Vec::new() };
    unread(s);
    let here = words.iter().position(|word| matches!(word, Word::Here(_)));
    let here = here.unwrap_or(0) as i32 * 10;
    let now = Instant::now();
    let time = |at: i32| {
        let by = std::time::Duration::from_secs(at.abs_diff(here).into());
        Some(if at < here { now - by } else { now + by })
    };
    let mut model = Told::default();
    for (n, i) in comes.iter().enumerate() {
        let (at, playlists) = (*i as i32 * 10, LibraryList::Playlists);
        match words[*i] {
            Word::Music(on) => {
                let rows = if on { row(false) } else { Vec::new() };
                s.home.playlist_cards(&rows, true, time(at));
                model.part(0, at, on);
            }
            Word::Both(music, web) => {
                // What both have comes as a row of Music.
                let rows = if music || web {
                    row(!music)
                } else {
                    Vec::new()
                };
                let (asked, web_own) = ([time(at), time(at - 15)], own(web));
                let web_own = Some(&*web_own);
                library_read(&mut s.home, &rows, playlists, [true; 2], asked, web_own);
                model.part(0, at, music);
                model.part(1, at - 15, web);
            }
            Word::Website(on) => {
                let Some(music) = s.home.shortcuts.said.asked(Kind::Playlist, false) else {
                    continue;
                };
                let known = s.home.shortcuts.stored.library[0].iter();
                let mut rows: Vec<_> = known.filter(|e| !e.web_only).map(Entry::item).collect();
                let both = rows.iter().any(|item| browse::card_id(item) == list.id);
                if on && !both {
                    rows.extend(row(true));
                }
                let (asked, web_own) = ([Some(music), time(at)], own(on));
                let web_own = Some(&*web_own);
                library_read(&mut s.home, &rows, playlists, [true; 2], asked, web_own);
                model.part(1, at, on);
            }
            Word::Part(web) => {
                library_read(
                    &mut s.home,
                    &row(web),
                    playlists,
                    [false; 2],
                    [time(at); 2],
                    None,
                );
                // Also this one is late if the part is held from later.
                if model.parts[usize::from(web)].is_none_or(|(held, _)| held < at) {
                    model.yes = model.yes.max(Some((at, !web)));
                }
            }
            Word::Page(on) => {
                said::page_says(&mut s.home, &row(false)[0], on, time(at).unwrap());
                if on {
                    model.yes = model.yes.max(Some((at, true)));
                } else {
                    model.no = model.no.max(Some(at));
                }
            }
            Word::Here(on) => {
                changed(s, &[(row(false).remove(0), vec![list.id.clone()])], on);
                if on {
                    model.yes = model.yes.max(Some((at, true)));
                } else {
                    model.no = model.no.max(Some(at));
                }
            }
            Word::Disk => {
                library_read(
                    &mut s.home,
                    &row(false),
                    playlists,
                    [true; 2],
                    [None; 2],
                    None,
                );
            }
        }
        let (has, case) = (has(s, &list), &comes[..=n]);
        match model.answer() {
            None => assert_eq!(has, None, "{words:?} as {case:?}"),
            Some((false, _)) => assert_eq!(has, Some(Has::No), "{words:?} as {case:?}"),
            Some((true, true)) => assert_eq!(has, Some(Has::Saved), "{words:?} as {case:?}"),
            // Nobody named the owner lately. It can be known from before.
            Some(_) => assert_ne!(has, Some(Has::No), "{words:?} as {case:?}"),
        }
    }
}

/// Every order in which three answers can come, and some of five.
#[test]
fn whatever_comes_late_the_newest_word_on_a_playlist_counts() {
    use Word::*;
    let all = [
        Music(true),
        Music(false),
        Both(true, false),
        Both(false, true),
        Both(true, true),
        Both(false, false),
        Website(true),
        Website(false),
        Part(false),
        Part(true),
        Page(true),
        Page(false),
        Here(true),
        Here(false),
        Disk,
    ];
    let mut s = state();
    let mut check = |words: &[Word], comes: &[usize]| {
        let here = |i: &usize| matches!(words[*i], Here(_));
        let mut changes = comes.iter().filter(|i| here(i));
        let change = changes.next();
        // What is asked after a change here can't come before it.
        let early = change.is_some_and(|c| comes.iter().take_while(|i| *i != c).any(|i| i > c));
        if changes.next().is_none() && !early {
            told(&mut s, words, comes);
        }
    };
    let orders = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    for (a, b) in all.iter().flat_map(|a| all.iter().map(move |b| (*a, *b))) {
        for c in all {
            orders.iter().for_each(|comes| check(&[a, b, c], comes));
        }
    }
    let mut seed = 1_u64;
    let mut pick = |most: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as usize % most
    };
    for _ in 0..20_000 {
        let words: [Word; 5] = std::array::from_fn(|_| all[pick(all.len())]);
        let mut comes = [0, 1, 2, 3, 4];
        for i in (1..5).rev() {
            comes.swap(i, pick(i + 1));
        }
        check(&words, &comes);
    }
}

/// A website list without it, joined with rows of Music that have it, says nothing for it.
#[test]
fn a_row_of_music_is_not_the_website_s_word() {
    use featherplay_ytm::api::{LibraryRead, WebLists};
    let row = entry(Kind::Playlist, "PLAfternoon123");
    let HomeItem::Playlist(card) = row.item() else {
        unreachable!()
    };
    let web = WebLists {
        complete: true,
        ..WebLists::default()
    };
    let read = web.merge(LibraryRead::complete(vec![card]), false);
    let cards: Vec<_> = read.rows.into_iter().map(HomeItem::Playlist).collect();
    let start = Instant::now();
    let at = |n| start + std::time::Duration::from_secs(n);
    // The page said no after Music's list was asked for, or a newer one of these lacks it.
    for by_page in [true, false] {
        let mut s = state();
        unread(&mut s);
        if by_page {
            s.home.playlist_cards(&[row.item()], true, Some(at(0)));
            said::page_says(&mut s.home, &row.item(), false, at(1));
        } else {
            s.home.playlist_cards(&[], true, Some(at(1)));
        }
        let (list, asked) = (LibraryList::Playlists, [Some(at(0)), Some(at(2))]);
        let web = Some(&*web.playlists);
        library_read(&mut s.home, &cards, list, [true; 2], asked, web);
        assert_eq!(has(&s, &row), Some(Has::No), "by its page: {by_page}");
    }
}

/// The lists can lack a playlist for a while after it was saved, and be here before the disk.
#[test]
fn a_confirmed_save_from_the_disk_counts_after_the_lists() {
    use featherplay_controller::controller::UiEvent;
    let _scope = HeadlessScopeGuard::enter();
    // What a page said, or was done here, before the disk was read counts for more.
    for page_said_no in [false, true] {
        let mut s = state();
        let idle = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        s.transport.runtime = idle.handle().clone();
        let dir = tempfile::tempdir().unwrap();
        let cache = LibraryCache::new(&featherplay_store::Paths::from_home(dir.path()));
        s.transport.catalog.fixture_login(&cache, true);
        let row = entry(Kind::Playlist, "PLAfternoon123");
        let HomeItem::Playlist(card) = row.item() else {
            unreachable!()
        };
        let saved = [(std::time::SystemTime::now(), card)];
        let kept = LibraryList::ConfirmedPlaylists;
        cache.save("", kept, &saved).unwrap();
        cache.save("", LibraryList::Recent, &[&row]).unwrap();
        s.event(UiEvent::Account { signed_in: true });
        visit(&mut s);
        assert!(!s.home.shortcuts.loaded);
        let (list, asked) = (LibraryList::Playlists, Some(Instant::now()));
        library_read(&mut s.home, &[], list, [true; 2], [asked; 2], None);
        if page_said_no {
            said::page_says(&mut s.home, &row.item(), false, Instant::now());
        }
        let mut rt = still(s, (1280., 900.));
        wait_for(&mut rt, "the disk", |rt| rt.state.home.shortcuts.loaded);
        rt.frame(0.25);
        assert!(rt.state.home.known(&row.id).is_some());
        assert_eq!(ids(&rt.state), [row.id.as_str()]);
        menu_of(&mut rt, 0);
        assert_eq!(rt.find("sidebar-save").is_some(), page_said_no);
        assert_eq!(rt.find("sidebar-remove").is_some(), !page_said_no);
    }
}

/// Pinning what was just taken off Home takes the offer to undo that along. Another tile's
/// pin leaves it.
#[test]
fn a_pin_ends_the_undo_of_its_own_removal() {
    let _scope = HeadlessScopeGuard::enter();
    for same in [true, false] {
        let mut s = state();
        let mut tiles = s.home.shortcuts.tiles.iter().filter(|(_, pin)| !pin);
        let tile = tiles.next().unwrap().0.clone();
        let other = tiles.next().unwrap().0.clone();
        opened(&mut s, &other.item());
        opened(&mut s, &tile.item());
        visit(&mut s);
        let mut rt = still(s, (1280., 900.));
        rt.frame(0.25);
        let key = hide_first(&mut rt);
        let pinned = if same { &tile } else { &other };
        assert_eq!(key, tile.key());
        let row = ids(&rt.state).iter().position(|id| *id == pinned.id);
        menu_of(&mut rt, row.unwrap());
        rt.click("sidebar-pin");
        rt.frame(0.25);
        assert_eq!(hides(&rt.state, &key), !same);
        assert!(rt.state.said().unwrap().contains("Pinned"));
        rt.pointer_move(1., 1.);
        for _ in 0..30 {
            rt.frame(0.2);
        }
        assert_eq!(rt.find("notice-undo").is_some(), !same, "same: {same}");
        if !same {
            rt.click("notice-undo");
            assert!(!hides(&rt.state, &key));
        }
    }
}
