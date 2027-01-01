use featherplay_controller::controller::Action as PlayerAction;
use featherplay_controller::link::{self, Link};
use featherplay_core::text::plain;
use featherplay_core::{tr, trn};
use featherplay_ytm::HomeItem;
use rune::{Color, Cursor, Cx, El, Key, KeyEvent, Tx, col, el, row};

use super::data::Toggle;
use super::{
    Action, ApiError, Detail, Open, Page, Pick, PlaylistSort, SearchFilter, SortDirection, Source,
    State, Tab, data, enter, liked, open, play_all, playlist, refresh, rows,
};
use crate::home::{self, Trouble};
use crate::menus;
use crate::ui::parts::quiet::quiet;
use crate::ui::parts::{self, Glyph, Say};
use crate::ui::tokens::{Type, height, space};
use crate::ui::{Icon, body, button, icon_button, motion, muted, scroll, section, size};

mod artist;
mod collection;
mod episode;
mod found;
pub(super) use collection::portrait;
pub(super) use found::search_side;
mod coming;
mod covers;
mod letters;
mod library;
mod picks;
mod removal;
mod sort;
pub(crate) use collection::Layout;
pub(super) use covers::CardCover;
pub(crate) use covers::{Covers, of_songs, sleeve};
#[cfg(feature = "probe")]
pub(crate) use library::preview_folders;
pub(crate) use library::{Room, Shelf, folders_changed, prepare_folder};
pub(super) use library::{frame, hold, in_sight, makes_room, sorts, stands};
pub(crate) use picks::{carried, key as pick_key};
pub(super) use picks::{carry_song, pick_song, song_picked};
#[cfg(feature = "probe")]
pub(crate) use removal::Book;
pub(super) use removal::{Offer, Removal, put_back};
pub(crate) use removal::{
    busy as library_busy, offered as offers_removal, remove, runs as removes, save, wait, waits,
};
pub(crate) use sort::close as close_sort;

/// What moves or runs out on the Library's page. Says whether to build again.
pub(super) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    episode::focus(s, tx);
    found::focus(s, tx);
    coming::poll(s, tx);
    covers::poll(s);
    library::poll_top(s, tx);
    picks::poll(s, tx) | removal::poll(s, tx) | letters::poll(s, tx)
}

/// The list that comes next starts at its first row, with the tools where they are.
pub(super) fn to_first(s: &State) {
    s.browse.shelf.to_first();
}

fn empty_groups(s: &State) -> bool {
    s.browse
        .content
        .groups
        .iter()
        .all(|g| g.rows.len() == 0 && g.more.is_none())
}

pub(crate) fn can_find(s: &State) -> bool {
    (s.library() == Page::Library && (s.signed_in || !empty_groups(s)))
        || (s.library() == Page::List && s.browse.content.list_id().is_some() && !empty_groups(s))
}

