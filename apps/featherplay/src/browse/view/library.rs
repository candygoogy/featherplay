//! The Library: a shelf that keeps its place, and the album saved last beside
//! it. When a different number of cards fits, the first whole card stays put.
mod folders;
use crate::folders::{self as local, Place as Surface, Subject};
use featherplay_store::folders::FolderId;
#[cfg(feature = "probe")]
pub(crate) use folders::preview_folders;
pub(crate) use folders::{folders_changed, prepare_folder};
pub(super) use folders::{leave_folder, prefix};
use std::cell::Cell;
use std::rc::Rc;

use featherplay_controller::controller::{AccountAction, Action as PlayerAction, Change};
use featherplay_core::model::Track;
use featherplay_core::text::plain;
use featherplay_core::{tr, trn};
use featherplay_store::CardSize;
use featherplay_ytm::HomeItem;
use rune::{Align, Color, El, GridSection, GridSectionItem, Key, KeyEvent, Mods, Tx, col, el, row};

use super::super::data::card_id;
use super::super::marks::{Line, Sought};
use super::super::{Browse, Fill, Open, Rows, ahead, podcast_playlist, select_library};
use super::picks::{self, At, Picks};
use super::{
    Action, ApiError, Pick, PlaylistSort, SortDirection, State, Tab, can_find, data, empty_groups,
    failure, letters, play_all, removal, reorder, retry, rows,
};
use crate::home::{self, Trouble};
use crate::playing;
use crate::ui::parts::dropdown;
use crate::ui::parts::glide::{Glide, Places};
use crate::ui::parts::list::{self, Card, Frame, tool};
use crate::ui::parts::pop::Aimed as _;
use crate::ui::parts::{Can, Glyph, Inks, Say, button, choice, felt, say, slots, target};
use crate::ui::size::Class;
use crate::ui::tokens::{Type, height, radius, space};
use crate::ui::{motion, scroll};
use crate::{Page, carry};

/// The title's room, and that of the tools under it.
const TITLE: f32 = height::PAGE_TITLE + space::TOOL_GAP;
pub(super) const TOOLS: f32 = height::LIST_HEAD;
const UNDER_TOOLS: f32 = space::TOOL_GAP;
/// The album saved last, as a line over the tools of a narrow window.
const LEAD: f32 = 72.;
/// The name of a kind in All, down to its covers.
const HEAD: f32 = 38.;
const SONGS_HEAD: f32 = 48.;
/// The least that is left to the field to find in.
const FIELD: f32 = 260.;
/// From a card's words to the next row.
const DOWN: f32 = 22.;
/// Rows of a kind in All, as cards and as a list.
const ROWS: usize = 2;
const LINES: usize = 5;

const ALBUMS: usize = 1;

/// What the window leaves the Library. The shell is the one place that says so.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct Room {
    pub window: (f32, f32),
    /// The page's text, as wide as it is now.
    pub width: f32,
    /// What the sidebar takes while the song is open,
    pub rail: f32,
    /// and what the song or Up next takes at the right.
    pub right: f32,
}

/// A card or song and its distance below the top of the viewport.
#[derive(Clone)]
pub(in crate::browse) struct Bookmark {
    at: At,
    id: String,
    y: f32,
}

impl Bookmark {
    /// A reply can shift the item, even beyond the rows shown in All.
    /// For a repeated song, take the occurrence nearest its previous slot.
    fn locate(&self, b: &Browse, blocks: &[Block]) -> Option<At> {
        let (group, slot) = self.at;
        let same = |slot| id_at(b, (group, slot)) == Some(self.id.as_str());
        if same(slot) {
            return Some(self.at);
        }
        let block = blocks.iter().find(|block| block.group == group)?;
        let found = (0..block.total)
            .filter(|&i| same(i))
            .min_by_key(|i| i.abs_diff(slot))?;
        Some((group, found))
    }
}

#[derive(Default)]
pub(crate) struct Shelf {
    pub(in crate::browse) playlists: bool,
    pub(crate) folder: Option<FolderId>,
    grouping: folders::Grouping,
    pub(crate) room: Cell<Room>,
    /// How high a page is between the title bar and the player bar.
    pub(crate) clear: Cell<f32>,
    /// Longest unfiltered shelf at the last complete read, shared by All and Albums.
    longest: Cell<Option<usize>>,
    /// How far the page is scrolled.
    top: Rc<Cell<f32>>,
    /// The last grid drawn. A reply does not change its dimensions.
    measured: Rc<Cell<Option<Measure>>>,
    /// Original card and the offset expected after our own layout changes.
    kept: Rc<Cell<Option<(Bookmark, f32)>>>,
    /// Where it goes with the next frame, so that what is in sight stays.
    to: Cell<Option<f32>>,
    /// What stands above the results, including the tools of a playlist.
    lead: f32,
    /// The visit and the side the cover last mounted on.
    cover: Option<(u64, bool)>,
    /// Whether the kinds stand in a row, or behind one button.
    tabs: Cell<bool>,
    /// The card with the focus, and where it was when the focus came.
    at: Option<(At, String)>,
    pub(crate) coming: super::coming::Coming,
    pub(in crate::browse) picks: Picks,
    pub(in crate::browse) letters: letters::Letters,
    pub(in crate::browse) glide: Glide,
}

impl Shelf {
    /// A different kind, filter or sort starts a new list.
    pub(in crate::browse) fn reset_place(&self) {
        self.measured.set(None);
        self.kept.set(None);
    }

    /// Another page.
    pub(in crate::browse) fn leave(&mut self) {
        self.reset_place();
        self.picks = Picks::default();
        self.glide = Glide::default();
    }

    /// The field to find in comes out, also over the tools of what is picked.
    pub(in crate::browse) fn seeks(&mut self) {
        self.picks.seeking = self.picks.any();
    }
}

impl Shelf {
    /// The cover mounts under a different parent when it changes sides.
    /// Record the move here because the view can run twice before it mounts.
    pub(super) fn header(head: El, visit: u64, gap_below: Option<f32>) -> El {
        head.key(format!("browse-cover-{visit}"))
            .on_mount(move |s: &mut State, tx| {
                let stacked = gap_below.is_some();
                let shelf = &mut s.browse.shelf;
                let previous = shelf.cover.replace((visit, stacked));
                let top = shelf.top.get();
                if previous == Some((visit, !stacked)) && top > 0. {
                    // Place the results from the new layout, clamped to either end.
                    tx.scroll_key_to("browse-results", shelf.lead - top);
                }
                tx.live_only();
            })
            .on_layout_tx(move |s: &mut State, [_, _, _, high], tx| {
                // Only a stacked header takes space above the results.
                s.browse.shelf.lead = s.class().lead() + gap_below.map_or(0., |gap| high + gap);
                tx.live_only();
            })
    }

    pub(super) fn follow(&self, page: El) -> El {
        let top = self.top.clone();
        page.chain_scroll_offset(move |pos| top.set(pos.offset[1]))
    }

    /// The next list starts at its first row, and its tools don't move.
    pub(super) fn to_first(&self) {
        self.to.set(Some(self.top.get().min(self.lead)));
    }

    /// Several answers can come before a frame.
    fn next_top(&self) -> f32 {
        self.to.get().unwrap_or(self.top.get())
    }
}

/// The measures of the page for one window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Measure {
    pub class: Class,
    /// The page, and the shelf on it.
    page: f32,
    pub grid: f32,
    /// From the grid to what is beside it, and how wide that is.
    gut: f32,
    aside: f32,
    /// Between cards, across.
    gap: f32,
    pub cols: usize,
    card: f32,
    /// A row of the grid, down to the next one.
    pub down: f32,
    tools: f32,
    list: bool,
    pub tall: f32,
}

/// Rows stand at a multiple of this height, in an `f32`. With any fraction, the
/// rows that stay mounted land a rounding error away once the first row passes
/// 1,024, 2,048 or 4,096 points, and Rune draws every card anew in that frame.
fn row_step(height: f32) -> f32 {
    (height * 64.).ceil() / 64.
}

impl Measure {
    pub(super) fn of(s: &State) -> Self {
        let no_albums = s.browse.content.all
            && s.browse
                .content
                .groups
                .get(ALBUMS)
                .is_some_and(|group| group.fill.known() && group.rows.len() == 0);
        let mut m = Self::new(
            s.browse.shelf.room.get(),
            s.class(),
            s.browse.tab,
            (!s.settings.library_list_view).then_some(s.settings.card_size),
            lead(s) || awaits_lead(s),
            no_albums,
        );
        m.tools += crate::imports::high(s);
        // Measure in cards so a resize or a change of card size still takes effect.
        if m.class == Class::ExtraWide && m.aside > 0. && !m.list && lead(s) && !late_album(s) {
            let used = longest(&s.browse);
            if used < m.cols {
                let width = (m.card + m.gap) * used as f32 - m.gap;
                // Leave room for the tools beside the album.
                m.grid = m.grid.min(width.max(960.));
                let fit = ((m.grid + m.gap) / (m.card + m.gap)).floor() as usize;
                m.cols = fit.max(used);
            }
        }
        m
    }

    fn new(
        room: Room,
        class: Class,
        tab: Tab,
        size: Option<CardSize>,
        lead: bool,
        no_albums: bool,
    ) -> Self {
        let (window, tall) = room.window;
        let narrow = class == Class::Narrow;
        let gut = if class == Class::Medium { 32. } else { 40. };
        let reserved = window - room.rail - room.right - 2. * class.inset();
        // Reserve Last added while albums load so a late reply never moves
        // the grid. If it cannot fit beside Up next, use the whole page.
        let albums = matches!(tab, Tab::All | Tab::Albums) && !no_albums && !narrow;
        let page = if size.is_none() || tab.songs() {
            room.width.min(crate::ui::size::SONG_COLUMN)
        } else {
            room.width
        }
        .floor()
        .max(1.);
        let grid = if albums && room.width - reserved - gut >= 160. {
            reserved.floor().clamp(1., page)
        } else {
            page
        };
        let aside = if albums {
            (room.width - grid - gut).min(440.)
        } else {
            0.
        };
        let gap = if class < Class::Wide { 16. } else { 20. };
        let want = match size {
            Some(CardSize::Compact) if class == Class::Medium => 84.,
            Some(CardSize::Compact) => 104.,
            Some(CardSize::Large) if window >= 1920. => 208.,
            Some(CardSize::Large) => 172.,
            _ if class == Class::ExtraWide => 140.,
            _ => 124.,
        };
        let cols = ((grid + gap) / (want + gap)).round().max(2.);
        // Keep the fraction at every width. Rounding down at 1200 can
        // shorten the last row while the window is getting wider.
        let card = ((grid - gap * (cols - 1.)) / cols).max(1.);
        let list = size.is_none();
        Self {
            class,
            page,
            grid,
            gut,
            aside: if aside < 160. { 0. } else { aside.floor() },
            gap,
            cols: if list { 1 } else { cols as usize },
            card,
            down: if list {
                height::SONG
            } else {
                row_step(card + list::card_text(tab == Tab::Artists) + DOWN)
            },
            tools: class.title_lead() + TITLE + if narrow && lead { LEAD } else { 0. },
            list,
            tall,
        }
    }

    fn card_height(&self) -> f32 {
        if self.list {
            self.down
        } else {
            self.down - DOWN
        }
    }

    /// What All shows of one kind.
    pub(super) fn part(&self) -> usize {
        if self.list { LINES } else { ROWS * self.cols }
    }

    /// How wide words stand where there are no cards: beside the album saved
    /// last, or over the whole page.
    fn words(&self, lead: bool) -> f32 {
        if lead { self.grid } else { self.page }
    }

    pub(super) fn body(&self) -> f32 {
        self.tools + TOOLS + UNDER_TOOLS
    }
}

