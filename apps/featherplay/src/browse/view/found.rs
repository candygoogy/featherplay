use super::{
    SearchFilter, State,
    collection::{Layout, pill},
    data::{MoreVideosNotice, VideoPart, Videos},
    menus, rows,
};
use crate::ui::{
    Icon, motion,
    parts::{self, Can, Glyph, Inks, Say, button, choice, list, slots::Slots, tabs},
    section, target,
    tokens::{Type, height, space},
};
use featherplay_ytm::HomeItem;
use rune::{El, LiveRegion, Tx, col, el, row};

const FILTERS: [(SearchFilter, &str, &str); 8] = [
    (SearchFilter::All, "All", "search-all"),
    (SearchFilter::Songs, "Songs", "search-songs"),
    (SearchFilter::Albums, "Albums", "search-albums"),
    (SearchFilter::Artists, "Artists", "search-artists"),
    (SearchFilter::Videos, "Videos", "search-videos"),
    (SearchFilter::Playlists, "Playlists", "search-playlists"),
    (SearchFilter::Podcasts, "Podcasts", "search-podcasts"),
    (
        SearchFilter::Episodes,
        /* tr */ "Episodes",
        "search-episodes",
    ),
];
fn slot(filter: SearchFilter) -> Option<usize> {
    FILTERS.iter().position(|f| f.0 == filter)
}
pub(in crate::browse) fn search_side(from: SearchFilter, to: SearchFilter) -> f32 {
    if slot(from) < slot(to) { 1. } else { -1. }
}

pub(super) fn tabs(s: &State, width: f32, filter: SearchFilter) -> El {
    let words = FILTERS.map(|(_, word, _)| s.tr(word));
    let still = s.wheel.reduced.get();
    let group = choice::filters(row().label(s.tr("Search results")));
    let widths = words
        .iter()
        .map(|name| crate::ui::figures::wide(name, Type::RowTitle) + 24.);
    let items = words.iter().enumerate().map(|(i, name)| {
        let (kind, _, key) = FILTERS[i];
        let item = crate::ui::parts::target(&s.look, Say::new(key, name), false)
            .on_press(move |s: &mut State| super::super::select_filter(s, kind));
        tabs::filter(&s.look, item, name, filter == kind, still)
    });
    Slots::new(widths, height::TAB, 4., width).row(group, "search-kinds", None, None, still, items)
}

const RETRY: &str = "videos-more-retry";

/// When the retry leaves, follow it into the new rows only if focus stayed there.
pub(super) fn focus(s: &State, tx: &mut Tx) {
    if tx.focused() != Some(RETRY) || super::super::search_filter(s) != Some(SearchFilter::Videos) {
        return;
    }
    let b = &s.browse;
    let Some(videos) = &b.content.videos else {
        return;
    };
    if videos.youtube != VideoPart::Ready {
        return;
    }
    let group = usize::from(videos.has_music());
    if b.content.groups.len() > group {
        tx.scroll_into_view(format!("{}-{group}-0", b.generation));
        tx.focus_when_shown(format!("browse-row-{group}-0"), tx.focus_visible());
    } else {
        tx.focus_when_shown("search-videos", tx.focus_visible());
    }
}

/// Only the contents below the YouTube heading change on a late answer.
pub(super) fn videos(s: &State, mut page: El, width: f32, videos: &Videos) -> El {
    let b = &s.browse;
    let groups = &b.content.groups;
    let list = |i: usize| {
        let span = width + 2. * space::ROW_REACH;
        rows::list(s, i, groups[i].rows.len(), true, span)
            .w(span)
            .mx(-space::ROW_REACH)
    };
    let coming = &b.shelf.coming;
    let music = videos.has_music();
    if music {
        page = page.child(coming.body(coming.cards(0, list(0))));
    }
    let i = usize::from(music);
    let reduced = s.wheel.reduced.get();
    let (heading, body) = if let Some(group) = groups.get(i) {
        (group.name, motion::answers(list(i), reduced))
    } else if let Some((heading, notice)) = videos.youtube_notice() {
        (heading, status(s, notice, music))
    } else {
        return page;
    };
    let more = col()
        .key("videos-more")
        .w_full()
        .mt(if music { 20. } else { 0. })
        .child(section(&s.theme, &s.tr(heading)).key("videos-heading"))
        .child(body);
    let more = if videos.youtube == VideoPart::Loading {
        motion::waiting(more)
    } else {
        motion::answers(more, reduced)
    };
    page.child(coming.body(coming.cards(0, more)))
}

