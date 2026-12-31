use super::super::sidebar::sidebar_key;
use super::*;
use crate::browse::tests::{still, wait_for};
use crate::probe::press;
use rune::{Key, Runtime, tooling::HeadlessScopeGuard};

/// The rows of the open menu by their names, in their order.
fn rows(rt: &Runtime<State>, menu: &str) -> Vec<String> {
    let within = |path: &str| path.split('/').any(|part| part == menu);
    let all = rt.elements().into_iter();
    all.filter(|e| within(&e.path) && !e.exiting && e.role == "menuitem")
        .filter_map(|e| e.label)
        .collect()
}

fn open_tools(rt: &mut Runtime<State>, key: &str) {
    rt.update(|_, tx| tx.focus(key.to_owned(), true));
    rt.frame(0.);
    press(rt, Key::Enter);
    rt.frame(0.25);
}

fn escape(rt: &mut Runtime<State>) {
    press(rt, Key::Escape);
    rt.frame(0.25);
}

fn owned() -> Runtime<State> {
    let mut s = crate::probe::start("playlist", true).unwrap();
    let list = browse::playlist(&s).unwrap().summary.clone();
    assert!(list.owned);
    let lists = [HomeItem::Playlist(list)];
    library(&mut s.home, &lists, LibraryList::Playlists);
    s.settings.sidebar_short = false;
    let mut rt = still(s, (1280., 900.));
    rt.frame(0.25);
    rt
}

#[test]
fn both_album_rating_commands_fit_in_portuguese() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("album", true).unwrap();
    s.settings.language = "pt-BR".into();
    crate::i18n::Language::new(&s.settings);
    let mut rt = still(s, (480., 600.));
    rt.frame(0.25);
    open_tools(&mut rt, ALBUM_TOOLS);
    for key in ["album-dislike", "album-remove-dislikes"] {
        let row = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap();
        let name = row.label.unwrap();
        assert!(name.contains("Não é para mim"));
        let width = rt.presented(key).unwrap().0[2];
        // The row has two insets, an icon and the gap beside it.
        let room = width - 10. - 12. - 20. - 12.;
        assert!(slots::wide(&name, Type::Text.style(), 0.) <= room, "{name}");
    }
}

#[test]
fn the_playlist_copy_command_and_recent_status_fit_in_portuguese() {
    let _scope = HeadlessScopeGuard::enter();
    let fits = |rt: &Runtime<State>, name| {
        let label = rt.state.tr(name);
        assert_ne!(label, name);
        let text = rt
            .elements()
            .into_iter()
            .find(|e| e.text.as_deref() == Some(&label))
            .unwrap();
        assert!(!text.text_cut, "{label} in {:?}", text.rect);
    };

    // At 480 px and 150% the button leaves only one side of the window for the menu.
    let s = crate::probe::start("still-playlist", true).unwrap();
    featherplay_core::i18n::select("pt-BR");
    let mut rt = still(s, (320., 507.));
    rt.frame(0.25);
    open_tools(&mut rt, PLAYLIST_TOOLS);
    fits(&rt, "Copy to a new playlist…");
    drop(rt);

    let mut s = crate::probe::start("still-home-returning", true).unwrap();
    featherplay_core::i18n::select("pt-BR");
    crate::home::preview_recent(&mut s, 1, 5);
    let mut rt = still(s, (1100., 850.));
    rt.frame(0.25);
    fits(&rt, "Not saved");
}

#[test]
fn the_page_has_the_menu_of_the_sidebar_without_the_buttons_beside_it() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = owned();
    let slot = sidebar_list(&rt.state);
    let row = sidebar_key(&rt.state, slot, 0);
    rt.update(|_, tx| tx.focus(row, true));
    rt.frame(0.);
    press(&mut rt, Key::ContextMenu);
    let mut sidebar = rows(&rt, "sidebar-menu");
    assert_eq!(sidebar[..2], ["Play", "Shuffle"]);
    assert_eq!(sidebar.last().unwrap(), "Delete…");
    escape(&mut rt);

    open_tools(&mut rt, PLAYLIST_TOOLS);
    sidebar.drain(..2);
    assert_eq!(rows(&rt, "playlist-menu"), sidebar);
    assert!(rt.find("dialog-layer").is_none());
    escape(&mut rt);
    assert!(rt.find("playlist-menu").is_none());
    assert_eq!(rt.presented_focus_key(), Some(PLAYLIST_TOOLS));

    // Without its songs there are no buttons, so the menu has them.
    rt.update(|s, _| browse::tests::unread(s));
    rt.frame(0.);
    open_tools(&mut rt, PLAYLIST_TOOLS);
    let early = rows(&rt, "playlist-menu");
    assert_eq!(early[..2], ["Play", "Shuffle"]);
    assert_eq!(early.last(), sidebar.last());
}

