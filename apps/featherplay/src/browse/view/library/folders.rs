//! Folder tiles occupy the first slots of Playlists. A real card always
//! keeps its original catalogue index, including during search and selection.
use super::*;
use featherplay_core::text::{folded, holds};
use featherplay_store::folders::{AccountFolders, Folder, bare_playlist_id};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const HERE: Surface = Surface::Library;

#[derive(Default)]
pub(super) struct Grouping {
    data: Arc<AccountFolders>,
    draft: bool,
    tiles: Vec<(String, Folder)>,
    covers: HashMap<String, usize>,
}

impl Grouping {
    pub(super) fn count(&self) -> usize {
        self.data.len()
    }
}

pub(crate) fn folders_changed(
    s: &mut State,
    data: Arc<AccountFolders>,
    draft: bool,
    moved: Option<&Subject>,
) {
    let update = move |s: &mut State| {
        let b = &mut s.browse;
        b.shelf.grouping.data = data;
        b.shelf.grouping.draft = draft;
        if b.shelf.playlists && b.tab == Tab::Playlists {
            b.reorder();
        }
    };
    if s.browse.tab == Tab::Playlists {
        rearrange(s, moved, update);
    } else {
        update(s);
    }
}

impl Browse {
    pub(in crate::browse) fn has_folders(&self) -> bool {
        self.shelf.playlists && self.tab == Tab::Playlists && !self.shelf.grouping.data.is_empty()
    }

    pub(crate) fn finding_folders(&self) -> bool {
        self.order.finding || !self.order.find.text.is_empty()
    }

    pub(crate) fn manual_folders(&self) -> bool {
        !self.order.finding
            && self.order.find.text.is_empty()
            && self.order.sort == PlaylistSort::Custom
    }

    pub(crate) fn can_file(&self, id: &str) -> bool {
        matches!(self.tab, Tab::All | Tab::Playlists)
            && self.cards_here().contains(bare_playlist_id(id))
    }

    pub(crate) fn folder_member(&self, id: &str) -> bool {
        self.shelf.grouping.covers.contains_key(id)
    }

    pub(in crate::browse) fn arrange_folders(&mut self) {
        let group = &mut self.shelf.grouping;
        group.tiles.clear();
        group.covers.clear();
        if !self.shelf.playlists || self.tab != Tab::Playlists || self.content.all {
            return;
        }
        if let Some(id) = &self.shelf.folder
            && group.data.folder(id).is_none()
        {
            self.shelf.folder = None;
        }
        if group.data.is_empty() && !group.draft {
            return;
        }
        let items = match self.content.groups.first().map(|g| &g.rows) {
            Some(Rows::Cards(items)) => items.as_slice(),
            _ => &[],
        };
        let ids: Vec<_> = items
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let id = bare_playlist_id(card_id(item)).to_owned();
                group.covers.insert(id.clone(), i);
                id
            })
            .collect();
        let layout = group.data.layout(&[], &ids);
        let order = &mut self.order;
        let finding = order.finding || !order.find.text.is_empty();
        let inside = self.shelf.folder.as_ref().filter(|_| !finding);
        if !finding {
            let ids = match inside.and_then(|id| layout.folders.iter().find(|f| f.id == *id)) {
                Some(folder) => &folder.playlists,
                None => &layout.unfoldered,
            };
            let shown = ids.iter().filter_map(|id| group.covers.get(id).copied());
            if let Some(sorted) = &mut order.shown {
                let allowed: HashSet<_> = shown.collect();
                sorted.retain(|i| allowed.contains(i));
            } else {
                order.shown = Some(shown.collect());
            }
        }
        if inside.is_some() {
            return;
        }
        let words = featherplay_controller::playlist_tools::words(&order.find.text);
        group.tiles = layout
            .folders
            .into_iter()
            .filter(|f| words.iter().all(|w| holds(&f.name, w)))
            .map(|f| (HERE.key(&f.id), f))
            .collect();
        if order.sort == PlaylistSort::Title {
            group.tiles.sort_by(|(_, a), (_, b)| {
                let order_by = folded(&a.name).cmp(folded(&b.name));
                if order.direction == SortDirection::Descending {
                    order_by.reverse()
                } else {
                    order_by
                }
            });
        }
    }
}

pub(in crate::browse::view) fn prefix(b: &Browse, group: usize) -> usize {
    if group != 0 || b.tab != Tab::Playlists {
        return 0;
    }
    let g = &b.shelf.grouping;
    g.tiles.len() + usize::from(g.draft)
}

