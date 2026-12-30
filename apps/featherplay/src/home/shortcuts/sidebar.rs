//! The rail and the full sidebar share one selection and the same list: all of
//! one kind, or only the pins and what is recent. Which one is remembered.
use super::drops::{self, Opens};
use super::*;
use crate::folders::{self, Place as Surface, Subject};
use crate::shell::{Fold, ROW as WIDE, SidebarRows};
use crate::ui::parts::list::{Now, dot};
use crate::ui::parts::menu;
pub(super) use crate::ui::parts::navigation::HIGH as ROW;
use crate::ui::parts::navigation::{self as nav, NAME};
use crate::ui::parts::slots::{self, Slots};
use crate::ui::parts::tabs as views;
use crate::ui::parts::{Glyph, Say, felt, say, target};
use crate::ui::tokens::Type;
use crate::{menus, playlists, ui};
use featherplay_controller::controller::{PlayingFrom, QueueAction};
use featherplay_controller::link::{Link, share_link};
use featherplay_store::SidebarKind;
use featherplay_ytm::convert::{account_playlist, podcast_playlist};
use rune::{GrowthSpec, KeyEvent, ScrollFade, Tx};

/// The most recent entries after the pins.
pub(super) const RECENT: usize = 5;
/// More pins than these are not all built at once.
const MANY: usize = 40;
/// Between the pins and the others.
pub(super) const GAP: f32 = 8.;
/// The button for a new playlist, as a row over all of them.
pub(super) const NEW: &str = "sidebar-create";

/// The menu of a row, or of the link to the liked songs over the list.
pub(super) struct Menu {
    place: Place,
    link: bool,
    at: rune::PointerPress,
    /// Keep the first confirmed commands until dismissal. An old answer
    /// must never switch Remove to Delete while the listener uses the keys.
    owned: std::cell::OnceCell<bool>,
    check: Option<browse::OwnerCheck>,
}

/// Which edit commands the library offers. None while ownership is unknown
/// or another edit is waiting for its answer.
fn edit_rows(s: &State, place: &Place) -> Option<bool> {
    let Place::Playlist(id) = place else {
        return None;
    };
    let id = bare_playlist_id(&id.0);
    if playlists::editing(s, id) {
        return None;
    }
    s.home.sidebar_playlist(id).map(|(_, owned)| owned)
}

impl Shortcuts {
    pub(in crate::home) fn dismiss_sidebar_menu(&mut self) {
        self.sidebar_menu = None;
    }
}

impl Home {
    fn listed(&self, id: &str) -> Option<&Entry> {
        self.shortcuts.stored.library[Kind::Playlist as usize]
            .iter()
            .find(|entry| entry.id == id && entry.valid())
    }

    pub(crate) fn playlist_detail(&self, id: &str) -> (Option<&str>, Option<u32>) {
        self.listed(id)
            .map(|entry| (entry.thumbnail.as_deref(), entry.count))
            .unwrap_or_default()
    }

    /// The name and the cover of a playlist of the library, also while its page
    /// does not come.
    pub(crate) fn known(&self, id: &str) -> Option<(&str, Option<&str>)> {
        let entry = self.listed(id)?;
        Some((&entry.title, entry.thumbnail.as_deref()))
    }

    // A pin or a play can still carry an earlier name. Confirm the title as
    // written in the library, including any styled characters.
    pub(crate) fn sidebar_playlist(&self, id: &str) -> Option<(&str, bool)> {
        let (title, owned) = self.shortcuts.playlists.get(bare_playlist_id(id))?;
        Some((title, *owned))
    }
}

/// Apply an acknowledged change even when another page is open.
pub(crate) fn playlist_changed(s: &mut State, id: &PlaylistId, title: Option<&str>) {
    let id = bare_playlist_id(&id.0);
    let sc = &mut s.home.shortcuts;
    if let Some(name) = title {
        sc.playlists.insert(id.into(), (name.into(), true));
    } else {
        sc.playlists.remove(id);
    }
    for entries in [
        &mut sc.stored.library[Kind::Playlist as usize],
        &mut sc.stored.pinned,
        &mut sc.stored.recent,
        &mut sc.visits,
        &mut sc.stored.record.played,
        &mut sc.stored.filled,
        &mut sc.learned.played,
        &mut sc.filled,
        &mut sc.shown,
        &mut sc.recent,
    ] {
        edit_entries(entries, id, title);
    }
    let now = std::time::Instant::now();
    let home = &mut s.home;
    let saves = &s.browse.saves;
    saves.shelves(&mut home.feed.shelves, now);
    home.arrange();
    if let Some(feed) = &mut home.pending {
        saves.shelves(&mut feed.shelves, now);
    }
    saves.shelves(&mut home.releases, now);
    if let Some(shelves) = &mut home.mood {
        saves.shelves(shelves, now);
    }
    if let Some(charts) = &mut home.charts.data {
        saves.shelves(&mut charts.shelves, now);
    }
    if (title.is_some() || s.browse.saves.gone(id))
        && let Some((cache, key)) = storage(s, &s.source())
    {
        let (id, title) = (id.to_owned(), title.map(str::to_owned));
        task::write_in_order(move || save_playlist(&cache, &key, &id, title.as_deref()));
    }
    refresh(s);
}

fn edit_entries(entries: &mut Vec<Entry>, id: &str, title: Option<&str>) -> bool {
    let mut changed = false;
    entries.retain_mut(|entry| {
        if entry.kind != Kind::Playlist || bare_playlist_id(&entry.id) != id {
            return true;
        }
        changed = true;
        let Some(title) = title else { return false };
        title.clone_into(&mut entry.title);
        true
    });
    changed
}

pub(super) fn save_playlist(cache: &LibraryCache, key: &str, id: &str, title: Option<&str>) {
    let edit = |entries: &mut Vec<Entry>| edit_entries(entries, id, title);
    amend(cache, key, edit);
    update(cache, key, LibraryList::Filled, edit);
    // Apply just this edit, in order, even to a preview we never displayed.
    let mut saves = browse::Saves::default();
    saves.edit(id, title);
    let now = std::time::Instant::now();
    update(
        cache,
        key,
        LibraryList::Playlists,
        |lists: &mut Vec<PlaylistSummary>| {
            let mut changed = false;
            lists.retain_mut(|p| {
                if bare_playlist_id(&p.id.0) != id {
                    return true;
                }
                changed = true;
                saves.keep(&p.id.0, &mut p.title, now)
            });
            changed
        },
    );
    let home = |feed: &mut super::super::cache::CachedFeed| {
        let had_shelves = !feed.shelves.is_empty();
        saves.shelves(&mut feed.shelves, now);
        had_shelves
    };
    let picks = |rows: &mut Vec<(HomeItem, String)>| {
        let had_picks = !rows.is_empty();
        rows.retain_mut(|(item, _)| saves.card(item, now));
        had_picks
    };
    update(cache, key, LibraryList::Home, home);
    update(cache, key, LibraryList::Picked, picks);
}