#[test]
fn picked_songs_have_their_own_commands_in_the_same_menu() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = owned();
    rt.click("playlist-pick-1");
    rt.frame(0.25);
    open_tools(&mut rt, PLAYLIST_TOOLS);
    assert_eq!(
        rows(&rt, "playlist-menu"),
        [
            "Play next",
            "Add to queue",
            "Add to playlist",
            "Move up",
            "Move down",
            "Remove from playlist",
            "Clear selection"
        ]
    );
    let first = browse::playlist(&rt.state).unwrap().tracks[1].id.clone();
    rt.click("playlist-up");
    rt.frame(0.25);
    assert!(rt.find("playlist-menu").is_none());
    assert_eq!(browse::playlist(&rt.state).unwrap().tracks[0].id, first);
    open_tools(&mut rt, PLAYLIST_TOOLS);
    rt.click("playlist-unpick");
    rt.frame(0.25);
    assert!(!playlists::selected(&rt.state, 0));
    assert!(rt.find("playlist-menu").is_none());
}

#[test]
fn a_list_that_was_only_heard_can_be_saved_or_taken_out() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("home-returning", true).unwrap();
    s.settings.sidebar_short = true;
    let lists = s.transport.catalog.fixtures().unwrap();
    let lists = lists.library_playlists().unwrap();
    let mut heard = lists[0].clone();
    heard.owned = false;
    let others: Vec<_> = lists.into_iter().skip(1).map(HomeItem::Playlist).collect();
    library(&mut s.home, &others, LibraryList::Playlists);
    s.home.shortcuts.stored.recent.clear();
    s.home.shortcuts.stored.record.played.clear();
    s.home.shortcuts.visits = vec![Entry::card(&HomeItem::Playlist(heard)).unwrap()];
    visit(&mut s);
    let mut rt = still(s, (1280., 900.));
    rt.frame(0.25);
    let row = sidebar_key(&rt.state, SHORT, 0);
    let menu = |rt: &mut Runtime<State>| {
        rt.update(|_, tx| tx.focus(row.clone(), true));
        rt.frame(0.);
        press(rt, Key::ContextMenu);
        rt.frame(0.25);
        let rows = rows(rt, "sidebar-menu");
        rows[rows.len() - 2..].to_vec()
    };
    let recent = "Remove from Recent";
    assert_eq!(menu(&mut rt), ["Save to library", recent]);
    rt.click("sidebar-save");
    wait_for(&mut rt, "the save", |rt| {
        has(&rt.state, &rt.state.home.shortcuts.recent[0]) == Some(Has::Saved)
    });
    rt.frame(0.25);
    assert_eq!(menu(&mut rt), [recent, "Remove from library"]);
}

#[test]
fn a_link_is_copied_before_the_page_has_its_name() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = owned();
    rt.update(|s, _| {
        browse::tests::unread(s);
        let sc = &mut s.home.shortcuts;
        sc.stored.library[Kind::Playlist as usize].clear();
        sc.playlists.clear();
        sc.recent.clear();
        sc.pins.clear();
        sc.reorder(Kind::Playlist as usize);
    });
    rt.frame(0.);
    open_tools(&mut rt, PLAYLIST_TOOLS);
    let list = rows(&rt, "playlist-menu");
    // Nor is it known yet whether the library has it.
    assert!(!list.iter().any(|row| row == "Save to library"), "{list:?}");
    rt.click("playlist-link");
    rt.frame(0.25);
    assert!(rt.find("playlist-menu").is_none());
    assert!(
        rt.take_copy_request().is_some(),
        "no copy request, menu had {list:?}"
    );
}

#[test]
fn signed_out_the_page_offers_save_and_leads_to_the_sign_in() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-playlist", true).unwrap();
    browse::tests::signed_out(&mut s);
    let mut rt = still(s, (1280., 900.));
    rt.frame(0.25);
    open_tools(&mut rt, PLAYLIST_TOOLS);
    let list = rows(&rt, "playlist-menu");
    assert_eq!(list.last().unwrap(), "Save to library", "{list:?}");
    rt.click("playlist-save");
    rt.frame(0.25);
    assert_eq!(rt.state.page, Page::Account);
}
