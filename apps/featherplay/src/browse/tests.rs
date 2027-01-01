use super::*;
use featherplay_controller::fixtures::{FixtureSet, Fixtures};
use featherplay_controller::link;
use featherplay_core::model::{TrackId, VideoType};
use featherplay_ytm::EntryId;

#[cfg(feature = "probe")]
pub(crate) fn page_sample(s: &mut State, kind: &str) {
    match kind {
        "all" => (),
        "albums" => select_library(s, Tab::Albums),
        "artists" => select_library(s, Tab::Artists),
        "songs" => select_library(s, Tab::Songs),
        "liked" => select_library(s, Tab::Liked),
        "playlists" => select_library(s, Tab::Playlists),
        "podcasts" => select_library(s, Tab::Podcasts),
        "LM" | "MPSPPLLIpuogIsAZQ" => open(s, Detail::Playlist(PlaylistId(kind.into()))),
        "own" | "linked" => {
            let Rows::Playlist(p) = &mut s.browse.content.groups[0].rows else {
                unreachable!()
            };
            p.summary.owned = kind == "own";
            p.editable = true;
        }
        "plain" => s.browse.content.top = None,
        "Songs" => select_filter(s, SearchFilter::Songs),
        "Albums" => select_filter(s, SearchFilter::Albums),
        "Artists" => select_filter(s, SearchFilter::Artists),
        "Videos" => select_filter(s, SearchFilter::Videos),
        "Playlists" => select_filter(s, SearchFilter::Playlists),
        "releases" => {
            open(s, Detail::Artist(ArtistId("artist".into())));
            crate::probe::wait(s, perf_ready).unwrap();
            let more = s.browse.content.groups[1].more.clone().unwrap();
            open(s, more);
        }
        _ => unreachable!("{kind}"),
    }
    crate::probe::wait(s, perf_ready).unwrap();
}

#[cfg(feature = "probe")]
#[test]
fn moving_the_cover_above_the_songs_keeps_the_song_in_place() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (page, width, zoom) in [
        ("search", 1100., 100),
        ("artist", 1100., 100),
        ("long-playlist", 1100., 100),
        ("long-playlist", 1568., 150),
    ] {
        let mut s = crate::probe::start(&format!("still-{page}"), true).unwrap();
        s.settings.zoom = zoom;
        s.settings.queue_open = false;
        s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
        let prefix = if page == "long-playlist" {
            "playlist-pick-"
        } else {
            long_songs(&mut s);
            "browse-row-0-"
        };
        let last = s.browse.content.groups[0].rows.len() - 1;
        let list = crate::scene::list(&s);
        let mut rt = crate::shell::app(s).headless_runtime((width, 980.), rune::Env::new(true, 1.));
        for _ in 0..90 {
            rt.step_headless(1. / 60.);
        }
        assert_eq!(rt.presented("browse-head").unwrap().1, 1.);
        for (at, index) in [(530., 12), (0., 0), (100_000., last)] {
            let row = format!("{prefix}{index}");
            rt.update(|s, tx| {
                if index == last {
                    // Finish the page with a song so the last one is in sight.
                    s.browse.content.groups.truncate(1);
                }
                tx.scroll_to_instant(list.clone(), 0., at);
            });
            for _ in 0..45 {
                rt.step_headless(1. / 60.);
            }
            let ([_, start, ..], opacity) = rt.presented(&row).unwrap();
            assert_eq!(opacity, 1.);
            assert!(start >= crate::chrome::HEIGHT);
            for (frames, beside) in [(45, false), (45, true), (7, false), (45, true)] {
                rt.update(|s, _| s.toggle_queue());
                for frame in 0..frames {
                    rt.step_headless(1. / 60.);
                    let delta = if at == 0. {
                        // The top stays at the top so the whole cover shows.
                        assert_eq!(rt.scroll_offset_f64(&list).unwrap().1, 0.);
                        let y = rt.presented("header-cover").unwrap().0[1];
                        (y - crate::chrome::HEIGHT - rt.state.class().lead()).abs()
                    } else {
                        (rt.presented(&row).unwrap().0[1] - start).abs()
                    };
                    assert!(
                        delta <= 1.,
                        "{page} at {width}, {at}, frame {frame}, moved {delta}"
                    );
                }
                if frames == 45 {
                    assert_eq!(rt.presented("browse-head").is_some(), beside);
                }
            }
        }
    }
}

#[cfg(feature = "probe")]
#[test]
fn waiting_covers_use_the_grid_width_even_beside_a_top_result() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for kind in ["Albums", "Artists", "Playlists", "releases"] {
        let start = if kind == "releases" {
            "recorded-playlist"
        } else {
            "search"
        };
        let mut s = crate::probe::start(start, true).unwrap();
        page_sample(&mut s, kind);
        let mut rt = still(s, (3840., 1080.));
        // Let the new filter finish sliding in before reading its edge.
        for _ in 0..30 {
            rt.frame(1. / 60.);
        }
        let [left, _, grid, _] = rt.presented("browse-group-0").unwrap().0;
        let (side, gap) = rows::card_size(rt.state.settings.card_size, grid);
        rt.update(|s, _| preview(s, "waits").unwrap());
        for _ in 0..30 {
            rt.frame(1. / 60.);
        }
        let third = left + 2. * (side + gap);
        assert!(
            rt.elements().iter().any(|e| {
                !e.exiting && e.rect[0] == third && e.rect[2] == side && e.rect[3] == side
            }),
            "{kind} needs its third cover at {third}, side {side}"
        );
    }
}

#[cfg(feature = "probe")]
#[test]
fn search_arrows_keep_the_outline_across_wrapped_filters() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("search", true).unwrap();
    let mut rt = crate::probe::mount(s, (480., 480.));
    rt.update(|_, tx| tx.focus("search-all", true));
    rt.frame(0.);
    rt.settle_all();
    for key in [
        "search-songs",
        "search-albums",
        "search-artists",
        "search-videos",
        "search-playlists",
        "search-podcasts",
        "search-episodes",
    ] {
        type_key(&mut rt, rune::Key::Right, rune::Mods::NONE);
        assert_eq!(rt.presented_focus_key(), Some(key), "on selection");
        wait_for(&mut rt, key, |rt| !rt.state.browse.loading());
        rt.frame(0.1);
        rt.settle_all();
        assert_eq!(rt.presented_focus_key(), Some(key), "after loading");
        rt.update(|_, tx| assert!(tx.focus_visible()));
        let [_, y, _, h] = rt.presented(key).unwrap().0;
        assert!(y + h <= rt.presented("player-bar").unwrap().0[1], "{key}");
    }
    assert_eq!(search_filter(&rt.state), Some(SearchFilter::Episodes));
    type_key(&mut rt, rune::Key::Left, rune::Mods::NONE);
    assert_eq!(rt.presented_focus_key(), Some("search-podcasts"));
}

#[cfg(feature = "probe")]
#[test]
fn search_arrows_start_from_the_filter_chosen_with_the_mouse() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("search", true).unwrap();
    let mut rt = still(s, (1100., 800.));
    rt.click("search-albums");
    rt.frame(0.);
    assert_eq!(search_filter(&rt.state), Some(SearchFilter::Albums));
    assert_eq!(rt.presented_focus_key(), Some("search-albums"), "on click");
    rt.update(|_, tx| assert!(!tx.focus_visible()));
    for key in ["search-albums", "search-artists", "search-videos"] {
        wait_for(&mut rt, key, |rt| !rt.state.browse.loading());
        rt.frame(0.1);
        rt.settle_all();
        assert_eq!(rt.presented_focus_key(), Some(key), "after loading");
        rt.update(|_, tx| assert_eq!(tx.focus_visible(), key != "search-albums"));
        if key != "search-videos" {
            type_key(&mut rt, rune::Key::Right, rune::Mods::NONE);
        }
    }
    assert_eq!(search_filter(&rt.state), Some(SearchFilter::Videos));
    rt.update(|_, tx| assert!(tx.focus_visible()));
}

#[cfg(feature = "probe")]
#[test]
fn search_enter_and_space_keep_the_tab_until_tab_enters_the_results() {
    use rune::Key;
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for press in [Key::Enter, Key::Text(" ".into())] {
        let s = crate::probe::start("search", true).unwrap();
        let mut rt = still(s, (1100., 800.));
        rt.update(|_, tx| tx.focus("search-videos", true));
        rt.frame(0.);
        type_key(&mut rt, press, rune::Mods::NONE);
        assert_eq!(search_filter(&rt.state), Some(SearchFilter::Videos));
        wait_for(&mut rt, "videos", |rt| !rt.state.browse.loading());
        rt.frame(0.1);
        assert_eq!(rt.presented_focus_key(), Some("search-videos"));
        type_key(&mut rt, Key::Tab, rune::Mods::NONE);
        assert_eq!(rt.presented_focus_key(), Some("browse-row-0-0"));
    }
}

#[cfg(feature = "probe")]
#[test]
fn search_keeps_even_an_empty_answer_but_never_an_unfinished_one() {
    let mut s = crate::probe::start("search", true).unwrap();
    preview(&mut s, "empty").unwrap();
    select_filter(&mut s, SearchFilter::Albums);
    assert!(s.browse.loading());
    select_filter(&mut s, SearchFilter::All);
    assert!(!s.browse.loading());
    assert!(s.browse.content.groups.is_empty());
    select_filter(&mut s, SearchFilter::Albums);
    assert!(s.browse.loading());
}

#[cfg(feature = "probe")]
#[test]
fn playlist_change_survives_search_back_and_filter_switches() {
    let mut s = crate::probe::start("search", true).unwrap();
    let list = s
        .transport
        .catalog
        .fixtures()
        .unwrap()
        .library_playlists()
        .unwrap()
        .remove(0);
    let answer = || {
        let mut data = Content::single(Rows::Cards(vec![HomeItem::Playlist(list.clone())]));
        data.top = Some(HomeItem::Playlist(list.clone()));
        data
    };
    s.browse.content = answer();
    s.browse
        .search_tabs
        .push((SearchFilter::Playlists, answer()));
    open(&mut s, Detail::Playlist(list.id.clone()));
    crate::probe::wait(&mut s, perf_ready).unwrap();
    s.browse.renamed(&list.id, &list.title, "Changed");
    s.back();
    for filter in [SearchFilter::All, SearchFilter::Playlists] {
        select_filter(&mut s, filter);
        let data = &s.browse.content;
        assert!(matches!(&data.top, Some(HomeItem::Playlist(p)) if p.title == "Changed"));
        assert!(matches!(&data.groups[0].rows, Rows::Cards(items)
            if matches!(&items[0], HomeItem::Playlist(p) if p.title == "Changed")));
    }
    open(&mut s, Detail::Playlist(list.id.clone()));
    s.browse.saves.edit(&list.id.0, None);
    s.playlist_deleted(&list.id);
    assert_eq!(s.page, Page::Search);
    for filter in [SearchFilter::Playlists, SearchFilter::All] {
        select_filter(&mut s, filter);
        assert!(s.browse.content.top.is_none() && s.browse.cards_here().is_empty());
    }
}

#[cfg(feature = "probe")]
#[test]
fn playlist_change_does_not_queue_the_refreshed_tail_twice() {
    use featherplay_controller::controller::Action as Sent;
    let mut s = crate::probe::start("playlist", true).unwrap();
    s.browse.edit_order(|p| {
        p.tracks[1] = p.tracks[0].clone();
        Some(())
    });
    let mut first = playlist(&s).unwrap().clone();
    let expected = first.tracks.clone();
    let rest = PlaylistPart::More {
        tracks: first.tracks.split_off(2),
        entries: first.entries.split_off(2),
        added: vec![],
        gone: 0,
        gone_at: vec![],
    };
    let mut actions = s.transport.capture_actions();
    s.browse.forget_playlist(&first.summary.id);
    refresh_playlist(&mut s);
    let visit = s.browse.generation;
    let source = playlist_source(&s).unwrap();
    s.browse.pick(0, 0).activate(&mut s, Action::Play);
    for part in [PlaylistPart::First(Box::new(first)), rest] {
        receive(&mut s, visit, source.clone(), Update::Part(part));
    }
    let queued: Vec<_> = std::iter::from_fn(|| actions.try_recv().ok())
        .flat_map(|action| match action {
            Sent::QueueFrom(
                QueueAction::PlayFrom { tracks, .. } | QueueAction::Extend { tracks, .. },
                ..,
            ) => tracks,
            _ => vec![],
        })
        .collect();
    assert_eq!(queued.len(), expected.len());
    assert_eq!(queued, expected);
}

#[cfg(feature = "probe")]
#[test]
fn a_fresh_row_fills_in_the_missing_heart_of_the_restored_song() {
    use featherplay_controller::controller::UiEvent;
    use featherplay_core::model::LikeStatus::{Indifferent, Like};

    let mut s = crate::probe::start("still-playlist", true).unwrap();
    let mut list = playlist(&s).unwrap().clone();
    list.tracks[0].like = Like;
    let mut restored = list.tracks[0].clone();
    restored.clear_account_data();
    list.tracks[1].like = Like;
    let mut second = list.tracks[1].clone();
    second.clear_account_data();
    let mut player = s.player.clone().unwrap();
    player.current = Some(restored);
    player.upcoming = vec![second.clone()].into();
    s.event(UiEvent::Player(player.clone()));
    assert_eq!(s.current().unwrap().like, Indifferent);

    refresh(&mut s);
    let source = playlist_source(&s).unwrap();
    let generation = s.browse.generation;
    let update = Update::Part(PlaylistPart::First(Box::new(list)));
    receive(&mut s, generation, source, update);
    assert_eq!(s.current().unwrap().like, Like);
    assert_eq!(
        s.player.as_ref().unwrap().current.as_ref().unwrap().like,
        Indifferent
    );
    s.event(UiEvent::Player(player.clone()));
    assert_eq!(s.current().unwrap().like, Like, "next progress update");
    player.current = Some(second);
    player.upcoming = Vec::new().into();
    s.event(UiEvent::Player(player));
    assert_eq!(s.current().unwrap().like, Like, "next song");
    s.event(UiEvent::Identity(featherplay_ytm::Identity::default()));
    assert_eq!(s.current().unwrap().like, Indifferent, "another account");
}

#[cfg(feature = "probe")]
#[test]
fn a_refreshed_song_can_replace_a_confirmed_rating_but_not_a_pending_one() {
    use crate::menus;
    use featherplay_core::model::LikeStatus::{Dislike, Indifferent, Like};
    let mut s = crate::probe::start("playlist", true).unwrap();
    let mut list = playlist(&s).unwrap().clone();
    let id = list.tracks[0].id.clone();
    let send = |s: &mut State, list: &Playlist| {
        let source = playlist_source(s).unwrap();
        let update = Update::Part(PlaylistPart::First(Box::new(list.clone())));
        receive(s, s.browse.generation, source, update);
        let track = playlist(s).unwrap().tracks[0].clone();
        assert_eq!(track.title, list.tracks[0].title);
        s.open_track_menu(track.clone(), playlist_source(s).unwrap());
        let shown = menus::rating(s, &track);
        menus::close(s);
        shown
    };
    refresh(&mut s);
    menus::confirm_rating(&mut s, &id, Like);
    list.tracks[0].like = Dislike;
    assert_eq!(send(&mut s, &list), Like, "the read predates the write");
    refresh(&mut s);
    list.tracks[0].like = Indifferent;
    list.tracks[0].like_known = false;
    assert_eq!(send(&mut s, &list), Like, "a sparse copy");
    refresh(&mut s);
    list.tracks[0].like = Dislike;
    list.tracks[0].title = "Renamed".into();
    assert_eq!(send(&mut s, &list), Dislike);
    let _sent = s.transport.capture_actions();
    assert!(s.rate(&list.tracks[0], Like, s.source()));
    refresh(&mut s);
    assert_eq!(send(&mut s, &list), Like);
    s.event(featherplay_controller::controller::UiEvent::RatingResult(
        id, None,
    ));
    assert_eq!(menus::rating(&s, &list.tracks[0]), Dislike);
    refresh(&mut s);
    list.tracks[0].like = Indifferent;
    list.tracks[0].like_known = true;
    assert_eq!(
        send(&mut s, &list),
        Indifferent,
        "explicitly cleared elsewhere"
    );
}

fn recordings() -> Source {
    Source::Fixtures(Arc::new(Fixtures::load_set(FixtureSet::Recorded).unwrap()))
}

/// The key of row `i` of a list whose keys are its rows' own.
pub(crate) fn nth(rt: &rune::Runtime<State>, list: &str, i: usize) -> Option<String> {
    let rows = rt.elements().into_iter().filter(|e| !e.exiting);
    let mut keys = rows.filter_map(|e| e.key.filter(|key| key.starts_with(list)));
    keys.nth(i)
}

/// What is looked for in the list.
#[cfg(feature = "probe")]
pub(crate) fn words(s: &State) -> &str {
    &s.browse.order.find.text
}

/// What a page has beside its rows has moved up by one place.
#[cfg(feature = "probe")]
pub(crate) fn turned(s: &mut State) {
    let content = &mut s.browse.content;
    let artists = content.frequent.len().min(1);
    content.frequent.rotate_left(artists);
    for group in &mut content.groups {
        if let Rows::Cards(items) = &mut group.rows {
            let one = items.len().min(1);
            items.rotate_left(one);
        }
    }
}

/// The songs of a playlist have moved up by one place, in the same list.
#[cfg(feature = "probe")]
pub(crate) fn moved_up(s: &mut State) {
    s.browse.edit_order(|p| {
        p.tracks.rotate_left(1);
        p.entries.rotate_left(1);
        Some(())
    });
}

/// The app in a window of this size, drawn once.
#[cfg(feature = "probe")]
pub(crate) fn window(s: State, size: (f32, f32)) -> rune::Runtime<State> {
    let mut rt = crate::shell::app(s).headless_runtime(size, rune::Env::new(true, 1.));
    rt.frame(0.);
    rt
}

/// The same without movement.
#[cfg(feature = "probe")]
pub(crate) fn still(s: State, size: (f32, f32)) -> rune::Runtime<State> {
    let mut rt = crate::shell::app(s).headless_runtime(size, rune::Env::new(true, 1.));
    rt.set_system_reduced_motion(true);
    rt.frame(0.);
    rt
}

/// The open page waits for its rows.
#[cfg(feature = "probe")]
pub(crate) fn unread(s: &mut State) {
    s.browse.content = Default::default();
    s.browse.task = Some(s.transport.runtime.spawn(std::future::pending()));
}

/// The open playlist is someone else's, and nobody is signed in.
#[cfg(feature = "probe")]
pub(crate) fn signed_out(s: &mut State) {
    s.signed_in = false;
    crate::home::reset(s);
    let Rows::Playlist(page) = &mut s.browse.content.groups[0].rows else {
        unreachable!()
    };
    (page.saved, page.summary.owned, page.editable) = (None, false, false);
}

#[cfg(feature = "probe")]
pub(crate) fn type_key(rt: &mut rune::Runtime<State>, key: rune::Key, mods: rune::Mods) {
    crate::probe::tap(rt, rune::KeyEvent { key, mods });
    rt.frame(0.1);
}

/// Enough distinct songs for a row in the middle to scroll under the player.
#[cfg(feature = "probe")]
pub(crate) fn long_songs(s: &mut State) {
    let b = &mut s.browse;
    let rows = &mut b.content.groups[0].rows;
    let songs = rows
        .tracks()
        .unwrap()
        .iter()
        .cycle()
        .take(40)
        .enumerate()
        .map(|(i, t)| {
            let mut t = t.clone();
            t.id.0 = format!("fixture-{i}");
            t
        })
        .collect();
    *rows = data::tracks(songs);
    b.order.rebuild(&b.content);
}

/// Leave the row focused and mounted, but hidden behind the player.
#[cfg(feature = "probe")]
pub(crate) fn behind_bar(rt: &mut rune::Runtime<State>, list: &str, name: &str, slot: &str) -> f32 {
    rt.update(|_, tx| tx.scroll_key_center_at(slot, 200.));
    rt.frame(0.);
    rt.update(|_, tx| tx.focus(name, true));
    rt.frame(0.1);
    rt.update(|_, tx| tx.request_poll());
    rt.frame(0.1);
    rt.settle_all();
    assert_eq!(rt.presented_focus_key(), Some(name));
    let bar = rt.presented("player-bar").unwrap().0[1];
    let [_, y, _, h] = rt.presented(name).unwrap().0;
    let scroll = rt.scroll_offset_f64(list).unwrap().1 as f32;
    rt.update(|_, tx| tx.scroll_to_instant(list, 0., (scroll + y + h * 0.5 - bar).max(0.)));
    rt.frame(0.);
    rt.settle_all();
    let row = rt.presented(name).unwrap().0;
    assert!(
        row[1] + row[3] > bar,
        "{name} at {row:?} above {bar}, was {y}, scroll {scroll} -> {:?}",
        rt.scroll_offset_f64(list)
    );
    bar
}

/// The Library on this tab, once all of it is there.
#[cfg(feature = "probe")]
pub(crate) fn opened(tab: &str) -> rune::Runtime<State> {
    let mut rt = still(crate::probe::start("library", true).unwrap(), (1280., 900.));
    rt.click(&format!("library-{tab}"));
    wait_for(&mut rt, tab, |rt| perf_ready(&rt.state) == Ok(true));
    rt.frame(0.25);
    rt
}

#[cfg(feature = "probe")]
pub(crate) fn absent_after_refresh(s: &mut State, id: &str) {
    let list = featherplay_store::LibraryList::Playlists;
    let mut items = Vec::new();
    s.browse
        .saves
        .mend_kind(list, &mut items, std::time::Instant::now(), true);
    crate::home::library(&mut s.home, &items, list);
    assert!(s.home.sidebar_playlist(id).is_none());
    assert!(
        !s.home
            .destinations()
            .unwrap()
            .rows
            .iter()
            .any(|r| r.id.0 == id)
    );
    assert!(!crate::playlists::made(s, id));
}

#[cfg(feature = "probe")]
#[track_caller]
pub(crate) fn wait_for(
    rt: &mut rune::Runtime<State>,
    what: &str,
    ready: impl Fn(&rune::Runtime<State>) -> bool,
) {
    use std::time::{Duration, Instant};

    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready(rt) {
        assert!(
            !rt.state.quit && Instant::now() < deadline,
            "waiting for {what} on {:?}",
            rt.state.page
        );
        std::thread::park_timeout(Duration::from_millis(5));
        rt.frame(0.005);
    }
}

/// The library's albums, as many as asked for and each with its own cover.
#[cfg(feature = "probe")]
pub(crate) fn open_albums(s: &mut State, count: usize) {
    s.navigate_with(Page::Library, |b| b.tab = Tab::Albums);
    crate::probe::wait(s, perf_ready).unwrap();
    let Rows::Cards(cards) = &mut s.browse.content.groups[0].rows else {
        panic!("no albums");
    };
    *cards = (cards.iter().cloned().cycle().take(count).enumerate())
        .map(|(n, mut item)| {
            if let HomeItem::Album(album) = &mut item {
                album.id = AlbumId(format!("album-{n}"));
                album.thumbnail = Some(format!("https://lh3.googleusercontent.com/album-{n}"));
            }
            item
        })
        .collect();
    s.browse.order.rebuild(&s.browse.content);
}

#[cfg(feature = "probe")]
#[test]
fn long_lists_mount_the_next_half_screen_of_covers() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (page, prefix) in [
        ("still-long-playlist", "playlist-pick-"),
        ("still-home", "card-album-"),
    ] {
        let mut s = crate::probe::start(page, true).unwrap();
        if page == "still-home" {
            open_albums(&mut s, 480);
        }
        let mut rt = still(s, (2560., 1440.));
        rt.settle_all();
        let key = crate::scene::list(&rt.state);
        // Let the first rows mount before measuring the scrolling window.
        for offset in [0., 3000.] {
            rt.update(|_, tx| tx.scroll_to_instant(key.clone(), 0., offset));
            rt.frame(0.);
            rt.settle_all();
        }
        assert_eq!(rt.scroll_offset_f64(&key).unwrap().1, 3000.);
        let [_, top, _, height] = rt.presented(&key).unwrap().0;
        let ahead = rt.elements().into_iter().any(|e| {
            let [_, y, _, h] = e.rect;
            e.key.as_deref().is_some_and(|k| k.starts_with(prefix)) && y + h >= top + 1.5 * height
        });
        assert!(ahead, "{prefix} covers are requested too late");
    }
}

#[cfg(feature = "probe")]
#[test]
fn two_line_titles_keep_a_long_first_word_inside_their_column() {
    use rune::tooling::HeadlessScopeGuard;

    let _scope = HeadlessScopeGuard::enter();
    // The short second word fits on its own. Checking only the last line
    // would leave the first word running across the rest of the page.
    let title = format!("{} Mix", "W".repeat(80));
    for page in ["still-home", "album"] {
        let mut s = crate::probe::start(page, true).unwrap();
        s.settings.zoom = 150;
        if page == "still-home" {
            let track = s.player.as_mut().unwrap().current.as_mut().unwrap();
            track.title.clone_from(&title);
            s.player
                .as_mut()
                .unwrap()
                .queue
                .playing_from
                .label
                .clone_from(&title);
        } else {
            s.browse.content.title.clone_from(&title);
        }
        let rt = window(s, (860., 900.));
        let heading = rt
            .elements()
            .into_iter()
            .find(|e| e.wrap && e.text.as_deref() == Some(title.as_str()))
            .expect("full title on the two-line heading");
        assert!(heading.text_cut, "{page} should elide the title");
        let [width, _] = heading.text_size.unwrap();
        assert!(width <= heading.rect[2] + 1., "{page} text width {width}");
    }
}

#[cfg(feature = "probe")]
#[test]
fn a_refused_removal_restores_the_selected_occurrence_without_a_network_read() {
    use featherplay_controller::controller::{
        Action, PendingRemovalState, PlaylistAction, PlaylistEvent, UiEvent,
    };
    use rune::tooling::HeadlessScopeGuard;
    use std::time::Duration;

    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("playlist", true).unwrap();
    let Rows::Playlist(list) = &mut s.browse.content.groups[0].rows else {
        panic!("expected the editable demo playlist");
    };
    list.tracks[1] = list.tracks[0].clone();
    list.added = (0..list.tracks.len() as u64).map(Some).collect();
    let before = list.clone();
    let revision = s.browse.order.revision;
    crate::playlists::pick(&mut s, 1, revision, rune::Mods::NONE);
    let mut rt = window(s, (1280., 900.));
    rt.frame(0.25);
    assert!(crate::playlists::selected(&rt.state, 1));
    rt.click("playlist-tools");
    assert!(
        rt.find("playlist-remove").is_some(),
        "missing removal action for selected duplicate"
    );
    // Fixture writes always succeed. Capture the real request and deliver
    // the controller's pending and failed events for that same operation.
    let mut actions = rt.state.transport.capture_actions();
    rt.click("playlist-remove");
    rt.state.transport.restore_actions();
    let Ok(Action::PlaylistFrom(
        PlaylistAction::Remove {
            id,
            playlist: target,
            items,
        },
        source,
    )) = actions.try_recv()
    else {
        panic!("Remove did not submit the selected occurrence");
    };
    let s = &mut rt.state;
    assert!(s.transport.catalog.accepts_write(&source));
    assert_eq!(target, before.summary.id);
    assert_eq!(items.len(), 1);
    assert_eq!(Some(&items[0].entry), before.entries[1].as_ref());
    s.transport
        .catalog
        .removing(id, &target, vec![items[0].entry.clone()]);
    s.event(UiEvent::Playlist(PlaylistEvent::PendingRemoval(Some(
        PendingRemovalState {
            id,
            playlist: target.clone(),
            count: 1,
            hold: Duration::from_secs(30),
        },
    ))));
    let mut left = before.clone();
    left.tracks.remove(1);
    left.entries.remove(1);
    left.added.remove(1);
    assert_eq!(playlist(s), Some(left.as_ref()));
    assert!(
        !crate::playlists::selected(s, 1),
        "selection moved to the next song"
    );
    s.event(UiEvent::Playlist(PlaylistEvent::PendingRemoval(None)));
    s.transport.catalog.removal_back(id);
    s.event(UiEvent::Playlist(PlaylistEvent::RemovalFinished {
        id,
        playlist: target,
        items,
        error: Some(ApiError::Network("offline".into())),
    }));
    assert!(s.browse.task.is_none(), "rollback must work while offline");
    assert_eq!(playlist(s), Some(before.as_ref()));
    let expected = s
        .tr("{} Check the connection, then try again.")
        .replace("{}", &s.tr("Couldn't remove the songs."));
    assert_eq!(
        s.said(),
        Some(format!("{}. {expected}", before.summary.title))
    );
}

