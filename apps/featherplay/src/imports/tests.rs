use std::path::Path;
use std::sync::Mutex;

use featherplay_controller::controller::Aside;
use featherplay_core::model::TrackId;
use rune::tooling::HeadlessScopeGuard;
use rune::{Env, Runtime};

use featherplay_ytm::PlaylistPrivacy;

use featherplay_controller::playlist_import::{Found, Offer, State as Answer};

use super::*;
use crate::playlists::copy::Book;

type Shared = Arc<Mutex<Book>>;

#[test]
fn a_zoomed_import_shows_the_whole_drop_instruction_in_portuguese() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-home", true).unwrap();
    featherplay_core::i18n::select("pt-BR");
    open(&mut s);
    let name = s.tr("Drop a file here");
    let mut rt = crate::probe::reduced(s, (320., 400.));
    rt.step_headless(0.1);
    let title = rt
        .elements()
        .into_iter()
        .find(|e| e.text.as_deref() == Some(&name))
        .unwrap();
    assert!(!title.text_cut, "{name} in {:?}", title.rect);
    let [_, y, _, h] = rt.presented("import-choose").unwrap().0;
    assert!(y + h <= rt.presented("player-bar").unwrap().0[1]);
}

#[test]
fn a_resumed_import_appears_in_both_playlist_lists() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, book) = library(
        mine(Book {
            loses: Some(2),
            ..Default::default()
        }),
        folder.path(),
    );
    rt.update(|s, tx| {
        crate::home::library(&mut s.home, &[], featherplay_store::LibraryList::Playlists);
        preview(s, "done", tx).unwrap();
    });
    rt.frame(0.1);
    makes(&mut rt);
    until(&mut rt, |s| s.imports.writes.is_none());
    assert!(rt.state.imports.wish().unwrap().pending());
    assert!(rt.state.home.sidebar_playlist("PLcopy1").is_some());
    // A cached list can still lack it when the person resumes the job.
    rt.update(|s, _| {
        crate::home::library(&mut s.home, &[], featherplay_store::LibraryList::Playlists);
        *s.playlists = Default::default();
        s.playlists.pretend = Some(book.clone());
    });
    press(&mut rt, "import-rest");
    until(&mut rt, |s| s.imports.writes.is_none());
    let wish = rt.state.imports.wish().unwrap();
    assert_eq!(book.lock().unwrap().writes, 2);
    assert!(wish.writing.as_ref().unwrap().measured.is_some());
    let id = &wish.playlist().unwrap().0;
    let rows = rt.state.home.destinations().unwrap();
    assert!(rt.state.home.sidebar_playlist(id).is_some());
    assert!(rows.complete && rows.rows.iter().any(|row| row.id.0 == *id));
    assert!(!crate::playlists::made(&rt.state, id));
    assert!(rt.find_by_role("button", "Undo").is_err());
    assert!(rt.find_by_role("button", "Delete…").is_err());
}

fn two_of_three(folder: &Path) -> (Runtime<State>, Shared) {
    let (mut rt, book) = library(mine(Book::default()), folder);
    rt.update(|s, tx| {
        preview(s, "done", tx).unwrap();
        let tracks = songs(s);
        let wish = s.imports.wish_mut().unwrap();
        wish.songs.truncate(3);
        for (item, track) in wish.songs.iter_mut().zip(tracks) {
            item.state = Answer::Sure(Offer::from(track));
        }
        wish.leave_out(2);
        changed(s);
    });
    rt.frame(0.1);
    makes(&mut rt);
    until(&mut rt, |s| stands(s) == Some(Stand::Written));
    (rt, book)
}

#[test]
fn a_late_count_preserves_the_resumed_import() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, book) = two_of_three(folder.path());
    rt.update(|s, _| {
        s.dismiss_notice();
        page::put_back(s, 2);
    });
    rt.frame(0.1);
    book.lock().unwrap().holds = true;
    press(&mut rt, "import-add");
    until(&mut rt, |_| book.lock().unwrap().made[0].2.len() == 3);
    book.lock().unwrap().check_failure = Some(ApiError::NotFound);
    book.lock().unwrap().held = false;
    until(&mut rt, |s| s.imports.writes.is_none());
    assert!(
        rt.state
            .transport
            .runtime
            .block_on(task::writes_done(Duration::from_secs(10)))
    );
    assert!(
        rt.state
            .said()
            .unwrap()
            .contains("The song count isn't available yet.")
    );
    let saved = Job::load_all(folder.path()).0;
    for wish in [rt.state.imports.wish().unwrap(), &saved[0].lists[0]] {
        assert_eq!(wish.playlist().map(|p| p.0.as_str()), Some("PLcopy1"));
        assert_eq!(wish.sent(), 3);
        assert!(!wish.deleted);
    }
}

#[test]
fn adding_to_an_import_does_not_reconfirm_removed_songs() {
    use crate::playlists::marks;
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, book) = two_of_three(folder.path());
    let wish = rt.state.imports.wish().unwrap();
    let list = wish.playlist().unwrap().clone();
    let old = wish.songs[0].track().unwrap().clone();
    assert_eq!(book.lock().unwrap().made[0].2.remove(0), old.id);
    rt.update(|s, _| {
        // A later visit with a fresh membership cache.
        *s.playlists = Default::default();
        s.playlists.pretend = Some(book.clone());
        marks::ask(s, &s.source(), std::slice::from_ref(&old));
        assert_eq!(marks::of(s, &list), None);
        page::put_back(s, 2);
    });
    rt.frame(0.1);
    press(&mut rt, "import-add");
    until(&mut rt, |s| s.imports.writes.is_none());
    assert!(!book.lock().unwrap().made[0].2.contains(&old.id));
    assert_eq!(book.lock().unwrap().made[0].2.len(), 2);
    let wish = rt.state.imports.wish().unwrap();
    assert!(wish.songs[0].added());
    let new = wish.songs[2].track().unwrap().clone();
    rt.update(|s, _| {
        marks::ask(s, &s.source(), &[new]);
        assert_eq!(marks::of(s, &list), Some(marks::Holds::All));
        marks::ask(s, &s.source(), &[old]);
        assert_eq!(marks::of(s, &list), None);
    });
}

#[test]
fn the_probe_reads_and_appends_only_to_the_requested_playlist() {
    use crate::playlists::copy::Service;
    use featherplay_controller::playlist_write::Account;
    use featherplay_core::model::PlaylistId;
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let book = Book {
        made: vec![
            (
                "Mix".into(),
                PlaylistPrivacy::Public,
                vec![TrackId("X".into())],
            ),
            (
                "Mix".into(),
                PlaylistPrivacy::Private,
                vec![TrackId("Y".into())],
            ),
        ],
        ..Default::default()
    };
    let (rt, book) = library(book, folder.path());
    let service = Service::new(&rt.state, &rt.state.source());
    rt.state.transport.runtime.block_on(async {
        let first = PlaylistId("PLcopy1".into());
        service
            .append(&first, &[TrackId("Z".into())])
            .await
            .unwrap();
        let listed = service.songs(&first).await.unwrap();
        assert_eq!(
            listed.0,
            [Some(TrackId("X".into())), Some(TrackId("Z".into()))]
        );
        assert_eq!(book.lock().unwrap().made[1].2, [TrackId("Y".into())]);
    });
}

/// The library, an account that writes down what it gets, and where imports are kept.
fn library(book: Book, folder: &Path) -> (Runtime<State>, Shared) {
    let mut s = crate::probe::start("library", true).unwrap();
    let book = Arc::new(Mutex::new(book));
    s.playlists.pretend = Some(book.clone());
    s.imports.folder = Some(folder.to_owned());
    s.imports.loaded = false;
    load(&mut s);
    let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), Env::new(true, 1.));
    rt.set_system_reduced_motion(true);
    rt.frame(0.1);
    (rt, book)
}

#[track_caller]
fn until(rt: &mut Runtime<State>, done: impl Fn(&State) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done(&rt.state) {
        assert!(Instant::now() < deadline, "it does not come");
        std::thread::park_timeout(Duration::from_millis(2));
        rt.frame(0.02);
    }
    rt.frame(0.1);
}