pub(crate) fn view(
    s: &State,
    cx: &mut Cx<State>,
    column: &mut crate::stage::Column,
    gutter: f32,
) -> El {
    let width = column.width;
    let b = &s.browse;
    let mut page = col().w_full().grow(1.).min_h(0.);
    if s.library() == Page::Library {
        return library::view(s, width, gutter);
    }
    let search = s.library() == Page::Search;
    // Its head and the choice stay where they are, whichever list comes in under them.
    let choice = liked::choice(s);
    let artist = s.library() == Page::List && matches!(b.detail, Some(Detail::Artist(_)));
    let mut layout = collection::Layout::new(width, cx.window_size().1);
    // Measure the cover first. Even with a shorter cover the songs and
    // their tools get the same reading width as History and artist pages.
    if collection_open(s) && !layout.stacked {
        let head = layout.side + layout.gap;
        layout.list = column.fit(head + size::SONG_COLUMN) - head;
    }
    // Keep the first shelf next to the same artwork as the panel opens.
    // If the cover has to move above the list, the page itself reflows.
    if artist || search {
        let beside = collection::Layout::new(column.beside, cx.window_size().1);
        if !beside.stacked {
            layout = collection::Layout {
                list: width - beside.side - beside.gap,
                ..beside
            };
        }
    }
    let awaited = search && found::awaits_top(s);
    let detail = collection_open(s) || artist || awaited || (search && found::top(b).is_some());
    let known = (b.content.title.is_empty() || b.shelf.coming.replacing())
        && super::playlist_id(s)
            .is_some_and(|id| s.home.known(super::bare_playlist_id(&id.0)).is_some());
    let corner = if search {
        12.
    } else {
        collection::Layout::cover_corner(layout.side, b.detail.as_ref())
    };
    let waiting = b.loading() && b.tried.is_none() && empty_groups(s);
    // A failed album or artist has no cover to reserve a column for.
    let detail = detail
        && (waiting
            || search
            || choice.is_some()
            || super::playlist_id(s).is_some()
            || !b.content.title.is_empty()
            || !b.content.groups.is_empty());
    // The kind and the name, before what can be done with them.
    let placeholder = |cover, actions| {
        let info = col()
            .pt(5.)
            .gap(12.)
            .child(parts::list::bar(&s.look, 44., 10.))
            .child(parts::list::bar(
                &s.look,
                (layout.text_width() * 0.8).min(216.),
                18.,
            ));
        let head = layout.head(cover, b.shelf.coming.place(0, info), actions);
        if layout.stacked {
            head.min_h(words_height(b.detail.as_ref()))
        } else {
            head
        }
    };
    let head = detail.then(|| {
        if waiting && choice.is_none() && (!search || awaited) && !known {
            let place = parts::list::bar(&s.look, layout.side, layout.side).radius(corner);
            let place = b.shelf.coming.place(0, place);
            let head = covers::header(s, layout.side, || (place, layout.side));
            if super::playlist_id(s).is_some() {
                placeholder(
                    head,
                    crate::playlists::toolbar(s, 36., rune::Color::TRANSPARENT),
                )
            } else {
                placeholder(head, el().h(36.))
            }
        } else if search {
            let head = found::head(s, layout);
            // It came with this answer, and not with that of another filter.
            if b.content.top.is_some() {
                b.shelf.coming.cards(0, head)
            } else {
                head
            }
        } else {
            let head = if artist {
                artist::header(s, layout)
            } else if b.content.notes.is_some() {
                episode::header(s, layout)
            } else {
                collection::header(s, layout)
            };
            // Its name can be known before the rest.
            let head = if waiting && layout.stacked && choice.is_none() {
                head.min_h(words_height(b.detail.as_ref()))
            } else {
                head
            };
            let head = if b.shelf.coming.headed() || choice.is_some() || known {
                head
            } else if b.card_cover.is_some() {
                // The cover has its own arrival. Fade only the new details.
                let mut head = head;
                for child in &mut head.children {
                    if child.key_ref() != Some("header-cover") {
                        *child = b.shelf.coming.cards(0, std::mem::replace(child, el()));
                    }
                }
                head
            } else {
                b.shelf.coming.cards(0, head)
            };
            if b.shelf.coming.replacing() && b.card_cover.is_none() && choice.is_none() && !known {
                let place = parts::list::bar(&s.look, layout.side, layout.side).radius(corner);
                let place = placeholder(b.shelf.coming.place(0, place), el().h(36.));
                col()
                    .w_full()
                    .child(place.absolute(0., 0.).inert())
                    .child(head)
            } else {
                head
            }
        }
    });
    let mut shelf_edges = |width, left| {
        if artist || search {
            column.shelves(s, width, left, gutter)
        } else {
            parts::list::ShelfEdges {
                left,
                right: gutter,
                ..Default::default()
            }
        }
    };
    let content = match head {
        Some(head) if !layout.stacked => {
            let ends = std::rc::Rc::new(std::cell::Cell::new((0., 0.)));
            let position = ends.clone();
            let aside = crate::ui::plain_scroll("browse-head")
                .chain_scroll_offset(move |pos| position.set((pos.offset[1], pos.max[1])))
                .on_wheel(move |s: &mut State, e, tx| {
                    let (at, limit) = ends.get();
                    if !e.mods.shift
                        && e.dy.abs() >= e.dx.abs()
                        && ((e.dy < 0. && at >= limit) || (e.dy > 0. && at <= 0.))
                    {
                        tx.forward_wheel_to(crate::scene::list(s));
                    }
                    false
                })
                .child(Shelf::header(head, b.visit, None));
            let list = layout.list;
            let edges = shelf_edges(list, layout.gap * 0.5);
            let songs = results(s, list, &edges, None, cx.window_size().1);
            let songs = b.shelf.follow(songs);
            layout.beside(s, aside, songs, (list + edges.extra, gutter))
        }
        head => {
            let edges = shelf_edges(width, gutter);
            let list = results(s, width, &edges, head, cx.window_size().1);
            if detail {
                // Keep the scroll view under the same row as in Layout::beside.
                // Reparenting it would take a scrolled list back to the top.
                row()
                    .w_full()
                    .grow(1.)
                    .min_h(0.)
                    .child(b.shelf.follow(list).h_full())
            } else {
                list
            }
        }
    };
    if search {
        page = page.children(found::spelling(s, width));
    }
    page = page.child(if search || choice.is_some() {
        content
    } else {
        b.shelf.coming.body(content)
    });
    if b.order.open == Some(Open::Sort) && can_find(s) {
        page = page.portal("home-popup", sort::menu(s));
    }
    page
}

pub(crate) fn collection_open(s: &State) -> bool {
    s.library() == Page::List
        && matches!(
            s.browse.detail,
            Some(
                Detail::Playlist(_)
                    | Detail::SavedShow(..)
                    | Detail::ArtistList(..)
                    | Detail::Album(_)
                    | Detail::Episode(..)
            )
        )
}