/// The first visit asks for the playlists and for what is listed. Others wait
/// for their tab. A complete Library response takes precedence over an
/// outstanding sidebar read.
pub(super) fn ensure(s: &mut State, kind: Kind) {
    // An account reset also resets the Library page to its Playlists tab.
    // That visit will deliver the same list through library().
    if !s.home.sidebar_started && s.page == Page::Library && kind == Kind::Playlist {
        return;
    }
    let source = s.source();
    let shortcuts = &s.home.shortcuts;
    let slot = kind as usize;
    if shortcuts.refreshed[slot]
        || shortcuts.sidebar_fetching[slot]
        || !same_login(s, &source)
        || !menus::current(s, &source)
    {
        return;
    }
    s.home.shortcuts.sidebar_fetching[slot] = true;
    let asked = std::time::Instant::now();
    menus::request(
        s,
        source.clone(),
        move |src| async move {
            use LibraryList as List;
            fn cards<T>(rows: Vec<T>, card: fn(T) -> HomeItem) -> Vec<HomeItem> {
                rows.into_iter().map(card).collect()
            }
            Ok(match kind {
                Kind::Playlist => {
                    let read = src.library_playlists().await?;
                    (List::Playlists, read.map(|v| cards(v, HomeItem::Playlist)))
                }
                Kind::Album => {
                    let read = src.library_albums().await?;
                    (List::Albums, read.map(|v| cards(v, HomeItem::Album)))
                }
                Kind::Artist => {
                    let read = src.library_artists().await?;
                    (List::Artists, read.map(|v| cards(v, HomeItem::Artist)))
                }
            })
        },
        move |s, result| {
            if !same_login(s, &source) {
                return;
            }
            let shortcuts = &mut s.home.shortcuts;
            shortcuts.sidebar_fetching[slot] = false;
            let Ok((list, read)) = result else {
                return;
            };
            received(s, slot, list, read, asked);
        },
    );
}

fn received(
    s: &mut State,
    slot: usize,
    list: LibraryList,
    mut read: featherplay_ytm::api::LibraryRead<Vec<HomeItem>>,
    asked: std::time::Instant,
) {
    if s.home.shortcuts.refreshed[slot] {
        return;
    }
    if list == LibraryList::Playlists && read.complete {
        browse::confirmed::listed(s, read.rows.iter().map(browse::card_id), asked);
    }
    let saves = &mut s.browse.saves;
    saves.mend_kind(
        list,
        &mut read.rows,
        asked,
        read.complete && list != LibraryList::Playlists,
    );
    if list == LibraryList::Playlists {
        read.rows
            .retain(|item| !s.browse.saved_shows.contains(crate::browse::card_id(item)));
    }
    if list == LibraryList::Playlists {
        s.home.playlist_cards(&read.rows, read.complete);
    } else {
        update_library(&mut s.home, &read.rows, list, read.complete);
    }
    refresh(s);
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn partial_artist_replies_keep_unseen_rows_until_the_list_is_complete() {
    use featherplay_ytm::api::LibraryRead;
    let mut s = crate::probe::start("home-returning", true).unwrap();
    let slot = Kind::Artist as usize;
    let sc = &mut s.home.shortcuts;
    sc.refreshed[slot] = false;
    sc.stored.library[slot] = vec![Entry::new(Kind::Artist, "old", "Old")];
    let mut read = |rows: &[(&str, &str)], complete| {
        let rows = rows
            .iter()
            .map(|&(id, name)| Entry::new(Kind::Artist, id, name).item())
            .collect();
        received(
            &mut s,
            slot,
            LibraryList::Artists,
            LibraryRead {
                rows,
                complete,
                error: None,
            },
            std::time::Instant::now(),
        );
        let sc = &s.home.shortcuts;
        assert_eq!(sc.refreshed[slot], complete);
        sc.stored.library[slot]
            .iter()
            .map(|e| e.title.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        read(&[("a", "One"), ("b", "Two")], false),
        ["One", "Two", "Old"]
    );
    assert_eq!(read(&[("b", "New")], false), ["New", "One", "Old"]);
    assert_eq!(read(&[("b", "New")], true), ["New"]);
}

/// How many of its heights the list keeps ready past its end, and how few may
/// be left before it builds more.
const AHEAD: f32 = 0.5;
const EDGE: f32 = 0.25;

/// How high what stands over the rows of a list is.
pub(super) fn above(list: usize) -> f32 {
    if list == Kind::Playlist as usize {
        ROW
    } else {
        0.
    }
}

/// From one list to another. What both have goes to its place there, and each
/// is scrolled as it was left.
fn turn(s: &mut State, change: impl FnOnce(&mut State)) {
    let seen = |s: &State| {
        let (sc, list) = (&s.home.shortcuts, sidebar_list(s));
        let top = sc.tops[list].get();
        let mut places = sc.places(list, top);
        if above(list) > 0. {
            places.insert(NEW.to_owned(), [0., -top]);
        }
        (list, places)
    };
    let (from, was) = seen(s);
    change(s);
    s.home.shortcuts.follow_recent();
    refresh(s);
    let (to, now) = seen(s);
    if to != from {
        s.home.shortcuts.glide.go(&was, &now);
    }
    ensure(s, sidebar_kind(s));
}

/// The list that the person wants from now on: the short one, or all of this
/// kind.
pub(super) fn choose(s: &mut State, short: bool, kind: Kind) {
    folders::dismiss(s);
    turn(s, |s| {
        s.home.shortcuts.peek = None;
        let kind = match kind {
            Kind::Playlist => SidebarKind::Playlists,
            Kind::Album => SidebarKind::Albums,
            Kind::Artist => SidebarKind::Artists,
        };
        if s.settings.sidebar_short != short {
            crate::preferences::save(s, Change::SidebarShort(short));
        }
        if s.settings.sidebar_kind != kind {
            crate::preferences::save(s, Change::SidebarKind(kind));
        }
    });
}

/// All of this kind for a drag, or what was chosen again.
pub(super) fn peek(s: &mut State, kind: Option<Kind>) {
    turn(s, |s| s.home.shortcuts.peek = kind);
}

const TABS: [(Kind, &str, &str); 3] = [
    (Kind::Playlist, "sidebar-playlists", "Playlists"),
    (Kind::Album, "sidebar-albums", "Albums"),
    (Kind::Artist, "sidebar-artists", "Artists"),
];

fn button(s: &State, key: &str, name: &str, picture: El) -> El {
    let look = &s.look;
    let base = target(look, Say::new(key, name), false)
        .size(32., 32.)
        .radius(16.)
        .child(picture);
    felt(base, 0.92).hover_fill(look.hover).help(name)
}

const LISTS: &str = "sidebar-lists";

/// The way to the other list. It stays where it is, and its arrow turns round:
/// down to all there is, up to the few.
fn other(s: &State, short: bool) -> El {
    let look = &s.look;
    let name = s.tr(if short {
        "Show the whole library"
    } else {
        "Show only pins and recent"
    });
    let glyph = |glyph: Glyph| glyph.el(18., look.ink2).group_color(look.ink);
    let arrow = |ink| motion::Arrow::small(18.).el(ink, !short, s.wheel.reduced.get());
    let at = || el().absolute(4.23, 3.24).size(18., 18.);
    let picture = el()
        .size(18., 18.)
        .child(glyph(Glyph::Lines).absolute(0., 0.))
        // In the corner that the lines leave free.
        .child(at().child(arrow(look.ink2)).group_opacity(1., 0.))
        .child(at().child(arrow(look.ink)).group_opacity(0., 1.));
    let button = button(s, LISTS, &name, picture).on_focus_change(|s: &mut State, on, _| {
        s.home.shortcuts.lists_focused = on;
    });
    if short {
        drops::opens(s, button, LISTS, Opens::Everything)
    } else {
        button
    }
}

/// Above the list: what it is, and the way to the other one.
pub(crate) fn sidebar_head(s: &State, fold: &Fold) -> Option<El> {
    let base = el().w(fold.row());
    let source = s.source();
    if !same_login(s, &source) {
        return None;
    }
    let look = &s.look;
    let sc = &s.home.shortcuts;
    let (fade, still) = (fold.fade(), s.wheel.reduced.get());
    let short = sidebar_list(s) == SHORT;
    let turns = {
        let source = source.clone();
        move |s: &mut State| {
            if same_login(s, &source) {
                choose(s, !s.settings.sidebar_short, sidebar_kind(s));
            }
        }
    };
    if !fold.labelled() {
        // Keep the list button under the keyboard until focus leaves it.
        let there = if short {
            other(s, true)
                .absolute(8., 9.)
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    if same_login(s, &source) {
                        choose(s, false, sidebar_kind(s));
                        crate::shell::open_sidebar(s);
                        tx.focus_when_shown(LISTS, tx.focus_visible());
                    }
                })
        } else if sc.lists_focused {
            other(s, false).absolute(8., 9.).on_press(turns)
        } else {
            return None;
        };
        return Some(base.child(fold.instead().on(there)));
    }
    let turns = fade.on(other(s, short).absolute(176., 9.).on_press(turns));
    let names = |key: &str, names: El| motion::answers(names.key(key).absolute(0., 0.), still);
    if !short {
        let tabs = fade.on(tabs(s).absolute(0., 9.));
        let tabs = names("sidebar-kinds", el().size(172., 46.).child(tabs));
        return Some(base.child(tabs).child(turns));
    }
    let what = match (sc.sidebar_pins[SHORT], sc.sidebar_rows[SHORT].len()) {
        (0, 1..) => s.tr("Recent"),
        (n, m) if n == m && n > 0 => s.tr("Pinned"),
        _ => s.tr("Pinned and recent"),
    };
    let title = say(&what, Type::Label, look.ink3)
        .role("heading")
        .key("sidebar-list-name")
        .label(what.as_str())
        .absolute(10., 17.);
    let plus = Glyph::Plus.el(18., look.ink2).group_color(look.ink);
    let new = button(s, NEW, &s.tr("New playlist"), plus)
        .absolute(144., 9.)
        .on_press(create(&source));
    let new = drops::on_new(s, new);
    let title = el().size(176., 46.).child(fade.on(title));
    let title = names("sidebar-short", title.child(fade.on(new)));
    Some(base.child(title).child(turns))
}