/// A refresh marks even the lists on screen as waiting. Keep their previous
/// measure until the last reply, or start with any rows read from disk.
fn longest(b: &Browse) -> usize {
    let groups = &b.content.groups;
    let waiting = if b.content.all {
        groups.iter().any(|g| g.fill.pending())
    } else {
        b.task.is_some()
    };
    if waiting && let Some(last) = b.shelf.longest.get() {
        return last;
    }
    let kept = b.kept.iter().filter(|(tab, _)| Tab::SHELVES.contains(tab));
    let count = groups
        .iter()
        .map(|g| g.rows.len())
        .chain(kept.map(|(_, rows)| rows.len()))
        .max()
        .unwrap_or_default();
    if !waiting {
        b.shelf.longest.set(Some(count));
    }
    count
}

/// One kind with cards on the shelf.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Block {
    group: usize,
    shown: usize,
    total: usize,
}

fn blocks(s: &State, m: &Measure) -> Vec<Block> {
    let b = &s.browse;
    let mut found = Vec::new();
    for (group, g) in b.content.groups.iter().enumerate() {
        let total = match b.order.sections.get(group) {
            Some(shown) => shown.len(),
            None => b.order.shown.as_ref().map_or(g.rows.len(), Vec::len),
        };
        // An empty reply can arrive before the previous order is rebuilt.
        let total = total.min(g.rows.len()) + folders::prefix(b, group);
        let shown = if b.content.all {
            total.min(m.part())
        } else {
            total
        };
        if shown != 0 {
            found.push(Block {
                group,
                shown,
                total,
            });
        }
    }
    if b.content.groups.is_empty() && folders::prefix(b, 0) > 0 {
        let total = folders::prefix(b, 0);
        found.push(Block {
            group: 0,
            shown: total,
            total,
        });
    }
    if b.content.all {
        let seen = b.order.first_seen.get();
        found.sort_by_key(|block| match seen[block.group] {
            0 => u8::MAX,
            rank => rank,
        });
    }
    found
}

fn id_at(b: &Browse, (group, slot): At) -> Option<&str> {
    if b.tab.songs() {
        let tracks = b.content.groups.get(group)?.rows.tracks()?;
        Some(&tracks.get(b.order.index(slot)?)?.id.0)
    } else {
        folders::key_at(b, group, slot).or_else(|| Some(card_id(item_at(b, group, slot)?.1)))
    }
}

/// Where a card or song begins, from the top of the page.
fn place(s: &State, m: &Measure, blocks: &[Block], (group, slot): (usize, usize)) -> f32 {
    if s.browse.tab.songs() {
        return m.body() + song_head(s, m).height + slot as f32 * height::SONG;
    }
    let head = if s.browse.content.all { HEAD } else { 0. };
    let mut y = m.body();
    for block in blocks {
        y += head;
        if block.group == group {
            return y + (slot / m.cols) as f32 * m.down;
        }
        y += block.shown.div_ceil(m.cols) as f32 * m.down;
    }
    y
}

#[cfg(all(test, feature = "probe"))]
thread_local! {
    /// How often all of them were gone through.
    pub(super) static WALKS: Cell<usize> = const { Cell::new(0) };
}

/// Every card that stands on the shelf, in its order.
pub(super) fn cards(s: &State) -> Vec<(At, &HomeItem)> {
    #[cfg(all(test, feature = "probe"))]
    WALKS.set(WALKS.get() + 1);
    let b = &s.browse;
    let blocks = blocks(s, &Measure::of(s));
    let of = |block: &Block| {
        let group = block.group;
        (0..block.shown)
            .filter_map(move |slot| Some(((group, slot), item_at(b, group, slot)?.1)))
            .collect::<Vec<_>>()
    };
    blocks.iter().flat_map(of).collect()
}

/// A song's row with the focus.
pub(super) const SONG: &str = "browse-row-0-";

/// Every song that stands there in its order, with its place in the list.
pub(super) fn tracks(s: &State) -> Vec<(usize, &Track)> {
    let b = &s.browse;
    let list = b.content.groups.first().and_then(|g| g.rows.tracks());
    let Some(list) = list else {
        return Vec::new();
    };
    let shown = b.order.shown.as_ref().map_or(list.len(), Vec::len);
    let index = (0..shown).filter_map(|slot| b.order.index(slot));
    index.filter_map(|i| Some((i, list.get(i)?))).collect()
}

/// Bring a song into sight with the focus on it.
pub(super) fn show_song(s: &mut State, index: usize, tx: &mut Tx) {
    s.wheel.stop();
    tx.scroll_into_view(format!("{}-0-{index}", s.browse.generation));
    tx.focus_when_shown(format!("{SONG}{index}"), true);
}

/// The cards in sight, and the names of the kinds, once the page stands at `top`.
fn places(s: &State, top: f32) -> Places {
    let m = Measure::of(s);
    let blocks = blocks(s, &m);
    let mut found = Places::new();
    for block in &blocks {
        let y = place(s, &m, &blocks, (block.group, 0)) - top;
        if s.browse.content.all {
            found.insert(head_key(block.group), [0., y]);
        }
        for slot in 0..block.shown {
            let y = y + (slot / m.cols) as f32 * m.down;
            if y >= m.tall {
                break;
            }
            if y + m.down > 0.
                && let Some(id) = id_at(&s.browse, (block.group, slot))
            {
                let x = (slot % m.cols) as f32 * (m.card + m.gap);
                found.insert(id.to_owned(), [x, y]);
            }
        }
    }
    found
}

/// Where the card with the focus is now. The list may have changed under it.
pub(super) fn here(s: &State) -> Option<At> {
    let (at, id) = s.browse.shelf.at.as_ref()?;
    let same = |at| id_at(&s.browse, at) == Some(id);
    if same(*at) {
        return Some(*at);
    }
    blocks(s, &Measure::of(s)).iter().find_map(|block| {
        (0..block.shown)
            .map(|i| (block.group, i))
            .find(|&at| same(at))
    })
}

/// Change what stands on the shelf, and let the cards in sight go there.
/// `top` is where the page stands afterwards.
fn moved(s: &mut State, top: f32, change: impl FnOnce(&mut State)) {
    let old = places(s, s.browse.shelf.top.get());
    change(s);
    let new = places(s, top);
    s.browse.shelf.glide.go(&old, &new);
}

/// The library has changed: the others close up, or make room, and what is in
/// sight keeps its place.
pub(super) fn changes(s: &mut State, change: impl FnOnce(&mut State)) {
    rearrange(s, None, change);
}

fn rearrange(s: &mut State, moved: Option<&Subject>, change: impl FnOnce(&mut State)) {
    if s.library() != Page::Library || s.hidden {
        return change(s);
    }
    let seen = in_sight(s);
    let mut old = places(s, s.browse.shelf.top.get());
    change(s);
    hold(s, &seen);
    let new = places(s, s.browse.shelf.next_top());
    if let Some(what) = moved {
        let landed = match what {
            Subject::Folder(id) => Surface::Library.key(id),
            Subject::Playlist(id) => id.clone(),
            Subject::Outside => String::new(),
        };
        // A card changing lines would sweep diagonally through a whole row.
        old.retain(|id, from| {
            new.get(id).is_some_and(|to| {
                from == to || (*id != landed && (from[0] == to[0] || from[1] == to[1]))
            })
        });
    }
    s.browse.shelf.glide.go(&old, &new);
}

/// The cards in sight before an answer changes the list.
pub(in crate::browse) fn stands(s: &State) -> Places {
    places(s, s.browse.shelf.next_top())
}

/// After it, they go to where they are now, unless none of them was there.
pub(in crate::browse) fn makes_room(s: &mut State, old: &Places) {
    let new = stands(s);
    if *old != new && !s.hidden && old.keys().any(|name| new.contains_key(name)) {
        s.browse.shelf.glide.go(old, &new);
    }
}

/// Bring a card into sight with the focus on it.
pub(super) fn show(s: &State, at: At, tx: &mut Tx) {
    let Some(key) = folders::focus_key(&s.browse, at) else {
        return;
    };
    let m = Measure::of(s);
    let y = place(s, &m, &blocks(s, &m), at);
    let top = s.browse.shelf.top.get();
    let (up, low) = letters::window(s, &m);
    let high = m.card_height();
    let to = if y < top + up {
        Some(y - up)
    } else if y + high > top + low {
        Some(y + high - low)
    } else {
        None
    };
    if let Some(to) = to {
        tx.scroll_to_instant(crate::scene::list(s), 0., to.max(0.));
    }
    tx.focus_when_shown(key, true);
}

/// Keep the same card until the listener scrolls, even if a shorter shelf
/// temporarily hides it. Reposition only when its row actually moved.
fn reflow(s: &State, m: &Measure, now: &[Block]) -> Option<El> {
    let b = &s.browse;
    let shelf = &b.shelf;
    let old = shelf.measured.get()?;
    if old == *m {
        return None;
    }
    let mut mark = shelf
        .kept
        .take()
        .map(|(mark, _)| mark)
        .or_else(|| visible(s, &old).into_iter().next())?;
    let Some((group, slot)) = mark.locate(b, now) else {
        shelf.kept.set(Some((mark, shelf.next_top())));
        return None;
    };
    mark.at = (group, slot);
    let block = now.iter().find(|block| block.group == group)?;
    let at = (group, slot.min(block.shown - 1));
    let bottom = m.tall - crate::chrome::HEIGHT - m.class.foot();
    // If even one whole card cannot fit, keep the visible part in place.
    let last = bottom - m.card_height();
    let y = if last >= TOOLS {
        mark.y.min(last)
    } else {
        mark.y
    };
    let to = place(s, m, now, at) - y;
    shelf.kept.set(Some((mark, to)));
    if (to - shelf.next_top()).abs() < 0.1 {
        return None;
    }
    let key = format!("{group}-{}", folders::focus_key(b, at)?);
    // Rune may build a layout more than once before drawing it.
    // Mount one scroll request for the layout that gets drawn.
    let name = format!("library-place-{}-{}-{}-{bottom}", m.cols, m.down, m.tools);
    Some(
        el().key(name)
            .absolute(0., 0.)
            .size(0., 0.)
            .on_mount(move |s: &mut State, tx| {
                s.wheel.stop();
                tx.scroll_key_to(key.clone(), y);
                tx.live_only();
            }),
    )
}

/// Start with the first whole row under the tools, even while the title
/// is still partly visible. An unscrolled page stays at the very top.
fn visible(s: &State, m: &Measure) -> Vec<Bookmark> {
    let b = &s.browse;
    let top = b.shelf.next_top();
    if top <= 0. {
        return Vec::new();
    }
    let (cols, down) = if b.tab.songs() {
        (1, height::SONG)
    } else {
        (m.cols, m.down)
    };
    let mut found = Vec::new();
    let blocks = blocks(s, m);
    for block in &blocks {
        let start = place(s, m, &blocks, (block.group, 0)) - top;
        let first = ((TOOLS - 0.01 - start) / down).ceil().max(0.) as usize;
        for slot in first * cols..block.shown {
            let y = start + (slot / cols) as f32 * down;
            if y >= m.tall {
                return found;
            }
            let at = (block.group, slot);
            if let Some(id) = id_at(b, at) {
                found.push(Bookmark {
                    at,
                    id: id.to_owned(),
                    y,
                });
            }
        }
    }
    found
}

/// What is in sight before an answer changes the list.
pub(in crate::browse) fn in_sight(s: &State) -> Vec<Bookmark> {
    visible(s, &Measure::of(s))
}

