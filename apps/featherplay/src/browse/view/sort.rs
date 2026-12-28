//! A single sort control beside Find. The menu lives outside the scroll clip.
use rune::{Align, El, FocusGroupAxis, Key, Side, icon};

use super::{Open, PlaylistSort, SortDirection, State};
use crate::ui::{Icon, face, hit, line, motion, target};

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

/// Reserve the longest label so Find stays put. Give up the arrow's
/// extra space before replacing the label with an icon.
pub(super) fn wide(s: &State, width: f32) -> f32 {
    let measure = |text: &str| {
        let word = crate::ui::parts::slots::wide(text, crate::ui::font(14., 600.), 12.);
        18. + 8. + word + 8. + 16.
    };
    let name = s.tr("Custom order");
    let bare = if show_order(s).is_some() {
        measure(&s.tr(direction(true))).max(measure(&s.tr(direction(false))))
    } else {
        measure(&name)
    };
    let room = width - FIELD - 8.;
    if room >= bare {
        return bare.max(measure(&format!("{name} ↓"))).min(room);
    }
    // Beside the sidebar Find can yield one button's width for the name.
    if s.class() != crate::ui::size::Class::Narrow && room + 36. >= bare {
        return bare;
    }
    36.
}

pub(super) fn button(s: &State, width: f32) -> El {
    static SORT: rune::Icon = rune::Icon {
        name: "featherplay-sort",
        view: 24.,
        body: r#"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" d="M7 5 V19 M4 16 L7 19 L10 16 M14 7 H20 M14 12 H18 M14 17 H16"/>"#,
    };
    let t = &s.theme;
    let name = chosen(s);
    let label = s.tr("Sort by");
    let expanded = s.browse.order.open.is_some();
    let busy = busy(s);
    let base = target(t, ANCHOR, &label)
        .role("combobox")
        .a11y_value(&name)
        .expanded(expanded)
        .fill(if expanded { t.active } else { t.selected() });
    let mut button = face(
        t,
        base,
        18.,
        0.96,
        (t.overlay(0.06, 0.05), t.overlay(0.16, 0.13)),
    )
    .h(36.)
    .gap(8.)
    .child(icon(&SORT, 18.).color(t.text))
    .on_key(|s: &mut State, e, _| {
        if e.key == Key::Down && e.mods == rune::Mods::ALT {
            open(s);
            return true;
        }
        false
    })
    .aria_disabled(busy)
    .busy(busy)
    .on_press(open);
    let size = wide(s, width);
    if size == 36. {
        button = button.w(size).help(t.tooltip(&format!("{label} · {name}")));
    } else {
        button = button
            .px(12.)
            .w(size)
            .child(
                line(&name, 14., 600., t.text)
                    .grow(1.)
                    .min_w(0.)
                    .shrink()
                    .help_when_truncated(&name),
            )
            .child(motion::Arrow::plain(16.).el(t.text, expanded, s.wheel.reduced.get()));
    }
    button
}

pub(super) fn menu(s: &State) -> El {
    let t = &s.theme;
    let generation = s.browse.generation;
    let mut panel = crate::ui::transient_popup(close)
        .key("browse-sort-menu")
        .w(208.)
        .padding(6.)
        .radius(12.)
        .anchored_fit(ANCHOR, Side::Bottom, Align::End, 4.)
        .focus_return(ANCHOR)
        .hit()
        .role("menu")
        .label(s.tr("Sort by"))
        .focus_group()
        .focus_group_axis(FocusGroupAxis::Vertical)
        .focus_group_wrap(true);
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
        let mut item = hit(t, &key, &name)
            .role("menuitem")
            .focus_ring(2., -2., s.look.ink)
            .a11y_selected(active)
            .h(36.)
            .px(10.)
            .gap(8.)
            .child(
                line(&name, 14., 400., t.text)
                    .grow(1.)
                    .min_w(0.)
                    .help_when_truncated(&name),
            );
        if active {
            panel = panel.focus_group_active(&key);
            item = item.child(Icon::Check.element(18., t.text));
        }
        panel = panel.child(item.on_press(move |s: &mut State| {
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
            order.direction = if order.sort == sort && order.direction == SortDirection::Ascending {
                SortDirection::Descending
            } else {
                SortDirection::Ascending
            };
            order.sort = sort;
            super::reorder(s);
        }));
    }
    if s.browse.content.podcast {
        let hidden = s.browse.order.hide_played;
        let name = s.tr("Hide played");
        let mut item = hit(t, "order-hide-played", &name)
            .role("menuitem")
            .focus_ring(2., -2., s.look.ink)
            .a11y_selected(hidden)
            .h(36.)
            .px(10.)
            .gap(8.)
            .child(
                line(&name, 14., 400., t.text)
                    .grow(1.)
                    .min_w(0.)
                    .help_when_truncated(&name),
            );
        if hidden {
            item = item.child(Icon::Check.element(18., t.text));
        }
        panel = panel.child(item.on_press(move |s: &mut State| {
            if s.browse.generation == generation && s.browse.order.open.is_some() {
                close(s);
                s.browse.order.hide_played = !hidden;
                super::reorder(s);
            }
        }));
    }
    let panel = crate::ui::parts::menu::scrolling(panel);
    let panel = crate::frosted::Surface::Menu.apply(s, s.look.menu(panel));
    crate::ui::motion::pop(panel, s.wheel.reduced.get())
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
