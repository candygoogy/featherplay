use super::*;
use crate::browse::tests::{still, type_key};
use rune::{Runtime, tooling::HeadlessScopeGuard};

fn click(rt: &mut Runtime<State>, key: &str) {
    rt.click(key);
    rt.frame(0.005);
    rt.frame(0.25);
}

fn drag(rt: &mut Runtime<State>, from: &str, to: &str) {
    let (x, y) = rt.find(from).unwrap_or_else(|| panic!("missing {from}"));
    let (end, top) = rt.find(to).unwrap_or_else(|| panic!("missing {to}"));
    rt.pointer_down(x, y);
    rt.pointer_move(x + 12., y);
    rt.pointer_move(end, top);
    rt.frame(0.02);
    release(rt, end, top);
}

fn release(rt: &mut Runtime<State>, x: f32, y: f32) {
    rt.pointer_up(x, y);
    // Let Rune deliver the drop before the headless clock advances past timers.
    rt.frame(0.005);
    rt.frame(0.25);
}

#[test]
fn dropping_on_a_closed_folder_between_members_and_out_keeps_the_service_untouched() {
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("folders", true).unwrap();
    let mut rt = still(s, (1280., 1080.));
    let mut actions = rt.state.transport.capture_actions();
    let a = list(&rt.state)[0].id.clone();
    let b = list(&rt.state)[1].id.clone();
    let member = "sidebar-row-0-playlist:PLfolder1";
    let target = Place::Sidebar.key(&b);
    drag(&mut rt, member, "sidebar-row-0-playlist:PLfolder6");
    assert_eq!(folder_of(&rt.state, "PLfolder1"), Some(&a));
    drag(&mut rt, member, &target);
    assert_eq!(folder_of(&rt.state, "PLfolder1"), Some(&b));
    assert!(
        rt.state
            .said()
            .unwrap()
            .contains("Moved Weather station to At home")
    );
    assert!(!get(&rt.state, &b).unwrap().open);
    assert!(rt.find(member).is_none());
    click(&mut rt, &target);
    drag(&mut rt, member, "sidebar-row-0-playlist:PLfolder0");
    assert_eq!(folder_of(&rt.state, "PLfolder1"), Some(&a));
    click(&mut rt, &Place::Library.key(&a));
    drag(&mut rt, "card-PLfolder1", "folder-back");
    assert_eq!(folder_of(&rt.state, "PLfolder1"), None);
    assert!(
        rt.state
            .said()
            .unwrap()
            .contains("Removed Weather station from Long drives")
    );
    type_key(&mut rt, Key::Command('z'), Mods::CMD);
    assert_eq!(folder_of(&rt.state, "PLfolder1"), Some(&a));
    let catalog = rt.state.transport.catalog.fixtures().unwrap();
    for id in ["PLfolder0", "PLfolder6"] {
        let target = featherplay_core::model::PlaylistId(id.into());
        assert!(
            catalog.added(&target).is_empty(),
            "a move added songs to {id}"
        );
    }
    assert!(
        actions.try_recv().is_err(),
        "a folder drop sent a player action"
    );
}