fn press(rt: &mut Runtime<State>, key: &str) {
    if key.starts_with("notice-") {
        // A button that took another's place waits for a new press.
        rt.frame(0.6);
    }
    rt.click(key);
    rt.frame(0.1);
}

/// Fills in the form for a new playlist as it stands.
fn makes(rt: &mut Runtime<State>) {
    press(rt, "import-create");
    rt.click("playlist-submit");
}

fn stands(s: &State) -> Option<Stand> {
    s.imports.shown().map(|(job, at)| stand(s, job, at))
}

fn songs(s: &State) -> Vec<featherplay_core::model::Track> {
    let fixtures = s.transport.catalog.fixtures();
    fixtures.expect("a real catalogue").radio().unwrap()
}

fn versions(s: &mut State, tx: &mut Tx) {
    use featherplay_controller::playlist_import::Doubt;
    preview(s, "done", tx).unwrap();
    let tracks = songs(s);
    let wish = s.imports.wish_mut().unwrap();
    for (at, n) in [(10, 1), (18, 2), (19, 5)] {
        wish.songs[at].song.seconds = None;
        let offers = tracks[..n].iter().cloned().map(|track| Offer {
            track,
            doubts: vec![Doubt::NoLength],
        });
        wish.songs[at].state = Answer::Check(offers.collect());
    }
    wish.songs[20].state = Answer::Missing;
    changed(s);
}

#[test]
fn first_matches_wait_for_search_and_undo_respects_later_answers() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, book) = library(Book::default(), folder.path());
    let searching = |s: &mut State| {
        let task = s.transport.runtime.spawn(std::future::pending::<()>());
        s.imports.run = Some(Run {
            job: 7,
            list: 0,
            number: 1,
            rests: None,
            away: false,
            task: task.abort_handle(),
        });
        changed(s);
    };
    rt.update(|s, tx| {
        preview(s, "first", tx).unwrap();
        let wish = s.imports.wish_mut().unwrap();
        wish.songs[9].state = Answer::Waits;
        wish.songs[8] = wish.songs[0].clone();
        searching(s);
        save_edit(s, 7, Unkept::All);
    });
    rt.frame(0.1);
    assert!(rt.presented("import-first-all").is_none());
    press(&mut rt, "import-tab-1");
    assert!(rt.presented("import-first-careful").is_none());
    rt.update(|s, _| stop(s));
    rt.settle_all();
    rt.frame(0.1);
    assert!(rt.presented("import-first-careful").is_some());
    let y = rt.presented("import-row-0").unwrap().0[1];
    rt.update(|_, tx| tx.focus("import-tab-2", true));
    rt.frame(0.1);
    crate::probe::press(&mut rt, rune::Key::Tab);
    rt.settle_all();
    assert_eq!(rt.presented_focus_key(), Some("import-first-careful"));
    crate::probe::press(&mut rt, rune::Key::Enter);
    rt.settle_all();
    rt.update(|s, tx| {
        assert_eq!(tx.focused(), Some("import-first-undo"));
        let wish = s.imports.wish().unwrap();
        assert_eq!(wish.counts().check, 2);
        assert_eq!(wish.counts().ready, 10);
        assert_eq!(s.imports.page.rows.len(), 9);
        assert!(wish.songs[1].track().is_none() && wish.songs[3].track().is_none());
    });
    assert_eq!(rt.presented("import-row-0").unwrap().0[1], y);
    let saved = |s: &State| {
        assert!(
            s.transport
                .runtime
                .block_on(task::writes_done(Duration::from_secs(10)))
        );
        Job::load_all(folder.path()).0.remove(0).lists.remove(0)
    };
    assert_eq!(saved(&rt.state).counts().ready, 10);
    rt.update(|s, _| searching(s));
    rt.frame(0.1);
    assert!(rt.presented("import-first-all").is_none());
    assert!(rt.presented("import-first-undo").is_some());
    rt.update(|s, _| {
        let mut track = songs(s)[0].clone();
        track.title = "New Maps".into();
        came(s, 1, Step::Found(9, Found::Doubtful(vec![track.into()])));
        assert_eq!(s.imports.wish().unwrap().counts().check, 3);
    });
    rt.frame(0.1);
    assert!(rt.presented("import-first-all").is_some());
    rt.update(|s, tx| {
        // Confirming even the same answer by hand makes it the person's own.
        page::choose(s, 0, page::Pick::One(0), tx);
        page::choose(s, 2, page::Pick::Out, tx);
    });
    rt.settle_all();
    rt.frame(0.1);
    press(&mut rt, "import-first-undo");
    assert_eq!(rt.presented_focus_key(), Some("import-first-careful"));
    let wish = saved(&rt.state);
    assert_eq!(wish.counts().check, 8);
    assert_eq!(wish.counts().ready, 4);
    assert!(matches!(wish.songs[2].state, Answer::LeftOut(_)));
    assert!(wish.songs[0].track().is_some() && wish.songs[8].track().is_none());
    assert!(book.lock().unwrap().made.is_empty());
}

#[test]
fn conflicting_lengths_explain_the_uncertain_match_before_the_missing_length() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, _) = library(Book::default(), folder.path());
    rt.update(|s, tx| preview(s, "uncertain", tx).unwrap());
    rt.frame(0.1);
    rt.settle_all();
    let text = rt.elements();
    let says = |row: &str, what: &str| {
        text.iter()
            .any(|e| e.path.contains(row) && e.text.as_deref() == Some(what))
    };
    let wish = rt.state.imports.wish().unwrap();
    assert_eq!(
        wish.first_matches().next(),
        Some(featherplay_controller::playlist_import::First::Other)
    );
    assert!(says("import-song-0/", "No exact match"));
    assert!(says("import-song-2/", "No length"));
    assert!(row::question(&rt.state, 0).starts_with("No exact match"));
}

#[test]
fn an_open_check_centres_the_length_beside_choose() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, _) = library(Book::default(), folder.path());
    rt.update(|s, tx| preview(s, "first", tx).unwrap());
    rt.frame(0.1);
    press(&mut rt, "import-tab-1");
    let track = &rt.state.imports.wish().unwrap().songs[0].offers()[0].track;
    let length = words::time(words::length(track).unwrap());
    for width in [1100., 1568., 480.] {
        rt.set_viewport((width, 760.), 1.);
        rt.settle_all();
        rt.frame(0.1);
        let text = rt.elements();
        let centre = |row: &str, what: &str| {
            let e = text
                .iter()
                .find(|e| e.path.contains(row) && e.text.as_deref() == Some(what))
                .unwrap();
            e.rect[1] + e.rect[3] / 2.
        };
        let asked = rt.presented("import-asked-0").unwrap().0;
        let why = centre("import-asked-0/", "No length") - (asked[1] + asked[3] / 2.);
        let by = centre("import-pick-0-0/", &length) - centre("import-pick-0-0/", "Choose");
        assert!(
            why.abs() <= 1. && by.abs() <= 1.,
            "at {width}, reason off by {why}, length by {by}"
        );
    }
}

#[test]
fn five_thousand_checks_take_one_playlist_edit() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, _) = library(Book::default(), folder.path());
    rt.update(|s, tx| {
        // Otherwise learning the owner also writes a new base and rotates the journal.
        s.imports.whose = Some("mine".into());
        preview(s, "first", tx).unwrap();
        let wish = s.imports.wish_mut().unwrap();
        wish.songs = vec![wish.songs[0].clone(); 5000];
        save_edit(s, 7, Unkept::All);
        changed(s);
    });
    rt.frame(0.1);
    assert!(rt.presented("import-first-all").is_none());
    press(&mut rt, "import-first-careful");
    assert_eq!(rt.state.imports.wish().unwrap().counts().ready, 5000);
    assert!(
        rt.state
            .transport
            .runtime
            .block_on(task::writes_done(Duration::from_secs(30)))
    );
    let file = std::fs::read_to_string(folder.path().join("imports/7.1.more")).unwrap();
    assert_eq!(file.lines().count(), 1);
    assert_eq!(
        Job::load_all(folder.path()).0[0].lists[0].counts().ready,
        5000
    );
}

