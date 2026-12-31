use std::sync::Mutex;

use rune::{Key, Mods, Runtime, tooling::HeadlessScopeGuard};

use super::super::super::{Browse, Detail, open, perf_ready, tests::wait_for};
use super::*;
use crate::Page;

type Shared = Arc<Mutex<Book>>;
type Call = (usize, &'static str, String);

struct Shelf {
    rt: Runtime<State>,
    book: Shared,
    all: Vec<String>,
}

impl Shelf {
    fn open(tab: &str) -> Self {
        let mut s = crate::probe::start("library", true).unwrap();
        let book = Shared::default();
        s.browse.pretend = Some(book.clone());
        let mut rt = crate::browse::tests::still(s, (1280., 900.));
        rt.click(tab);
        wait_for(&mut rt, tab, |rt| perf_ready(&rt.state) == Ok(true));
        rt.frame(0.25);
        let mut shelf = Self {
            rt,
            book,
            all: Vec::new(),
        };
        shelf.all = shelf.cards();
        shelf
    }

    fn cards(&self) -> Vec<String> {
        let cards = library::cards(&self.rt.state).into_iter();
        cards.map(|(_, item)| card_id(item).to_owned()).collect()
    }

    /// Whether the shelf and the sidebar have these, and no other album.
    fn has(&self, want: &[&String]) {
        let sorted = |mut ids: Vec<String>| {
            ids.sort();
            ids
        };
        let want = sorted(want.iter().map(|id| (*id).clone()).collect());
        assert_eq!(sorted(self.cards()), want);
        assert_eq!(sorted(self.rt.state.home.sidebar_albums()), want);
    }

    fn key(&mut self, key: Key, mods: Mods) {
        crate::browse::tests::type_key(&mut self.rt, key, mods);
    }

    fn pick_all(&mut self) {
        self.key(Key::Command('a'), crate::probe::PRIMARY);
    }

    fn delete(&mut self, id: &str) {
        let card = format!("card-{id}");
        self.rt.update(move |_, tx| tx.focus(card, true));
        self.rt.frame(0.1);
        self.key(Key::Delete, Mods::default());
    }

    // Cards fade out in batches, even with reduced motion. Give each frame
    // 50 ms of animation time while waiting for the shelf to close up.
    fn until(&mut self, what: &str, ready: impl Fn(&State) -> bool) {
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        while !ready(&self.rt.state) {
            assert!(
                !self.rt.state.quit && Instant::now() < deadline,
                "waiting for {what}"
            );
            std::thread::park_timeout(std::time::Duration::from_millis(5));
            self.rt.frame(0.05);
        }
    }

    fn ends(&mut self) {
        self.until("the removal to end", |s| !runs(s));
        self.rt.frame(0.25);
        self.rt.frame(0.25);
    }

    fn hold(&self, held: bool) {
        self.book.lock().unwrap().held = held;
    }

    fn fail(&self, what: &'static str, id: &str, error: ApiError) {
        let mut book = self.book.lock().unwrap();
        book.fails.insert((what, id.into()), error);
    }

    /// What the account was asked since, in the order of the cards.
    fn calls(&self) -> Vec<Call> {
        let mut calls = std::mem::take(&mut self.book.lock().unwrap().calls);
        calls.sort_by_key(|(press, what, id)| {
            let at = self.all.iter().position(|card| id.ends_with(card.as_str()));
            (*press, at, *what != "look")
        });
        calls
    }

    fn said(&self) -> String {
        self.rt.state.said().unwrap_or_default()
    }
}

fn lost() -> ApiError {
    ApiError::Network("no answer".into())
}

fn target(id: &str) -> String {
    format!("target of {id}")
}

/// The list that names an album is on its card here, so that nothing is looked up.
fn named(s: &mut State) {
    for group in &mut s.browse.content.groups {
        if let Rows::Cards(items) = &mut group.rows {
            for item in items {
                if let HomeItem::Album(album) = item {
                    album.list = Some(PlaylistId(target(&album.id.0)));
                }
            }
        }
    }
}

/// Of six, one is refused, one is lost and gone, one is lost and still there.
/// Each is asked for once, for the press that wanted it.
#[test]
fn every_card_is_told_once_and_the_answers_decide() {
    let _scope = HeadlessScopeGuard::enter();
    let mut shelf = Shelf::open("library-albums");
    shelf.rt.update(|s, _| named(s));
    let all = shelf.all.clone();
    assert_eq!(all.len(), 6);
    let names = library::cards(&shelf.rt.state).into_iter();
    let names: Vec<_> = names
        .map(|(_, x)| plain(card_name(x)).into_owned())
        .collect();
    shelf.fail("off", &all[1], ApiError::NotFound);
    shelf.fail("off", &all[2], lost());
    shelf.fail("off", &all[3], lost());
    shelf.book.lock().unwrap().lacks.insert(all[2].clone());
    shelf.pick_all();
    shelf.rt.click("picked-remove");
    shelf.ends();
    let writes = |press, what, ids: &[&String]| -> Vec<Call> {
        ids.iter().map(|id| (press, what, target(id))).collect()
    };
    let every: Vec<_> = all.iter().collect();
    assert_eq!(shelf.calls(), writes(1, "off", &every));
    shelf.has(&[&all[1], &all[3]]);
    assert_eq!(
        shelf.said(),
        "Removed 4 from your library. 1 couldn't be removed. \
         Couldn't confirm that 1 was removed"
    );

    // Undo is only for the four, and one of them is refused. The one that goes
    // to the end is answered last, and the others wait for it.
    shelf.fail("on", &all[4], ApiError::SignInRequired);
    shelf.book.lock().unwrap().slow = Some(all[5].clone());
    shelf.rt.click("notice-act");
    wait_for(&mut shelf.rt, "three", |rt| {
        let run = rt.state.browse.removal.as_ref().unwrap();
        run.all(|told| *told != Told::Asked).count() == 3
    });
    shelf.rt.frame(0.1);
    shelf.has(&[&all[1], &all[3]]);
    // It says so until that answer is there, however long it takes.
    for _ in 0..3 {
        shelf.rt.frame(6.);
        assert_eq!(shelf.said(), "Putting 4 back: 0 of 4");
    }
    shelf.book.lock().unwrap().slow = None;
    shelf.ends();
    let four = [&all[0], &all[2], &all[4], &all[5]];
    assert_eq!(shelf.calls(), writes(2, "on", &four));
    shelf.has(&[&all[0], &all[1], &all[2], &all[3], &all[5]]);
    let name = names[4].clone();
    assert_eq!(
        shelf.said(),
        format!(
            "3 are back in your library. “{name}” couldn't be put back. \
             Sign in again, then try once more"
        )
    );
    // They come back in their order, in front as what is saved last.
    assert_eq!(
        shelf.cards()[..3],
        [&all[0], &all[2], &all[5]].map(Clone::clone)
    );
    // It can be tried again, for the one that is missing.
    shelf.rt.click("notice-act");
    shelf.ends();
    assert_eq!(shelf.calls(), writes(3, "on", &[&all[4]]));
    shelf.has(&every);
}

/// While it is under way its cards cannot be used, and no other change of the
/// library begins. Everything else goes on.
#[test]
fn one_at_a_time() {
    let _scope = HeadlessScopeGuard::enter();
    let mut shelf = Shelf::open("library-albums");
    let all = shelf.all.clone();
    shelf.hold(true);
    shelf.delete(&all[0]);
    let calls = |shelf: &Shelf, n: usize| {
        let calls = shelf.book.lock().unwrap().calls.len();
        assert_eq!(calls, n);
    };
    wait_for(&mut shelf.rt, "the look", |rt| {
        let book = rt.state.browse.pretend.as_ref().unwrap();
        !book.lock().unwrap().calls.is_empty()
    });
    assert_eq!(shelf.cards(), all, "it stays until there is an answer");

    // Its card: no press, no pick, no second removal, by hand or by key.
    let first = format!("card-{}", all[0]);
    shelf.rt.click(&first);
    shelf.rt.frame(0.1);
    assert_eq!(shelf.rt.state.library(), Page::Library);
    shelf.key(Key::Text(" ".into()), Mods::default());
    shelf.delete(&all[0]);
    assert!(shelf.rt.find("picked-clear").is_none());
    // Another one, by the key, the button and the menu.
    shelf.delete(&all[1]);
    shelf.pick_all();
    let button = |shelf: &Shelf| {
        let all = shelf.rt.elements().into_iter();
        let mut buttons = all.filter(|e| e.key.as_deref() == Some("picked-remove"));
        buttons.next().unwrap()
    };
    let wait = "Wait until the last change is done";
    assert_eq!(button(&shelf).description.as_deref(), Some(wait));
    shelf.rt.click("picked-remove");
    assert_eq!(shelf.rt.state.browse.shelf.picks.count(), 5);
    let other = library::cards(&shelf.rt.state)[1].1.clone();
    assert!(offered(&shelf.rt.state, &other));
    assert_eq!(busy(&shelf.rt.state).as_deref(), Some(wait));
    shelf.rt.update(|s, tx| remove(s, vec![other], tx));
    calls(&shelf, 1);
    let other = library::cards(&shelf.rt.state)[1].1.clone();

    // Save on its page.
    shelf.key(Key::Escape, Mods::default());
    let page = Detail::Album(featherplay_core::model::AlbumId(all[0].clone()));
    shelf.rt.update(|s, _| open(s, page));
    wait_for(&mut shelf.rt, "the album", |rt| {
        perf_ready(&rt.state) == Ok(true) && rt.find("browse-save").is_some()
    });
    shelf.rt.click("browse-save");
    shelf.rt.update(|s, _| {
        let generation = s.browse.generation;
        super::super::toggle_saved(s, generation);
        assert!(s.browse.saving.is_empty() && !s.browse.content.saving);
    });

    // It ends all the same, the page knows it, and then Save can be used. Now
    // Remove waits for that.
    let saved = |s: &mut State| match &mut s.browse.content.toggle {
        Some(super::super::super::data::Toggle::Album(_, on)) => std::mem::replace(on, true),
        _ => panic!("no album"),
    };
    shelf.rt.update(move |s, _| _ = saved(s));
    shelf.hold(false);
    shelf.ends();
    shelf.rt.update(move |s, tx| {
        assert!(!saved(s));
        super::super::toggle_saved(s, s.browse.generation);
        assert!(!s.browse.saving.is_empty());
        remove(s, vec![other], tx);
        assert!(!runs(s));
    });
    let id = &all[0];
    let once = vec![(1, "look", id.clone()), (1, "off", target(id))];
    assert_eq!(shelf.calls(), once);
}

/// The keyboard's focus goes to the next card. A later removal takes the place
/// of the earlier one's Undo with its first card, and only then.
#[test]
fn the_next_card_takes_the_focus_and_the_next_removal_the_undo() {
    let _scope = HeadlessScopeGuard::enter();
    let mut shelf = Shelf::open("library-albums");
    let all = shelf.all.clone();
    let focus = |shelf: &Shelf| {
        let mut all = shelf.rt.elements().into_iter();
        all.find(|e| e.focused).and_then(|e| e.key)
    };
    shelf.delete(&all[1]);
    shelf.ends();
    assert_eq!(focus(&shelf), Some(format!("card-{}", all[2])));
    assert!(shelf.rt.find("notice-act").is_some());
    shelf.hold(true);
    shelf.key(Key::Delete, Mods::default());
    assert!(runs(&shelf.rt.state));
    let removed = shelf.said();
    assert!(
        removed.ends_with(": Removed from your library"),
        "{removed}"
    );
    shelf.rt.click("notice-act");
    shelf.rt.frame(0.1);
    assert_eq!(shelf.said(), "Wait until the last change is done");
    shelf.rt.pointer_move(5., 5.);
    // That is not said again. What it undoes is, for as long as it does.
    shelf.rt.frame(5.);
    shelf.rt.frame(0.1);
    assert_eq!(shelf.said(), removed);
    shelf.hold(false);
    shelf.ends();
    assert_ne!(shelf.said(), removed);
    shelf.calls();
    shelf.rt.click("notice-act");
    shelf.ends();
    // What a write names is known by now.
    assert_eq!(shelf.calls(), [(3, "on", target(&all[2]))]);
    shelf.has(&[&all[0], &all[2], &all[3], &all[4], &all[5]]);
    // After the last one comes the one before it.
    shelf.delete(&all[5]);
    shelf.ends();
    assert_eq!(focus(&shelf), Some(format!("card-{}", all[4])));
}

/// What the last removal took out can be put back until the next one takes out
/// something, and no longer.
#[test]
fn an_undo_outlasts_a_refusal_and_not_the_next_removal() {
    let _scope = HeadlessScopeGuard::enter();
    let mut shelf = Shelf::open("library-albums");
    let all = shelf.all.clone();
    shelf.delete(&all[0]);
    shelf.ends();
    let undo = shelf.rt.state.browse.undo[0].0;
    shelf.fail("off", &all[1], ApiError::NotFound);
    shelf.delete(&all[1]);
    shelf.ends();
    shelf.rt.update(|s, _| s.tell("News"));
    assert_eq!(shelf.said(), "News");
    shelf.rt.frame(0.1);
    shelf.rt.frame(5.);
    shelf.rt.frame(0.1);
    assert!(shelf.said().ends_with(": Removed from your library"));
    assert!(shelf.rt.state.tells(undo));

    // Also while something else is said.
    shelf.rt.update(|s, _| s.tell("More news"));
    shelf.book.lock().unwrap().slow = Some(all[5].clone());
    shelf.pick_all();
    shelf.rt.click("picked-remove");
    shelf.until("four removals", |s| library::cards(s).len() == 1);
    shelf.has(&[&all[5]]);
    assert_eq!(shelf.said(), "More news");
    shelf.rt.frame(5.);
    shelf.rt.frame(0.1);
    // Neither the Undo nor what was refused, which is out by now.
    assert_eq!(shelf.said(), "");
    shelf.book.lock().unwrap().slow = None;
    shelf.ends();
    shelf.rt.click("notice-act");
    shelf.ends();
    shelf.has(&all[1..].iter().collect::<Vec<_>>());
}

/// Delete is for what is picked on the shelf, unless the focus is on a song in Up
/// next. A guest cannot take that out, and then nothing goes.
#[test]
fn delete_is_not_for_the_shelf_in_up_next() {
    use featherplay_controller::controller::TogetherPhase;
    let _scope = HeadlessScopeGuard::enter();
    let mut shelf = Shelf::open("library-albums");
    shelf.rt.update(|s, _| {
        let songs = s.transport.catalog.fixtures().unwrap().radio().unwrap();
        assert!(s.play_tracks(songs, 0, s.source()));
        s.toggle_queue();
    });
    wait_for(&mut shelf.rt, "songs", |rt| rt.find("upcoming-0").is_some());
    shelf.rt.frame(0.5);
    shelf.rt.frame(0.5);
    shelf.pick_all();
    shelf.rt.update(|s, _| {
        let room = crate::rooms::preview(false, TogetherPhase::Open);
        s.rooms.changed(Some(room));
    });
    shelf.rt.frame(0.1);
    assert!(shelf.rt.state.following());
    let mut press = |on: &'static str| {
        shelf.rt.update(move |_, tx| tx.focus(on, true));
        shelf.rt.frame(0.1);
        let mut all = shelf.rt.elements().into_iter();
        let focus = all.find(|e| e.focused).and_then(|e| e.key);
        assert_eq!(focus.as_deref(), Some(on));
        shelf.key(Key::Delete, Mods::default());
        runs(&shelf.rt.state)
    };
    assert!(!press("upcoming-0"));
    assert!(press("play"));
}