fn create(source: &Arc<Source>) -> impl Fn(&mut State, &mut Tx) + 'static {
    let source = source.clone();
    move |s, tx| {
        if same_login(s, &source) {
            playlists::create(s, tx);
        }
    }
}

fn tabs(s: &State) -> El {
    let look = &s.look;
    let still = s.wheel.reduced.get();
    let on = sidebar_kind(s) as usize;
    let names = TABS.map(|(_, _, name)| s.tr(name));
    let style = Type::Label.style();
    let source = s.source();
    let base = row()
        .role("tablist")
        .label(s.tr("Library"))
        .focus_group()
        .focus_group_axis(FocusGroupAxis::Horizontal);
    let sizes = names.each_ref().map(|name| slots::wide(name, style, 6.));
    let items = TABS.iter().zip(&names).enumerate().map(|(i, (tab, name))| {
        let (kind, key, _) = *tab;
        let base = target(look, Say::new(key, name), false);
        let tab = views::item(look, base, name, i == on, views::Kind::Compact, still);
        let source = source.clone();
        drops::opens(s, tab, key, Opens::Kind(kind)).on_press(move |s: &mut State| {
            if same_login(s, &source) {
                choose(s, false, kind);
            }
        })
    });
    Slots::line(&sizes, 32., 2., 172.).row(base, "sidebar-kind", None, None, still, items)
}

fn supplement(s: &mut State, _: &mut Tx) {
    let source = s.source();
    if s.home.shortcuts.web_checked || !same_login(s, &source) {
        return;
    }
    s.home.shortcuts.web_checked = true;
    let grid = browse::playlist_grid(s);
    let asked = std::time::Instant::now();
    menus::request(
        s,
        source.clone(),
        move |src| async move {
            let Source::Live(api) = &*src else {
                return Err(featherplay_ytm::ApiError::SignInRequired);
            };
            grid.get_or_init(|| api.web_lists()).await;
            Ok(grid)
        },
        move |s, result| {
            let Ok(grid) = result else { return };
            let Some(web) = grid.get() else { return };
            if !same_login(s, &source) || !s.home.shortcuts.refreshed[Kind::Playlist as usize] {
                return;
            }
            s.home.web_received(web.complete);
            browse::confirmed::grid(s, web, asked);
            let sc = &s.home.shortcuts;
            let music = sc.stored.library[Kind::Playlist as usize]
                .iter()
                .filter(|e| !e.web_only)
                .filter_map(|entry| match sc.card_of(entry) {
                    HomeItem::Playlist(p) => Some(p),
                    _ => None,
                })
                .collect();
            let read = web.merge(featherplay_ytm::api::LibraryRead::complete(music), false);
            let mut items: Vec<_> = read.rows.into_iter().map(HomeItem::Playlist).collect();
            s.browse
                .saves
                .mend_kind(LibraryList::Playlists, &mut items, asked, read.complete);
            items.retain(|p| !s.browse.saved_shows.contains(browse::card_id(p)));
            update_library(&mut s.home, &items, LibraryList::Playlists, read.complete);
            refresh(s);
        },
    );
}