#[test]
fn a_folder_with_only_pinned_playlists_says_where_they_are() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("folders", true).unwrap();
    let id = create_with(&mut s, "Snow", &[], Some(0)).unwrap();
    set_open(&mut s, &id, true).unwrap();
    let mut rt = still(s, (1280., 1080.));
    // Let the virtual rows mount before lifting one of them.
    rt.frame(0.25);
    let says = |rt: &Runtime<State>, what: &str| {
        let all = rt.elements();
        all.iter().any(|e| e.text.as_deref() == Some(what))
    };
    let [none, one, two] = ["Drop a playlist here", "1 pinned above", "2 pinned above"];
    assert!(says(&rt, none));
    let row = |n: usize| format!("sidebar-row-0-playlist:PLfolder{n}");
    let rows = |rt: &Runtime<State>, n: usize| {
        let (all, key) = (rt.elements(), row(n));
        all.iter()
            .filter(|e| e.key.as_deref() == Some(&key))
            .count()
    };
    // The one that is pinned already stays there.
    let at = rt.presented(&row(3)).unwrap().0;
    drag(&mut rt, &row(3), &format!("empty-{}", id.0));
    assert_eq!(folder_of(&rt.state, "PLfolder3"), Some(&id));
    assert!(says(&rt, one) && !says(&rt, none));
    assert_eq!((rows(&rt, 3), rt.presented(&row(3)).unwrap().0), (1, at));

    // One that can be seen in it speaks for itself.
    drag(&mut rt, &row(6), &format!("empty-{}", id.0));
    assert_eq!(folder_of(&rt.state, "PLfolder6"), Some(&id));
    assert!(!says(&rt, one) && !says(&rt, none) && rows(&rt, 6) == 1);
    let pin = |rt: &mut Runtime<State>, on: bool| {
        rt.update(|s, _| {
            let cards = s.home.playlist_preview();
            for n in [3, 6] {
                crate::home::pin_card(s, &cards[n], on);
            }
        });
        rt.frame(0.005);
        rt.frame(0.25);
    };
    pin(&mut rt, true);
    assert!(says(&rt, two) && !says(&rt, one) && !says(&rt, none));
    pin(&mut rt, false);
    assert!(!says(&rt, two) && rows(&rt, 3) == 1 && rows(&rt, 6) == 1);
}

#[test]
fn folders_with_one_name_are_told_apart() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("folders", true).unwrap();
    let [a, b] = [0, 1].map(|i| list(&s)[i].clone());
    let names = [&a, &b].map(|f| {
        let id = &f.playlists[0];
        let name = s.home.folder_choices().find(|(p, _)| p == id).unwrap().1;
        name.to_owned()
    });
    let ids: Arc<[String]> = ["PLfolder8".to_owned()].into();
    move_menu(&mut s, Place::Sidebar, ids, "sidebar-create".into(), None);
    let mut rt = still(s, (1100., 760.));
    rt.frame(0.25);
    let small = |rt: &Runtime<State>, f: &Folder| {
        let key = format!("to-{}", f.id.0);
        let tree = rt.accessibility_tree();
        let node = tree.nodes.iter().find(|(_, n)| n.author_id() == Some(&key));
        node.unwrap().1.description().unwrap().to_owned()
    };
    assert_eq!(small(&rt, &a), "3 playlists");
    rt.update(|s, _| assert!(rename(s, &b.id, &a.name).unwrap()));
    rt.frame(0.25);
    for (folder, name) in [&a, &b].into_iter().zip(names) {
        assert_eq!(small(&rt, folder), format!("{name} · 3 playlists"));
    }
    rt.update(|s, _| {
        for id in a.playlists.iter().chain(&b.playlists) {
            file(s, std::slice::from_ref(id), None, None).unwrap();
        }
    });
    rt.frame(0.25);
    for (folder, at) in [(&a, 1), (&b, 2)] {
        let place = format!("Folder {at} in the sidebar · 0 playlists");
        assert_eq!(small(&rt, folder), place);
    }
}

#[test]
fn keyboard_names_moves_and_cancels_by_identity() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = still(crate::probe::start("folders", true).unwrap(), (1100., 760.));
    let first = list(&rt.state)[0].id.clone();
    let key = Place::Sidebar.key(&first);
    rt.update(|_, tx| tx.focus(&key, true));
    rt.frame(0.);
    type_key(&mut rt, Key::Left, Mods::NONE);
    assert!(!get(&rt.state, &first).unwrap().open);
    type_key(&mut rt, Key::Down, Mods::ALT);
    assert_eq!(list(&rt.state)[1].id, first);
    type_key(&mut rt, Key::Function(2), Mods::NONE);
    assert!(rt.find("folder-name").is_some());
    type_key(&mut rt, Key::Text("Snow".into()), Mods::NONE);
    type_key(&mut rt, Key::Enter, Mods::NONE);
    assert_eq!(get(&rt.state, &first).unwrap().name, "Snow");
    type_key(&mut rt, Key::Function(2), Mods::NONE);
    type_key(&mut rt, Key::Escape, Mods::NONE);
    assert!(rt.find("folder-name").is_none());
    assert_eq!(get(&rt.state, &first).unwrap().name, "Snow");
    type_key(&mut rt, Key::Function(10), Mods::SHIFT);
    rt.frame(0.25);
    assert!(rt.find("folder-delete").is_some());
    type_key(&mut rt, Key::Escape, Mods::NONE);
    rt.update(|_, tx| tx.focus("sidebar-create", true));
    rt.frame(0.);
    type_key(&mut rt, Key::Function(10), Mods::SHIFT);
    rt.frame(0.25);
    assert!(rt.find("folder-new").is_some());
}