/// Without what a write names, nothing is written.
#[test]
fn an_artist_is_looked_up_and_then_written() {
    let _scope = HeadlessScopeGuard::enter();
    let mut shelf = Shelf::open("library-artists");
    let id = shelf.all[0].clone();
    shelf.fail("look", &id, lost());
    // The artist's page has subscribed before, and can do it again after this.
    let channel = ArtistId(target(&id));
    let subscribed = &mut shelf.rt.state.browse.subscriptions;
    subscribed.insert(channel.clone(), (true, false));
    shelf.delete(&id);
    shelf.ends();
    assert_eq!(shelf.calls(), [(1, "look", id.clone())]);
    assert_eq!(shelf.cards(), shelf.all);
    assert!(shelf.said().ends_with(". Couldn't be removed"));
    shelf.delete(&id);
    shelf.ends();
    let twice = [(2, "look", id.clone()), (2, "off", target(&id))];
    assert_eq!(shelf.calls(), twice);
    assert_eq!(shelf.cards(), shelf.all[1..]);
    let subscribed = &shelf.rt.state.browse.subscriptions;
    assert!(!subscribed.contains_key(&channel));
    // The artist's page can list the channel instead.
    let channel = |saves: &mut saves::Saves| {
        let mut items = vec![HomeItem::Artist(featherplay_ytm::ArtistSummary {
            id: ArtistId(target(&id)),
            name: String::new(),
            thumbnail: None,
        })];
        let list = featherplay_store::LibraryList::Artists;
        saves.mend_kind(list, &mut items, Instant::now(), false);
        items.len()
    };
    assert_eq!(channel(&mut shelf.rt.state.browse.saves), 0);
}