#[test]
fn choosing_all_is_reversible_until_create_is_opened() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, _) = library(Book::default(), folder.path());
    rt.set_viewport((480., 840.), 1.);
    rt.update(|s, tx| preview(s, "first", tx).unwrap());
    rt.frame(0.1);
    let y = rt.presented("import-row-0").unwrap().0[1];
    press(&mut rt, "import-first-all");
    assert_eq!(rt.state.imports.wish().unwrap().counts().ready, 13);
    assert_eq!(rt.presented("import-row-0").unwrap().0[1], y);
    press(&mut rt, "import-first-undo");
    assert_eq!(rt.state.imports.wish().unwrap().counts().check, 10);
    press(&mut rt, "import-first-careful");
    assert!(rt.presented("import-first-careful").is_none());
    press(&mut rt, "import-create");
    assert_eq!(rt.state.imports.page.undo.places().len(), 0);
}

#[test]
fn opening_a_song_near_the_bar_shows_its_matches() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    for (at, keyboard) in [(10, false), (18, true), (19, false), (20, true)] {
        let (mut rt, _) = library(Book::default(), folder.path());
        if at == 19 {
            rt.set_viewport((1100., 500.), 1.);
        }
        if at == 20 {
            rt.set_viewport((620., 760.), 1.);
            rt.set_system_reduced_motion(false);
        }
        rt.update(versions);
        rt.frame(0.1);
        let key = page::key_of(at);
        rt.update(move |_, tx| tx.scroll_into_view(format!("import-row-{at}")));
        rt.settle_all();
        if keyboard {
            rt.update(move |_, tx| tx.focus(&key, true));
            rt.frame(0.1);
            crate::probe::press(&mut rt, rune::Key::Enter);
        } else {
            press(&mut rt, &key);
        }
        rt.settle_all();
        assert_eq!(rt.state.imports.page.open(), Some(at));
        let top = rt.presented(&page::key_of(at)).unwrap().0[1];
        let [_, y, _, h] = rt.presented("import-tab-0").unwrap().0;
        assert!(
            top >= y + h - 1.,
            "row {at} starts at {top}, tabs end at {}",
            y + h
        );
        if at == 19 {
            assert!(
                top < y + h + 24.,
                "tall card starts at {top}, tabs end at {}",
                y + h
            );
        } else {
            let [_, y, _, h] = rt.presented("import-out").unwrap().0;
            let bar = rt.presented("player-bar").unwrap().0[1];
            assert!(y + h <= bar, "row {at} ends at {}, bar at {bar}", y + h);
        }
    }
}

#[test]
fn only_several_matches_can_be_called_several_versions() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, _) = library(Book::default(), folder.path());
    rt.update(versions);
    let one = row::question(&rt.state, 10);
    assert!(
        one.ends_with("Is it this one?") && !one.contains("more than one"),
        "{one}"
    );
    let two = row::question(&rt.state, 18);
    assert!(
        two.contains("more than one version fits") && two.ends_with("Which one is it?"),
        "{two}"
    );
}

#[test]
fn a_short_search_has_no_time_estimate() {
    assert_eq!(words::minutes_left(4), "");
    assert_eq!(words::minutes(24), 0);
    assert_eq!(words::minutes_left(25), "About a minute left");
}

#[test]
fn renaming_a_playlist_and_undoing_it_keep_the_import_in_step() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, book) = library(mine(Book::default()), folder.path());
    rt.update(|s, tx| preview(s, "done", tx).unwrap());
    rt.frame(0.1);
    makes(&mut rt);
    until(&mut rt, |s| stands(s) == Some(Stand::Written));
    rt.update(|s, _| s.navigate(Page::Library));
    rt.settle_all();
    let (x, y) = rt.find("sidebar-row-0-playlist:PLcopy1").unwrap();
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.1);
    press(&mut rt, "sidebar-rename");
    until(&mut rt, |s| !crate::playlists::editing(s, "PLcopy1"));
    rt.frame(0.);
    // A rename can precede the lookup of the current account.
    rt.update(|s, _| s.imports.whose = None);
    rt.key(rune::Key::Text("After hours".into()).into());
    rt.frame(0.1);
    press(&mut rt, "playlist-submit");
    for (undo, name) in [(false, "After hours"), (true, "Night drives")] {
        if undo {
            press(&mut rt, "notice-act");
        }
        until(&mut rt, |s| {
            s.home.sidebar_playlist("PLcopy1") == Some((name, true))
        });
        assert!(
            rt.state
                .transport
                .runtime
                .block_on(task::writes_done(Duration::from_secs(10)))
        );
        assert_eq!(Job::load_all(folder.path()).0[0].lists[0].name, name);
        assert_eq!(rt.state.imports.jobs[0].lists[0].name, name);
    }

    rt.update(|s, _| {
        let id = featherplay_core::model::PlaylistId("VLPLcopy1".into());
        renamed(s, &id, "Wrong account", "other");
        assert_eq!(s.imports.jobs[0].lists[0].name, "Night drives");
        s.imports.jobs[0].owner = None;
        renamed(s, &id, "After hours", "me");
        assert_eq!(s.imports.jobs[0].lists[0].name, "After hours");
    });
    assert!(
        rt.state
            .transport
            .runtime
            .block_on(task::writes_done(Duration::from_secs(10)))
    );
    drop(rt);
    let made = book.lock().unwrap().made.clone();
    let (mut rt, _) = library(
        mine(Book {
            made,
            ..Book::default()
        }),
        folder.path(),
    );
    until(&mut rt, |s| s.imports.whose.is_some());
    press(&mut rt, "library-import-7");
    rt.update(|s, tx| page::choose(s, 2, page::Pick::One(0), tx));
    rt.frame(0.3);
    press(&mut rt, "import-add");
    until(&mut rt, |s| s.imports.writes.is_none());
    assert!(
        rt.state
            .said()
            .unwrap()
            .starts_with("After hours: In your library")
    );
    assert!(!crate::playlists::made(&rt.state, "PLcopy1"));
    assert!(rt.find_by_role("button", "Undo").is_err());
    assert!(rt.find_by_role("button", "Delete…").is_err());
}

#[test]
fn deleting_the_playlist_keeps_the_import_without_a_link() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, book) = library(mine(Book::default()), folder.path());
    rt.update(|s, tx| preview(s, "done", tx).unwrap());
    rt.frame(0.1);
    makes(&mut rt);
    until(&mut rt, |s| stands(s) == Some(Stand::Written));
    rt.update(|s, _| s.navigate(Page::Library));
    rt.settle_all();
    let (x, y) = rt.find("sidebar-row-0-playlist:PLcopy1").unwrap();
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.1);
    press(&mut rt, "sidebar-delete");
    press(&mut rt, "playlist-delete-confirm");
    until(&mut rt, |s| s.home.sidebar_playlist("PLcopy1").is_none());
    let job = &rt.state.imports.jobs[0];
    let wish = &job.lists[0];
    let line = words::line(&stand(&rt.state, job, 0), wish);
    assert_eq!(line, "Playlist deleted");
    assert!(wish.playlist().is_none());
    assert!(
        rt.state
            .transport
            .runtime
            .block_on(task::writes_done(Duration::from_secs(10)))
    );
    let saved = Job::load_all(folder.path()).0;
    assert!(saved[0].lists[0].playlist().is_none());
    assert_eq!(
        words::line(&Stand::Done, &saved[0].lists[0]),
        "Playlist deleted"
    );
    press(&mut rt, "library-import-7");
    assert!(rt.presented("import-create").is_some());
    assert!(rt.presented("import-open").is_none());
    assert_eq!(book.lock().unwrap().made.len(), 1);
    makes(&mut rt);
    until(&mut rt, |s| stands(s) == Some(Stand::Written));
    assert_eq!(book.lock().unwrap().made.len(), 2);
    assert!(!rt.state.imports.wish().unwrap().deleted);
}