fn results(
    s: &State,
    width: f32,
    edges: &parts::list::ShelfEdges,
    head: Option<El>,
    height: f32,
) -> El {
    let b = &s.browse;
    // Only the stacked layout puts the header in this scroll view.
    let stacked = head.is_some();
    let groups = |page| groups(s, page, width, stacked, edges);
    let gutter = edges.right;
    let data = &b.content;
    let t = &s.theme;
    let collection = collection_open(s);
    // Let wheel gestures start in either gutter. Row highlights go
    // past the cover and text column on both sides.
    // Selected rows can scroll past the floating controls, including the last song.
    let underlap = if collection { 10. } else { 0. }
        + if collection && crate::playlists::has_picks(s) {
            64.
        } else {
            0.
        };
    let mut page = scroll(&format!("browse-{}", b.visit))
        .w(width + 2. * gutter + edges.extra)
        .ml(-gutter)
        .mr(-gutter - edges.extra)
        .pl(gutter)
        .pr(gutter + edges.extra)
        .pb(14. + underlap)
        .gap(if collection { 16. } else { space::PAGE_GAP });
    if s.library() == Page::Search {
        if let Some(head) = head {
            page = page.child(Shelf::header(head, b.visit, Some(space::PAGE_GAP)));
        }
        if let Some((query, filter)) = &b.search
            && !matches!(link::parse(query), Some(Link::Track(_)))
        {
            let tabs = found::tabs(s, width, *filter);
            // Room below them too, once the rows go by there.
            let tabs = col().w_full().pb(size::STUCK).child(tabs);
            let section = col()
                .w_full()
                .gap(space::PAGE_GAP - size::STUCK)
                .child(tabs.sticky_top(size::STUCK));
            let section = groups(section);
            let page = page.child(section.key("browse-results"));
            // A filter changes the scroll view. Keep the outgoing answer
            // visible while the next one starts its own arrival.
            return if s.wheel.reduced.get() {
                page
            } else {
                motion::answers(page, false).transition_motion(rune::Anim::INSTANT, motion::FAST)
            };
        }
    } else if s.library() == Page::List {
        if collection {
            page = page.gap(0.);
            if super::playlist_rows(s).is_some() {
                page = page.on_background_press(crate::playlists::clear_selection);
            }
            if let Some(head) = head {
                page = page.child(Shelf::header(head, b.visit, Some(16.)).mb(16.));
            }
            if let Some(notes) = &data.notes {
                return page.child(episode::body(s, notes));
            }
            let waiting = b.loading() && b.tried.is_none() && empty_groups(s);
            let choice = liked::choice(s);
            let mut section = col().key("browse-results").w(width);
            // Rune clips a section below its first child when that child
            // sticks. Keep the cover outside and fading rows after the tools.
            if let Some(choice) = &choice {
                let tools = collection::tools(s, width, Some(choice));
                // The placeholders alone cannot keep the cover scrolled away.
                // Reserve the viewport down to the list's bottom padding.
                if waiting {
                    let clear = height - crate::chrome::HEIGHT - s.class().foot();
                    section = section.min_h((clear - 22. - underlap).max(0.));
                }
                section = section.child(tools.sticky_top(0.));
            } else if !data.groups.is_empty() && !waiting {
                let tools = b.shelf.coming.cards(0, collection::tools(s, width, None));
                section = section.child(tools.sticky_top(0.));
            }
            if waiting || b.shelf.coming.replacing() {
                let album = matches!(b.detail, Some(Detail::Album(_)));
                let (places, over) = if choice.is_some() {
                    let room = room(s, collection::TOOLS);
                    let places = parts::list::song_places(&s.look, album, room);
                    (places, collection::TOOLS)
                } else if matches!(b.detail, Some(Detail::Episode(..))) {
                    (episode::places(s), 0.)
                } else {
                    // A cover over the list takes its height, and that of its words.
                    let room = room(s, if stacked { 160. } else { 0. });
                    let places = parts::list::collection_places(&s.look, album, room);
                    (places, 0.)
                };
                let places = b.shelf.coming.place(0, places);
                if waiting {
                    let places = col()
                        .w_full()
                        .role("status")
                        .label(s.tr("Loading"))
                        .child(places);
                    return page.child(section.child(places));
                }
                section = section.child(places.absolute(0., over));
            }
            let section = groups(section);
            let section = if data.podcast {
                episode::footer(s, section)
            } else {
                section
            };
            return page.child(section);
        } else if let Some(Detail::Releases(d)) = &b.detail {
            page = page.child(crate::ui::page_title(t, &s.tr(d.title())));
            let generation = b.generation;
            let names: Vec<_> = d.kinds.iter().map(|(kind, _)| s.tr(kind)).collect();
            let names: Vec<_> = names.iter().map(String::as_str).collect();
            let of = parts::choice::Chips {
                key: "release-kinds",
                names: &names,
                chosen: Some(d.selected),
                tab: false,
                room: width,
                still: s.wheel.reduced.get(),
            };
            let kinds = parts::choice::chips(&s.look, row(), &of, |i| {
                parts::target(&s.look, Say::new(&format!("release-{i}"), names[i]), false)
                    .on_press(move |s: &mut State| select_release(s, generation, i))
            });
            // Sort order is independent of the bright release filter.
            let sorts = data.release_sorts();
            let look = &s.look;
            let mut order = parts::choice::filters(row().label(s.tr("Sort by")))
                .center_y()
                .flex_wrap()
                .gap(4.)
                .max_w(width)
                .child(Glyph::Sort.el(18., look.ink2).a11y_hidden());
            for (i, sort) in sorts.iter().enumerate() {
                let index = d.kinds.len() + i;
                let name = if sorts.len() == 4 {
                    s.tr([
                        "Default",
                        /* tr */ "Newest",
                        /* tr */ "Most popular",
                        "A to Z",
                    ][i])
                } else {
                    plain(&sort.title).into_owned()
                };
                let key = format!("release-{index}");
                let mut option = parts::target(look, Say::new(&key, &name), false)
                    .role("radio")
                    .checked(sort.selected)
                    .focus_selected(sort.selected)
                    .h(32.)
                    .px(10.)
                    .radius(10.);
                if sort.selected {
                    option = option.fill(look.tone);
                } else {
                    option = option.hover_group_pointer().hover_fill(look.hover);
                }
                let ink = if sort.selected { look.ink } else { look.ink2 };
                let label = parts::say(&name, Type::RowTitle, ink).group_color(look.ink);
                order = order.child(option.child(label).on_press(move |s: &mut State| {
                    select_release(s, generation, index);
                }));
            }
            let order = (!sorts.is_empty()).then_some(order);
            page = page
                .child(tabs().gap(20.).child(kinds).children(order))
                .child(muted(t, &plain(&d.artist)));
        } else if let Some(head) = head {
            let head = Shelf::header(head, b.visit, Some(space::PAGE_GAP + 10.));
            page = page.child(head.mb(10.));
        }
        if matches!(b.detail, Some(Detail::Artist(_))) {
            let waiting = b.loading() && b.tried.is_none() && empty_groups(s);
            let mut songs = col().key("browse-results").w_full().gap(space::PAGE_GAP);
            if waiting || b.shelf.coming.replacing() {
                let rows = col()
                    .w_full()
                    .max_w(size::SONG_COLUMN)
                    .gap(space::PAGE_GAP)
                    .child(
                        row()
                            .h(36.)
                            .center_y()
                            .child(parts::list::bar(&s.look, 84., 14.)),
                    )
                    .child(parts::list::song_places(&s.look, false, 5. * height::SONG));
                let rows = b.shelf.coming.place(0, rows);
                if waiting {
                    return page.child(rows.role("status").label(s.tr("Loading")));
                }
                songs = songs.child(rows.absolute(0., 0.).inert().a11y_hidden());
            }
            return page.child(groups(songs));
        }
    }

    groups(page)
}