/// Four are looked up, and then none is written. Nothing is said of it.
#[test]
fn another_login_ends_it() {
    let _scope = HeadlessScopeGuard::enter();
    let mut shelf = Shelf::open("library-albums");
    shelf.hold(true);
    shelf.pick_all();
    shelf.rt.click("picked-remove");
    let asked = |book: &Shared| book.lock().unwrap().calls.len();
    let book = shelf.book.clone();
    wait_for(&mut shelf.rt, "four", |_| asked(&book) == LANES);
    let event = featherplay_controller::controller::UiEvent::Account { signed_in: false };
    shelf.rt.update(|s, _| {
        s.transport.catalog.sign_out();
        s.event(event);
    });
    shelf.hold(false);
    for _ in 0..40 {
        std::thread::park_timeout(std::time::Duration::from_millis(5));
        shelf.rt.frame(0.05);
    }
    assert_eq!(asked(&book), LANES);
    assert!(!runs(&shelf.rt.state));
    assert_eq!(shelf.said(), "");
}

/// A list from before does not undo what was done, on the page or on the disk.
#[test]
fn older_lists_have_it_too() {
    let _scope = HeadlessScopeGuard::enter();
    let mut shelf = Shelf::open("library-albums");
    let albums = |browse: &Browse| {
        let Rows::Cards(items) = &browse.content.groups[0].rows else {
            panic!("no cards")
        };
        let albums = items.iter().map(|item| match item {
            HomeItem::Album(album) => album.clone(),
            _ => panic!("no album"),
        });
        albums.collect::<Vec<_>>()
    };
    let before = albums(&shelf.rt.state.browse);
    let on_disk = |shelf: &mut Shelf, list| {
        let runtime = shelf.rt.state.transport.runtime.clone();
        let browse = &mut shelf.rt.state.browse;
        let rows = runtime.block_on(cache::through_disk(browse, list));
        rows.into_iter().map(|album| album.id.0).collect::<Vec<_>>()
    };
    let id = shelf.all[0].clone();
    shelf.delete(&id);
    shelf.ends();
    let after = albums(&shelf.rt.state.browse);
    assert_eq!(on_disk(&mut shelf, before), shelf.all[1..]);
    shelf.rt.click("notice-act");
    shelf.ends();
    assert_eq!(on_disk(&mut shelf, after), shelf.all);
    // Read again by the page, which goes on from a list of its own.
    shelf.rt.update(|s, _| super::super::super::refresh(s));
    wait_for(&mut shelf.rt, "the list", |rt| {
        perf_ready(&rt.state) == Ok(true)
    });
    let all = shelf.all.clone();
    shelf.has(&all.iter().collect::<Vec<_>>());
}