/// `room` is what its own list may take, or None where the page links scroll
/// together with it.
pub(crate) fn sidebar(s: &State, drawn: SidebarRows, room: Option<f32>) -> El {
    let look = &s.look;
    let fade = drawn.fade.clone();
    let mut group = col().items_start();
    if room.is_some() {
        group = group.grow(1.).shrink().min_h(0.);
    }
    let source = s.source();
    if !same_login(s, &source) {
        return group;
    }
    let sc = &s.home.shortcuts;
    let slot = sidebar_list(s);
    // Only the visible list asks for the supplement, after Music has painted.
    if slot == Kind::Playlist as usize
        && sc.refreshed[slot]
        && !sc.web_checked
        && !s.hidden
        && matches!(&*source, Source::Live(_))
    {
        group = group.child(
            el().key("sidebar-web-lists")
                .size(0., 0.)
                .on_mount(supplement),
        );
    }
    if slot == SHORT {
        group = drops::on_pins(group);
    }
    // Short windows already scroll the page links and shortcuts together.
    // Nesting another wheel listener here would trap the gesture at its ends.
    let key = format!("sidebar-list-{slot}");
    let top = sc.tops[slot].clone();
    let mut list = if room.is_none() {
        top.set(0.);
        col().key(&key)
    } else {
        let (start, at) = (top.get(), key.clone());
        let list = s
            .home
            .hold_folder(ui::scroll(&key))
            .w_full()
            .scroll_fade(ScrollFade::strength(24.).linear().full_at(1.))
            .scroll_margin(24.)
            .chain_scroll_offset(move |at| top.set(at.offset[1]));
        if start > 0. {
            list.on_mount(move |_: &mut State, tx: &mut Tx| {
                tx.scroll_to_instant(at.clone(), 0., start);
            })
        } else {
            list
        }
    };
    let wide = drawn.wide;
    let pins = sc.sidebar_pins[slot];
    let mut count = sc.sidebar_rows[slot].len();
    if slot == SHORT {
        // A shared scroller has no fixed height. The recent visits belong at
        // the end of it, even when reaching them takes a scroll.
        let recent = room.map_or(RECENT, |room| {
            let gap = if pins > 0 { GAP } else { 0. };
            let rows = ((room - gap) / ROW) as usize;
            rows.saturating_sub(pins).min(RECENT)
        });
        count = count.min(pins + recent);
    }
    // Keep the same path to the focused row when the list starts or stops
    // building just the pins in sight.
    let with_line = |rows| {
        col()
            .child(rows)
            .children(drops::line(sc, slot, look, wide))
    };
    let mut none = None;
    let scope = if room.is_some() {
        key
    } else {
        "sidebar-pages".into()
    };
    if slot != SHORT || pins > MANY {
        if above(slot) > 0. {
            let name = s.tr("New playlist");
            // As large as the covers under it.
            let plus = Glyph::Plus.el(18., look.ink2).group_color(look.ink);
            let plus = row().size(28., 28.).radius(3.).center().child(plus);
            let plus = plus.fill(look.tone);
            let new = drawn.line(s, Say::new(NEW, &name), plus, false);
            let new = if !folders::ready(s) {
                drops::on_new(s, new.on_press(create(&source)))
            } else if drawn.fade.is_none() {
                drops::on_new(
                    s,
                    new.label(s.tr("New"))
                        .help(s.tr("New"))
                        .on_press(folders::new_menu),
                )
            } else {
                // Keep the playlist shortcut and its animation origin in place.
                let folder = button(
                    s,
                    "sidebar-new-folder",
                    &s.tr("New folder"),
                    Glyph::Folder.el(18., look.ink2).group_color(look.ink),
                )
                .absolute(WIDE - ROW + 4., 4.)
                .on_press(|s: &mut State, tx: &mut Tx| {
                    folders::begin(s, tx, Surface::Sidebar, None, None)
                });
                let new = new.w(WIDE - ROW).on_press(create(&source)).on_key_preview(
                    |s: &mut State, event: &KeyEvent, tx: &mut Tx| {
                        if !menu::menu_key(event) {
                            return false;
                        }
                        if !tx.key_repeat() {
                            folders::new_menu(s);
                        }
                        true
                    },
                );
                row().w(wide).child(drops::on_new(s, new)).child(folder)
            };
            list = list.child(sc.glide.on(NEW, new));
        }
        if count > 0 {
            // Between the pins and the others is a row without anything in it.
            let gap = (0 < pins && pins < count).then_some(pins);
            let nth = move |row: usize| match gap {
                Some(gap) if row == gap => None,
                Some(gap) if row > gap => Some(row - 1),
                _ => Some(row),
            };
            let order = (slot, sc.sidebar_order, gap, count, room.is_some());
            let rows = col()
                .key("sidebar-rows")
                .role("list")
                .focus_group()
                .w(wide)
                .growth(GrowthSpec::default())
                .virtual_rows(
                    count + usize::from(gap.is_some()),
                    ROW,
                    move |s: &State, row| {
                        nth(row).map_or("sidebar-gap".into(), |i| sidebar_key(s, slot, i).into())
                    },
                    move |s: &State, row| match nth(row) {
                        Some(i) => {
                            let row = gliding_item(s, slot, i, &drawn, "sidebar-item", &scope);
                            menu::virtual_row(row, &scope, None)
                        }
                        None => el().h(GAP).a11y_hidden(),
                    },
                )
                .virtual_rows_version(order)
                // What is pinned comes in at the top, and is seen there.
                .scroll_anchor_off_top()
                .virtual_row_heights(
                    move |_: &State, row| if nth(row).is_some() { ROW } else { GAP },
                )
                .virtual_row_heights_version(order)
                .virtual_row_set_pos(move |row| nth(row).map(|i| (i + 1, Some(count))))
                .virtual_row_labels(move |s: &State, row| {
                    let sc = &s.home.shortcuts;
                    let Some(i) = nth(row) else {
                        return Default::default();
                    };
                    match sc.sidebar_rows[slot].get(i).copied() {
                        Some(SidebarRow::Folder(j)) => plain(&sc.folders.folders()[j].name),
                        _ => sc
                            .sidebar_entry(slot, i)
                            .map_or_else(Default::default, |(entry, _)| plain(&entry.title)),
                    }
                })
                .virtual_overscan(AHEAD, EDGE);
            list = list.child(with_line(rows));
        } else if slot != SHORT && sc.refreshed[slot] {
            none = Some(match sidebar_kind(s) {
                Kind::Playlist => s.tr("Playlists you make or save show up here."),
                Kind::Album => s.tr("Albums you save show up here."),
                Kind::Artist => s.tr("Artists you subscribe to show up here."),
            });
        }
    } else {
        let mut rows = col().key("sidebar-rows").role("list").focus_group();
        for i in 0..count {
            if i == pins && pins > 0 {
                rows = rows.child(el().h(GAP));
            }
            rows = rows.child(gliding_item(
                s,
                SHORT,
                i,
                &drawn,
                &sidebar_key(s, slot, i),
                &scope,
            ));
        }
        list = list.child(with_line(rows));
        if sc.sidebar_rows[slot].is_empty() && !sc.loading {
            none = Some(s.tr("Pin a playlist or an album and it shows up here."));
        }
    }
    if let (Some(none), Some(fade)) = (none, fade) {
        let none = ui::parts::words(&none, Type::SecondLine, look.ink2);
        list = list.child(fade.on(none.w(WIDE).px(12.).pt(6.)));
    }
    if let Some(menu) = context_menu(s) {
        let menu = crate::frosted::Surface::Menu.apply(s, menu);
        group = group.portal("home-popup", ui::motion::pop(menu, s.wheel.reduced.get()));
    }
    if room.is_some() {
        list = menu::guarded(list);
    }
    if let Some(menu) = folders::popup(s, Surface::Sidebar) {
        group = group.portal("home-popup", menu);
    }
    let mut group = group.child(list);
    if sc.drops.outside && slot == Kind::Playlist as usize {
        let name = s.tr("Take out of folder");
        let tile = row()
            .size(wide, ROW)
            .center()
            .gap(6.)
            .radius(10.)
            .border(1., look.ink3)
            .child(Glyph::Return.el(18., look.ink2));
        let tile = if wide >= WIDE {
            tile.child(say(&name, Type::Label, look.ink).shrink())
        } else {
            tile.help(&name)
        };
        let out = drops::folder_target(
            s,
            tile.key("sidebar-out"),
            "sidebar-out",
            Surface::Sidebar,
            Subject::Outside,
            None,
            |_, _, _| (),
        );
        group = group.child(motion::answers(out, s.wheel.reduced.get()));
    }
    group
}

/// A row is what stands in it. A press that began on one that has gone is not
/// one on the next.
pub(super) fn row_key(list: usize, entry: &Entry) -> String {
    format!("sidebar-row-{list}-{}", entry.key())
}

impl Home {
    // Deleting an open folder also moves its members out of this run of rows.
    pub(crate) fn after_folder(&self, id: &FolderId) -> Option<String> {
        let sc = &self.shortcuts;
        let slot = Kind::Playlist as usize;
        let rows = &sc.sidebar_rows[slot];
        let i = rows.iter().position(
            |row| matches!(row, SidebarRow::Folder(j) if sc.folders.folders()[*j].id == *id),
        )?;
        let key = |n: usize| match rows[n] {
            SidebarRow::Folder(j) => Some(folder_key(&sc.folders.folders()[j].id)),
            _ => {
                let (entry, _) = sc.sidebar_entry(slot, n)?;
                (sc.folders.folder_of(&entry.id) != Some(id) || n < i).then(|| row_key(slot, entry))
            }
        };
        (i + 1..rows.len()).chain((0..i).rev()).find_map(key)
    }
}