fn groups(
    s: &State,
    mut page: El,
    width: f32,
    stacked: bool,
    edges: &parts::list::ShelfEdges,
) -> El {
    let b = &s.browse;
    let data = &b.content;
    let t = &s.theme;
    let collection = collection_open(s);
    let broken = !b.loading() && (b.error.is_some() || data.partial);
    if let Some(videos) = &data.videos
        && !broken
        && !matches!(videos.music, data::VideoPart::Loading)
        && (!empty_groups(s) || !videos.complete())
    {
        return found::videos(s, page, width.min(size::SONG_COLUMN), videos);
    }
    if empty_groups(s) && data.top.is_none() && (broken || b.tried.is_some()) {
        return page.child(failed(s, width.min(size::SONG_COLUMN)));
    }
    if b.loading() && empty_groups(s) && data.top.is_none() {
        return page.child(loading_rows(s, width));
    }
    if broken && empty_groups(s) {
        page = page.child(failure(s));
    }
    if empty_groups(s) {
        if data.top.is_some() {
            return page;
        }
        if !b.loading() && b.error.is_none() && !data.partial {
            if s.library() == Page::Search {
                let link =
                    super::query(s).is_some_and(|q| matches!(link::parse(q), Some(Link::Track(_))));
                let heading = if data.ended_broadcast {
                    s.tr("No longer live")
                } else if link {
                    s.tr("No song at this link")
                } else {
                    empty(s)
                };
                let detail = if data.ended_broadcast {
                    /* tr */
                    "Search for the station to find its latest broadcast."
                } else if link {
                    /* tr */
                    "It may be private or removed. Try searching for its title."
                } else {
                    /* tr */
                    "Check the spelling or try another filter."
                };
                let clear =
                    home::act(s, "search-again", "Clear search").on_press(crate::search::clear);
                let of = Glyph::Search;
                let words = [heading.as_str(), &s.tr(detail)];
                let empty = home::quiet_page(s, of, words, Some(clear), width);
                return page.child(motion::answers(
                    empty.key("search-empty"),
                    s.wheel.reduced.get(),
                ));
            }
            if super::showing_videos(s) {
                let line = s.tr(
                    /* tr */
                    "Press the heart on a video that isn't a song and it shows up here.",
                );
                let title = s.tr(/* tr */ "No videos here");
                let songs = home::act(s, "liked-show-songs", /* tr */ "Show songs")
                    .on_press(|s: &mut State| liked::choose(s, false));
                let page_of = quiet(&s.look, None, &title, Some(&line), Some(songs), false);
                return page.child(b.shelf.coming.body(page_of));
            }
            let liked = super::showing_liked(s);
            if liked || (collection && matches!(b.detail, Some(Detail::Album(_)))) {
                let (heading, line) = if liked {
                    ("Songs you like show up here", None)
                } else {
                    let line = s.tr("They may not be available where you are.");
                    (/* tr */ "This album has no songs to play", Some(line))
                };
                let go = home::act(s, "browse-home", "Go to Home")
                    .on_press(|s: &mut State| s.navigate(Page::Home));
                // The head has the cover.
                let line = line.as_deref();
                return page.child(quiet(&s.look, None, &s.tr(heading), line, Some(go), false));
            }
            page = page.child(if collection {
                quiet(
                    &s.look,
                    None,
                    &empty(s),
                    gone(data, false).as_deref(),
                    None,
                    false,
                )
            } else {
                let of = if data.podcast {
                    Glyph::Microphone
                } else {
                    Glyph::Disc
                };
                home::quiet_page(s, of, [&empty(s), ""], None, width)
            });
        }
        return page;
    }
    if b.order.shown.as_ref().is_some_and(Vec::is_empty) {
        let message = if data.podcast && b.order.hides_played() {
            s.tr("All loaded episodes are played")
        } else if data.podcast {
            tr!("No episodes match “{}”", plain(&b.order.find.text))
        } else if super::showing_videos(s) {
            tr!("No videos match “{}”", plain(&b.order.find.text))
        } else {
            tr!("No songs match “{}”", plain(&b.order.find.text))
        };
        return page.child(
            body(t, &message)
                .color(t.dim)
                .mt(8.)
                .help_when_truncated(&message),
        );
    }
    for (i, g) in data.groups.iter().enumerate() {
        let n = b
            .order
            .shown
            .as_ref()
            .map_or_else(|| g.rows.len(), Vec::len);
        let tracks = g.rows.tracks().is_some();
        let width = if tracks {
            width.min(size::SONG_COLUMN)
        } else {
            width
        };
        let show_play = tracks && n != 0 && s.library() == Page::List && !collection && i != 0;
        if (!g.name.is_empty() && !(i == 0 && g.name == "Songs" && s.library() == Page::Search))
            || show_play
            || g.more.is_some()
        {
            let heading = i > 0;
            let mut bar = row().w(width).h(36.).center_y().gap(8.);
            if !g.name.is_empty() {
                bar = bar.child(section(t, &s.tr(g.name)).shrink().min_w(0.));
            }
            if show_play {
                let first = b.pick(i, b.order.index(0).unwrap_or_default());
                let count = if data.podcast {
                    trn!("{n} episode" | "{n} episodes" % n)
                } else {
                    trn!("{n} song" | "{n} songs" % n)
                };
                bar = bar.child(muted(t, &count).min_w(0.).grow(1.)).child(
                    button(t, &format!("browse-play-{i}"), &s.tr("Play"), i == 0)
                        .on_press(move |s: &mut State| first.activate(s, Action::Play)),
                );
            }
            if let Some(more) = g.more.clone() {
                let generation = b.generation;
                if !show_play {
                    bar = bar.child(el().grow(1.));
                }
                bar = bar.child(
                    button(t, &format!("browse-more-{i}"), &s.tr("Show all"), false).on_press(
                        move |s: &mut State| {
                            if s.browse.generation == generation {
                                open(s, more.clone());
                            }
                        },
                    ),
                );
            }
            if heading {
                bar = bar.mt(20.);
            }
            if !tracks
                && n > 0
                && (matches!(b.search, Some((_, SearchFilter::All))) && s.library() == Page::Search
                    || s.library() == Page::List && matches!(b.detail, Some(Detail::Artist(_))))
            {
                let shelf = rows::shelf(s, i, n, width, edges, bar);
                page = page.child(if s.library() == Page::Search {
                    b.shelf.coming.body(shelf)
                } else {
                    shelf
                });
                continue;
            }
            page = page.child(bar);
        }
        if n != 0 {
            let inset = if tracks { space::ROW_REACH } else { 0. };
            let span = width + 2. * inset;
            let rows = rows::list(s, i, n, tracks, span).w(span).mx(-inset);
            let rows = b.shelf.coming.cards(0, rows);
            page = page.child(
                if s.library() == Page::Search || liked::choice(s).is_some() {
                    b.shelf.coming.body(rows)
                } else {
                    rows
                },
            );
        }
    }
    if broken || (b.loading() && !b.received_first && (b.tried.is_some() || data.partial)) {
        page = page.child(ended(s));
    } else if !b.loading()
        && b.order.find.text.is_empty()
        && let Some(line) = gone(data, super::showing_videos(s))
    {
        let line = parts::words(&line, Type::SecondLine, s.look.ink2);
        page = page.child(row().key("browse-gone").w_full().py(16.).child(line));
    }
    // Beside the list its head says it.
    if stacked && super::showing_videos(s) {
        let line = collection::about_videos(s).max_w(400.);
        page = page.child(b.shelf.coming.fresh(line.py(16.)));
    }
    page
}