#[test]
fn saved_web_page_can_remove_and_undo_without_sidebar_ownership() {
    let _scope = HeadlessScopeGuard::enter();
    for collaborative in [false, true] {
        let mut s = crate::probe::start("still-playlist", true).unwrap();
        let book = Shared::default();
        s.browse.pretend = Some(book.clone());
        let id = "PLAfternoon123";
        let mut card = crate::browse::tests::saved_card(id);
        s.browse.detail = Some(Detail::Playlist(card.id.clone()));
        let Rows::Playlist(page) = &mut s.browse.content.groups[0].rows else {
            unreachable!()
        };
        page.summary = card.clone();
        page.saved = Some(true);
        page.editable = collaborative;
        card.web_only = true;
        if !collaborative {
            // Search or Back brought up the header before the web grid.
            s.home.playlist_page(page);
        }
        let item = HomeItem::Playlist(card.clone());
        s.home
            .playlist_cards(std::slice::from_ref(&item), true, Some(Instant::now()));
        if collaborative {
            s.home.playlist_page(page);
        }
        home::page_says(&mut s.home, &item, true, Instant::now());
        assert!(s.home.sidebar_playlist(id).is_none());
        card.id.0 = "PLMorningTests".into();
        assert!(!removable(&s, &HomeItem::Playlist(card)));
        let mut shelf = Shelf {
            rt: crate::browse::tests::still(s, (1100., 760.)),
            book,
            all: vec![id.into()],
        };
        shelf.rt.click("browse-save");
        shelf.ends();
        assert_eq!(shelf.calls(), [(1, "off", id.into())], "{}", shelf.said());
        assert!(!removable(&shelf.rt.state, &item));
        shelf.rt.click("notice-act");
        shelf.ends();
        assert_eq!(shelf.calls(), [(2, "on", id.into())]);
        assert!(removable(&shelf.rt.state, &item));
    }
}