/// Only the search is a pretended one: the file, its import and the playlist are real.
#[test]
fn a_file_becomes_a_playlist_with_the_songs_a_person_chose() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, book) = library(Book::default(), folder.path());
    let tracks = songs(&rt.state);
    let file = folder.path().join("Night drives.csv");
    let rows: String = [0, 1, 1, 2, 3, 1]
        .map(|i| &tracks[i])
        .into_iter()
        .map(|t| format!("\"{}\",\"{}\"\n", t.title, crate::controls::artists(t)))
        .collect();
    std::fs::write(&file, format!("Title,Artist\n{rows}")).unwrap();
    rt.update(move |s, _| take(s, file));
    until(&mut rt, |s| s.imports.shown().is_some());
    // The first is sure, two are doubtful (one three times), and one is nowhere.
    let offer = |i: usize| Offer::from(tracks[i].clone());
    let answers = [
        Found::Sure(tracks[0].clone()),
        Found::Doubtful(vec![offer(1), offer(4)]),
        Found::Doubtful(vec![offer(2), offer(5)]),
        Found::Missing,
    ];
    rt.update(move |s, tx| {
        stop(s);
        // The search may have looked for the first one already.
        for item in &mut s.imports.jobs[0].lists[0].songs {
            item.state = Answer::Waits;
        }
        let number = s.imports.next_number();
        let id = s.imports.jobs[0].id;
        let never = s.transport.runtime.spawn(std::future::pending::<()>());
        s.imports.run = Some(Run {
            job: id,
            list: 0,
            number,
            rests: None,
            away: false,
            task: never.abort_handle(),
        });
        for (at, found) in [0, 1, 3, 4].into_iter().zip(answers) {
            came(s, number, Step::Found(at, found));
        }
        ended(s, number, Ok(()));
        tx.request_poll();
    });
    rt.frame(0.1);
    assert_eq!(stands(&rt.state), Some(Stand::Done));

    // "To check" opens the first one. A figure answers it, and the next one opens.
    press(&mut rt, "import-tab-1");
    assert_eq!(rt.state.imports.page.open(), Some(1));
    rt.key(rune::KeyEvent::from(rune::Key::Text("2".into())));
    until(&mut rt, |s| s.imports.page.open() != Some(1));
    assert_eq!(rt.state.imports.page.open(), Some(3));
    assert!(
        rt.state
            .transport
            .runtime
            .block_on(task::writes_done(Duration::from_secs(10)))
    );
    let saved = Job::load_all(folder.path()).0;
    for at in [1, 2, 5] {
        assert_eq!(
            saved[0].lists[0].songs[at].track().unwrap().id,
            tracks[4].id
        );
    }
    rt.key(rune::KeyEvent::from(rune::Key::Text("1".into())));
    until(&mut rt, |s| s.imports.page.open().is_none());

    makes(&mut rt);
    until(&mut rt, |s| stands(s) == Some(Stand::Written));
    let made = book.lock().unwrap().made.clone();
    let wanted: Vec<TrackId> = [0, 4, 4, 2, 4].map(|i| tracks[i].id.clone()).into();
    assert_eq!(made.len(), 1);
    assert_eq!((made[0].0.as_str(), &made[0].2), ("Night drives", &wanted));
    assert_eq!(
        rt.state.home.sidebar_playlist("PLcopy1"),
        Some(("Night drives", true))
    );
    assert!(rt.find("notice-open").is_some());
    press(&mut rt, "notice-act");
    assert_eq!(stands(&rt.state), Some(Stand::Written));
    assert!(rt.find("playlist-delete-confirm").is_some());
    press(&mut rt, "playlist-delete-confirm");
    until(&mut rt, |s| stands(s) == Some(Stand::Done));
    assert!(rt.state.home.sidebar_playlist("PLcopy1").is_none());
    assert!(rt.state.imports.wish().unwrap().deleted);
    assert_eq!(rt.state.imports.wish().unwrap().counts().ready, 5);
}

#[test]
fn only_the_chosen_playlists_of_a_file_are_imported() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, _) = library(Book::default(), folder.path());
    rt.update(|s, tx| preview(s, "which", tx).unwrap());
    rt.frame(0.1);
    press(&mut rt, "import-which-1");
    press(&mut rt, "import-which-2");
    press(&mut rt, "import-which-go");
    let names = rt.state.imports.jobs[0].lists.iter().map(|list| &list.name);
    assert_eq!(names.collect::<Vec<_>>(), ["Night drives", "Gym"]);
}

/// Without an answer nobody knows whether there is a playlist, also after the app was closed.
#[test]
fn a_lost_answer_is_still_lost_the_next_time_and_makes_no_second_playlist() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let loses = Book {
        lost_create: true,
        made: vec![("Night drives".into(), PlaylistPrivacy::Private, Vec::new())],
        ..Book::default()
    };
    let (mut rt, book) = library(loses, folder.path());
    rt.update(|s, tx| preview(s, "done", tx).unwrap());
    rt.frame(0.1);
    makes(&mut rt);
    until(&mut rt, |s| stands(s) == Some(Stand::Lost));
    assert_eq!(book.lock().unwrap().writes, 1);
    let runtime = rt.state.transport.runtime.clone();
    assert!(runtime.block_on(task::writes_done(Duration::from_secs(10))));
    drop(rt);

    let (mut rt, book) = library(Book::default(), folder.path());
    until(&mut rt, |s| !s.imports.jobs.is_empty());
    press(&mut rt, "library-import-7");
    assert_eq!(stands(&rt.state), Some(Stand::Lost));
    assert!(rt.presented("import-create").is_none());
    assert!(rt.presented("import-there").is_none());
    assert!(rt.presented("import-away").is_some());
    press(&mut rt, "import-remake");
    assert!(crate::playlists::asks_import(&rt.state).is_some());
    assert_eq!(book.lock().unwrap().writes, 0);
}

#[test]
fn an_unanswered_append_and_a_visibility_change_each_wait_for_a_press() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, book) = library(
        Book {
            loses: Some(2),
            ..Book::default()
        },
        folder.path(),
    );
    rt.update(|s, tx| preview(s, "done", tx).unwrap());
    rt.frame(0.1);
    makes(&mut rt);
    until(&mut rt, |s| s.imports.writes.is_none());
    let wish = rt.state.imports.wish().unwrap();
    assert!(wish.pending());
    assert_eq!(book.lock().unwrap().writes, 2);
    assert_eq!(
        words::line(&stands(&rt.state).unwrap(), wish),
        "No answer from the music service"
    );

    book.lock().unwrap().made[0].1 = PlaylistPrivacy::Public;
    press(&mut rt, "import-rest");
    until(&mut rt, |s| s.imports.writes.is_none());
    assert!(rt.state.said().unwrap().contains("public"));
    assert_eq!(book.lock().unwrap().writes, 2);
    press(&mut rt, "import-rest");
    until(&mut rt, |s| s.imports.writes.is_none());
    assert_eq!(book.lock().unwrap().writes, 2);
    let wish = rt.state.imports.wish().unwrap();
    assert!(!wish.pending() && wish.counts().uncertain > 0);
    assert!(rt.presented("import-rest").is_none());
}

/// Another account can sign in between any two steps, also without the app being told. What
/// belongs to the first one is only shown there, and nothing of it is written.
#[test]
fn an_import_goes_on_only_in_its_own_account() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let to_check = |s: &State| s.imports.wish().unwrap().counts().check;
    let mine = Book {
        whose: "me".into(),
        ..Book::default()
    };
    let (mut rt, book) = library(mine, folder.path());
    rt.update(|s, tx| preview(s, "many", tx).unwrap());
    until(&mut rt, |s| s.imports.jobs[0].owner.is_some());
    let before = to_check(&rt.state);
    book.lock().unwrap().whose = "you".into();
    makes(&mut rt);
    until(&mut rt, |s| s.imports.writes.is_none());
    assert_eq!(stands(&rt.state), Some(Stand::Other));
    assert!(rt.presented("import-create").is_none() && rt.presented("import-away").is_some());

    // What was to make itself waits for its own account too.
    rt.update(|s, tx| {
        s.imports.jobs[0].lists[1].follows = Some((PlaylistPrivacy::Private, true));
        write::follow(s);
        page::choose(s, 2, page::Pick::One(0), tx);
        run(s, 7);
    });
    rt.frame(0.1);
    assert!(rt.state.imports.writes.is_none() && rt.state.imports.run.is_none());
    assert_eq!(to_check(&rt.state), before);
    assert_eq!(book.lock().unwrap().writes, 0);

    book.lock().unwrap().whose = "me".into();
    rt.update(|s, _| {
        s.navigate(Page::Home);
        s.event(UiEvent::Unreachable);
        s.playlists.pretend = Some(book);
        open_job(s, 7, false);
    });
    until(&mut rt, |s| s.imports.whose.as_deref() == Some("me"));
    assert_eq!(stands(&rt.state), Some(Stand::Done));
}