pub(crate) fn sidebar_key(s: &State, list: usize, index: usize) -> String {
    let sc = &s.home.shortcuts;
    match sc.sidebar_entry(list, index) {
        Some((entry, _)) => row_key(list, entry),
        None => sc.row_id(list, index).unwrap_or_default(),
    }
}

// Liked songs is a fixed navigation link, outside the virtual list.
pub(crate) fn liked_menu(s: &State, link: El) -> El {
    let source = s.source();
    drops::on_liked(s, link).on_secondary_press(move |s: &mut State, at, _| {
        if same_login(s, &source) && !crate::account::pending(s) {
            close_popup(s);
            let place = Place::Playlist(PlaylistId("LM".into()));
            s.home.shortcuts.sidebar_menu = Some(Menu {
                place,
                link: true,
                at,
                owned: Default::default(),
                check: None,
            });
        }
    })
}

/// Whether what plays was started from here.
fn now(s: &State, place: &Place) -> Now {
    match s.player.as_deref() {
        Some(p) if p.current.is_some() && p.queue.playing_from.page.as_ref() == Some(place) => {
            if p.playing { Now::Playing } else { Now::Paused }
        }
        _ => Now::No,
    }
}

/// A row on the way to its place in the list.
fn gliding_item(
    s: &State,
    list: usize,
    i: usize,
    drawn: &SidebarRows,
    key: &str,
    scope: &str,
) -> El {
    let sc = &s.home.shortcuts;
    // A reply may shorten the list while Rune still asks for the old range.
    let Some(&row_kind) = sc.sidebar_rows[list].get(i) else {
        return el();
    };
    let item = match row_kind {
        SidebarRow::Draft => folders::editor(s, drawn.wide),
        SidebarRow::Folder(j) => folder_row(s, drawn, &sc.folders.folders()[j], key),
        SidebarRow::Empty(j) => {
            let id = &sc.folders.folders()[j].id;
            let name = s.tr("Drop a playlist here");
            let mut item = row().size(drawn.wide, ROW).center_y().child(guide(s));
            if let Some(fade) = &drawn.fade {
                item =
                    item.child(fade.on(say(&name, Type::SecondLine, s.look.ink3).ml(28.).shrink()));
            }
            drops::folder_target(
                s,
                item,
                &sidebar_key(s, list, i),
                Surface::Sidebar,
                Subject::Folder(id.clone()),
                None,
                |_, _, _| (),
            )
        }
        _ => sidebar_item(s, list, i, drawn, key, scope),
    };
    let item = sc.glide.on(&sc.row_id(list, i).unwrap_or_default(), item);
    // The glide already moves the rows. A disappearing child only loses ink.
    if list == Kind::Playlist as usize && !sc.folders.is_empty() {
        motion::seat(item, true, s.wheel.reduced.get())
    } else {
        item
    }
}

pub(super) fn folder_key(id: &FolderId) -> String {
    Surface::Sidebar.key(id)
}

fn guide(s: &State) -> El {
    el().size(1., ROW)
        .absolute(15., 0.)
        .fill(s.look.hair)
        .inert()
}

fn more(s: &State, key: &str, name: &str) -> El {
    ui::parts::list::over(
        Say::new(&format!("more-{key}"), name),
        32.,
        Color::TRANSPARENT,
        s.look.ink,
        Glyph::More,
    )
    .absolute(WIDE - 34., 4.)
    .group_opacity(0., 1.)
    .hover_fill(s.look.hover)
}

fn folder_row(
    s: &State,
    drawn: &SidebarRows,
    folder: &featherplay_store::folders::Folder,
    key: &str,
) -> El {
    let place = Surface::Sidebar;
    let id = &folder.id;
    if folders::editing(s, place, Some(id)) {
        return folders::editor(s, drawn.wide);
    }
    let look = &s.look;
    let name = plain(&folder.name);
    let full = folder_key(id);
    let open = folder.open;
    let [press, keys, menu, button] = std::array::from_fn(|_| id.clone());
    let source = s.source();
    let popup = move |s: &mut State, at: rune::PointerPress, _: &mut Tx| {
        folders::options(s, place, &menu, Some(at))
    };
    let mut item = drawn
        .row(s, Say::new(key, &name), false, false)
        .expanded(open)
        .on_press(move |s: &mut State, tx: &mut Tx| {
            if tx.key_repeat() || !same_login(s, &source) {
                return;
            }
            if s.sidebar.expandable(s) {
                crate::shell::open_sidebar(s);
                tx.focus_when_shown(folder_key(&press), tx.focus_visible());
                if open {
                    return;
                }
            }
            folders::apply(s, |s| folders::set_open(s, &press, !open));
        })
        .on_secondary_press(popup.clone())
        .on_key_preview(move |s: &mut State, event: &KeyEvent, tx: &mut Tx| {
            if folders::key(s, place, &keys, event, tx) {
                return true;
            }
            if !event.mods.is_empty() || !matches!(event.key, Key::Left | Key::Right) {
                return false;
            }
            let right = event.key == Key::Right;
            if right && s.sidebar.expandable(s) {
                crate::shell::open_sidebar(s);
            }
            if right != open {
                folders::apply(s, |s| folders::set_open(s, &keys, right));
            } else if right
                && let Some(f) = folders::get(s, &keys)
                && let Some(id) = f.playlists.iter().find(|p| s.home.folder_row(p))
            {
                let key = format!("sidebar-row-0-{}:{id}", Entry::tag(Kind::Playlist));
                tx.scroll_into_view(key.clone());
                tx.focus_when_shown(key, true);
            }
            true
        });
    if let Some(fade) = &drawn.fade {
        let arrow = Glyph::Right
            .el(14., look.ink3)
            .key("folder-arrow")
            .absolute(4., 13.)
            .rotate(if open {
                std::f32::consts::FRAC_PI_2
            } else {
                0.
            });
        let arrow = if s.wheel.reduced.get() {
            arrow
        } else {
            motion::moves(
                "mark",
                arrow.rotate_motion(rune::Spring::from_omega_zeta(motion::speed::MARK, 1.)),
            )
        };
        let title = nav::level(s, nav::title(look, &name, false))
            .w(WIDE - NAME - 36.)
            .absolute(NAME, 10.);
        let dots = more(s, &full, &s.tr("Folder options"))
            .on_press(move |s: &mut State| folders::options(s, place, &button, None));
        item = item
            .child(fade.on(arrow))
            .child(Glyph::Folder.el(20., look.ink).absolute(22., 10.))
            .child(fade.on(title))
            .child(fade.on(dots));
    } else {
        item = item
            .help(name.as_ref())
            .child(Glyph::Folder.el(20., look.ink).absolute(14., 10.));
    }
    let item = folders::lift(item, &full, id);
    drops::folder_target(
        s,
        item,
        &full,
        place,
        Subject::Folder(id.clone()),
        None,
        popup,
    )
}