/// Of a list that is all there: how many of its songs aren't shown.
fn gone(data: &super::Content, videos: bool) -> Option<String> {
    let n = data.gone();
    (n > 0).then(|| {
        if data.podcast {
            trn!("{n} episode isn't available" | "{n} episodes aren't available" % n)
        } else if videos {
            trn!("{n} video isn't available" | "{n} videos aren't available" % n)
        } else {
            trn!("{n} song isn't available" | "{n} songs aren't available" % n)
        }
    })
}

/// Nothing of the page came. A list keeps its head and offers a retry.
fn failed(s: &State, width: f32) -> El {
    let b = &s.browse;
    let error = b.error.as_ref().or(b.tried.as_ref());
    let what = error.map(Trouble::of);
    let again = home::again(s, "browse-retry", b.loading(), retry);
    let list = s.library() == Page::List && super::playlist_id(s).is_some();
    let lost = !error.is_some_and(ApiError::refused);
    let page = if super::showing_videos(s) && lost {
        let title = s.tr(/* tr */ "Your videos didn't load");
        let line = s.tr(
            /* tr */ "The music service didn't answer. Nothing is lost.",
        );
        quiet(&s.look, None, &title, Some(&line), Some(again), false)
    } else if super::playlist_page(s).is_some_and(|id| id.0.starts_with("MPSP"))
        && matches!(error, Some(ApiError::NotFound | ApiError::Parse(_)))
    {
        home::quiet_page(
            s,
            Glyph::Microphone,
            [&s.tr("This podcast isn't available"), ""],
            Some(again),
            width,
        )
    } else if list && lost {
        let title = s.tr(/* tr */ "The songs didn't load");
        let line = s.tr(
            /* tr */ "The music service didn't answer. Your playlist is safe.",
        );
        quiet(&s.look, None, &title, Some(&line), Some(again), false)
    } else {
        let what = what.unwrap_or(Trouble {
            glyph: Glyph::Note,
            title: "This page didn't load",
            line: None,
            help: None,
        });
        let act = what.action(s, "browse-login", true).unwrap_or(again);
        let title = match error {
            Some(ApiError::SignInRequired) if super::showing_liked(s) => {
                /* tr */
                "Your liked songs go here"
            }
            _ => what.title,
        };
        let words = [s.tr(title), what.line.map(|l| s.tr(l)).unwrap_or_default()];
        let words = words.each_ref().map(String::as_str);
        home::quiet_page(s, what.glyph, words, Some(act), width)
    };
    motion::answers(
        col().key("browse-failed").w_full().child(page),
        s.wheel.reduced.get(),
    )
}

/// Under what did come, where the rest would be.
fn ended(s: &State) -> El {
    let look = &s.look;
    let b = &s.browse;
    let here = b.content.groups.first().map_or(0, |g| g.rows.len());
    let all = playlist(s).and_then(|p| p.summary.count).unwrap_or(0) as usize;
    let line = if all > here {
        tr!("{} of {} songs loaded.", here, all)
    } else {
        s.tr("Only part of this list loaded.")
    };
    let again = home::try_with(s, "browse-retry", b.loading(), false, retry);
    row()
        .w_full()
        .py(16.)
        .gap(14.)
        .center_y()
        .role("status")
        .child(parts::words(&line, Type::SecondLine, look.ink2).shrink())
        .child(again)
}

fn select_release(s: &mut State, generation: u64, index: usize) {
    let b = &mut s.browse;
    let Some(Detail::Releases(d)) = &mut b.detail else {
        return;
    };
    if b.generation != generation {
        return;
    }
    if index < d.kinds.len() {
        if index == d.selected {
            return;
        }
        let d = std::sync::Arc::make_mut(d);
        d.selected = index;
        d.sort = None;
    } else {
        let sort = &b.content.release_sorts()[index - d.kinds.len()];
        if sort.selected || d.target() == &sort.target {
            return;
        }
        std::sync::Arc::make_mut(d).sort = Some(sort.target.clone());
    }
    s.clear_forward();
    enter(s, Page::List);
}

