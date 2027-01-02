use super::{
    SearchFilter, State,
    collection::{Layout, pill, tool},
    data::{VideoPart, VideoSource, Videos},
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

pub(super) fn spelling(s: &State, width: f32) -> Option<El> {
    use crate::search::query::{Query, classify};
    use featherplay_core::{text::plain, tr};
    let b = &s.browse;
    let (typed, filter) = b.search.as_ref()?;
    let query = b.content.spelling.as_deref()?;
    if b.task.is_some() || b.error.is_some() || query == typed || classify(query) != Query::Music {
        return None;
    }
    let words = format!("\u{2068}{}\u{2069}", plain(query));
    let label = tr!("Did you mean {}?", words);
    let at = label.find(&words)?;
    let line = parts::say(&label, Type::Text, s.look.ink2)
        .spans(vec![
            rune::Span::new(at, at + words.len())
                .bold()
                .color(s.look.ink),
        ])
        .group_color(s.look.ink)
        .min_w(0.)
        .shrink()
        .help_when_truncated(&label);
    let generation = b.generation;
    let filter = *filter;
    let key = format!("search-spelling-{generation}");
    let target = parts::target(&s.look, Say::new(&key, &label), false)
        .self_start()
        .max_w(width)
        .h(height::TAB)
        .mt(10.)
        .radius(4.)
        .live_region(LiveRegion::Polite)
        .child(line)
        .on_press(move |s: &mut State, tx: &mut Tx| {
            if s.browse.generation == generation
                && let Some(query) = s.browse.content.spelling.clone()
            {
                crate::search::submit_query(s, query, filter);
                if let Some(i) = slot(filter) {
                    tx.focus_when_shown(FILTERS[i].2, tx.focus_visible());
                }
            }
        });
    Some(motion::answers(
        parts::felt(target, 0.98),
        s.wheel.reduced.get(),
    ))
}

pub(super) fn tabs(s: &State, width: f32, filter: SearchFilter) -> El {
    let words = FILTERS.map(|(_, word, _)| s.tr(word));
    let still = s.wheel.reduced.get();
    // The first arrow after a click arrives with the pointer's hidden outline.
    let group = choice::filters(row().label(s.tr("Search results"))).on_focus_group_move(
        |_: &mut State, item, tx| {
            if let Some(key) = item.key {
                tx.focus(key, true);
            }
        },
    );
    let widths = words
        .iter()
        .map(|name| crate::ui::figures::wide(name, Type::RowTitle) + 18.);
    let items = words.iter().enumerate().map(|(i, name)| {
        let (kind, _, key) = FILTERS[i];
        let item = crate::ui::parts::target(&s.look, Say::new(key, name), false).on_press(
            move |s: &mut State, tx: &mut Tx| {
                super::super::select_filter(s, kind);
                // Each filter opens a new scroll view, including the row of filters.
                tx.focus(key, tx.focus_visible());
            },
        );
        tabs::filter(&s.look, item, name, filter == kind, still)
    });
    Slots::new(widths, height::TAB, 4., width)
        .keep_last_pair(4., width)
        .row(group, "search-kinds", None, None, still, items)
}

const RETRY_MUSIC: &str = "videos-music-retry";
const RETRY_YOUTUBE: &str = "videos-more-retry";

/// When the retry leaves, follow it into the new rows only if focus stayed there.
pub(super) fn focus(s: &State, tx: &mut Tx) {
    let b = &s.browse;
    let Some(videos) = &b.content.videos else {
        return;
    };
    let group = match tx.focused() {
        Some(RETRY_MUSIC) if videos.music.ready() => 0,
        Some(RETRY_YOUTUBE) if videos.youtube.ready() => usize::from(videos.has_music()),
        _ => return,
    };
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
    } else if !videos.music.ready() {
        page = page.child(status(s, videos, VideoSource::Music));
    }
    let i = usize::from(music);
    let reduced = s.wheel.reduced.get();
    let body = if i < groups.len() {
        // Its rows are made later and would take the fade on from the list itself.
        motion::answers(col().w_full().child(list(i)), reduced)
    } else if !videos.youtube.ready() {
        status(s, videos, VideoSource::YouTube)
    } else {
        return page;
    };
    let above = music || !videos.music.ready();
    let more = col()
        .key("videos-more")
        .w_full()
        .mt(if above { 20. } else { 0. })
        .child(section(&s.theme, &s.tr(videos.youtube_heading())).key("videos-heading"))
        .child(body);
    let more = if matches!(videos.youtube, VideoPart::Loading) {
        motion::waiting(more)
    } else {
        motion::answers(more, reduced)
    };
    page.child(coming.body(coming.cards(0, more)))
}