fn sidebar_item(
    s: &State,
    list: usize,
    i: usize,
    drawn: &SidebarRows,
    key: &str,
    scope: &str,
) -> El {
    let Some((entry, pin)) = s.home.shortcuts.sidebar_entry(list, i) else {
        return el();
    };
    let look = &s.look;
    let source = s.source();
    let place = entry.place();
    let active = browse::showing_place(s, &place);
    let marked = s
        .home
        .shortcuts
        .sidebar_menu
        .as_ref()
        .is_some_and(|menu| menu.place == place && !menu.link);
    let name = plain(&entry.title);
    let label = if pin {
        s.tr("{}, pinned").replace("{}", &name)
    } else {
        name.to_string()
    };
    let round = if entry.kind == Kind::Artist { 14. } else { 3. };
    let art = entry_art(s, entry, 28., round);
    let mut item = drawn
        .row(s, Say::new(key, &label), active, marked)
        .a11y_selected(active);
    let mut on_ground = *look;
    if active && look.edge.is_some() {
        on_ground.accent = nav::lit(look);
    }
    let menu = {
        let (source, place) = (source.clone(), place.clone());
        move |s: &mut State, at: rune::PointerPress, _: &mut Tx| {
            if same_login(s, &source)
                && !crate::account::pending(s)
                && sidebar_row(s, &place).is_some()
            {
                close_popup(s);
                s.home.shortcuts.sidebar_menu = Some(Menu {
                    owned: Default::default(),
                    check: match &place {
                        Place::Playlist(id) => browse::OwnerCheck::start(s, id),
                        _ => None,
                    },
                    place: place.clone(),
                    link: false,
                    at,
                });
            }
        }
    };
    let inside =
        !pin && list == Kind::Playlist as usize && folders::folder_of(s, &entry.id).is_some();
    let indent = if inside && drawn.fade.is_some() {
        18.
    } else {
        0.
    };
    if indent > 0. {
        item = item.child(guide(s));
    }
    let dots = if list == Kind::Playlist as usize
        && drawn.fade.is_some()
        && folders::offered(s, &entry.id)
    {
        let menu = menu.clone();
        let key = row_key(list, entry);
        Some(
            more(s, &key, &s.tr("Playlist menu")).on_press(move |s: &mut State, tx: &mut Tx| {
                if let Some(at) = tx.press_point() {
                    menu(s, at.window(), tx);
                }
            }),
        )
    } else {
        None
    };
    item = item
        .child(dot(&on_ground, now(s, &place)).absolute(1. + indent, 17.))
        .child(art.absolute(10. + indent, 6.))
        .on_secondary_press(menu.clone())
        .on_press({
            let source = source.clone();
            let place = place.clone();
            move |s: &mut State, tx: &mut Tx| {
                // A key that is held was for the one that had the focus then.
                if !tx.key_repeat() && same_login(s, &source) && sidebar_row(s, &place).is_some() {
                    browse::open_place(s, place.clone());
                }
            }
        });
    if same_login(s, &source) {
        item = drops::on_row(s, item, list, entry, menu.clone());
    }
    let scope = scope.to_owned();
    // The pins take another order with Alt and the arrows.
    item = item.on_key_preview(move |s: &mut State, event: &KeyEvent, tx: &mut Tx| {
        if menu::menu_key(event) {
            if !tx.key_repeat() {
                let menu = menu.clone();
                menu::focused(tx, &scope, None, move |s, tx, at| menu(s, at, tx));
            }
            return true;
        }
        if inside && let Place::Playlist(id) = &place {
            if event.key == Key::Left
                && event.mods.is_empty()
                && let Some(folder) = folders::folder_of(s, &id.0)
            {
                let key = folder_key(folder);
                tx.scroll_into_view(key.clone());
                tx.focus_when_shown(key, true);
                return true;
            }
            if folders::arrow(
                s,
                Surface::Sidebar,
                &Subject::Playlist(id.0.clone()),
                event,
                tx,
            ) {
                return true;
            }
        }
        let Some((i, entry, true)) = sidebar_row(s, &place) else {
            return false;
        };
        // Before the one above it, or before the one after the next.
        let to = match event.key {
            Key::Up if event.mods == rune::Mods::ALT && i > 0 => i - 1,
            Key::Down if event.mods == rune::Mods::ALT => i + 2,
            _ => return false,
        };
        // Keys that are held go on with the pin that they began on.
        let (entry, key) = (entry.clone(), row_key(list, entry));
        let (source, held) = (source.clone(), tx.key_repeat());
        let reorder = move |s: &mut State, tx: &mut Tx| {
            let sc = &mut s.home.shortcuts;
            let can = to <= sc.sidebar_pins[list];
            let mine = !held || sc.sidebar_moves.as_ref() == Some(&key);
            sc.sidebar_moves = mine.then(|| key.clone());
            if mine && can && same_login(s, &source) {
                drops::pin_to(s, entry, list, to);
                tx.focus(key, true);
            }
        };
        menu::focused(tx, &scope, None, move |s, tx, _| reorder(s, tx));
        true
    });
    let Some(fade) = &drawn.fade else {
        let tip = if entry.subtitle.is_empty() {
            name.to_string()
        } else {
            format!("{name}\n{}", plain(&entry.subtitle))
        };
        return item.help(tip);
    };
    let wide = WIDE
        - NAME
        - indent
        - if dots.is_some() {
            36.
        } else if pin {
            28.
        } else {
            8.
        };
    let words = nav::level(s, nav::title(look, &name, active))
        .w(wide)
        .absolute(NAME + indent, (ROW - 20.) / 2.);
    item = item.child(fade.on(words));
    if pin {
        let ink = if active && look.edge.is_some() {
            nav::lit(look)
        } else {
            look.ink3
        };
        let pin = Icon::Pin.element(14., ink).absolute(WIDE - 22., 13.);
        let pin = if dots.is_some() {
            pin.group_opacity(1., 0.)
        } else {
            pin
        };
        item = item.child(fade.on(pin));
    }
    item.children(dots.map(|dots| fade.on(dots)))
}

