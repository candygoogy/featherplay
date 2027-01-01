use std::sync::Arc;

use featherplay_controller::catalog::Source;
use featherplay_controller::controller::{PlayingFrom, QueueAction};
use featherplay_controller::place::Place;
use featherplay_core::model::Track;
use featherplay_core::text::plain;
use featherplay_ytm::ApiError;
use rune::{El, GrowthSpec, col, row};

use super::quiet::{self, Trouble};
use super::{Tab, band, first, origin, request, retry, select, shelves};
use crate::browse::{Action, rows};
use crate::ui::parts::{self, Glyph, Say, choice, pop::Aimed as _, say};
use crate::ui::tokens::{Type, space};
use crate::ui::{button, motion, muted, page_title, scroll, section, target, title};
use crate::{Page, State};

pub(super) fn page(s: &State, column: &mut crate::stage::Column, under: f32, sheet: bool) -> El {
    let width = column.width;
    let t = &s.theme;
    let home = &s.home;
    let tab = &home.tab;
    // The ground of a row goes past the page's text on both sides.
    let reach = space::ROW_REACH;
    let edge = s.class().inset();
    let mut page = scroll(super::list_key(home)).gap(space::PAGE_GAP);
    let width = if *tab == Tab::Feed {
        page = page.pb(24.).gap(32.);
        width
    } else if *tab == Tab::History {
        // Keep a song and its controls in one column, even on a wide screen.
        let span = column.fit(crate::ui::size::SONG_COLUMN);
        page = page.ml(-reach).pl(reach).w(span + 2. * reach);
        span
    } else {
        width
    };
    if *tab == Tab::History {
        page = page.child(page_title(t, &s.tr("History")));
    } else if *tab != Tab::Feed {
        page = page
            .child(page_title(t, &s.tr("Explore")))
            .child(tabs(s, width));
        if *tab == Tab::Charts
            && let Some(picker) = super::charts::picker(s, width)
        {
            page = page.child(picker);
        }
    }

    let has_content = home.has_content();
    let error = home.error.as_ref().or(home.tried.as_ref());
    let broken = broken(home);
    // The offer to bring a library takes a part of the width beside the shelves.
    let whole = width;
    let beside = first::beside(s, width).filter(|_| *tab == Tab::Feed && broken.is_none());
    let width = beside.unwrap_or(width);
    let edges = if beside.is_some() {
        parts::list::ShelfEdges {
            left: edge,
            right: first::GAP * 0.5,
            ..Default::default()
        }
    } else if matches!(tab, Tab::History | Tab::Moods) {
        Default::default()
    } else {
        column.shelves(s, width, edge, edge)
    };
    if *tab != Tab::History {
        let right = edge + edges.extra;
        page = page
            .ml(-edge)
            .mr(-right)
            .pl(edge)
            .pr(right)
            .w(whole + edge + right);
    }
    if *tab == Tab::Feed {
        if broken.is_some() {
            let name = s.tr("Home");
            let name = say(&name, Type::PageTitle, s.look.ink)
                .key("home-name")
                .role("heading")
                .label(&name);
            page = page.gap(space::PAGE_GAP).child(name);
        } else if first::shown(s) {
            page = page.child(first::head(s, beside.is_none()).w(width));
            if beside.is_some() {
                let below = s.class().title_lead() + first::TOP;
                let offer = first::offer(s).absolute(edge + whole - first::SIDE, below);
                page = page.child(motion::pane(offer, s.wheel.reduced.get()));
            }
        } else if let Some(top) = band::top(s, width, under) {
            let still = s.wheel.reduced.get() || !home.back;
            page = page.child(motion::answers(top.w(width), still));
        }
    } else if let Tab::Mood(mood) = tab {
        page = page.child(title(t, &plain(&mood.title), 26.));
    }

    let still = s.wheel.reduced.get() || !(home.back || home.late);
    if let Some(error) = broken {
        page = page.child(failure(s, error, width));
    } else if !has_content && !home.appending && (band::awaits(s) || !band::holds_place(s)) {
        page = page.child(
            if home.waiting() && !matches!(tab, Tab::History | Tab::Moods | Tab::Charts) {
                let places = shelves::loading(s, width, &edges);
                s.browse.shelf.coming.place(0, places)
            } else if home.waiting() && *tab == Tab::Moods {
                mood_places(s, width)
            } else if home.waiting() {
                crate::browse::loading_rows(s, width)
            } else {
                nothing(s, width)
            },
        );
    }

    match tab {
        Tab::History if has_content => page.child(history(s, width)),
        Tab::Moods if has_content => page
            .child(moods(s, width))
            .children(error.map(|e| more_failed(s, e, width))),
        _ if has_content => {
            let full = whole + under;
            let full = first::beside(s, full)
                .filter(|_| *tab == Tab::Feed)
                .unwrap_or(full);
            let list = shelves::list(s, width, full, sheet, edges);
            page.child(motion::answers(list, still))
        }
        _ if has_more(s) => page.child(more(s, width)),
        _ => page,
    }
}