/// After it, the first of these that is still there stays where it was.
pub(in crate::browse) fn hold(s: &State, seen: &[Bookmark]) {
    let shelf = &s.browse.shelf;
    let Some(mut mark) = shelf
        .kept
        .take()
        .map(|(mark, _)| mark)
        .or_else(|| seen.first().cloned())
    else {
        return;
    };
    let m = Measure::of(s);
    let now = blocks(s, &m);
    // Fall back to the first surviving neighbor for this reply only.
    // The original card may return with the next batch.
    let first = mark.locate(&s.browse, &now).map(|at| {
        mark.at = at;
        (at, mark.y)
    });
    let others = seen
        .iter()
        .filter_map(|item| Some((item.locate(&s.browse, &now)?, item.y)));
    let moved = first.into_iter().chain(others).find_map(|(at, y)| {
        let block = now.iter().find(|block| block.group == at.0)?;
        (at.1 < block.shown).then(|| place(s, &m, &now, at) - y)
    });
    if let Some(to) = moved.filter(|to| (to - shelf.next_top()).abs() >= 0.1) {
        shelf.to.set(Some(to));
    }
    shelf.kept.set(Some((mark, shelf.next_top())));
}

/// Goes there in the frame that shows the new list.
pub(super) fn poll_top(s: &mut State, tx: &mut Tx) {
    if let Some(to) = s.browse.shelf.to.take()
        && matches!(s.library(), Page::Library | Page::List)
    {
        s.wheel.stop();
        tx.scroll_to_instant(crate::scene::list(s), 0., to.max(0.));
    }
}

pub(crate) fn sorts(tab: Tab, sort: PlaylistSort) -> bool {
    match sort {
        PlaylistSort::Custom | PlaylistSort::Title => true,
        PlaylistSort::Artist => tab == Tab::Albums || tab.songs(),
        PlaylistSort::DateAdded => tab == Tab::Albums,
    }
}

type Order = (PlaylistSort, SortDirection, &'static str);

fn orders(tab: Tab) -> Vec<Order> {
    use PlaylistSort::*;
    use SortDirection::*;
    // The service has no such order for playlists, and says nothing of theirs.
    let own = if matches!(tab, Tab::All | Tab::Playlists) {
        "Default"
    } else {
        /* tr */
        "Recent first"
    };
    [
        (Custom, Ascending, own),
        (Title, Ascending, "A to Z"),
        (Title, Descending, "Z to A"),
        (Artist, Ascending, /* tr */ "By artist"),
        (DateAdded, Ascending, /* tr */ "Newest first"),
    ]
    .into_iter()
    .filter(|&(sort, ..)| sorts(tab, sort))
    .collect()
}

const KINDS: [(Tab, &str, &str); 6] = [
    (Tab::All, "library-all", /* tr */ "All"),
    (Tab::Playlists, "library-playlists", "Playlists"),
    (Tab::Albums, "library-albums", "Albums"),
    (Tab::Artists, "library-artists", "Artists"),
    (Tab::Liked, "library-songs", "Songs"),
    (Tab::Podcasts, "library-podcasts", "Podcasts"),
];

const TABS: [Tab; 7] = [
    Tab::All,
    Tab::Playlists,
    Tab::Albums,
    Tab::Artists,
    Tab::Liked,
    Tab::Songs,
    Tab::Podcasts,
];

fn chosen(s: &State, kind: Tab) -> bool {
    s.browse.tab == kind || (kind == Tab::Liked && s.browse.tab == Tab::Songs)
}

const SIZES: [(Option<CardSize>, &str); 4] = [
    (None, /* tr */ "List"),
    (Some(CardSize::Compact), /* tr */ "Small"),
    (Some(CardSize::Standard), /* tr */ "Medium"),
    (Some(CardSize::Large), "Large"),
];

/// Another list under the same tools: from its start, with the tools where
/// they are.
fn to_start(s: &mut State, tx: &mut Tx) {
    s.wheel.stop();
    s.browse.shelf.reset_place();
    s.browse.shelf.to.set(None);
    tx.scroll_to_instant(crate::scene::list(s), 0., start(s));
}

fn start(s: &State) -> f32 {
    s.browse.shelf.top.get().min(Measure::of(s).tools)
}

fn choose(s: &mut State, tab: Tab, tx: &mut Tx) {
    s.browse.order.open = None;
    local::dismiss(s);
    let old = s.browse.tab;
    select_library(s, tab);
    if old != tab {
        let place = |tab| TABS.iter().position(|&t| t == tab);
        let side = if place(tab) > place(old) { 1. } else { -1. };
        s.browse.shelf.coming.turn(side);
        s.browse.shelf.at = None;
        to_start(s, tx);
    }
}

/// The whole of a kind, with the words that were looked for in All.
fn show_all(s: &mut State, tab: Tab, tx: &mut Tx) {
    let find = std::mem::take(&mut s.browse.order.find);
    let finding = s.browse.order.finding;
    choose(s, tab, tx);
    s.browse.order.find = find;
    s.browse.order.finding = finding;
    reorder(s);
}

fn pick_size(s: &mut State, size: Option<CardSize>) {
    let set = |s: &mut State, change| s.send(PlayerAction::Account(AccountAction::Set(change)));
    if let Some(size) = size
        && s.settings.card_size != size
    {
        if !set(s, Change::CardSize(size)) {
            return;
        }
        s.settings.card_size = size;
    }
    let list = size.is_none();
    if list != s.settings.library_list_view && set(s, Change::LibraryListView(list)) {
        s.settings.library_list_view = list;
    }
    // Cards of another size come in as another kind does, but from no side.
    s.browse.shelf.coming.turn(0.);
}

fn close_find(s: &mut State, tx: &mut Tx) {
    let filtered = !s.browse.order.find.text.is_empty();
    s.browse.order.find.clear();
    s.browse.order.finding = false;
    reorder(s);
    if filtered {
        to_start(s, tx);
    }
    let picks = &mut s.browse.shelf.picks;
    picks.seeking = false;
    let next = if picks.any() {
        "picked-clear"
    } else {
        "library-find"
    };
    tx.focus_when_shown(next, tx.focus_visible());
}

pub(super) fn view(s: &State, width: f32, gutter: f32) -> El {
    let look = &s.look;
    // Only the order actually drawn counts. A batch of replies in the same
    // frame starts in the usual tab order, regardless of worker scheduling.
    let b = &s.browse;
    if b.content.all {
        let mut seen = b.order.first_seen.get();
        let rank = seen.iter().max().copied().unwrap_or_default() + 1;
        for (at, group) in seen.iter_mut().zip(&b.content.groups) {
            if *at == 0 && group.rows.len() != 0 {
                *at = rank;
            }
        }
        b.order.first_seen.set(seen);
    }
    let m = Measure::of(s);
    let top = s.browse.shelf.top.clone();
    let measured = b.shelf.measured.clone();
    let kept = b.shelf.kept.clone();
    let name = s.tr("Library");
    let title = row().w_full().h(TITLE).items_start().child(
        say(&name, Type::PageTitle, look.ink)
            .role("heading")
            .label(name.as_str()),
    );
    let page = s
        .home
        .hold_folder(scroll(&format!("browse-{}", s.browse.visit)))
        .w(width + 2. * gutter)
        .mx(-gutter)
        .px(gutter)
        .pb(14.)
        // What is new comes in at the top, and is seen there.
        .scroll_anchor_off_top()
        .chain_scroll_offset(move |pos| {
            let previous = top.replace(pos.offset[1]);
            let reflow = measured.replace(Some(m)) != Some(m);
            if let Some((mark, to)) = kept.take() {
                // Rune places the key at its actual drawn row, including grid
                // rounding. A reply alone always requests an exact offset.
                let by_key = reflow && (to - previous).abs() >= 0.1;
                if by_key || (pos.offset[1] - to.clamp(0., pos.max[1])).abs() < 0.1 {
                    kept.set(Some((mark, pos.offset[1])));
                }
            }
        })
        .child(title)
        .children(crate::imports::line(s));
    let mut page = letters::follow(s, page);
    if !can_find(s) {
        page = page.child(away(s).mt(space::PAGE_GAP - space::TOOL_GAP));
        return col().w_full().grow(1.).min_h(0.).child(page);
    }
    if m.tools > m.class.title_lead() + TITLE + crate::imports::high(s) {
        page = page.child(line(s, &m).key("album-lead"));
    }
    // A short list keeps the room that the tools were scrolled up by.
    let least = if s.browse.shelf.top.get() > 0. {
        m.tall - crate::chrome::HEIGHT - m.class.foot() - 22.
    } else {
        0.
    };
    let left = col()
        .key("library-shelf")
        .w(m.words(lead(s)))
        .min_h(least)
        .child(tools(s, &m))
        .child(s.browse.shelf.coming.body(body(s, &m)));
    // The album's line can arrive above it. Its key keeps the focus in the tools.
    let mut wide = row().key("library-wide").w_full().items_start().child(left);
    if m.aside > 0. && lead(s) {
        // It has no height of its own. Rune would keep a card with the focus
        // clear of all of it, although it is beside the cards.
        let aside = s.browse.shelf.coming.aside(aside(s, &m).absolute(0., 0.));
        let held = el().w(m.aside).h(0.).ml(m.gut).child(aside);
        wide = wide.child(held.sticky_top(0.));
    }
    let mut view = col().w_full().grow(1.).min_h(0.).child(page.child(wide));
    view = view
        .children(letters::rail(s, &m))
        .children(letters::word(s, &m));
    if let Some(open) = s.browse.order.open {
        view = view.portal("home-popup", options(s, &m, open));
    }
    if let Some(menu) = local::popup(s, Surface::Library) {
        view = view.portal("home-popup", menu);
    }
    if let Some(menu) = crate::imports::plus_menu(s) {
        view = view.portal("home-popup", menu);
    }
    view
}

/// Lists to go between, over the ground that they share, and how wide they are.
fn tabs(
    s: &State,
    key: &str,
    room: f32,
    of: &[(Tab, &str, String)],
    on: Option<usize>,
) -> (El, f32) {
    let still = s.wheel.reduced.get();
    let names: Vec<_> = of.iter().map(|(_, _, name)| name.as_str()).collect();
    let chips = choice::Chips {
        key,
        names: &names,
        chosen: on,
        tab: true,
        room,
        still,
    };
    let base = row().ml(-space::TAB_REACH);
    let row = choice::chips(&s.look, base, &chips, |i| {
        let (tab, key, name) = &of[i];
        let tab = *tab;
        target(&s.look, Say::new(key, name), false)
            .on_press(move |s: &mut State, tx: &mut Tx| choose(s, tab, tx))
    });
    let wide =
        |name: &&str| crate::ui::figures::wide(name, Type::RowTitle) + 2. * space::TAB_REACH + 4.;
    (row, names.iter().map(wide).sum::<f32>() - 4.)
}

fn tools(s: &State, m: &Measure) -> El {
    let look = &s.look;
    let b = &s.browse;
    let finding = b.order.finding || !b.order.find.text.is_empty();
    let inside = folders::inside(s);
    let kinds = tabs(
        s,
        "library-kind",
        f32::INFINITY,
        &KINDS.map(|(tab, key, label)| (tab, key, s.tr(label))),
        KINDS.iter().position(|k| chosen(s, k.0)),
    );
    // Over a page with nothing on its shelves they end where its words and covers do.
    let width = if empty_groups(s) && !b.loading() {
        m.words(lead(s))
    } else {
        m.grid
    };
    // Beside the tabs stand up to four round tools.
    let fits = kinds.1 - space::TAB_REACH + 4. * 36. <= width;
    b.shelf.tabs.set(fits);
    let mut bar = row()
        .key("library-tools")
        .w(width)
        .h(TOOLS)
        .center_y()
        .sticky_top(0.);
    if b.shelf.picks.seeking {
        return bar.child(find(s));
    }
    if b.shelf.picks.any() {
        return bar.child(picks::tools(s, m));
    }
    // What stands at the left, for the room that the order's name has.
    let mut taken = if finding {
        FIELD
    } else {
        kinds.1 - space::TAB_REACH
    };
    bar = bar.child(if finding {
        find(s)
    } else if let Some(folder) = inside {
        taken = width;
        folders::breadcrumb(s, folder, width)
    } else if fits {
        kinds.0
    } else {
        let label = KINDS.iter().find(|k| chosen(s, k.0)).map_or("All", |k| k.2);
        let name = s.tr(label);
        taken = dropdown::width(&name);
        let open = b.order.open == Some(Open::Kinds);
        let button = dropdown::trigger(s, Say::new("library-kinds", &name), &name, width, open);
        dropdown::opens(button, |s, _| s.browse.order.open = Some(Open::Kinds))
    });
    // The field takes the free room up to its own width, and this the rest.
    bar = bar.child(el().grow(if finding { 0.001 } else { 1. }));
    let opens = |glyph, key, name: &str, word: Option<&str>, open: Open| {
        let expanded = b.order.open == Some(open);
        let say = Say::new(key, name);
        let button = match word {
            Some(word) => dropdown::trigger(s, say, word, width, expanded),
            None => dropdown::compact(s, say, glyph, expanded),
        };
        dropdown::opens(button, move |s, _| s.browse.order.open = Some(open))
    };
    if !finding {
        let name = s.tr("Find in this list");
        bar = bar.child(
            tool(
                look,
                Say::new("library-find", &name).hint("Ctrl F"),
                Glyph::Search,
                None,
                false,
            )
            .on_press(|s: &mut State, tx: &mut Tx| {
                super::super::open_find(s);
                tx.focus("browse-find", false);
            }),
        );
    }
    let now = orders(b.tab)
        .into_iter()
        .find(|&(sort, dir, _)| sort == b.order.sort && dir == b.order.direction);
    let word = s.tr(now.map_or("Default", |o| o.2));
    let round = [!finding, !b.tab.songs(), s.signed_in];
    let round = 36. * round.into_iter().filter(|there| *there).count() as f32;
    let worded = dropdown::width(&word);
    if b.tab == Tab::Podcasts && fits && !finding && !empty_groups(s) {
        let find = s.tr("Find podcasts");
        let button = slots::wide(&find, Type::Button.style(), 8.) + 28.;
        if taken + round + worded + button + 16. <= width {
            let action = tool(
                look,
                Say::new("library-find-podcasts", &find),
                Glyph::Microphone,
                Some(&find),
                false,
            )
            .on_press(crate::search::find_podcasts);
            bar = bar.child(motion::answers(action, s.wheel.reduced.get()));
        }
    }
    let name = s.tr("Sort by");
    bar = bar.child(
        opens(
            Glyph::Sort,
            "browse-sort",
            &name,
            (taken + round + worded + 16. <= width).then_some(word.as_str()),
            Open::Sort,
        )
        .a11y_value(&word),
    );
    if !b.tab.songs() {
        let glyph = if m.list { Glyph::Rows } else { Glyph::Grid };
        let name = s.tr("Card size");
        bar = bar.child(opens(glyph, "library-size", &name, None, Open::Size));
    }
    if let Some(folder) = inside {
        let id = folder.id.clone();
        let name = s.tr("Folder options");
        bar = bar.child(
            tool(
                look,
                Say::new("folder-tools", &name),
                Glyph::More,
                None,
                false,
            )
            .on_press(move |s: &mut State| local::options(s, Surface::Library, &id, None)),
        );
    } else if s.signed_in {
        let name = s.tr("Create or import");
        bar = bar.child(
            tool(
                look,
                Say::new("library-create", &name),
                Glyph::Plus,
                None,
                crate::imports::plus_open(s),
            )
            .expanded(crate::imports::plus_open(s))
            .on_press(crate::imports::plus),
        );
    }
    // Over them, for as long as a second click may follow.
    if b.shelf.picks.shut() {
        let cover = el().absolute(0., 0.).size(width, TOOLS);
        bar = bar.child(cover.hit().on_press(|_: &mut State| ()));
    }
    bar
}

fn find(s: &State) -> El {
    let look = &s.look;
    let b = &s.browse;
    let name = s.tr(match b.tab {
        Tab::All => "Find in your library",
        Tab::Playlists => "Find in playlists",
        Tab::Albums => "Find in albums",
        Tab::Artists => "Find in artists",
        Tab::Songs | Tab::Liked => "Find in songs",
        Tab::Podcasts => "Find in podcasts",
    });
    // How many of all are found stands beside the cross, once there are words.
    let found = (!b.order.find.text.trim().is_empty()).then(|| {
        let all: usize = b.content.groups.iter().map(|g| g.rows.len()).sum();
        let found = match &b.order.shown {
            Some(shown) => shown.len(),
            None => b.order.sections.iter().map(Vec::len).sum(),
        };
        let n = if b.tab == Tab::Playlists {
            b.shelf.grouping.count()
        } else {
            0
        };
        tr!("{} of {}", found + folders::prefix(b, 0), all + n)
    });
    let count = found.as_deref();
    let taken = count.map_or(0., |said| crate::ui::figures::wide(said, Type::Time) + 8.);
    let field = choice::field(
        look,
        Say::new("browse-find", &name),
        &b.order.find,
        &name,
        None,
    )
    .w_full()
    .h(36.)
    .py(8.)
    .pl(36.)
    .pr(36. + taken)
    .radius(radius::control(36.))
    .on_edit(|s: &mut State| &mut s.browse.order.find)
    .on_input_change(|s: &mut State, tx: &mut Tx| {
        reorder(s);
        to_start(s, tx);
    })
    .on_input_key(|s: &mut State, event: &KeyEvent, tx: &mut Tx| {
        if !event.mods.is_empty() || s.browse.order.find.is_composing() {
            return false;
        }
        match event.key {
            Key::Escape => close_find(s, tx),
            Key::Down | Key::Enter => {
                let Some(key) = first_key(s) else {
                    return event.key == Key::Enter;
                };
                tx.focus_when_shown(key, true);
            }
            _ => return false,
        }
        true
    });
    let mut end = row()
        .absolute(0., 0.)
        .w_full()
        .h(36.)
        .pr(3.)
        .gap(4.)
        .center_y();
    end = end.child(el().grow(1.));
    if let Some(said) = count {
        end = end.child(crate::ui::figures::label(said, Type::Time, look.ink2));
    }
    let close = s.tr("Close");
    let end = end.child(
        button::round(
            look,
            Inks::plain(look),
            button::Spot::Head,
            Say::new("browse-clear", &close),
            Glyph::Close,
            button::On::Never,
        )
        .on_press(close_find),
    );
    el().grow(1.)
        .max_w(380.)
        .min_w(0.)
        .h(36.)
        .on_focus_within_change(|s: &mut State, within, _| {
            // The tools of what is picked come back in its place.
            if !within {
                s.browse.shelf.picks.seeking = false;
            }
        })
        .child(field)
        .child(Glyph::Search.el(18., look.ink2).absolute(12., 9.))
        .child(end)
}

fn first_key(s: &State) -> Option<String> {
    let b = &s.browse;
    let block = blocks(s, &Measure::of(s)).into_iter().next()?;
    if !b.tab.songs() {
        return folders::focus_key(b, (block.group, 0));
    }
    let index = b.order.index_in(block.group, 0)?;
    match &b.content.groups.get(block.group)?.rows {
        Rows::Cards(items) => items.get(index).map(card_key),
        _ => Some(format!("{SONG}{index}")),
    }
}

/// What a line of the open menu does.
type Act = Box<dyn Fn(&mut State, &mut Tx)>;

fn options(s: &State, m: &Measure, open: Open) -> El {
    let look = &s.look;
    let generation = s.browse.generation;
    let (key, label, side) = match open {
        Open::Kinds => ("library-kinds-menu", "Library", Align::Start),
        Open::Sort => ("browse-sort-menu", "Sort by", Align::End),
        Open::Size => ("library-size-menu", "Card size", Align::End),
    };
    let mut list =
        dropdown::List::new(&format!("{key}-rows"), dropdown::MAX_WIDTH, "menuitemradio");
    let mut add = |key: &str, label: &'static str, on: bool, act: Act| {
        let name = s.tr(label);
        list.add(look, Say::new(key, &name), key, "", on, move |s, tx| {
            if s.browse.generation == generation && s.browse.order.open == Some(open) {
                s.browse.order.open = None;
                act(s, tx);
            }
        });
    };
    match open {
        Open::Kinds => {
            for (tab, key, label) in KINDS {
                let act = move |s: &mut State, tx: &mut Tx| choose(s, tab, tx);
                add(key, label, chosen(s, tab), Box::new(act));
            }
        }
        Open::Sort => {
            for (sort, dir, label) in orders(s.browse.tab) {
                let order = &s.browse.order;
                let on = order.sort == sort && order.direction == dir;
                let act = move |s: &mut State, tx: &mut Tx| {
                    moved(s, start(s), |s| {
                        s.browse.order.sort = sort;
                        s.browse.order.direction = dir;
                        reorder(s);
                    });
                    to_start(s, tx);
                };
                add(
                    &format!("library-{sort:?}-{dir:?}"),
                    label,
                    on,
                    Box::new(act),
                );
            }
        }
        Open::Size => {
            for (size, label) in SIZES {
                let on = if m.list {
                    size.is_none()
                } else {
                    size == Some(s.settings.card_size)
                };
                let act = move |s: &mut State, _: &mut Tx| pick_size(s, size);
                add(&format!("library-view-{label}"), label, on, Box::new(act));
            }
        }
    }
    list.show(s, key, &s.tr(label), side, "menu", super::close_sort)
}

