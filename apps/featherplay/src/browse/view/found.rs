use super::{
    SearchFilter, State,
    collection::{Layout, pill},
    menus,
};
use crate::ui::{
    Icon,
    parts::{Glyph, Say, choice, list, slots::Slots, tabs},
    target,
    tokens::{Type, height},
};
use featherplay_ytm::HomeItem;
use rune::{El, el, row};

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
    if filter == SearchFilter::AllVideos {
        let label = s.tr("Videos from all of YouTube");
        return row()
            .w_full()
            .h(36.)
            .gap(8.)
            .center_y()
            .role("heading")
            .label(&label)
            .child(Glyph::Globe.el(18., s.look.ink2))
            .child(
                crate::ui::parts::say(&label, crate::ui::tokens::Type::Label, s.look.ink2)
                    .grow(1.)
                    .min_w(0.),
            );
    }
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

// Filtering the groups does not move the pressed tab or change the top
// result. Only the original unfiltered answer may supply that result.
pub(super) fn top(b: &crate::browse::Browse) -> Option<&HomeItem> {
    if matches!(b.search, Some((_, SearchFilter::AllVideos))) {
        return None;
    }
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