#[cfg(feature = "probe")]
#[test]
fn active_library_tab_refresh_keeps_the_scrolled_list() {
    use rune::tooling::HeadlessScopeGuard;

    let _scope = HeadlessScopeGuard::enter();
    // The recorded catalogue has enough liked songs to scroll.
    let s = crate::probe::start("recorded-playlist", true).unwrap();
    let mut rt = window(s, (1280., 800.));
    rt.update(|s, _| library(s));
    rt.frame(0.25);
    rt.click("library-songs");
    wait_for(&mut rt, "liked songs", |rt| {
        perf_ready(&rt.state) == Ok(true)
    });
    rt.frame(0.25);
    let key = |s: &State| format!("browse-{}", s.browse.visit);
    let offset = |rt: &rune::Runtime<State>| rt.scroll_offset_f64(&key(&rt.state)).unwrap().1;
    rt.update(|s, tx| tx.scroll_to_instant(key(s), 0., 240.));
    rt.frame(0.25);
    let before = offset(&rt);
    assert!(before > 0.);
    let generation = rt.state.browse.generation;
    let rows = rt.state.browse.content.groups[0].rows.len();

    rt.click("library-songs");
    assert_ne!(rt.state.browse.generation, generation);
    assert_eq!(rt.state.browse.content.groups[0].rows.len(), rows);
    assert_eq!(offset(&rt), before, "the refresh moved the list");
    wait_for(&mut rt, "fresh liked songs", |rt| {
        perf_ready(&rt.state) == Ok(true)
    });
    rt.frame(0.25);
    assert_eq!(offset(&rt), before, "the fresh result moved the list");

    let tools = rt.presented("library-tools").unwrap().0;
    rt.click("library-podcasts");
    wait_for(&mut rt, "podcasts", |rt| perf_ready(&rt.state) == Ok(true));
    rt.frame(0.25);
    assert!(
        offset(&rt) < before,
        "another kind should start at its first row"
    );
    assert_eq!(rt.presented("library-tools").unwrap().0, tools);
}

/// The arrows bring each card clear of the tools above and the player bar
/// below, with the last added album beside the cards and without it.
#[cfg(feature = "probe")]
#[test]
fn the_arrows_keep_a_card_clear_of_the_tools_and_the_bar() {
    use rune::{Key, Runtime, tooling::HeadlessScopeGuard};

    const RING: f32 = 4.;
    let _scope = HeadlessScopeGuard::enter();
    for width in [480., 1100.] {
        let s = crate::probe::start("still-library", true).unwrap();
        let mut rt = still(s, (width, 600.));
        rt.settle_all();
        let beside = rt.presented("last-added").unwrap().0[0] > width * 0.5;
        assert_eq!(beside, width > 1000.);
        let card = |rt: &Runtime<State>, focused: bool| {
            let mut all = rt.elements().into_iter();
            all.find(|e| {
                let key = e.key.as_deref().unwrap_or_default();
                key.starts_with("card-") && (e.focused || !focused)
            })
        };
        let first = card(&rt, false).unwrap().key.unwrap();
        rt.update(|_, tx| tx.focus(first, true));
        rt.frame(0.);
        let bar = rt.presented("player-bar").unwrap().0[1];
        for key in [Key::Down, Key::Up] {
            let mut last = String::new();
            let mut steps = 0;
            loop {
                rt.key(key.clone().into());
                rt.key_up(key.clone().into());
                rt.frame(0.);
                rt.settle_all();
                // Down stays on the last row, Up goes on to the tools.
                let Some(at) = card(&rt, true) else { break };
                let name = at.key.unwrap();
                if name == last {
                    break;
                }
                let [_, tools, _, high] = rt.presented("library-tools").unwrap().0;
                let (top, foot) = (at.rect[1], at.rect[1] + at.rect[3]);
                assert!(
                    top - RING >= tools + high && foot + RING <= bar,
                    "{key:?} at {width}: {name} is from {top} to {foot}"
                );
                last = name;
                steps += 1;
            }
            assert!(steps > 3, "{key:?} at {width} went {steps} rows");
        }
    }
}

/// What was liked, saved or deleted elsewhere since a list was read shows up on
/// the way back to it, on its own page and in All. Until then the old rows are
/// there, and those in sight stay where they are.
#[cfg(feature = "probe")]
#[test]
fn a_kept_list_is_shown_at_once_and_read_again() {
    use rune::{Runtime, tooling::HeadlessScopeGuard};

    fn drop_first(rows: &mut Rows) {
        match rows {
            Rows::Cards(items) => drop(items.remove(0)),
            Rows::Tracks(tracks) => drop(Arc::make_mut(tracks).remove(0)),
            _ => panic!("not a list of the Library"),
        }
    }
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("recorded-playlist", true).unwrap();
    let mut rt = window(s, (1280., 800.));
    let go = |rt: &mut Runtime<State>, tab: Tab| {
        // The answer waits in the queue until the next frame.
        let mut shown = 0;
        rt.update(|s, _| {
            select_library(s, tab);
            let group = Tab::SHELVES.iter().position(|t| *t == Tab::Albums).unwrap();
            let group = if tab == Tab::All { group } else { 0 };
            let groups = &s.browse.content.groups;
            shown = groups.get(group).map_or(0, |g| g.rows.len());
        });
        wait_for(rt, "a list", |rt| perf_ready(&rt.state) == Ok(true));
        rt.frame(0.25);
        shown
    };
    let count =
        |rt: &Runtime<State>, group: usize| rt.state.browse.content.groups[group].rows.len();
    rt.update(|s, _| library(s));
    wait_for(&mut rt, "All", |rt| perf_ready(&rt.state) == Ok(true));
    go(&mut rt, Tab::Liked);
    let songs = count(&rt, 0);
    go(&mut rt, Tab::Albums);
    let albums = count(&rt, 0);

    let stale = |rt: &mut Runtime<State>, tab: Tab| {
        let kept = &mut rt.state.browse.kept;
        drop_first(&mut kept.iter_mut().find(|(t, _)| *t == tab).unwrap().1);
    };
    stale(&mut rt, Tab::Liked);
    assert_eq!(go(&mut rt, Tab::Liked), songs - 1, "not shown at once");
    assert_eq!(count(&rt, 0), songs, "the new song is missing");
    stale(&mut rt, Tab::Albums);
    assert_eq!(go(&mut rt, Tab::All), albums - 1, "not shown at once");
    let group = Tab::SHELVES.iter().position(|t| *t == Tab::Albums).unwrap();
    assert_eq!(count(&rt, group), albums, "the new album is missing in All");

    go(&mut rt, Tab::Playlists);
    let lists = count(&rt, 0);
    let gone = match &rt.state.browse.content.groups[0].rows {
        Rows::Cards(items) => match &items[0] {
            HomeItem::Playlist(p) => p.id.clone(),
            _ => panic!("not a playlist"),
        },
        _ => panic!("not cards"),
    };
    go(&mut rt, Tab::Albums);
    rt.update(|s, _| s.playlist_deleted(&gone));
    let shown = go(&mut rt, Tab::Playlists);
    assert_eq!(shown, lists - 1, "a deleted playlist came back");

    // One more comes in above what is in sight.
    go(&mut rt, Tab::Liked);
    rt.update(|s, tx| {
        drop_first(&mut s.browse.content.groups[0].rows);
        s.browse.reorder();
        tx.scroll_to_instant(format!("browse-{}", s.browse.visit), 0., 600.);
    });
    rt.frame(0.25);
    let titles = |rt: &Runtime<State>| {
        let tracks = rt.state.browse.content.groups[0].rows.tracks().unwrap();
        let named: Vec<_> = tracks.iter().map(|t| t.title.clone()).collect();
        let all = rt.elements();
        let seen = all.iter().filter(|e| (200. ..600.).contains(&e.rect[1]));
        seen.filter_map(|e| Some((e.text.clone()?, e.rect[1])))
            .filter(|(text, _)| named.contains(text))
            .collect::<Vec<_>>()
    };
    let before = titles(&rt);
    assert!(before.len() > 3, "{before:?}");
    rt.update(|s, _| refresh(s));
    wait_for(&mut rt, "the songs", |rt| perf_ready(&rt.state) == Ok(true));
    rt.frame(0.25);
    assert_eq!(count(&rt, 0), songs);
    assert_eq!(titles(&rt), before, "the rows in sight moved");
}

#[cfg(feature = "probe")]
#[test]
fn late_library_kinds_follow_the_card_in_sight() {
    use rune::tooling::HeadlessScopeGuard;
    let _scope = HeadlessScopeGuard::enter();
    for (width, list) in [(480., false), (1100., true), (2560., false)] {
        let mut s = crate::probe::start("library", true).unwrap();
        s.settings.library_list_view = list;
        let mut groups = std::mem::take(&mut s.browse.content.groups);
        let mut artists = groups.remove(2).rows;
        let Rows::Cards(items) = &mut artists else {
            panic!()
        };
        let mut last = items[0].clone();
        let HomeItem::Artist(artist) = &mut last else {
            panic!()
        };
        artist.id.0 = "another-artist".into();
        items.push(last);
        let key = format!("card-{}", card_id(items.last().unwrap()));
        let albums = groups.remove(1).rows;
        let playlists = groups.remove(0).rows;
        s.browse.content = s.browse.shelves();
        s.browse.reorder();
        s.browse.task = Some(s.transport.runtime.spawn(std::future::pending()));
        let mut rt = window(s, (width, 540.));
        rt.set_system_reduced_motion(list);
        for _ in 0..35 {
            rt.frame(1. / 60.);
        }
        assert!(rt.presented("library-cards").is_none());
        assert!(rt.presented("library-last").is_none());
        assert_eq!(rt.presented("library-waiting").unwrap().1, 1.);
        let send = |s: &mut State, update| {
            let (generation, source) = (s.browse.generation, s.source());
            receive(s, generation, source, update);
        };
        rt.update(|s, _| send(s, Update::Shelf(2, Content::single(artists))));
        for _ in 0..35 {
            rt.frame(1. / 60.);
        }
        if width == 480. {
            let scroll = crate::scene::list(&rt.state);
            rt.update(|_, tx| tx.scroll_to_instant(scroll.clone(), 0., 200.));
            rt.frame(0.);
            assert!(rt.scroll_offset_f64(&scroll).unwrap().1 > 0.);
        }
        rt.update(|_, tx| tx.focus(key.clone(), true));
        rt.frame(0.);
        rt.settle_all();
        let before = rt.presented(&key).unwrap().0;
        for update in [
            Update::Shelf(1, Content::single(albums)),
            Update::Shelf(0, Content::single(playlists)),
            Update::ShelfFailed(3, ApiError::Network("offline".into())),
            Update::End(Err(ApiError::Network("offline".into()))),
        ] {
            rt.update(|s, _| send(s, update));
            for _ in 0..24 {
                rt.frame(1. / 60.);
                assert_eq!(rt.presented_focus_key(), Some(key.as_str()));
                assert_eq!(rt.presented(&key).unwrap().0, before, "{width}");
            }
        }
        assert!(rt.presented("library-waiting").is_none());
        rt.update(|s, _| {
            retry_shelves(s);
            assert_eq!(
                s.browse
                    .content
                    .groups
                    .iter()
                    .map(|g| g.fill.pending())
                    .collect::<Vec<_>>(),
                [false, false, false, true]
            );
        });
    }
}

#[cfg(feature = "probe")]
#[test]
fn a_cached_empty_kind_is_quiet_until_a_live_answer_changes_it() {
    let mut s = crate::probe::start("library", true).unwrap();
    let artists = s.browse.content.groups.remove(2).rows;
    s.browse.content = s.browse.shelves();
    s.browse.task = Some(s.transport.runtime.spawn(std::future::pending()));
    let (generation, source) = (s.browse.generation, s.source());
    let mut empty = Content::single(Rows::Cards(vec![]));
    empty.preview = true;
    receive(&mut s, generation, source.clone(), Update::Shelf(2, empty));
    assert_eq!(s.browse.content.groups[2].fill, Fill::Refreshing);
    s.browse.keep_lists();
    s.browse.content = s.browse.shelves();
    assert_eq!(s.browse.content.groups[2].fill, Fill::Refreshing);
    assert_eq!(s.browse.content.groups[1].fill, Fill::Waiting);
    receive(
        &mut s,
        generation,
        source,
        Update::Shelf(2, Content::single(artists)),
    );
    let group = &s.browse.content.groups[2];
    assert_eq!(group.fill, Fill::Ready);
    assert_ne!(group.rows.len(), 0);
}

#[cfg(feature = "probe")]
#[test]
fn library_refresh_ignores_late_errors_and_only_clears_rows_on_auth_failure() {
    let mut s = crate::probe::start("library", true).unwrap();
    let rows = s.browse.content.groups[0].rows.len();
    let source = s.source();
    // Deliver errors before draining the fixture replies from the UI queue.
    refresh(&mut s);
    let stale = s.browse.generation;
    refresh(&mut s);
    let current = s.browse.generation;
    let expired = || Update::End(Err(ApiError::AuthExpired));
    receive(&mut s, stale, source.clone(), expired());
    assert!(s.browse.error.is_none() && s.browse.task.is_some());

    let offline = Update::End(Err(ApiError::Network("offline".into())));
    receive(&mut s, current, source.clone(), offline);
    assert!(matches!(s.browse.error, Some(ApiError::Network(_))));
    assert_eq!(s.browse.content.groups[0].rows.len(), rows);

    refresh(&mut s);
    let consent = Update::End(Err(ApiError::ConsentRequired));
    let check = s.browse.generation;
    receive(&mut s, check, source.clone(), consent);
    assert_eq!(s.browse.error, Some(ApiError::ConsentRequired));
    assert_eq!(s.browse.content.groups[0].rows.len(), rows);

    refresh(&mut s);
    assert!(s.browse.error.is_none());
    let retry = s.browse.generation;
    receive(&mut s, retry, source, expired());
    assert!(matches!(s.browse.error, Some(ApiError::AuthExpired)));
    assert!(s.browse.content.groups.is_empty());
}

#[cfg(feature = "probe")]
#[test]
fn consent_on_a_later_library_page_keeps_the_rows_and_browser_action() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for tab in [Tab::Playlists, Tab::All] {
        let mut s = crate::probe::start("library", true).unwrap();
        let rows = s.browse.content.groups[0].rows.len();
        assert!(rows > 0);
        select_library(&mut s, tab);
        let (visit, source) = (s.browse.generation, s.source());
        let mut short = Content::single(Rows::Cards(vec![]));
        short.partial = true;
        short.consent_required = true;
        let (update, result) = if tab == Tab::All {
            (
                Update::Shelf(0, short),
                Err(ApiError::Network("offline".into())),
            )
        } else {
            (Update::Loaded(short), Ok(()))
        };
        receive(&mut s, visit, source.clone(), update);
        receive(&mut s, visit, source, Update::End(result));
        assert_eq!(s.browse.content.groups[0].rows.len(), rows);
        let rt = still(s, (1100., 760.));
        assert!(rt.find("review-consent").is_some(), "{tab:?}");
    }
}

#[cfg(feature = "probe")]
#[test]
fn session_check_offers_the_matching_library_action() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (error, title, action, label) in [
        (
            ApiError::AuthExpired,
            "Your session has ended",
            "browse-login",
            "Sign in",
        ),
        (
            ApiError::ConsentRequired,
            crate::home::CONSENT,
            "review-consent",
            "Open in browser",
        ),
        (
            ApiError::Network("API error code 403".into()),
            crate::home::REFUSED,
            "browse-retry",
            "Try again",
        ),
        (
            ApiError::Network("offline".into()),
            "Can't reach the music service",
            "browse-retry",
            "Try again",
        ),
    ] {
        let mut s = crate::probe::start("library", true).unwrap();
        s.browse.finish_visit();
        s.browse.error = Some(error);
        let mut rt = still(s, (480., 700.));
        for width in [480., 1100.] {
            rt.set_viewport((width, 700.), 1.);
            rt.frame(0.25);
            assert!(rt.find(action).is_some(), "{action}");
            for text in [title, label] {
                assert!(
                    rt.elements()
                        .iter()
                        .any(|e| e.text.as_deref() == Some(text)),
                    "{text}"
                );
            }
        }
        rt.click(action);
        match action {
            "browse-login" => {
                assert_eq!(rt.state.page, Page::Account);
                rt.frame(0.25);
                assert!(rt.find("account-methods").is_some());
            }
            "review-consent" => assert_eq!(rt.state.page, Page::Library),
            _ => assert!(rt.state.browse.error.is_none()),
        }
    }
}

#[cfg(feature = "probe")]
#[test]
fn playlist_removal_and_undo_keep_the_viewport_and_refresh_row_actions() {
    use rune::tooling::HeadlessScopeGuard;

    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("long-playlist", true).unwrap();
    s.browse
        .edit_order(|p| {
            p.entries = (0..p.tracks.len())
                .map(|i| Some(EntryId(i.to_string())))
                .collect();
            p.added.clear();
            Some(())
        })
        .unwrap();
    let mut rt = window(s, (1280., 900.));
    let list = crate::scene::list(&rt.state);
    let (x, y) = rt.find("header-cover").unwrap();
    rt.wheel_event(rune::WheelEvent::new(0., -60.).at(x, y).ticks(Some(-1.)));
    rt.frame(0.);
    rt.frame(0.25);
    assert!(
        rt.scroll_offset_f64(&list).unwrap().1 > 0.,
        "wheel over the cover"
    );
    rt.update(|s, tx| tx.scroll_to_instant(format!("browse-{}", s.browse.visit), 0., 5600.));
    rt.frame(0.25);
    // The page has risen into place.
    rt.frame(0.5);
    let row = "playlist-pick-100";
    let (_, y) = rt.find(row).expect("row 100 visible");
    for undo in [false, true] {
        let old = Pick {
            generation: rt.state.browse.generation,
            revision: rt.state.browse.order.revision,
            group: 0,
            index: 100,
        };
        rt.update(|s, _| {
            if undo {
                assert!(s.browse.restore_removal(1));
            } else {
                s.browse.remove_picked(1, &[100]);
            }
        });
        rt.frame(0.);
        rt.frame(0.25);
        assert_eq!(rt.find(row).map(|p| p.1), Some(y), "undo={undo}");
        assert!(!rt.state.browse.current(old));
        let entry = if undo { "100" } else { "101" };
        assert_eq!(
            playlist(&rt.state).unwrap().entries[100],
            Some(EntryId(entry.into()))
        );
        rt.click(row);
        assert!(crate::playlists::selected(&rt.state, 100));
        rt.frame(0.25);
        let (_, actions) = rt.find("picked-next").expect("actions follow the viewport");
        let [_, bar, ..] = rt.presented("player-bar").unwrap().0;
        assert!((actions - (bar - 16. - 24.)).abs() < 1.);
        rt.update(|_, tx| tx.focus("picked-next", true));
        rt.key(rune::Key::Left.into());
        rt.key(rune::Key::Text(" ".into()).into());
        rt.frame(0.);
        assert!(!crate::playlists::selected(&rt.state, 100));
        assert_eq!(rt.find(row).unwrap().1, y);
    }
}

