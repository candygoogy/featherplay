use super::*;

#[test]
fn offline_comment_retry_wakes_the_account_and_reloads_when_connected() {
    use featherplay_controller::controller::Action;
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-comments", true).unwrap();
    let online = s.transport.catalog.source();
    let mut rt = crate::probe::reduced(s, (840., 720.));
    let mut actions = rt.state.transport.capture_actions();
    rt.update(|s, _| {
        s.transport.catalog.set(Source::Unreachable);
        s.event(UiEvent::Unreachable);
    });
    rt.step_headless(0.1);
    assert!(matches!(&*rt.state.source(), Source::Unreachable));
    assert!(rt.presented("comments-retry").is_some());
    let mut reconnects = || {
        std::iter::from_fn(|| actions.try_recv().ok())
            .filter(|a| matches!(a, Action::Reconnect))
            .count()
    };
    assert_eq!(reconnects(), 0, "sync must not reconnect");
    rt.click("comments-retry");
    rt.frame(0.);
    assert_eq!(reconnects(), 1);
    rt.update(move |s, _| {
        s.transport.catalog.set(online);
        s.event(UiEvent::Account { signed_in: true });
    });
    assert!(visible(&rt.state), "reconnecting closed the discussion");
    let end = Instant::now() + Duration::from_secs(3);
    loop {
        rt.frame(0.01);
        if ready(&rt.state) && rt.presented("comments-retry").is_none() {
            break;
        }
        assert!(
            Instant::now() < end,
            "comments did not return after reconnect"
        );
        std::thread::park_timeout(Duration::from_millis(5));
    }
    assert!(rt.presented("comment-menu-0").is_some());
    assert_eq!(reconnects(), 0);
}

#[test]
fn a_slow_read_reserves_the_editor_without_exposing_controls_or_moving_them() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-comments", true).unwrap();
    s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    let mut rt = crate::probe::mount(s, (480., 760.));
    crate::probe::ceilings::settle(&mut rt);
    let keys = [
        "comments-top",
        "comments-new",
        "comments-refresh",
        "comment-add",
    ];
    let places = |rt: &rune::Runtime<State>| keys.map(|key| rt.presented(key).unwrap().0);
    let ready = places(&rt);
    rt.state
        .post()
        .send(|s| compose::moment(s, "loading").unwrap());
    for _ in 0..8 {
        rt.frame(1. / 60.);
        assert!(
            rt.presented("comments-loading")
                .is_none_or(|(_, ink)| ink == 0.)
        );
    }
    crate::probe::ceilings::settle(&mut rt);
    assert_eq!(rt.presented("comments-loading").unwrap().1, 1.);
    assert_eq!(places(&rt), ready);
    assert!(
        !rt.accessibility_tree()
            .nodes
            .iter()
            .any(|(_, node)| { node.author_id().is_some_and(|id| keys.contains(&id)) })
    );
    rt.state
        .post()
        .send(|s| compose::moment(s, "ready").unwrap());
    let end = Instant::now() + Duration::from_secs(3);
    while !super::ready(&rt.state) || rt.presented("comments-loading").is_some() {
        assert!(
            Instant::now() < end,
            "fixture did not replace the loading rows"
        );
        rt.frame(1. / 60.);
    }
    crate::probe::ceilings::settle(&mut rt);
    assert_eq!(places(&rt), ready);
}

#[test]
fn more_uses_the_popup_and_returns_to_the_named_author() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-comments", true).unwrap();
    let mut rt = crate::probe::reduced(s, (480., 760.));
    let tree = rt.accessibility_tree();
    for (key, name) in [
        ("comment-Like-0", "Like comment · @river"),
        ("comment-menu-1", "More · @noor"),
    ] {
        let (_, button) = tree
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some(key))
            .unwrap();
        assert_eq!(button.label(), Some(name));
    }
    rt.update(|_, tx| tx.focus("comment-menu-0", true));
    rt.step_headless(0.15);
    assert!(rt.presented("comment-menu-0").unwrap().1 > 0.99);
    for (key, focus) in [
        (rune::Key::Enter, "copy-comment"),
        (rune::Key::Down, "copy-comment-link"),
        (rune::Key::Escape, "comment-menu-0"),
    ] {
        crate::probe::press(&mut rt, key);
        assert_eq!(rt.presented_focus_key(), Some(focus));
    }

    rt.set_system_reduced_motion(false);
    rt.update(|s, _| {
        s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
        compose::moment(s, "own").unwrap();
    });
    rt.step_headless(0.3);
    rt.click("comment-menu-0");
    rt.step_headless(0.3);
    rt.click("comment-delete-0");
    rt.frame(1. / 120.);
    let tree = rt.accessibility_tree();
    let offers = |key| tree.nodes.iter().any(|(_, n)| n.author_id() == Some(key));
    assert!(offers("comment-keep") && offers("comment-delete-confirm"));
    assert!(!offers("comment-delete-0") && !offers("copy-comment"));
}