fn menu_entry(s: &State, place: &Place, link: bool) -> Option<(Entry, bool)> {
    if !link {
        let (_, entry, pin) = sidebar_row(s, place)?;
        return Some((entry.clone(), pin));
    }
    Some((Entry::new(Kind::Playlist, "LM", s.tr("Liked songs")), false))
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Pick {
    Play,
    Shuffle,
    Open,
    Radio,
    Next,
    Enqueue,
    Add,
    CopyAll,
    Copy,
    Pin,
    Folder,
    Unpin,
    Rename,
    Delete,
    Remove,
}

fn context_menu(s: &State) -> Option<El> {
    use Pick::*;
    let menu = s.home.shortcuts.sidebar_menu.as_ref()?;
    let (place, liked, at) = (&menu.place, menu.link, menu.at);
    let (entry, pin) = menu_entry(s, place, liked)?;
    let owner = edit_rows(s, place);
    let check = menu.check.as_ref();
    if let Some(owned) = owner {
        let _ = menu.owned.set(owned);
    }
    let commands = menu.owned.get().copied().or_else(|| {
        // The disk row chooses the layout only. Until the live answer
        // arrives, each command keeps its place but cannot be used.
        let id = &entry.id;
        if entry.kind != Kind::Playlist || account_playlist(id) || podcast_playlist(id) {
            return None;
        }
        Some(s.home.listed(id)?.owned)
    });
    let t = &s.theme;
    let label = match entry.kind {
        Kind::Album => s.tr("Album menu"),
        Kind::Artist => s.tr("Artist menu"),
        Kind::Playlist => s.tr("Playlist menu"),
    };
    let mut caption = col()
        .min_w(0.)
        .grow(1.)
        .child(title(t, &entry.title, 14.).help_when_truncated(&entry.title));
    if !entry.subtitle.is_empty() {
        caption = caption.child(ui::line(&plain(&entry.subtitle), 12., 400., t.dim));
    }
    let trigger = if liked {
        "liked-songs".to_owned()
    } else {
        row_key(sidebar_list(s), &entry)
    };
    let divider = || menu::line(&s.look);
    let mut menu = menu::menu(&s.look, "sidebar-menu", &label, &trigger, 256.)
        .anchored_rect_fit([at.x, at.y, 0., 0.], Side::Right, Align::Start, 0.)
        .modal(true, |s: &mut State| {
            s.home.shortcuts.dismiss_sidebar_menu()
        })
        .modal_wheel_outside(true)
        .child(
            row()
                .h(56.)
                .gap(12.)
                .px(8.)
                .center_y()
                .child(if liked {
                    row()
                        .size(40., 40.)
                        .center()
                        .radius(4.)
                        .fill(t.hover)
                        .child(Icon::Like.element(20., t.dim))
                } else {
                    let corner = if entry.kind == Kind::Artist { 20. } else { 4. };
                    entry_art(s, &entry, 40., corner)
                })
                .child(caption),
        )
        .child(divider());
    let action = |pick, key: &'static str, name: String, icon: Icon| {
        let source = s.source();
        let place = place.clone();
        let face = || icon.element(20., s.look.ink2);
        let row = menu::Row {
            face: Some(&face),
            ..menu::Row::default()
        };
        menu::item(&s.look, Say::new(key, &name), row).on_press(
            move |s: &mut State, tx: &mut Tx| {
                if same_login(s, &source)
                    && !crate::account::pending(s)
                    && s.home
                        .shortcuts
                        .sidebar_menu
                        .as_ref()
                        .is_some_and(|menu| menu.place == place && menu.link == liked)
                    && let Some((entry, pinned)) = menu_entry(s, &place, liked)
                {
                    s.home.shortcuts.dismiss_sidebar_menu();
                    match pick {
                        Play | Shuffle => play(s, place.clone(), pick == Shuffle),
                        Open => browse::open_place(s, place.clone()),
                        Folder => folders::move_menu(
                            s,
                            Surface::Sidebar,
                            Arc::from([entry.id.clone()]),
                            row_key(sidebar_list(s), &entry),
                            Some(at),
                        ),
                        Pin if !pinned => change(s, entry, Command::Pin),
                        Unpin if pinned => change(s, entry, Command::Unpin),
                        CopyAll => copy_all(s, tx, source.clone(), &entry),
                        Radio | Next | Enqueue | Copy => playlist_action(s, tx, &entry, pick),
                        Rename | Delete => playlists::sidebar_edit(s, &entry.id, pick == Delete),
                        Remove if s.home.web_playlist(&entry.id) => {
                            if matches!(s.home.sidebar_playlist(&entry.id), Some((_, false))) {
                                let item = s.home.shortcuts.card_of(&entry);
                                browse::remove(s, vec![item], tx);
                            }
                        }
                        Remove => playlists::sidebar_remove(s, &entry.id),
                        Add => {
                            let card = s.home.shortcuts.card_of(&entry);
                            menus::many(s, source.clone(), vec![card], menus::Many::Add);
                        }
                        _ => {}
                    }
                }
            },
        )
    };
    let player = !s.following();
    if player {
        menu = menu
            .child(action(Play, "sidebar-play", s.tr("Play"), Icon::Play))
            .child(action(
                Shuffle,
                "sidebar-shuffle",
                s.tr("Shuffle"),
                Icon::Shuffle,
            ));
    }
    let copy_all =
        (player && entry.kind == Kind::Playlist && !podcast_playlist(&entry.id)).then(|| {
            let name = s.tr("Copy to a new playlist…");
            action(CopyAll, "sidebar-copy-all", name, Icon::Copy)
        });
    if entry.kind == Kind::Playlist {
        if player {
            if !liked && !podcast_playlist(&entry.id) {
                menu = menu.child(action(
                    Radio,
                    "sidebar-radio",
                    s.tr("Start radio"),
                    Icon::Radio,
                ));
            }
            menu = menu
                .child(divider())
                .child(action(Next, "sidebar-next", s.tr("Play next"), Icon::Next))
                .child(action(
                    Enqueue,
                    "sidebar-enqueue",
                    s.tr("Add to queue"),
                    Icon::Queue,
                ))
                .child(divider());
        }
        if liked || !account_playlist(&entry.id) {
            menu = menu.child(action(Copy, "sidebar-copy", s.tr("Copy link"), Icon::Open));
        }
        if liked {
            return Some(menu::scrolling(menu.children(copy_all)));
        }
    } else {
        let go = if entry.kind == Kind::Album {
            s.tr("Go to album")
        } else {
            s.tr("Go to artist")
        };
        menu = menu
            .child(action(Open, "sidebar-open", go, Icon::Open))
            .child(divider());
    }
    // Its songs go where they can also be dragged.
    if !podcast_playlist(&entry.id) {
        let name = s.tr("Add to playlist");
        menu = menu.child(action(Add, "sidebar-add", name, Icon::Plus));
    }
    menu = menu.children(copy_all);
    if entry.kind == Kind::Playlist && folders::offered(s, &entry.id) {
        menu = menu.child(action(
            Folder,
            "sidebar-folder",
            folders::move_label(s, Surface::Sidebar, std::slice::from_ref(&entry.id)),
            Icon::Folder,
        ));
    }
    menu = menu.child(if pin {
        action(Unpin, "sidebar-unpin", s.tr("Unpin"), Icon::Pin)
    } else {
        action(Pin, "sidebar-pin", s.tr("Pin"), Icon::Pin)
    });
    if let Some(owned) = commands {
        let edit = |pick, key, name, icon| {
            let row = action(pick, key, name, icon);
            if owner == Some(owned) {
                return row;
            }
            let why = if owner.is_some() {
                s.tr("Reopen the menu to see the current options.")
            } else if playlists::editing(s, &entry.id) {
                browse::wait(s)
            } else if s.home.web_playlist(&entry.id) {
                browse::OwnerCheck::reason(s, check)
            } else {
                s.tr("Waiting for your library to refresh.")
            };
            row.aria_disabled(true)
                .opacity(0.5)
                .help(why.as_str())
                .description(why)
        };
        menu = menu.child(divider());
        menu = if owned {
            menu.child(edit(
                Rename,
                "sidebar-rename",
                s.tr("Rename…"),
                Icon::Rename,
            ))
            .child(edit(
                Delete,
                "sidebar-delete",
                s.tr("Delete…"),
                Icon::Delete,
            ))
        } else {
            let name = s.tr("Remove from library");
            let entry = edit(Remove, "sidebar-remove", name, Icon::Remove);
            menu.child(if browse::removes(s) {
                let entry = entry.aria_disabled(true).opacity(0.5);
                entry.description(browse::wait(s))
            } else {
                entry
            })
        };
    }
    Some(menu::scrolling(menu))
}

fn copy_all(s: &mut State, tx: &mut Tx, source: Arc<Source>, entry: &Entry) {
    if let HomeItem::Playlist(list) = s.home.shortcuts.card_of(entry) {
        playlists::copy::ask(s, tx, source, list, (None, false));
    }
}