#[cfg(feature = "probe")]
#[test]
fn playlist_gaps_ease_out_for_surviving_rows_and_snap_under_reduced_motion() {
    use rune::{Env, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("playlist", true).unwrap();
    s.settings.reduce_motion = featherplay_store::ReduceMotion::System;
    let mut rt = crate::shell::app(s).headless_runtime((1280., 900.), Env::new(true, 1.));
    rt.set_system_reduced_motion(false);
    rt.frame(0.);
    rt.frame(0.25);
    // The page has risen into place.
    rt.frame(0.5);
    let y = |rt: &rune::Runtime<State>, i| rt.find(&format!("playlist-pick-{i}")).unwrap().1;
    let before = y(&rt, 1);
    let after = y(&rt, 2);
    rt.update(|s, _| s.browse.remove_picked(1, &[1]));
    rt.frame(0.);
    assert_eq!(y(&rt, 1), after);
    rt.frame(0.075);
    assert!((y(&rt, 1) - before - (after - before) / 8.).abs() < 0.1);
    rt.frame(0.08);
    assert_eq!(y(&rt, 1), before);
    rt.update(|s, _| assert!(s.browse.restore_removal(1)));
    rt.frame(0.);
    assert_eq!(y(&rt, 1), before);
    assert_eq!(y(&rt, 2), before);
    rt.frame(0.075);
    assert!((y(&rt, 2) - after + (after - before) / 8.).abs() < 0.1);
    rt.frame(0.08);
    assert_eq!(y(&rt, 2), after);
    rt.set_system_reduced_motion(true);
    rt.frame(0.);
    rt.update(|s, _| s.browse.remove_picked(2, &[1]));
    rt.frame(0.);
    assert_eq!(y(&rt, 1), before);
    assert!(rt.state.browse.order.gap.is_none());
}

#[cfg(feature = "probe")]
#[test]
fn undo_after_sorting_restores_the_original_entries_and_view_order() {
    use rune::tooling::HeadlessScopeGuard;

    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("playlist", true).unwrap();
    let original = playlist(&s).unwrap().clone();
    let mut rt = window(s, (1280., 900.));
    rt.frame(0.25);
    rt.click("playlist-pick-1");
    assert!(
        crate::playlists::selected(&rt.state, 1),
        "the row click did not select the second entry"
    );
    rt.click("browse-sort");
    rt.click("order-Title");
    let order = playlist_order(&rt.state).unwrap().to_vec();
    assert!(crate::playlists::selected(&rt.state, 1));
    rt.click("playlist-tools");
    assert!(rt.find("playlist-up").is_none() && rt.find("playlist-down").is_none());
    rt.key(rune::Key::Escape.into());
    rt.set_viewport((860., 680.), 1.);
    rt.update(|s, _| s.settings.zoom = 150);
    rt.frame(0.);
    rt.frame(0.25);
    let ([x, _, w, _], _) = rt.presented("picked-remove").unwrap();
    assert!(x > 0. && w == 40. && x + w < 860. / 1.5);
    rt.click("picked-remove");
    wait_for(&mut rt, "Undo", |rt| rt.find("notice-act").is_some());
    rt.frame(0.25);
    let mut expected = original.entries.clone();
    expected.remove(1);
    assert_eq!(playlist(&rt.state).unwrap().entries, expected);
    let (_, undo_y) = rt.find("notice-act").unwrap();
    assert!(undo_y > 680. / 1.5 - 160., "Undo belongs over the bar");
    rt.click("notice-act");
    wait_for(&mut rt, "restored entries", |rt| {
        rt.find("playlist-undo").is_none() && playlist(&rt.state) == Some(&original)
    });
    assert_eq!(playlist(&rt.state), Some(&original));
    assert_eq!(playlist_order(&rt.state), Some(order.as_slice()));
}

/// Whatever made a row stay is marked in that row: in a list of any kind, also
/// where the row has no place for it otherwise.
#[cfg(feature = "probe")]
#[test]
fn find_marks_in_every_list_what_made_a_row_stay() {
    use rune::tooling::HeadlessScopeGuard;

    type Window = rune::Runtime<State>;
    let _scope = HeadlessScopeGuard::enter();
    let open = |page: &str, width: f32, set: &dyn Fn(&mut State)| {
        let mut s = crate::probe::start(page, true).unwrap();
        set(&mut s);
        let mut rt = window(s, (width, 760.));
        wait_for(&mut rt, page, |rt| perf_ready(&rt.state).unwrap());
        rt
    };
    let settle = |rt: &mut Window| {
        for _ in 0..5 {
            rt.frame(0.2);
        }
    };
    let find = |rt: &mut Window, words: &str| {
        rt.update(|s, _| {
            s.browse.order.find = rune::TextEdit::new(words.to_owned());
            s.browse.reorder();
        });
        settle(rt);
    };
    // What is found is bold, and so a little wider than the same text without it.
    let wide = |rt: &Window, text: &str| {
        let mut all = rt.elements().into_iter().filter(|e| !e.exiting);
        let shown = all.find(|e| e.text_size.is_some() && e.text.as_deref() == Some(text));
        shown.and_then(|e| e.text_size).map(|size| size[0])
    };
    let song = |track: &mut Track| {
        track.title = "Quasar Road".into();
        track.artists.truncate(1);
        track.artists[0].name = "Zephyr Lane".into();
        track.album = Some(featherplay_core::model::AlbumRef {
            id: featherplay_core::model::AlbumId("juniper".into()),
            title: "Juniper Hill".into(),
        });
    };
    let first = |s: &mut State| {
        let Rows::Playlist(list) = &mut s.browse.content.groups[0].rows else {
            panic!("a playlist")
        };
        song(&mut list.tracks[0]);
        s.browse.reorder();
    };
    let mut lost = Vec::new();
    let (artist, album) = ("Zephyr Lane", "Juniper Hill");
    let both = "Zephyr Lane · Juniper Hill";
    let skipped = "Zephyr Lane · Skipped: you blocked this artist";

    // Room for a column with the albums, and then none.
    let mut rt = open("playlist", 1568., &|_| {});
    rt.update(|s, _| first(s));
    settle(&mut rt);
    let plain = [artist, album].map(|text| wide(&rt, text).expect(text));
    let lit = |rt: &Window| {
        let now = [artist, album].map(|text| wide(rt, text).expect(text));
        [0, 1].map(|i| now[i] > plain[i] + 0.1)
    };
    for (words, marks) in [
        ("quasar", [false, false]),
        ("zephyr", [true, false]),
        ("juniper", [false, true]),
        ("hill zeph road", [true, true]),
    ] {
        find(&mut rt, words);
        if lit(&rt) != marks {
            lost.push(format!("{words:?} with a column"));
        }
    }
    let mut rt = open("playlist", 1280., &|_| {});
    rt.update(|s, _| first(s));
    settle(&mut rt);
    assert_eq!(wide(&rt, album), None, "there is a column after all");
    for (words, line) in [
        ("juniper", both),
        ("quasar hill", both),
        ("quasar", artist),
        ("", artist),
    ] {
        find(&mut rt, words);
        if wide(&rt, line).is_none() {
            lost.push(format!("{words:?} without {line:?}"));
        }
    }

    // A song that is passed over says so, after what was looked for.
    let block = |s: &mut State| {
        let by = Track::clone(s.browse_song(0, 0).unwrap()).artists[0].clone();
        s.filters.block(by);
    };
    rt.update(|s, _| block(s));
    let reason = "Skipped: you blocked this artist";
    for (words, line) in [("quasar", reason), ("zephyr", skipped), ("", reason)] {
        find(&mut rt, words);
        if wide(&rt, line).is_none() {
            lost.push(format!("{words:?} without {line:?}"));
        }
    }

    // The songs that are liked: a word of the title with one of the artist.
    let mut rt = open("playlist", 1280., &|s| {
        super::open(s, Detail::Playlist(PlaylistId("LM".into())));
    });
    rt.update(|s, _| first(s));
    settle(&mut rt);
    let was = wide(&rt, artist).unwrap();
    find(&mut rt, "road zeph");
    assert_eq!(playlist_order(&rt.state), Some([0].as_slice()));
    if wide(&rt, artist).is_none_or(|now| now < was + 0.1) {
        lost.push("Liked songs".to_owned());
    }

    // An episode, whose row is another one.
    let show = |s: &mut State| {
        super::open(s, Detail::Playlist(PlaylistId("MPSPPLLIpuogIsAZQ".into())));
    };
    let mut rt = open("playlist", 700., &show);
    let date = "September 26";
    rt.update(|s, _| {
        first(s);
        let Rows::Playlist(list) = &mut s.browse.content.groups[0].rows else {
            unreachable!()
        };
        let episode = list.tracks[0].episode.get_or_insert_default();
        Arc::make_mut(episode).date = Some(date.into());
        s.browse.reorder();
    });
    settle(&mut rt);
    assert!(rt.state.browse.content.podcast);
    let was = wide(&rt, date).unwrap();
    find(&mut rt, "september road");
    assert_eq!(playlist_order(&rt.state), Some([0].as_slice()));
    // RowTitle is already semibold. Check its marked range directly.
    let row = marks::Sought::of(&rt.state).song(rt.state.browse_song(0, 0).unwrap(), false);
    assert!(matches!(row.title.found.as_slice(), [r] if *r == (7..11)));
    assert!(matches!(row.by.found.as_slice(), [r] if *r == (0..9)));
    assert!(wide(&rt, "Quasar Road").is_some());
    if wide(&rt, date).is_none_or(|now| now < was + 0.1) {
        lost.push("an episode's date".to_owned());
    }
    for hidden in ["zeph road", "juniper"] {
        find(&mut rt, hidden);
        assert_eq!(playlist_order(&rt.state), Some([].as_slice()), "{hidden}");
    }

    // Cards and lines of the Library, which look for the words together.
    for list in [false, true] {
        let mut rt = open("library", 1280., &|s| {
            s.settings.library_list_view = list;
            open_albums(s, 4);
        });
        rt.update(|s, _| {
            let Rows::Cards(cards) = &mut s.browse.content.groups[0].rows else {
                panic!("cards")
            };
            let HomeItem::Album(a) = &mut cards[0] else {
                panic!("an album")
            };
            a.title = album.into();
            a.artists.truncate(1);
            a.artists[0].name = artist.into();
            s.browse.reorder();
        });
        settle(&mut rt);
        let line = if list { "Album, Zephyr Lane" } else { artist };
        let was = wide(&rt, line).expect(line);
        find(&mut rt, "zephyr l");
        if wide(&rt, line).is_none_or(|now| now < was + 0.1) {
            lost.push(format!("{line:?} in the Library"));
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
}

#[cfg(feature = "probe")]
#[test]
fn episode_lists_and_other_peoples_playlists_allow_picks_without_edits() {
    use crate::playlists::{has_picks, moves, selected};
    use rune::{Key, Mods, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("home", true).unwrap();
    let mut rt = still(s, (1280., 900.));
    for id in ["RDPN", "SE", "MPSPPLLIpuogIsAZQ", "demo-sunday-folk"] {
        rt.update(|s, _| open_place(s, Place::Playlist(PlaylistId(id.into()))));
        wait_for(&mut rt, id, |rt| perf_ready(&rt.state).unwrap());
        rt.frame(0.25);
        assert!(!has_picks(&rt.state), "{id}");
        let key = if playlist(&rt.state).is_some() {
            "playlist-pick-0"
        } else {
            "browse-row-0-0"
        };
        let [x, y, _, h] = rt.presented(key).unwrap().0;
        rt.pointer_down(x + 100., y + h / 2.);
        rt.pointer_up(x + 100., y + h / 2.);
        rt.frame(0.1);
        assert!(selected(&rt.state, 0), "{id}");
        type_key(&mut rt, Key::Command('a'), Mods::CMD);
        let n = rt.state.browse.content.groups[0].rows.len();
        assert!((0..n).all(|i| selected(&rt.state, i)), "{id}");
        assert!(rt.find("picked-next").is_some() && rt.find("picked-add").is_some());
        assert!(rt.find("picked-remove").is_none() && !moves(&rt.state));
    }
}

#[cfg(feature = "probe")]
#[test]
fn the_saved_songs_header_resumes_the_queue_it_started() {
    use rune::tooling::HeadlessScopeGuard;

    let _scope = HeadlessScopeGuard::enter();
    let mut rt = opened("songs");
    rt.click("library-saved");
    wait_for(&mut rt, "saved songs", |rt| {
        perf_ready(&rt.state) == Ok(true)
    });
    rt.frame(0.25);
    let second = rt.state.browse.order.index(1).unwrap();
    let tracks = rt.state.browse.content.groups[0].rows.tracks().unwrap();
    let id = tracks[second].id.clone();
    assert!(rt.state.current().is_none_or(|t| t.id != id));
    rt.click(&format!("browse-track-0-{second}"));
    wait_for(&mut rt, "second saved song", |rt| {
        rt.state.current().is_some_and(|t| t.id == id) && rt.state.player.as_ref().unwrap().audible
    });

    for (action, playing) in [("pause", false), ("resume", true)] {
        rt.click("library-play");
        wait_for(&mut rt, action, |rt| {
            assert_eq!(rt.state.current().unwrap().id, id, "{action}");
            let player = rt.state.player.as_ref().unwrap();
            player.playing == playing && player.audible == playing
        });
    }

    let from = &rt.state.player.as_ref().unwrap().queue.playing_from;
    let page = from.page.clone().unwrap();
    assert!(at_place(&rt.state, &page));
    rt.click("library-liked");
    wait_for(&mut rt, "liked", |rt| perf_ready(&rt.state) == Ok(true));
    assert!(!at_place(&rt.state, &page));
    rt.update(|s, _| open_place(s, page));
    assert_eq!(rt.state.browse.tab, Tab::Songs);
}

#[cfg(feature = "probe")]
#[test]
fn an_empty_filter_keeps_pause_and_resume_for_the_playing_list() {
    use featherplay_controller::controller::Action as Sent;
    use rune::{Key, Mods, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-playlist", true).unwrap();
    let list = playlist(&s).unwrap().summary.id.clone();
    s.player.as_mut().unwrap().queue.playing_from.page = Some(Place::Playlist(list));
    let mut rt = still(s, (1100., 760.));
    rt.click("playlist-find");
    rt.frame(0.);
    type_key(&mut rt, Key::Text("no such song".into()), Mods::NONE);
    assert_eq!(playlist_order(&rt.state), Some([].as_slice()));

    let mut actions = rt.state.transport.capture_actions();
    for playing in [true, false] {
        rt.update(move |s, _| s.player.as_mut().unwrap().playing = playing);
        rt.frame(0.);
        rt.click("browse-play-0");
        assert!(
            matches!(actions.try_recv(), Ok(Sent::Toggle)),
            "playing = {playing}"
        );
        rt.click("browse-shuffle");
        assert!(actions.try_recv().is_err());
    }
    rt.update(|s, _| s.player.as_mut().unwrap().queue.playing_from.page = None);
    rt.frame(0.);
    for key in ["browse-play-0", "browse-shuffle"] {
        rt.click(key);
        assert!(actions.try_recv().is_err());
        assert!(rt.presented(key).unwrap().1 < 0.5);
    }
}

/// What was asked for, which is one change of the queue and nothing else. The page also
/// prepares the songs in sight and tells of its episodes, whenever they come.
#[cfg(feature = "probe")]
fn queue_edit(
    actions: &mut tokio::sync::mpsc::UnboundedReceiver<featherplay_controller::controller::Action>,
) -> QueueAction {
    use featherplay_controller::controller::Action::{EpisodeCards, Prefetch, Prepare, QueueFrom};
    let mut asked = std::iter::from_fn(|| actions.try_recv().ok())
        .filter(|a| !matches!(a, Prepare(_) | Prefetch { .. } | EpisodeCards(..)));
    let edit = match asked.next() {
        Some(QueueFrom(edit, ..)) => edit,
        other => panic!("not a change of the queue: {other:?}"),
    };
    let more: Vec<_> = asked.collect();
    assert!(more.is_empty(), "also asked for {more:?}");
    edit
}

#[cfg(feature = "probe")]
#[test]
fn filtering_podcasts_opens_the_matching_read_only_show_and_plays_its_episodes() {
    use rune::{Key, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("library", true).unwrap();
    let mut rt = window(s, (1280., 900.));
    rt.frame(0.25);
    rt.click("library-podcasts");
    wait_for(&mut rt, "podcasts", |rt| perf_ready(&rt.state).unwrap());
    rt.click("library-find");
    rt.frame(1. / 60.);
    let query = Key::Text("group".into());
    rt.key(query.clone().into());
    rt.key_up(query.into());
    rt.frame(1. / 60.);
    assert_eq!(playlist_order(&rt.state), Some([2].as_slice()));
    rt.focus_by_role_in("page-content", "button", "THE GROUP CHAT PODCAST SEASON 4");
    rt.key(Key::Enter.into());
    rt.key_up(Key::Enter.into());
    rt.frame(1. / 60.);
    wait_for(&mut rt, "show", |rt| perf_ready(&rt.state).unwrap());
    rt.frame(0.25);
    let show = PlaylistId("MPSPPLLIpuogIsAZQ".into());
    assert_eq!(rt.state.browse.content.list_id(), Some(&show));
    assert!(rt.find("browse-track-0-0").is_some());
    for key in [
        "playlist-tools",
        "playlist-pick-0",
        "browse-shuffle",
        "browse-like-0-0",
    ] {
        assert!(rt.find(key).is_none(), "unexpected podcast control {key}");
    }
    let mut actions = rt.state.transport.capture_actions();
    rt.click("browse-play-0");
    rt.state.transport.restore_actions();
    let QueueAction::PlayFrom {
        tracks,
        start: 0,
        radio: false,
        from,
    } = queue_edit(&mut actions)
    else {
        panic!("Play should start the show in episode order");
    };
    assert_eq!(from.page, Some(Place::Playlist(show)));
    assert_eq!(
        tracks,
        rt.state.browse.content.groups[0].rows.tracks().unwrap()
    );

    // Back on the Library the word and what it found are there again.
    rt.update(|s, _| s.back());
    wait_for(&mut rt, "podcasts", |rt| perf_ready(&rt.state).unwrap());
    rt.frame(0.25);
    assert!(rt.state.browse.tab == Tab::Podcasts);
    assert_eq!(rt.state.browse.order.find.text, "group");
    assert_eq!(playlist_order(&rt.state), Some([2].as_slice()));
    // Rows or cards is chosen on the page, and it is a setting.
    for (view, list) in [("List", true), ("Small", false)] {
        rt.click("library-size");
        rt.frame(0.25);
        rt.click(&format!("library-view-{view}"));
        rt.frame(0.25);
        assert_eq!(rt.state.settings.library_list_view, list);
        assert!(rt.find("library-size-menu").is_none());
    }
    assert_eq!(
        rt.state.settings.card_size,
        featherplay_store::CardSize::Compact
    );
}

#[cfg(feature = "probe")]
#[test]
fn a_partial_library_reply_updates_ownership_even_when_the_longer_list_stays() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (preview, owner) in [(false, true), (false, false), (true, false)] {
        let mut s = crate::probe::start("library", true).unwrap();
        page_sample(&mut s, "playlists");
        let mut row = crate::menus::tests::own_list("Quiet");
        let id = row.id.0.clone();
        let other = crate::menus::tests::own_list("Other");
        s.browse.content = Content::single(data::playlists(vec![row.clone(), other]));
        s.browse.content.preview = preview;
        s.browse.reorder();
        if !preview {
            tell_home(
                &mut s.home,
                Tab::Playlists,
                &[HomeItem::Playlist(row.clone())],
                true,
                [Some(Instant::now()); 2],
                None,
            );
        }
        drop(s.hold_reply(refresh));
        crate::playlists::sidebar_edit(&mut s, &id, true);
        let mut rt = still(s, (1100., 760.));
        if !preview {
            assert!(rt.find_by_role("dialog", "Delete “Quiet”?").is_ok());
        }
        row.title = "Family archive".into();
        row.owned = owner;
        let service = rt.state.transport.catalog.fixtures().unwrap();
        service.answer_playlist_head(Ok(row.clone()));
        let mut data = Content::single(data::playlists(vec![row]));
        data.partial = true;
        rt.update(|s, _| {
            receive(s, s.browse.generation, s.source(), Update::Loaded(data));
            receive(s, s.browse.generation, s.source(), Update::End(Ok(())));
        });
        rt.frame(0.6);
        assert_eq!(
            rt.state.home.sidebar_playlist(&id),
            Some(("Family archive", owner))
        );
        if !preview {
            rt.click("playlist-delete-confirm");
            rt.frame(0.);
            wait_for(&mut rt, "delete reply", |rt| {
                !crate::playlists::editing(&rt.state, &id)
            });
            assert!(!rt.state.browse.saves.gone(&id));
            assert_eq!(
                rt.find_by_role("dialog", "Delete “Family archive”?")
                    .is_ok(),
                owner
            );
        }
    }
}

#[cfg(feature = "probe")]
#[test]
fn a_missing_first_page_cannot_be_deleted_from_the_sidebar() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("library", true).unwrap();
    let row = crate::menus::tests::own_list("Quiet");
    let id = row.id.clone();
    tell_home(
        &mut s.home,
        Tab::Playlists,
        &[HomeItem::Playlist(row)],
        true,
        [Some(Instant::now()); 2],
        None,
    );
    drop(s.hold_reply(|s| open(s, Detail::Playlist(id.clone()))));
    let mut rt = still(s, (1100., 760.));
    rt.update(|s, _| {
        receive(
            s,
            s.browse.generation,
            s.source(),
            Update::End(Err(ApiError::NotFound)),
        )
    });
    rt.frame(0.);
    rt.update(|s, _| crate::playlists::sidebar_edit(s, &id.0, true));
    rt.frame(0.);
    rt.click("playlist-delete-confirm");
    rt.frame(0.);
    wait_for(&mut rt, "delete reply", |rt| {
        !crate::playlists::editing(&rt.state, &id.0)
    });
    assert!(!rt.state.browse.saves.gone(&id.0));
    let service = rt.state.transport.catalog.fixtures().unwrap();
    assert_eq!(service.reads("playlist_head"), 1);
    assert!(rt.state.said().unwrap().contains("any more"));
}

#[cfg(feature = "probe")]
#[test]
fn confirmed_delete_returns_to_playlists_and_back_skips_both_forms_of_the_id() {
    use rune::tooling::HeadlessScopeGuard;

    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("library", true).unwrap();
    s.browse.tab = Tab::Playlists;
    open(
        &mut s,
        Detail::Playlist(PlaylistId("VLdemo-quiet-hours".into())),
    );
    open(
        &mut s,
        Detail::Playlist(PlaylistId("demo-quiet-hours".into())),
    );
    let mut rt = window(s, (1280., 900.));
    wait_for(&mut rt, "playlist", |rt| perf_ready(&rt.state).unwrap());
    rt.frame(0.25);
    rt.click("playlist-tools");
    assert!(rt.find("playlist-rename").is_some());
    rt.click("playlist-delete");
    assert_eq!(rt.state.page, Page::List, "Delete skipped confirmation");
    rt.click("playlist-delete-confirm");
    wait_for(&mut rt, "delete result", |rt| {
        rt.state.page != Page::List || rt.state.said().is_some()
    });
    assert_eq!(rt.state.page, Page::Library);
    assert!(rt.state.browse.tab == Tab::Playlists);
    assert!(
        !rt.state.can_forward(),
        "Forward would reopen the deleted playlist"
    );
    rt.state.back();
    assert_eq!(rt.state.page, Page::Home, "Back reopened a deleted visit");
}

#[cfg(feature = "probe")]
#[test]
fn a_late_delete_prunes_both_stacks_without_leaving_an_unrelated_page() {
    let mut s = crate::probe::start("library", true).unwrap();
    let id = PlaylistId("demo-quiet-hours".into());
    open(&mut s, Detail::Playlist(id.clone()));
    let other = PlaylistId("demo-road-trip".into());
    open(&mut s, Detail::Playlist(other.clone()));
    open(
        &mut s,
        Detail::Playlist(PlaylistId("VLdemo-quiet-hours".into())),
    );
    s.navigate(Page::Settings);
    s.back();
    s.back();
    s.playlist_deleted(&id);
    assert!(showing_place(&s, &Place::Playlist(other.clone())));
    s.forward();
    assert_eq!(s.page, Page::Settings);
    s.back();
    assert!(showing_place(&s, &Place::Playlist(other)));
    s.back();
    assert_eq!(s.page, Page::Library);
}

#[cfg(feature = "probe")]
fn settle_detail(s: &mut State) {
    use std::time::{Duration, Instant};

    let deadline = Instant::now() + Duration::from_secs(10);
    while !perf_ready(s).unwrap() {
        assert!(!s.quit && Instant::now() < deadline);
        std::thread::park_timeout(Duration::from_millis(2));
        s.drain();
    }
}

#[cfg(feature = "probe")]
#[test]
fn back_and_forward_reuse_completed_detail_reads_only() {
    use featherplay_controller::controller::UiEvent;
    use featherplay_core::model::LikeStatus;

    let mut s = crate::probe::start("recorded-playlist", true).unwrap();
    let f = s.transport.catalog.fixtures().unwrap();
    let album = Detail::Album(AlbumId("MPREb_left".into()));
    let mix = PlaylistId("RDTMAK5uy_FIXTURE_MIX_100000000000000000000".into());
    let reads = || (f.reads("album"), f.reads("playlist_mix"));
    let (a, m) = reads();
    open(&mut s, album.clone());
    settle_detail(&mut s);
    let first = s.browse_song(0, 0).unwrap();
    let rating = if first.like == LikeStatus::Like {
        LikeStatus::Indifferent
    } else {
        LikeStatus::Like
    };
    let first = first.id.clone();
    let original = s.browse.source.clone().unwrap();
    open(&mut s, Detail::Playlist(mix));
    settle_detail(&mut s);
    assert_eq!(reads(), (a + 1, m + 2));
    s.event(UiEvent::RatingResult(first, Some(rating)));
    s.back();
    settle_detail(&mut s);
    assert_eq!(reads(), (a + 1, m + 2), "Back refetched the album");
    assert!(!Arc::ptr_eq(&original, s.browse.source.as_ref().unwrap()));
    assert_eq!(s.browse_song(0, 0).unwrap().like, rating);
    s.forward();
    settle_detail(&mut s);
    assert_eq!(playlist(&s).unwrap().tracks.len(), 8);
    assert_eq!(reads(), (a + 1, m + 2), "Forward refetched the mix");
    open(&mut s, album);
    settle_detail(&mut s);
    assert_eq!(reads(), (a + 2, m + 2), "a new visit needs a fresh read");
}

#[cfg(feature = "probe")]
#[test]
fn a_mix_card_waits_for_a_still_pointer_and_hands_the_first_page_to_the_click() {
    use rune::tooling::HeadlessScopeGuard;

    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("recorded-playlist", true).unwrap();
    let f = s.transport.catalog.fixtures().unwrap();
    let mut card = playlist(&s).unwrap().summary.clone();
    card.title = "Fixture mix".into();
    card.id = PlaylistId("RDTMAK5uy_FIXTURE_MIX_100000000000000000000".into());
    s.navigate_with(Page::Library, |b| b.tab = Tab::Playlists);
    settle_detail(&mut s);
    // The recorded library doesn't include the mix. Put the same card
    // on both visits so there is a real destination for the flight.
    let show_mix = |s: &mut State| {
        s.browse.content = Content::single(Rows::Cards(vec![HomeItem::Playlist(card.clone())]));
        s.browse.reorder();
    };
    show_mix(&mut s);
    let mut rt = window(s, (1280., 900.));
    rt.frame(0.25);
    let [x, y, w, h] = rt
        .find_by_role_in("page-content", "button", "Fixture mix")
        .unwrap()
        .rect;
    // On the cover, above Play.
    let (x, y) = (x + w / 2., y + h / 4.);
    let before = f.reads("playlist_mix");
    for dx in [-18., -6., 6., 18.] {
        rt.pointer_move(x + dx, y);
        rt.frame(0.06);
    }
    assert_eq!(f.reads("playlist_mix"), before, "the pointer was moving");
    rt.frame(0.16);
    wait_for(&mut rt, "first page on hover", |_| {
        f.reads("playlist_mix") > before
    });
    assert_eq!(f.reads("playlist_mix"), before + 1);
    let key = rt
        .find_by_role_in("page-content", "button", "Fixture mix")
        .unwrap()
        .key
        .unwrap();
    let card = rt.presented(&key).unwrap().0;
    rt.pointer_down(x + 18., y);
    rt.pointer_up(x + 18., y);
    rt.frame(0.);
    let [left, top, side, _] = rt.presented("page-flight").unwrap().0;
    assert!(
        (left - card[0]).abs() < 1. && (top - card[1]).abs() < 1. && (side - card[2]).abs() < 1.,
        "{card:?} vs {left} {top} {side}"
    );
    // No frame passes meanwhile, or a slow answer would outlast the flight.
    assert_eq!(rt.state.page, Page::List);
    rt.update(|s, _| settle_detail(s));
    assert_eq!(playlist(&rt.state).unwrap().tracks.len(), 8);
    assert_eq!(f.reads("playlist_mix"), before + 2);
    rt.frame(0.06);
    let turning = rt.presented("page-flight").unwrap().0;
    rt.update(|s, _| {
        s.back();
        settle_detail(s);
        show_mix(s);
    });
    rt.frame(0.);
    assert_eq!(rt.presented("page-flight").unwrap().0, turning);
    let mut landing = turning;
    for _ in 0..24 {
        rt.frame(1. / 60.);
        if let Some((rect, _)) = rt.presented("page-flight") {
            landing = rect;
        }
    }
    assert!(rt.presented("page-flight").is_none());
    assert_eq!(rt.state.page, Page::Library);
    assert!(
        (landing[0] - left).abs() < 2.
            && (landing[1] - top).abs() < 2.
            && (landing[2] - side).abs() < 2.,
        "{landing:?} vs {left} {top} {side}"
    );
}

#[cfg(feature = "probe")]
#[test]
fn back_starts_at_the_scrolled_head_only_while_it_is_visible() {
    use rune::tooling::HeadlessScopeGuard;
    let _scope = HeadlessScopeGuard::enter();
    for (scroll, waits) in [(28., 0), (28., 3), (400., 3)] {
        let mut s = crate::probe::start("still-library", true).unwrap();
        s.navigate_with(Page::Library, |b| b.tab = Tab::Playlists);
        settle_detail(&mut s);
        let mut rt = window(s, (480., 480.));
        rt.settle_all();
        // One that lands with the press takes the card's place away.
        wait_for(&mut rt, "covers", |rt| crate::art::perf_ready(&rt.state));
        let key = rt
            .elements()
            .into_iter()
            .filter_map(|e| e.key)
            .find(|key| key.starts_with("card-"))
            .unwrap();
        rt.click(&key);
        // Nor is there a flight to a page that is slow to read.
        rt.update(|s, _| settle_detail(s));
        assert_eq!(rt.state.page, Page::List);
        for _ in 0..36 {
            rt.frame(1. / 60.);
        }
        rt.update(|s, tx| tx.scroll_to(crate::scene::list(s), 0., scroll));
        rt.frame(0.);
        rt.settle_all();
        let head = rt.presented("header-cover").unwrap().0;
        let visible = head[1] + head[2] > crate::chrome::HEIGHT;
        assert_eq!(visible, scroll == 28., "{head:?}");
        // The library is read again. Its list comes with the next frame or a
        // few later, which must not cost the cover its way home.
        let mut late = Content::default();
        rt.update(|s, _| {
            s.back();
            settle_detail(s);
            std::mem::swap(&mut s.browse.content, &mut late);
            s.browse.task = Some(s.transport.runtime.spawn(std::future::pending()));
        });
        rt.frame(0.);
        let flight = rt.presented("page-flight").map(|(r, _)| r);
        assert_eq!(flight.is_some(), visible);
        if let Some(rect) = flight {
            assert!(
                rect.iter().zip(head).all(|(a, b)| (a - b).abs() < 1.),
                "{rect:?} vs {head:?}"
            );
        }
        for _ in 0..waits {
            rt.frame(1. / 60.);
        }
        assert_eq!(rt.presented("page-flight").is_some(), visible);
        rt.update(|s, _| {
            s.browse.content = late;
            s.browse.reorder();
            s.browse.task.take().unwrap().abort();
        });
        // Answers that come before the page is drawn look at it as well.
        rt.update(|s, tx| (0..4).for_each(|_| _ = flight::poll(s, tx)));
        let mut landing = None;
        for _ in 0..24 {
            rt.frame(1. / 60.);
            landing = rt.presented("page-flight").map(|(r, _)| r).or(landing);
            assert!(visible || landing.is_none());
        }
        assert!(rt.presented("page-flight").is_none());
        if visible {
            let landing = landing.expect("the cover flies back");
            let card = rt.presented(&key).unwrap().0;
            assert!(
                (0..3).all(|i| (landing[i] - card[i]).abs() < 2.),
                "{landing:?} vs {card:?}"
            );
        }
    }
}

#[cfg(feature = "probe")]
#[test]
fn a_playlist_change_invalidates_history_even_with_the_other_id_prefix() {
    use featherplay_controller::controller::{PlaylistEvent, UiEvent};

    let mut s = crate::probe::start("recorded-playlist", true).unwrap();
    let f = s.transport.catalog.fixtures().unwrap();
    let id = playlist(&s).unwrap().summary.id.clone();
    let bare = featherplay_ytm::convert::bare_playlist_id(&id.0);
    let alias = if bare == id.0 {
        format!("VL{bare}")
    } else {
        bare.to_owned()
    };
    s.navigate(Page::Settings);
    let before = f.reads("playlist");
    s.event(UiEvent::Playlist(PlaylistEvent::RemovalFinished {
        id: 1,
        playlist: PlaylistId(alias),
        items: vec![],
        error: None,
    }));
    s.back();
    settle_detail(&mut s);
    assert_eq!(playlist(&s).unwrap().summary.id, id);
    assert_eq!(f.reads("playlist"), before + 1);
}

#[cfg(feature = "probe")]
fn top_album() -> rune::Runtime<State> {
    let mut s = crate::probe::start("still-search", true).unwrap();
    let albums = s
        .transport
        .catalog
        .fixtures()
        .unwrap()
        .library_albums()
        .unwrap();
    s.browse.content.top = Some(HomeItem::Album(albums.into_iter().next().unwrap()));
    still(s, (1280., 800.))
}

#[cfg(feature = "probe")]
#[test]
fn keyboard_playlist_play_is_focused_on_first_page() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut list = playlist(&crate::probe::start("still-playlist", true).unwrap())
        .unwrap()
        .clone();
    list.tracks.truncate(3);
    list.entries.truncate(3);
    list.added.truncate(3);
    let mut s = crate::probe::start("still-search", true).unwrap();
    s.browse.content.top = Some(HomeItem::Playlist(list.summary.clone()));
    let mut rt = still(s, (1280., 800.));
    rt.update(|_, tx| tx.focus("search-open", true));
    rt.frame(0.);
    assert_eq!(rt.presented_focus_key(), Some("search-open"));
    // Run the same open action as Enter, holding the fixture worker's
    // reply so that the first page and End can be delivered separately.
    rt.update(|s, _| {
        let top = s.browse.content.top.clone().unwrap();
        drop(s.hold_reply(|s| s.open_item(top)));
        assert_eq!(s.page, Page::List);
    });
    rt.frame(0.1);
    rt.update(|s, _| {
        receive(
            s,
            s.browse.generation,
            s.source(),
            Update::Part(PlaylistPart::First(Box::new(list))),
        );
    });
    for _ in 0..20 {
        rt.frame(0.1);
    }
    assert!(rt.find("browse-play-0").is_some());
    let first = rt.presented_focus_key().map(str::to_owned);
    rt.update(|s, _| receive(s, s.browse.generation, s.source(), Update::End(Ok(()))));
    rt.frame(0.1);
    rt.frame(0.1);
    assert_eq!(rt.presented_focus_key(), Some("browse-play-0"), "when done");
    assert_eq!(first.as_deref(), Some("browse-play-0"), "while playable");
    rt.update(|s, _| s.back());
    rt.frame(0.1);
    rt.frame(0.1);
    assert_eq!(rt.presented_focus_key(), Some("search-open"));
}

#[cfg(feature = "probe")]
#[test]
fn play_waits_for_songs_and_yields_to_input_while_loading() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let album = Detail::Album(AlbumId("album".into()));
    for (case, detail) in [
        ("artist", Detail::Artist(ArtistId("artist".into()))),
        ("liked", Detail::Playlist(PlaylistId("LM".into()))),
        ("album", album.clone()),
        ("tab", album.clone()),
        ("space", album.clone()),
        ("focus", album.clone()),
        ("click", album.clone()),
        ("wheel", album),
    ] {
        let mut rt = top_album();
        rt.update(|_, tx| tx.focus("search-open", true));
        rt.frame(0.);
        let mut reply = None;
        rt.update(|s, _| reply = Some(s.hold_reply(|s| open(s, detail))));
        rt.frame(0.1);
        assert_ne!(rt.presented_focus_key(), Some("browse-play-0"));
        match case {
            "focus" => {
                rt.update(|_, tx| tx.focus("more", true));
            }
            "click" => {
                rt.pointer_down(750., 400.);
                rt.pointer_up(750., 400.);
            }
            "wheel" => {
                rt.wheel_event(rune::WheelEvent::new(0., -60.).at(750., 400.));
            }
            "tab" => type_key(&mut rt, rune::Key::Tab, rune::Mods::NONE),
            "space" => type_key(&mut rt, rune::Key::Text(" ".into()), rune::Mods::NONE),
            _ => {}
        }
        rt.frame(0.1);
        let want = match case {
            "artist" | "liked" | "album" => Some("browse-play-0".to_owned()),
            _ => rt.presented_focus_key().map(str::to_owned),
        };
        rt.update(|s, _| reply.unwrap()(s));
        rt.frame(0.1);
        assert!(rt.state.browse.loading());
        assert!(rt.find("browse-play-0").is_some(), "{case}");
        assert_eq!(rt.presented_focus_key(), want.as_deref(), "{case}");
        rt.update(|s, _| receive(s, s.browse.generation, s.source(), Update::End(Ok(()))));
        rt.frame(0.1);
        rt.frame(0.1);
        assert_eq!(
            rt.presented_focus_key(),
            want.as_deref(),
            "{case} after End"
        );
    }
}

#[cfg(feature = "probe")]
#[test]
fn enter_on_a_song_credit_opens_the_artist_at_play() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (page, key, width) in [
        ("still-now-playing", "now-artist", 1100.),
        ("still-home", "bar-artist", 480.),
    ] {
        let s = crate::probe::start(page, true).unwrap();
        let mut rt = still(s, (width, 760.));
        rt.update(|_, tx| tx.focus(key, true));
        rt.frame(0.);
        assert_eq!(rt.presented_focus_key(), Some(key));
        type_key(&mut rt, rune::Key::Enter, rune::Mods::NONE);
        wait_for(&mut rt, "artist", |rt| rt.find("browse-play-0").is_some());
        rt.frame(0.1);
        assert_eq!(rt.presented_focus_key(), Some("browse-play-0"), "{page}");
    }
}

#[cfg(feature = "probe")]
#[test]
fn enter_opens_the_album_at_play_and_back_returns_to_the_result() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for reduced in [true, false] {
        let mut rt = top_album();
        rt.set_system_reduced_motion(reduced);
        rt.frame(0.);
        rt.update(|_, tx| tx.focus("search-open", true));
        rt.frame(0.);
        assert_eq!(rt.presented_focus_key(), Some("search-open"));
        type_key(&mut rt, rune::Key::Enter, rune::Mods::NONE);
        wait_for(&mut rt, "album", |rt| rt.find("browse-play-0").is_some());
        rt.frame(0.1);
        assert_eq!(rt.presented_focus_key(), Some("browse-play-0"));
        rt.settle_all();
        rt.update(|s, _| s.back());
        if reduced {
            rt.frame(0.1);
            rt.frame(0.1);
        } else {
            for _ in 0..24 {
                rt.frame(1. / 60.);
            }
            assert!(rt.presented("page-flight").is_none());
        }
        assert_eq!(rt.presented_focus_key(), Some("search-open"));
    }
}

