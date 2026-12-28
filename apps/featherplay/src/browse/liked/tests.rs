use featherplay_controller::controller::Action as PlayerAction;
use featherplay_core::model::{TrackId, VideoType};
use rune::{Runtime, tooling::HeadlessScopeGuard};

use super::super::tests::wait_for;
use super::*;

const SONGS: &str = "liked-songs-list";
const VIDEOS: &str = "liked-videos-list";

fn answers(rt: &Runtime<State>, videos: Result<usize, ApiError>) {
    let of = rt.state.transport.catalog.fixtures().unwrap();
    of.answer_liked_videos(videos.map(|n| crate::probe::videos(&of, n)));
}

fn asked(rt: &Runtime<State>) -> usize {
    let of = rt.state.transport.catalog.fixtures().unwrap();
    of.reads("liked_videos")
}

/// Home, with an account that liked so many videos.
fn home(width: f32, videos: usize) -> Runtime<State> {
    let s = crate::probe::start("home", true).unwrap();
    let rt = crate::browse::tests::still(s, (width, 800.));
    answers(&rt, Ok(videos));
    rt
}

fn settled(rt: &mut Runtime<State>) {
    wait_for(rt, "the list", |rt| rt.state.browse.task.is_none());
    rt.frame(0.3);
    rt.frame(0.3);
}

/// Opens Liked songs, up to where the videos are known.
fn open_songs(rt: &mut Runtime<State>) {
    let before = asked(rt);
    rt.update(|s, _| liked(s));
    wait_for(rt, "the songs", |rt| rt.state.browse.task.is_none());
    wait_for(rt, "the videos", |rt| {
        let read = rt.state.browse.liked.ahead.as_ref();
        asked(rt) > before && read.is_none_or(|read| read.task.is_finished())
    });
    rt.frame(0.3);
    rt.frame(0.3);
}

fn press(rt: &mut Runtime<State>, key: &str) {
    rt.click(key);
    settled(rt);
}

/// The demo account has a few songs only, too few to scroll far.
fn longer(rt: &mut Runtime<State>) {
    let of = rt.state.transport.catalog.fixtures().unwrap();
    let more = crate::probe::videos(&of, 200);
    rt.update(|s, _| {
        match &mut s.browse.content.groups[0].rows {
            Rows::Tracks(tracks) => std::sync::Arc::make_mut(tracks).extend(more),
            Rows::Playlist(p) => p.tracks.extend(more),
            Rows::Cards(_) => unreachable!(),
        }
        s.browse.reorder();
    });
}

fn heading(rt: &Runtime<State>, name: &str) -> bool {
    rt.find_by_role("heading", name).is_ok()
}

fn label(rt: &Runtime<State>, key: &str) -> Option<String> {
    let there = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key));
    there.and_then(|e| e.label.map(|l| l.to_string()))
}

fn ids(s: &State) -> Vec<TrackId> {
    let tracks = s.browse.content.groups[0].rows.tracks().unwrap();
    tracks.iter().map(|t| t.id.clone()).collect()
}

#[test]
fn a_number_stands_until_the_list_was_read_to_its_end_again() {
    use Videos::*;
    for (before, here, whole, after) in [
        (None, 3, true, All(3)),
        (None, 0, true, All(0)),
        (None, 3, false, GoOn),
        // Nobody knows whether there are any, so they can be looked for.
        (None, 0, false, GoOn),
        (Some(All(14)), 3, false, All(14)),
        (Some(All(14)), 3, true, All(3)),
        (Some(All(14)), 20, false, GoOn),
        (Some(All(0)), 0, false, All(0)),
        (Some(GoOn), 5, true, All(5)),
    ] {
        assert_eq!(Videos::after(before, here, whole), after);
    }
    let text = serde_json::to_string(&Counts {
        songs: Some(312),
        videos: Some(All(14)),
    });
    let kept: Counts = serde_json::from_str(&text.unwrap()).unwrap();
    assert_eq!((kept.songs, kept.videos), (Some(312), Some(All(14))));
}