#[test]
fn undo_uses_the_newer_of_a_rename_and_an_unrelated_notice() {
    let _scope = HeadlessScopeGuard::enter();
    for rename_last in [true, false] {
        let mut rt = still(crate::probe::start("folders", true).unwrap(), (1100., 760.));
        let first = list(&rt.state)[0].clone();
        let undone = std::rc::Rc::new(std::cell::Cell::new(false));
        let notice = |rt: &mut Runtime<State>| {
            let flag = undone.clone();
            rt.update(|s, _| {
                s.tell(Message::line("Artist blocked").undo(s.tr("Undo"), move |_| flag.set(true)));
            });
        };
        if rename_last {
            notice(&mut rt);
        }
        rt.update(|_, tx| tx.focus(Place::Sidebar.key(&first.id), true));
        rt.frame(0.);
        type_key(&mut rt, Key::Function(2), Mods::NONE);
        type_key(&mut rt, Key::Text("Snow".into()), Mods::NONE);
        type_key(&mut rt, Key::Enter, Mods::NONE);
        assert_eq!(get(&rt.state, &first.id).unwrap().name, "Snow");
        if !rename_last {
            notice(&mut rt);
        }
        type_key(&mut rt, Key::Command('z'), Mods::CMD);
        assert_eq!(undone.get(), !rename_last);
        assert_eq!(
            get(&rt.state, &first.id).unwrap().name,
            if rename_last { &first.name } else { "Snow" }
        );
    }
}

#[test]
fn creating_with_a_playlist_is_atomic_and_undo_restores_its_original_slot() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("folders", true).unwrap();
    let before = s.folders.data.clone();
    assert_eq!(
        create_with(&mut s, "Bad", &["PLfolder6".into(), "LM".into()], Some(0)),
        Err(Error::InvalidPlaylist)
    );
    assert_eq!(s.folders.data, before);
    let id = create_with(&mut s, "Late", &["PLfolder1".into()], Some(0)).unwrap();
    assert_eq!(folder_of(&s, "PLfolder1"), Some(&id));
    assert!(undo(&mut s).unwrap());
    assert_eq!(list(&s), before.folders());
}

#[test]
fn searching_finds_a_pinned_member_and_sorting_never_writes_its_order() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = still(
        crate::probe::start("folders", true).unwrap(),
        (1100., 1120.),
    );
    let before = rt.state.folders.data.clone();
    let folder = &before.folders()[1].id;
    let key = Place::Library.key(folder);
    let pin = "sidebar-row-0-playlist:PLfolder3";
    let card = "card-PLfolder3";
    click(&mut rt, &Place::Sidebar.key(folder));
    assert_eq!(
        rt.elements()
            .iter()
            .filter(|e| e.key.as_deref() == Some(pin))
            .count(),
        1
    );
    assert!(rt.find(card).is_none());
    click(&mut rt, "library-find");
    type_key(&mut rt, Key::Text("tram".into()), Mods::NONE);
    assert!(rt.find(card).is_some());
    assert!(rt.find(&key).is_none());
    type_key(&mut rt, Key::Escape, Mods::NONE);
    rt.frame(0.005);
    rt.frame(0.25);
    for part in [
        "library-size",
        "library-view-List",
        "browse-sort",
        "library-Title-Ascending",
        &key,
    ] {
        assert!(rt.find(part).is_some(), "missing {part}");
        click(&mut rt, part);
    }
    assert!(rt.find("folder-back").is_some());
    assert!(rt.find(card).is_some());
    rt.update(|_, tx| tx.focus(card, true));
    rt.frame(0.);
    type_key(&mut rt, Key::Down, Mods::ALT);
    assert_eq!(
        get(&rt.state, folder).unwrap().playlists,
        before.folders()[1].playlists
    );
    click(&mut rt, "folder-back");
    assert_eq!(rt.presented_focus_key(), Some(key.as_str()));
}