/// What stands there instead of a shelf.
fn note(s: &State, of: Glyph, title: &'static str, line: &'static str, action: El) -> El {
    let width = Measure::of(s).words(lead(s));
    home::quiet_page(s, of, [&s.tr(title), &s.tr(line)], Some(action), width)
}

/// The same, with some of Home's music under it.
fn with_music(s: &State, note: El, name: &'static str) -> El {
    col()
        .key("library-quiet")
        .w_full()
        .on_mount(home::find_music)
        .child(note)
        .children(home::music(s, name, Measure::of(s).words(lead(s))))
}

/// No library to show: nobody is signed in, or their session has ended.
fn away(s: &State) -> El {
    if s.browse.task.is_some() && s.browse.tried.is_none() {
        let label = s.tr("Loading");
        let line = say(&label, Type::Text, s.look.ink2).key("library-signing-in");
        return motion::waiting(line.role("status").label(&label));
    }
    if s.browse
        .error
        .as_ref()
        .or(s.browse.tried.as_ref())
        .is_some_and(|e| !matches!(e, ApiError::SignInRequired))
    {
        return failed(s);
    }
    let note = note(
        s,
        Glyph::Artist,
        /* tr */ "Sign in to see your library",
        /* tr */ "Your likes, playlists and albums come with your music account.",
        home::sign_in(s, "browse-login"),
    );
    with_music(s, note, /* tr */ "Plays without an account")
}

/// What stands there once no list came. Its ink comes where something was awaited.
fn arrived(s: &State, broken: bool) -> El {
    let note = if broken { failed(s) } else { nothing(s) };
    motion::answers(
        col().key("library-note").w_full().child(note),
        s.wheel.reduced.get(),
    )
}

fn failed(s: &State) -> El {
    let b = &s.browse;
    let again = home::again(s, "browse-retry", b.task.is_some(), retry);
    match b.error.as_ref().or(b.tried.as_ref()) {
        Some(
            e @ (ApiError::Network(_)
            | ApiError::ConsentRequired
            | ApiError::AuthExpired
            | ApiError::SignInRequired),
        ) => {
            let what = Trouble::of(e);
            let line = what.line.unwrap_or_default();
            let act = what.action(s, "browse-login", true).unwrap_or(again);
            note(s, what.glyph, what.title, line, act)
        }
        _ => note(
            s,
            Glyph::Library,
            /* tr */ "Your library didn't load",
            /* tr */ "The music service didn't answer. Nothing is lost.",
            again,
        ),
    }
}