pub(super) fn toggle_saved(s: &mut State, generation: u64) {
    let b = &s.browse;
    if b.generation != generation || b.content.saving || removes(s) {
        return;
    }
    let (Some(source), Some(toggle)) = (b.source.clone(), b.content.toggle.clone()) else {
        return;
    };
    let (Toggle::Album(id, on), Some(album)) = (toggle, b.content.album.as_deref().cloned()) else {
        return;
    };
    if !menus::account(s, &source, "Sign in to save albums to your library") {
        return;
    }
    if !s.browse.saving.insert(id.clone()) {
        return;
    }
    s.browse.content.saving = true;
    let list = id.clone();
    menus::request(
        s,
        source,
        move |src| async move {
            if on {
                src.remove_playlist_from_library(&id).await
            } else {
                src.save_to_library(&id).await
            }
        },
        move |s, result| {
            s.browse.saving.remove(&list);
            let data = &mut s.browse.content;
            // Its page may have been left, or come to again.
            if let Some(Toggle::Album(id, saved)) = &mut data.toggle
                && *id == list
            {
                data.saving = false;
                *saved = on != result.is_ok();
            }
            if let Err(error) = result {
                let message = if on {
                    tr!("Couldn't remove {}.", album.title)
                } else {
                    tr!("Couldn't save {}.", album.title)
                };
                save_failure(s, message, error);
            } else {
                super::changed(s, &HomeItem::Album(album.clone()), None, !on);
            }
        },
    );
}

fn save_failure(s: &mut State, message: String, error: ApiError) {
    s.tell(menus::failed(s, "", &message, &error));
}

/// How high the words beside a small cover usually get, with a title of one
/// line, so that the list under them hardly moves.
fn words_height(detail: Option<&Detail>) -> f32 {
    match detail {
        Some(Detail::Artist(_)) => 0.,
        Some(Detail::Album(_)) => 134.,
        Some(Detail::Episode(..)) => 161.,
        Some(Detail::SavedShow(..)) => 144.,
        Some(Detail::Playlist(id)) if id.0.starts_with("MPSP") => 144.,
        Some(_) => 122.,
        // The top result of a search.
        None => 126.,
    }
}

/// How high the rows of a page can be, from `above` down to the player bar.
fn room(s: &State, above: f32) -> f32 {
    s.browse.shelf.clear.get() - s.class().lead() - 14. - above
}

pub(crate) fn loading_rows(s: &State, width: f32) -> El {
    let label = s.tr("Loading");
    let b = &s.browse;
    let filter = b
        .search
        .as_ref()
        .filter(|(query, _)| s.library() == Page::Search && link::parse(query).is_none())
        .map(|(_, f)| *f);
    let releases = s.library() == Page::List && matches!(b.detail, Some(Detail::Releases(_)));
    let cards = releases
        || matches!(
            filter,
            Some(
                SearchFilter::Albums
                    | SearchFilter::Artists
                    | SearchFilter::Playlists
                    | SearchFilter::Podcasts
            )
        );
    let width = if cards {
        width
    } else {
        width.min(size::SONG_COLUMN)
    };
    let list = col().w(width).role("status").label(&label);
    // The title, or the filters, which can take two lines, and a cover over them.
    let top = if s.library() == Page::Search && s.class() == size::Class::Narrow {
        212.
    } else {
        84.
    };
    let songs = room(s, top);
    let place = if s.library() == Page::History {
        col()
            .w_full()
            .key("loading-rows")
            .child(
                row()
                    .h(56.)
                    .center_y()
                    .child(parts::list::bar(&s.look, 84., 14.)),
            )
            .child(parts::list::song_places(&s.look, false, songs - 56.))
    } else if filter == Some(SearchFilter::Videos) {
        parts::list::video_places(&s.look, songs).key("loading-rows")
    } else if matches!(
        filter,
        Some(SearchFilter::All | SearchFilter::Songs | SearchFilter::Episodes)
    ) {
        parts::list::song_places(&s.look, false, songs).key("loading-rows")
    } else if cards {
        use parts::list::{Frame, grid_places};
        let frame = match filter {
            Some(SearchFilter::Artists) => Frame::Round,
            Some(SearchFilter::Podcasts) => Frame::Soft,
            _ => Frame::Square,
        };
        let (size, gap) = rows::card_size(s.settings.card_size, width);
        let fit = ((width + gap) / (size + gap)).floor() as usize;
        let down = size + 58. + gap;
        let above = if releases { 48. } else { 0. };
        grid_places(&s.look, (size, down), (fit, gap), frame, songs - above)
    } else {
        // A link, a chart or listening figures can start here, each with its own shape.
        row()
            .key("loading-note")
            .py(12.)
            .child(muted(&s.theme, &label))
    };
    list.child(b.shelf.coming.place(0, place))
}

/// What keeps the place of a page that `coming` waits for.
pub(crate) fn waited(s: &State, places: El) -> El {
    let status = col().role("status").label(s.tr("Loading"));
    let places = places.key("loading-rows");
    status.child(s.browse.shelf.coming.place(0, places))
}

fn tabs() -> El {
    row().w_full().flex_wrap().center_y().gap(8.)
}

fn reorder(s: &mut State) {
    s.browse.reorder();
    crate::playlists::retain_visible(s);
    if s.library() == Page::List {
        to_first(s);
    }
}

fn clear_filter(s: &mut State, tx: &mut Tx) {
    s.browse.order.find.clear();
    reorder(s);
    tx.focus("browse-find", false);
}