#[cfg(feature = "probe")]
#[test]
fn back_from_a_search_card_opens_the_same_result_again() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (filter, header) in [
        (SearchFilter::Albums, false),
        (SearchFilter::Albums, true),
        (SearchFilter::Artists, false),
        (SearchFilter::Playlists, true),
        (SearchFilter::All, false),
    ] {
        let mut s = crate::probe::start("search", true).unwrap();
        select_filter(&mut s, filter);
        crate::probe::wait(&mut s, perf_ready).unwrap();
        let item = s
            .browse
            .content
            .groups
            .iter()
            .find_map(|g| match &g.rows {
                Rows::Cards(items) => items.get(1),
                _ => None,
            })
            .unwrap();
        let name = data::card_name(item).to_owned();
        let detail = ahead::behind(&s.browse, item).unwrap();
        let mut rt = still(s, (1280., 900.));
        rt.update(|_, tx| tx.focus("search-open", true));
        rt.frame(0.);
        let reached = (0..100).any(|_| {
            type_key(&mut rt, rune::Key::Tab, rune::Mods::NONE);
            rt.elements()
                .iter()
                .any(|e| e.focused && e.label.as_deref() == Some(&name))
        });
        assert!(reached, "{filter:?}: Tab did not reach {name}");
        let key = rt.presented_focus_key().unwrap().to_owned();
        type_key(&mut rt, rune::Key::Enter, rune::Mods::NONE);
        assert!(
            rt.state.browse.detail.as_ref() == Some(&detail),
            "{filter:?}: {name}"
        );
        wait_for(&mut rt, "the page", |rt| !rt.state.browse.loading());
        rt.frame(0.1);
        if header {
            rt.click("back");
        } else {
            for pressed in [true, false] {
                let event = rune::WindowEvent::PointerButton {
                    button: rune::PointerButton::Back,
                    pressed,
                    position: None,
                    mods: rune::Mods::NONE,
                };
                rt.update(|s, tx| assert!(crate::wheel::anchor::event(s, &event, tx)));
                rt.frame(0.);
            }
        }
        for _ in 0..6 {
            rt.step_headless(0.1);
        }
        assert_eq!(rt.state.page, Page::Search);
        assert_eq!(rt.presented_focus_key(), Some(key.as_str()), "{filter:?}");
        type_key(&mut rt, rune::Key::Enter, rune::Mods::NONE);
        assert!(
            rt.state.browse.detail.as_ref() == Some(&detail),
            "{filter:?}, header {header}: {name}"
        );
    }
}

#[cfg(feature = "probe")]
#[test]
fn a_page_without_play_takes_focus_at_its_first_control() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = top_album();
    rt.update(|_, tx| tx.focus("search-open", true));
    rt.frame(0.);
    rt.update(|s, _| {
        s.remember_page();
        s.show(Page::List);
        preview(s, "failed").unwrap();
    });
    for _ in 0..4 {
        rt.frame(0.1);
    }
    assert!(rt.find("browse-retry").is_some());
    assert_eq!(rt.presented_focus_key(), Some("browse-retry"));
    rt.click("back");
    rt.frame(0.1);
    rt.frame(0.1);
    assert!(!rt.elements().iter().any(|e| e.focused && e.focus_visible));
}

#[cfg(feature = "probe")]
#[test]
fn the_top_result_opens_by_name() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = top_album();
    rt.update(|_, tx| tx.focus("search-open", true));
    rt.frame(0.);
    type_key(&mut rt, rune::Key::Tab, rune::Mods::NONE);
    assert!(matches!(
        rt.presented_focus_key(),
        Some("album-artist" | "search-play")
    ));
    rt.click("search-name");
    rt.frame(0.);
    assert_eq!(rt.state.page, Page::List);
    wait_for(&mut rt, "album", |rt| rt.find("browse-play-0").is_some());
    rt.frame(0.1);
    assert!(!rt.elements().iter().any(|e| e.focused && e.focus_visible));
}

#[cfg(feature = "probe")]
#[test]
fn back_keeps_the_search_answer_and_its_top_result() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let results = [480., 1280.].map(|width| {
        [SearchFilter::All, SearchFilter::Albums].map(|filter| {
            let mut s = crate::probe::start("search", true).unwrap();
            select_filter(&mut s, filter);
            crate::probe::wait(&mut s, perf_ready).unwrap();
            // A second fixture read would undo this order.
            turned(&mut s);
            let ids = |s: &State| {
                let mut ids = Vec::new();
                for group in &s.browse.content.groups {
                    if let Rows::Cards(items) = &group.rows {
                        ids.extend(items.iter().map(|item| data::card_id(item).to_owned()));
                    }
                }
                ids
            };
            let before = ids(&s);
            assert!(!before.is_empty());
            let mut rt = still(s, (width, 600.));
            rt.frame(0.1);
            let y = rt.presented("search-albums").unwrap().0[1];
            assert!(rt.find("search-open").is_some());
            rt.click("search-open");
            rt.frame(0.);
            assert_eq!(rt.state.page, Page::List);
            let mut requested = false;
            rt.update(|s, _| {
                s.back();
                requested = s.browse.loading();
            });
            wait_for(&mut rt, "search", |rt| !rt.state.browse.loading());
            for _ in 0..6 {
                rt.frame(0.1);
            }
            (
                requested,
                rt.find("search-open").is_some(),
                ids(&rt.state) == before,
                rt.presented("search-albums").unwrap().0[1] == y,
            )
        })
    });
    assert_eq!(results, [[(false, true, true, true); 2]; 2]);
}

#[cfg(feature = "probe")]
#[test]
fn video_search_uses_upload_ids_for_the_queue_and_account_actions() {
    use featherplay_controller::controller::{Action as Sent, TogetherPhase, UiEvent};
    use featherplay_core::model::LikeStatus;
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("video-search", true).unwrap();
    assert_eq!(s.browse.content.groups.len(), 2);
    let videos = s.browse.content.groups[1].rows.tracks().unwrap().to_vec();
    // Under 800 px Add to playlist opens the full destination picker.
    let mut rt = still(s, (760., 900.));
    let menu = |rt: &mut rune::Runtime<State>, i, action: &str| {
        let key = format!("browse-menu-1-{i}");
        rt.update(move |_, tx| tx.focus(key, true));
        rt.frame(0.);
        crate::probe::press(rt, rune::Key::Enter);
        assert!(rt.find("song-radio").is_none() && rt.find("song-artist-0").is_none());
        assert!(rt.find(action).is_some(), "missing {action}");
        rt.click(action);
        rt.frame(0.);
    };
    let playing = |rt: &rune::Runtime<State>, i: usize| {
        rt.state.player.as_ref().is_some_and(|p| {
            p.playing && !p.radio && p.current.as_ref().is_some_and(|t| t.id == videos[i].id)
        })
    };
    rt.state
        .browse
        .pick(1, 0)
        .activate(&mut rt.state, Action::Play);
    wait_for(&mut rt, "first upload", |rt| playing(rt, 0));
    menu(&mut rt, 1, "song-enqueue");
    wait_for(&mut rt, "Up next", |rt| {
        rt.state
            .player
            .as_ref()
            .unwrap()
            .upcoming
            .first()
            .is_some_and(|t| t.id == videos[1].id)
    });
    assert!(rt.state.send(Sent::Next));
    wait_for(&mut rt, "next upload", |rt| playing(rt, 1));
    menu(&mut rt, 0, "song-like");
    wait_for(&mut rt, "like", |rt| {
        crate::menus::rating(&rt.state, &videos[0]) == LikeStatus::Like
    });
    menu(&mut rt, 0, "song-add");
    let list = PlaylistId("demo-quiet-hours".into());
    let f = rt.state.transport.catalog.fixtures().unwrap();
    let dest = "destination:demo-quiet-hours";
    wait_for(&mut rt, "playlist", |rt| rt.find(dest).is_some());
    rt.click(dest);
    wait_for(&mut rt, "added", |_| {
        f.added(&list) == [videos[0].id.clone()]
    });
    menu(&mut rt, 0, "song-block");
    wait_for(&mut rt, "block", |rt| {
        rt.state.filters.why(&videos[2]).is_some()
    });
    assert!(rt.state.filters.why(&videos[1]).is_none());
    rt.state
        .browse
        .pick(1, 2)
        .activate(&mut rt.state, Action::Play);
    wait_for(&mut rt, "explicit pick", |rt| playing(rt, 2));
    rt.state
        .event(UiEvent::Together(Some(crate::rooms::tests::room(
            false,
            TogetherPhase::Open,
        ))));
    let before = rt.state.transport.catalog.play_id();
    rt.state
        .browse
        .pick(1, 0)
        .activate(&mut rt.state, Action::Play);
    assert_eq!(before, rt.state.transport.catalog.play_id());
    assert_eq!(
        rt.state.said().as_deref(),
        Some("Leave the room to play your own music")
    );
}

#[cfg(feature = "probe")]
pub(crate) fn station_search(url: &str) -> State {
    let mut s = crate::probe::start("recorded-search", true).unwrap();
    settle_detail(&mut s);
    let fixtures = s.transport.catalog.fixtures().unwrap();
    let mut station = fixtures
        .search(SearchFilter::Videos)
        .unwrap()
        .songs
        .remove(0);
    station.id = TrackId("station-001".into());
    station.video_type = VideoType::Live;
    station.duration = None;
    station.thumbnail = Some(url.into());
    s.browse.content.top = Some(HomeItem::Track(station));
    s
}

#[cfg(feature = "probe")]
#[test]
fn videos_keep_a_live_confirmation_from_either_search_through_playback() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for music_live in [false, true] {
        let mut s = crate::probe::start("recorded-search", true).unwrap();
        let f = s.transport.catalog.fixtures().unwrap();
        let video = f.search(SearchFilter::Videos).unwrap().songs.remove(0);
        let mut station = video.clone();
        station.video_type = VideoType::Live;
        station.duration = None;
        let (music, youtube) = if music_live {
            (station, video)
        } else {
            (video, station)
        };
        let id = music.id.clone();
        f.answer_music_videos(Some(Ok(vec![music])));
        f.answer_youtube_videos(Some(Ok(vec![youtube])));
        select_filter(&mut s, SearchFilter::Videos);
        crate::probe::wait(&mut s, perf_ready).unwrap();
        let groups = &s.browse.content.groups;
        assert_eq!(groups.len(), 1);
        let rows = groups[0].rows.tracks().unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].is_live() && rows[0].duration.is_none());
        let mut rt = crate::probe::reduced(s, (1100., 800.));
        rt.find_by_role("text", "Live").unwrap();
        assert!(rt.accessibility_tree().nodes.iter().any(|(_, n)| {
            n.author_id() == Some("browse-menu-0-0")
                && n.label().is_some_and(|l| l.starts_with("Station menu"))
        }));
        rt.click("browse-track-0-0");
        crate::probe::wait(&mut rt.state, |s| Ok(s.live().is_some())).unwrap();
        rt.frame(1. / 60.);
        assert_eq!(rt.state.current().unwrap().id, id);
        assert!(rt.find("seek").is_none());
    }
}

#[cfg(feature = "probe")]
#[test]
fn videos_tab_fetches_youtube_only_when_open_dedups_and_drops_late_answers() {
    let mut s = crate::probe::start("recorded-search", true).unwrap();
    let f = s.transport.catalog.fixtures().unwrap();
    // All and other tabs never send the signed-out YouTube request.
    assert_eq!(f.reads("search_all_videos"), 0);
    select_filter(&mut s, SearchFilter::Songs);
    crate::probe::wait(&mut s, perf_ready).unwrap();
    assert_eq!(f.reads("search_all_videos"), 0);

    // Prepare overlapping IDs between YouTube Music and YouTube to prove dedup.
    let music = f.search(SearchFilter::Videos).unwrap().songs;
    let mut yt = f.search_youtube_videos().unwrap();
    let overlap = music[0].clone();
    let dup_in_yt = yt[0].clone();
    let unique_yt = yt[1].clone();
    yt = vec![
        overlap.clone(),
        dup_in_yt.clone(),
        dup_in_yt.clone(),
        unique_yt.clone(),
    ];
    f.answer_music_videos(Some(Ok(music.clone())));
    f.answer_youtube_videos(Some(Ok(yt)));
    let reads_before = (f.reads("search_videos"), f.reads("search_all_videos"));

    // Opening Videos sends both requests once and deduplicates by track ID.
    select_filter(&mut s, SearchFilter::Videos);
    let stale = s.browse.generation;
    let origin = s.source();
    crate::probe::wait(&mut s, perf_ready).unwrap();
    assert_eq!(f.reads("search_videos"), reads_before.0 + 1);
    assert_eq!(f.reads("search_all_videos"), reads_before.1 + 1);
    assert_eq!(s.browse.content.groups.len(), 2);
    assert_eq!(s.browse.content.groups[0].name, "");
    assert_eq!(s.browse.content.groups[1].name, "More from YouTube");
    let music_ids: Vec<_> = s.browse.content.groups[0]
        .rows
        .tracks()
        .unwrap()
        .iter()
        .map(|t| &t.id)
        .collect();
    let yt_ids: Vec<_> = s.browse.content.groups[1]
        .rows
        .tracks()
        .unwrap()
        .iter()
        .map(|t| &t.id)
        .collect();
    assert!(music_ids.contains(&&overlap.id));
    assert_eq!(yt_ids, vec![&dup_in_yt.id, &unique_yt.id]);

    // Switching away and back reuses the completed tab without a second request.
    select_filter(&mut s, SearchFilter::Songs);
    assert!(!s.browse.loading());
    // A late YouTube answer from the old Videos visit is ignored on another tab.
    let late = || {
        Update::Videos(
            VideoSource::YouTube,
            Err(ApiError::Network("late".into())),
            None,
        )
    };
    receive(&mut s, stale, origin.clone(), late());
    assert!(s.browse.error.is_none());
    select_filter(&mut s, SearchFilter::Videos);
    assert!(!s.browse.loading());
    assert_eq!(f.reads("search_all_videos"), reads_before.1 + 1);

    // A newer query drops any late answer from the old query.
    search_filtered(&mut s, "other".into(), SearchFilter::Videos);
    receive(
        &mut s,
        stale,
        origin.clone(),
        Update::Videos(VideoSource::YouTube, Ok(vec![dup_in_yt.clone()]), None),
    );
    receive(&mut s, stale, origin, late());
    assert!(s.browse.loading() && s.browse.error.is_none());
    crate::probe::wait(&mut s, perf_ready).unwrap();
    assert_eq!(f.reads("search_all_videos"), reads_before.1 + 2);

    // Navigating away and going Back restores the Videos tab without refetching.
    crate::search::search(&mut s, "quick".into());
    assert_eq!(search_filter(&s), Some(SearchFilter::All));
    s.back();
    assert_eq!(query(&s), Some("other"));
    assert_eq!(search_filter(&s), Some(SearchFilter::Videos));
    assert!(!s.browse.loading());
    assert_eq!(f.reads("search_all_videos"), reads_before.1 + 2);
    s.back();
    assert_eq!(query(&s), Some("music"));
    assert_eq!(search_filter(&s), Some(SearchFilter::Videos));
    assert!(!s.browse.loading());
    assert_eq!(f.reads("search_all_videos"), reads_before.1 + 2);

    // When all YouTube videos duplicate Music (or YouTube is empty), no second heading appears.
    f.answer_youtube_videos(Some(Ok(vec![overlap])));
    search_filtered(&mut s, "dedup-all".into(), SearchFilter::Videos);
    crate::probe::wait(&mut s, perf_ready).unwrap();
    assert_eq!(s.browse.content.groups.len(), 1);
    assert_eq!(s.browse.content.groups[0].name, "");
}

#[cfg(feature = "probe")]
#[test]
fn changing_filters_reuses_results_and_back_restores_the_prior_query() {
    let mut s = crate::probe::start("search", true).unwrap();
    let first = s.browse.generation;
    let tracks = s.browse.content.groups[0].rows.len();
    assert!(tracks > 0);
    select_filter(&mut s, SearchFilter::Albums);
    assert!(s.browse.task.is_some());
    select_filter(&mut s, SearchFilter::All);
    assert!(s.browse.task.is_none());
    assert_ne!(s.browse.generation, first);
    assert_eq!(s.browse.content.groups[0].rows.len(), tracks);
    s.browse.content.groups.clear();
    assert!(s.browse.content.top.is_some());
    select_filter(&mut s, SearchFilter::Albums);
    select_filter(&mut s, SearchFilter::All);
    assert!(s.browse.task.is_none() && s.browse.content.top.is_some());
    select_filter(&mut s, SearchFilter::Albums);
    search(&mut s, "another artist".into());
    assert!(s.browse.search_tabs.is_empty());
    s.back();
    assert_eq!(
        s.browse.search,
        Some(("music".into(), SearchFilter::Albums))
    );
    s.forward();
    assert_eq!(query(&s), Some("another artist"));
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let rt = still(
        crate::probe::start("still-search", true).unwrap(),
        (1100., 600.),
    );
    assert!(rt.find_by_role("radiogroup", "Search results").is_ok());
}

#[cfg(feature = "probe")]
#[test]
fn history_ignores_repeated_liked_songs() {
    use rune::tooling::HeadlessScopeGuard;

    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("home", true).unwrap();
    let mut rt = window(s, (1280., 800.));
    rt.click("liked-songs");
    assert!(showing_liked(&rt.state));
    let visit = rt.state.browse.visit;
    rt.click("liked-songs");
    assert_eq!(rt.state.browse.visit, visit);
    rt.state.back();
    assert_eq!(rt.state.page, Page::Home);
}

#[cfg(feature = "probe")]
#[test]
fn history_replacing_the_library_tab_discards_forward() {
    use rune::tooling::HeadlessScopeGuard;

    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("library", true).unwrap();
    let mut rt = window(s, (1280., 800.));
    rt.click("library-albums");
    wait_for(&mut rt, "albums", |rt| perf_ready(&rt.state).unwrap());
    rt.update(|s, _| open(s, Detail::Album(AlbumId("album".into()))));
    assert_eq!(rt.state.page, Page::List);
    rt.update(|s, _| s.back());
    wait_for(&mut rt, "albums again", |rt| perf_ready(&rt.state).unwrap());
    assert!(rt.state.browse.tab == Tab::Albums && rt.state.can_forward());
    rt.click("library-songs");
    assert!(rt.state.browse.tab == Tab::Liked);
    rt.state.forward();
    assert_eq!(rt.state.page, Page::Library);
    rt.state.back();
    assert_eq!(rt.state.page, Page::Home);
}

/// Play on the page is for the whole artist. A press on one of the top songs plays those.
#[cfg(feature = "probe")]
#[test]
fn play_on_an_artists_page_goes_on_after_the_top_songs() {
    use featherplay_controller::controller::Action as Sent;
    use rune::tooling::HeadlessScopeGuard;
    use std::time::{Duration, Instant};

    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("recorded-playlist", true).unwrap();
    let place = ArtistId("artist".into());
    open(&mut s, Detail::Artist(place.clone()));
    settle_detail(&mut s);
    let artist = s.transport.catalog.fixtures().unwrap().artist().unwrap();
    let mut actions = s.transport.capture_actions();
    let mut rt = window(s, (1280., 800.));
    rt.frame(0.25);
    // What is sent to the player within `time`, or until there are `n`.
    let mut sent = |rt: &mut rune::Runtime<State>, n: usize, time: f32| {
        let mut all = Vec::new();
        let until = Instant::now() + Duration::from_secs_f32(time);
        while all.len() < n && Instant::now() < until {
            std::thread::park_timeout(Duration::from_millis(4));
            rt.frame(1. / 60.);
            while let Ok(action) = actions.try_recv() {
                if let Sent::QueueFrom(edit, ..) = action {
                    all.push(edit);
                }
            }
        }
        all
    };
    rt.click("browse-play-0");
    let edits = sent(&mut rt, 2, 10.);
    let [
        QueueAction::PlayFrom {
            tracks,
            start: 0,
            from,
            ..
        },
        QueueAction::Extend {
            order: None,
            tracks: rest,
            mix: false,
            from: same,
        },
    ] = &edits[..]
    else {
        panic!("{} edits", edits.len());
    };
    assert_eq!(*tracks, artist.top_songs);
    assert!(!rest.is_empty() && rest.iter().all(|t| tracks.iter().all(|top| top.id != t.id)));
    assert_eq!(from, same);
    assert_eq!(from.page, Some(Place::Artist(place)));

    rt.update(|s, _| {
        let pick = Pick {
            generation: s.browse.generation,
            revision: s.browse.order.revision,
            group: 0,
            index: 1,
        };
        pick.activate(s, Action::Play);
    });
    let edits = sent(&mut rt, 2, 0.5);
    assert!(matches!(
        &edits[..],
        [QueueAction::PlayFrom { tracks, start: 1, .. }] if *tracks == artist.top_songs
    ));
}

#[cfg(feature = "probe")]
fn library_at(kind: &str, list: bool, count: usize, width: f32, top: f32) -> rune::Runtime<State> {
    let mut s = crate::probe::start("still-library", true).unwrap();
    page_sample(&mut s, kind);
    fill_library(&mut s, count);
    s.settings.library_list_view = list;
    let mut rt = still(s, (width, 760.));
    rt.update(|s, tx| tx.scroll_to_instant(crate::scene::list(s), 0., top));
    rt.frame(0.);
    rt
}

#[cfg(feature = "probe")]
#[test]
fn new_library_items_show_at_the_very_top() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for list in [true, false] {
        let mut rt = library_at("playlists", list, 192, 1199., 0.);
        rt.update(|s, _| drop(s.hold_reply(refresh)));
        rt.frame(0.);
        rt.update(|s, _| answer_refresh(s, 6));
        for _ in 0..20 {
            rt.frame(1. / 60.);
        }
        let page = crate::scene::list(&rt.state);
        assert_eq!(rt.scroll_offset_f64(&page).unwrap().1, 0., "list {list}");
    }
}