fn nothing(s: &State) -> El {
    let (glyph, title, line) = match s.browse.tab {
        Tab::All => (
            Glyph::Library,
            /* tr */ "Your library starts here",
            /* tr */ "Save an album or like a song, and it shows up here.",
        ),
        Tab::Playlists => (
            Glyph::Queue,
            "No playlists yet",
            /* tr */ "Make one, or save one you like.",
        ),
        Tab::Albums => (
            Glyph::Disc,
            "No albums yet",
            /* tr */ "Press Save on an album and it shows up here.",
        ),
        Tab::Artists => (
            Glyph::Artist,
            /* tr */ "No artists yet",
            /* tr */ "Subscribe to an artist and they show up here.",
        ),
        Tab::Liked => (
            Glyph::Heart,
            "No songs yet",
            /* tr */ "Press the heart on a song and it shows up here.",
        ),
        Tab::Songs => (
            Glyph::Note,
            "No songs yet",
            /* tr */ "Save a song to your library and it shows up here.",
        ),
        Tab::Podcasts => (
            Glyph::Microphone,
            /* tr */ "No podcasts yet",
            /* tr */
            "Podcasts saved on YouTube or YouTube Music appear here.\nIf the creator didn't mark a show as a podcast, check Playlists.",
        ),
    };
    let tab = s.browse.tab;
    let action = if matches!(tab, Tab::All | Tab::Playlists) {
        home::act(s, "library-first", "New playlist").on_press(crate::playlists::create)
    } else if tab == Tab::Podcasts {
        home::act(s, "library-first", /* tr */ "Find podcasts")
            .on_press(crate::search::find_podcasts)
    } else {
        home::act(s, "library-first", "Find music").on_press(crate::search::focus)
    };
    let note = note(s, glyph, title, line, action);
    if tab == Tab::All {
        with_music(s, note, /* tr */ "To begin with")
    } else {
        note
    }
}

fn no_match(s: &State) -> El {
    let look = &s.look;
    let title = s.tr("No matches");
    let (clear, all) = (s.tr("Clear"), s.tr("Search everywhere"));
    let actions = row()
        .gap(8.)
        .child(
            button::pill(look, Say::new("library-search", &all), true, None).on_press(
                |s: &mut State| {
                    let query = s.browse.order.find.text.trim().to_owned();
                    crate::search::search(s, query);
                },
            ),
        )
        .child(
            button::pill(look, Say::new("library-clear", &clear), false, None)
                .on_press(super::clear_filter),
        );
    let line = s.tr("It may be under another kind, or not in your library.");
    let of = Glyph::Search;
    let width = Measure::of(s).words(lead(s));
    home::quiet_page(s, of, [&title, &line], Some(actions), width)
}

/// The lists that have no answer yet share one quiet line, below the
/// cards. Empty answers, including yesterday's, have no place to keep.
/// While nothing at all is here, `places` stand where the first list comes.
fn waiting(s: &State, width: f32, places: Option<El>) -> Option<El> {
    let b = &s.browse;
    b.task.as_ref()?;
    let mut label = s.tr("Loading…");
    let mut group = 0;
    if b.content.all {
        let pending = b
            .content
            .groups
            .iter()
            .enumerate()
            .filter(|(_, g)| g.fill == Fill::Waiting && g.rows.len() == 0);
        group = pending.clone().next()?.0;
        let names = pending.map(|(_, g)| s.tr(g.name)).collect::<Vec<_>>();
        label = format!("{label}  {}", names.join(", "));
    } else if !b.content.groups.is_empty() {
        return None;
    }
    let Some(places) = places else {
        return Some(loading_note(s, width, group, &label));
    };
    let status = col()
        .key("library-waiting")
        .role("status")
        .label(&label)
        .child(places);
    Some(b.shelf.coming.place(group, status))
}

/// The shape of the kind that is open: covers, rows, or in All the first
/// rows of some kinds under their names.
fn blanks(s: &State, m: &Measure) -> El {
    let look = &s.look;
    let b = &s.browse;
    let frame = match b.tab {
        Tab::Artists => Frame::Round,
        Tab::Podcasts => Frame::Soft,
        _ => Frame::Square,
    };
    let list = |room| {
        if m.list {
            list::song_places(look, false, room)
        } else {
            list::grid_places(look, (m.card, m.down), (m.cols, m.gap), frame, room)
        }
    };
    let room = b.shelf.clear.get() - m.body();
    if !b.content.all {
        return col().w(m.grid).child(list(room));
    }
    let lines = if m.list { LINES } else { ROWS };
    let part = HEAD + lines as f32 * m.down;
    let parts = ((room / part).ceil() as usize).clamp(1, Tab::SHELVES.len());
    let high = room.clamp(part, parts as f32 * part);
    let blocks = col().w(m.grid).h(high).clip_y();
    blocks.children((0..parts).map(|_| {
        let name = row().h(HEAD).pb(8.).center_y();
        col()
            .shrink_by(0.)
            .child(name.child(list::bar(look, 84., 14.)))
            .child(list(part - HEAD))
    }))
}

fn loading_note(s: &State, width: f32, group: usize, label: &str) -> El {
    let note = row()
        .key("library-waiting")
        .w(width)
        .py(12.)
        .role("status")
        .label(label)
        .child(crate::ui::parts::words(label, Type::SecondLine, s.look.ink2).shrink());
    s.browse.shelf.coming.place(group, note)
}

fn trouble(s: &State, width: f32) -> Option<El> {
    let b = &s.browse;
    let names = b
        .content
        .groups
        .iter()
        .filter(|g| g.fill.broken())
        .map(|g| s.tr(g.name))
        .collect::<Vec<_>>();
    if names.is_empty() {
        return None;
    }
    let name = names.join(", ");
    let why = if let Some(e) = b
        .error
        .as_ref()
        .or(b.tried.as_ref())
        .filter(|e| e.refused())
    {
        s.tr(Trouble::of(e).title)
    } else if b
        .content
        .groups
        .iter()
        .any(|g| matches!(g.fill, Fill::Failed { .. }))
    {
        s.tr("The music service didn't answer. Nothing is lost.")
    } else {
        s.tr("Only part of this list loaded.")
    };
    let button = if let Some(act) = b
        .error
        .as_ref()
        .or(b.tried.as_ref())
        .and_then(|e| Trouble::of(e).action(s, "browse-login", false))
    {
        act
    } else if b.loading() && b.tried.is_none() {
        el()
    } else {
        home::try_with(
            s,
            "browse-retry",
            b.loading(),
            false,
            super::super::retry_shelves,
        )
    };
    let note = crate::ui::parts::quiet::part(
        &s.look,
        Glyph::Library,
        &name,
        Some(&why),
        button,
        s.class() == Class::Narrow,
    );
    Some(motion::answers(
        note.key("library-trouble").w(width),
        s.wheel.reduced.get(),
    ))
}

fn body(s: &State, m: &Measure) -> El {
    let b = &s.browse;
    let mut base = col().w_full().pt(UNDER_TOOLS);
    if b.tab.songs() {
        return base.child(songs(s, m));
    }
    let broken = b.task.is_none() && (b.error.is_some() || b.content.partial);
    let trouble = trouble(s, m.grid);
    let blocks = blocks(s, m);
    if blocks.is_empty()
        && let Some(folder) = folders::inside(s)
    {
        if !folder.playlists.is_empty() && folders::unresolved(b) {
            if b.loading() || b.web.pending(Tab::Playlists) {
                let status = col().key("library-waiting").role("status");
                let status = status.label(s.tr("Loading…")).child(blanks(s, m));
                return base.child(b.shelf.coming.place(0, status));
            }
            return base.child(trouble.unwrap_or_else(|| arrived(s, true)));
        }
        return base.child(folders::empty(s, folder, m));
    }
    if empty_groups(s) && blocks.is_empty() {
        if b.tab == Tab::Podcasts && b.error.is_none() && b.content.partial {
            return base.child(arrived(s, false)).child(failure(s).w(m.grid));
        }
        if trouble.is_some() || (b.loading() && b.tried.is_none()) {
            let places = trouble.is_none().then(|| blanks(s, m));
            return base.children(trouble).children(waiting(s, m.grid, places));
        }
        return base.child(arrived(s, broken || b.tried.is_some()));
    }
    if blocks.is_empty() {
        base = base.child(no_match(s));
    } else {
        base = base.child(grid(s, m, blocks));
    }
    if (broken || b.tried.is_some()) && trouble.is_none() {
        base = base.child(failure(s).w(m.grid));
    }
    base.children(trouble).children(waiting(s, m.grid, None))
}