#[test]
fn comment_actions_share_the_text_edge_and_leave_room_for_their_rings() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-comments", true).unwrap();
    let rt = crate::probe::reduced(s, (480., 940.));
    let edge = rt.presented("comment-add").unwrap().0[0];
    let elements = rt.elements();
    for key in ["comment-Like-3", "comment-Like-0"] {
        let thumb = elements
            .iter()
            .find(|e| e.path.contains(key) && e.rect[2] == 18.)
            .unwrap();
        assert_eq!(thumb.rect[0], edge, "{key}");
        let [x, _, w, _] = rt.presented(key).unwrap().0;
        let count = elements
            .iter()
            .find(|e| e.path.contains(key) && e.text.is_some())
            .unwrap()
            .rect;
        assert!(x + w - count[0] - count[2] >= 7.);
    }
    let [x, y, w, h] = rt.presented("comment-reply-0").unwrap().0;
    let toggle = rt.presented("comment-replies-0").unwrap().0;
    assert_eq!([y, h], [toggle[1], toggle[3]]);
    assert!(toggle[0] - x - w >= 6.);
    let label = elements
        .iter()
        .find(|e| e.text.as_deref() == Some("1 reply"))
        .unwrap();
    assert_eq!(
        label.rect[0] - toggle[0],
        crate::ui::tokens::space::ROW_REACH
    );
}

#[test]
fn expanding_replies_keeps_focus_in_the_discussion() {
    use rune::Key;
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-comments", true).unwrap();
    let mut rt = crate::probe::reduced(s, (840., 760.));
    rt.update(|_, tx| tx.focus("comment-replies-0", true));
    rt.step_headless(0.1);
    assert_eq!(rt.presented_focus_key(), Some("comment-replies-0"));
    crate::probe::press(&mut rt, Key::Enter);
    let end = Instant::now() + Duration::from_secs(3);
    while rt.state.queue.comments.pending.is_some() {
        assert!(Instant::now() < end, "the offline reply did not arrive");
        std::thread::park_timeout(Duration::from_millis(5));
        rt.frame(0.005);
    }
    rt.step_headless(0.1);
    assert!(
        rt.state
            .queue
            .comments
            .thread
            .as_ref()
            .unwrap()
            .row("reply")
            .is_some()
    );
    assert_eq!(rt.presented_focus_key(), Some("comment-replies-0"));
    crate::probe::press(&mut rt, Key::Tab);
    assert_eq!(rt.presented_focus_key(), Some("comment-menu-5"));
}

#[test]
fn a_reply_makes_room_and_gives_it_back_from_the_current_frame() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-comments", true).unwrap();
    s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    // At 320 px the short Portuguese caption fits beside Reply, the long one wraps.
    s.settings.language = "pt-BR".into();
    crate::i18n::Language::new(&s.settings);
    compose::moment(&mut s, "own").unwrap();
    let ready = s.hold_reply(|s| request(s, Read::Replies("one".into())));
    ready(&mut s);
    let mut rt = crate::probe::mount(s, (320., 760.));
    let next = |rt: &rune::Runtime<State>| rt.presented("comment-menu-1").unwrap().0[1];
    crate::probe::ceilings::settle(&mut rt);
    let open = next(&rt);
    let button = |rt: &rune::Runtime<State>| {
        let [x, y, ..] = rt.presented("comment-replies-0").unwrap().0;
        [x, y]
    };
    let origin = button(&rt);
    rt.click("comment-replies-0");
    crate::probe::ceilings::settle(&mut rt);
    assert_eq!(button(&rt), origin);
    let shut = next(&rt);
    assert!(open > shut + 50.);
    for frames in [3, 6, 9] {
        rt.click("comment-replies-0");
        for _ in 0..frames {
            rt.frame(1. / 120.);
        }
        let partway = next(&rt);
        assert!(
            partway > shut && partway < open,
            "{shut} -> {partway} -> {open}"
        );
        rt.click("comment-replies-0");
        rt.frame(1. / 120.);
        assert!((next(&rt) - partway).abs() < (open - shut) / 3.);
        crate::probe::ceilings::settle(&mut rt);
        assert!((next(&rt) - shut).abs() < 1.);
    }
}