pub(super) fn key_at(b: &Browse, group: usize, slot: usize) -> Option<&str> {
    if slot >= prefix(b, group) {
        return None;
    }
    let g = &b.shelf.grouping;
    if g.draft && slot == 0 {
        return Some("library-folder-draft");
    }
    Some(&g.tiles[slot - usize::from(g.draft)].0)
}

pub(super) fn focus_key(b: &Browse, (group, slot): At) -> Option<String> {
    if let Some(key) = key_at(b, group, slot) {
        return Some(key.to_owned());
    }
    Some(card_key(item_at(b, group, slot)?.1))
}

pub(super) fn inside(s: &State) -> Option<&Folder> {
    let b = &s.browse;
    if b.tab != Tab::Playlists || b.order.finding || !b.order.find.text.is_empty() {
        return None;
    }
    local::get(s, b.shelf.folder.as_ref()?)
}

pub(crate) fn prepare_folder(s: &mut State, tx: &mut Tx, id: Option<&FolderId>) {
    if s.browse.tab != Tab::Playlists {
        choose(s, Tab::Playlists, tx);
    }
    let b = &mut s.browse;
    b.order.find.clear();
    b.order.finding = false;
    b.shelf.folder = None;
    b.shelf.picks = Default::default();
    b.reorder();
    if let Some(id) = id {
        if let Some(i) = s
            .browse
            .shelf
            .grouping
            .tiles
            .iter()
            .position(|(_, f)| f.id == *id)
        {
            show(s, (0, i), tx);
        }
    } else {
        to_start(s, tx);
    }
}

pub(in crate::browse::view) fn leave_folder(s: &mut State, tx: &mut Tx) -> bool {
    if inside(s).is_none() || s.browse.order.open.is_some() || tx.focus_within("queue-panel") {
        return false;
    }
    enter(s, tx, None);
    true
}

fn enter(s: &mut State, tx: &mut Tx, id: Option<FolderId>) {
    if !s.library_live() || id.as_ref().is_some_and(|id| local::get(s, id).is_none()) {
        return;
    }
    local::dismiss(s);
    let b = &mut s.browse;
    let before = std::mem::replace(&mut b.shelf.folder, id);
    let opening = b.shelf.folder.is_some();
    b.order.finding = false;
    b.order.find.clear();
    b.shelf.at = None;
    b.shelf.picks = Default::default();
    b.shelf.coming.turn(if opening { 1. } else { -1. });
    b.reorder();
    to_start(s, tx);
    if opening {
        tx.focus_when_shown("folder-back", tx.focus_visible());
    } else if let Some(i) = s
        .browse
        .shelf
        .grouping
        .tiles
        .iter()
        .position(|(_, f)| Some(&f.id) == before.as_ref())
    {
        show(s, (0, i), tx);
    }
}

pub(super) fn breadcrumb(s: &State, folder: &Folder, width: f32) -> El {
    let name = s.tr("Playlists");
    let label = plain(&folder.name);
    let room = (width - 4. * 36.).max(40.);
    let wide = slots::wide(&name, Type::Button.style(), 8.) + 32.;
    let back = tool(
        &s.look,
        Say::new("folder-back", &name),
        Glyph::Back,
        (room > wide + 66.).then_some(&name),
        false,
    )
    .on_press(|s: &mut State, tx: &mut Tx| enter(s, tx, None));
    let base = row()
        .key("folder-path")
        .h(40.)
        .w(room)
        .gap(8.)
        .radius(10.)
        .center_y()
        .child(back)
        .child(
            say(&label, Type::LongSongTitle, s.look.ink)
                .shrink()
                .help_when_truncated(label.as_ref()),
        );
    home::folder_target(
        s,
        base,
        "folder-path",
        HERE,
        Subject::Outside,
        None,
        |_, _, _| (),
    )
}

pub(super) fn empty(s: &State, f: &Folder, m: &Measure) -> El {
    let id = f.id.clone();
    let action = s
        .home
        .folder_choices()
        .any(|(id, _)| local::offered(s, id))
        .then(|| {
            home::act(s, "folder-fill", "Add playlists")
                .on_press(move |s: &mut State| local::add(s, HERE, &id, "folder-fill"))
        });
    let text = s.tr("Drag a playlist here or choose one from Library.");
    let page = home::quiet_page(
        s,
        Glyph::Folder,
        [&s.tr("Empty folder"), &text],
        action,
        m.grid,
    );
    home::folder_target(
        s,
        page.key("empty-folder"),
        "empty-folder",
        HERE,
        Subject::Folder(f.id.clone()),
        None,
        |_, _, _| (),
    )
}