fn status(s: &State, videos: &Videos, part: VideoSource) -> El {
    let look = &s.look;
    let line = row()
        .w_full()
        .min_h(height::SONG)
        .center_y()
        .gap(space::PAGE_GAP);
    let (state, key) = match part {
        VideoSource::Music => (&videos.music, RETRY_MUSIC),
        VideoSource::YouTube => (&videos.youtube, RETRY_YOUTUBE),
    };
    if matches!(state, VideoPart::Loading) {
        return col()
            .w_full()
            .key("videos-loading")
            .role("status")
            .label(s.tr("Loading…"))
            .child(list::video_places(look, 0.));
    }
    let message = match part {
        VideoSource::Music => s.tr("Couldn't load videos from YouTube Music."),
        VideoSource::YouTube if videos.has_music() => s.tr("Couldn't load more videos."),
        VideoSource::YouTube => s.tr("Couldn't load videos."),
    };
    let trying = matches!(state, VideoPart::Retrying);
    let label = if trying {
        s.tr("Trying…")
    } else {
        s.tr("Try again")
    };
    let say = Say::new(key, &label).can(if trying { Can::Busy } else { Can::Yes });
    let again = button::words(Inks::plain(look), look, say, false)
        .min_w(crate::ui::figures::wide(&label, Type::Button));
    let again = if trying {
        again
    } else {
        again.on_press(move |s: &mut State| super::super::retry_videos(s, part))
    };
    let line = line
        .key(match part {
            VideoSource::Music => "videos-music-status",
            VideoSource::YouTube => "videos-more-status",
        })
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

/// Whether the answer that is awaited begins with a top result. Nearly every
/// search over all kinds has one, a pasted link never does.
pub(super) fn awaits_top(s: &State) -> bool {
    let b = &s.browse;
    let Some((query, SearchFilter::All)) = &b.search else {
        return false;
    };
    s.library() == crate::Page::Search
        && b.loading()
        && b.tried.is_none()
        && super::empty_groups(s)
        && top(b).is_none()
        && super::link::parse(query).is_none()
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
    let credit = match (top, artists) {
        (HomeItem::Album(album), [one]) => (one.name.as_str(), album.year.as_deref()),
        _ => (by.as_str(), None),
    };
    let info = layout.info_by(s, &heading, &name, credit, maker, |title| {
        // The picture already takes a Tab stop for this result.
        // This name alone can run to two lines. Have the text layout
        // underline each line, including a short last one.
        let line = rune::TextDecoration::underline(0..name.len())
            .color(s.theme.text)
            .thickness(1.)
            .offset(2.);
        let underline = title
            .clone()
            .absolute(0., 0.)
            .w_full()
            .a11y_hidden()
            .inert()
            .color(rune::Color::TRANSPARENT)
            .text_decoration(line)
            .group_opacity(0., 1.);
        let name = col()
            .key("search-name")
            .self_start()
            .max_w(layout.text_width())
            .focusable(false)
            .hit()
            .hover_group_pointer()
            .child(title)
            .child(underline);
        motion::touch(name, s.wheel.reduced.get())
            .press_color(s.theme.text.alpha(0.68))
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
    let more = tool(s, "search-more", &s.tr("More"), Glyph::More, 40.)
        .on_press(menus::opener::button("search-more", menu));
    layout.head(
        el().size(side, side).child(cover),
        info,
        actions.child(more),
    )
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn search_filters_keep_the_last_pair_together() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("search", true).unwrap();
    let mut rt = crate::browse::tests::still(s, (1200., 760.));
    for width in [1280., 1200., 1100., 1060., 480.] {
        rt.set_viewport((width, 760.), 1.);
        rt.frame(0.);
        let y = |key| rt.presented(key).unwrap().0[1];
        assert_eq!(y("search-podcasts"), y("search-episodes"), "{width}");
        // The letters of Linux are wider.
        if width == 1280. || width >= 1100. && cfg!(windows) {
            assert_eq!(y("search-all"), y("search-episodes"), "{width}");
        }
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn shelf_ends_leave_focus_on_the_other_arrow() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("search", true).unwrap();
    let mut rt = crate::browse::tests::still(s, (1100., 960.));
    let key = format!("shelf-{}-1", rt.state.browse.generation);
    let (left, right) = (format!("{key}--1"), format!("{key}-1"));
    for (from, to) in [(&right, &left), (&left, &right)] {
        rt.update(|_, tx| tx.focus(from.clone(), true));
        rt.frame(0.);
        crate::browse::tests::type_key(&mut rt, rune::Key::Enter, rune::Mods::NONE);
        rt.frame(0.25);
        rt.frame(0.25);
        assert_eq!(rt.presented_focus_key(), Some(to.as_str()));
        assert!(
            !rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some(from.as_str()) && e.focusable)
        );
    }
}