#[test]
fn turning_back_during_a_read_rejects_even_a_result_already_posted() {
    let mut s = crate::probe::start("still-comments", true).unwrap();
    for (open, back) in [
        (Read::Sort(true), Read::Sort(false)),
        (Read::Replies("one".into()), Read::Replies("one".into())),
    ] {
        let late = s.hold_reply(|s| request(s, open));
        request(&mut s, back);
        assert!(s.queue.comments.pending.is_none());
        let newest = s.hold_reply(|s| request(s, Read::Sort(true)));
        late(&mut s);
        let d = &s.queue.comments;
        let t = d.thread.as_ref().unwrap();
        assert!(d.pending.is_some() && matches!(t.reading, Some(Read::Sort(true))));
        assert!(!t.page.as_ref().unwrap().newest && t.expanded.is_empty());
        newest(&mut s);
        assert!(
            s.queue
                .comments
                .thread
                .as_ref()
                .unwrap()
                .page
                .as_ref()
                .unwrap()
                .newest
        );
        let top = s.hold_reply(|s| request(s, Read::Sort(false)));
        top(&mut s);
    }
}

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
fn refresh_replaces_expanded_replies_and_their_cursor_but_keeps_a_new_post() {
    let mut s = crate::probe::start("still-comments", true).unwrap();
    let t = s.queue.comments.thread.as_mut().unwrap();
    let mut fresh = t.page.clone().unwrap();
    let parent = fresh.rows[0].id.clone();
    let replies = Read::Replies(parent.clone());
    let reply = |id: &str| Comment {
        id: id.into(),
        parent: Some(parent.clone()),
        ..Default::default()
    };
    let old = Page {
        actor: fresh.actor.clone(),
        rows: vec![reply("old")],
        ..Default::default()
    };
    t.accept(&replies, t.cursor(&replies).unwrap(), old)
        .unwrap();
    assert!(t.expanded.contains(&parent) && t.cursor(&replies).is_none());
    fresh.rows[0].more = Some(Cursor::fixture(73));
    t.accept(&Read::Refresh, None, fresh.clone()).unwrap();
    assert!(t.row("old").is_none(), "a deleted reply survived Refresh");
    assert!(t.cursor(&replies).unwrap() == fresh.rows[0].more);
    assert!(t.insert_created(reply("caught-up")));
    let next = Page {
        actor: fresh.actor.clone(),
        rows: vec![reply("caught-up")],
        ..Default::default()
    };
    t.accept(&replies, t.cursor(&replies).unwrap(), next)
        .unwrap();
    t.accept(&Read::Refresh, None, fresh.clone()).unwrap();
    assert!(
        t.row("caught-up").is_none(),
        "continued reply stayed pinned"
    );
    assert!(t.insert_created(reply("mine")));
    fresh.rows[0].more = None;
    t.accept(&Read::Refresh, None, fresh.clone()).unwrap();
    assert!(t.row("mine").is_some() && t.cursor(&replies).is_none());
    let mut echoed = fresh.clone();
    echoed.rows.push(Comment {
        text: "from the server".into(),
        ..reply("mine")
    });
    t.accept(&Read::Refresh, None, echoed).unwrap();
    assert_eq!(t.row("mine").unwrap().text, "from the server");
    t.accept(&Read::Refresh, None, fresh).unwrap();
    assert!(t.row("mine").is_none());
}