/// What the service said yes to and didn't put in is named, and nothing at all is written
/// that a restart wouldn't know of.
#[test]
fn only_what_is_in_the_playlist_is_added_and_only_what_is_kept_is_written() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let book = Book {
        dead: vec![1],
        ..Book::default()
    };
    let (mut rt, book) = library(book, folder.path());
    let nowhere = folder.path().join("a file");
    std::fs::write(&nowhere, b"").unwrap();
    rt.update(|s, tx| {
        preview(s, "failed", tx).unwrap();
        s.imports.folder = Some(nowhere);
    });
    let make = |rt: &mut Runtime<State>| {
        makes(rt);
        until(rt, |s| s.imports.writes.is_none());
    };
    make(&mut rt);
    assert_eq!(book.lock().unwrap().writes, 0);
    assert_eq!(stands(&rt.state), Some(Stand::Done));

    let folder = folder.path().to_owned();
    rt.update(|s, _| s.imports.folder = Some(folder));
    make(&mut rt);
    let all = rt.state.imports.wish().unwrap().counts().ready;
    assert_eq!(stands(&rt.state), Some(Stand::Half(all, all)));
    let wish = rt.state.imports.wish().unwrap();
    assert_eq!(wish.writing.as_ref().unwrap().measured, Some(all - 1));
    assert_eq!(wish.counts().uncertain, 1);
    press(&mut rt, "import-tab-3");
    let [row] = rt.state.imports.page.rows[..] else {
        panic!("not one: {:?}", rt.state.imports.page.rows);
    };
    // The file has the same song further down too, so it goes by the id.
    let missing = page::item(&rt.state, row).and_then(Item::track).unwrap();
    assert_eq!(missing.id, book.lock().unwrap().made[0].2[1]);
    // Those that are there have nothing to press any more.
    rt.update(|s, tx| page::show(s, 0, tx));
    assert_eq!(rt.state.imports.page.open(), None);
    press(&mut rt, &format!("import-song-{row}"));
    rt.click("import-out");
    until(&mut rt, |s| stands(s) == Some(Stand::Written));
}

/// Lets some time go by, in which nothing may happen.
fn wait(rt: &mut Runtime<State>, time: Duration) {
    let end = Instant::now() + time;
    while Instant::now() < end {
        std::thread::park_timeout(Duration::from_millis(5));
        rt.frame(0.02);
    }
}

fn mine(book: Book) -> Book {
    Book {
        whose: "me".into(),
        ..book
    }
}

/// Four playlists of one file in the account "me". The second is to make itself.
fn follows(folder: &Path, book: Book) -> (Runtime<State>, Shared) {
    let (mut rt, book) = library(mine(book), folder);
    rt.update(|s, tx| preview(s, "many", tx).unwrap());
    until(&mut rt, |s| s.imports.jobs[0].owner.is_some());
    rt.update(|s, _| {
        let lists = &mut s.imports.jobs[0].lists;
        lists[1].songs = lists[0].songs.clone();
        lists[1].follows = Some((PlaylistPrivacy::Private, true));
    });
    (rt, book)
}

fn names(book: &Shared) -> Vec<String> {
    let book = book.lock().unwrap();
    book.made.iter().map(|made| made.0.clone()).collect()
}

/// One whose songs nobody could read stays, says so, and is read again by itself, also after
/// the app was closed. Nothing is written for that.
#[test]
fn a_playlist_that_was_not_read_is_looked_at_again() {
    check_again(ApiError::Network("no answer".into()));
}

#[test]
fn an_import_keeps_its_id_when_the_first_count_cannot_find_it() {
    check_again(ApiError::NotFound);
}

#[test]
fn a_missing_import_on_recheck_stays_out_of_the_library_and_batch_creation() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, book) = library(
        mine(Book {
            check_failure: Some(ApiError::NotFound),
            ..Book::default()
        }),
        folder.path(),
    );
    rt.update(|s, tx| {
        crate::home::library(&mut s.home, &[], featherplay_store::LibraryList::Playlists);
        preview(s, "exact", tx).unwrap();
    });
    rt.frame(0.1);
    makes(&mut rt);
    until(&mut rt, |s| s.imports.writes.is_none());
    assert_eq!(stands(&rt.state), Some(Stand::Unseen));
    book.lock().unwrap().made.clear();
    rt.click("import-check");
    until(&mut rt, |s| s.imports.writes.is_none());
    assert!(rt.state.home.sidebar_playlist("PLcopy1").is_none());
    crate::browse::tests::absent_after_refresh(&mut rt.state, "PLcopy1");
    let wish = rt.state.imports.wish().unwrap();
    assert!(wish.playlist().is_none() && wish.deleted);
    assert!(book.lock().unwrap().made.is_empty());
    // Making a second list from the file cannot offer to recreate the missing one.
    rt.update(|s, tx| {
        let job = &mut s.imports.jobs[0];
        let mut other = job.lists[0].clone();
        other.deleted = false;
        other.name = "Other".into();
        job.lists.push(other);
        s.imports.at.insert(job.id, 1);
        write::ask(s, tx);
    });
    rt.frame(0.1);
    assert!(rt.find("import-same").is_none());
    book.lock().unwrap().check_failure = None;
    rt.click("playlist-submit");
    until(&mut rt, |s| s.imports.writes.is_none());
    assert_eq!(names(&book), ["Other"]);
}

fn check_again(error: ApiError) {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let mute = Book {
        check_failure: Some(error),
        ..Book::default()
    };
    let (mut rt, book) = library(mine(mute), folder.path());
    rt.update(|s, tx| {
        crate::home::library(&mut s.home, &[], featherplay_store::LibraryList::Playlists);
        preview(s, "exact", tx).unwrap();
    });
    rt.frame(0.1);
    makes(&mut rt);
    until(&mut rt, |s| s.imports.writes.is_none());
    assert_eq!(stands(&rt.state), Some(Stand::Unseen));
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
    assert!(rt.find("notice-open").is_none());
    // The person looks too, in vain, and leaves the page.
    book.lock().unwrap().check_failure = Some(ApiError::Network("no answer".into()));
    rt.click("import-check");
    until(&mut rt, |s| s.imports.writes.is_none());
    assert_eq!(book.lock().unwrap().made.len(), 1);
    rt.update(|s, _| s.navigate(Page::Home));
    assert!(!rt.state.imports.jobs[0].finished());
    let runtime = rt.state.transport.runtime.clone();
    assert!(runtime.block_on(task::writes_done(Duration::from_secs(10))));
    let made = book.lock().unwrap().made.clone();
    drop(rt);

    let there = Book {
        made,
        ..Book::default()
    };
    let (mut rt, book) = library(mine(there), folder.path());
    until(&mut rt, |s| s.imports.jobs.iter().any(Job::finished));
    assert!(rt.state.home.sidebar_playlist("PLcopy1").is_some());
    assert!(!crate::playlists::made(&rt.state, "PLcopy1"));
    assert_eq!(book.lock().unwrap().writes, 0);
    rt.update(|s, _| s.navigate(Page::Home));
    assert!(rt.state.imports.jobs.is_empty());
}