pub(super) fn tile(s: &State, m: &Measure, slot: usize, key: &str) -> El {
    let look = &s.look;
    let g = &s.browse.shelf.grouping;
    let folder = slot
        .checked_sub(usize::from(g.draft))
        .map(|i| &g.tiles[i].1);
    let name = folder.map(|f| plain(&f.name)).unwrap_or_default();
    let picture = if m.list {
        row()
            .size(40., 40.)
            .radius(6.)
            .fill(look.raised)
            .border(1., look.hair)
            .center()
            .child(Glyph::Folder.el(22., look.ink2))
    } else {
        sleeve(s, m.card, folder)
    };
    if folder.is_none() || local::editing(s, HERE, folder.map(|f| &f.id)) {
        return if m.list {
            row()
                .h(m.down)
                .w(m.grid)
                .ml(space::ROW_REACH)
                .gap(12.)
                .center_y()
                .child(picture)
                .child(local::editor(s, m.grid - 52.))
        } else {
            col()
                .w(m.card)
                .gap(4.)
                .child(picture)
                .child(local::editor(s, m.card))
        };
    }
    let folder = folder.unwrap();
    let n = folder.playlists.len();
    let count = if n == 0 {
        s.tr("Empty folder")
    } else {
        trn!("{n} playlist" | "{n} playlists" % n)
    };
    let title = Line::of(&name, &Sought::of(s).words);
    let text = say(&name, Type::RowTitle, look.ink)
        .help_when_truncated(name.as_ref())
        .a11y_hidden();
    let text = list::lit(look, text, &title.found);
    let by = say(&count, Type::SecondLine, look.ink2)
        .help_when_truncated(&count)
        .a11y_hidden();
    let [press, keys, extra, menu] = std::array::from_fn(|_| folder.id.clone());
    let more = list::over(
        Say::new(&format!("more-{key}"), &s.tr("Folder options")),
        32.,
        if m.list {
            Color::TRANSPARENT
        } else {
            look.float
        },
        look.ink,
        Glyph::More,
    )
    .group_opacity(0., 1.)
    .hover_fill(look.tone_hover)
    .on_press(move |s: &mut State| local::options(s, HERE, &extra, None));
    let hover = motion::fade(motion::HOVER);
    let base = target(look, Say::new(key, &name), m.list)
        .description(&count)
        .hover_group()
        .hover_motion(hover, hover)
        .justify_start();
    let base = if m.list {
        base.w(m.grid + 2. * space::ROW_REACH)
            .h(m.down)
            .radius(radius::ROW)
            .px(space::ROW_REACH)
            .hover(look.hover)
            .gap(12.)
            .child(picture)
            .child(col().grow(1.).min_w(0.).child(text).child(by))
            .child(more)
    } else {
        base.size(m.card, m.card_height())
            .radius(radius::cover(m.card))
            .items_start()
            .child(
                col()
                    .w(m.card)
                    .child(picture)
                    .child(col().w_full().pt(10.).gap(2.).child(text).child(by)),
            )
            .child(more.absolute(m.card - 39., 7.))
    };
    let focus = key.to_owned();
    let popup = move |s: &mut State, at: rune::PointerPress, _: &mut Tx| {
        local::options(s, HERE, &menu, Some(at))
    };
    let item = base
        .on_press(move |s: &mut State, tx: &mut Tx| {
            if !tx.key_repeat() {
                enter(s, tx, Some(press.clone()))
            }
        })
        .on_secondary_press(popup.clone())
        .on_focus_change(move |s: &mut State, on, tx| {
            if on {
                s.browse.shelf.at = Some(((0, slot), focus.clone()));
            }
            tx.live_only();
        })
        .on_key_preview(move |s: &mut State, event: &KeyEvent, tx: &mut Tx| {
            local::key(s, HERE, &keys, event, tx)
        });
    let item = if s.browse.manual_folders() {
        local::lift(item, key, &folder.id)
    } else {
        item
    };
    home::folder_target(
        s,
        item,
        key,
        HERE,
        Subject::Folder(folder.id.clone()),
        (!m.list).then_some(m.card),
        popup,
    )
}

