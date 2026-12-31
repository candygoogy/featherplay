//! A single sort control beside Find. The menu lives outside the scroll clip.
#[cfg(all(test, feature = "probe"))]
use rune::Key;
use rune::{Align, El};

use super::{Open, PlaylistSort, SortDirection, State};
use crate::ui::parts::{Can, Glyph, Say, dropdown};

const ANCHOR: &str = "browse-sort";
type Choice = (PlaylistSort, &'static str);

fn choices(s: &State) -> &'static [Choice] {
    use PlaylistSort::*;
    const PLAYLIST: &[Choice] = &[
        (Custom, "Custom order"),
        (Title, "Title"),
        (Artist, "Artist"),
        (DateAdded, "Date added"),
    ];
    if s.browse.content.dated {
        PLAYLIST
    } else {
        &PLAYLIST[..3]
    }
}

pub(crate) fn close(s: &mut State) {
    s.browse.order.open = None;
}

fn busy(s: &State) -> bool {
    show_order(s).is_some() && s.browse.loading()
}

fn open(s: &mut State) {
    s.browse.order.open = (super::can_find(s) && !busy(s)).then_some(Open::Sort);
}

const FIELD: f32 = 280.;

pub(super) fn hide_played(s: &State) -> El {
    use crate::ui::parts::{Say, button};
    let hidden = s.browse.order.hide_played;
    let generation = s.browse.generation;
    let label = s.tr("Hide played");
    button::pill(&s.look, Say::new("order-hide-played", &label), hidden, None)
        .checked(hidden)
        .h(36.)
        .on_press(move |s: &mut State| {
            if s.browse.generation == generation && s.browse.content.podcast {
                s.browse.order.hide_played = !hidden;
                super::reorder(s);
            }
        })
}

fn show_order(s: &State) -> Option<bool> {
    s.browse
        .content
        .as_playlist()?
        .show_order
        .as_ref()
        .map(|order| order.oldest_first)
}
fn direction(oldest: bool) -> &'static str {
    if oldest {
        /* tr */
        "Oldest first"
    } else {
        /* tr */
        "Newest first"
    }
}

fn chosen(s: &State) -> String {
    if let Some(oldest) = show_order(s)
        && s.browse.order.sort == PlaylistSort::Custom
    {
        return s.tr(direction(oldest));
    }
    let options = choices(s);
    let order = &s.browse.order;
    let choice = options.iter().find(|c| c.0 == order.sort);
    let mut name = s.tr(choice.unwrap_or(&options[0]).1);
    if order.direction == SortDirection::Descending {
        name.push_str(" ↓");
    }
    name
}

/// Reserve the longest label including a reversal so Find stays put.
pub(super) fn wide(s: &State, width: f32) -> f32 {
    let measure = dropdown::width;
    let reversed = |name| measure(&format!("{} \u{2193}", s.tr(name)));
    let bare = choices(s)
        .iter()
        .map(|(_, label)| reversed(label))
        .chain(
            show_order(s)
                .into_iter()
                .flat_map(|_| [false, true])
                .map(|date| measure(&s.tr(direction(date)))),
        )
        .fold(0., f32::max);
    if s.browse.content.podcast {
        let hide = crate::ui::parts::slots::wide(
            &s.tr("Hide played"),
            crate::ui::tokens::Type::Button.style(),
            14.,
        );
        return if width >= bare + hide + 36. + 3. * 8. {
            bare
        } else {
            36.
        };
    }
    let room = width - FIELD - 8.;
    if room >= bare {
        return bare;
    }
    // Beside the sidebar Find can yield one button's width for the name.
    if s.class() != crate::ui::size::Class::Narrow && room + 36. >= bare {
        return bare;
    }
    36.
}

pub(super) fn button(s: &State, width: f32) -> El {
    let name = chosen(s);
    let label = s.tr("Sort by");
    let expanded = s.browse.order.open.is_some();
    let say = Say::new(ANCHOR, &label).can(if busy(s) { Can::Busy } else { Can::Yes });
    let size = wide(s, width);
    let button = if size == 36. {
        dropdown::compact(s, say, Glyph::Sort, expanded)
            .a11y_value(&name)
            .help(s.theme.tooltip(&format!("{label} · {name}")))
    } else {
        dropdown::trigger(s, say, &name, size, expanded).w(size)
    };
    // On a show the two neighbouring controls share the same top and baseline.
    let button = if s.browse.content.podcast {
        button.h(36.)
    } else {
        button
    };
    dropdown::opens(button, |s, _| open(s))
}