/// The form is open for one playlist while another one makes itself. It keeps what a person
/// put in, says what it waits for, and works after that. Whatever was made by hand is not made
/// again after it is deleted.
#[test]
fn a_form_waits_for_the_playlist_that_makes_itself() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, book) = follows(folder.path(), Book::default());
    book.lock().unwrap().held = true;
    let follows = Some((PlaylistPrivacy::Private, true));
    rt.update(move |s, _| s.imports.jobs[0].lists[0].follows = follows);
    press(&mut rt, "import-create");
    rt.key(rune::KeyEvent::from(rune::Key::Text("Mine".into())));
    rt.update(|s, _| write::follow(s));
    rt.frame(0.1);
    assert!(rt.state.imports.writes.as_ref().unwrap().is(7, 1));
    rt.key(rune::KeyEvent::from(rune::Key::Enter));
    rt.frame(0.1);
    let line = "Wait until the last playlist is made";
    let said = |e: &rune::ElementInfo| e.text.as_deref() == Some(line);
    assert!(rt.elements().iter().any(said));
    assert!(crate::playlists::asks_import(&rt.state).is_some());
    book.lock().unwrap().held = false;
    until(&mut rt, |s| s.imports.writes.is_none());
    rt.click("playlist-submit");
    until(&mut rt, |s| stands(s) == Some(Stand::Written));
    assert_eq!(names(&book), ["Rainy Sundays", "Mine"]);

    assert!(rt.find_by_role("button", "Delete…").is_ok());
    press(&mut rt, "notice-act");
    press(&mut rt, "playlist-delete-confirm");
    until(&mut rt, |s| stands(s) == Some(Stand::Done));
    rt.update(|s, _| write::next(s));
    wait(&mut rt, Duration::from_millis(300));
    assert_eq!(book.lock().unwrap().made.len(), 2);
}

/// The answer to whose sign-in it was comes after the switch to another account. It is for
/// nobody, and nothing was sent.
#[test]
fn a_late_answer_about_the_account_changes_nothing() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, book) = follows(folder.path(), Book::default());
    book.lock().unwrap().takes = Duration::from_millis(300);
    rt.update(|s, _| write::follow(s));
    rt.frame(0.02);
    let other = Book {
        whose: "you".into(),
        ..Book::default()
    };
    let other = Arc::new(Mutex::new(other));
    rt.update(move |s, _| {
        s.event(UiEvent::Account { signed_in: true });
        s.playlists.pretend = Some(other);
        s.imports.asks = None;
        learn(s);
    });
    until(&mut rt, |s| s.imports.whose.is_some());
    wait(&mut rt, Duration::from_millis(600));
    assert_eq!(rt.state.imports.whose.as_deref(), Some("you"));
    assert!(book.lock().unwrap().made.is_empty());
    let list = &rt.state.imports.jobs[0].lists[1];
    assert!(list.writing.is_none() && list.follows.is_some());
}

/// "Do the same" goes on when its account is back, whichever page asked for that first.
#[test]
fn a_playlist_makes_itself_after_a_way_through_the_library() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, book) = follows(folder.path(), Book::default());
    let shared = book.clone();
    rt.update(move |s, _| {
        s.navigate(Page::Home);
        s.event(UiEvent::Account { signed_in: true });
        s.playlists.pretend = Some(shared);
        s.navigate(Page::Library);
    });
    until(&mut rt, |s| s.imports.whose.is_some());
    assert!(names(&book).is_empty());
    rt.update(|s, _| open_job(s, 7, true));
    until(&mut rt, |s| s.imports.jobs[0].lists[1].lacks() == Some(0));
    assert_eq!(names(&book), ["Rainy Sundays"]);
}

#[test]
fn live_import_results_cannot_leave_a_preview_pending() {
    let mut s = crate::probe::start("still-queue", true).unwrap();
    let mut actions = s.transport.capture_actions();
    let mut station = s.current().unwrap().clone();
    station.video_type = featherplay_core::model::VideoType::Live;
    listen::toggle(&mut s, &station);
    assert!(!s.imports.listens.is(&station.id));
    assert!(!listen::offered(&s, &station));
    assert!(actions.try_recv().is_err());
}

#[test]
fn listening_shows_in_the_bar_and_ends_with_the_page() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, _) = library(Book::default(), folder.path());
    let mut actions = rt.state.transport.capture_actions();
    rt.state.settings.tooltips = true;
    let mut track = songs(&rt.state)[3].clone();
    track.title = "Waiting for the Morning Train (Live at the Old Town Hall)".into();
    let heard = Aside {
        track: track.clone(),
        at: Duration::from_secs(4),
        sounds: true,
    };
    rt.update(move |s, tx| {
        preview(s, "check", tx).unwrap();
        s.event(UiEvent::Aside(Some(Box::new(heard))));
    });
    rt.frame(0.1);
    let label = format!("Listening to {}", track.title);
    assert!(rt.find_by_role("group", &label).is_ok());
    let [x, y, w, h] = rt.presented("bar-heard-title").unwrap().0;
    rt.pointer_move(x + w * 0.5, y + h * 0.5);
    rt.frame(0.01);
    rt.frame(rt.core().help_delay + 0.5);
    rt.frame(0.5);
    assert_eq!(
        rt.help_tooltip().map(|(text, _)| text),
        Some(track.title.as_str())
    );
    for width in [800., 1039., 1040., 1800.] {
        rt.set_viewport((width, 760.), 1.);
        rt.frame(0.1);
        let centre = |key| {
            let [x, _, w, _] = rt
                .presented(key)
                .unwrap_or_else(|| panic!("no {key} at {width}"))
                .0;
            x + w / 2.
        };
        assert_eq!(centre("like") + centre("bar-lyrics"), 2. * centre("play"));
    }
    assert!(rt.accessibility_tree().nodes.iter().any(|(_, n)| {
        n.author_id() == Some("like")
            && n.is_disabled()
            && n.label() == Some("Like")
            && n.description() == Some("You're listening to a song from an import")
    }));
    rt.click("like");
    assert!(actions.try_recv().is_err());
    rt.click("play");
    // Pointing at Play wakes the sound device first.
    assert!(matches!(actions.try_recv(), Ok(Action::WakeOutput)));
    assert!(matches!(actions.try_recv(), Ok(Action::ListenedEnough)));
    rt.update(|s, _| s.navigate(Page::Library));
    assert!(matches!(actions.try_recv(), Ok(Action::ListenedEnough)));
}

/// Nobody presses anything when a song is found, and Rune shows such a change at once unless
/// it is told that this one moves.
#[test]
fn a_song_that_is_found_comes_up_in_its_row() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, _) = library(Book::default(), folder.path());
    rt.set_system_reduced_motion(false);
    rt.update(|s, tx| preview(s, "begins", tx).unwrap());
    for _ in 0..60 {
        rt.frame(1. / 60.);
    }
    // It is posted, as from the network.
    rt.update(|s, tx| preview(s, "found", tx).unwrap());
    let ink = |rt: &Runtime<State>| {
        let mut all = rt.elements().into_iter().filter(|e| !e.exiting);
        let picture = all.find(|e| e.key.as_deref() == Some("import-came-picture"));
        picture.map(|e| e.opacity)
    };
    rt.frame(1. / 60.);
    rt.frame(1. / 60.);
    let first = ink(&rt).expect("it is not in its row");
    assert!(first < 0.9, "it is there at once: {first}");
    for _ in 0..60 {
        rt.frame(1. / 60.);
    }
    assert_eq!(ink(&rt), Some(1.));
}

#[cfg(windows)]
#[test]
fn a_failed_removal_restores_the_row_then_a_success_can_be_undone() {
    use std::os::windows::fs::OpenOptionsExt;
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, _) = library(Book::default(), folder.path());
    let runtime = rt.state.transport.runtime.clone();
    let written = || assert!(runtime.block_on(task::writes_done(Duration::from_secs(10))));
    rt.update(|s, tx| {
        preview(s, "done", tx).unwrap();
        save(s, 7, Unkept::All);
    });
    written();
    let path = folder.path().join("imports/7.json");
    let held = std::fs::File::options()
        .read(true)
        .share_mode(3)
        .open(&path)
        .unwrap();
    rt.update(|s, _| remove(s, 7));
    until(&mut rt, |s| s.imports.job(7).is_some());
    drop(held);
    rt.update(|s, _| remove(s, 7));
    written();
    rt.frame(0.1);
    assert!(!path.exists());
    press(&mut rt, "notice-undo");
    until(&mut rt, |s| s.imports.job(7).is_some());
    written();
    assert_eq!(Job::load_all(folder.path()).0.len(), 1);
}