#[tokio::test]
async fn the_numbers_of_each_account_are_there_after_a_start() {
    let home = std::env::var_os("FEATHERPLAY_HOME").unwrap();
    let dir = tempfile::TempDir::new_in(home).unwrap();
    let open = || LibraryCache::new(&featherplay_store::Paths::from_home(dir.path()));
    let done = || task::writes_done(std::time::Duration::from_secs(10));
    let one = Counts {
        songs: Some(312),
        videos: Some(Videos::All(14)),
    };
    let other = Counts {
        songs: Some(9),
        videos: Some(Videos::GoOn),
    };
    one.keep(open(), "0/1".into());
    other.keep(open(), "0/2".into());
    assert!(done().await);
    assert_eq!(Counts::kept(&open(), "0/1"), Some(one));
    assert_eq!(Counts::kept(&open(), "0/2"), Some(other));
    assert_eq!(Counts::kept(&open(), "0/3"), None);

    // An answer that comes after signing out leaves nothing behind.
    let gone = open();
    gone.revoke();
    other.keep(gone, "0/1".into());
    assert!(done().await);
    assert_eq!(Counts::kept(&open(), "0/1"), Some(one));
}

#[test]
fn the_choice_comes_where_the_number_stood_and_only_with_videos() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = home(1100., 0);
    open_songs(&mut rt);
    let songs = ids(&rt.state).len();
    let still = |rt: &Runtime<State>| {
        let row = super::super::tests::nth(rt, &format!("{}-0-", rt.state.browse.generation), 0);
        [row.as_deref(), Some("browse-play-0"), Some("playlist-find")]
            .map(|key| rt.find(key.unwrap()).unwrap())
    };
    assert!(rt.find(VIDEOS).is_none() && rt.find(SONGS).is_none());
    let before = still(&rt);

    // The account likes a few, and comes again.
    answers(&rt, Ok(3));
    rt.update(|s, _| {
        rated(s);
        s.back();
    });
    open_songs(&mut rt);
    assert_eq!(label(&rt, SONGS), Some(format!("Songs {songs}")));
    assert_eq!(label(&rt, VIDEOS).as_deref(), Some("Videos 3"));
    assert_eq!(still(&rt), before, "nothing else moves");
    assert!(heading(&rt, "Liked songs"));
    // Until somebody opens them there was one request for each visit.
    assert_eq!(asked(&rt), 2);
    press(&mut rt, VIDEOS);
    assert_eq!(asked(&rt), 2, "what was read behind the songs is shown");
    assert_eq!(ids(&rt.state).len(), 3);
}

#[test]
fn liked_videos_explain_the_list_once() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = home(812., 3);
    open_songs(&mut rt);
    press(&mut rt, VIDEOS);
    for width in [812., 480., 1107., 1568.] {
        rt.set_viewport((width, 800.), 1.);
        rt.step_headless(0.1);
        let line = "Videos you liked that aren't songs, here or elsewhere.";
        let count = rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting && e.text.as_deref() == Some(line))
            .count();
        assert_eq!(count, 1, "{width}");
    }
}

#[test]
fn liked_songs_can_be_picked_from_the_sidebar() {
    use crate::browse::tests::type_key;
    use crate::playlists::{has_picks, selected};
    use rune::{Key, Mods};

    let _scope = HeadlessScopeGuard::enter();
    let mut rt = home(1100., 3);
    press(&mut rt, "liked-songs");
    wait_for(&mut rt, "Videos 3", |rt| {
        label(rt, VIDEOS).as_deref() == Some("Videos 3")
    });
    let row = format!("{}-0-0", rt.state.browse.generation);
    let [x, y, _, h] = rt.presented(&row).unwrap().0;
    rt.pointer_down(x + 100., y + h / 2.);
    rt.pointer_up(x + 100., y + h / 2.);
    rt.frame(0.1);
    let clicked = selected(&rt.state, 0) && rt.find("picked-next").is_some();
    type_key(&mut rt, Key::Command('a'), Mods::CMD);
    let all = has_picks(&rt.state) && (0..ids(&rt.state).len()).all(|i| selected(&rt.state, i));
    assert_eq!((clicked, all), (true, true), "row click and Ctrl+A");
    assert!(rt.find("picked-add").is_some());
    assert!(rt.find("picked-remove").is_none());
    press(&mut rt, "picked-clear");
    assert!(!has_picks(&rt.state));
    rt.click("browse-row-0-0");
    press(&mut rt, VIDEOS);
    assert!(!has_picks(&rt.state));
    rt.click("browse-row-0-1");
    rt.frame(0.1);
    assert!(selected(&rt.state, 1));
    assert!(rt.find("picked-next").is_some() && rt.find("picked-remove").is_none());
    press(&mut rt, SONGS);
    assert!(!has_picks(&rt.state));
}

