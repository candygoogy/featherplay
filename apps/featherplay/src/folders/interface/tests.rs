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
    rt.pointer_up(end, top);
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
    assert!(!get(&rt.state, &b).unwrap().open);
    assert!(rt.find(member).is_none());
    click(&mut rt, &target);
    drag(&mut rt, member, "sidebar-row-0-playlist:PLfolder0");
    assert_eq!(folder_of(&rt.state, "PLfolder1"), Some(&a));
    click(&mut rt, &Place::Library.key(&a));
    drag(&mut rt, "card-PLfolder1", "folder-back");
    assert_eq!(folder_of(&rt.state, "PLfolder1"), None);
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
        create_with(&mut s, "Bad", Some("LM"), Some(0)),
        Err(Error::InvalidPlaylist)
    );
    assert_eq!(s.folders.data, before);
    let id = create_with(&mut s, "Late", Some("PLfolder1"), Some(0)).unwrap();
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
        let id = create_with(&mut s, "Overnight", Some("PLfolder1"), None).unwrap();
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