/// Why there is nothing to show.
fn broken(home: &super::Home) -> Option<&ApiError> {
    let error = home.error.as_ref().or(home.tried.as_ref());
    error.filter(|_| !home.appending && !home.has_content())
}

/// Whether Home begins with its name, and not with the song.
pub(crate) fn titled(s: &State) -> bool {
    s.home.tab == Tab::Feed && (broken(&s.home).is_some() || first::shown(s))
}

pub(super) fn has_more(s: &State) -> bool {
    let home = &s.home;
    let failed = home.error.is_some() || home.tried.is_some();
    // The place of the pick says it already.
    if failed && band::failed(s).is_some() {
        return false;
    }
    (home.has_content() && failed)
        || (home.tab == Tab::Feed && home.listening.is_some() && home.waiting())
        || (home.tab == Tab::Feed
            && home.feed.more.is_some()
            && (home.appending || !home.loading()))
}

pub(super) fn more(s: &State, width: f32) -> El {
    let home = &s.home;
    if let Some(error) = home.error.as_ref().or(home.tried.as_ref()) {
        return more_failed(s, error, width).justify_center();
    }
    if home.waiting() {
        return crate::browse::loading_rows(s, width);
    }
    // Reserve the same height as the sleeve beside a retry.
    let slot = row().size(width, crate::ui::parts::quiet::PART).center();
    if home.loading() {
        let label = s.tr("Loading more of Home");
        return slot
            .role("status")
            .live_region(rune::LiveRegion::Polite)
            .label(&label)
            .child(motion::waiting(
                muted(&s.theme, &label)
                    .key("home-loading-more")
                    .live_region(rune::LiveRegion::Off),
            ));
    }
    let generation = home.generation;
    slot.child(
        button(&s.theme, "home-more", &s.tr("More"), false)
            .on_visible(move |s: &mut State, visible, _| {
                if visible && origin(s, generation).is_some() {
                    request(s, true);
                }
            })
            .on_press(|s: &mut State| request(s, true)),
    )
}

fn explore(s: &mut State, to: Tab) {
    crate::search::dismiss(s);
    // Switching tabs replaces this history entry. A mood is a detail page.
    if matches!(s.home.tab, Tab::Mood(_)) || matches!(to, Tab::Mood(_)) {
        s.remember_page();
        // The new list must not write its offset into the visit we just kept.
        s.scene.enter(Page::Explore);
    } else {
        s.clear_forward();
        s.scene.at_top();
    }
    s.wheel.stop();
    select(s, to);
}

fn tabs(s: &State, width: f32) -> El {
    let tabs = [
        (Tab::Releases, "New releases", "tab-releases"),
        (Tab::Charts, "Charts", "tab-charts"),
        (Tab::Moods, "Moods & genres", "tab-moods"),
    ];
    let names = tabs.each_ref().map(|(_, name, _)| s.tr(name));
    let names = names.each_ref().map(String::as_str);
    let chosen = tabs.iter().position(|(tab, ..)| {
        s.home.tab == *tab || (*tab == Tab::Moods && matches!(s.home.tab, Tab::Mood(_)))
    });
    let still = s.wheel.reduced.get();
    let chips = choice::Chips {
        key: "explore-tabs",
        names: &names,
        chosen,
        tab: true,
        room: width + space::TAB_REACH,
        still,
    };
    // Their names stand in line with the page.
    let base = row().ml(-space::TAB_REACH);
    choice::chips(&s.look, base, &chips, |i| {
        let (tab, _, key) = &tabs[i];
        let (tab, say) = (tab.clone(), Say::new(key, names[i]));
        crate::ui::parts::target(&s.look, say, false).on_press(move |s: &mut State| {
            if tab == s.home.tab {
                request(s, false);
            } else {
                explore(s, tab.clone());
            }
        })
    })
}