#[test]
fn liked_picks_follow_the_visible_songs_through_ratings_counts_sort_and_find() {
    use crate::browse::tests::type_key;
    use crate::playlists::{has_picks, selected};
    use featherplay_core::model::LikeStatus;
    use rune::{Key, Mods, PhysicalInput};

    let _scope = HeadlessScopeGuard::enter();
    let mut rt = home(1100., 3);
    open_songs(&mut rt);
    let songs = ids(&rt.state);
    rt.click("browse-row-0-0");
    rt.physical_input(PhysicalInput::Modifiers(Mods::SHIFT));
    rt.click("browse-row-0-2");
    rt.physical_input(PhysicalInput::Modifiers(Mods::CTRL));
    rt.click("browse-row-0-1");
    rt.physical_input(PhysicalInput::Modifiers(Mods::NONE));
    rt.update(|s, _| {
        crate::menus::confirm_rating(s, &songs[0], LikeStatus::Indifferent);
        let mut counts = s.browse.liked.counts;
        counts.videos = Some(Videos::All(4));
        count(s, counts);
    });
    press(&mut rt, "browse-sort");
    press(&mut rt, "order-Artist");
    assert_eq!(label(&rt, VIDEOS).as_deref(), Some("Videos 4"));
    assert_eq!(
        [0, 1, 2].map(|i| selected(&rt.state, i)),
        [true, false, true]
    );
    press(&mut rt, "playlist-find");
    type_key(&mut rt, Key::Text("Origami".into()), Mods::NONE);
    assert_eq!(playlist_order(&rt.state), Some([2].as_slice()));
    assert!(selected(&rt.state, 2) && !selected(&rt.state, 0));
    type_key(&mut rt, Key::Escape, Mods::NONE);
    assert!(selected(&rt.state, 2) && !selected(&rt.state, 0));
    type_key(&mut rt, Key::Escape, Mods::NONE);
    type_key(&mut rt, Key::Escape, Mods::NONE);
    assert!(!has_picks(&rt.state));
    assert!(showing_liked(&rt.state));
}

#[test]
fn a_song_liked_while_browsing_videos_appears_back_in_songs() {
    use featherplay_controller::controller::UiEvent;
    use featherplay_core::model::LikeStatus;

    let _scope = HeadlessScopeGuard::enter();
    let mut rt = home(1100., 3);
    open_songs(&mut rt);
    // The fixture is the list after the like. The first read predates it.
    let id = ids(&rt.state)[0].clone();
    rt.update(|s, _| {
        match &mut s.browse.content.groups[0].rows {
            Rows::Tracks(v) => std::sync::Arc::make_mut(v).retain(|t| t.id != id),
            Rows::Playlist(p) => p.tracks.retain(|t| t.id != id),
            Rows::Cards(_) => unreachable!(),
        }
        s.browse.reorder();
    });
    press(&mut rt, VIDEOS);
    let videos = ids(&rt.state);
    rt.update(|s, _| s.event(UiEvent::RatingResult(id.clone(), Some(LikeStatus::Like))));
    rt.frame(0.);
    assert_eq!(ids(&rt.state), videos);
    press(&mut rt, SONGS);
    assert!(
        ids(&rt.state).contains(&id),
        "used the list from before the like"
    );
}