fn find(s: &State, width: f32) -> El {
    let b = &s.browse;
    let t = &s.theme;
    let label = s.tr(if b.content.show_rest.is_some() {
        /* tr */
        "Find in loaded episodes"
    } else if b.content.podcast {
        "Find an episode"
    } else {
        "Find in playlist"
    });
    let quiet = crate::search::quiet(t);
    let field = crate::search::text_field(t, &b.order.find, 400., &label)
        .key("browse-find")
        .label(label.as_str())
        .shrink()
        .on_focus_change(|_: &mut State, focused, tx| {
            if focused {
                tx.scroll_into_view("browse-find");
            }
        })
        .on_edit(|s: &mut State| &mut s.browse.order.find)
        .on_input_change(|s: &mut State, _| reorder(s))
        .on_input_key(|s: &mut State, event: &KeyEvent, tx: &mut Tx| {
            if event.key != Key::Escape
                || !event.mods.is_empty()
                || s.browse.order.find.is_composing()
            {
                return false;
            }
            if s.browse.order.find.text.is_empty() {
                s.browse.order.finding = false;
                tx.focus("playlist-find", true);
            } else {
                clear_filter(s, tx);
            }
            true
        });
    let focused = b.order.find.focused;
    let edge = if t.high_contrast {
        t.border
    } else {
        t.overlay(0.122, 0.102)
    };
    let mut rim = el()
        .absolute(0., 0.)
        .w_full()
        .h_full()
        .radius(18.)
        .border(1., edge);
    let mut glyph = Icon::Search.element(16., quiet);
    if focused {
        rim = rim.border(1.5, t.accent);
        glyph = glyph.color(t.text);
    } else if !t.hover_held {
        rim = rim.group_border(if t.high_contrast {
            t.text
        } else {
            t.overlay(0.251, 0.22)
        });
        glyph = glyph.group_color(t.dim);
    }
    let response = motion::fade(motion::HOVER);
    let mut input = row()
        .center_y()
        .h(36.)
        .pl(12.)
        .pr(4.)
        .gap(8.)
        .radius(18.)
        .hover_group_pointer()
        .hover_motion(response, response)
        .focus_visible_within_ring(2., 0., s.look.ink)
        .fill(if t.themed || !t.dark {
            t.raised
        } else {
            Color::srgb(0x262626)
        })
        .grow(1.)
        .min_w(0.)
        .shrink()
        .cursor(Cursor::Text)
        .preserve_focus_on_press(true)
        .on_press(|_: &mut State, tx: &mut Tx| tx.focus("browse-find", false))
        .role("group")
        .focusable(false)
        .child(rim)
        .child(glyph)
        .child(field);
    if !b.order.find.text.is_empty() {
        if let Some(indices) = &b.order.shown
            && let Some(group) = b.content.groups.first()
        {
            input = input.child(muted(t, &tr!("{} of {}", indices.len(), group.rows.len())));
        }
        input = input.child(
            icon_button(t, "browse-clear", &s.tr("Clear filter"), Icon::Close, false)
                .size(28., 28.)
                .radius(14.)
                .preserve_focus_on_press(true)
                .on_press(clear_filter),
        );
    }
    row()
        .w_full()
        .center_y()
        .gap(8.)
        .child(input)
        .child(sort::button(s, width))
}

pub(super) fn retry(s: &mut State) {
    if matches!(s.browse.source.as_deref(), Some(Source::Unreachable)) {
        s.send(PlayerAction::Reconnect);
    }
    let tried = s.browse.error.clone();
    if s.library() == Page::List && !empty_groups(s) {
        super::refresh_playlist(s);
    } else {
        refresh(s);
    }
    s.browse.tried = tried;
}