/// The page did not come: what happened, and what can be opened all the same.
fn failure(s: &State, error: &ApiError, width: f32) -> El {
    let saved = (s.home.tab == Tab::Feed && matches!(error, ApiError::Network(_)))
        .then(|| quiet::saved(s, width))
        .flatten();
    let page = col()
        .key("home-failed")
        .w(width)
        .child(trouble(s, error, width))
        .children(saved);
    motion::answers(page, s.wheel.reduced.get())
}

/// What went wrong and the way out of it.
pub(super) fn trouble(s: &State, error: &ApiError, width: f32) -> El {
    let history = s.library() == Page::History;
    let what = Trouble::of(error);
    let title = match error {
        ApiError::SignInRequired if history => "Sign in to see your history",
        _ => what.title,
    };
    let act = what
        .action(s, "home-sign-in", true)
        .unwrap_or_else(|| quiet::again(s, "home-retry", s.home.loading(), retry));
    let line = what.line.map(|line| s.tr(line)).unwrap_or_default();
    let words = [&s.tr(title), line.as_str()];
    quiet::page(s, what.glyph, words, Some(act), width)
}

pub(super) fn nothing(s: &State, width: f32) -> El {
    let title = s.tr(match s.home.tab {
        Tab::Feed => "No recommendations right now",
        Tab::Releases => "No new releases right now",
        Tab::Charts => "No charts for this country",
        Tab::Moods => "No moods or genres right now",
        Tab::Mood(_) => "No playlists here yet",
        Tab::History => "Songs you play show up here",
    });
    let (glyph, act) = match s.home.tab {
        Tab::Feed => {
            let act = quiet::act(s, "home-find", /* tr */ "Find music");
            (Glyph::Note, Some(act.on_press(crate::search::focus)))
        }
        Tab::History => {
            let act = quiet::act(s, "history-home", "Go to Home");
            let act = act.on_press(|s: &mut State| s.navigate(Page::Home));
            (Glyph::History, Some(act))
        }
        _ => (Glyph::Disc, None),
    };
    let page = quiet::page(s, glyph, [&title, ""], act, width);
    let page = col().key("home-nothing").w(width).child(page);
    motion::answers(page, s.wheel.reduced.get())
}

/// The page stands, but its next part or its renewal did not come.
fn more_failed(s: &State, error: &ApiError, width: f32) -> El {
    let what = Trouble::of(error);
    let [next, renewed] = [
        /* tr */ "More of Home didn't load",
        /* tr */ "This page didn't update",
    ];
    let title = match error {
        ApiError::SignInRequired if s.library() == Page::History => "Sign in to see your history",
        _ if s.home.appending && !error.refused() => next,
        ApiError::Parse(_) => renewed,
        _ => what.title,
    };
    let act = quiet::way(s, &what, retry);
    let part = quiet::part(s, &what, title, act, width).key("home-part-failed");
    motion::answers(part, s.wheel.reduced.get())
}

/// How many tiles stand in a row, and how wide each is.
fn tiles(s: &State, width: f32) -> (usize, f32) {
    let columns = ((width / 175.) as usize).max(1);
    let cell = (width - 8. * (columns - 1) as f32) / columns as f32;
    let cell = if s.fit_shelves() { cell } else { cell.floor() };
    (columns, cell)
}

/// The genres, under the names they share.
fn mood_places(s: &State, width: f32) -> El {
    let look = &s.look;
    let (columns, cell) = tiles(s, width);
    // On the ground of the tiles, so that the page keeps its light.
    let tile = || {
        let tile = parts::list::bar(look, cell, 46.).radius(8.);
        tile.fill(s.theme.panel)
    };
    let line = || row().gap(8.).children((0..columns).map(|_| tile()));
    let part = |rows: usize| {
        let name = row().h(24.).mb(4.).center_y();
        col()
            .gap(8.)
            .child(name.child(parts::list::bar(look, 128., 14.)))
            .children((0..rows).map(|_| line()))
    };
    crate::browse::waited(
        s,
        col()
            .w(width)
            .gap(28.)
            .a11y_hidden()
            .child(part(3))
            .child(part(6)),
    )
}