fn status(s: &State, notice: MoreVideosNotice, music: bool) -> El {
    let look = &s.look;
    let line = row()
        .w_full()
        .min_h(height::SONG)
        .center_y()
        .gap(space::PAGE_GAP);
    let MoreVideosNotice::Failed { trying } = notice else {
        return line
            .key("videos-loading")
            .child(parts::say(&s.tr("Loading…"), Type::SecondLine, look.ink2).role("status"));
    };
    let message = if music {
        s.tr("Couldn't load more videos.")
    } else {
        s.tr("Couldn't load videos.")
    };
    let label = if trying {
        s.tr("Trying…")
    } else {
        s.tr("Try again")
    };
    let say = Say::new(RETRY, &label).can(if trying { Can::Busy } else { Can::Yes });
    let again = button::words(Inks::plain(look), look, say, false)
        .min_w(crate::ui::figures::wide(&label, Type::Button));
    let again = if trying {
        again
    } else {
        again.on_press(super::super::retry_more_videos)
    };
    let line = line
        .key("videos-more-status")
        .child(
            parts::say(&message, Type::SecondLine, look.ink2)
                .wrap()
                .shrink()
                .min_w(0.)
                .role("status")
                .label(&message)
                .live_region(LiveRegion::Polite),
        )
        .child(again);
    motion::answers(line, s.wheel.reduced.get())
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn late_video_search_rows_arrive_without_moving_music_or_its_focus() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for reduced in [false, true] {
        let mut s = crate::probe::start("video-search", true).unwrap();
        crate::browse::preview(&mut s, "videos-wait").unwrap();
        let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), rune::Env::new(true, 1.));
        rt.set_system_reduced_motion(reduced);
        rt.frame(0.);
        let row = "browse-row-0-1";
        rt.update(|_, tx| tx.focus(row, true));
        for _ in 0..60 {
            rt.frame(1. / 60.);
        }
        let music = rt.presented(row).unwrap();
        let heading = rt.presented("videos-heading").unwrap();
        assert!(rt.find("videos-loading").is_some());
        rt.state
            .post()
            .send(|s| crate::browse::preview(s, "videos-ready").unwrap());
        let mut faded = false;
        for _ in 0..40 {
            rt.frame(1. / 60.);
            assert_eq!(rt.presented_focus_key(), Some(row));
            assert_eq!(rt.presented(row), Some(music));
            assert_eq!(rt.presented("videos-heading"), Some(heading));
            let ink = rt.presented("browse-row-1-0").unwrap().1;
            faded |= ink > 0. && ink < 1.;
        }
        assert_eq!(faded, !reduced);
        assert_eq!(rt.presented("browse-row-1-0").unwrap().1, 1.);
        assert!(rt.find("videos-loading").is_none());
    }
}

// Filtering the groups does not move the pressed tab or change the top
// result. Only the original unfiltered answer may supply that result.
pub(super) fn top(b: &crate::browse::Browse) -> Option<&HomeItem> {
    b.content.top.as_ref().or_else(|| {
        b.search_tabs
            .iter()
            .find(|(kind, _)| *kind == SearchFilter::All)?
            .1
            .top
            .as_ref()
    })
}

pub(super) fn head(s: &State, layout: Layout) -> El {
    let b = &s.browse;
    let Some(top) = self::top(b) else {
        return el();
    };
    let (name, by) = crate::home::captions(top);
    let generation = b.generation;
    let act = move |s: &mut State, action: super::Action| {
        let b = &s.browse;
        if b.generation != generation {
            return;
        }
        let (Some(item), Some(source)) = (self::top(b).cloned(), b.source.clone()) else {
            return;
        };
        if !s.transport.catalog.accepts_write(&source) {
            return;
        }
        if matches!(action, super::Action::Menu) {
            menus::open_card(s, item, source);
        } else if matches!(action, super::Action::Cover) {
            crate::quick::play_item(s, &item);
        } else {
            s.open_item(item);
        }
    };
    let menu = move |s: &mut State| act(s, super::Action::Menu);
    let side = layout.side;
    let (image, side) = match top {
        HomeItem::Artist(a) => super::collection::portrait(s, a.thumbnail.as_deref(), side),
        HomeItem::Album(a) if a.thumbnail.as_deref().is_none_or(str::is_empty) => {
            let side = side.min(220.);
            (s.image(None, side), side)
        }
        _ => (crate::home::artwork(s, top, side, Some(12.)), side),
    };
    let cover = target(&s.theme, "search-open", &name)
        .size(side, side)
        .radius(if matches!(top, HomeItem::Artist(_)) {
            side / 2.
        } else {
            12.
        })
        .child(image)
        .on_secondary_press(menus::opener::secondary(menu))
        .on_press(move |s: &mut State| act(s, super::Action::Play));
    let cover = crate::carry::cover(
        cover,
        top,
        move |s| {
            let b = &s.browse;
            (b.generation == generation).then_some(())?;
            Some((b.writes(&s.transport.catalog)?, self::top(b)?))
        },
        menu,
    );
    let cover = crate::browse::watch_card(s, cover, top);
    // As in the rows, a name that is one artist's opens their page.
    let artists = match top {
        HomeItem::Track(track) => track.artists.as_slice(),
        HomeItem::Album(album) => album.artists.as_slice(),
        _ => &[],
    };
    let maker = match artists {
        [one] => one.id.as_ref().filter(|id| !id.0.is_empty()),
        _ => None,
    };
    let heading = if matches!(b.search, Some((_, SearchFilter::All))) {
        s.tr("Top result")
    } else {
        s.tr("Top result overall")
    };
    let info = layout.info_by(s, &heading, &name, &by, maker, |title| {
        // The picture already takes a Tab stop for this result.
        title
            .key("search-name")
            .self_start()
            .max_w(layout.text_width())
            .focusable(false)
            .hit()
            .hover_group_pointer()
            .radius(8.)
            .hover_fill(s.theme.hover)
            .on_secondary_press(menus::opener::secondary(menu))
            .on_press(move |s: &mut State| act(s, super::Action::Play))
    });
    let mut actions = row().center_y().gap(8.).flex_wrap();
    if !s.following() {
        actions = actions.child(
            pill(&s.theme, "search-play", &s.tr("Play"), Icon::Play, true)
                .on_press(move |s: &mut State| act(s, super::Action::Cover)),
        );
    }
    let more = list::tool(
        &s.look,
        Say::new("search-more", &s.tr("More")),
        Glyph::More,
        None,
        false,
    )
    .fill(s.theme.selected())
    .on_press(menus::opener::button(menu));
    layout.head(
        el().size(side, side).child(cover),
        info,
        actions.child(more),
    )
}