#[test]
fn play_and_find_go_by_the_list_that_is_shown() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = home(1100., 3);
    open_songs(&mut rt);
    let mut sent = rt.state.transport.capture_actions();
    let mut played = |rt: &mut Runtime<State>| {
        rt.click("browse-play-0");
        std::iter::from_fn(|| sent.try_recv().ok()).find_map(|action| match action {
            PlayerAction::QueueFrom(QueueAction::PlayFrom { tracks, from, .. }, ..) => {
                Some((tracks, from.page))
            }
            _ => None,
        })
    };
    let (tracks, _) = played(&mut rt).unwrap();
    assert!(tracks.iter().all(|t| !t.id.0.starts_with("liked-video")));
    let songs = tracks.len();

    press(&mut rt, VIDEOS);
    assert!(heading(&rt, "Liked videos") && !heading(&rt, "Liked songs"));
    assert!(showing_liked(&rt.state), "the sidebar's place is the same");
    let (tracks, page) = played(&mut rt).unwrap();
    assert_eq!(tracks.len(), 3);
    assert!(tracks.iter().all(|t| t.video_type == VideoType::UserVideo));
    assert_eq!(page, Some(Place::Playlist(PlaylistId("LL".into()))));

    rt.update(|s, _| {
        s.browse.order.find = TextEdit::new("ferry");
        open_find(s);
        s.browse.reorder();
    });
    rt.frame(0.1);
    assert_eq!(rt.state.browse.order.shown, Some(vec![1]));
    // Back to the songs, which weren't read again and are all there.
    rt.update(|s, _| choose(s, false));
    assert!(!rt.state.browse.loading());
    rt.frame(0.1);
    assert!(rt.state.browse.order.shown.is_none());
    assert_eq!(ids(&rt.state).len(), songs);
}

#[test]
fn sorting_liked_songs_at_the_top_keeps_the_whole_head() {
    let _scope = HeadlessScopeGuard::enter();
    for width in [1100., 480.] {
        let mut rt = home(width, 40);
        open_songs(&mut rt);
        longer(&mut rt);
        rt.frame(0.1);
        let line = rt.presented(SONGS).unwrap().0;
        press(&mut rt, "browse-sort");
        press(&mut rt, "order-Artist");
        assert_eq!(rt.state.browse.order.sort, PlaylistSort::Artist);
        assert!((rt.presented(SONGS).unwrap().0[1] - line[1]).abs() < 1.);
        assert!(
            rt.scroll_offset_f64(&crate::scene::list(&rt.state))
                .unwrap()
                .1
                < 1.
        );
    }
}

#[test]
fn the_other_list_starts_at_its_first_row_under_a_line_that_stays() {
    let _scope = HeadlessScopeGuard::enter();
    for width in [1100., 480., 360.] {
        let mut rt = home(width, 40);
        open_songs(&mut rt);
        let at = |rt: &Runtime<State>| {
            let line = rt.presented(VIDEOS).unwrap().0;
            let key =
                super::super::tests::nth(rt, &format!("{}-0-0", rt.state.browse.generation), 0);
            (
                line,
                key.and_then(|key| rt.presented(&key)).map(|at| at.0[1]),
            )
        };
        let (line, first) = at(&rt);
        let under = first.unwrap() - line[1];
        longer(&mut rt);
        rt.frame(0.1);
        rt.update(|s, tx| tx.scroll_to_instant(crate::scene::list(s), 0., 900.));
        rt.frame(0.1);
        rt.frame(0.1);
        let scrolled = at(&rt).0;
        assert!(scrolled[1] < line[1], "{width}: the head is scrolled away");
        press(&mut rt, VIDEOS);
        let (line, first) = at(&rt);
        assert!(
            (line[1] - scrolled[1]).abs() < 1.,
            "{width}: {line:?} {scrolled:?}"
        );
        let now = first.expect("the first row") - line[1];
        assert!((now - under).abs() < 3., "{width}: {now} {under}");
    }
}

#[test]
fn only_the_videos_say_that_they_did_not_load() {
    let offline = || Err(ApiError::Network("offline".into()));
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = home(1100., 0);
    // Nobody knows of any.
    answers(&rt, offline());
    rt.update(|s, _| liked(s));
    settled(&mut rt);
    wait_for(&mut rt, "the answer", |rt| {
        asked(rt) > 0 && rt.state.browse.liked.ahead.is_none()
    });
    assert!(rt.find(VIDEOS).is_none() && !ids(&rt.state).is_empty());

    answers(&rt, Ok(3));
    rt.update(|s, _| s.back());
    open_songs(&mut rt);
    answers(&rt, offline());
    rt.update(|s, _| rated(s));
    press(&mut rt, VIDEOS);
    assert!(heading(&rt, "Your videos didn't load") && heading(&rt, "Liked videos"));
    assert_eq!(label(&rt, VIDEOS).as_deref(), Some("Videos 3"));
    answers(&rt, Ok(4));
    press(&mut rt, "browse-retry");
    assert_eq!(label(&rt, VIDEOS).as_deref(), Some("Videos 4"));
    assert_eq!(ids(&rt.state).len(), 4);
}