struct SongHead {
    total: usize,
    shown: usize,
    lists: [(Tab, &'static str, String); 2],
    height: f32,
}

/// The first song and its scroll position follow the same header.
fn song_head(s: &State, m: &Measure) -> SongHead {
    let b = &s.browse;
    let total = b.content.groups.first().map_or(0, |g| g.rows.len());
    let shown = b.order.shown.as_ref().map_or(total, Vec::len);
    let lists = [
        (Tab::Liked, "library-liked", "Liked"),
        (Tab::Songs, "library-saved", "In your library"),
    ]
    .map(|(tab, key, label)| {
        let name = s.tr(label);
        let counted = b.tab == tab && total != 0;
        let name = if counted {
            format!("{name} {total}")
        } else {
            name
        };
        (tab, key, name)
    });
    let tabs = lists
        .iter()
        .map(|(.., name)| crate::ui::figures::wide(name, Type::RowTitle))
        .sum::<f32>()
        + 4. * space::TAB_REACH
        + 4.;
    // The Shuffle tool, two gaps, and a pill wide enough for Play or Pause.
    let play = 2. * 14. + 18. + 8. + super::collection::play_width(s);
    let controls = 36. + 2. * 8. + play;
    let stacked = shown != 0 && !s.following() && tabs - space::TAB_REACH + controls > m.grid;
    let mut height = SONGS_HEAD;
    if tabs > m.grid + 0.5 {
        // The two tabs themselves wrap in the narrowest grid.
        height += height::TAB + 4.;
    }
    if stacked {
        height += height::TAB + 8.;
    }
    SongHead {
        total,
        shown,
        lists,
        height,
    }
}

fn songs(s: &State, m: &Measure) -> El {
    let look = &s.look;
    let b = &s.browse;
    let SongHead {
        total,
        shown: n,
        lists,
        height,
    } = song_head(s, m);
    let lists = tabs(
        s,
        "library-list",
        m.grid,
        &lists,
        Some(usize::from(b.tab == Tab::Songs)),
    )
    .0;
    let stacked = height > SONGS_HEAD;
    let mut head = if stacked {
        col().justify_center().items_start().gap(4.)
    } else {
        row().center_y().gap(8.)
    }
    .w(m.grid)
    .h(height)
    .child(lists);
    if n != 0 && !s.following() {
        let first = b.pick(0, b.order.index(0).unwrap_or_default());
        let shuffle = s.tr("Shuffle");
        let (play, plays, act) = play_all(s, first);
        let buttons = row()
            .center_y()
            .justify_end()
            .gap(8.)
            .child(
                tool(
                    look,
                    Say::new("library-shuffle", &shuffle),
                    Glyph::Shuffle,
                    None,
                    false,
                )
                .on_press(move |s: &mut State| first.activate(s, Action::Shuffle)),
            )
            .child(
                button::pill(
                    look,
                    Say::new("library-play", &play),
                    true,
                    Some(if plays { Glyph::Pause } else { Glyph::Play }),
                )
                .on_press(act),
            );
        head = head.child(if stacked {
            buttons.w_full()
        } else {
            buttons.grow(1.)
        });
    }
    // The way to the other list is there whatever became of this one.
    let mut page = col().w_full().child(head);
    let busy = b.task.is_some();
    let broken = !busy && (b.error.is_some() || b.content.partial);
    let again = b.tried.is_some();
    if total == 0 && (!busy || again) {
        return page.child(arrived(s, broken || again));
    }
    if broken || again {
        page = page.child(failure(s).w(m.grid));
    }
    if total == 0 {
        let room = b.shelf.clear.get() - m.body() - height;
        let places = col().w(m.grid).child(list::song_places(look, false, room));
        return page.children(waiting(s, m.grid, Some(places)));
    }
    if n == 0 {
        return page.child(no_match(s));
    }
    let wide = m.grid + 2. * space::ROW_REACH;
    let list = rows::list(s, 0, n, true, wide)
        .w(wide)
        .ml(-space::ROW_REACH);
    page.child(col().w_full().on_key_preview(picks::step_song).child(list))
}

fn head_key(group: usize) -> String {
    format!("head-{group}")
}

pub(super) fn card_key(item: &HomeItem) -> String {
    format!("card-{}", card_id(item))
}

pub(super) fn item_at(b: &Browse, group: usize, slot: usize) -> Option<(usize, &HomeItem)> {
    let index = b
        .order
        .index_in(group, slot.checked_sub(folders::prefix(b, group))?)?;
    match &b.content.groups.get(group)?.rows {
        Rows::Cards(items) => Some((index, items.get(index)?)),
        _ => None,
    }
}

fn grid(s: &State, m: &Measure, blocks: Vec<Block>) -> El {
    let b = &s.browse;
    let m = *m;
    let all = b.content.all;
    let blocks: Rc<[Block]> = blocks.into();
    let (side, reach) = if m.list {
        (m.grid + 2. * space::ROW_REACH, space::ROW_REACH)
    } else {
        (m.card, 0.)
    };
    let size = (side, m.down);
    let base = col()
        .key(format!("library-grid-{:?}", b.tab))
        .w(m.grid + 2. * reach)
        .ml(-reach)
        .gaps(0., if m.list { 0. } else { m.gap });
    let name = {
        let blocks = blocks.clone();
        move |s: &State, section: usize, slot: usize| {
            let block = blocks[section];
            match folders::focus_key(&s.browse, (block.group, slot)) {
                Some(key) => format!("{}-{key}", block.group),
                None => format!("place-{}-{slot}", block.group),
            }
        }
    };
    let cell = {
        let blocks = blocks.clone();
        move |s: &State, section: usize, slot: usize| {
            let block = blocks[section];
            let base = el().size(size.0, size.1);
            if let Some(key) = folders::key_at(&s.browse, block.group, slot) {
                let tile = folders::tile(s, &m, slot, key);
                let shelf = &s.browse.shelf;
                return shelf
                    .coming
                    .cards(block.group, shelf.glide.on(key, base.child(tile)));
            }
            match item_at(&s.browse, block.group, slot) {
                Some((index, item)) => {
                    let id = card_id(item);
                    let card = card(s, &m, item, block.group, slot, index);
                    let card = el().size(size.0, size.1).child(card);
                    let mut card = base.child(removal::dims(card, removal::takes(s, id)));
                    if let Some(ring) = removal::ring(s, id) {
                        let [x, y] = if m.list {
                            [space::ROW_REACH + 8., (height::SONG - 24.) * 0.5]
                        } else if frame(item) == Frame::Round {
                            [(m.card * 0.08).round(); 2]
                        } else {
                            [8.; 2]
                        };
                        card = card.child(ring.absolute(x, y));
                    }
                    let shelf = &s.browse.shelf;
                    let card = shelf.glide.on(card_id(item), card);
                    shelf.coming.cards(block.group, card)
                }
                None => base,
            }
        }
    };
    let base = if all {
        let sections: Vec<_> = blocks
            .iter()
            .map(|b| GridSection::new(b.shown).header_height(HEAD))
            .collect();
        let heads = blocks.clone();
        let keys = blocks.clone();
        base.virtual_grid_sections(
            sections,
            size,
            move |s: &State, item| match item {
                GridSectionItem::Header(i) => head_key(keys[i].group).into(),
                GridSectionItem::Tile { section, index } => name(s, section, index).into(),
            },
            move |s: &State, item| match item {
                GridSectionItem::Header(i) => {
                    let head = head(s, heads[i], reach);
                    s.browse.shelf.glide.on(&head_key(heads[i].group), head)
                }
                GridSectionItem::Tile { section, index } => cell(s, section, index),
            },
        )
    } else {
        let count = blocks.first().map_or(0, |b| b.shown);
        base.virtual_grid(
            count,
            size,
            move |s: &State, i| name(s, 0, i).into(),
            move |s: &State, i| cell(s, 0, i),
        )
    };
    let counts: Vec<_> = blocks.iter().map(|b| (b.group, b.shown)).collect();
    let base = base
        .virtual_grid_cols(m.cols)
        // Mount the next covers early enough to arrive during a steady scroll.
        // One row at a time: two in one frame are late at 240 Hz.
        .virtual_overscan(0.6, 0.5)
        .virtual_rows_version((
            b.generation,
            b.order.revision,
            counts,
            m.cols,
            m.card.to_bits(),
        ));
    col()
        .w_full()
        .key("library-cards")
        .focus_group()
        .focus_group_wrap(false)
        .focus_group_memory(true)
        .on_key_preview(move |s: &mut State, event: &KeyEvent, tx: &mut Tx| step(s, event, tx))
        .child(base)
        .children(reflow(s, &m, &blocks))
}

/// Up and Down go by rows. The group itself knows only the next card and the
/// one before.
fn step(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let range = event.mods == Mods::SHIFT;
    if !event.mods.is_empty() && !range {
        return false;
    }
    let side = match event.key {
        Key::Left if range => Some(-1),
        Key::Right if range => Some(1),
        _ => None,
    };
    if let Some(by) = side
        && let Some(at) = here(s)
    {
        let all = cards(s);
        let here = all.iter().position(|&(a, _)| a == at);
        let next = here.and_then(|i| all.get(i.checked_add_signed(by)?));
        if let Some(&(next, _)) = next {
            stretch(s, at, next, tx);
        }
        return true;
    }
    let down = match event.key {
        Key::Down => true,
        Key::Up => false,
        _ => return false,
    };
    let m = Measure::of(s);
    let blocks = blocks(s, &m);
    let Some((group, slot)) = here(s) else {
        return false;
    };
    let Some(i) = blocks.iter().position(|b| b.group == group) else {
        return false;
    };
    let column = slot % m.cols;
    let last = |b: &Block| b.shown.saturating_sub(1);
    let next = if down {
        if slot / m.cols < last(&blocks[i]) / m.cols {
            Some((group, (slot + m.cols).min(last(&blocks[i]))))
        } else {
            let next = blocks.get(i + 1);
            next.map(|b| (b.group, column.min(last(b))))
        }
    } else if slot >= m.cols {
        Some((group, slot - m.cols))
    } else {
        blocks[..i].last().map(|b| {
            let row = last(b) / m.cols * m.cols;
            (b.group, (row + column).min(last(b)))
        })
    };
    let Some(next) = next else {
        if !down && !range {
            let kind = KINDS.iter().find(|k| chosen(s, k.0)).map_or("", |k| k.1);
            let kind = if s.browse.shelf.tabs.get() {
                kind
            } else {
                "library-kinds"
            };
            tx.focus(
                if s.browse.shelf.picks.any() {
                    "picked-clear"
                } else if s.browse.order.finding {
                    "browse-find"
                } else if folders::inside(s).is_some() {
                    "folder-back"
                } else {
                    kind
                },
                true,
            );
        }
        return true;
    };
    if range {
        stretch(s, (group, slot), next, tx);
    } else {
        show(s, next, tx);
    }
    true
}

/// Shift and an arrow pick everything from where that began.
fn stretch(s: &mut State, from: At, to: At, tx: &mut Tx) {
    let id = |at: At| item_at(&s.browse, at.0, at.1).map(|(_, x)| card_id(x).to_owned());
    let (from, id) = (id(from), id(to));
    s.browse.shelf.picks.focused(from);
    if let Some(id) = id {
        picks::choose(s, &id, false, true, tx);
    }
    show(s, to, tx);
}

fn head(s: &State, block: Block, reach: f32) -> El {
    let look = &s.look;
    let tab = Tab::SHELVES[block.group];
    let name = s.tr(s.browse.content.groups[block.group].name);
    let title = say(&name, Type::Section, look.ink)
        .role("heading")
        .label(name.as_str());
    let line = row()
        .w_full()
        .h(HEAD)
        .px(reach)
        .pb(8.)
        .gap(6.)
        .center_y()
        .child(title);
    let all = tr!("All {}", block.total);
    let key = format!("library-more-{}", block.group);
    let line = line.child(
        button::words(Inks::plain(look), look, Say::new(&key, &all), false)
            .px(8.)
            .label(format!("{name}, {all}"))
            .focus_group_item(false)
            .on_press(move |s: &mut State, tx: &mut Tx| show_all(s, tab, tx)),
    );
    if s.browse.content.groups[block.group].fill.pending() {
        let label = s.tr("Loading…");
        let text = say(&label, Type::SecondLine, look.ink2).shrink();
        line.child(s.browse.shelf.coming.place(block.group, text))
    } else {
        line
    }
}

/// What a card says: its name, the line under it, and what ends that line.
struct Face {
    name: String,
    kind: String,
    by: String,
    end: String,
    frame: Frame,
}

impl Face {
    /// Two cards can have one name.
    fn more(&self) -> String {
        if self.by.is_empty() {
            tr!("More for {}", self.name)
        } else {
            tr!("More for {}", format!("{}, {}", self.name, self.by))
        }
    }
}

pub(in crate::browse) fn frame(item: &HomeItem) -> Frame {
    match item {
        HomeItem::Artist(_) => Frame::Round,
        HomeItem::Playlist(p) if podcast_playlist(&p.id.0) => Frame::Soft,
        _ => Frame::Square,
    }
}

fn face(s: &State, item: &HomeItem) -> Face {
    let name = plain(data::card_name(item)).into_owned();
    let (kind, by, end, frame) = match item {
        HomeItem::Album(a) => {
            let by = plain(&data::artists(&a.artists)).into_owned();
            let year = a.year.clone().unwrap_or_default();
            ("Album", by, year, Frame::Square)
        }
        HomeItem::Artist(_) => ("Artist", String::new(), String::new(), Frame::Round),
        HomeItem::Playlist(p) => {
            // One's own needs no name, unless it is there for that.
            let sought = Sought::of(s);
            let by = p.author.as_deref();
            let by = by.filter(|by| !p.owned || sought.only_in(by, &[&name]));
            let by = by.map(|by| plain(by).into_owned()).unwrap_or_default();
            if podcast_playlist(&p.id.0) {
                ("Podcast", by, String::new(), Frame::Soft)
            } else {
                let count = p.count.map(|n| trn!("{n} song" | "{n} songs" % n));
                ("Playlist", by, count.unwrap_or_default(), Frame::Square)
            }
        }
        HomeItem::Track(t) => (
            /* tr */ "Song",
            plain(&data::artists(&t.artists)).into_owned(),
            String::new(),
            Frame::Square,
        ),
    };
    Face {
        name,
        kind: s.tr(kind),
        by,
        end,
        frame,
    }
}

pub(super) fn art(s: &State, item: &HomeItem, side: f32, frame: Frame) -> El {
    let corner = frame.corner(side);
    let four = match item {
        HomeItem::Playlist(p) if p.thumbnail.is_none() => super::of_songs(s, &p.id, side, 2.),
        _ => None,
    };
    match four {
        Some(four) => four.clip_rounded(corner),
        None => crate::home::artwork(s, item, side, Some(corner)),
    }
}

fn card(s: &State, m: &Measure, item: &HomeItem, group: usize, slot: usize, index: usize) -> El {
    let look = &s.look;
    let pick = s.browse.pick(group, index);
    let of = face(s, item);
    let playing = playing::item(s, item);
    let mut label = of.name.clone();
    playing::tell(s, &mut label, playing);
    let key = card_key(item);
    // It says so, and takes no press until the account has answered.
    let taken = removal::takes(s, card_id(item));
    let menu = move |s: &mut State| {
        if !taken {
            pick.activate(s, Action::Menu);
        }
    };
    let plays = !s.following();
    let can = if taken { Can::Busy } else { Can::Yes };
    let say = Say::new(&key, &of.name).can(can);
    let base = if m.list {
        line_of(s, m, item, &of, playing, pick, target(look, say, true))
    } else {
        cover_of(s, m, item, &of, playing, pick, say)
    };
    let base = base.label(&label);
    let id = card_id(item).to_owned();
    let [focused, keyed, pressed, held] = std::array::from_fn(|_| id.clone());
    let base = base
        .on_focus_change(move |s: &mut State, on, tx| {
            if on {
                let last = s.browse.shelf.at.replace(((group, slot), focused.clone()));
                s.browse.shelf.picks.focused(last.map(|(_, id)| id));
            }
            tx.live_only();
        })
        .on_key_preview(move |s: &mut State, event: &KeyEvent, tx: &mut Tx| {
            if tx.focused() != Some(&key) {
                return false;
            }
            if s.browse.shelf.folder.is_some()
                && event.mods == Mods::ALT
                && local::arrow(
                    s,
                    Surface::Library,
                    &Subject::Playlist(
                        featherplay_ytm::convert::bare_playlist_id(&keyed).to_owned(),
                    ),
                    event,
                    tx,
                )
            {
                return true;
            }
            let action = match event.key {
                Key::Enter if crate::shell::primary(event) && plays => Action::Cover,
                Key::Enter if event.mods.is_empty() => Action::Play,
                _ if crate::ui::parts::menu::menu_key(event) => Action::Menu,
                _ => return letters::key(s, group, &keyed, event, tx),
            };
            if !tx.key_repeat() && !taken {
                let slot = format!("{group}-{key}");
                crate::ui::parts::menu::focused(
                    tx,
                    &crate::scene::list(s),
                    Some(slot),
                    move |s, tx, _| {
                        let menu = matches!(action, Action::Menu);
                        pick.activate(s, action);
                        if menu {
                            crate::menus::anchor(s, tx);
                        }
                    },
                );
            }
            true
        })
        .on_secondary_press(crate::menus::opener::secondary(menu))
        .on_press(move |s: &mut State, tx: &mut Tx| picks::press(s, &pressed, pick, tx));
    let base = match s.browse.shelf.picks.mark(item).filter(|_| !taken) {
        Some(on) => base.a11y_selected(on),
        None => base,
    };
    let base = super::super::watch_card(s, base, item);
    let behind = ahead::behind(&s.browse, item);
    let also = move |s: &mut State, on, tx: &mut Tx| {
        if let Some(detail) = &behind {
            ahead::pressed(s, detail, on, tx);
        }
    };
    // Its key is its id, so a press on it stays with it.
    let base = carry::lifts(base, &id, move |s| picks::carry(s, &held), also);
    let menu = crate::menus::opener::secondary(menu);
    let base = carry::shows(base);
    let base = if local::ready(s)
        && (local::eligible(item).is_some()
            || matches!(s.browse.tab, Tab::All | Tab::Playlists)
                && s.browse.shelf.picks.mark(item) == Some(true))
    {
        local::above_pointer(base)
    } else {
        base
    };
    if folders::inside(s).is_some() {
        let target = Subject::Playlist(featherplay_ytm::convert::bare_playlist_id(&id).to_owned());
        home::folder_target(
            s,
            base,
            &id,
            Surface::Library,
            target,
            (!m.list).then_some(m.card),
            menu,
        )
    } else {
        carry::rests(base, &id, menu)
    }
}

fn cover_of(
    s: &State,
    m: &Measure,
    item: &HomeItem,
    of: &Face,
    playing: Option<&playing::Seen>,
    pick: Pick,
    say: Say<'_>,
) -> El {
    let side = m.card;
    let name = s.tr("Play {}").replace("{}", &of.name);
    let key = format!("play-{}", say.key);
    let menu = move |s: &mut State| pick.activate(s, Action::Menu);
    let play = (!s.following()).then(|| {
        list::card_play(Say::new(&key, &name), side)
            .on_press(move |s: &mut State| pick.activate(s, Action::Cover))
            .on_secondary_press(crate::menus::opener::secondary(menu))
    });
    let key = format!("more-{}", say.key);
    let more = list::card_more(Say::new(&key, &of.more()), side)
        .on_press(crate::menus::opener::button(&key, menu));
    // An album ends its line with the year. The others say it in one.
    let album = matches!(item, HomeItem::Album(_));
    let words = Sought::of(s).words;
    let title = Line::of(&of.name, &words);
    let mut by = Line::of(&of.by, &words);
    if !album {
        by = by.then(", ", &of.end, &[]);
        if by.text.is_empty() {
            by.text.clone_from(&of.kind);
        }
    }
    let card = Card {
        side,
        hover_held: s.theme.hover_held,
        frame: of.frame,
        playing,
        by: &by.text,
        found: [&title.found, &by.found],
        end: if album { &of.end } else { "" },
        short: s.browse.tab == Tab::Artists,
        picked: (say.can == Can::Yes)
            .then(|| s.browse.shelf.picks.mark(item))
            .flatten(),
    };
    let cover = art(s, item, side, of.frame);
    let mark = |mark| s.browse.shelf.picks.ink(mark);
    list::card(&s.look, say, card, cover, play, more, mark)
}

fn line_of(
    s: &State,
    m: &Measure,
    item: &HomeItem,
    of: &Face,
    playing: Option<&playing::Seen>,
    pick: Pick,
    base: El,
) -> El {
    let look = &s.look;
    let key = card_key(item);
    let response = motion::fade(motion::HOVER);
    let mut cover = el().size(40., 40.).child(art(s, item, 40., of.frame));
    let taken = removal::takes(s, card_id(item));
    let covers = playing.is_some_and(playing::Seen::covers);
    let corner = of.frame.corner(40.);
    let mut sign = playing.map(|sign| sign.over(&key, look, 40., corner, true));
    if !covers {
        cover = cover.children(sign.take());
    }
    if !s.following() && !taken {
        let name = s.tr("Play {}").replace("{}", &of.name);
        cover = cover.child(
            list::over(
                Say::new(&format!("play-{key}"), &name),
                40.,
                Color::BLACK.alpha(0.66),
                Color::WHITE,
                Glyph::Play,
            )
            .absolute(0., 0.)
            .radius(of.frame.corner(40.))
            .group_opacity(0., 1.)
            .on_press(move |s: &mut State| pick.activate(s, Action::Cover)),
        );
    }
    cover = cover.children(sign);
    let words = Sought::of(s).words;
    let title = Line::of(&of.name, &words);
    let name = say(&of.name, Type::RowTitle, look.ink);
    let name = list::lit(look, name, &title.found);
    let name = match playing {
        Some(sign) => sign.title(name),
        None => name,
    };
    let under = Line::of(&of.kind, &[]).then(", ", &of.by, &words);
    let line = say(&under.text, Type::SecondLine, look.ink2);
    let line = list::lit(look, line, &under.found);
    let words = col()
        .grow(1.)
        .min_w(0.)
        .child(name.help_when_truncated(&of.name).a11y_hidden())
        .child(line.a11y_hidden());
    let more = of.more();
    let end = el()
        .size(96., 32.)
        .child(
            row()
                .absolute(0., 0.)
                .size(96., 32.)
                .center_y()
                .justify_end()
                .child(say(&of.end, Type::SecondLine, look.ink2).a11y_hidden())
                .group_opacity(1., 0.),
        )
        .children((!taken).then(|| {
            let key = format!("more-{key}");
            list::over(
                Say::new(&key, &more),
                32.,
                Color::TRANSPARENT,
                look.ink,
                Glyph::More,
            )
            .absolute(64., 0.)
            .group_opacity(0., 1.)
            .on_press(crate::menus::opener::button(&key, move |s| {
                pick.activate(s, Action::Menu)
            }))
        }));
    let base = if s.browse.shelf.picks.mark(item) == Some(true) {
        let base = base.fill(look.tone);
        match look.edge {
            Some(edge) => base.border(1., edge),
            None => base,
        }
    } else {
        base
    };
    base.hover_group()
        .hover_motion(response, response)
        .w(m.grid + 2. * space::ROW_REACH)
        .h(height::SONG)
        .px(space::ROW_REACH)
        .gap(12.)
        .radius(radius::ROW)
        .justify_start()
        .hover(look.hover)
        .child(cover)
        .child(words)
        .child(end)
}

/// The group with the albums, where the page shows the one saved last.
fn albums(s: &State) -> Option<usize> {
    match s.browse.tab {
        Tab::All => Some(ALBUMS),
        Tab::Albums => Some(0),
        _ => None,
    }
}

/// The scroll anchor measures the new rows before the first frame
/// records them. A late album must leave the existing grid alone.
fn late_album(s: &State) -> bool {
    let seen = s.browse.order.first_seen.get();
    s.browse.content.all && seen[ALBUMS] != 1 && seen != [0; 4]
}

/// On a narrow page the extra line above the tools would push every card down.
fn lead(s: &State) -> bool {
    saved(s, 0).is_some() && !(s.class() == Class::Narrow && late_album(s))
}

/// Albums alone nearly always begin with the last one on a narrow page.
fn awaits_lead(s: &State) -> bool {
    let b = &s.browse;
    s.class() == Class::Narrow
        && b.tab == Tab::Albums
        && b.task.is_some()
        && b.tried.is_none()
        && b.content.groups.is_empty()
}

/// Albums in the order they were saved, whatever the shelf is sorted by.
fn saved(s: &State, nth: usize) -> Option<(&HomeItem, Pick)> {
    let group = albums(s)?;
    let Rows::Cards(items) = &s.browse.content.groups.get(group)?.rows else {
        return None;
    };
    Some((items.get(nth)?, s.browse.pick(group, nth)))
}

/// The album that was saved last goes to the next place when another is.
fn aimed(base: El, item: &HomeItem, pick: Pick, action: Action) -> El {
    let id = card_id(item).to_owned();
    base.on_aimed_press(
        move |_| id.clone(),
        move |s: &mut State, _| pick.activate(s, action),
    )
}

fn opens(s: &State, key: &str, item: &HomeItem, of: &Face, pick: Pick) -> El {
    let menu = move |s: &mut State| pick.activate(s, Action::Menu);
    let base = target(&s.look, Say::new(key, &of.name), false)
        .on_secondary_press(crate::menus::opener::secondary(menu));
    aimed(base, item, pick, Action::Play)
}

fn play_big(s: &State, item: &HomeItem, side: f32, pick: Pick, solid: (Color, Color)) -> El {
    let name = s.tr("Play {}").replace("{}", &face(s, item).name);
    let base = target(&s.look, Say::new("last-added-play", &name), false)
        .size(side, side)
        .radius(side * 0.5)
        .fill(solid.0)
        .child(Glyph::Play.el((side * 0.46).round(), solid.1));
    aimed(felt(base, 0.96).help(&name), item, pick, Action::Cover)
}

fn aside(s: &State, m: &Measure) -> El {
    let look = &s.look;
    let most = if s.browse.shelf.room.get().window.0 >= 1920. {
        440.
    } else {
        360.
    };
    let page = m.tall - crate::chrome::HEIGHT;
    let foot = m.class.foot();
    let side = m.aside.min(most).min(page - foot - 330.).max(120.).floor();
    let left =
        page - foot - 24. - (m.class.title_lead() + TITLE + UNDER_TOOLS) - (32. + side + 78.);
    let more = (left / height::SONG).floor().clamp(0., 5.) as usize;
    let title = s.tr("Last added album");
    let mut base = col().key("library-last").w(m.aside).child(
        row()
            .w_full()
            .h(TOOLS + UNDER_TOOLS)
            .pb(UNDER_TOOLS)
            .center_y()
            .child(
                say(&title, Type::Section, look.ink)
                    .role("heading")
                    .label(title.as_str()),
            ),
    );
    let Some((item, pick)) = saved(s, 0) else {
        return el();
    };
    let of = face(s, item);
    let mut cover = el().size(side, side).child(
        opens(s, "last-added", item, &of, pick)
            .size(side, side)
            .radius(radius::cover(side))
            .child(art(s, item, side, of.frame)),
    );
    if !s.following() {
        let (big, edge) = if side < 260. { (44., 10.) } else { (52., 14.) };
        let at = side - big - edge;
        let play = play_big(s, item, big, pick, (Color::WHITE, list::black()));
        cover = cover.child(play.absolute(at, at));
    }
    base = base.child(cover).child(
        col()
            .w(side)
            .pt(14.)
            .child(say(&of.name, Type::Section, look.ink).help_when_truncated(&of.name))
            .child(
                row()
                    .w_full()
                    .h(20.)
                    .gap(8.)
                    .center_y()
                    .child(
                        say(&of.by, Type::SecondLine, look.ink2)
                            .grow(1.)
                            .min_w(0.)
                            .shrink(),
                    )
                    .child(say(&of.end, Type::SecondLine, look.ink3)),
            ),
    );
    let mut next = col().pt(20.).w_full();
    for i in 1..=more {
        let Some((item, pick)) = saved(s, i) else {
            break;
        };
        let of = face(s, item);
        next = next.child(
            opens(s, &format!("last-added-{i}"), item, &of, pick)
                .w(m.aside + 2. * space::ROW_REACH)
                .ml(-space::ROW_REACH)
                .h(height::SONG)
                .px(space::ROW_REACH)
                .gap(12.)
                .radius(radius::ROW)
                .justify_start()
                .hover(look.hover)
                .child(art(s, item, 40., of.frame))
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .child(say(&of.name, Type::RowTitle, look.ink).a11y_hidden())
                        .child(say(&of.by, Type::SecondLine, look.ink2).a11y_hidden()),
                ),
        );
    }
    base.child(next)
}

/// The same as one line, over the tools of a narrow window.
fn line(s: &State, m: &Measure) -> El {
    let look = &s.look;
    let base = row().w(m.grid).h(LEAD).pb(12.).gap(16.).center_y();
    let Some((item, pick)) = saved(s, 0) else {
        let bar = |w, h| list::bar(look, w, h);
        let words = col().gap(8.).child(bar(150., 11.)).child(bar(96., 9.));
        let cover = bar(56., 56.).radius(radius::cover(56.));
        let coming = &s.browse.shelf.coming;
        return coming.place(0, base.child(cover).child(words));
    };
    let of = face(s, item);
    let label = s.tr("Last added album");
    let words = col()
        .grow(1.)
        .min_w(0.)
        .child(say(&label, Type::Label, look.ink2))
        .child(say(&of.name, Type::BarTitle, look.ink).help_when_truncated(&of.name))
        .child(say(&of.by, Type::SecondLine, look.ink2));
    let open = opens(s, "last-added", item, &of, pick)
        .grow(1.)
        .min_w(0.)
        .h(60.)
        .gap(16.)
        .radius(radius::ROW)
        .justify_start()
        .child(art(s, item, 56., of.frame))
        .child(words);
    let base = base.child(open);
    if s.following() {
        return base;
    }
    base.child(play_big(s, item, 44., pick, (look.solid, look.on_solid)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The grid is the one of the board at each of its widths, and it is the
    /// same whether the song is beside it or not.
    #[test]
    fn the_shelf_keeps_its_columns_when_the_song_opens() {
        for (window, tall, rail, columns) in [
            (480., 800., 0., [4, 3, 2]),
            (860., 700., 72., [4, 3, 2]),
            (1100., 760., 72., [5, 4, 3]),
            (1568., 980., 232., [6, 5, 4]),
            (2560., 1400., 232., [14, 11, 8]),
        ] {
            let class = Class::of(window);
            let right = class.song(window);
            let closed = if class == Class::Wide { 232. } else { rail };
            let sizes = [CardSize::Compact, CardSize::Standard, CardSize::Large];
            for (size, cols) in sizes.into_iter().zip(columns) {
                let at = |width: f32| {
                    let room = Room {
                        window: (window, tall),
                        width,
                        rail,
                        right,
                    };
                    Measure::new(room, class, Tab::Albums, Some(size), true, false)
                };
                let alone = at(window - closed - 2. * class.inset());
                assert_eq!(alone.cols, cols, "{window} {size:?}");
                let room = Room {
                    window: (window, tall),
                    width: window - closed - 2. * class.inset(),
                    rail,
                    right,
                };
                let artists = Measure::new(room, class, Tab::Artists, Some(size), true, false);
                assert_eq!(artists.grid, room.width);
                assert_eq!(artists.aside, 0.);
                let songs = Measure::new(room, class, Tab::Songs, None, true, false);
                assert_eq!(songs.grid, room.width.min(crate::ui::size::SONG_COLUMN));
                if class != Class::Narrow {
                    let beside = at(window - rail - right - 2. * class.inset());
                    assert_eq!(
                        (beside.grid, beside.cols, beside.card),
                        (alone.grid, alone.cols, alone.card)
                    );
                    assert!(alone.aside >= 160. && beside.aside == 0., "{alone:?}");
                }
            }
        }

        #[cfg(feature = "probe")]
        {
            use crate::browse::tests::opened;
            let _scope = rune::tooling::HeadlessScopeGuard::enter();
            let mut rt = opened("all");
            rt.set_viewport((2560., 1000.), 1.);
            rt.frame(0.25);
            let grid = |s: &State| Measure::of(s).grid;
            let initial = grid(&rt.state);
            rt.update(|s, _| {
                // The saved lists are on screen but still awaiting fresh answers.
                crate::browse::refresh(s);
                assert_eq!(grid(s), initial);
                s.browse.shelf.longest.set(None);
                assert_eq!(grid(s), initial);
                // A larger playlist shelf determines the position on both tabs.
                let b = &mut s.browse;
                let Rows::Cards(items) = &mut b.content.groups[0].rows else {
                    unreachable!()
                };
                let n = items.len();
                items.resize(8, items[0].clone());
                for g in &mut b.content.groups {
                    g.fill = Fill::Ready;
                }
                let wider = grid(s);
                assert!(wider > initial);
                select_library(s, Tab::Albums);
                assert_eq!(grid(s), wider);
                select_library(s, Tab::All);
                let b = &mut s.browse;
                let Rows::Cards(items) = &mut b.content.groups[0].rows else {
                    unreachable!()
                };
                items.truncate(n);
                assert_eq!(grid(s), wider);
                for g in &mut s.browse.content.groups {
                    g.fill = Fill::Ready;
                }
                assert_eq!(grid(s), initial);
            });
            for width in [1399., 1400., 2560.] {
                rt.set_viewport((width, 1000.), 1.);
                rt.frame(0.25);
                let before = grid(&rt.state);
                rt.update(|s, _| {
                    crate::browse::refresh(s);
                    assert_eq!(grid(s), before);
                });
            }
            assert_eq!(grid(&rt.state), initial);

            // Playlists have no album beside them. Their grid changes
            // column count, keeping the first whole row below the tools.
            let s = crate::probe::start("still-folders", true).unwrap();
            let mut rt = crate::browse::tests::still(s, (2560., 940.));
            let [x, _, w, _] = rt.presented("library-tools").unwrap().0;
            assert_eq!([x, w], [272., 2248.]);
            let first = folders::focus_key(&rt.state.browse, (0, 0)).unwrap();
            assert_eq!(rt.presented(&first).unwrap().0[0], x);
            rt.update(|s, tx| tx.scroll_to_instant(crate::scene::list(s), 0., 530.));
            rt.frame(0.);
            let mark = &in_sight(&rt.state)[0];
            let key = folders::focus_key(&rt.state.browse, mark.at).unwrap();
            let y = rt.presented(&key).unwrap().0[1];
            let cols = Measure::of(&rt.state).cols;
            for open in [true, false] {
                rt.update(|s, _| s.toggle_queue());
                rt.frame(0.25);
                assert_eq!(Measure::of(&rt.state).cols < cols, open);
                assert!((rt.presented(&key).unwrap().0[1] - y).abs() < 0.1);
            }
        }
    }

    #[cfg(feature = "probe")]
    #[test]
    fn searching_everywhere_checks_links_before_asking_the_catalogue() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut rt = crate::browse::tests::opened("albums");
        rt.click("library-find");
        let url = Key::Text("https://example.invalid".into());
        crate::browse::tests::type_key(&mut rt, url, Mods::NONE);
        rt.click("library-search");
        assert_eq!(rt.state.page, Page::Library);
        assert!(rt.state.browse.search.is_none());
    }

    #[cfg(feature = "probe")]
    #[test]
    fn down_from_find_reaches_a_selectable_song() {
        use crate::browse::tests::{opened, type_key};
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut rt = opened("songs");
        rt.click("library-find");
        type_key(&mut rt, Key::Text("invisible".into()), Mods::NONE);
        type_key(&mut rt, Key::Down, Mods::NONE);
        let index = rt.state.browse.order.index(0).unwrap();
        let row = format!("{SONG}{index}");
        assert_eq!(rt.presented_focus_key(), Some(row.as_str()));
        type_key(&mut rt, Key::Text(" ".into()), Mods::NONE);
        assert!(rt.state.browse.shelf.picks.any());
    }

    #[cfg(feature = "probe")]
    #[test]
    fn both_song_tabs_and_playback_fit_a_zoomed_library() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut rt = crate::browse::tests::opened("songs");
        assert!(featherplay_core::i18n::select("pt-BR"));
        rt.set_viewport((480., 600.), 1.);
        for zoom in [100, 150, 100] {
            rt.update(move |s, _| s.settings.zoom = zoom);
            rt.step_headless(0.25);
            let area = |key| rt.presented(key).unwrap().0;
            let [x, _, w, _] = area("library-tools");
            let [px, py, pw, ph] = area("library-play");
            let [sx, sy, _, _] = area("library-shuffle");
            let [lx, ly, lw, lh] = area("library-saved");
            assert!(
                px + pw <= x + w + 1.,
                "Play at {px} + {pw} in {x} + {w} at {zoom}%"
            );
            assert!(ly + lh <= sy || lx + lw <= sx, "tabs overlap Shuffle");
            let first = rt.state.browse.order.index(0).unwrap();
            let [_, y, _, _] = area(&format!("{SONG}{first}"));
            assert!(py + ph <= y + 1., "Play overlaps the first song");
        }
    }

    /// At rest for what it is called, and then for the words beside how many
    /// were found.
    #[cfg(feature = "probe")]
    #[test]
    fn the_find_field_has_room_for_words_in_a_narrow_window() {
        use rune::tooling::HeadlessScopeGuard;
        let _scope = HeadlessScopeGuard::enter();
        let s = crate::probe::start("still-library", true).unwrap();
        let mut rt = crate::browse::tests::still(s, (480., 800.));
        rt.click("library-find");
        rt.frame(0.3);
        let [x, _, w, _] = rt.presented("browse-find").unwrap().0;
        let name = slots::wide("Find in your library", Type::SecondLine.style(), 0.);
        assert!(w - 72. >= name, "{w} for {name}");
        rt.key(Key::Text("s".into()).into());
        rt.frame(0.3);
        let all = rt.elements();
        let count = all.iter().find(|e| {
            let said = e.text.as_deref().unwrap_or_default();
            said.contains(" of ") && e.rect[0] > x && e.rect[0] < x + w
        });
        let left = count.expect("no count").rect[0] - x - 36.;
        assert!(left >= 120., "{left} beside the count");
    }
}