#[test]
fn ordinary_web_playlist_needs_its_header_then_removal_has_undo() {
    let _scope = HeadlessScopeGuard::enter();
    let mut shelf = Shelf::open("library-playlists");
    let id = "PLAfternoon123";
    let mut card = crate::browse::tests::saved_card(id);
    card.web_only = true;
    let item = HomeItem::Playlist(card.clone());
    let mut page = crate::browse::playlist(&crate::probe::start("still-playlist", true).unwrap())
        .unwrap()
        .clone();
    page.summary = card;
    page.summary.web_only = false;
    page.editable = false;
    let row = item.clone();
    shelf.rt.update(move |s, _| {
        let Rows::Cards(items) = &mut s.browse.content.groups[0].rows else {
            unreachable!()
        };
        items.push(row);
        s.home.playlist_cards(items, true, Some(Instant::now()));
        s.browse.reorder();
    });
    assert!(shelf.cards().iter().any(|key| key == id));
    assert!(!removable(&shelf.rt.state, &item));
    assert!(shelf.rt.state.home.sidebar_playlist(id).is_none());
    for (owned, saved) in [(true, None), (false, Some(false)), (false, Some(true))] {
        page.summary.owned = owned;
        page.saved = saved;
        let reply = page.clone();
        shelf.rt.update(move |s, _| {
            s.home.playlist_page(&reply);
            if let Some(on) = reply.saved {
                let item = HomeItem::Playlist(reply.summary.clone());
                home::page_says(&mut s.home, &item, on, Instant::now());
            }
        });
        assert_eq!(removable(&shelf.rt.state, &item), saved == Some(true));
    }
    shelf.rt.update(move |s, tx| remove(s, vec![item], tx));
    shelf.ends();
    assert!(!shelf.cards().iter().any(|key| key == id));
    shelf.rt.click("notice-act");
    shelf.ends();
    assert!(shelf.cards().iter().any(|key| key == id));
    assert_eq!(shelf.calls(), [(1, "off", id.into()), (2, "on", id.into())]);
}