#[test]
fn nobody_signed_in_has_no_choice_and_can_sign_in() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = home(1100., 3);
    open_songs(&mut rt);
    assert!(rt.find(VIDEOS).is_some());
    rt.update(|s, _| preview(s, "out").unwrap());
    rt.frame(0.3);
    assert!(rt.find(VIDEOS).is_none());
    assert!(heading(&rt, "Your liked songs go here") && rt.find("browse-login").is_some());
}

#[test]
fn the_choice_stays_until_the_page_is_left() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = home(1100., 1);
    open_songs(&mut rt);
    answers(&rt, Ok(0));
    rt.update(|s, _| rated(s));
    press(&mut rt, VIDEOS);
    assert!(heading(&rt, "No videos here"));
    assert_eq!(label(&rt, VIDEOS).as_deref(), Some("Videos"));
    press(&mut rt, "liked-show-songs");
    assert!(heading(&rt, "Liked songs") && rt.find(VIDEOS).is_some());
    rt.update(|s, _| s.navigate(Page::Home));
    rt.update(|s, _| liked(s));
    settled(&mut rt);
    assert!(rt.find(VIDEOS).is_none());
}

/// Nobody presses anything when an answer comes, and Rune shows such a change at once.
#[test]
fn what_the_network_brings_moves_too() {
    const TICK: f64 = 1. / 60.;
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = home(1100., 3);
    open_songs(&mut rt);
    press(&mut rt, VIDEOS);
    rt.set_system_reduced_motion(false);
    // The list is waited for until its places are seen.
    rt.update(|s, _| {
        s.browse.content = Content::default();
        s.browse.task = Some(s.transport.runtime.spawn(std::future::pending()));
        s.browse.liked.counts.videos = Some(Videos::GoOn);
    });
    for _ in 0..60 {
        rt.frame(TICK);
    }
    let ground = |rt: &Runtime<State>| {
        let mut all = rt.elements().into_iter();
        let ground = all.find(|e| e.key.as_deref() == Some("tab-line") && e.path.contains(VIDEOS));
        ground.unwrap().rect[2]
    };
    let name = ground(&rt);
    let of = rt.state.transport.catalog.fixtures().unwrap();
    let list = of.playlist(&PlaylistId(LIKED_VIDEOS.into())).unwrap();
    let (post, generation) = (rt.state.post(), rt.state.browse.generation);
    let origin = rt.state.browse.source.clone().unwrap();
    post.send(move |s: &mut State| {
        let first = PlaylistPart::First(Box::new(list));
        receive(s, generation, origin.clone(), Update::Part(first));
        receive(s, generation, origin, Update::End(Ok(())));
    });
    rt.frame(TICK);
    rt.frame(TICK);
    let row = format!("{generation}-0-0");
    let ink = rt.presented(&row).unwrap().1;
    assert!(ink > 0. && ink < 0.9, "the rows come in: {ink}");
    let going = ground(&rt);
    for _ in 0..60 {
        rt.frame(TICK);
    }
    let rests = ground(&rt);
    assert!(name < going && going < rests, "{name} {going} {rests}");
    assert_eq!(rt.presented(&row).unwrap().1, 1.);
}

#[test]
fn liked_songs_opens_on_the_songs_and_back_on_what_was_left() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = home(1100., 3);
    open_songs(&mut rt);
    press(&mut rt, VIDEOS);
    rt.update(|s, _| s.navigate(Page::Explore));
    rt.update(|s, _| s.back());
    settled(&mut rt);
    assert!(showing_videos(&rt.state) && ids(&rt.state).len() == 3);
    // Its own link is a way back to the songs, not another page.
    rt.click("liked-songs");
    settled(&mut rt);
    assert!(showing_liked(&rt.state) && !showing_videos(&rt.state));
    rt.update(|s, _| open_videos(s));
    settled(&mut rt);
    assert!(showing_videos(&rt.state));
    rt.update(|s, _| s.back());
    assert_eq!(rt.state.page, Page::Home);
    rt.update(|s, _| liked(s));
    settled(&mut rt);
    assert!(!showing_videos(&rt.state));
}