#[cfg(feature = "probe")]
fn wheel_down(ticks: f32) -> rune::WheelEvent {
    rune::WheelEvent::new(0., -60. * ticks)
        .notch(true)
        .ticks(Some(-ticks))
        .ticks_x(Some(0.))
        .at(360., 350.)
}

#[cfg(feature = "probe")]
fn answer_refresh(s: &mut State, added: usize) {
    let group = if s.browse.content.all { 2 } else { 0 };
    let Rows::Cards(items) = &s.browse.content.groups[group].rows else {
        panic!()
    };
    let mut items = items.clone();
    for i in 0..added {
        let HomeItem::Playlist(mut list) = items[0].clone() else {
            panic!()
        };
        list.id = PlaylistId(format!("new-{i}"));
        items.insert(0, HomeItem::Playlist(list));
    }
    let data = Content::single(Rows::Cards(items));
    let reply = if group == 0 {
        Update::Loaded(data)
    } else {
        Update::Shelf(group, data)
    };
    receive(s, s.browse.generation, s.source(), reply);
    receive(s, s.browse.generation, s.source(), Update::End(Ok(())));
}

#[cfg(feature = "probe")]
#[test]
fn a_scroll_with_a_library_reply_is_kept_on_the_next_resize() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = library_at("albums", true, 192, 1199., 2900.);
    let page = crate::scene::list(&rt.state);
    rt.set_viewport((1199., 761.), 1.);
    for _ in 0..15 {
        rt.frame(1. / 60.);
    }
    rt.update(|s, _| drop(s.hold_reply(refresh)));
    for _ in 0..15 {
        rt.frame(1. / 60.);
    }
    let Rows::Cards(items) = &rt.state.browse.content.groups[0].rows else {
        panic!()
    };
    let mut items = items.clone();
    let HomeItem::Album(mut a) = items[0].clone() else {
        panic!()
    };
    a.id = AlbumId("new".into());
    items.insert(0, HomeItem::Album(a));
    rt.update(|s, _| replace_cards(s, items));
    assert!(rt.accessibility_action(&page, rune::a11y::Action::ScrollDown, None));
    for _ in 0..15 {
        rt.frame(1. / 60.);
    }
    let at = rt.scroll_offset_f64(&page).unwrap().1;
    assert!(at > 3500., "the scroll reached {at}");
    rt.set_viewport((1199., 762.), 1.);
    for _ in 0..15 {
        rt.frame(1. / 60.);
    }
    let after = rt.scroll_offset_f64(&page).unwrap().1;
    assert!((at - after).abs() < 0.1, "from {at} to {after}");
}

#[cfg(feature = "probe")]
#[test]
fn a_scroll_during_a_library_resize_reaches_the_next_page() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = library_at("playlists", false, 192, 1199., 2900.);
    let page = crate::scene::list(&rt.state);
    rt.set_viewport((1199., 761.), 1.);
    for _ in 0..15 {
        rt.frame(1. / 60.);
    }
    assert!(rt.accessibility_action(&page, rune::a11y::Action::ScrollDown, None));
    rt.set_viewport((1199., 762.), 1.);
    for _ in 0..15 {
        rt.frame(1. / 60.);
    }
    let at = rt.scroll_offset_f64(&page).unwrap().1;
    assert!(at > 3500., "the scroll reached {at}");
}

#[cfg(feature = "probe")]
fn replace_cards(s: &mut State, items: Vec<HomeItem>) {
    let data = Content::single(Rows::Cards(items));
    receive(s, s.browse.generation, s.source(), Update::Loaded(data));
    receive(s, s.browse.generation, s.source(), Update::End(Ok(())));
}

#[cfg(feature = "probe")]
#[test]
fn an_album_stays_in_sight_when_a_reply_and_resize_arrive_together() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = library_at("albums", false, 192, 1199., 2900.);
    rt.set_viewport((1199., 761.), 1.);
    rt.frame(0.25);
    let card = "card-album-80";
    let y = rt.presented(card).unwrap().0[1];
    let Rows::Cards(items) = &rt.state.browse.content.groups[0].rows else {
        panic!()
    };
    let changed = items[1..].to_vec();
    rt.update(|s, _| drop(s.hold_reply(refresh)));
    rt.frame(0.);
    rt.update(|s, _| replace_cards(s, changed));
    rt.set_viewport((808., 761.), 1.);
    rt.frame(0.25);
    let after = rt.presented(card).map(|p| p.0[1]);
    assert!(
        after.is_some_and(|at| (at - y).abs() < 0.1),
        "from {y} to {after:?}"
    );
}

#[cfg(feature = "probe")]
#[test]
fn a_playlist_returning_after_one_reply_recovers_its_row() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = library_at("playlists", false, 192, 1199., 2900.);
    let card = "card-list-84";
    let y = rt.presented(card).unwrap().0[1];
    let Rows::Cards(items) = &rt.state.browse.content.groups[0].rows else {
        panic!()
    };
    let mut missing = items.clone();
    missing.remove(84);
    let back = items.clone();
    rt.set_viewport((808., 760.), 1.);
    rt.frame(0.25);
    for items in [missing, back] {
        rt.update(|s, _| drop(s.hold_reply(refresh)));
        rt.frame(0.);
        rt.update(|s, _| replace_cards(s, items));
        rt.frame(0.25);
    }
    rt.set_viewport((1199., 760.), 1.);
    rt.frame(0.25);
    let after = rt.presented(card).unwrap().0[1];
    assert!((after - y).abs() < 0.1, "from {y} to {after}");
}

#[cfg(feature = "probe")]
#[test]
fn a_short_library_keeps_the_first_row_when_no_card_fits() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-library", true).unwrap();
    page_sample(&mut s, "playlists");
    fill_library(&mut s, 192);
    let mut rt = still(s, (1199., 360.));
    rt.update(|s, tx| tx.scroll_to_instant(crate::scene::list(s), 0., 2900.));
    rt.frame(0.25);
    let card = "card-list-84";
    let y = rt.presented(card).unwrap().0[1];
    for width in [1200., 1199.] {
        rt.set_viewport((width, 360.), 1.);
        rt.frame(0.25);
    }
    let after = rt.presented(card).unwrap().0[1];
    assert!((after - y).abs() < 0.1, "from {y} to {after}");
}

#[cfg(feature = "probe")]
#[test]
fn a_library_refresh_keeps_the_card_from_before_the_resize() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (kind, count, top, card, width, added) in [
        ("all", 48, 565., "card-album-5", Some(808.), 0),
        ("playlists", 192, 2900., "card-list-84", None, 0),
        // The extra row pushes the card past its temporary neighbours.
        ("playlists", 192, 2900., "card-list-84", Some(1200.), 6),
    ] {
        let mut rt = library_at(kind, false, count, 1199., top);
        let y = rt.presented(card).unwrap().0[1];
        rt.update(|s, _| drop(s.hold_reply(refresh)));
        rt.frame(0.25);
        let change = |rt: &mut rune::Runtime<State>, width| {
            if let Some(width) = width {
                rt.set_viewport((width, 760.), 1.);
            } else {
                rt.update(|s, _| s.toggle_queue());
            }
            rt.frame(0.25);
        };
        change(&mut rt, width);
        // All has room for only four albums here.
        let visible = if kind == "all" { "card-album-3" } else { card };
        rt.update(|s, _| answer_refresh(s, added));
        rt.frame(0.25);
        assert!((rt.presented(visible).unwrap().0[1] - y).abs() < 0.1);
        change(&mut rt, width.map(|_| 1199.));
        let now = rt.presented(card).unwrap().0[1];
        assert!((now - y).abs() < 0.1, "{card} at {now} instead of {y}");
    }
}

#[cfg(feature = "probe")]
#[test]
fn the_first_album_stays_whole_when_the_header_changes_height() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (kind, list, card) in [
        ("albums", true, "card-album-0"),
        ("albums", false, "card-album-0"),
        ("all", false, "card-list-0"),
    ] {
        let mut rt = library_at(kind, list, 192, 799., 0.);
        let start = rt.presented(card).unwrap().0[1];
        for ticks in [2., 1., 0.] {
            rt.update(|s, tx| tx.scroll_to_instant(crate::scene::list(s), 0., 0.));
            rt.frame(0.);
            if ticks > 0. {
                rt.wheel_event(wheel_down(ticks));
                rt.frame(0.25);
            }
            let y = rt.presented(card).unwrap().0[1];
            assert!(
                (y - (start - 60. * ticks)).abs() < 0.1,
                "{ticks} ticks: {y}"
            );
            rt.set_viewport((800., 760.), 1.);
            rt.frame(0.25);
            let wide = rt.presented(card).unwrap().0[1];
            rt.set_viewport((799., 760.), 1.);
            rt.frame(0.25);
            let now = rt.presented(card).unwrap().0[1];
            assert!(
                wide >= 100. && (now - y).abs() < 0.1,
                "list {list}: {y} to {wide} to {now}"
            );
        }
    }
}

#[cfg(feature = "probe")]
#[test]
fn a_library_resize_keeps_the_screen_readers_scroll() {
    use rune::a11y::Action::{Focus, ScrollDown, ScrollIntoView};
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (list, card) in [(true, "card-album-69"), (false, "card-album-95")] {
        let mut rt = library_at("albums", list, 192, 1199., 2900.);
        rt.set_viewport((1199., 761.), 1.);
        rt.frame(0.25);
        if list {
            assert!(rt.accessibility_action(card, ScrollIntoView, None));
            rt.frame(0.25);
            assert!(rt.accessibility_action(card, Focus, None));
        } else {
            assert!(rt.accessibility_action(&crate::scene::list(&rt.state), ScrollDown, None));
        }
        rt.frame(0.25);
        let y = rt.presented(card).unwrap().0[1];
        assert!((100.0..610.).contains(&y));
        rt.set_viewport((1199., 762.), 1.);
        rt.frame(0.25);
        let now = rt.presented(card).unwrap().0[1];
        assert!((now - y).abs() < 0.1, "{card} at {now} instead of {y}");
        if list {
            assert_eq!(rt.presented_focus_key(), Some(card));
        }
    }
}

#[cfg(feature = "probe")]
#[test]
fn a_wheel_notch_at_the_end_keeps_the_library_place() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = library_at("playlists", false, 24, 1199., 220.);
    let key = crate::scene::list(&rt.state);
    rt.set_viewport((1199., 1920.), 1.);
    rt.frame(0.25);
    let end = rt.scroll_offset_f64(&key).unwrap().1;
    assert!(end < 220.);
    rt.wheel_event(wheel_down(1.));
    rt.frame(0.25);
    assert_eq!(rt.scroll_offset_f64(&key).unwrap().1, end);
    rt.set_viewport((1199., 760.), 1.);
    rt.frame(0.25);
    let top = rt.scroll_offset_f64(&key).unwrap().1;
    assert!((top - 220.).abs() < 0.1, "returned to {top}");

    rt.set_system_reduced_motion(false);
    rt.frame(0.);
    rt.wheel_event(wheel_down(1.));
    rt.frame(1. / 60.);
    rt.frame(1. / 60.);
    let moving = rt.scroll_offset_f64(&key).unwrap().1;
    assert!(rt.state.wheel.scrolling() && moving > top && moving < top + 60.);
    rt.set_viewport((1199., 761.), 1.);
    rt.frame(0.);
    let now = rt.scroll_offset_f64(&key).unwrap().1;
    assert!((now - moving).abs() < 0.1, "glide at {moving}, now {now}");
}

#[cfg(feature = "probe")]
#[test]
fn the_library_returns_to_the_first_whole_album_after_layout_changes() {
    use featherplay_store::CardSize::{Compact, Large, Standard};
    use rune::a11y::Action::{Focus, ScrollDown};
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = library_at("albums", false, 192, 1199., 2900.);
    let page = crate::scene::list(&rt.state);
    for (width, height, size, list, queue) in [
        (1200., 830., Large, false, true),
        (799., 680., Compact, true, false),
        (800., 720., Standard, false, true),
        (640., 940., Large, true, false),
        (2300., 1280., Compact, false, true),
    ] {
        let (card, y) = (0..192)
            .find_map(|i| {
                let key = format!("card-album-{i}");
                let [_, y, _, h] = rt.presented(&key)?.0;
                (y >= 100. && y + h <= 656.).then_some((key, y))
            })
            .unwrap();
        let change = |rt: &mut rune::Runtime<State>, window, size, lines| {
            rt.set_viewport(window, 1.);
            rt.update(|s, _| {
                s.settings.card_size = size;
                s.settings.library_list_view = lines;
                if queue {
                    s.toggle_queue();
                }
            });
            rt.frame(0.25);
        };
        change(&mut rt, (width, height), size, list);
        if width == 799. {
            rt.update(|s, _| {
                drop(s.hold_reply(refresh));
                answer_refresh(s, 0);
            });
            rt.frame(0.25);
        }
        change(&mut rt, (1199., 760.), Standard, false);
        let now = rt.presented(&card).unwrap().0[1];
        assert!((now - y).abs() < 0.1, "{card} after {width}: {y} to {now}");
        if width == 1200. {
            assert!(rt.accessibility_action(&page, ScrollDown, None));
            rt.frame(0.25);
        } else if width == 800. {
            assert!(rt.accessibility_action(&card, Focus, None));
            rt.frame(0.25);
            assert_eq!(rt.presented_focus_key(), Some(card.as_str()));
        }
    }
}

#[cfg(feature = "probe")]
#[test]
fn the_library_keeps_one_card_through_resizing_and_zoom() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let down = (790..1200).rev().step_by(7).chain([790]).map(|w| (w, 100));
    let drag = down.clone().chain(down.rev()).collect::<Vec<_>>();
    let jump = [(1199, 100), (799, 100), (1199, 100)];
    let zoom = [(1100, 100), (1100, 150), (1100, 100)];
    let reset = [(808, 150), (808, 100), (808, 150)];
    for (kind, list, top, card, height, steps) in [
        ("all", false, 390., "card-album-0", 760., &jump[..]),
        ("all", false, 565., "card-album-5", 760., &drag),
        ("all", true, 390., "card-album-0", 760., &drag),
        ("playlists", false, 2900., "card-list-96", 850., &zoom),
        // In the shorter window, the card has to move up to clear the bar.
        ("playlists", false, 2900., "card-list-96", 720., &zoom),
        ("albums", false, 1200., "card-album-24", 850., &reset),
    ] {
        let mut s = crate::probe::start("still-library", true).unwrap();
        s.settings.library_list_view = list;
        s.settings.zoom = steps[0].1;
        page_sample(&mut s, kind);
        fill_library(&mut s, if kind == "all" { 48 } else { 192 });
        let mut rt = still(s, (steps[0].0 as f32, height));
        let key = crate::scene::list(&rt.state);
        rt.update(|_, tx| tx.scroll_to_instant(key.clone(), 0., top));
        rt.frame(0.);
        let y = rt.presented(card).unwrap().0[1];
        for &(width, zoom) in &steps[1..] {
            rt.set_viewport((width as f32, height), 1.);
            if rt.state.settings.zoom != zoom {
                rt.update(|s, _| s.settings.zoom = zoom);
            }
            rt.step_headless(1. / 60.);
            // With two columns All shows only four albums. Keep the last of those in sight.
            let shown = if card == "card-album-5" && rt.presented("card-album-4").is_none() {
                "card-album-3"
            } else {
                card
            };
            let [_, now, _, h] = rt.presented(shown).unwrap().0;
            let bar = rt.presented("player-bar").unwrap().0[1];
            let wanted = y.min(bar - h);
            assert!(
                (now - wanted).abs() < 0.1,
                "{shown} at {width} {zoom}%: {wanted} vs {now}"
            );
        }
        assert!((rt.presented(card).unwrap().0[1] - y).abs() < 0.1);
        assert!((rt.scroll_offset_f64(&key).unwrap().1 - f64::from(top)).abs() < 0.1);
    }
}

#[cfg(feature = "probe")]
#[test]
fn the_first_whole_library_card_stays_put_across_column_changes() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (width, top, card, after_end) in [
        (1199., 2900., "card-list-84", "card-list-180"),
        (808., 7866.4, "card-album-68", "card-album-188"),
    ] {
        let kind = if width == 808. { "albums" } else { "playlists" };
        let mut rt = library_at(kind, false, 192, width, top);
        let y = rt.presented(card).unwrap().0[1];
        assert!(y > 100., "{card} at {y}");
        for resize in [Some(width + 1.), Some(width), None, None] {
            if let Some(next) = resize {
                rt.set_viewport((next, 760.), 1.);
            } else {
                rt.update(|s, _| s.toggle_queue());
            }
            for _ in 0..2 {
                rt.frame(1. / 60.);
                let now = rt.presented(card).unwrap().0[1];
                assert!((now - y).abs() < 0.1, "{card} at {resize:?}: {y} to {now}");
            }
        }
        let list = crate::scene::list(&rt.state);
        assert!((rt.scroll_offset_f64(&list).unwrap().1 - f64::from(top)).abs() < 0.1);
        rt.wheel_event(rune::WheelEvent::new(0., 8.).at(360., 350.).precise(true));
        rt.frame(0.);
        assert!((rt.scroll_offset_f64(&list).unwrap().1 - f64::from(top - 8.)).abs() < 0.1);
        rt.update(|s, _| s.toggle_queue());
        rt.frame(0.);
        assert!((rt.presented(card).unwrap().0[1] - y - 8.).abs() < 0.1);

        // End scrolls on behalf of the keyboard. Resizing must not undo it.
        rt.update(|s, _| s.toggle_queue());
        rt.frame(0.);
        rt.update(|_, tx| tx.focus(card, true));
        rt.frame(0.);
        assert_eq!(rt.presented_focus_key(), Some(card));
        type_key(&mut rt, rune::Key::End, rune::Mods::NONE);
        rt.frame(0.25);
        let y = rt.presented(after_end).unwrap().0[1];
        assert!(y > 100.);
        rt.set_viewport((width + 1., 760.), 1.);
        rt.frame(0.);
        let now = rt.presented(after_end).unwrap().0[1];
        assert!(
            (now - y).abs() < 0.1,
            "{after_end} at {width}: {y} to {now}"
        );
    }
}

/// Where a shelf's first whole card stands, below the start of its heading.
/// The scroll window itself starts earlier, to fade what goes on.
#[cfg(feature = "probe")]
fn first_cover(rt: &rune::Runtime<State>, shelf: &str) -> f32 {
    let all = rt.elements();
    let window = all
        .iter()
        .position(|e| e.key.as_deref() == Some(shelf))
        .unwrap();
    let heading = all[..window]
        .iter()
        .rfind(|e| e.rect[3] == 36. && e.rect[2] > 200.);
    heading.unwrap().rect[0]
}

#[cfg(feature = "probe")]
#[test]
fn an_artist_arrow_just_after_resizing_turns_a_whole_page() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("artist", true).unwrap();
    let Rows::Cards(items) = &mut s.browse.content.groups[1].rows else {
        panic!()
    };
    items.resize(72, items[0].clone());
    let card = |i: usize| format!("browse-card-1-{i}-{}", card_id(&items[i]));
    let (here, next) = (card(12), card(16));
    let mut rt = still(s, (808., 1440.));
    let shelf = format!("shelf-{}-1", rt.state.browse.generation);
    let turn = |rt: &mut rune::Runtime<State>, dir| {
        rt.click(&format!("{shelf}-{dir}"));
        rt.frame(0.25);
        rt.frame(0.25);
        rt.state.browse.order.shelves[&1]
    };
    for first in [3, 6, 9, 12] {
        assert_eq!(turn(&mut rt, 1), first);
    }
    rt.set_viewport((640., 1440.), 1.);
    rt.frame(1. / 60.);
    let left = first_cover(&rt, &shelf);
    assert_eq!(turn(&mut rt, 1), 16);
    assert!((rt.presented(&next).unwrap().0[0] - left).abs() < 0.1);
    assert_eq!(turn(&mut rt, -1), 12);
    assert!((rt.presented(&here).unwrap().0[0] - left).abs() < 0.1);
}

#[cfg(feature = "probe")]
#[test]
fn an_artists_albums_keep_the_first_card_beside_up_next() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    artist_albums((808., 1400.), None);
    for width in [1200., 1100.] {
        artist_albums((1199., 1440.), Some(width));
    }
}

#[cfg(feature = "probe")]
fn artist_albums(size: (f32, f32), resize: Option<f32>) {
    let mut s = crate::probe::start("artist", true).unwrap();
    let Rows::Cards(items) = &mut s.browse.content.groups[1].rows else {
        panic!()
    };
    items.resize(27, items[0].clone());
    let id = card_id(&items[6]).to_owned();
    let card = |i| format!("browse-card-1-{i}-{id}");
    let mut rt = still(s, size);
    let shelf = format!("shelf-{}-1", rt.state.browse.generation);
    let turn = |rt: &mut rune::Runtime<State>, dir| {
        rt.click(&format!("{shelf}-{dir}"));
        rt.frame(0.25);
        rt.frame(0.25);
    };
    let first = |rt: &rune::Runtime<State>, i| {
        let left = first_cover(rt, &shelf);
        let x = rt.presented(&card(i)).unwrap().0[0];
        assert!((x - left).abs() < 0.1, "card {i} at {x} vs {left}");
        assert_eq!(rt.state.browse.order.shelves[&1], i);
    };
    turn(&mut rt, 1);
    turn(&mut rt, 1);
    first(&rt, 6);
    if let Some(width) = resize {
        rt.set_viewport((width, size.1), 1.);
        rt.frame(0.25);
        rt.frame(0.25);
        first(&rt, 6);
        turn(&mut rt, 1);
        first(&rt, 9);
        turn(&mut rt, -1);
        first(&rt, 6);
        return;
    }
    for _ in 0..2 {
        rt.update(|s, _| s.toggle_queue());
        rt.frame(0.);
        rt.frame(0.25);
        first(&rt, 6);
    }
    // The header stays beside the albums at these widths. Check each
    // resize frame, including a jump and a drag at 150% scale.
    for px in [1300, 1500, 1700, 1300, 1301, 1302, 1303] {
        rt.set_viewport((px as f32 / 1.5, 1400.), 1.5);
        rt.frame(1. / 60.);
        first(&rt, 6);
    }
    rt.set_viewport((640., 1400.), 1.);
    rt.frame(0.);
    first(&rt, 6);
    // Four cards fit. From the last full page, go back four cards.
    for _ in 0..5 {
        turn(&mut rt, 1);
    }
    first(&rt, 23);
    turn(&mut rt, -1);
    first(&rt, 19);
}

#[cfg(feature = "probe")]
fn fill_library(s: &mut State, count: usize) {
    for group in s.browse.content.groups.iter_mut().take(3) {
        let Rows::Cards(items) = &mut group.rows else {
            panic!()
        };
        items.resize(count, items[0].clone());
        for (i, item) in items.iter_mut().enumerate() {
            match item {
                HomeItem::Playlist(p) => p.id = PlaylistId(format!("list-{i}")),
                HomeItem::Album(a) => a.id = AlbumId(format!("album-{i}")),
                HomeItem::Artist(a) => a.id = ArtistId(format!("artist-{i}")),
                _ => panic!(),
            }
        }
    }
    s.browse.order.rebuild(&s.browse.content);
}

#[cfg(feature = "probe")]
#[test]
fn the_library_uses_the_whole_page_without_saved_albums() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-library", true).unwrap();
    fill_library(&mut s, 48);
    let Rows::Cards(albums) = &mut s.browse.content.groups[1].rows else {
        panic!()
    };
    albums.clear();
    s.browse.order.rebuild(&s.browse.content);
    s.browse.content.groups[1].fill = Fill::Waiting;
    let mut rt = still(s, (808., 940.));
    let right = |rt: &rune::Runtime<State>, key: &str| {
        let [x, _, w, _] = rt.presented(key).unwrap().0;
        x + w
    };
    assert!(right(&rt, "library-grid-All") < right(&rt, "library-shelf"));
    rt.update(|s, _| s.browse.content.groups[1].fill = Fill::Ready);
    let full = |rt: &mut rune::Runtime<State>| {
        rt.frame(0.);
        assert!(rt.presented("last-added").is_none());
        assert_eq!(
            right(rt, "library-grid-All"),
            right(rt, "library-shelf"),
            "{:?}",
            rt.state.browse.content.groups[1].fill
        );
    };
    for width in [808., 1100., 1280.] {
        rt.set_viewport((width, 940.), 1.);
        full(&mut rt);
        for reply in [
            Update::Shelf(1, Content::single(Rows::Cards(vec![]))),
            Update::ShelfFailed(1, ApiError::Network("offline".into())),
        ] {
            rt.update(|s, _| drop(s.hold_reply(refresh)));
            full(&mut rt);
            rt.update(|s, _| receive(s, s.browse.generation, s.source(), reply));
            full(&mut rt);
        }
    }
}

#[cfg(feature = "probe")]
#[test]
fn small_artist_and_library_shelves_reach_the_page_edge() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (page, width, open) in [
        ("artist", 480., false),
        ("search", 808., false),
        ("library", 808., true),
    ] {
        let mut s = crate::probe::start(page, true).unwrap();
        if page == "artist"
            && let Rows::Cards(items) = &mut s.browse.content.groups[1].rows
        {
            items.resize(12, items[0].clone());
        }
        let mut rt = still(s, (width, 940.));
        if open {
            rt.update(|s, _| s.toggle_queue());
        }
        rt.frame(0.);
        rt.frame(0.25);
        let key = if page == "library" {
            "library-shelf".to_owned()
        } else {
            format!("shelf-{}-1", rt.state.browse.generation)
        };
        let [left, _, room, _] = rt.presented("page-content").unwrap().0;
        let [x, _, w, _] = rt.presented(&key).unwrap().0;
        let padding = rt.state.class().inset();
        if page == "library" {
            assert_eq!(x + w, left + room - padding);
        } else {
            // The scroll window reaches the sheet. Its first cover keeps the inset.
            assert_eq!(x + w, left + room, "{page}");
            let first = rt
                .elements()
                .into_iter()
                .find(|e| {
                    e.path.contains(&format!("/{key}/")) && e.key.as_deref() == Some("card-cover")
                })
                .unwrap();
            let list = format!("browse-{}", rt.state.browse.visit);
            let column = rt.presented(&list).unwrap().0[0] + padding;
            assert!((first.rect[0] - column).abs() < 0.1, "{page}");
        }
        if page == "artist" {
            rt.click(&format!("{key}-1"));
            rt.frame(0.25);
            rt.frame(0.25);
            let before = rt.scroll_offset_f64(&key).unwrap().0;
            assert!(before > 0.);
            rt.set_viewport((540., 940.), 1.);
            rt.frame(0.);
            rt.frame(0.25);
            let after = rt.scroll_offset_f64(&key).unwrap().0;
            // Still three covers, each with a little more room.
            assert!(
                (after - before * 516. / 456.).abs() < 0.1,
                "{before} to {after}"
            );
            for _ in 0..2 {
                rt.click(&format!("{key}-1"));
                rt.frame(0.5);
            }
            let last = rt
                .elements()
                .into_iter()
                .find(|e| {
                    e.key
                        .as_deref()
                        .is_some_and(|k| k.starts_with("browse-card-1-11-"))
                })
                .expect("last album");
            assert!((last.rect[0] + last.rect[2] - 520.).abs() < 0.1);
            assert_eq!(last.visible[2], last.rect[2]);
        }
    }
}