/// One's own playlists stay, and are not offered to go.
#[test]
fn own_playlists_stay() {
    let _scope = HeadlessScopeGuard::enter();
    let mut shelf = Shelf::open("library-playlists");
    let own = library::cards(&shelf.rt.state)
        .into_iter()
        .filter(|(_, item)| !removable(&shelf.rt.state, item))
        .map(|(_, item)| card_id(item).to_owned());
    let own: Vec<_> = own.collect();
    assert!(!own.is_empty() && own.len() < shelf.all.len());
    shelf.delete(&own[0]);
    assert_eq!(shelf.said(), "Your own playlists stay");
    assert!(shelf.calls().is_empty() && !runs(&shelf.rt.state));
    shelf.pick_all();
    shelf.rt.click("picked-remove");
    shelf.ends();
    assert_eq!(shelf.cards(), own);
    assert!(shelf.said().ends_with("Your own playlists stay"));
}

#[test]
fn what_was_saved_again_is_not_offered_by_the_old_undo() {
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-playlist", true).unwrap();
    let book = Shared::default();
    s.browse.pretend = Some(book.clone());
    let id = "PLAfternoon123";
    let mut card = crate::browse::tests::saved_card(id);
    s.browse.asked = Some(Instant::now());
    s.browse.detail = Some(Detail::Playlist(card.id.clone()));
    let Rows::Playlist(page) = &mut s.browse.content.groups[0].rows else {
        unreachable!()
    };
    page.summary = card.clone();
    page.saved = Some(true);
    page.editable = false;
    s.home.playlist_page(page);
    card.web_only = true;
    let item = HomeItem::Playlist(card);
    let asked = Some(Instant::now());
    s.home
        .playlist_cards(std::slice::from_ref(&item), true, asked);
    home::page_says(&mut s.home, &item, true, Instant::now());
    let mut shelf = Shelf {
        rt: crate::browse::tests::still(s, (1100., 760.)),
        book,
        all: vec![id.into()],
    };
    shelf.rt.click("browse-save");
    shelf.ends();
    assert_eq!(shelf.calls(), [(1, "off", id.into())]);
    assert!(shelf.rt.find("notice-act").is_some());
    shelf.rt.click("browse-save");
    shelf.until("second save", |s| {
        home::has_list(s, id) == Some(home::Has::Saved)
    });
    shelf.rt.pointer_move(1., 1.);
    for _ in 0..28 {
        shelf.rt.frame(0.2);
    }
    assert!(shelf.rt.find("notice").is_none(), "{}", shelf.said());
}