fn failure(s: &State) -> El {
    let t = &s.theme;
    let error = s.browse.error.as_ref().or(s.browse.tried.as_ref());
    let msg = match error {
        Some(ApiError::SignInRequired) => "Sign in to see this.",
        Some(ApiError::AuthExpired) => "Your session has ended. Sign in to see this.",
        Some(ApiError::ConsentRequired) => home::CONSENT,
        Some(ApiError::NotFound) => "This isn't available.",
        Some(e @ ApiError::Network(_)) if e.refused() => home::REFUSED,
        Some(ApiError::Network(_)) => {
            "Can't reach the music service. Check the connection, then try again."
        }
        Some(ApiError::Parse(_)) => "The music service sent something unexpected.",
        None =>
        /* tr */
        {
            "Only part of this list loaded."
        }
    };
    let mut line = tabs().child(body(t, &s.tr(msg)).shrink().min_w(0.).grow(1.));
    if let Some(act) = error.and_then(|e| Trouble::of(e).action(s, "browse-login", true)) {
        line = line.child(act);
    } else {
        let again = button(t, "browse-retry", &s.tr("Try again"), false);
        line = line.child(if s.browse.loading() {
            again.aria_disabled(true).busy(true)
        } else {
            again.on_press(retry)
        });
    }
    line
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn videos_tab_retries_music_alone_and_never_caches_a_failed_part_as_complete() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("search", true).unwrap();
    let f = s.transport.catalog.fixtures().unwrap();
    f.answer_music_videos(Some(Err(ApiError::Network("offline".into()))));
    super::select_filter(&mut s, SearchFilter::Videos);
    crate::probe::wait(&mut s, super::perf_ready).unwrap();
    let mut rt = super::tests::still(s, (1100., 760.));
    assert_eq!(rt.state.browse_song(0, 0).unwrap().id.0, "clayWheel01");
    let retry = rt
        .find_by_role("button", "Try again")
        .expect("Music needs its own retry");
    assert!(retry.rect[1] < rt.presented("videos-heading").unwrap().0[1]);
    super::select_filter(&mut rt.state, SearchFilter::Songs);
    crate::probe::wait(&mut rt.state, super::perf_ready).unwrap();
    super::select_filter(&mut rt.state, SearchFilter::Videos);
    crate::probe::wait(&mut rt.state, super::perf_ready).unwrap();
    assert_eq!(f.reads("search_videos"), 2);
    crate::search::search(&mut rt.state, "another".into());
    rt.state.back();
    crate::probe::wait(&mut rt.state, super::perf_ready).unwrap();
    assert_eq!(f.reads("search_videos"), 3);
    rt.frame(0.);
    let youtube = f.reads("search_all_videos");
    f.answer_music_videos(None);
    rt.click("videos-music-retry");
    super::tests::wait_for(&mut rt, "retry Music", |rt| !rt.state.browse.loading());
    rt.frame(0.);
    assert_eq!(f.reads("search_videos"), 4);
    assert_eq!(f.reads("search_all_videos"), youtube);
    assert_eq!(rt.state.browse_song(1, 0).unwrap().id.0, "clayWheel01");
    assert!(rt.find_by_role("button", "Try again").is_err());
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn videos_tab_keeps_music_when_youtube_fails_and_retries_only_youtube() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("search", true).unwrap();
    let f = s.transport.catalog.fixtures().unwrap();
    f.answer_youtube_videos(Some(Err(ApiError::Network("refused".into()))));
    super::select_filter(&mut s, SearchFilter::Videos);
    crate::probe::wait(&mut s, super::perf_ready).unwrap();
    assert_eq!(f.reads("search_videos"), 1);
    assert_eq!(f.reads("search_all_videos"), 1);
    assert_eq!(s.browse.content.groups.len(), 1);
    let music_count = s.browse.content.groups[0].rows.len();
    assert!(music_count > 0);
    let mut rt = super::tests::still(s, (760., 900.));
    assert!(rt.find("search-play").is_some());
    assert!(rt.find("search-all").is_some());
    assert!(rt.find("browse-login").is_none());
    let has_text = |rt: &rune::Runtime<State>, want: &str| {
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some(want))
    };
    assert!(has_text(&rt, "More from YouTube"));
    assert!(has_text(&rt, "Couldn't load more videos."));
    assert!(rt.find_by_role("button", "Try again").is_ok());

    // Retrying only re-requests YouTube, keeps the music part intact, and appends YouTube rows.
    f.answer_youtube_videos(None);
    rt.click("videos-more-retry");
    super::tests::wait_for(&mut rt, "retry", |rt| !rt.state.browse.loading());
    rt.frame(0.);
    assert_eq!(f.reads("search_videos"), 1);
    assert_eq!(f.reads("search_all_videos"), 2);
    assert_eq!(rt.state.browse.content.groups.len(), 2);
    assert_eq!(rt.state.browse.content.groups[0].rows.len(), music_count);
    assert_eq!(rt.state.browse_song(1, 0).unwrap().id.0, "clayWheel01");
    assert!(has_text(&rt, "More from YouTube"));
    assert!(!has_text(&rt, "Couldn't load more videos."));

    // When YouTube Music has no videos, the heading reads "From YouTube" for both results and errors.
    let mut s = crate::probe::start("search", true).unwrap();
    let f = s.transport.catalog.fixtures().unwrap();
    f.answer_music_videos(Some(Ok(Vec::new())));
    f.answer_youtube_videos(Some(Err(ApiError::Network("refused".into()))));
    super::select_filter(&mut s, SearchFilter::Videos);
    crate::probe::wait(&mut s, super::perf_ready).unwrap();
    let mut rt = super::tests::still(s, (760., 900.));
    assert!(has_text(&rt, "From YouTube"));
    assert!(!has_text(&rt, "More from YouTube"));
    assert!(has_text(&rt, "Couldn't load videos."));
    assert!(!has_text(&rt, "No videos found"));
    f.answer_youtube_videos(None);
    rt.update(|_, tx| tx.focus("videos-more-retry", true));
    rt.frame(0.);
    crate::probe::press(&mut rt, Key::Enter);
    super::tests::wait_for(&mut rt, "retry empty music", |rt| {
        !rt.state.browse.loading()
    });
    rt.frame(0.);
    assert!(has_text(&rt, "From YouTube"));
    assert!(!has_text(&rt, "More from YouTube"));
    assert_eq!(rt.state.browse_song(0, 0).unwrap().id.0, "clayWheel01");
    assert_eq!(rt.presented_focus_key(), Some("browse-row-0-0"));
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn empty_search_names_the_filter_even_with_a_playable_top_result() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (filter, heading) in [
        (SearchFilter::Songs, "No songs found"),
        (SearchFilter::Albums, "No albums found"),
        (SearchFilter::Artists, "No artists found"),
        (SearchFilter::Videos, "No videos found"),
        (SearchFilter::Playlists, "No playlists found"),
    ] {
        let mut s = crate::probe::start("search", true).unwrap();
        super::select_filter(&mut s, filter);
        crate::probe::wait(&mut s, super::perf_ready).unwrap();
        s.browse.content.groups.clear();
        let rt = super::tests::still(s, (480., 700.));
        assert!(rt.find("search-play").is_some());
        let text = rt.elements();
        for expected in [heading, "Top result overall"] {
            assert!(
                text.iter().any(|e| e.text.as_deref() == Some(expected)),
                "{expected}"
            );
        }
    }
}

fn empty(s: &State) -> String {
    let b = &s.browse;
    s.tr(match s.library() {
        Page::Search => {
            if let Some((q, filter)) = &b.search {
                return match filter {
                    SearchFilter::All => tr!("No results for “{}”", q),
                    SearchFilter::Songs => s.tr("No songs found"),
                    SearchFilter::Albums => s.tr("No albums found"),
                    SearchFilter::Artists => s.tr("No artists found"),
                    SearchFilter::Videos => s.tr("No videos found"),
                    SearchFilter::Playlists => s.tr("No playlists found"),
                    SearchFilter::Podcasts=>s.tr("No podcasts found"),
                    SearchFilter::Episodes=>s.tr("No episodes found"),
                };
            }
            "No matches"
        }
        _ if b.content.podcast => "No episodes yet",
        _ if b.content.list_id().is_some() => "This playlist is empty",
        _ if matches!(b.detail.as_ref(), Some(Detail::Releases(d)) if d.title() == "Singles & EPs") => "No singles or EPs yet",
        _ if matches!(b.detail.as_ref(), Some(Detail::Releases(..))) => "No albums yet",
        _ => "No songs yet",
    })
}