#[cfg(feature = "probe")]
#[test]
fn history_artist_releases_keep_the_selected_kind() {
    use rune::tooling::HeadlessScopeGuard;

    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("recorded-playlist", true).unwrap();
    open(&mut s, Detail::Artist(ArtistId("artist".into())));
    settle_detail(&mut s);
    assert_eq!(s.browse.content.title, "Daft Punk");
    let mut rt = window(s, (1280., 2600.));
    rt.frame(0.25);
    assert!(rt.elements().iter().any(|e| {
        e.text
            .as_ref()
            .is_some_and(|text| text.ends_with("907M views"))
    }));
    let albums = |s: &State| format!("shelf-{}-1", s.browse.generation);
    rt.click(&format!("{}-1", albums(&rt.state)));
    for _ in 0..36 {
        rt.frame(1. / 60.);
    }
    let left = rt.scroll_offset_f64(&albums(&rt.state)).unwrap().0;
    assert!(left > 0.);
    // At this width a whole 164 point cover and its gap advance together.
    // The mask reaches the edge, while the actual snap points remain one stride apart.
    let strip = rt.presented(&albums(&rt.state)).unwrap().0;
    assert_eq!(strip[0] + strip[2], 1280.);
    assert!((left % 184.).abs() < 0.1, "album strip stopped at {left}");
    rt.click("browse-more-1");
    wait_for(&mut rt, "albums", |rt| perf_ready(&rt.state).unwrap());
    assert_eq!(rt.state.browse.content.groups[0].rows.len(), 11);
    assert_eq!(rt.state.browse.content.release_sorts().len(), 4);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("Album · 2023"))
    );
    let singles = |rt: &mut rune::Runtime<State>| {
        wait_for(rt, "singles", |rt| perf_ready(&rt.state).unwrap());
        rt.frame(0.25);
        let (_, y) = rt.find("release-1").expect("Singles & EPs chip");
        assert_eq!(
            rt.elements()
                .iter()
                .filter(|e| e.path.contains("page-content") && e.rect[1] + e.rect[3] < y)
                .filter_map(|e| e.text.as_deref())
                .find(|label| matches!(*label, "Albums" | "Singles & EPs")),
            Some("Singles & EPs"),
            "release heading above the chips"
        );
    };
    rt.click("release-1");
    singles(&mut rt);
    rt.click("release-3");
    singles(&mut rt);
    let Some(Detail::Releases(d)) = &rt.state.browse.detail else {
        panic!("sort left discography");
    };
    assert!(d.sort.is_some());
    rt.update(|s, _| s.navigate(Page::Settings));
    rt.update(|s, _| s.back());
    singles(&mut rt);
    assert!(rt.state.can_forward());
    rt.click("release-0");
    assert!(!rt.state.can_forward());
    rt.update(|s, _| s.back());
    wait_for(&mut rt, "artist", |rt| perf_ready(&rt.state).unwrap());
    assert!(matches!(rt.state.browse.detail, Some(Detail::Artist(_))));
    rt.frame(0.);
    assert_eq!(rt.scroll_offset_f64(&albums(&rt.state)).unwrap().0, left);
    rt.click("browse-more-2");
    singles(&mut rt);
    rt.update(|s, _| s.back());
    wait_for(&mut rt, "artist", |rt| perf_ready(&rt.state).unwrap());
    let artist = rt
        .state
        .transport
        .catalog
        .fixtures()
        .unwrap()
        .artist()
        .unwrap()
        .summary
        .id;
    rt.click("browse-more-0");
    wait_for(&mut rt, "all songs", |rt| perf_ready(&rt.state).unwrap());
    rt.frame(0.25);
    rt.click("album-artist");
    assert!(matches!(&rt.state.browse.detail, Some(Detail::Artist(id)) if *id==artist));
}

#[cfg(feature = "probe")]
#[test]
fn header_rows_reach_past_the_art_and_leave_the_outline_inside_the_scroll() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (page, key, height) in [
        ("still-artist", "artist-newest", 72.),
        ("still-playlist", "playlist-artist-Josh Woodward", 40.),
    ] {
        let s = crate::probe::start(page, true).unwrap();
        let mut rt = still(s, (1568., 980.));
        // The placeholder portrait stops at 220 even in a wider header.
        let [left, _, side, _] = rt.presented("header-info").unwrap().0;
        assert_eq!(rt.presented("header-cover").unwrap().0[0], left);
        let [x, _, w, h] = rt.presented(key).unwrap().0;
        let [start, _, room, _] = rt.presented("browse-head").unwrap().0;
        assert_eq!([x, w, h], [left - 10., side + 20., height]);
        assert!(start <= x - 2. && start + room >= x + w + 2.);
        rt.update(|_, tx| tx.focus(key, true));
        rt.frame(0.1);
        type_key(&mut rt, rune::Key::Text(" ".into()), rune::Mods::NONE);
        if key == "artist-newest" {
            assert!(matches!(rt.state.browse.detail, Some(Detail::Album(_))));
        } else {
            assert_eq!(rt.presented_focus_key(), Some("browse-find"));
            assert_eq!(rt.state.browse.order.find.text, "Josh Woodward");
        }
    }
}

#[cfg(feature = "probe")]
#[test]
fn shared_album_credit_opens_the_first_artist_with_a_page() {
    use featherplay_core::model::ArtistRef;

    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-album", true).unwrap();
    let id = s.browse.content.album.as_ref().unwrap().id.clone();
    let mut album = s.transport.catalog.fixtures().unwrap().album(&id).unwrap();
    let artist = |name: &str, page: Option<&str>| ArtistRef {
        name: name.into(),
        id: page.map(|id| ArtistId(id.into())),
    };
    album.summary.artists = vec![
        artist("First", None),
        artist("Blank", Some(" ")),
        artist("Local", Some("lb:local")),
    ];
    assert!(Content::album(album.clone(), true).maker.is_none());
    album.summary.artists.extend([
        artist("Second", Some("second")),
        artist("Third", Some("third")),
    ]);
    album.summary.year = Some("2014".into());
    s.browse.content = Content::album(album, true);
    let mut rt = still(s, (1100., 800.));
    assert!(rt.accessibility_tree().nodes.iter().any(|(_, n)| {
        n.author_id() == Some("album-artist")
            && n.label() == Some("First, Blank, Local, Second, Third")
    }));
    rt.click("album-artist");
    assert!(matches!(&rt.state.browse.detail, Some(Detail::Artist(id)) if id.0 == "second"));
}

#[cfg(feature = "probe")]
#[test]
fn history_restores_the_original_search_tab_and_nested_detail() {
    let mut s = crate::probe::start("search", true).unwrap();
    let album = AlbumId("first-album".into());
    let artist = ArtistId("first-artist".into());
    open(&mut s, Detail::Artist(artist.clone()));
    open(&mut s, Detail::Album(album.clone()));
    library(&mut s);
    open(&mut s, Detail::Album(AlbumId("second-album".into())));
    s.browse.tab = Tab::Artists;
    s.back();
    assert_eq!(s.page, Page::Library);
    assert!(s.browse.tab == Tab::All);
    s.back();
    assert!(matches!(s.browse.detail.as_ref(), Some(Detail::Album(id)) if id == &album));
    s.back();
    assert!(matches!(s.browse.detail.as_ref(), Some(Detail::Artist(id)) if id == &artist));
    s.back();
    assert_eq!(query(&s), Some("music"));
    s.forward();
    assert!(matches!(s.browse.detail.as_ref(), Some(Detail::Artist(id)) if id == &artist));
    s.navigate(Page::Settings);
    s.forward();
    assert_eq!(
        s.page,
        Page::Settings,
        "a new visit must discard the forward stack"
    );
}

#[test]
fn old_press_cannot_target_a_replacement_at_the_same_position() {
    let mut browse = Browse::default();
    let pick = Pick {
        generation: browse.generation,
        revision: browse.order.revision,
        group: 0,
        index: 0,
    };
    assert!(browse.current(pick));
    browse.reorder();
    assert!(!browse.current(pick));
    let fresh = Pick {
        revision: browse.order.revision,
        ..pick
    };
    assert!(browse.current(fresh));
    browse.finish_visit();
    assert!(!browse.current(fresh));
}

#[cfg(feature = "probe")]
#[test]
fn a_replaced_playlists_later_songs_never_join_the_new_queue() {
    use featherplay_controller::controller::Action as Sent;
    let mut s = crate::probe::start("playlist", true).unwrap();
    let mut first = playlist(&s).unwrap().clone();
    let rest = PlaylistPart::More {
        tracks: first.tracks.split_off(2),
        entries: first.entries.split_off(2),
        added: vec![],
        gone: 0,
        gone_at: vec![],
    };
    let mut actions = s.transport.capture_actions();
    refresh(&mut s);
    let visit = s.browse.generation;
    let source = playlist_source(&s).unwrap();
    receive(
        &mut s,
        visit,
        source.clone(),
        Update::Part(PlaylistPart::First(Box::new(first))),
    );
    s.browse.pick(0, 0).activate(&mut s, Action::Play);
    assert!(s.browse.playing.is_some());
    let other = s.transport.catalog.fixtures().unwrap().radio().unwrap();
    assert!(s.play_tracks(other, 0, source.clone()));
    receive(&mut s, visit, source, Update::Part(rest));
    assert!(playlist(&s).unwrap().tracks.len() > 2);
    let edits = std::iter::from_fn(|| actions.try_recv().ok())
        .filter_map(|a| match a {
            Sent::QueueFrom(edit, ..) => Some(edit),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(matches!(
        &edits[..],
        [QueueAction::PlayFrom { .. }, QueueAction::PlayFrom { .. }]
    ));
}

#[cfg(feature = "probe")]
#[test]
fn a_repeated_song_marks_only_the_pressed_playlist_entry() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("playlist", true).unwrap();
    s.browse.edit_order(|p| {
        p.tracks[1] = p.tracks[0].clone();
        assert_ne!(p.entries[0], p.entries[1]);
        Some(())
    });
    let mut rt = still(s, (1280., 900.));
    rt.click("browse-track-0-1");
    rt.frame(0.02);
    let label = |rt: &rune::Runtime<State>, i| {
        let key = format!("browse-track-0-{i}");
        let row = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(&key))
            .unwrap();
        row.label.unwrap().to_string()
    };
    assert!(label(&rt, 1).starts_with("Pause"));
    assert!(label(&rt, 0).starts_with("Play"));
    let asked = rt.state.queue.asked;
    wait_for(&mut rt, "the player's reply", |rt| {
        rt.state.player.as_ref().unwrap().queue.answered >= asked
    });
    assert!(label(&rt, 1).starts_with("Pause"));
    assert!(label(&rt, 0).starts_with("Play"));
    rt.update(|s, _| {
        s.browse.edit_order(|p| {
            p.entries.swap(0, 1);
            Some(())
        });
    });
    rt.frame(0.1);
    assert!(label(&rt, 0).starts_with("Pause"));
    assert!(label(&rt, 1).starts_with("Play"));
    rt.update(|s, _| {
        s.browse.edit_order(|p| {
            p.entries.remove(0);
            p.tracks.remove(0);
            Some(())
        });
    });
    rt.frame(0.1);
    assert!(label(&rt, 0).starts_with("Play"));
}

#[cfg(feature = "probe")]
#[test]
fn another_order_starts_with_the_first_row_under_the_tools() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for width in [480., 1280.] {
        let state = crate::probe::start("long-playlist", true).unwrap();
        let mut rt = still(state, (width, 800.));
        for top in [0., 1400.] {
            rt.update(|s, tx| tx.scroll_to_instant(crate::scene::list(s), 0., top));
            rt.frame(0.1);
            let y = rt.presented("browse-sort").unwrap().0[1];
            rt.click("browse-sort");
            rt.click("order-Artist");
            rt.frame(0.25);
            rt.frame(0.25);
            let first = rt.state.browse.order.index(0).unwrap();
            let row = rt
                .presented(&format!("playlist-pick-{first}"))
                .expect("first song")
                .0;
            assert!(
                (rt.presented("browse-sort").unwrap().0[1] - y).abs() < 1.,
                "{width} {top}"
            );
            assert!(row[1] > y && row[1] < y + 100., "{row:?} under {y}");
        }
    }
}

#[cfg(feature = "probe")]
#[test]
fn playing_the_second_filtered_row_queues_only_the_visible_sorted_songs() {
    use featherplay_controller::controller::Action as Sent;
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("playlist", true).unwrap();
    s.browse.edit_order(|p| {
        for (song, name) in p
            .tracks
            .iter_mut()
            .zip(["Show C", "Show A", "Other", "Show B"])
        {
            song.title = name.into();
        }
        Some(())
    });
    s.browse.order.find = TextEdit::new("Show");
    s.browse.order.sort = PlaylistSort::Title;
    s.browse.reorder();
    assert_eq!(playlist_order(&s), Some([1, 3, 0].as_slice()));
    let shown = [0, 1, 2].map(|i| s.browse_visible_song(i).unwrap().clone());
    let mut rt = still(s, (1280., 900.));
    let mut actions = rt.state.transport.capture_actions();
    rt.click("browse-track-0-3");
    // Pressing a cover can prefetch the song before it asks to play.
    let edits = std::iter::from_fn(|| actions.try_recv().ok())
        .filter(|a| {
            !matches!(
                a,
                Sent::Prefetch { .. } | Sent::Prepare(_) | Sent::WakeOutput
            )
        })
        .collect::<Vec<_>>();
    let [Sent::QueueFrom(QueueAction::PlayFrom { tracks, start, .. }, _, asked)] = &edits[..]
    else {
        panic!("expected one queue for the second row, got {edits:?}")
    };
    let entries = &playlist(&rt.state).unwrap().entries;
    assert_eq!(asked.playlist, [1, 3, 0].map(|i| entries[i].clone()));
    assert_eq!(*start, 1);
    assert_eq!(*tracks, shown);
}

#[tokio::test(start_paused = true)]
async fn a_new_playlist_only_waits_while_the_first_page_is_missing() {
    use tokio::time::Instant;

    for (answer, waits) in [
        (Ok(()), &[500u128, 1500][..]),
        (Err(ApiError::NotFound), &[500, 1500, 3000][..]),
        (Err(ApiError::AuthExpired), &[500][..]),
    ] {
        let start = Instant::now();
        let mut asked = vec![];
        let result = until_listed(Err(ApiError::NotFound), || {
            asked.push(start.elapsed().as_millis());
            std::future::ready(if asked.len() < waits.len() {
                Err(ApiError::NotFound)
            } else {
                answer.clone()
            })
        })
        .await;
        assert_eq!(asked, waits);
        assert_eq!(result, answer);
    }
}

#[tokio::test]
async fn mix_streams_in_order_and_missing_metadata_never_retargets_an_edit() {
    let source = recordings();
    let mut list = Content::default();
    let mut counts = Vec::new();
    let id = PlaylistId("RDTMAK5uy_FIXTURE_MIX_100000000000000000000".into());
    fetch(
        &source,
        Request::List(Detail::Playlist(id)),
        None,
        None,
        |update| {
            match update {
                Update::Part(PlaylistPart::First(first)) => list = Content::playlist(first),
                Update::Part(PlaylistPart::More {
                    tracks,
                    entries,
                    added,
                    gone,
                    ..
                }) => list.append(tracks, entries, added, gone),
                _ => panic!("expected playlist page"),
            }
            counts.push(list.groups[0].rows.len());
        },
    )
    .await
    .unwrap();
    assert_eq!(counts, [5, 8, 8]);
    let first = list.groups[0].rows.tracks().unwrap()[0].clone();
    let token = EntryId("repeat".into());
    list.append(vec![first.clone()], vec![], vec![], 0);
    list.append(vec![first], vec![Some(token.clone())], vec![Some(12)], 0);
    let Rows::Playlist(p) = &list.groups[0].rows else {
        panic!()
    };
    assert_eq!(p.tracks[0].id, p.tracks[9].id);
    assert_eq!(p.entries[8], None);
    assert_eq!(p.entries[9], Some(token));
    assert_eq!(p.added[9], Some(12));
    let mut order = Order {
        sort: PlaylistSort::DateAdded,
        ..Order::default()
    };
    order.rebuild(&list);
    assert_eq!(order.index(0), Some(9));
}

#[test]
fn saved_podcast_card_keeps_the_header_for_an_open_before_the_network_answers() {
    let rows = data::podcasts(vec![saved_card("MPSPPLSoundings123")]);
    let Rows::Cards(cards) = rows else {
        unreachable!()
    };
    let mut b = Browse::default();
    let mut disk = Content::single(Rows::Cards(cards.clone()));
    disk.preview = true;
    assert!(b.accept_rows(&mut disk, Some(Tab::Podcasts)));
    let detail = ahead::behind(&b, &cards[0]).unwrap();
    let Detail::SavedShow(id, card) = detail else {
        panic!("lost the saved header")
    };
    assert_eq!(id, card.id);
    assert_eq!(card.title, "Soundings");
}

#[cfg(feature = "probe")]
#[test]
fn reopening_a_saved_show_uses_the_last_complete_podcasts_list() {
    let s = crate::probe::start("still-podcast", true).unwrap();
    let template = s.browse.content.as_playlist().unwrap();
    let card = saved_card("MPSPPLSoundings123");
    let history = PlaylistId("VLPLSoundings123".into());
    let mut b = Browse::default();
    let refresh = |b: &mut Browse, at, present, partial, preview| {
        b.asked = Some(at);
        let cards = if present { vec![card.clone()] } else { vec![] };
        let mut data = Content::single(data::podcasts(cards));
        data.partial = partial;
        data.preview = preview;
        assert!(b.accept_rows(&mut data, Some(Tab::Podcasts)));
    };
    let reopen = |b: &mut Browse, expected| {
        let detail = b.playlist_detail(&history);
        let Detail::SavedShow(_, header) = &detail else {
            panic!("History lost the show card")
        };
        let mut page = template.clone();
        page.summary = (**header).clone();
        page.from_show_card = true;
        page.saved = Some(true); // The backing playlist has no save toggle.
        let mut data = Content::playlist(Box::new(page));
        b.detail = Some(detail);
        b.asked = Some(Instant::now());
        b.settle(&mut data);
        assert_eq!(data.as_playlist().unwrap().saved, Some(expected));
    };
    refresh(&mut b, Instant::now(), true, false, true);
    reopen(&mut b, true);
    refresh(&mut b, Instant::now(), false, true, false);
    reopen(&mut b, true);
    refresh(&mut b, Instant::now(), false, false, false);
    reopen(&mut b, false);
    refresh(&mut b, Instant::now(), true, false, true);
    reopen(&mut b, false);
    let mut music = template.clone();
    music.summary = card.clone();
    music.saved = Some(true);
    let mut music = Content::playlist(Box::new(music));
    b.settle(&mut music);
    assert_eq!(music.as_playlist().unwrap().saved, Some(true));

    let item = HomeItem::Playlist(card.clone());
    let earlier = Instant::now();
    let saved = earlier + std::time::Duration::from_secs(1);
    b.saves.note(&item, None, true, saved);
    refresh(&mut b, earlier, false, false, false);
    reopen(&mut b, true);
    let later = saved + std::time::Duration::from_secs(1);
    refresh(&mut b, later, false, false, false);
    reopen(&mut b, false);
    refresh(&mut b, later, true, false, false);
    b.saves.note(&item, None, false, later);
    reopen(&mut b, false);
    refresh(&mut b, later, false, false, false);
    reopen(&mut b, false);
    refresh(&mut b, later, true, false, false);
    reopen(&mut b, true);
}

pub(super) fn saved_card(id: &str) -> featherplay_ytm::PlaylistSummary {
    featherplay_ytm::PlaylistSummary {
        id: PlaylistId(id.into()),
        title: "Soundings".into(),
        author: None,
        thumbnail: None,
        avatar: None,
        views: None,
        count: None,
        web_only: false,
        owned: false,
    }
}

#[cfg(feature = "probe")]
#[test]
fn saved_podcast_empty_partial_list_still_offers_find_and_retry() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-library", true).unwrap();
    s.browse.finish_request();
    s.browse.tab = Tab::Podcasts;
    s.browse.content = Content::single(data::podcasts(vec![]));
    s.browse.content.partial = true;
    s.browse.error = None;
    let rt = still(s, (1100., 760.));
    assert!(rt.find("library-find-podcasts").is_none());
    assert!(rt.find("library-first").is_some(), "missing Find podcasts");
    assert!(rt.find("browse-retry").is_some(), "missing web retry");
}

#[cfg(feature = "probe")]
#[test]
fn the_podcast_shelf_only_offers_discovery_where_the_label_fits() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for width in [480., 1900.] {
        let mut s = crate::probe::start("still-library", true).unwrap();
        s.browse.finish_request();
        s.browse.tab = Tab::Podcasts;
        s.browse.content = Content::single(data::podcasts(vec![saved_card("MPSPPLSoundings123")]));
        s.browse.reorder();
        let mut rt = still(s, (width, 800.));
        let key = "library-find-podcasts";
        assert_eq!(rt.find(key).is_some(), width > 480.);
        if width > 480. {
            rt.click(key);
            assert!(rt.state.browse.podcast_search);
        }
    }
}

#[test]
fn a_saved_podcast_is_never_also_a_playlist_whichever_shelf_arrives_first() {
    let card = saved_card;
    for order in [[0, 3], [3, 0]] {
        let mut b = Browse::default();
        b.asked = Some(Instant::now());
        b.content = b.shelves();
        for i in order {
            let rows = if i == 0 {
                data::playlists(vec![card("PLSoundings123"), card("PLother")])
            } else {
                data::podcasts(vec![card("MPSPPLSoundings123")])
            };
            let mut page = Content::single(rows);
            assert!(b.accept_rows(&mut page, Some(Tab::SHELVES[i])));
            b.content.groups[i].rows = page.groups.pop().unwrap().rows;
        }
        assert_eq!(
            b.cards_here(),
            HashSet::from(["MPSPPLSoundings123", "PLother"])
        );
    }
}

#[test]
fn ordinary_web_playlist_survives_an_incomplete_refresh_after_new_music() {
    let mut b = Browse::default();
    let mut web = saved_card("PLAfternoon123");
    web.web_only = true;
    b.content = Content::single(data::playlists(vec![web]));
    let mut reply = Content::single(data::playlists(vec![saved_card("PLMusicFirst12")]));
    reply.partial = true;
    assert!(b.accept_rows(&mut reply, Some(Tab::Playlists)));
    let Rows::Cards(items) = &reply.groups[0].rows else {
        unreachable!()
    };
    assert_eq!(
        items.iter().map(card_id).collect::<Vec<_>>(),
        ["PLMusicFirst12", "PLAfternoon123"]
    );
}

#[tokio::test]
async fn podcast_tab_keeps_automatic_feeds_and_show_on_short_refresh() {
    let source = recordings();
    // No receiver has polled yet: the Music list still reaches the page.
    let (send, mut receive) = tokio::sync::oneshot::channel();
    let mut first = None;
    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        cache::music(
            &source,
            None,
            &mut |update| {
                if let Update::Loaded(data) = update {
                    first = Some(data);
                }
            },
            (Tab::Podcasts, send),
        ),
    )
    .await
    .expect("Music waited for the web list")
    .unwrap();
    let mut full = first.unwrap();
    assert!(receive.try_recv().is_ok());
    let mut short = data::load(&source, Request::Library(Tab::Podcasts))
        .await
        .unwrap();
    short.partial = true;
    let Rows::Cards(cards) = &mut short.groups[0].rows else {
        panic!()
    };
    cards.truncate(1);
    full.replace(short);
    assert!(full.partial);
    let Rows::Cards(cards) = &full.groups[0].rows else {
        panic!()
    };
    let ids = cards
        .iter()
        .map(|item| match item {
            HomeItem::Playlist(p) => p.id.0.as_str(),
            _ => panic!("expected a podcast"),
        })
        .collect::<Vec<_>>();
    assert_eq!(ids, ["RDPN", "SE", "MPSPPLLIpuogIsAZQ"]);
    for direction in [SortDirection::Ascending, SortDirection::Descending] {
        let rows = &full.groups[0].rows;
        assert_eq!(rows.visible("", PlaylistSort::Title, direction), [0, 1, 2]);
        assert_eq!(
            rows.visible(data::card_name(&cards[1]), PlaylistSort::Title, direction),
            [1]
        );
    }
    let mut show = None;
    fetch(
        &source,
        Request::List(Detail::Playlist(PlaylistId(ids[2].into()))),
        None,
        None,
        |update| {
            if let Update::Part(PlaylistPart::First(p)) = update {
                show = Some(Content::playlist(p));
            }
        },
    )
    .await
    .unwrap();
    let show = show.unwrap();
    assert!(show.podcast);
    let tracks = show.groups[0].rows.tracks().unwrap();
    assert!(!tracks.is_empty());
    assert!(tracks.iter().all(|t| t.video_type == VideoType::Episode));
}

#[tokio::test]
async fn canonical_link_fetches_one_track_without_a_text_search() {
    let source = recordings();
    let id = TrackId("K0HSD_i2DvA".into());
    let request = Request::Search(link::track_link(&id), SearchFilter::Songs);
    let result = data::load(&source, request).await.unwrap();
    let tracks = result.groups[0].rows.tracks().unwrap();
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].id, id);
    let Source::Fixtures(set) = source else {
        panic!()
    };
    assert_eq!(set.reads("search_songs"), 0);
}

#[cfg(feature = "probe")]
#[test]
fn pending_removal_between_playlist_pages_filters_both_without_losing_the_read() {
    use featherplay_controller::controller::{PendingRemovalState, PlaylistEvent, UiEvent};

    let mut s = crate::probe::start("playlist", true).unwrap();
    let mut list = playlist(&s).unwrap().clone();
    list.tracks[1] = list.tracks[0].clone();
    let mut expected = list.clone();
    let removed = [2, 1].map(|i| {
        expected.tracks.remove(i);
        expected.entries.remove(i).unwrap()
    });
    expected.pages = 2;
    let rest = PlaylistPart::More {
        tracks: list.tracks.split_off(2),
        entries: list.entries.split_off(2),
        added: vec![],
        gone: 0,
        gone_at: vec![],
    };

    // Deliver both pages and the controller acknowledgement in a fixed order
    // before draining any fixture callbacks.
    refresh(&mut s);
    let generation = s.browse.generation;
    let source = playlist_source(&s).unwrap();
    let part = |s: &mut State, part| receive(s, generation, source.clone(), Update::Part(part));
    part(&mut s, PlaylistPart::First(Box::new(list)));
    let revision = s.browse.order.revision;
    crate::playlists::pick(&mut s, 1, revision, rune::Mods::NONE);
    assert!(crate::playlists::selected(&s, 1));
    let id = 42;
    s.transport
        .catalog
        .removing(id, &expected.summary.id, removed.into());
    s.event(UiEvent::Playlist(PlaylistEvent::PendingRemoval(Some(
        PendingRemovalState {
            id,
            playlist: expected.summary.id.clone(),
            count: 2,
            hold: std::time::Duration::from_secs(30),
        },
    ))));
    part(&mut s, rest);
    receive(&mut s, generation, source, Update::End(Ok(())));
    assert_eq!(playlist(&s), Some(&expected));
    assert!(
        !crate::playlists::has_picks(&s),
        "the picked entry was removed"
    );
}