fn moods(s: &State, width: f32) -> El {
    let (columns, cell) = tiles(s, width);
    let mut grid = col().w(width).gap(8.);
    for (i, group) in s.home.moods.iter().enumerate() {
        let name = plain(&group.title);
        grid = grid.child(
            section(&s.theme, &name)
                .mt(if i == 0 { 0. } else { 20. })
                .mb(4.)
                .help_when_truncated(name.as_ref()),
        );
        for (j, chunk) in group.moods.chunks(columns).enumerate() {
            let mut line = row().gap(8.);
            for (k, mood) in chunk.iter().enumerate() {
                let index = j * columns + k;
                let generation = s.home.generation;
                let key = format!("mood-{i}-{index}");
                let what = mood.params.clone();
                let name = plain(&mood.title);
                // The fill responds like a row, independently of the tile's spring.
                let mut tile = target(&s.theme, &key, &name)
                    .size(cell, 46.)
                    .radius(8.)
                    .fill(s.theme.panel)
                    .press_group();
                let mut face = row()
                    .w_full()
                    .h_full()
                    .radius(8.)
                    .px(12.)
                    .center_y()
                    .group_press()
                    .press_fill(s.theme.pressed())
                    .child(
                        say(&name, Type::RowTitle, s.look.ink)
                            .min_w(0.)
                            .shrink()
                            .help_when_truncated(name.as_ref()),
                    );
                if !s.theme.hover_held {
                    tile = motion::row(tile.hover_group_pointer());
                    face = face.group_fill(s.theme.hover);
                }
                let tile = tile.child(motion::row(face)).on_aimed_press(
                    move |_| what.clone(),
                    move |s: &mut State, _| {
                        if origin(s, generation).is_some()
                            && let Some(mood) = s.home.moods.get(i).and_then(|g| g.moods.get(index))
                        {
                            explore(s, Tab::Mood(mood.clone()));
                        }
                    },
                );
                line = line.child(motion::press(tile, 0.98));
            }
            grid = grid.child(line);
        }
    }
    grid
}

pub(crate) fn history_song(s: &State, generation: u64, i: usize) -> Option<(Arc<Source>, &Track)> {
    Some((origin(s, generation)?, s.home.history.tracks.get(i)?))
}

pub(crate) fn activate_history(s: &mut State, generation: u64, i: usize, action: Action) {
    let Some((source, track)) = history_song(s, generation, i) else {
        return;
    };
    if matches!(action, Action::Menu) {
        s.open_track_menu(track.clone(), source);
    } else if matches!(action, Action::Cover) && rows::current(s, track) {
        s.send(featherplay_controller::controller::Action::Toggle);
    } else if s.following() {
        crate::rooms::blocked_pick(s);
    } else {
        s.edit_queue(
            QueueAction::PlayFrom {
                tracks: s.home.history.tracks.clone(),
                start: i,
                radio: false,
                from: PlayingFrom::on_page(s.tr("History"), Place::History),
            },
            source,
        );
    }
}

fn history(s: &State, width: f32) -> El {
    let generation = s.home.generation;
    col()
        .key("history-songs")
        .w(width + 2. * space::ROW_REACH)
        .ml(-space::ROW_REACH)
        .growth(GrowthSpec::default())
        .virtual_rows(
            s.home.history.tracks.len() + usize::from(has_more(s)),
            56.,
            move |_: &State, i| format!("day-{generation}-{i}").into(),
            move |s: &State, i| history_row(s, width, i, generation),
        )
        .virtual_rows_version(generation)
        .virtual_overscan(0.75, 0.3)
}

fn history_row(s: &State, width: f32, i: usize, generation: u64) -> El {
    let history = &s.home.history;
    let Some(track) = history.tracks.get(i) else {
        return more(s, width).ml(space::ROW_REACH);
    };
    let mut block = col().w_full();
    if let Some(day) = history.headings.get(&i) {
        block = block.child(
            row()
                .h(56.)
                .px(space::ROW_REACH)
                .center_y()
                .child(section(&s.theme, &plain(day))),
        );
    }
    block.child(rows::Song::History(generation, i).view(s, track, width))
}