/// A sign-out that clears leaves nothing of what a person brought, on the disk either, and
/// nothing that was under way brings it back.
#[test]
fn a_clearing_sign_out_takes_the_imports_along() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let imports = folder.path().join("imports");
    std::fs::create_dir_all(&imports).unwrap();
    std::fs::write(imports.join("8.json"), b"{").unwrap();
    let (mut rt, _) = library(Book::default(), folder.path());
    let runtime = rt.state.transport.runtime.clone();
    let written = || assert!(runtime.block_on(task::writes_done(Duration::from_secs(10))));
    // One was removed and can come back from its card, and another one is searched.
    rt.update(|s, tx| {
        preview(s, "done", tx).unwrap();
        let id = s.imports.jobs[0].id;
        save(s, id, Unkept::All);
        remove(s, id);
    });
    // Both previews use id 7. Let the removal finish before reusing it.
    written();
    rt.frame(0.1);
    assert!(rt.find("notice-undo").is_some());
    rt.update(|s, tx| {
        preview(s, "begins", tx).unwrap();
        let id = s.imports.jobs[0].id;
        save(s, id, Unkept::All);
    });
    rt.frame(0.1);
    written();
    assert!(std::fs::read_dir(&imports).unwrap().count() >= 2);
    let number = rt.state.imports.run.as_ref().unwrap().number;

    rt.update(|s, _| clear(s));
    rt.frame(0.1);
    rt.update(move |s, _| came(s, number, Step::Found(0, Found::Missing)));
    press(&mut rt, "notice-undo");
    written();
    assert!(rt.state.imports.jobs.is_empty() && rt.state.imports.run.is_none());
    assert!(!imports.exists());
}

/// Nothing of the link is asked for, kept or shown.
#[test]
fn a_link_of_another_service_opens_its_steps() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, _) = library(Book::default(), folder.path());
    let mut actions = rt.state.transport.capture_actions();
    let link = "https://open.spotify.com/playlist/4kQ2vN8sLr?si=1f";
    rt.update(move |s, _| crate::search::search(s, link.into()));
    rt.frame(0.1);
    assert_eq!(rt.state.library(), Page::Import);
    let title = "This playlist is on Spotify";
    assert!(rt.find_by_role("heading", title).is_ok());
    // The other way has steps of its own.
    press(&mut rt, "import-way-1");
    assert!(rt.presented("import-steps-1").is_some() && rt.presented("import-bring").is_some());
    assert!(actions.try_recv().is_err());
    // In another account there may be no file, and then none is asked for.
    rt.update(|s, _| open(s));
    rt.frame(0.1);
    press(&mut rt, "import-from-2");
    assert!(rt.presented("import-paste").is_some() && rt.presented("import-bring").is_none());
    press(&mut rt, "import-services");
    assert!(rt.presented("import-from-0").is_some());
}

#[test]
fn the_guide_still_has_room_for_both_choices_beside_up_next() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, _) = library(Book::default(), folder.path());
    rt.update(|s, tx| {
        preview(s, "from-0", tx).unwrap();
    });
    rt.frame(0.25);
    rt.update(|_, tx| tx.focus("import-bring", true));
    rt.frame(0.);
    for _ in 0..2 {
        rt.update(|s, _| s.toggle_queue());
        rt.frame(0.25);
        rt.frame(0.25);
        assert_eq!(rt.presented_focus_key(), Some("import-bring"));
    }
    rt.update(|s, _| s.toggle_queue());
    for width in [1040., 1400.] {
        rt.set_viewport((width, 760.), 1.);
        rt.frame(0.25);
        for key in ["import-way-0", "import-way-1"] {
            let button = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap();
            let text = button.label.unwrap();
            let style = crate::ui::tokens::Type::Button.style();
            let need = rune::text::measure(&text, &[], style, None).0;
            assert!(
                button.rect[2] >= need,
                "{text} needs {need}, has {}",
                button.rect[2]
            );
        }
    }
    press(&mut rt, "import-way-1");
    assert!(rt.presented("import-steps-1").is_some());
}

#[test]
fn do_the_same_keeps_an_earlier_instruction_private() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, _) = library(mine(Book::default()), folder.path());
    let private = Some((PlaylistPrivacy::Private, true));
    rt.update(move |s, tx| {
        preview(s, "many", tx).unwrap();
        let lists = &mut s.imports.jobs[0].lists;
        lists[2].follows = private;
        lists[3].deleted = true;
    });
    rt.frame(0.1);
    press(&mut rt, "import-create");
    press(&mut rt, "playlist-privacy-2");
    rt.click("playlist-submit");
    until(&mut rt, |s| stands(s) == Some(Stand::Written));
    let lists = &rt.state.imports.jobs[0].lists;
    assert_eq!(lists[1].follows, Some((PlaylistPrivacy::Public, false)));
    assert_eq!(lists[2].follows, private);
    assert!(lists[3].follows.is_none());
}

#[cfg(windows)]
#[test]
fn a_failed_edit_warns_once_and_leave_keeps_the_omission() {
    use std::os::windows::fs::OpenOptionsExt;
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, _) = library(Book::default(), folder.path());
    let runtime = rt.state.transport.runtime.clone();
    let written = || assert!(runtime.block_on(task::writes_done(Duration::from_secs(10))));
    rt.update(|s, tx| {
        preview(s, "done", tx).unwrap();
        save(s, 7, Unkept::All);
    });
    written();
    let hold = |path| {
        std::fs::File::options()
            .read(true)
            .share_mode(0)
            .open(folder.path().join(path))
            .unwrap()
    };
    let journal = hold("imports/7.1.more");
    let base = hold("imports/7.json");
    rt.update(|s, tx| page::choose(s, 0, page::Pick::Out, tx));
    written();
    rt.frame(0.1);
    assert_eq!(
        rt.state.said().as_deref(),
        Some("Couldn't save your changes to this import. featherplay tries again.")
    );
    rt.update(|s, tx| {
        s.dismiss_notice();
        page::choose(s, 1, page::Pick::Out, tx);
    });
    written();
    rt.frame(0.1);
    assert!(rt.state.said().is_none());
    drop((journal, base));
    rt.update(|s, _| leave(s));
    written();
    let loaded = Job::load_all(folder.path()).0;
    assert!(
        loaded[0].lists[0].songs[..2]
            .iter()
            .all(|i| matches!(i.state, Answer::LeftOut(_)))
    );
    assert!(lock(&rt.state.imports.whole).is_empty());
}

#[test]
fn create_waits_for_a_song_even_on_enter() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, book) = library(Book::default(), folder.path());
    rt.update(|s, tx| {
        preview(s, "done", tx).unwrap();
        let track = songs(s)[0].clone();
        let wish = s.imports.wish_mut().unwrap();
        wish.songs.truncate(1);
        wish.songs[0].state = Answer::Check(vec![Offer::from(track)]);
        changed(s);
    });
    rt.frame(0.1);
    press(&mut rt, "import-create");
    press(&mut rt, "import-best");
    let disabled = rt.accessibility_tree().nodes.iter().any(|(_, n)| {
        n.author_id() == Some("playlist-submit")
            && n.is_disabled()
            && n.description()
                .unwrap_or_default()
                .contains("Choose at least one song.")
    });
    press(&mut rt, "playlist-name");
    rt.key(rune::Key::Enter.into());
    rt.key_up(rune::Key::Enter.into());
    rt.frame(0.1);
    assert!(crate::playlists::asks_import(&rt.state).is_some());
    assert!(disabled);
    press(&mut rt, "playlist-submit");
    assert!(crate::playlists::asks_import(&rt.state).is_some());
    assert_eq!(book.lock().unwrap().writes, 0);
    press(&mut rt, "import-best");
    press(&mut rt, "playlist-submit");
    until(&mut rt, |s| s.imports.writes.is_none());
    assert_eq!(book.lock().unwrap().writes, 1);
}