pub(super) fn playlist_action(s: &mut State, tx: &mut Tx, entry: &Entry, pick: Pick) {
    let Place::Playlist(id) = entry.place() else {
        return;
    };
    let source = s.source();
    let liked = id.0 == "LM";
    if !same_login(s, &source) || crate::account::pending(s) || !(liked || entry.valid()) {
        return;
    }
    if pick == Pick::Copy {
        if !cfg!(feature = "probe") && (liked || !account_playlist(&id.0)) {
            tx.copy_then(
                share_link(&Link::Playlist(id)),
                |s: &mut State, result, _| {
                    s.copied(
                        result.is_ok(),
                        /* tr */ "Link copied",
                        /* tr */ "Couldn't copy the link.",
                    );
                },
            );
        }
        return;
    }
    if s.following() {
        crate::rooms::blocked_pick(s);
        return;
    }
    let catalog = &s.transport.catalog;
    if pick == Pick::Radio {
        if liked || podcast_playlist(&id.0) {
            return;
        }
        let token = catalog.request_play();
        let title = entry.title.clone();
        let from = PlayingFrom::named(s.tr("{} radio").replace("{}", &entry.title));
        menus::request(
            s,
            source.clone(),
            move |src| async move { src.playlist_radio_page(&id).await },
            move |s, result| {
                if !same_login(s, &source)
                    || !s.transport.catalog.still_wanted(token)
                    || s.following()
                {
                    return;
                }
                match result {
                    Ok(page) if !page.tracks.is_empty() => {
                        s.edit_queue(
                            QueueAction::RadioFrom {
                                page,
                                start: 0,
                                from,
                            },
                            source,
                        );
                    }
                    Ok(_) => s.tell(s.tr("This playlist has no radio")),
                    Err(e) => s.tell(menus::failed(
                        s,
                        &title,
                        tr!("Couldn't start the radio."),
                        &e,
                    )),
                }
            },
        );
        return;
    }
    if !matches!(pick, Pick::Next | Pick::Enqueue) {
        return;
    }
    let queue = catalog.play_id();
    let title = plain(&entry.title).into_owned();
    let show = s.browse.saved_shows.card(&id.0).cloned();
    menus::request(
        s,
        source.clone(),
        move |src| async move {
            match show {
                Some(card) => src.playlist_card(&card).await,
                None => src.playlist(&id).await,
            }
        },
        move |s, result| {
            let catalog = &s.transport.catalog;
            if !same_login(s, &source) || catalog.play_id() != queue || s.following() {
                return;
            }
            match result {
                Ok(mut p) => {
                    catalog.drop_removed(
                        &p.summary.id,
                        &mut p.tracks,
                        &mut p.entries,
                        &mut p.added,
                    );
                    if p.tracks.is_empty() {
                        let message = Message::of(title, tr!("No songs yet"));
                        s.tell(message.glyph(Glyph::Note));
                        return;
                    }
                    let action = if pick == Pick::Next {
                        QueueAction::PlayNextAll(p.tracks)
                    } else {
                        QueueAction::Enqueue(p.tracks)
                    };
                    messages::queue(s, action, Some(&title), &[], source);
                }
                Err(e) => s.tell(menus::failed(
                    s,
                    &title,
                    tr!("Couldn't load the playlist."),
                    &e,
                )),
            }
        },
    );
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn sidebar_fetches_an_unvisited_tab_and_folds_without_losing_its_rows() {
    use rune::{Env, Runtime, tooling::HeadlessScopeGuard};
    use std::time::{Duration, Instant};

    const RAIL: f32 = 48.;
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("home", true).unwrap();
    let slot = Kind::Album as usize;
    s.home.shortcuts.refreshed[slot] = false;
    s.home.shortcuts.stored.library[slot].clear();
    refresh(&mut s);
    assert!(s.home.shortcuts.sidebar_rows[slot].is_empty());
    let mut rt = Runtime::new(
        s,
        |s, cx| {
            let width = cx.window_size().0;
            let fold = Fold::still(s, width != WIDE);
            col()
                .w_full()
                .h_full()
                .children(sidebar_head(s, &fold).map(|head| head.h(50.)))
                .child(sidebar(s, SidebarRows::new(&fold), Some(400.)))
        },
        (WIDE, 234.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    assert!(rt.find("sidebar-artists").is_some());
    assert!(rt.find_by_role("tablist", "Library").is_ok());
    rt.click("sidebar-albums");
    let deadline = Instant::now() + Duration::from_secs(5);
    while rt.state.home.shortcuts.sidebar_fetching[slot] {
        assert!(Instant::now() < deadline, "waiting for demo albums");
        std::thread::park_timeout(Duration::from_millis(2));
        rt.update(|s, _| {
            s.drain();
        });
    }
    rt.frame(0.);
    let first = sidebar_key(&rt.state, Kind::Album as usize, 0);
    assert_eq!(rt.find(&first), Some((WIDE / 2., 70.)));
    rt.set_viewport((RAIL, 234.), 1.);
    rt.frame(0.);
    assert!(rt.find("sidebar-playlists").is_none());
    assert_eq!(rt.find(&first), Some((RAIL / 2., ROW / 2.)));
    rt.click(&first);
    assert_eq!(rt.state.page, Page::List);
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn sidebar_menu_is_scoped_to_its_visit_and_login() {
    use rune::{Key, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    let s = crate::probe::start("home-returning", true).unwrap();
    let mut rt = crate::browse::tests::window(s, (1280., 800.));
    let first = sidebar_key(&rt.state, Kind::Playlist as usize, 0);
    rt.update(|_, tx| tx.focus(&first, true));
    rt.frame(0.);
    rt.key(Key::ContextMenu.into());
    rt.key_up(Key::ContextMenu.into());
    rt.frame(0.);
    assert!(rt.find("sidebar-pin").is_some());
    rt.update(|s, _| s.navigate(Page::Explore));
    rt.frame(0.);
    assert!(rt.state.home.shortcuts.sidebar_menu.is_none());
    assert!(rt.find("sidebar-pin").is_none());
    let (x, y) = rt.find(&first).unwrap();
    rt.pointer_down(x, y);
    rt.state.transport.catalog.set(Source::Unreachable);
    rt.pointer_up(x, y);
    rt.frame(0.);
    assert_eq!(rt.state.page, Page::Explore);
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn the_saved_playlist_menu_follows_the_first_reply_in_place() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("home-returning", true).unwrap();
    let HomeItem::Playlist(saved) = Entry::new(Kind::Playlist, "PLsaved", "Saved").item() else {
        unreachable!()
    };
    let dir = tempfile::tempdir().unwrap();
    let cache = LibraryCache::new(&featherplay_store::Paths::from_home(dir.path()));
    cache.save("2", LibraryList::Playlists, &[&saved]).unwrap();
    let sc = &mut s.home.shortcuts;
    sc.playlists.clear();
    sc.stored = Stored::load(&cache, "2");
    sc.order_sidebar(0);
    let mut rt = crate::browse::tests::still(s, (1280., 800.));
    let (x, y) = rt.find("sidebar-row-0-playlist:PLsaved").unwrap();
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.25);
    assert!(rt.find("sidebar-menu").is_some());
    let disabled = |rt: &rune::Runtime<State>| {
        rt.accessibility_tree()
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some("sidebar-remove"))
            .map(|(_, n)| n.is_disabled())
    };
    let before = disabled(&rt);
    crate::probe::press(&mut rt, rune::Key::End);
    rt.update(|s, _| s.home.playlist_cards(&[HomeItem::Playlist(saved)], true));
    rt.frame(0.25);
    assert_eq!((before, disabled(&rt)), (Some(true), Some(false)));
    assert_eq!(rt.presented_focus_key(), Some("sidebar-remove"));
    assert!(rt.find("sidebar-delete").is_none());
}