/// A label with no explicit live setting inherits the status's announcement.
#[cfg(all(test, feature = "probe"))]
#[test]
fn each_status_announces_its_name_once() {
    use crate::ui::parts::float;
    use rune::{Env, Runtime, rune_a11y::Live, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let mut state = crate::probe::start("still-home", true).unwrap();
    quiet::preview(&mut state, "more-waiting").unwrap();
    let view = |s: &State, _: &mut rune::Cx<State>| {
        let error = ApiError::Network("offline".into());
        let report = ("Report title", "Report detail");
        col()
            .w(800.)
            .child(more(s, 800.))
            .child(more_failed(s, &error, 800.))
            .child(float::notice(&s.look, "notice", "Link copied", None))
            .child(float::report(&s.look, "report", 800., report, None, row()))
    };
    let mut rt = Runtime::new(state, view, (800., 500.), Env::new(true, 1.));
    rt.frame(1. / 60.);
    let nodes = rt.accessibility_tree().nodes;
    for name in [
        "Loading more of Home",
        "More of Home didn't load",
        "Link copied",
        "Report title",
    ] {
        let status = nodes.iter().find(|(_, n)| n.label() == Some(name)).unwrap();
        assert_eq!(status.1.live(), Some(Live::Polite), "{name}");
        let text = nodes.iter().find(|(_, n)| n.value() == Some(name)).unwrap();
        assert_eq!(text.1.live(), Some(Live::Off), "{name}");
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_late_pick_does_not_move_shortcuts() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for width in [480., 1100., 2560.] {
        let mut s = crate::probe::start("home-returning", true).unwrap();
        let feed = std::mem::take(&mut s.home.feed);
        s.home.fetched = None;
        s.home.task = Some(s.transport.runtime.spawn(std::future::pending()));
        let mut rt = crate::probe::reduced(s, (width, 800.));
        let before = rt.presented("home-shortcuts").unwrap().0;
        rt.update(|s, _| {
            s.home.invalidate();
            s.home.accept(super::Reply::Feed(feed));
        });
        rt.frame(0.);
        assert_eq!(rt.presented("home-shortcuts").unwrap().0, before, "{width}");
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn local_episodes_stay_while_the_first_load_fails_above_them() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("listening-home", true).unwrap();
    s.settings.shortcuts = false;
    s.home.invalidate();
    s.home.replace(Default::default());
    s.home.fetched = None;
    s.home.task = Some(s.transport.runtime.spawn(std::future::pending()));
    let mut rt = crate::probe::reduced(s, (1100., 1200.));
    for _ in 0..30 {
        rt.frame(1. / 60.);
    }
    let key = format!("home-card-{}-0", shelves::LISTENING);
    let [_, y, _, h] = rt.presented(&key).unwrap().0;
    let (loading, opacity) = rt
        .presented("loading-note")
        .expect("first Home response pending");
    assert!(loading[1] >= y + h && opacity > 0.);
    rt.update(|s, _| {
        s.home.invalidate();
        s.home.error = Some(ApiError::Network("offline".into()));
    });
    rt.frame(0.25);
    assert_eq!(rt.presented(&key).unwrap().0[1], y);
    assert!(rt.presented("loading-note").is_none());
    let [_, retry, _, high] = rt.presented("home-retry").unwrap().0;
    assert!(retry + high <= y);
    // Said once, with the shortcuts too, and while it is tried again.
    for shortcuts in [false, true] {
        rt.update(move |s, _| s.settings.shortcuts = shortcuts);
        for tried in [false, true] {
            rt.update(move |s, _| {
                s.home.invalidate();
                let lost = Some(ApiError::Network("offline".into()));
                s.home.error = lost.clone().filter(|_| !tried);
                s.home.tried = lost.filter(|_| tried);
                if tried {
                    let never = std::future::pending();
                    s.home.task = Some(s.transport.runtime.spawn(never));
                }
            });
            rt.frame(0.25);
            let says = |words| quiet::tests::says(&rt, words);
            assert_eq!(says("Can't reach the music service"), 1);
            assert_eq!(says("No recommendations right now"), 0);
        }
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_failed_refresh_does_not_move_the_shelves() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = quiet::tests::window("home", |_| {});
    // The rows above the shelves can come after them.
    crate::browse::tests::wait_for(&mut rt, "shelves", |rt| {
        crate::home::settled(&rt.state) && rt.presented("home-shelves").is_some()
    });
    rt.settle_all();
    let y = rt.presented("home-shelves").unwrap().0[1];
    rt.update(|s, _| s.home.error = Some(ApiError::Network("offline".into())));
    rt.frame(0.);
    assert_eq!(rt.presented("home-shelves").unwrap().0[1], y);
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn only_history_waits_for_songs() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut rt = quiet::tests::window("explore", |s| {
        s.home.invalidate();
        s.home.releases.clear();
        s.home.releases_fetched = None;
        s.home.task = Some(s.transport.runtime.spawn(std::future::pending()));
    });
    for _ in 0..30 {
        rt.frame(1. / 60.);
    }
    assert!(rt.presented("loading-rows").is_none());
    assert_eq!(rt.presented("loading-note").unwrap().1, 1.);

    // The country and first shelf kind aren't known on the initial visit.
    let mut s = crate::probe::start("explore", true).unwrap();
    crate::home::page_sample(&mut s, "charts", "waits");
    let mut rt = crate::probe::reduced(s, (2560., 1080.));
    for _ in 0..30 {
        rt.frame(1. / 60.);
    }
    let ([_, _, _, h], opacity) = rt.presented("loading-note").unwrap();
    assert!(h <= 56. && opacity > 0., "Charts waiting line is {h} high");
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_known_empty_history_does_not_wait_again() {
    let mut s = crate::probe::start("history", true).unwrap();
    s.home.invalidate();
    s.home.accept(super::Reply::History(Vec::new().into()));
    s.home.task = Some(s.transport.runtime.spawn(std::future::pending()));
    assert!(!s.home.waiting());
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn history_reserves_rows_only_after_a_wait_and_drops_them_on_arrival() {
    use rune::{Env, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("history", true).unwrap();
    s.home.invalidate();
    s.home.history = Default::default();
    s.home.history_read = false;
    s.home.task = Some(s.transport.runtime.spawn(std::future::pending()));
    let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), Env::new(true, 1.));
    let key = "loading-rows";
    for frame in 0..30 {
        rt.frame(1. / 60.);
        if frame < 8 {
            assert!(rt.presented(key).is_none_or(|(_, ink)| ink == 0.));
        }
    }
    assert_eq!(rt.presented(key).unwrap().1, 1.);
    rt.update(|s, _| {
        s.home.invalidate();
        s.home.history = s
            .transport
            .catalog
            .fixtures()
            .unwrap()
            .history()
            .unwrap()
            .into();
    });
    rt.frame(1. / 60.);
    assert!(rt.presented(key).is_none());
    assert!(rt.presented("history-songs").is_some());
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn history_keeps_controls_with_the_song_on_a_wide_screen() {
    use rune::tooling::HeadlessScopeGuard;
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-history", true).unwrap();
    let mut rt = crate::browse::tests::still(s, (1700., 760.));
    let key = "history-play-0";
    crate::browse::tests::wait_for(&mut rt, key, |rt| rt.find(key).is_some());
    let [left, _, width, _] = rt.presented(key).unwrap().0;
    rt.set_viewport((2560., 760.), 1.);
    rt.frame(0.25);
    let [x, _, w, _] = rt.presented(key).unwrap().0;
    assert_eq!(w, width, "the song and its buttons moved apart");
    assert_eq!(left + space::ROW_REACH, 272.);
    assert_eq!(x, left, "the list left the page edge");
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn genres_and_history_come_where_their_places_stood() {
    use crate::browse::tests::{half_a_second, sized, still, wait_for};
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for width in [480., 1100., 2560.] {
        let s = crate::probe::start("still-explore", true).unwrap();
        let mut rt = still(s, (width, 1000.));
        rt.click("tab-moods");
        let key = "mood-0-0";
        wait_for(&mut rt, key, |rt| rt.find(key).is_some());
        half_a_second(&mut rt);
        let tile = rt.presented(key).unwrap().0;
        let mut kept = None;
        rt.update(|s, _| super::preview_wait(s, &mut kept));
        half_a_second(&mut rt);
        assert_eq!(rt.presented("loading-rows").unwrap().1, 1.);
        assert_eq!(sized(&rt, tile[2], 46.)[0], tile, "{width}");

        let s = crate::probe::start("still-history", true).unwrap();
        let mut rt = still(s, (width, 1000.));
        let key = "history-play-0";
        wait_for(&mut rt, key, |rt| rt.find(key).is_some());
        half_a_second(&mut rt);
        let song = rt.presented(key).unwrap().0;
        let mut kept = None;
        rt.update(|s, _| super::preview_wait(s, &mut kept));
        half_a_second(&mut rt);
        let time = sized(&rt, 32., 10.)[0];
        let (song, time) = (song[1] + song[3] * 0.5, time[1] + 5.);
        assert!((song - time).abs() <= 1., "{width}: {song} {time}");
    }
}