#[test]
fn a_refresh_can_load_the_same_replies_and_next_page_again() {
    let mut s = crate::probe::start("still-comments", true).unwrap();
    let t = s.queue.comments.thread.as_mut().unwrap();
    let first = t.page.clone().unwrap();
    let reply = Read::Replies(first.rows[0].id.clone());
    for (read, id) in [(&reply, "a reply"), (&Read::Next, "a comment")] {
        let page = Page {
            actor: first.actor.clone(),
            rows: vec![Comment {
                id: id.into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        t.accept(read, t.cursor(read).unwrap(), page).unwrap();
    }
    t.accept(&Read::First, None, first).unwrap();
    assert!(t.cursor(&reply).is_some(), "missing reply button");
    assert!(t.cursor(&Read::Next).is_some(), "missing Load more");
}

#[test]
fn an_unsuccessful_page_does_not_spend_its_retry() {
    let mut s = crate::probe::start("still-comments", true).unwrap();
    let t = s.queue.comments.thread.as_mut().unwrap();
    let next = Read::Next;
    let at = t.cursor(&next).unwrap();
    let duplicate = t.page.clone().unwrap();
    assert!(t.accept(&next, at, duplicate).is_err());
    let valid = Page {
        actor: t.page.as_ref().unwrap().actor.clone(),
        rows: vec![Comment {
            id: "another".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    t.accept(&next, t.cursor(&next).unwrap(), valid).unwrap();
    assert!(t.row("another").is_some());
}

#[test]
fn retry_after_a_page_was_hidden_requests_the_thread_again() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-comments", true).unwrap();
    let t = s.queue.comments.thread.as_mut().unwrap();
    t.page = None;
    t.failed = Some((Read::Next, Failure::Unverified));
    let mut rt = crate::probe::reduced(s, (840., 720.));
    assert!(rt.presented("comments-retry").is_some());
    rt.click("comments-retry");
    rt.frame(0.);
    let t = rt.state.queue.comments.thread.as_ref().unwrap();
    assert!(matches!(t.reading, Some(Read::First)) || t.page.is_some());
}

#[test]
fn earlier_comments_keep_the_selected_sort_and_count() {
    let mut s = crate::probe::start("still-comments", true).unwrap();
    let t = s.queue.comments.thread.as_mut().unwrap();
    let first = t.page.clone().unwrap();
    let count = first.count.clone();
    let newest = Read::Sort(true);
    t.accept(&newest, t.cursor(&newest).unwrap(), first)
        .unwrap();
    let page = Page {
        actor: t.page.as_ref().unwrap().actor.clone(),
        rows: (0..500)
            .map(|id| Comment {
                id: id.to_string(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    t.accept(&Read::Next, t.cursor(&Read::Next).unwrap(), page)
        .unwrap();
    assert!(
        t.page
            .as_ref()
            .unwrap()
            .forms
            .allows(featherplay_ytm::comments::Action::Post)
    );
    let earlier = Page {
        actor: t.page.as_ref().unwrap().actor.clone(),
        rows: vec![Comment {
            id: "earlier".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    t.accept(&Read::Earlier, t.cursor(&Read::Earlier).unwrap(), earlier)
        .unwrap();
    let page = t.page.as_ref().unwrap();
    assert!(page.newest);
    assert_eq!(page.count, count);
    assert!(t.cursor(&Read::Sort(false)).is_some());
    assert!(page.forms.allows(featherplay_ytm::comments::Action::Post));
    let mut closed = page.clone();
    closed.has_header = true;
    closed.sorts = [None, None];
    closed.forms = Default::default();
    t.accept(&Read::Refresh, None, closed).unwrap();
    assert!(
        !t.page
            .as_ref()
            .unwrap()
            .forms
            .allows(featherplay_ytm::comments::Action::Post)
    );
}

#[test]
fn the_comment_sort_choices_take_the_arrow_keys() {
    use rune::Key;
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-comments", true).unwrap();
    let mut rt = crate::probe::reduced(s, (480., 600.));
    rt.update(|_, tx| tx.focus("comments-top", true));
    rt.step_headless(0.1);
    assert_eq!(rt.presented_focus_key(), Some("comments-top"));
    crate::probe::press(&mut rt, Key::Right);
    rt.step_headless(0.1);
    assert_eq!(rt.presented_focus_key(), Some("comments-new"));
    let t = rt.state.queue.comments.thread.as_ref().unwrap();
    assert!(
        matches!(t.reading, Some(Read::Sort(true))) || t.page.as_ref().is_some_and(|p| p.newest),
        "Newest was not requested"
    );
}

#[test]
fn the_chosen_comment_order_shows_before_the_comments_arrive() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-comments", true).unwrap();
    let mut rt = crate::probe::reduced(s, (480., 600.));
    let mut reply = None;
    rt.update(|s, _| reply = Some(s.hold_reply(|s| request(s, Read::Sort(true)))));
    rt.frame(0.);
    let tree = rt.accessibility_tree();
    let checked = |key| {
        let mut nodes = tree.nodes.iter();
        let (_, node) = nodes.find(|(_, n)| n.author_id() == Some(key)).unwrap();
        format!("{:?}", node.toggled())
    };
    assert_eq!(checked("comments-new"), "Some(True)");
    assert_eq!(checked("comments-top"), "Some(False)");
}

#[test]
fn a_full_window_keeps_the_new_post_and_the_parent_of_a_new_reply() {
    let mut s = crate::probe::start("still-comments", true).unwrap();
    let t = s.queue.comments.thread.as_mut().unwrap();
    let rows = &mut t.page.as_mut().unwrap().rows;
    rows.extend((rows.len()..500).map(|i| Comment {
        id: i.to_string(),
        ..Default::default()
    }));
    assert!(t.insert_created(Comment {
        id: "reply-at-end".into(),
        parent: Some("499".into()),
        ..Default::default()
    }));
    assert!(t.insert_created(Comment {
        id: "post".into(),
        ..Default::default()
    }));
    assert!(t.expanded.contains("499") && t.row("499").is_some());
    assert!(t.row("reply-at-end").is_some());
    let rows = &t.page.as_ref().unwrap().rows;
    assert_eq!(rows[0].id, "post");
    assert_eq!(rows.len(), 500);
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
    assert!(
        t.cursor(&Read::Next).is_some(),
        "cannot return to the next page"
    );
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
fn no_channel_keeps_the_thread_without_public_actions() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-comments-no-channel", true).unwrap();
    let rt = crate::probe::reduced(s, (1100., 760.));
    assert!(rt.presented("comment-create-channel").is_some());
    assert!(rt.presented("comment-replies-0").is_some());
    for key in [
        "comment-add",
        "comment-reply-0",
        "comment-Like-0",
        "comment-Dislike-0",
    ] {
        assert!(rt.presented(key).is_none(), "{key}");
    }
}

#[test]
fn portuguese_selection_is_in_view_at_the_narrowest_zoom() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-comments", true).unwrap();
    s.settings.language = "pt-BR".into();
    crate::i18n::Language::new(&s.settings);
    let mut rt = crate::shell::app(s).headless_runtime((320., 400.), rune::Env::new(true, 1.5));
    rt.frame(0.);
    let [x, _, width, _] = rt.presented("queue-tabs").unwrap().0;
    let [left, _, w, _] = rt.presented("queue-tab-comments").unwrap().0;
    assert!(
        left >= x - 1. && left + w <= x + width + 1.,
        "tab {left}+{w}, group {x}+{width}"
    );
}

#[test]
fn a_deleted_last_reply_can_leave_a_stale_count_and_an_empty_branch() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-comments", true).unwrap();
    let t = s.queue.comments.thread.as_mut().unwrap();
    let first = t.page.as_ref().unwrap();
    let id = first.rows[0].id.clone();
    let read = Read::Replies(id.clone());
    let empty = Page {
        actor: first.actor.clone(),
        ..Default::default()
    };
    let cursor = t.cursor(&read).unwrap();
    assert!(
        t.accept(&Read::Next, t.cursor(&Read::Next).unwrap(), empty.clone())
            .is_err()
    );
    let looped = Page {
        more: cursor.clone(),
        ..empty.clone()
    };
    assert!(t.accept(&read, cursor.clone(), looped).is_err());
    // A later empty page must not hide an earlier reply.
    let mut known = Thread::new(t.target.clone(), t.source.clone());
    known.page = t.page.clone();
    known.page.as_mut().unwrap().rows[1].parent = Some(id.clone());
    known.accept(&read, cursor.clone(), empty.clone()).unwrap();
    assert!(known.cursor(&read).is_none());
    assert!(known.expanded.contains(&id));
    assert_eq!(known.page.unwrap().rows[1].parent.as_ref(), Some(&id));

    t.accept(&read, cursor, empty).unwrap();
    assert!(t.cursor(&read).is_none());
    assert!(t.row(&id).unwrap().replies.is_empty());
    let rt = crate::probe::reduced(s, (840., 760.));
    assert!(rt.presented("comment-menu-0").is_some());
    assert!(rt.presented("comment-replies-0").is_none());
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