#[test]
fn undo_puts_back_only_what_is_still_out() {
    let _scope = HeadlessScopeGuard::enter();
    let mut shelf = Shelf::open("library-albums");
    shelf.rt.update(|s, _| named(s));
    let taken = shelf.all.clone();
    shelf.pick_all();
    shelf.rt.click("picked-remove");
    shelf.ends();
    shelf.calls();
    let card = |shelf: &Shelf, id: &str| {
        let offers = &shelf.rt.state.browse.undo;
        let cards = offers.last().unwrap().1.upgrade().unwrap();
        let cards = cards.borrow();
        cards
            .iter()
            .find(|x| card_id(&x.0) == id)
            .unwrap()
            .0
            .clone()
    };
    // One of them is saved elsewhere, and something that never was here.
    let back = card(&shelf, &taken[1]);
    let other = HomeItem::Playlist(crate::browse::tests::saved_card("PLnew"));
    shelf.rt.update(|s, _| {
        crate::browse::changed(s, &other, None, true);
        crate::browse::changed(s, &back, None, true);
    });
    shelf.rt.frame(0.25);
    shelf.rt.click("notice-act");
    shelf.ends();
    let calls = shelf.calls();
    let asked: Vec<_> = calls.iter().map(|(_, what, id)| (*what, id)).collect();
    let mut out = taken.iter().filter(|id| **id != taken[1]);
    assert_eq!(asked.len(), taken.len() - 1);
    assert!(
        asked
            .iter()
            .all(|(what, id)| *what == "on" && **id == target(out.next().unwrap()))
    );
}

/// A list that is read after a removal can have a card again. Undo doesn't ask for that one.
#[test]
fn undo_leaves_out_what_a_newer_list_has_again() {
    use crate::browse::{Content, Rows, Update, receive};
    let _scope = HeadlessScopeGuard::enter();
    // One of them is back, or all are.
    for some in [true, false] {
        let mut shelf = Shelf::open("library-albums");
        shelf.rt.update(|s, _| named(s));
        let all = shelf.all.len();
        shelf.pick_all();
        shelf.rt.click("picked-remove");
        shelf.ends();
        shelf.calls();
        let gone = shelf.rt.state.browse.undo[0].1.upgrade().unwrap();
        let gone: Vec<_> = gone.borrow().iter().map(|(item, _)| item.clone()).collect();
        assert_eq!(gone.len(), all);
        let back = gone[..if some { 1 } else { all }].to_vec();
        let ids: Vec<_> = back.iter().map(|item| card_id(item).to_owned()).collect();
        // The first list confirms the removal.
        shelf.rt.update(|s, _| {
            for items in [Vec::new(), back] {
                let waits = s.transport.runtime.spawn(std::future::pending());
                s.browse.task = Some(waits);
                s.browse.asked = Some(Instant::now());
                let content = Content::single(Rows::Cards(items));
                let (generation, source) = (s.browse.generation, s.source());
                receive(s, generation, source, Update::Loaded(content));
            }
        });
        shelf.rt.frame(0.25);
        assert_eq!(shelf.cards(), ids);
        shelf.rt.click("notice-act");
        shelf.ends();
        let calls = shelf.calls();
        assert_eq!(calls.len(), all - ids.len(), "{calls:?}");
        assert!(
            calls
                .iter()
                .all(|call| ids.iter().all(|id| call.2 != target(id)))
        );
    }
}
