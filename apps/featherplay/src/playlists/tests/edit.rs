use super::*;

#[test]
fn rename_asks_again_for_a_new_name_and_stops_for_a_missing_playlist() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("playlist", true).unwrap();
    let mut row = browse::playlist(&s).unwrap().summary.clone();
    let service = s.transport.catalog.fixtures().unwrap();
    service.answer_playlist_head(Err(featherplay_ytm::ApiError::NotFound));
    sidebar_edit(&mut s, bare_playlist_id(&row.id.0), false);
    wait_editor(&mut s);
    let editor = editor::asked(&s).unwrap();
    assert_eq!(editor.action(&s), "Check details");
    assert!(editor.status(&s).unwrap().contains("yet"));
    row.owned = true;
    service.answer_playlist_head(Ok(row.clone()));
    dialog::submit(&mut s);
    wait_editor(&mut s);
    assert_eq!(service.reads("update_playlist"), 0);
    row.title = "Phone".into();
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
            dialog::submit(&mut s);
            assert_eq!(s.playlists.draft.text, "Laptop");
        } else {
            let editor = editor::asked(&s).unwrap();
            assert!(editor.disabled(&s));
            assert!(editor.status(&s).unwrap().contains("isn't in your library"));
        }
    }
    assert_eq!(service.reads("update_playlist"), 0);
}

#[test]
fn a_late_rename_question_leaves_the_next_draft_alone() {
    let mut s = crate::probe::start("playlist", true).unwrap();
    let mut row = browse::playlist(&s).unwrap().summary.clone();
    let source = s.source();
    let target = EditTarget {
        id: row.id.clone(),
        title: row.title.clone(),
    };
    row.title = "Phone".into();
    let service = s.transport.catalog.fixtures().unwrap();
    service.answer_playlist_head(Ok(row.clone()));
    let reply = s.hold_reply(|s| {
        dialog::check(
            s,
            source.clone(),
            target,
            dialog::Change::Undo("Laptop".into()),
        )
    });
    show(&mut s, source, Mode::Create(vec![]), "Still typing");
    reply(&mut s);
    assert_eq!(s.playlists.draft.text.trim(), "Still typing");
    assert_eq!(s.home.sidebar_playlist(&row.id.0), Some(("Phone", true)));
    assert!(s.said().unwrap().contains("Phone"));
}

#[test]
fn editing_text_never_widens_access() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("playlist", true).unwrap();
    let id = browse::playlist(&s).unwrap().summary.id.clone();
    let service = s.transport.catalog.fixtures().unwrap();
    let opened = s.hold_reply(|s| sidebar_edit(s, &id.0, false));
    dialog::submit(&mut s);
    assert_eq!(service.reads("update_playlist"), 0);
    let mut rt = crate::browse::tests::still(s, (480., 640.));
    rt.update(move |s, _| opened(s));
    rt.frame(0.);
    let original = TextEdit::new(rt.state.playlists.draft.text.clone());
    crate::probe::press(&mut rt, rune::Key::Text("Replacement".into()));
    assert_eq!(rt.state.playlists.draft.text, "Replacement");
    rt.update(|s, _| s.playlists.draft = original);
    rt.frame(0.);
    assert!(rt.find("playlist-description").is_some());
    assert!(rt.find("playlist-privacy-0").is_none());
    assert!(rt.find_by_role("button", "Save").unwrap().disabled);
    rt.click("playlist-description");
    for key in [
        rune::Key::Text("First".into()),
        rune::Key::Enter,
        rune::Key::Text("Last".into()),
    ] {
        crate::probe::press(&mut rt, key);
    }
    assert_eq!(rt.state.playlists.description.text, "First\nLast");
    check_long_description(&mut rt);
    rt.pointer_down(4., 4.);
    rt.pointer_up(4., 4.);
    rt.frame(0.);
    assert!(
        sheet::asked(&rt.state),
        "a press outside lost the description"
    );
    for case in ["retry", "stale", "partial", "double", "account"] {
        let s = &mut rt.state;
        let mut row = browse::playlist(s).unwrap().summary.clone();
        row.owned = true;
        if case == "retry" {
            service.answer_playlist_head(Err(featherplay_ytm::ApiError::Network("offline".into())));
        } else if case == "stale" {
            row.title = "Changed elsewhere".into();
            service.answer_playlist_head(Ok(row.clone()));
        }
        if case == "partial" {
            s.playlists.draft = rune::TextEdit::new("After");
            *service.refuse_next_description.lock().unwrap() = true;
        }
        let count = service.reads("update_playlist");
        let check = s.hold_reply(dialog::submit);
        dialog::submit(s);
        if case == "account" {
            s.event(UiEvent::Account { signed_in: true });
        }
        check(s);
        match case {
            "retry" => {
                service.answer_playlist_head(Ok(row));
                let retry = s.hold_reply(dialog::submit);
                retry(s);
            }
            "stale" => {
                assert_eq!(s.playlists.draft.text, "Changed elsewhere");
                dialog::submit(s);
            }
            "partial" => {
                editor::wait_editor(s);
                assert_eq!(service.reads("update_playlist"), count + 1);
                let editor = editor::asked(s).unwrap();
                assert_eq!(
                    editor.status(s).as_deref(),
                    Some("Name saved. Description not saved.")
                );
                let retry = s.hold_reply(dialog::submit);
                retry(s);
                assert_eq!(s.playlists.description.text, "First\nLast");
                assert_eq!(service.reads("update_playlist"), count + 1);
                continue;
            }
            "double" => {
                crate::probe::wait(s, |s| Ok(!dialog_open(s))).unwrap();
                assert_eq!(service.reads("update_playlist"), count + 1);
                sidebar_edit(s, &id.0, false);
                editor::wait_editor(s);
                assert_eq!(s.playlists.description.text, "First\nLast");
                s.playlists.description = rune::TextEdit::new("Private draft");
                continue;
            }
            _ => {}
        }
        assert_eq!(service.reads("update_playlist"), count, "{case}");
    }
}

fn check_long_description(rt: &mut rune::Runtime<State>) {
    rt.ime(rune::Ime::Commit(
        "More words on a fresh line.\n".repeat(90),
    ));
    rt.frame(0.);
    let field = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("playlist-description"))
        .unwrap();
    assert!(
        field.rect[3] > field.visible[3] && field.visible[3] <= 90.,
        "long text must scroll inside the field"
    );
    assert!(
        field.rect[1] < field.visible[1],
        "the caret should follow the last line"
    );
    rt.update(|s, _| s.playlists.description = TextEdit::new("First\nLast"));
    rt.frame(0.);
}
