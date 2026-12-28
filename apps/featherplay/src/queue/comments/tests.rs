use super::*;

#[test]
fn lazy_read_is_unique_and_a_closed_tab_or_changed_account_rejects_late_answers() {
    let mut s = crate::probe::start("still-queue", true).unwrap();
    sync(&mut s);
    assert!(s.queue.comments.thread.is_none());
    let first = s.hold_reply(preview);
    let id = s.queue.comments.pending.as_ref().unwrap().0.id();
    sync(&mut s);
    assert_eq!(id, s.queue.comments.pending.as_ref().unwrap().0.id());
    super::super::select(&mut s, Tab::UpNext);
    first(&mut s);
    assert!(!ready(&s));
    let stale = s.hold_reply(preview);
    account(&mut s, &UiEvent::Account { signed_in: false });
    account(&mut s, &UiEvent::Account { signed_in: true });
    stale(&mut s);
    assert!(!ready(&s));
    let ok = s.hold_reply(sync);
    ok(&mut s);
    assert!(ready(&s));
    let late = s.hold_reply(|s| request(s, Read::Sort(true)));
    let player = s.player.as_mut().unwrap();
    player.current = Some(player.upcoming[0].clone());
    sync(&mut s);
    late(&mut s);
    assert!(!ready(&s));
}

#[test]
fn paging_moves_a_bounded_window_and_can_recover_its_first_page() {
    let s = crate::probe::start("still-queue", true).unwrap();
    let mut t = Thread::new(target(&s).unwrap(), s.source());
    let page = |a: usize, b: usize| Page {
        rows: (a..b)
            .map(|id| Comment {
                id: id.to_string(),
                ..Default::default()
            })
            .collect(),
        more: Some(Cursor::fixture((b / 100) as u8)),
        ..Default::default()
    };
    t.accept(&Read::First, None, page(0, 100)).unwrap();
    for n in 1..=5 {
        t.accept(
            &Read::Next,
            t.cursor(&Read::Next).unwrap(),
            page(n * 100, n * 100 + 100),
        )
        .unwrap();
        assert!(t.page.as_ref().unwrap().rows.len() <= 500);
    }
    assert!(t.row("500").is_some());
    assert_eq!(t.previous.len(), 1);
    t.accept(
        &Read::Earlier,
        t.cursor(&Read::Earlier).unwrap(),
        page(0, 100),
    )
    .unwrap();
    assert!(t.row("0").is_some());
    assert!(t.previous.is_empty());
}

#[test]
fn comments_stay_reachable_with_or_without_lyrics() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for lyrics in [true, false] {
        let mut s = crate::probe::start("still-comments", true).unwrap();
        s.settings.lyrics = lyrics;
        let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), rune::Env::new(true, 1.));
        rt.frame(0.);
        for key in [
            "queue-tab-comments",
            "queue-tab-related",
            "queue-tab-up-next",
            "comments-pane",
            "comments-top",
            "comment-replies-0",
        ] {
            assert!(rt.presented(key).is_some(), "{key}");
        }
        assert_eq!(rt.presented("queue-tab-lyrics").is_some(), lyrics);
    }
}

#[test]
fn older_replies_are_appended_only_once_and_a_loop_ends() {
    let s = crate::probe::start("still-queue", true).unwrap();
    let mut t = Thread::new(target(&s).unwrap(), s.source());
    let parent = Comment {
        id: "root".into(),
        more: Some(Cursor::fixture(8)),
        ..Default::default()
    };
    let child = Comment {
        id: "child".into(),
        parent: Some("root".into()),
        ..Default::default()
    };
    let reply = Read::Replies("root".into());
    t.accept(
        &Read::First,
        None,
        Page {
            rows: vec![parent],
            ..Default::default()
        },
    )
    .unwrap();
    let next = Page {
        rows: vec![child],
        more: Some(Cursor::fixture(8)),
        ..Default::default()
    };
    t.accept(&reply, t.cursor(&reply).unwrap(), next.clone())
        .unwrap();
    assert!(t.cursor(&reply).is_none());
    assert!(t.accept(&reply, Some(Cursor::fixture(8)), next).is_err());
    assert_eq!(t.page.as_ref().unwrap().rows.len(), 2);
}