pub(super) fn menu(s: &State) -> El {
    let generation = s.browse.generation;
    let mut list = dropdown::List::new("browse-sort-menu-rows", dropdown::MAX_WIDTH, "menuitem");
    let show = show_order(s);
    let dates = show
        .into_iter()
        .flat_map(|_| [false, true])
        .map(|oldest| (PlaylistSort::Custom, direction(oldest), Some(oldest)));
    let ordinary = choices(s)
        .iter()
        .copied()
        .filter(|(sort, _)| show.is_none() || *sort != PlaylistSort::Custom)
        .map(|(sort, label)| (sort, label, None));
    for (sort, label, date) in dates.chain(ordinary) {
        let active = s.browse.order.sort == sort && date.is_none_or(|d| show == Some(d));
        let key = match date {
            Some(true) => "order-oldest".into(),
            Some(false) => "order-newest".into(),
            None => format!("order-{sort:?}"),
        };
        let name = if active { chosen(s) } else { s.tr(label) };
        list.add(
            &s.look,
            Say::new(&key, &name),
            &key,
            "",
            active,
            move |s, _| {
                if s.browse.generation != generation || s.browse.order.open.is_none() {
                    return;
                }
                close(s);
                if let Some(oldest) = date {
                    use crate::browse::podcasts::{self, Read};
                    podcasts::read(s, Read::Order(oldest));
                    return;
                }
                let order = &mut s.browse.order;
                // Rune also permits reversing a playlist order by picking it again.
                order.direction =
                    if order.sort == sort && order.direction == SortDirection::Ascending {
                        SortDirection::Descending
                    } else {
                        SortDirection::Ascending
                    };
                order.sort = sort;
                super::reorder(s);
            },
        );
    }
    list.show(
        s,
        "browse-sort-menu",
        &s.tr("Sort by"),
        Align::End,
        "menu",
        close,
    )
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn reversing_a_playlist_sort_keeps_find_in_place_and_shows_the_direction() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for (width, language) in [(480., "en"), (840., "en"), (860., "pt-BR"), (1440., "en")] {
        let state = crate::probe::start("playlist", true).unwrap();
        featherplay_core::i18n::select(language);
        let mut rt = crate::browse::tests::still(state, (width, 800.));
        rt.frame(0.25);
        let sort = rt.presented(ANCHOR).unwrap().0;
        assert_eq!(sort[2] > sort[3], width > 480.);
        let find = rt.presented("playlist-find").unwrap().0;
        for _ in 0..2 {
            rt.click(ANCHOR);
            rt.click("order-Title");
            rt.frame(0.25);
            assert_eq!(rt.presented("playlist-find").unwrap().0, find);
        }
        rt.click(ANCHOR);
        let reversed = format!("{} ↓", rt.state.tr("Title"));
        assert!(rt.find_by_role("menuitem", &reversed).is_ok());
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn dismiss_and_pick_library_sort() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let state = crate::probe::start("library", true).unwrap();
    let mut rt = crate::browse::tests::window(state, (1100., 760.));
    rt.click(ANCHOR);
    let (x, y) = rt.find("browse-sort-menu").unwrap();
    rt.wheel(x, y, -60.);
    rt.frame(0.);
    assert!(rt.state.browse.order.open.is_some());
    rt.key(Key::Escape.into());
    rt.key_up(Key::Escape.into());
    rt.frame(1. / 60.);
    assert_eq!(rt.state.page, crate::Page::Library);
    assert!(rt.state.browse.order.open.is_none());
    assert_eq!(rt.state.browse.order.sort, PlaylistSort::Custom);
    let (x, y) = rt.find("player-bar").unwrap();
    rt.click(ANCHOR);
    rt.wheel(x, y, -60.);
    rt.frame(0.);
    assert!(rt.state.browse.order.open.is_none());
    rt.click(ANCHOR);
    rt.click("library-Title-Descending");
    assert!(rt.state.browse.order.open.is_none());
    assert_eq!(rt.state.browse.order.sort, PlaylistSort::Title);
    assert_eq!(rt.state.browse.order.direction, SortDirection::Descending);
    let shown = &rt.state.browse.order.sections[0];
    assert!(!shown.is_sorted(), "the playlists are in their own order");
}