#[cfg(windows)]
#[test]
fn closing_retries_an_edit_even_if_the_writer_has_not_seen_it() {
    use std::os::windows::fs::OpenOptionsExt;
    use std::sync::mpsc;
    let _scope = HeadlessScopeGuard::enter();
    for queued in [false, true] {
        let folder = tempfile::tempdir().unwrap();
        let (mut rt, _) = library(Book::default(), folder.path());
        rt.update(|s, tx| {
            s.imports.whose = Some("mine".into());
            preview(s, "done", tx).unwrap();
            s.settings.close_action = featherplay_store::CloseAction::Quit;
            save(s, 7, Unkept::All);
        });
        let drain = || {
            let (send, done) = mpsc::channel();
            task::write_in_order(move || send.send(()).unwrap());
            done.recv_timeout(Duration::from_secs(10)).unwrap();
        };
        drain();
        let held = std::fs::File::options()
            .read(true)
            .share_mode(0)
            .open(folder.path().join("imports/7.1.more"))
            .unwrap();
        let (release, wait) = mpsc::channel();
        if queued {
            task::write_in_order(move || wait.recv_timeout(Duration::from_secs(10)).unwrap());
        }
        rt.update(|s, tx| page::choose(s, 0, page::Pick::Out, tx));
        if queued {
            rt.update(|s, _| s.quit());
            assert_eq!(
                rt.request_quit(rune::QuitReason::SessionEnd),
                rune::QuitResponse::Quit
            );
            release.send(()).unwrap();
        } else {
            drain();
            rt.frame(0.1);
            assert!(rt.state.said().is_some());
            assert!(matches!(rt.request_close(), rune::CloseResponse::Close));
            assert_eq!(
                rt.request_quit(rune::QuitReason::User),
                rune::QuitResponse::Quit
            );
        }
        drop(held);
        // The process ends here: nothing is dropped, and nothing waits after it.
        rt.state.transport.end_last();
        crate::transport::last();
        let loaded = Job::load_all(folder.path()).0;
        assert!(
            matches!(loaded[0].lists[0].songs[0].state, Answer::LeftOut(_)),
            "queued={queued}"
        );
    }
}

#[test]
fn a_partial_gap_waits_for_a_choice_on_the_song() {
    let _scope = HeadlessScopeGuard::enter();
    for dead in [1, 2] {
        retry_one(dead);
    }
}

fn retry_one(dead: usize) {
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, book) = library(
        Book {
            dead: vec![dead],
            unnamed: Some(3 - dead),
            ..Default::default()
        },
        folder.path(),
    );
    rt.update(|s, tx| {
        preview(s, "done", tx).unwrap();
        let tracks = songs(s);
        let wish = s.imports.wish_mut().unwrap();
        wish.songs.truncate(4);
        for (item, track) in wish.songs.iter_mut().zip(tracks) {
            item.state = Answer::Sure(Offer::from(track));
        }
        changed(s);
    });
    rt.frame(0.1);
    makes(&mut rt);
    until(&mut rt, |s| s.imports.writes.is_none());
    let line = rt.state.said().unwrap();
    assert!(line.contains("3 of 4 songs"), "{line}");
    assert!(
        rt.state
            .transport
            .runtime
            .block_on(task::writes_done(Duration::from_secs(10)))
    );
    let saved = Job::load_all(folder.path()).0;
    let wish = &saved[0].lists[0];
    assert_eq!(wish.counts().uncertain, 2);
    assert_eq!(wish.counts().new, 0);
    assert!(words::line(&stands(&rt.state).unwrap(), wish).contains("3 of 4 songs"));
    assert!(rt.presented("import-rest").is_none());
    press(&mut rt, "import-tab-3");
    assert_eq!(rt.state.imports.page.rows, [1, 2]);
    press(&mut rt, &format!("import-song-{dead}"));
    press(&mut rt, &format!("import-pick-{dead}-0"));
    assert_eq!(book.lock().unwrap().writes, 1);
    press(&mut rt, "import-rest");
    until(&mut rt, |s| s.imports.writes.is_none());
    if rt.presented("import-rest").is_some() {
        press(&mut rt, "import-rest");
        until(&mut rt, |s| s.imports.writes.is_none());
    }
    let book = book.lock().unwrap();
    let sent = &book.made[0].2;
    assert_eq!(sent.len(), 5);
    assert_eq!(sent[4], sent[dead]);
    let wish = rt.state.imports.wish().unwrap();
    assert!(wish.songs[3 - dead].unconfirmed());
    assert!(wish.songs[dead].added());
    assert!(rt.presented("import-rest").is_none());
}

#[test]
fn a_hand_search_reports_its_result_on_an_unconfirmed_song() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, _) = library(Book::default(), folder.path());
    rt.update(|s, tx| {
        preview(s, "done", tx).unwrap();
        let wish = s.imports.wish_mut().unwrap();
        wish.begin("Mix".into(), PlaylistPrivacy::Private);
        let writing = wish.writing.as_mut().unwrap();
        writing.id = Some(featherplay_core::model::PlaylistId("PLcopy1".into()));
        writing.status = Status::Short;
        wish.songs[0].delivery = Delivery::Sent { confirmed: false };
        changed(s);
        page::show(s, 0, tx);
        page::by_hand(s, 0, true, tx);
    });
    let warning = "Check the playlist. Choose a song here only if you want to add it again.";
    rt.set_viewport((820., 640.), 1.);
    for (number, failed, status) in [
        (Some(1), false, "Searching…"),
        (None, true, "Can't reach the music service. Try again."),
        (None, false, "Nothing found. Try fewer words."),
    ] {
        rt.update(move |s, _| {
            let hand = &mut s.imports.page.card_mut(0).unwrap().hand;
            hand.number = number;
            hand.failed = failed;
            hand.found = (number.is_none() && !failed).then(Vec::new);
            s.imports.page.version += 1;
        });
        rt.frame(0.1);
        let line = row::question(&rt.state, 0);
        assert!(line.contains(status), "{line}");
        assert!(rt.find_by_role("status", &line).is_ok(), "{line}");
        if number.is_some() || failed {
            assert!(!page::offers(&rt.state, 0).is_empty());
            assert!(line.contains(warning), "{line}");
        } else {
            assert_eq!(line, status);
        }
    }
}

#[test]
fn a_stopped_search_offers_to_add_to_the_playlist_it_made() {
    let _scope = HeadlessScopeGuard::enter();
    let folder = tempfile::tempdir().unwrap();
    let (mut rt, book) = library(Book::default(), folder.path());
    rt.update(|s, tx| preview(s, "stopped", tx).unwrap());
    rt.frame(0.1);
    makes(&mut rt);
    until(&mut rt, |s| s.imports.writes.is_none());
    assert_eq!(stands(&rt.state), Some(Stand::Stopped));
    assert!(rt.presented("import-create").is_none());
    assert!(rt.presented("import-rest").is_none());
    rt.update(|s, tx| page::choose(s, 2, page::Pick::One(0), tx));
    rt.frame(0.3);
    assert!(rt.presented("import-go-on").is_some());
    press(&mut rt, "import-rest");
    until(&mut rt, |s| s.imports.writes.is_none());
    assert_eq!(book.lock().unwrap().made.len(), 1);
    assert!(rt.state.imports.wish().unwrap().songs[2].added());
    assert!(
        rt.find_by_role("button", "Undo").is_err(),
        "adding a song offered to undo creation"
    );
    assert!(rt.find_by_role("button", "Delete…").is_err());
    assert!(rt.find_by_role("button", "Open").is_ok());
    press(&mut rt, "notice-act");
    assert_eq!(crate::browse::playlist_id(&rt.state).unwrap().0, "PLcopy1");
}