#[test]
fn the_plain_shelf_becomes_the_saved_shelf_only_for_its_account() {
    let _scope = HeadlessScopeGuard::enter();
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::from_home(dir.path());
    let owner = "owner_a";
    let folder = {
        let mut s = crate::probe::start("folders", true).unwrap();
        s.folders.test_backing = Some((paths.clone(), owner.into()));
        reset(&mut s);
        let id = create_with(&mut s, "Overnight", &["PLfolder1".into()], None).unwrap();
        set_open(&mut s, &id, false).unwrap();
        super::super::tests::flush(&s);
        id
    };
    let mut s = crate::probe::start("folders", true).unwrap();
    reset(&mut s);
    s.folders.loading = true;
    let mut rt = still(s, (1280., 960.));
    let name = Place::Library.key(&folder);
    let loose = "card-PLfolder1";
    assert!(rt.find(loose).is_some());
    assert!(rt.find(&name).is_none());
    rt.update(|s, _| finish_load(s, store::load(&paths, owner), None));
    rt.frame(0.25);
    assert!(rt.find(loose).is_none());
    assert!(rt.find(&name).is_some());
    rt.update(|s, _| {
        reset(s);
        finish_load(s, store::load(&paths, "owner_b"), None);
    });
    rt.frame(0.25);
    assert!(rt.find(loose).is_some());
    assert!(rt.find(&name).is_none());
}

#[test]
fn keyboard_deletion_focuses_the_following_row() {
    let _scope = HeadlessScopeGuard::enter();
    for (place, index, open) in [
        (Place::Sidebar, 0, false),
        (Place::Library, 0, false),
        (Place::Library, 0, true),
        (Place::Sidebar, 2, false),
    ] {
        let mut s = crate::probe::start("folders", true).unwrap();
        if index == 2 {
            // Nothing follows the last folder.
            s.home.playlist_cards(&[], true, Some(Instant::now()));
        }
        let mut rt = still(s, (1100., 1120.));
        let target = place.key(&list(&rt.state)[index].id);
        let next = place.key(&list(&rt.state)[1].id);
        if open {
            click(&mut rt, &target);
            rt.update(|_, tx| tx.focus("folder-tools", true));
            rt.frame(0.);
            type_key(&mut rt, Key::Enter, Mods::NONE);
        } else {
            rt.update(|_, tx| tx.focus(&target, true));
            rt.frame(0.);
            type_key(&mut rt, Key::Function(10), Mods::SHIFT);
        }
        rt.frame(0.25);
        rt.update(|_, tx| tx.focus("folder-delete", true));
        rt.frame(0.);
        type_key(&mut rt, Key::Enter, Mods::NONE);
        rt.frame(0.25);
        assert!(rt.find(&target).is_none());
        assert_eq!(rt.presented_focus_key(), Some(next.as_str()));
    }
}

#[test]
fn resting_on_a_folder_holds_the_edge_and_keeps_the_target_clear() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = still(crate::probe::start("folders", true).unwrap(), (1100., 920.));
    // Let the virtual rows mount before lifting one of them.
    rt.frame(0.25);
    let target = list(&rt.state)[1].id.clone();
    let key = Place::Sidebar.key(&target);
    let (x, y) = rt.find("sidebar-row-0-playlist:PLfolder1").unwrap();
    let (a, b) = rt.find(&key).unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(x + 12., y);
    rt.pointer_move(a, b);
    for _ in 0..60 {
        rt.frame(1. / 60.);
    }
    // Take out of folder reserves one row at the bottom during the drag.
    let [_, top, _, h] = rt.presented("sidebar-list-0").unwrap().0;
    assert!(
        (0. ..48.).contains(&(top + h - b)),
        "outside edge {top} {h} {b}"
    );
    assert_eq!(rt.find(&key), Some((a, b)));
    let [_, y, _, h] = rt.app_drag_preview_rect().unwrap();
    assert!(y + h < b - 20.);
    release(&mut rt, a, b);
    assert_eq!(folder_of(&rt.state, "PLfolder1"), Some(&target));
}