/// A tab cut into the back, two tilted covers and a lip over both. Keep all
/// measurements proportional to the surrounding covers at every card size.
fn sleeve(s: &State, side: f32, folder: Option<&Folder>) -> El {
    static BACK: rune::Icon = rune::Icon {
        name: "folder-back-card",
        view: 100.,
        body: r#"<path fill="currentColor" d="M12 31Q12 25 18 25H40L47 33H88V76Q88 82 82 82H18Q12 82 12 76Z"/>"#,
    };
    let look = &s.look;
    // Rune mixes in linear light. A dark sleeve needs much less ink to
    // keep the two covers brighter than the lip.
    let dark = s.theme.dark;
    let ink = look.raised.mix(look.ink2, if dark { 0.11 } else { 0.32 });
    let mut tile = el()
        .size(side, side)
        .radius(radius::cover(side))
        .fill(look.raised)
        .border(1., look.hair)
        .child(rune::icon(&BACK, side).color(ink).inert());
    if let Some(folder) = folder
        && let Some(Rows::Cards(items)) = s.browse.content.groups.first().map(|g| &g.rows)
    {
        let size = side * 0.37;
        for (id, (x, y, angle)) in folder
            .playlists
            .iter()
            .zip([(0.18, 0.32, -8_f32), (0.42, 0.30, 8.)])
        {
            let Some(item) = s
                .browse
                .shelf
                .grouping
                .covers
                .get(id)
                .and_then(|i| items.get(*i))
            else {
                continue;
            };
            let art = art(s, item, size, Frame::Square);
            let art = el()
                .size(size, size)
                .radius(0.09 * size)
                .shadow(1., 5., Color::BLACK.alpha(0.22))
                .child(art)
                .absolute(x * side, y * side)
                .rotate(angle.to_radians())
                .inert();
            tile = tile.child(if s.wheel.reduced.get() {
                art
            } else {
                art.origin(0.5, 1.).group_scale(1.12)
            });
        }
    }
    let front = look.raised.mix(look.ink2, if dark { 0.16 } else { 0.46 });
    let lip = el()
        .absolute(0.12 * side, 0.46 * side)
        .size(0.76 * side, 0.36 * side)
        .radius(0.06 * side)
        .fill(front)
        .gradient(
            front.mix(Color::WHITE, if dark { 0.03 } else { 0.10 }),
            front,
        )
        .border(1., Color::WHITE.alpha(0.08))
        .shadow(4., 8., Color::BLACK.alpha(0.12))
        .inert();
    tile.child(lip)
}

/// Reproducible long shelf for the offscreen probe and pointer tests.
#[cfg(feature = "probe")]
pub(crate) fn preview_folders(s: &mut State) -> Result<(), String> {
    use featherplay_store::{LibraryList, SidebarKind};
    let demo = s
        .transport
        .catalog
        .fixtures()
        .ok_or("Missing demo catalogue")?;
    let lists = demo.library_playlists().map_err(|e| e.to_string())?;
    let titles = [
        "Oxbow",
        "Weather station",
        "Tangerine sky",
        "The last tram",
        "Flight mode",
        "Café Lento",
        "Out past the dunes",
        "Rosewood",
        "Salt flats",
        "Thin ice",
    ];
    let cards: Vec<_> = lists
        .into_iter()
        .cycle()
        .take(60)
        .enumerate()
        .map(|(i, mut p)| {
            p.id.0 = format!("PLfolder{i}");
            p.owned = matches!(i, 0 | 6);
            p.title = titles.get(i).map_or_else(
                || format!("Sunday selections {i}"),
                |title| title.to_string(),
            );
            HomeItem::Playlist(p)
        })
        .collect();
    if cards.is_empty() {
        return Err("Missing demo playlists".into());
    }
    s.settings.card_size = CardSize::Large;
    s.settings.sidebar_short = false;
    s.settings.sidebar_kind = SidebarKind::Playlists;
    home::library(&mut s.home, &cards, LibraryList::Playlists);
    home::pin_card(s, &cards[3], true);
    s.messages.hush();
    let b = &mut s.browse;
    b.tab = Tab::Playlists;
    b.content = data::Content::single(Rows::Cards(cards));
    b.reorder();
    local::preview(s);
    Ok(())
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn an_empty_then_partial_library_keeps_the_folder_and_its_unseen_members() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("folders", true).unwrap();
    let saved = local::list(&s)[0].clone();
    let Rows::Cards(cards) = &s.browse.content.groups[0].rows else {
        unreachable!()
    };
    let one = cards[1].clone();
    s.browse.content = data::Content::default();
    s.browse.reorder();
    let mut rt = crate::browse::tests::still(s, (480., 600.));
    rt.click(&HERE.key(&saved.id));
    rt.frame(0.005);
    rt.frame(0.25);
    assert!(rt.find("empty-folder").is_some());
    rt.update(move |s, _| {
        s.browse.content = data::Content::single(Rows::Cards(vec![one]));
        s.browse.content.partial = true;
        s.browse.reorder();
    });
    rt.frame(0.25);
    assert!(rt.find("empty-folder").is_none());
    assert!(rt.find("card-PLfolder1").is_some());
    assert!(rt.find("card-PLfolder0").is_none());
    assert_eq!(local::get(&rt.state, &saved.id), Some(&saved));
}