/// Of both pages, and only once the whole list is there.
#[cfg(feature = "probe")]
#[test]
fn a_playlist_says_how_many_of_its_songs_are_not_available() {
    use rune::{Env, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("playlist", true).unwrap();
    let mut rt = crate::shell::app(s).headless_runtime((1100., 900.), Env::new(true, 1.));
    rt.set_system_reduced_motion(true);
    let part = |rt: &mut rune::Runtime<State>, update| {
        rt.update(|s, _| {
            let source = playlist_source(s).unwrap();
            receive(s, s.browse.generation, source, update);
        });
        rt.frame(0.);
    };
    let mut list = playlist(&rt.state).unwrap().clone();
    list.tracks.truncate(3);
    list.entries.truncate(3);
    list.added.truncate(3);
    let more = PlaylistPart::More {
        tracks: list.tracks.split_off(2),
        entries: list.entries.split_off(2),
        added: vec![],
        gone: 1,
        gone_at: vec![],
    };
    list.gone = 0;
    part(
        &mut rt,
        Update::Part(PlaylistPart::First(Box::new(list.clone()))),
    );
    part(&mut rt, Update::End(Ok(())));
    assert!(rt.find("browse-gone").is_none(), "nothing is missing");
    list.gone = 1;
    rt.update(|s, _| {
        s.browse.task = Some(s.transport.runtime.spawn(std::future::pending()));
    });
    part(&mut rt, Update::Part(PlaylistPart::First(Box::new(list))));
    part(&mut rt, Update::Part(more));
    assert!(rt.find("browse-gone").is_none(), "more could come");
    part(&mut rt, Update::End(Ok(())));
    assert_eq!(rt.state.browse.content.gone(), 2);
    assert!(rt.find("browse-gone").is_some());
}

#[cfg(feature = "probe")]
#[test]
fn a_save_reply_cannot_change_the_next_accounts_library() {
    use featherplay_controller::controller::UiEvent;
    let mut s = crate::probe::start("album", true).unwrap();
    let id = s.browse.content.album.as_ref().unwrap().id.clone();
    let generation = s.browse.generation;
    let reply = s.hold_reply(|s| view::toggle_saved(s, generation));
    assert!(s.browse.content.saving);
    let next = Fixtures::load_set(FixtureSet::Demo).unwrap();
    s.transport.catalog.set(Source::Fixtures(Arc::new(next)));
    s.event(UiEvent::Account { signed_in: true });
    reply(&mut s);
    let mut rows = vec![];
    s.browse.saves.mend_kind(
        featherplay_store::LibraryList::Albums,
        &mut rows,
        Instant::now(),
        false,
    );
    assert!(rows.is_empty(), "the old album {id:?} crossed accounts");
}

#[cfg(feature = "probe")]
#[test]
fn undo_after_leaving_the_artist_restores_the_original_subscription() {
    use rune::tooling::HeadlessScopeGuard;
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-artist", true).unwrap();
    let Some(Toggle::Artist(id, on)) = &mut s.browse.content.toggle else {
        panic!()
    };
    *on = false;
    let channel = id.clone();
    let mut rt = still(s, (1568., 980.));
    rt.click("browse-save");
    assert!(matches!(
        rt.state.browse.content.toggle,
        Some(Toggle::Artist(_, true))
    ));
    wait_for(&mut rt, "subscribe", |rt| !rt.state.browse.content.saving);
    assert!(rt.find("notice-act").is_none());
    rt.click("browse-save");
    assert!(matches!(
        rt.state.browse.content.toggle,
        Some(Toggle::Artist(_, false))
    ));
    rt.update(|s, _| s.navigate(Page::Home));
    wait_for(&mut rt, "unsubscribe", |rt| rt.find("notice-act").is_some());
    rt.frame(0.25);
    rt.click("notice-act");
    wait_for(&mut rt, "undo", |rt| {
        rt.state.browse.subscriptions.get(&channel) == Some(&(true, false))
    });
    // A change that was done before the page was left keeps that page. This is
    // about one that is read again.
    rt.update(|s, _| {
        s.browse.clear_pages();
        s.back();
    });
    wait_for(&mut rt, "artist", |rt| perf_ready(&rt.state).unwrap());
    // The fixture returns its original, unsubscribed state on a new read. No
    // list has had the change yet, so the page still shows it.
    assert!(!rt.state.browse.subscriptions.contains_key(&channel));
    assert!(
        matches!(&rt.state.browse.content.toggle,Some(Toggle::Artist(id,true)) if *id==channel)
    );
}

#[cfg(feature = "probe")]
#[test]
fn playlist_tools_keep_the_link_on_failure_and_work_with_the_rows_already_read() {
    use rune::{Env, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("playlist", true).unwrap();
    let mut data = std::mem::take(&mut s.browse.content);
    s.browse.task = Some(s.transport.runtime.spawn(std::future::pending()));
    let mut rt = crate::shell::app(s).headless_runtime((1280., 800.), Env::new(true, 1.));
    for failed in [false, true] {
        if failed {
            rt.update(|s, _| {
                s.browse.task.take().unwrap().abort();
                s.browse.error = Some(ApiError::Network("offline".into()));
            });
        }
        rt.frame(0.);
        if failed {
            let [_, _, _, height] = rt.presented("browse-failed").unwrap().0;
            assert!(
                height < 400.,
                "an error still reserves {height} pixels for songs"
            );
        }
        rt.click("playlist-tools");
        rt.frame(0.);
        assert!(rt.find("playlist-link").is_some());
        rt.update(|s, _| {
            crate::home::dismiss_menu(s);
        });
        rt.frame(0.25);
    }
    rt.update(|s, _| {
        s.browse.error = None;
        data.partial = true;
        s.browse.content = data;
        s.browse.reorder();
    });
    rt.frame(0.25);
    rt.click("playlist-pick-0");
    rt.frame(0.);
    assert!(crate::playlists::selected(&rt.state, 0));
    rt.click("playlist-tools");
    rt.frame(0.);
    assert!(rt.find("playlist-unpick").is_some());
}

#[cfg(feature = "probe")]
#[test]
fn a_refreshed_playlist_name_needs_a_new_delete_confirmation() {
    for sidebar in [false, true] {
        refreshed_delete(sidebar);
    }
}

#[cfg(feature = "probe")]
fn refreshed_delete(sidebar: bool) {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("playlist", true).unwrap();
    preview(&mut s, "partly").unwrap();
    drop(s.hold_reply(view::retry));
    let mut rt = still(s, (1100., 760.));
    let id = playlist(&rt.state).unwrap().summary.id.clone();
    if sidebar {
        rt.update(|s, _| {
            let item = HomeItem::Playlist(playlist(s).unwrap().summary.clone());
            tell_home(
                &mut s.home,
                Tab::Playlists,
                &[item],
                true,
                [Some(Instant::now()); 2],
                None,
            );
            crate::playlists::sidebar_edit(s, bare_playlist_id(&id.0), true);
        });
    } else {
        rt.click("playlist-tools");
        rt.frame(0.);
        rt.click("playlist-delete");
    }
    rt.frame(0.);
    assert!(rt.find("playlist-delete-confirm").is_some());
    let service = rt.state.transport.catalog.fixtures().unwrap();
    rt.update(|s, _| {
        let mut list = playlist(s).unwrap().clone();
        list.summary.title = "Renamed on phone".into();
        service.answer_playlist_head(Ok(list.summary.clone()));
        let first = PlaylistPart::First(Box::new(list));
        receive(
            s,
            s.browse.generation,
            playlist_source(s).unwrap(),
            Update::Part(first),
        );
    });
    rt.frame(0.);
    assert_eq!(
        playlist(&rt.state).unwrap().summary.title,
        "Renamed on phone"
    );
    rt.click("playlist-delete-confirm");
    rt.frame(0.);
    wait_for(&mut rt, "delete reply", |rt| {
        !crate::playlists::editing(&rt.state, &id.0)
    });
    assert!(!rt.state.browse.saves.gone(&id.0));
    assert!(
        rt.find_by_role("dialog", "Delete “Renamed on phone”?")
            .is_ok()
    );
    assert_eq!(rt.presented_focus_key(), Some("playlist-keep"));
    rt.update(|s, _| {
        let mut list = playlist(s).unwrap().clone();
        list.summary.owned = false;
        list.editable = false;
        service.answer_playlist_head(Ok(list.summary.clone()));
        let first = PlaylistPart::First(Box::new(list));
        receive(
            s,
            s.browse.generation,
            playlist_source(s).unwrap(),
            Update::Part(first),
        );
    });
    rt.frame(0.6);
    rt.click("playlist-delete-confirm");
    rt.frame(0.);
    wait_for(&mut rt, "changed owner", |rt| {
        !crate::playlists::editing(&rt.state, &id.0)
    });
    assert!(!crate::playlists::dialog_open(&rt.state));
    assert!(!crate::playlists::editing(&rt.state, &id.0));
    assert!(!rt.state.browse.saves.gone(&id.0));
}

#[cfg(feature = "probe")]
#[test]
fn a_pick_during_retry_belongs_to_the_occurrence_that_was_shown() {
    use crate::playlists::{has_picks, pick, selected};
    let mut s = crate::probe::start("playlist", true).unwrap();
    s.browse.edit_order(|list| {
        list.tracks[1] = list.tracks[0].clone();
        Some(())
    });
    preview(&mut s, "partly").unwrap();
    view::retry(&mut s);
    let mut list = playlist(&s).unwrap().clone();
    let revision = s.browse.order.revision;
    pick(&mut s, 0, revision, rune::Mods::NONE);
    assert!(selected(&s, 0));
    let source = playlist_source(&s).unwrap();
    let generation = s.browse.generation;
    list.summary.count = Some(list.tracks.len() as u32);
    let first = PlaylistPart::First(Box::new(list.clone()));
    receive(&mut s, generation, source.clone(), Update::Part(first));
    assert!(selected(&s, 0), "only the count changed");
    // The same song can be added twice with different entry ids.
    list.entries.swap(0, 1);
    let first = PlaylistPart::First(Box::new(list));
    receive(&mut s, generation, source, Update::Part(first));
    assert!(!has_picks(&s), "a different occurrence took its place");
}

#[cfg(feature = "probe")]
#[test]
fn retrying_a_partial_playlist_keeps_the_rows_and_visit() {
    let mut s = crate::probe::start("playlist", true).unwrap();
    preview(&mut s, "partly").unwrap();
    let visit = s.browse.visit;
    view::retry(&mut s);
    assert_eq!(s.browse.visit, visit);
    assert!(playlist(&s).is_some());
    assert!(s.browse.loading());
    crate::probe::wait(&mut s, |s| Ok(!s.browse.loading())).unwrap();
    assert_eq!(perf_ready(&s), Ok(true));
    assert_eq!(s.browse.visit, visit);
    assert!(!playlist(&s).unwrap().tracks.is_empty());
}

#[cfg(feature = "probe")]
#[test]
fn scrolling_songs_leave_only_the_pinned_tools_ink_at_the_top() {
    use rune::{Env, render::Kind, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-long-playlist", true).unwrap();
    let key = crate::scene::list(&s);
    let mut rt = crate::shell::app(s).headless_runtime((480., 480.), Env::new(true, 1.));
    rt.set_paint_keep_copies(true);
    rt.frame(0.);
    rt.settle_all();
    let top = rt.presented(&key).unwrap().0[1];
    let mut ink = |offset| {
        rt.update(|_, tx| tx.scroll_to_instant(key.clone(), 0., offset));
        rt.frame(0.);
        // Find is centred in the pinned line. Compare the glyphs in that
        // band after clipping, including the clip on each cover's layer.
        let [_, y, _, h] = rt.presented("playlist-find").unwrap().0;
        let mut bands = vec![(top, y + h + (y - top))];
        let mut glyphs = Vec::new();
        for i in rt.instances() {
            let (start, end) = *bands.last().unwrap();
            let start = start.max(i.clip[1]);
            let end = end.min(i.clip[3]);
            match Kind::from_f32(i.params[1]) {
                Some(Kind::Layer) => bands.push((start, end)),
                Some(Kind::LayerEnd) => {
                    bands.pop();
                }
                Some(Kind::Glyph)
                    if i.fill[3] > 0.
                        && i.rect[1].max(start) < (i.rect[1] + i.rect[3]).min(end) =>
                {
                    glyphs.push(i.rect)
                }
                _ => {}
            }
        }
        assert!(!glyphs.is_empty());
        (rt.scroll_offset_f64(&key).unwrap().1, glyphs)
    };
    let (a, before) = ink(300.);
    let (b, after) = ink(323.);
    assert!(b > a);
    assert_eq!(before, after);
}

#[cfg(feature = "probe")]
#[test]
fn episode_details_keep_the_cover_from_the_show_on_the_playable_track() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-podcast", true).unwrap();
    s.browse.content.subtitle = s.browse.content.title.clone();
    let Rows::Playlist(p) = &mut s.browse.content.groups[0].rows else {
        panic!("show")
    };
    let episode = Arc::make_mut(p.tracks[0].episode.as_mut().unwrap());
    let square = "demo://california-lullabye";
    Arc::make_mut(episode.show.as_mut().unwrap()).thumbnail = Some(square.into());
    let mut rt = still(s, (1280., 900.));
    assert_eq!(
        rt.elements()
            .iter()
            .filter(|e| e.text.as_deref() == Some("Soundings"))
            .count(),
        1
    );
    rt.click("browse-details-0-0");
    // Its last answer tells the player of the episode too.
    wait_for(&mut rt, "episode page", |rt| {
        rt.find("episode-time-1").is_some() && !rt.state.browse.loading()
    });
    assert_eq!(rt.state.browse.content.cover.as_deref(), Some(square));
    assert_eq!(
        rt.state.browse_song(0, 0).unwrap().square_thumbnail(),
        Some(square)
    );
    assert_eq!(
        rt.elements()
            .iter()
            .filter(|e| !e.exiting && e.text.as_deref() == Some("Soundings"))
            .count(),
        1,
        "the episode heading already links to the show"
    );
    let mut actions = rt.state.transport.capture_actions();
    rt.click("browse-play-0");
    rt.state.transport.restore_actions();
    let Ok(featherplay_controller::controller::Action::QueueFrom(
        QueueAction::PlayFrom { tracks, from, .. },
        ..,
    )) = actions.try_recv()
    else {
        panic!("missing episode play")
    };
    assert_eq!(
        from,
        PlayingFrom::on_page(
            "Soundings",
            Place::Playlist(PlaylistId("MPSPPLSoundings".into()))
        )
    );
    assert_eq!(tracks[0].artists[0].name, "Soundings");
}

#[cfg(feature = "probe")]
#[test]
fn load_more_keeps_the_episodes_already_on_screen_at_full_opacity() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-podcast", true).unwrap();
    let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), rune::Env::new(true, 1.));
    for _ in 0..60 {
        rt.frame(1. / 60.);
    }
    assert_eq!(rt.presented("browse-row-0-3").unwrap().1, 1.);
    rt.click("show-more");
    wait_for(&mut rt, "two more episodes", |rt| {
        rt.presented("browse-row-0-5").is_some()
    });
    assert_eq!(rt.presented("browse-row-0-3").unwrap().1, 1.);
    assert!(rt.presented("browse-row-0-5").unwrap().1 < 1.);
}

#[cfg(feature = "probe")]
#[test]
fn find_in_a_show_includes_played_episodes_until_cleared() {
    use featherplay_controller::controller::Action as Sent;
    use rune::{Key, Mods, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let mut rt = still(
        crate::probe::start("still-podcast", true).unwrap(),
        (1100., 760.),
    );
    let played = rt.state.browse_song(0, 1).unwrap().id.clone();
    assert!(rt.state.browse.episodes.played(&played));
    rt.click("order-hide-played");
    rt.frame(0.);
    assert_eq!(playlist_order(&rt.state), Some([0, 2, 3].as_slice()));

    rt.click("playlist-find");
    rt.frame(0.);
    type_key(&mut rt, Key::Text("foghorn".into()), Mods::NONE);
    assert_eq!(playlist_order(&rt.state), Some([1].as_slice()));
    let mut actions = rt.state.transport.capture_actions();
    rt.click("browse-play-0");
    let Ok(Sent::QueueFrom(QueueAction::PlayFrom { tracks, .. }, ..)) = actions.try_recv() else {
        panic!("missing playback from the search result");
    };
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].id, played);

    rt.update(|_, tx| tx.focus("browse-find", true));
    rt.frame(0.);
    type_key(&mut rt, Key::Escape, Mods::NONE);
    assert_eq!(playlist_order(&rt.state), Some([0, 2, 3].as_slice()));
    assert!(actions.try_recv().is_err());
}

#[cfg(feature = "probe")]
#[test]
fn podcast_hide_played_keeps_paging_and_restores_the_visit() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = still(crate::probe::start("podcast", true).unwrap(), (1100., 760.));
    wait_for(&mut rt, "loaded show", |rt| rt.find("show-more").is_some());
    let tracks = playlist_rows(&rt.state).unwrap().tracks.clone();
    assert!(rows::episode_left(&rt.state, &tracks[0]).is_some());
    assert!(rt.state.browse.episodes.played(&tracks[1].id));
    let finished: Vec<_> = tracks
        .iter()
        .map(|t| {
            serde_json::json!({
                "owner":"","id":t.id,"position_ms":0,"played":true
            })
        })
        .collect();
    let marks: featherplay_core::player::EpisodeMarks =
        serde_json::from_value(finished.into()).unwrap();
    rt.update(|s, _| s.browse.episodes = marks.progress(""));
    assert!(rt.find("browse-sort-menu").is_none());
    rt.click("order-hide-played");
    rt.frame(0.25);
    assert_eq!(playlist_order(&rt.state), Some([].as_slice()));
    rt.click("show-more");
    wait_for(&mut rt, "unplayed episodes", |rt| {
        playlist_order(&rt.state).is_some_and(|o| !o.is_empty())
    });
    let first = playlist_order(&rt.state).unwrap()[0];
    assert_eq!(first, tracks.len());
    rt.click(&format!("browse-details-0-{first}"));
    wait_for(&mut rt, "notes", |rt| {
        rt.state.browse.content.notes.is_some()
    });
    rt.update(|s, _| s.back());
    wait_for(&mut rt, "filtered show", |rt| {
        playlist_order(&rt.state).is_some_and(|o| o.first() == Some(&first))
    });
}

#[cfg(feature = "probe")]
#[test]
fn keyboard_sort_and_load_more_keep_the_filtered_episode_in_reach() {
    use rune::{Key, Mods, tooling::HeadlessScopeGuard};
    use std::time::{Duration, Instant};

    let loaded = |rt: &mut rune::Runtime<State>, what: &str| {
        let deadline = Instant::now() + Duration::from_secs(3);
        while rt.state.browse.loading() {
            assert!(Instant::now() < deadline, "waiting for {what}");
            std::thread::park_timeout(Duration::from_millis(5));
            rt.frame(0.005);
        }
        rt.frame(0.1);
    };
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-podcast", true).unwrap();
    s.settings.zoom = 150;
    let mut rt = still(s, (480., 600.));
    rt.update(|_, tx| tx.focus("browse-sort", true));
    rt.frame(0.);
    for key in [Key::Enter, Key::Down, Key::Enter] {
        type_key(&mut rt, key, Mods::NONE);
    }
    loaded(&mut rt, "oldest episodes");
    assert_eq!(rt.state.browse_song(0, 0).unwrap().id.0, "soundings05");
    let sorted = rt.presented_focus_key().map(str::to_owned);
    rt.update(|_, tx| tx.focus("playlist-find", true));
    rt.frame(0.);
    type_key(&mut rt, Key::Enter, Mods::NONE);
    type_key(&mut rt, Key::Text("lightship".into()), Mods::NONE);
    assert_eq!(playlist_order(&rt.state), Some([].as_slice()));
    rt.update(|_, tx| tx.focus("show-more", true));
    rt.frame(0.);
    type_key(&mut rt, Key::Enter, Mods::NONE);
    loaded(&mut rt, "new match");
    assert_eq!(playlist_order(&rt.state), Some([5].as_slice()));
    assert_eq!(
        (sorted.as_deref(), rt.presented_focus_key()),
        (Some("browse-sort"), Some("browse-row-0-5"))
    );
    rt.update(|_, tx| tx.focus("browse-details-0-5", true));
    rt.frame(0.);
    type_key(&mut rt, Key::Enter, Mods::NONE);
    loaded(&mut rt, "chapter");
    assert!(rt.find("episode-time-1").is_some());
    rt.update(|s, _| s.back());
    rt.step_headless(0.2);
    assert_eq!(rt.presented_focus_key(), Some("browse-details-0-5"));
    assert_eq!(playlist_order(&rt.state), Some([5].as_slice()));
}

#[cfg(feature = "probe")]
#[test]
fn playing_episode_keeps_the_jumps_in_the_bar_and_the_show_actions_apart() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for width in [320., 480., 1100.] {
        let s = crate::probe::start("still-listening-podcast", true).unwrap();
        let mut rt = still(s, (width, 760.));
        assert!(rt.find("episode-back").is_none() && rt.find("episode-ahead").is_none());
        let rect = |key| {
            rt.presented(key)
                .unwrap_or_else(|| panic!("{width}: {key}"))
                .0
        };
        let [x, y, w, _] = rect("browse-sort");
        let [next, top, ..] = rect("order-hide-played");
        assert!(next - (x + w) >= 7.9 && y == top, "{width}: sort and hide");
        let [x, _, w, _] = rect("browse-details-0-0");
        let [mark, _, check, _] = rect("browse-played-0-0");
        let [more, ..] = rect("browse-menu-0-0");
        assert!(
            mark >= x + w && more >= mark + check,
            "{width}: overlapping actions"
        );
        assert!(rt.find("show-length").is_some());
        if width >= 800. {
            let [x, _, w, _] = rect("back-15");
            assert!(rect("forward-30")[0] - (x + w) >= 7.9);
        } else {
            rt.click("more");
            rt.frame(0.);
            assert!(rt.find("more-back-15").is_some() && rt.find("more-forward-30").is_some());
        }
    }
}

#[cfg(feature = "probe")]
#[test]
fn podcast_row_toggles_the_played_mark_without_starting_playback() {
    use featherplay_controller::controller::Action;
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = still(
        crate::probe::start("still-podcast", true).unwrap(),
        (1100., 760.),
    );
    let mut actions = rt.state.transport.capture_actions();
    for (i, mark) in [(0, true), (1, false)] {
        let id = rt.state.browse_song(0, i).unwrap().id.clone();
        let key = format!("browse-played-0-{i}");
        let tree = rt.accessibility_tree();
        let action = tree
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some(key.as_str()))
            .and_then(|(_, n)| n.label())
            .unwrap();
        assert!(
            action.starts_with(if mark {
                "Mark as played"
            } else {
                "Mark as unplayed"
            }),
            "{action}"
        );
        rt.click(&key);
        rt.frame(0.);
        assert!(
            matches!(actions.try_recv(), Ok(Action::MarkEpisode(sent, on, _)) if sent == id && on == mark)
        );
        assert!(actions.try_recv().is_err());
    }
    rt.update(|s, _| {
        let room = crate::rooms::preview(
            true,
            featherplay_controller::controller::TogetherPhase::Open,
        );
        s.rooms.changed(Some(room));
    });
    rt.frame(0.);
    let key = "browse-played-0-0";
    assert!(rt.accessibility_tree().nodes.iter().any(|(_, n)| {
        n.author_id() == Some(key)
            && n.description()
                .unwrap_or_default()
                .contains(crate::rooms::PACED)
    }));
    rt.click(key);
    rt.frame(0.);
    assert!(actions.try_recv().is_err(), "room changed a played mark");
}

#[cfg(feature = "probe")]
#[test]
fn show_row_tab_order_follows_notes_played_and_more() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-podcast", true).unwrap();
    let mut rt = still(s, (480., 600.));
    rt.update(|_, tx| tx.focus("browse-details-0-0", true));
    rt.frame(0.);
    for key in ["browse-played-0-0", "browse-menu-0-0"] {
        type_key(&mut rt, rune::Key::Tab, rune::Mods::NONE);
        assert_eq!(rt.presented_focus_key(), Some(key));
    }
}

#[cfg(feature = "probe")]
#[test]
fn show_controls_say_which_episode_they_open() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-podcast", true).unwrap();
    let rt = still(s, (480., 600.));
    let tree = rt.accessibility_tree();
    for key in ["browse-details-0-0", "browse-played-0-0", "browse-menu-0-0"] {
        let name = tree
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some(key))
            .and_then(|(_, n)| n.label())
            .unwrap();
        assert!(
            name.contains("The last lightship") && !name.contains("Song menu"),
            "{key}: {name}"
        );
    }
}