/// However far a long list is scrolled, the line over it is there once, and nothing of
/// it is drawn again between the rows.
#[test]
fn the_choice_and_the_tools_are_drawn_once_while_a_long_list_scrolls() {
    use rune::render::Kind;
    let _scope = HeadlessScopeGuard::enter();
    for (width, chosen) in [
        (1100., SONGS),
        (1100., VIDEOS),
        (480., SONGS),
        (480., VIDEOS),
    ] {
        let mut rt = home(width, 3);
        open_songs(&mut rt);
        if chosen == VIDEOS {
            press(&mut rt, VIDEOS);
        }
        longer(&mut rt);
        rt.set_paint_keep_copies(true);
        rt.frame(0.3);
        let mut stuck = None;
        // Past the head in small steps, over the seventh row, and far down.
        let steps = (0..24).map(|n| n as f32 * 37.);
        for offset in steps.chain([2400., 5600., 8000.]) {
            rt.update(|s, tx| tx.scroll_to_instant(crate::scene::list(s), 0., offset));
            rt.frame(0.1);
            rt.frame(0.1);
            let at = format!("{chosen} {width} at {offset}");
            for key in [SONGS, VIDEOS, "playlist-find", "browse-sort"] {
                let all = rt.elements().into_iter();
                let there = all.filter(|e| !e.exiting && e.key.as_deref() == Some(key));
                assert_eq!(there.count(), 1, "{key}, {at}");
            }
            let seen: Vec<_> = rt
                .instances()
                .iter()
                .filter(|i| {
                    let [x, y, w, h] = i.rect;
                    let [left, top, right, bottom] = i.clip;
                    Kind::from_f32(i.params[1]) == Some(Kind::Glyph)
                        && i.fill[3] > 0.
                        && x.max(left) < (x + w).min(right)
                        && y.max(top) < (y + h).min(bottom)
                })
                .map(|i| (i.rect, i.uv))
                .collect();
            let [x, y, w, h] = rt.presented(VIDEOS).unwrap().0;
            let name: Vec<_> = seen
                .iter()
                .filter(|(at, _)| at[0] >= x && at[0] < x + w && at[1] >= y && at[1] < y + h)
                .collect();
            assert!(name.len() >= 6, "{at}: {}", name.len());
            // A copy has the letters of the name side by side as they are in the line.
            let first = name[0];
            let copies = seen.iter().filter(|(to, uv)| {
                let (dx, dy) = (to[0] - first.0[0], to[1] - first.0[1]);
                *uv == first.1
                    && name.iter().all(|(from, uv)| {
                        seen.iter().any(|(at, other)| {
                            other == uv
                                && (at[0] - from[0] - dx).abs() < 0.5
                                && (at[1] - from[1] - dy).abs() < 0.5
                        })
                    })
            });
            assert_eq!(copies.count(), 1, "{at}");
            if offset >= 400. {
                assert_eq!(*stuck.get_or_insert(y), y, "{at}");
            }
        }
    }
}

/// Play and Shuffle dim while there is nothing to play, after a while, and are back with it.
#[test]
fn play_dims_when_the_wait_shows_and_comes_back() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = home(1100., 3);
    open_songs(&mut rt);
    press(&mut rt, VIDEOS);
    rt.set_system_reduced_motion(false);
    // A view knows of it before the news comes.
    rt.frame(0.05);
    let ink = |rt: &Runtime<State>| {
        ["browse-play-0", "browse-shuffle"].map(|key| rt.presented(key).unwrap().1)
    };
    assert_eq!(ink(&rt), [1.; 2]);
    let list = std::mem::take(&mut rt.state.browse.content);
    rt.state.post().send(|s: &mut State| {
        s.browse.task = Some(s.transport.runtime.spawn(std::future::pending()));
        s.browse.reorder();
    });
    rt.frame(0.05);
    rt.frame(0.05);
    assert_eq!(ink(&rt), [1.; 2], "a short wait changes nothing");
    for _ in 0..30 {
        rt.frame(1. / 60.);
    }
    assert!(
        ink(&rt).iter().all(|ink| (ink - 0.42).abs() < 0.01),
        "{:?}",
        ink(&rt)
    );
    rt.update(|s, _| {
        s.browse.task = None;
        s.browse.content = list;
        s.browse.reorder();
    });
    for _ in 0..30 {
        rt.frame(1. / 60.);
    }
    assert_eq!(ink(&rt), [1.; 2]);
}