#[cfg(feature = "probe")]
#[test]
fn podcast_order_find_more_details_and_chapter() {
    use rune::{Key, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = still(crate::probe::start("podcast", true).unwrap(), (1280., 900.));
    wait_for(&mut rt, "show", |rt| rt.find("browse-sort").is_some());
    rt.click("browse-sort");
    rt.frame(0.);
    rt.click("order-oldest");
    wait_for(&mut rt, "oldest episodes", |rt| {
        rt.state
            .browse_song(0, 0)
            .is_some_and(|t| t.id.0 == "soundings05")
    });
    rt.click("playlist-find");
    rt.frame(0.);
    type_key(&mut rt, Key::Text("lightship".into()), rune::Mods::NONE);
    rt.frame(0.);
    assert_eq!(playlist_order(&rt.state), Some([].as_slice()));
    rt.click("show-more");
    wait_for(&mut rt, "last episode", |rt| {
        playlist_order(&rt.state) == Some([5].as_slice())
    });
    assert!(rt.find("show-more").is_none());
    rt.click("browse-details-0-5");
    wait_for(&mut rt, "chapters", |rt| {
        rt.find("episode-time-1").is_some()
    });
    assert!(rt.find("episode-link-0").is_none());
    assert!(rt.find("episode-notes-text-link-0").is_some());
    let [x, _, w, _] = rt.presented("episode-notes").unwrap().0;
    let [left, _, width, _] = rt.presented("episode-time-1").unwrap().0;
    let reach = crate::ui::tokens::space::ROW_REACH;
    assert_eq!((left, width), (x - reach, w + 2. * reach));
    let mut actions = rt.state.transport.capture_actions();
    rt.click("episode-time-1");
    rt.state.transport.restore_actions();
    let QueueAction::Chapter(t, at) = queue_edit(&mut actions) else {
        panic!("missing chapter selection")
    };
    assert_eq!(t.id.0, "soundings00");
    assert_eq!(at.as_secs(), 268);
    rt.update(|s, _| s.back());
    wait_for(&mut rt, "back to the filtered show", |rt| {
        playlist_order(&rt.state) == Some([5].as_slice())
    });
}

#[cfg(feature = "probe")]
#[test]
fn episode_notes_underline_links_and_keep_the_surrounding_weight() {
    use featherplay_ytm::convert::{NoteLink, NoteSpan, NoteStyle, Notes};
    use rune::{PaintCommand, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("episode", true).unwrap();
    let text = "Ship log\nThe log and log";
    s.browse.content.notes = Some(Box::new(Notes {
        text: text.into(),
        links: text
            .match_indices("log")
            .map(|(i, label)| NoteLink {
                range: i..i + label.len(),
                url: format!("https://example.org/{i}"),
            })
            .collect(),
        styles: vec![
            NoteSpan {
                range: 0..8,
                style: NoteStyle::Heading,
            },
            NoteSpan {
                range: 9..16,
                style: NoteStyle::Bold,
            },
        ],
        ..Notes::default()
    }));
    let mut rt = still(s, (1100., 900.));
    let frame = rt.frame_snapshot(0.).snapshot;
    let links: Vec<_> = frame
        .commands
        .iter()
        .filter_map(|cmd| match cmd {
            PaintCommand::Text(run) if run.key.as_deref() == Some("episode-notes-text") => {
                assert_eq!(run.underline.is_some(), run.link_url.is_some());
                run.link_url.as_ref().map(|_| run.style.weight)
            }
            _ => None,
        })
        .collect();
    assert_eq!(links, [700., 600., 400.]);
}

#[cfg(feature = "probe")]
#[test]
fn episode_notes_inline_links_are_reachable_by_mouse_keyboard_and_screen_reader() {
    use rune::{Key, Mods, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = still(
        crate::probe::start("episode", true).unwrap(),
        (1100., 1100.),
    );
    wait_for(&mut rt, "episode notes", |rt| {
        rt.find("episode-notes-text-link-0").is_some()
    });
    assert!(rt.find("episode-link-0").is_none());
    assert!(
        !rt.elements()
            .iter()
            .any(|e| !e.exiting && e.text.as_deref() == Some("Links")),
        "stray Links heading remained on the episode page"
    );
    let tree = rt.accessibility_tree();
    let link_node = tree
        .nodes
        .iter()
        .find_map(|(_, n)| (n.author_id() == Some("episode-notes-text-link-0")).then_some(n))
        .expect("inline link missing from accessibility tree");
    assert_eq!(format!("{:?}", link_node.role()), "Link");
    assert_eq!(
        link_node.label(),
        Some("https://example.org/soundings/V4Ijq...")
    );
    assert_eq!(
        link_node.url(),
        Some("https://example.org/soundings/V4Ijq987654")
    );

    // Clicking the shortened inline link opens its full verified target.
    let _ = crate::preferences::take_opened_link();
    rt.click("episode-notes-text-link-0");
    rt.frame(0.);
    assert_eq!(
        crate::preferences::take_opened_link().as_deref(),
        Some("https://example.org/soundings/V4Ijq987654")
    );

    // Tabbing from the last chapter reaches the inline links with keyboard focus and Enter opens them.
    rt.update(|_, tx| tx.focus("episode-time-4", true));
    rt.frame(0.);
    type_key(&mut rt, Key::Tab, Mods::NONE);
    assert_eq!(rt.presented_focus_key(), Some("episode-notes-text-link-0"));
    type_key(&mut rt, Key::Enter, Mods::NONE);
    assert_eq!(
        crate::preferences::take_opened_link().as_deref(),
        Some("https://example.org/soundings/V4Ijq987654")
    );
    type_key(&mut rt, Key::Tab, Mods::NONE);
    assert_eq!(rt.presented_focus_key(), Some("episode-notes-text-link-1"));
    type_key(&mut rt, Key::Enter, Mods::NONE);
    assert_eq!(
        crate::preferences::take_opened_link().as_deref(),
        Some("https://example.com/archive/lightship_01")
    );
}

#[cfg(feature = "probe")]
fn delay_page(rt: &mut rune::Runtime<State>) -> Content {
    let mut page = Content::default();
    rt.update(|s, _| {
        settle_detail(s);
        page = std::mem::take(&mut s.browse.content);
        unread(s);
    });
    rt.frame(0.);
    page
}

#[cfg(feature = "probe")]
fn show_page(rt: &mut rune::Runtime<State>, mut page: Content, cover: Option<&str>) {
    page.cover = cover.map(str::to_owned);
    rt.update(|s, _| {
        s.browse.task.take().unwrap().abort();
        s.browse.shelf.coming.here(0, false);
        s.browse.content = page;
        s.browse.reorder();
    });
    rt.frame(0.);
}

#[cfg(feature = "probe")]
fn picture(rt: &mut rune::Runtime<State>) -> Vec<u8> {
    let key = if rt.presented("header-cover").is_some() {
        "header-cover".to_owned()
    } else {
        format!("browse-cover-{}", rt.state.browse.visit)
    };
    rt.capture_subtree_pixels(&key).unwrap().rgba()
}

#[cfg(feature = "probe")]
#[test]
fn a_landed_podcast_cover_waits_for_the_picture_not_the_episode_list() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = window(
        crate::probe::start("still-search-podcasts", true).unwrap(),
        (1100., 800.),
    );
    wait_for(&mut rt, "search art", |rt| {
        perf_ready(&rt.state).unwrap() && crate::art::perf_ready(&rt.state)
    });
    rt.settle_all();
    let held = crate::art::Held::new();
    rt.click_by_role_in("page-content", "button", "Soundings");
    let page = delay_page(&mut rt);
    assert!(rt.presented("page-flight").is_some());
    for _ in 0..36 {
        rt.frame(1. / 60.);
    }
    let landed = picture(&mut rt);
    show_page(&mut rt, page, Some("demo://missing-cover"));
    assert!(
        picture(&mut rt) == landed,
        "the episode list displaced the landed picture"
    );
    assert_eq!(rt.presented("header-cover").unwrap().1, 1.);
    assert!(!crate::art::perf_ready(&rt.state));
    let visit = rt.state.browse.visit;
    rt.click("bar-cover");
    rt.settle_all();
    assert!(rt.state.page.is_stage());
    rt.click("song-back");
    rt.settle_all();
    assert_eq!(rt.state.browse.visit, visit);
    assert!(picture(&mut rt) == landed, "Back lost the show's picture");
    held.land(&rt.state);
    rt.frame(0.);
    rt.update(|s, _| s.hidden = true);
    rt.frame(0.);
    rt.update(|s, _| s.hidden = false);
    rt.frame(0.);
    assert!(
        picture(&mut rt) == landed,
        "the failed replacement displaced the picture"
    );
    rt.update(|s, _| s.browse.error = Some(ApiError::Network("offline".into())));
    rt.frame(0.);
    assert!(
        picture(&mut rt) == landed,
        "a late list error cleared the picture"
    );
    rt.update(|s, _| {
        view::retry(s);
        settle_detail(s);
        s.browse.content.cover = Some("demo://missing-cover".into());
    });
    rt.frame(0.);
    assert_eq!(rt.state.browse.visit, visit);
    assert!(picture(&mut rt) == landed, "retry lost the show's picture");
    let replacement = "demo://california-lullabye";
    rt.update(|s, _| {
        // The sidebar uses the same few pictures. Leave only the show's
        // so the replacement has to arrive through the loader.
        let episode = s.browse_song(0, 0).unwrap().clone();
        crate::art::reset(s);
        crate::art::prime_field(s, &episode);
        assert!(!crate::art::here(s, replacement));
        s.browse.content.cover = Some(replacement.into());
    });
    rt.frame(0.);
    wait_for(&mut rt, "replacement", |rt| {
        crate::art::here(&rt.state, replacement)
    });
    assert!(picture(&mut rt) != landed, "the header never upgraded");
    rt.update(|s, _| {
        open(s, Detail::Album(AlbumId("another".into())));
        settle_detail(s);
        s.browse.content.cover = Some("demo://missing-cover".into());
    });
    rt.frame(0.);
    assert!(rt.state.browse.card_cover.is_none());
    assert!(
        picture(&mut rt) != landed,
        "the next page inherited the podcast"
    );
}

#[cfg(feature = "probe")]
#[test]
fn the_four_covers_of_a_new_playlist_wait_for_its_own_image_to_decode() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-library", true).unwrap();
    s.navigate_with(Page::Library, |b| b.tab = Tab::Playlists);
    settle_detail(&mut s);
    let Rows::Cards(items) = &mut s.browse.content.groups[0].rows else {
        unreachable!()
    };
    let HomeItem::Playlist(p) = items.remove(0) else {
        unreachable!()
    };
    let id = p.id;
    let fresh = crate::playlists::confirmed(&mut s, &id, &p.title, true, Some(8), []).unwrap();
    assert!(fresh.thumbnail.is_none());
    let mut rt = window(s, (1100., 800.));
    rt.settle_all();
    wait_for(&mut rt, "collage", |rt| {
        rt.state.browse.covers.held(&id.0).len() == 4 && crate::art::perf_ready(&rt.state)
    });
    rt.settle_all();
    rt.update(|s, _| {
        crate::art::reset(s);
        let mut track = s.current().unwrap().clone();
        for url in s.browse.covers.held(&id.0).to_vec() {
            track.thumbnail = Some(url);
            crate::art::prime_field(s, &track);
        }
    });
    let held = crate::art::Held::new();
    rt.click(&format!("card-{}", id.0));
    let page = delay_page(&mut rt);
    for _ in 0..45 {
        rt.frame(1. / 60.);
    }
    let landed = picture(&mut rt);
    let albums = rt
        .state
        .transport
        .catalog
        .fixtures()
        .unwrap()
        .library_albums()
        .unwrap();
    let replacement = albums
        .into_iter()
        .filter_map(|a| a.thumbnail)
        .find(|url| !crate::art::here(&rt.state, url))
        .unwrap();
    show_page(&mut rt, page, Some(&replacement));
    assert!(picture(&mut rt) == landed, "the rows displaced the collage");
    held.land(&rt.state);
    rt.frame(0.);
    assert!(crate::art::here(&rt.state, &replacement));
    assert!(picture(&mut rt) != landed, "the new cover never appeared");
}

#[cfg(feature = "probe")]
#[test]
fn a_page_without_an_image_keeps_the_card_at_full_size() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (tab, reduced) in [(Tab::Artists, false), (Tab::Playlists, true)] {
        let mut s = crate::probe::start("still-library", true).unwrap();
        s.navigate_with(Page::Library, |b| b.tab = tab);
        settle_detail(&mut s);
        let Rows::Cards(items) = &mut s.browse.content.groups[0].rows else {
            unreachable!()
        };
        let url = match &mut items[0] {
            HomeItem::Artist(a) => &mut a.thumbnail,
            HomeItem::Playlist(p) => &mut p.thumbnail,
            _ => unreachable!(),
        };
        *url = Some("demo://california-lullabye".into());
        let key = format!("card-{}", card_id(&items[0]));
        s.browse.reorder();
        let mut rt = window(s, (1568., 990.));
        rt.set_system_reduced_motion(reduced);
        rt.settle_all();
        wait_for(&mut rt, "card covers", |rt| {
            crate::art::perf_ready(&rt.state)
        });
        let _held = crate::art::Held::new();
        rt.click(&key);
        let page = delay_page(&mut rt);
        assert_eq!(rt.presented("page-flight").is_none(), reduced);
        for _ in 0..45 {
            rt.frame(1. / 60.);
        }
        let landed = picture(&mut rt);
        assert!(landed.len() > 220 * 220 * 4);
        if tab == Tab::Artists {
            assert_eq!(landed[3], 0, "round portrait");
        }
        show_page(&mut rt, page, None);
        assert!(
            picture(&mut rt) == landed,
            "{tab:?} lost the card or shrank it"
        );
    }
}

#[cfg(feature = "probe")]
#[test]
fn podcast_search_opens_a_show_and_saves_only_with_a_known_toggle() {
    use rune::{Key, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = still(
        crate::probe::start("search-podcasts", true).unwrap(),
        (1280., 900.),
    );
    wait_for(&mut rt, "podcast results", |rt| {
        perf_ready(&rt.state).unwrap()
    });
    rt.focus_by_role_in("page-content", "button", "Soundings");
    type_key(&mut rt, Key::Enter, rune::Mods::NONE);
    wait_for(&mut rt, "show", |rt| rt.state.browse.content.podcast);
    for expected in [true, false] {
        rt.click("browse-save");
        wait_for(&mut rt, "confirmed membership", |rt| {
            playlist_rows(&rt.state).and_then(|p| p.saved) == Some(expected)
        });
    }
    wait_for(&mut rt, "Undo removing the show", |rt| {
        rt.find("notice-act").is_some()
    });
    rt.click("notice-act");
    wait_for(&mut rt, "show restored", |rt| {
        playlist_rows(&rt.state).and_then(|p| p.saved) == Some(true)
    });
    rt.update(|s, _| {
        let Rows::Playlist(p) = &mut s.browse.content.groups[0].rows else {
            panic!("expected a show")
        };
        p.saved = None;
    });
    rt.frame(0.);
    assert!(rt.find("browse-save").is_none());
    rt.update(|s, _| s.back());
    wait_for(&mut rt, "search", |rt| {
        rt.state.library() == Page::Search && perf_ready(&rt.state).unwrap()
    });
    assert!(matches!(
        rt.state.browse.search,
        Some((_, SearchFilter::Podcasts))
    ));
}

#[cfg(feature = "probe")]
#[test]
fn a_playing_show_only_follows_its_own_page_in_an_untouched_queue() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for case in ["last", "manual", "clear", "filter"] {
        let mut rt = still(crate::probe::start("podcast", true).unwrap(), (1100., 760.));
        wait_for(&mut rt, "loaded show", |rt| rt.find("show-more").is_some());
        if case == "last" {
            // Only the November rows belong to this selection, including the next page.
            rt.update(|s, _| {
                s.browse.order.find = rune::TextEdit::new("nov".to_owned());
                s.browse.reorder();
            });
            rt.frame(0.);
        }
        rt.click("browse-play-0");
        // The song shows before the queue has answered, and only then is a page for it.
        wait_for(&mut rt, "playing the show", |rt| {
            let s = &rt.state;
            s.current().is_some_and(|t| t.id.0.starts_with("soundings"))
                && s.player.as_ref().unwrap().queue.answered == s.queue.asked
        });
        if case == "last" {
            wait_for(&mut rt, "next page in the queue", |rt| {
                rt.state.player.as_ref().unwrap().upcoming.len() == 2
            });
            assert_eq!(rt.state.current().unwrap().id.0, "soundings03");
            assert_eq!(
                rt.state.player.as_ref().unwrap().upcoming[0].id.0,
                "soundings04"
            );
            continue;
        }
        assert_eq!(rt.state.player.as_ref().unwrap().upcoming.len(), 3);
        let asked = rt.state.queue.asked;
        if case == "clear" {
            rt.update(|s, _| {
                assert!(s.edit_queue(QueueAction::Clear, s.source()));
            });
            wait_for(&mut rt, "manual queue edit", |rt| {
                rt.state.player.as_ref().unwrap().upcoming.is_empty()
            });
        } else if case == "filter" {
            rt.update(|s, _| {
                s.browse.order.find = rune::TextEdit::new("nov".to_owned());
                s.browse.reorder();
            });
            rt.frame(0.);
        }
        rt.click("show-more");
        wait_for(&mut rt, "second page", |rt| {
            playlist_rows(&rt.state).unwrap().tracks.len() == 6
        });
        if case == "manual" {
            wait_for(&mut rt, "manual load extends queue", |rt| {
                rt.state.player.as_ref().unwrap().upcoming.len() == 5
            });
        } else {
            assert_eq!(
                rt.state.queue.asked,
                asked + u64::from(case == "clear"),
                "{case}"
            );
        }
    }
}

#[cfg(feature = "probe")]
#[test]
fn the_web_playlist_menu_waits_for_its_own_page_before_removing() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = library_at("playlists", false, 12, 1199., 0.);
    let id = "PLFromTheWeb";
    let mut card = saved_card(id);
    card.web_only = true;
    let mut page = crate::browse::playlist(&crate::probe::start("still-playlist", true).unwrap())
        .unwrap()
        .clone();
    page.summary = card.clone();
    page.saved = Some(true);
    page.editable = false;
    let (release, wait) = tokio::sync::oneshot::channel();
    let detail = Detail::Playlist(card.id.clone());
    let request = Request::List(detail.clone());
    rt.update(move |s, _| {
        // The pointer has already started the first page. Hold its
        // reply until the disabled row is on screen.
        let task = s.transport.runtime.spawn(async move {
            wait.await.unwrap();
            Ok((Update::Part(PlaylistPart::First(Box::new(page))), None))
        });
        s.browse.ahead.keep(ahead::Read {
            detail,
            started: std::time::Instant::now(),
            task,
        });
        s.browse.pretend = Some(Default::default());
        let Rows::Cards(items) = &mut s.browse.content.groups[0].rows else {
            unreachable!()
        };
        items.insert(0, HomeItem::Playlist(card));
        s.home.playlist_cards(items, true, Some(Instant::now()));
        s.browse.reorder();
    });
    rt.frame(0.25);
    let (x, y) = rt.find("card-PLFromTheWeb").unwrap();
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.25);
    assert!(rt.find("card-pin").is_some());
    let disabled = |rt: &rune::Runtime<State>| {
        rt.accessibility_tree()
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some("card-remove"))
            .map(|(_, n)| n.is_disabled())
    };
    assert_eq!(disabled(&rt), Some(true));
    release.send(()).unwrap();
    wait_for(&mut rt, "ownership from the first page", |rt| {
        disabled(rt) == Some(false)
    });
    rt.update(|s, _| assert!(s.browse.ahead.enter(Some(&request)).1.is_some()));
    let book = rt.state.browse.pretend.as_ref().unwrap().clone();
    assert!(book.lock().unwrap().calls.is_empty());
    rt.click("card-remove");
    wait_for(&mut rt, "removal", |_| {
        !book.lock().unwrap().calls.is_empty()
    });
    assert_eq!(book.lock().unwrap().calls, [(1, "off", id.into())]);
}

#[cfg(feature = "probe")]
#[test]
fn closing_the_web_menu_cancels_the_check_without_a_retry_loop() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = library_at("playlists", false, 12, 1199., 0.);
    let mut card = saved_card("PLWaitingWeb");
    card.web_only = true;
    let id = card.id.clone();
    let (release, wait) = tokio::sync::oneshot::channel::<()>();
    rt.update(|s, _| {
        let task = s.transport.runtime.spawn(async move {
            let _ = wait.await;
            Err(ApiError::NotFound)
        });
        s.browse.ahead.keep(ahead::Read {
            detail: Detail::Playlist(id.clone()),
            started: std::time::Instant::now(),
            task,
        });
        let item = HomeItem::Playlist(card);
        s.home
            .playlist_cards(std::slice::from_ref(&item), true, Some(Instant::now()));
        crate::menus::open_card(s, item, s.source());
        assert!(s.menus.owner.is_some());
        crate::menus::close(s);
    });
    wait_for(&mut rt, "canceled ownership read", |_| release.is_closed());
    rt.update(|s, _| {
        s.browse.ahead.keep(ahead::Read {
            detail: Detail::Playlist(id.clone()),
            started: std::time::Instant::now(),
            task: s.transport.runtime.spawn(async { Err(ApiError::NotFound) }),
        });
        s.menus.owner = OwnerCheck::start(s, &id);
        assert!(s.menus.owner.is_some(), "a canceled read is still eligible");
    });
    wait_for(&mut rt, "failed ownership read", |rt| {
        OwnerCheck::reason(&rt.state, rt.state.menus.owner.as_ref()).starts_with("Open")
    });
    rt.update(|s, _| {
        crate::menus::close(s);
        assert!(
            OwnerCheck::start(s, &id).is_none(),
            "a real error stops retries"
        );
    });
    assert!(rt.state.home.sidebar_playlist(&id.0).is_none());
}

/// Frames enough for places to show, or for an answer to take over from them.
#[cfg(feature = "probe")]
pub(crate) fn half_a_second(rt: &mut rune::Runtime<State>) {
    for _ in 0..30 {
        rt.frame(1. / 60.);
    }
}

/// What is drawn at this size, from the top: a bar or a cover of a place.
#[cfg(feature = "probe")]
pub(crate) fn sized(rt: &rune::Runtime<State>, w: f32, h: f32) -> Vec<[f32; 4]> {
    let all = rt.elements();
    let mut found: Vec<_> = all
        .iter()
        .map(|e| e.rect)
        .filter(|r| (r[2] - w).abs() < 0.1 && (r[3] - h).abs() < 0.1)
        .collect();
    found.sort_by(|a, b| a[1].total_cmp(&b[1]));
    found
}

#[cfg(feature = "probe")]
#[test]
fn waiting_songs_fill_the_window_and_end_where_the_times_do() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (page, high) in [("playlist", 56.), ("album", 48.)] {
        for size in [(480., 760.), (1100., 760.), (2560., 1440.)] {
            let mut rt = still(crate::probe::start(page, true).unwrap(), size);
            half_a_second(&mut rt);
            let key = if page == "playlist" {
                "playlist-pick-0"
            } else {
                "browse-row-0-0"
            };
            let row = rt.presented(key).unwrap().0;
            let mut kept = None;
            rt.update(|s, _| preview_wait(s, &mut kept));
            half_a_second(&mut rt);
            let times = sized(&rt, 32., 10.);
            let end = row[0] + row[2] - crate::ui::tokens::space::ROW_REACH;
            for time in &times {
                assert!(
                    (time[0] + 32. - end).abs() <= 1.,
                    "{page} {size:?} {time:?}"
                );
            }
            let foot = size.1 - rt.state.class().foot();
            let last = times.last().unwrap()[1] + 5. + high * 0.5;
            assert!(
                last <= foot && foot - last < high * 3.,
                "{page} {size:?}: {last}, {foot}"
            );
            // The first length stands in the middle of the first row.
            let middle = times[0][1] + 5.;
            assert!(
                (middle - row[1] - row[3] * 0.5).abs() <= 1.,
                "{page} {size:?}: {middle}"
            );
            rt.update(|s, _| preview_wait(s, &mut kept));
            half_a_second(&mut rt);
            assert_eq!(rt.presented(key).unwrap().0, row);
        }
    }
}

#[cfg(feature = "probe")]
#[test]
fn library_covers_come_where_their_places_stood() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for kind in ["all", "albums", "artists", "playlists"] {
        for width in [480., 1100., 2560.] {
            let mut s = crate::probe::start("library", true).unwrap();
            page_sample(&mut s, kind);
            let mut rt = still(s, (width, 1000.));
            half_a_second(&mut rt);
            let grid = rt.presented("library-cards").unwrap().0;
            let mut kept = None;
            rt.update(|s, _| preview_wait(s, &mut kept));
            half_a_second(&mut rt);
            assert_eq!(rt.presented("library-waiting").unwrap().1, 1.);
            let wait = rt.presented("library-waiting").unwrap().0;
            // All puts the last album over a narrow page only if it comes first.
            let lead = if (kind, width) == ("all", 480.) {
                72.
            } else {
                0.
            };
            assert_eq!(wait[..2], [grid[0], grid[1] - lead], "{kind} {width}");
            rt.update(|s, _| preview_wait(s, &mut kept));
            half_a_second(&mut rt);
            assert!(rt.presented("library-waiting").is_none());
            assert_eq!(rt.presented("library-cards").unwrap().0[..2], grid[..2]);
        }
    }
}

#[cfg(feature = "probe")]
#[test]
fn the_filters_of_a_search_stay_where_they_are_when_the_answer_comes() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for width in [480., 1100., 2560.] {
        let mut rt = still(crate::probe::start("search", true).unwrap(), (width, 900.));
        half_a_second(&mut rt);
        let at = rt.presented("search-all").unwrap().0;
        let cover = rt.presented("header-cover").unwrap().0;
        let mut kept = None;
        rt.update(|s, _| preview_wait(s, &mut kept));
        half_a_second(&mut rt);
        // An artist without a picture gets a smaller sign in its place.
        let place = rt.presented("header-cover").unwrap().0;
        assert_eq!(place[..2], cover[..2], "{width}");
        let filters = rt.presented("search-all").unwrap().0;
        assert_eq!(filters[0], at[0], "{width}");
        assert!(
            (filters[1] - at[1]).abs() <= 1.,
            "{width}: {filters:?} {at:?}"
        );
        assert!(rt.presented("loading-rows").is_some());
        // Whatever was pasted, a link to a song has no top result.
        rt.update(|s, _| {
            s.browse.search = Some((
                "https://music.youtube.com/watch?v=abcdefghijk".into(),
                SearchFilter::All,
            ));
        });
        rt.frame(0.);
        assert!(rt.presented("header-cover").is_none());
    }
}

#[cfg(feature = "probe")]
#[test]
fn an_episode_waits_for_its_notes_and_not_for_songs() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = still(crate::probe::start("episode", true).unwrap(), (1100., 760.));
    let mut kept = None;
    rt.update(|s, _| preview_wait(s, &mut kept));
    half_a_second(&mut rt);
    assert!(
        sized(&rt, 32., 10.).is_empty(),
        "there are no lengths to come"
    );
    assert!(
        !sized(&rt, 128., 14.).is_empty(),
        "the heading has its place"
    );
}

#[cfg(feature = "probe")]
#[test]
fn places_skip_a_quick_answer_and_rest_while_they_wait() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for reduced in [true, false] {
        for (page, key) in [("library", "library-waiting"), ("search", "loading-rows")] {
            let mut rt = still(crate::probe::start(page, true).unwrap(), (1100., 760.));
            rt.set_system_reduced_motion(reduced);
            half_a_second(&mut rt);
            let mut kept = None;
            rt.update(|s, _| preview_wait(s, &mut kept));
            rt.frame(0.);
            rt.frame(0.1);
            assert_eq!(rt.presented(key).unwrap().1, 0., "{page}: nothing flashes");
            rt.frame(0.1);
            rt.frame(1. / 60.);
            let shown = rt.presented(key).unwrap().1;
            assert_eq!(shown == 1., reduced, "{page}: {shown}");
            half_a_second(&mut rt);
            assert_eq!(rt.presented(key).unwrap().1, 1.);
            assert!(!rt.frame(1. / 60.), "{page}: nothing runs while it waits");
        }
    }
}

#[cfg(feature = "probe")]
#[test]
fn the_keyboard_stays_where_it_is_when_the_answer_takes_over() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (page, key, next) in [
        ("search", "search-all", "browse-row-0-0"),
        ("playlist", crate::home::PLAYLIST_TOOLS, ""),
    ] {
        for width in [480., 1100.] {
            let mut rt = still(crate::probe::start(page, true).unwrap(), (width, 760.));
            half_a_second(&mut rt);
            let mut kept = None;
            rt.update(|s, _| preview_wait(s, &mut kept));
            half_a_second(&mut rt);
            rt.update(|_, tx| tx.focus(key, true));
            rt.frame(0.);
            assert_eq!(rt.presented_focus_key(), Some(key), "{width}");
            rt.update(|s, _| preview_wait(s, &mut kept));
            for _ in 0..30 {
                rt.frame(1. / 60.);
                assert_eq!(rt.presented_focus_key(), Some(key), "{width}");
            }
            rt.update(|_, tx| assert!(tx.focus_visible()));
            type_key(&mut rt, rune::Key::Tab, rune::Mods::NONE);
            // Tab goes on into what came.
            let now = rt.presented_focus_key().unwrap_or_default();
            assert!(now != key && now.starts_with(next), "{page} {width}: {now}");
        }
    }
}

/// "Last added album" comes and goes above them.
#[cfg(feature = "probe")]
#[test]
fn library_tools_keep_the_focus_in_a_narrow_window() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for kind in ["all", "albums"] {
        let mut s = crate::probe::start("library", true).unwrap();
        page_sample(&mut s, kind);
        let mut rt = still(s, (480., 760.));
        let mut kept = None;
        half_a_second(&mut rt);
        for key in ["library-find", "browse-sort", "library-kinds"] {
            rt.update(|s, _| preview_wait(s, &mut kept));
            half_a_second(&mut rt);
            rt.update(move |_, tx| tx.focus(key, true));
            rt.frame(0.);
            assert_eq!(rt.presented_focus_key(), Some(key), "{kind}: no {key}");
            rt.update(|s, _| preview_wait(s, &mut kept));
            half_a_second(&mut rt);
            assert_eq!(rt.presented_focus_key(), Some(key), "{kind}");
        }
    }
}
