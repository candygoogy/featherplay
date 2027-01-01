use std::borrow::Cow;
use std::sync::Arc;

use featherplay_controller::catalog::Source;
use featherplay_controller::stats::Now;
use featherplay_core::filters::Filtered;
use featherplay_core::model::{LikeStatus, Track, TrackId, VideoType};
use featherplay_core::text::plain;
use featherplay_core::{tr, trn};
use featherplay_store::CardSize;
use featherplay_ytm::HomeItem;
use rune::{Color, El, GrowthSpec, Key, Mods, Tx, col, el, row};

use super::marks::{Line, Sought};
use super::{Action, Page, Pick, PlaylistSort, Rows, State, Tab, data, playlist, playlist_rows};
use crate::carry::{self, Carry, Lifted};
use crate::prepare;
use crate::ui::parts::pop::Aimed as _;
use crate::ui::parts::{Say, list};
use crate::ui::tokens::{Type, radius, space};
use crate::ui::{Icon, Theme, body, face, line, motion, parts, target, track_duration_at};

pub(crate) const ROW: f32 = 56.;

// Only mounted rows need a live translation. Neighbours displaced by the same
// number of places share one source, including their hit targets.
pub(super) struct Gap {
    slots: Vec<usize>,
    undo: bool,
    start: Option<f64>,
    left: f32,
    offsets: std::cell::RefCell<std::collections::HashMap<i32, rune::Live<[f32; 2]>>>,
}

impl Gap {
    pub(super) fn new(mut slots: Vec<usize>, undo: bool) -> Option<Box<Self>> {
        if slots.is_empty() {
            return None;
        }
        if !undo {
            // Each earlier removal shifts the later gaps up one slot.
            for (i, slot) in slots.iter_mut().enumerate() {
                *slot -= i;
            }
        }
        Some(Box::new(Self {
            slots,
            undo,
            start: None,
            left: ROW,
            offsets: Default::default(),
        }))
    }

    fn row(&self, item: El, slot: usize) -> El {
        let n = self.slots.partition_point(|&i| i <= slot);
        if n == 0 || (self.undo && self.slots[n - 1] == slot) {
            return item;
        }
        let shift = if self.undo { -(n as i32) } else { n as i32 };
        let mut offsets = self.offsets.borrow_mut();
        let offset = offsets
            .entry(shift)
            .or_insert_with(|| rune::Live::new([0., self.left * shift as f32]));
        item.live_offset(&*offset)
    }
}

impl super::Browse {
    pub(crate) fn poll_rows(&mut self, tx: &mut Tx, snap: bool) {
        let Some(gap) = &mut self.order.gap else {
            return;
        };
        let now = tx.clock();
        let elapsed = now - *gap.start.get_or_insert(now);
        let done = snap || elapsed >= 0.15 || (elapsed > 0. && gap.offsets.get_mut().is_empty());
        gap.left = if done {
            0.
        } else {
            ROW * (1. - elapsed as f32 / 0.15).powi(3)
        };
        for (&shift, offset) in gap.offsets.get_mut() {
            offset.set([0., gap.left * shift as f32]);
        }
        if done {
            self.order.gap = None;
        } else {
            tx.wake_after(std::time::Duration::ZERO);
        }
    }

    pub(crate) fn prepare_version(&self) -> (u64, u64) {
        (self.generation, self.order.revision)
    }
}

impl State {
    pub(crate) fn browse_song(&self, group: usize, index: usize) -> Option<&Track> {
        self.browse
            .content
            .groups
            .get(group)?
            .rows
            .tracks()?
            .get(index)
    }

    /// The first song of the list that is open, once it is known, and which visit it is.
    pub(crate) fn list_opens_with(&self) -> Option<(u64, &Track)> {
        let b = &self.browse;
        let known = matches!(self.page, Page::List | Page::Library) && !b.content.preview;
        let first = known.then(|| self.browse_visible_song(0)).flatten()?;
        Some((b.visit, first))
    }

    pub(crate) fn browse_visible_song(&self, slot: usize) -> Option<&Track> {
        self.browse_song(0, self.browse.order.index(slot)?)
    }
}

// Keep the occurrence and its source together, even across a virtual row recycle.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Song {
    Browse(Pick),
    History(u64, usize),
    Stats(u64, usize),
}

impl Song {
    fn playing<'a>(self, s: &'a State, track: &Track) -> Option<&'a crate::playing::Seen> {
        crate::playing::song(s, track).filter(|_| match self {
            Self::Browse(pick) => crate::playing::matches_entry(s, pick.index),
            _ => true,
        })
    }

    fn slot(self) -> String {
        match self {
            Self::Browse(p) => format!("{}-{}-{}", p.generation, p.group, p.index),
            Self::Stats(g, i) => format!("stats-{g}-{i}"),
            Self::History(g, i) => format!("day-{g}-{i}"),
        }
    }

    fn keys(self, tile: El, key: String, selectable: bool) -> El {
        tile.on_key_preview(move |s: &mut State, event, tx| {
            if tx.focused() != Some(&key) {
                return false;
            }
            let play = event.key == Key::Enter && event.mods.is_empty();
            let down = event.key == Key::Down && event.mods == Mods::ALT;
            if !play && !down && !parts::menu::menu_key(event) {
                return false;
            }
            if !tx.key_repeat() {
                // It moves the picked songs, wherever the focus is, and shows them.
                if down && selectable && crate::playlists::move_key(s, event, tx) {
                    return true;
                }
                parts::menu::focused(
                    tx,
                    &crate::scene::list(s),
                    Some(self.slot()),
                    move |s, tx, _| {
                        if play {
                            self.activate(s, Action::Play);
                        } else {
                            self.activate(s, Action::Menu);
                            crate::menus::anchor(s, tx);
                        }
                    },
                );
            }
            true
        })
    }

    fn key(self, part: &str) -> String {
        match self {
            Self::Browse(p) => format!("browse-{part}-{}-{}", p.group, p.index),
            Self::History(_, i) => format!("history-{part}-{i}"),
            Self::Stats(_, i) => format!("stats-{part}-{i}"),
        }
    }

    /// Whether one of its buttons has the focus from a press.
    pub(crate) fn held(self, s: &State) -> bool {
        let is = |part| s.holds(&self.key(part));
        s.held_tool.is_some() && ["add", "like", "menu"].into_iter().any(is)
    }

    fn item(self, s: &State) -> Option<(Arc<Source>, &Track)> {
        match self {
            Self::Browse(p) if s.browse.current(p) => {
                let source = s.browse.source.as_ref()?;
                if !crate::menus::current(s, source) {
                    return None;
                }
                Some((source.clone(), s.browse_song(p.group, p.index)?))
            }
            Self::History(g, i) => crate::home::history_song(s, g, i),
            _ => None,
        }
    }

    pub(crate) fn track(self, s: &State) -> Option<Cow<'_, Track>> {
        match self {
            Self::Stats(g, i) => crate::stats::top_song(s, g, i).map(Cow::Owned),
            _ => self.item(s).map(|(_, t)| Cow::Borrowed(t)),
        }
    }

    fn rating(self, s: &State) -> Option<(TrackId, LikeStatus)> {
        let (_, track) = self.item(s)?;
        Some((track.id.clone(), crate::menus::rating(s, track)))
    }

    /// What stands at its place now. A move that is taken back, or a removal while the rest
    /// is still being read, shifts the places under a press.
    fn at(self, s: &State) -> Option<(TrackId, Option<String>)> {
        let (_, track) = self.item(s)?;
        let entry = match self {
            Self::Browse(p) => {
                playlist_rows(s).and_then(|list| list.entries.get(p.index)?.as_ref())
            }
            _ => None,
        };
        Some((track.id.clone(), entry.map(|entry| entry.0.clone())))
    }

    /// Its heart.
    fn likes(self, button: El) -> El {
        let shown = move |s: &State| self.rating(s);
        crate::controls::of_rating(button, shown, move |s, _| self.toggle_like(s))
    }

    fn toggle_like(self, s: &mut State) {
        let Some((source, track)) = self.item(s) else {
            return;
        };
        if !s.following() {
            // More than one press can reach this row before it redraws.
            let next = if crate::menus::rating(s, track) == LikeStatus::Like {
                LikeStatus::Indifferent
            } else {
                LikeStatus::Like
            };
            crate::menus::rate(s, &track.id.clone(), next, source);
        }
    }

    fn activate(self, s: &mut State, action: Action) {
        match self {
            Self::Browse(p) => p.activate(s, action),
            Self::Stats(g, i) => crate::stats::activate(s, g, i, action),
            Self::History(g, i) => crate::home::activate_history(s, g, i, action),
        }
    }
}

pub(crate) fn episode_position(s: &State, track: &Track) -> Option<std::time::Duration> {
    let episodes = &s.browse.episodes;
    let at = if episodes.tracking.as_ref() == Some(&track.id) && current(s, track) {
        std::time::Duration::from_millis(s.position_ms)
    } else {
        episodes.position(&track.id)?
    };
    (!at.is_zero()).then_some(at)
}

pub(crate) fn episode_left(s: &State, track: &Track) -> Option<String> {
    episode_progress(s, track, false)
}

pub(crate) fn episode_progress(s: &State, track: &Track, compact: bool) -> Option<String> {
    let at = episode_position(s, track)?;
    let left = track
        .duration
        .and_then(|end| end.checked_sub(at))
        .filter(|d| !d.is_zero());
    Some(if let Some(left) = left {
        let minutes = left.as_secs().div_ceil(60).max(1);
        crate::ui::times::episode_minutes(minutes, compact)
    } else {
        let time = crate::ui::times::clock(at.as_secs());
        if compact {
            time
        } else {
            tr!("Played to {}", time)
        }
    })
}

pub(crate) fn current(s: &State, track: &Track) -> bool {
    s.current()
        .is_some_and(|c| c.id == track.id || c.video_version() == Some(&track.id))
}

pub(crate) fn card_size(size: CardSize, width: f32) -> (f32, f32) {
    let fits = |min: f32, gap: f32| ((width + gap) / (min + gap)).floor().max(2.);
    let standard = fits(176., 20.);
    let (columns, gap) = match size {
        CardSize::Compact => (fits(134., 16.), 16.),
        CardSize::Standard => (standard, 20.),
        CardSize::Large => (fits(220., 20.).min((standard - 1.).max(2.)), 20.),
    };
    ((((width + gap) / columns).floor() - gap).max(60.), gap)
}

pub(super) fn list(s: &State, group: usize, n: usize, tracks: bool, width: f32) -> El {
    let generation = s.browse.generation;
    // Rune rebuilds mounted cells on hover changes. Changing the key
    // version as well would make it check every offscreen row.
    let version = (generation, s.browse.order.revision);
    let list = col().w_full().key(format!("browse-group-{group}"));
    // An index into the unfiltered data is stable for the whole generation,
    // including duplicates. New pages only append to that underlying order.
    let key = move |s: &State, slot: usize| {
        let index = s.browse.order.index(slot).unwrap_or(slot);
        // Load more starts a new request on the same visit. Keep those
        // rows mounted, but recognise a different episode at this index
        // when the service sends back the opposite order.
        let b = &s.browse;
        if b.content.podcast
            && let Some(track) = b
                .content
                .groups
                .get(group)
                .and_then(|g| g.rows.tracks()?.get(index))
        {
            return format!("show-{}-{group}-{index}-{}", b.visit, track.id.0);
        }
        format!("{generation}-{group}-{index}")
    };
    let cell = move |s: &State, slot: usize, size: f32| {
        let b = &s.browse;
        let Some(index) = b.order.index(slot) else {
            return el();
        };
        let Some(g) = b
            .content
            .groups
            .get(group)
            .filter(|_| generation == b.generation)
        else {
            return el();
        };
        let pick = b.pick(group, index);
        let item = match &g.rows {
            Rows::Cards(items) => items
                .get(index)
                .map(|item| card(s, item, size, pick, false)),
            rows => rows
                .tracks()
                .and_then(|v| v.get(index))
                .map(|t| song(s, t, width, pick)),
        }
        .unwrap_or_else(el);
        if b.content.podcast {
            // Only rows that change places on a sort or Hide played take
            // on new ink. Keep the virtual key of each episode.
            let place = col()
                .key(format!("episode-slot-{slot}"))
                .w_full()
                .child(item);
            return col().w_full().child(motion::answers(
                place,
                b.order.finding || s.wheel.reduced.get(),
            ));
        }
        match &b.order.gap {
            Some(gap) if group == 0 => gap.row(item, slot),
            _ => item,
        }
    };
    if tracks {
        let list = list
            .growth(GrowthSpec::default())
            .virtual_rows(
                n,
                if s.library() == Page::List
                    && matches!(s.browse.detail, Some(super::Detail::Album(_)))
                {
                    crate::ui::tokens::height::ALBUM_SONG
                } else {
                    ROW
                },
                move |s: &State, i| key(s, i).into(),
                move |s: &State, slot| cell(s, slot, 40.),
            )
            // As many as Rune keeps by itself at rest, but two or three songs
            // at a time. A dozen in one frame are late at 240 Hz.
            .virtual_overscan(0.75, 0.65)
            .virtual_rows_version(version)
            .virtual_rows_append_only();
        // Earlier groups on an artist or in All are fixed-size previews.
        // Reserve their extent so shelves below never overlap growing rows.
        // The music rows keep the same parent while YouTube answers. Reparenting
        // a virtual list would lose a press or keyboard focus on those rows.
        let content = &s.browse.content;
        let list = if group + 1 < content.groups.len() || (group == 0 && content.videos.is_some()) {
            col().w_full().h(n as f32 * ROW).child(list)
        } else {
            list
        };
        // The first track group is the list itself or the artist's top
        // songs. Video and live shelves still respond to individual hovers.
        if group == 0
            && !matches!(
                s.browse.content.groups[group].name,
                "Videos" | "Live performances"
            )
        {
            prepare::List::Browse.watch(list)
        } else {
            list
        }
    } else {
        let (size, gap) = card_size(s.settings.card_size, width);
        list.gap(gap)
            .virtual_grid(
                n,
                (size, size + 58.),
                move |s: &State, i| key(s, i).into(),
                move |s: &State, slot| cell(s, slot, size),
            )
            .virtual_rows_version(version)
    }
}

/// Only the short groups in All and on an artist run sideways. Show all
/// and the filtered results still use the full grid.
pub(super) fn shelf(
    s: &State,
    group: usize,
    n: usize,
    width: f32,
    edges: &list::ShelfEdges,
    mut heading: El,
) -> El {
    use crate::ui::size::Class;
    let (side, gap) = match s.class() {
        Class::Narrow => (148., 16.),
        Class::Medium => (156., 16.),
        Class::Wide => (164., 20.),
        Class::ExtraWide => (176., 20.),
    };
    let (side, columns, span) = if s.fit_shelves() {
        let (side, columns) = crate::ui::size::fit_covers(width, gap, side);
        (side, columns, width)
    } else {
        let columns = ((width + gap) / (side + gap)).floor().max(1.);
        (side, columns as usize, columns * (side + gap) - gap)
    };
    let height = side + crate::ui::parts::list::card_text(false);
    let stride = side + gap;
    let generation = s.browse.generation;
    let revision = s.browse.order.revision;
    let key = format!("shelf-{generation}-{group}");
    let tiles = row()
        .key("cards")
        .h_full()
        .gap(gap)
        .virtual_cols(
            n,
            side,
            move |_: &State, index| format!("{generation}-{group}-{index}").into(),
            move |s: &State, index| {
                let pick = Pick {
                    generation,
                    revision,
                    group,
                    index,
                };
                if s.browse.current(pick)
                    && let Some(Rows::Cards(items)) =
                        s.browse.content.groups.get(group).map(|g| &g.rows)
                    && let Some(item) = items.get(index)
                {
                    return card(s, item, side, pick, true)
                        .scroll_snap_align(rune::ScrollSnapAlign::Start);
                }
                el()
            },
        )
        // Give every column its new width. Otherwise offscreen cards keep
        // their old measurements and push the first cover off its mark.
        .virtual_row_heights(move |_: &State, _| side)
        .virtual_row_heights_version(side.to_bits())
        // The arrows need a whole page of snap targets on either side.
        .virtual_overscan(1.5, 1.25)
        .virtual_rows_version((generation, revision));
    let last = n.saturating_sub(columns);
    let first = s.browse.order.shelves.get(&group).copied().unwrap_or(0);
    let at = first.min(last);
    let saved = at as f32 * stride;
    let restore = key.clone();
    let right = edges.right + edges.extra + width - span;
    let strip = row()
        .key(key.clone())
        .ml(-edges.left)
        .size(edges.span(width), height)
        .scroll_x()
        .scroll_margin(edges.left)
        .scroll_padding_sides([0., right, 0., edges.left])
        .scroll_snap_type(rune::ScrollSnapType::x_mandatory())
        .on_mount(move |_: &mut State, tx| {
            if saved > 0. {
                tx.scroll_to_instant(restore.clone(), saved, 0.);
            }
            tx.live_only();
        })
        .on_scroll_offset_state(move |s: &mut State, pos, tx| {
            if s.browse.generation == generation {
                // A resting edge may be off by less than half a point.
                let first = ((pos.offset[0] - 0.5) / stride).ceil() as usize;
                let old = s.browse.order.shelves.insert(group, first).unwrap_or(0);
                if (old == 0, old >= last) != (first == 0, first >= last) {
                    return;
                }
            }
            tx.live_only();
        })
        .child(el().w(edges.left).shrink_by(0.))
        .child(tiles)
        .child(el().w(right).shrink_by(0.))
        .child(crate::ui::parts::reveal_on_width(key.clone(), span, None));
    // On remount the saved card may be beyond the mounted snap targets.
    let strip = if saved > 0. {
        strip.child(
            el().absolute(edges.left + saved, 0.)
                .size(side, height)
                .inert()
                .scroll_snap_align(rune::ScrollSnapAlign::Start),
        )
    } else {
        strip
    };
    if n > columns {
        if s.browse.content.groups[group].more.is_none() {
            heading = heading.child(el().grow(1.));
        }
        let mut arrows = row().mr(-4.);
        for (dir, enabled) in [(-1, at > 0), (1, at < last)] {
            let id = format!("{key}-{dir}");
            let key = key.clone();
            let press = move |s: &mut State, tx: &mut Tx| {
                if s.browse.generation == generation {
                    // Keep a snap target even before the next page has mounted.
                    let at = s.browse.order.shelves.entry(group).or_default();
                    *at = if dir > 0 {
                        (*at + columns).min(last)
                    } else {
                        at.saturating_sub(columns)
                    };
                    tx.scroll_to(key.clone(), *at as f32 * stride, 0.);
                }
            };
            let button = list::shelf_arrow(s, &id, dir > 0, enabled, press);
            arrows = arrows.child(button);
        }
        heading = heading.child(arrows);
    }
    col()
        .w(width)
        .gap(9.)
        .child(heading)
        .child(edges.window(strip, 0., n > columns))
}

fn card(s: &State, item: &HomeItem, size: f32, pick: Pick, shelf: bool) -> El {
    let (image, caption) = match item {
        HomeItem::Album(a) => (
            s.image(a.thumbnail.as_deref(), size),
            data::album_caption(s, pick.index, a),
        ),
        HomeItem::Artist(a) => (
            super::view::portrait(s, a.thumbnail.as_deref(), size).0,
            s.tr("Artist"),
        ),
        HomeItem::Playlist(p) => (
            s.image(p.thumbnail.as_deref(), size),
            p.author
                .clone()
                .or_else(|| p.views.clone())
                .unwrap_or_else(|| {
                    s.tr(if super::podcast_playlist(&p.id.0) {
                        "Podcast"
                    } else {
                        "Playlist"
                    })
                }),
        ),
        HomeItem::Track(track) => (s.cover(track, size), data::artists(&track.artists)),
    };
    let name = plain(data::card_name(item));
    let frame = super::view::frame(item);
    let menu = move |s: &mut State| pick.activate(s, Action::Menu);
    let play = (!s.following()).then(|| {
        let play = s.tr("Play {}").replace("{}", &name);
        let key = format!("browse-card-play-{}-{}", pick.group, pick.index);
        list::card_play(Say::new(&key, &play), size)
            .on_secondary_press(crate::menus::opener::secondary(menu))
            .on_press(move |s: &mut State| pick.activate(s, Action::Cover))
    });
    let key = format!("browse-card-more-{}-{}", pick.group, pick.index);
    let more = list::card_more(Say::new(&key, &s.tr("More")), size)
        .on_press(crate::menus::opener::button(&key, menu));
    let playing = crate::playing::item(s, item);
    let mut label = name.to_string();
    crate::playing::tell(s, &mut label, playing);
    let face = list::Card {
        side: size,
        hover_held: s.theme.hover_held,
        playing,
        frame,
        by: &plain(&caption),
        end: match item {
            HomeItem::Album(a) if s.library() == Page::Search && size >= 148. => {
                a.year.as_deref().unwrap_or_default()
            }
            _ => "",
        },
        ..Default::default()
    };
    let key = format!(
        "browse-card-{}-{}-{}",
        pick.group,
        pick.index,
        data::card_id(item)
    );
    let button = list::card(
        &s.look,
        Say::new(&key, &name),
        face,
        image.radius(frame.corner(size)),
        play,
        more,
        |mark| mark,
    )
    .label(&label)
    .on_secondary_press(crate::menus::opener::secondary(menu))
    .on_press(move |s: &mut State| pick.activate(s, Action::Play));
    let button = carry::cover(
        if shelf {
            button.no_focus_ring()
        } else {
            button
        },
        item,
        move |s| {
            let b = &s.browse;
            if !b.current(pick) {
                return None;
            }
            let Rows::Cards(items) = &b.content.groups.get(pick.group)?.rows else {
                return None;
            };
            Some((b.writes(&s.transport.catalog)?, items.get(pick.index)?))
        },
        menu,
    );
    // The virtual cell's key changes on every read. Keep the focus target
    // inside it, as for songs, so Back can find the same result again.
    let cell = el().w(size).child(super::watch_card(s, button, item));
    if !shelf {
        return cell;
    }
    // Draw above the artwork, clear of the title and the shelf's fade.
    cell.child(
        el().absolute(0., 0.)
            .size(size, size)
            .radius(frame.corner(size))
            .focus_ring_for(key, 2., -2., s.look.ink)
            .a11y_hidden(),
    )
}

fn song(s: &State, track: &Track, width: f32, pick: Pick) -> El {
    if s.library() != Page::Library
        && !s.browse.content.podcast
        && track.video_type != VideoType::Episode
    {
        // The virtual list owns its cell key. Leave the key of the actual
        // target beneath it for focus, selection and the menu anchor.
        return row().w_full().child(page_song(s, track, width, pick));
    }
    Song::Browse(pick).view(s, track, width)
}

/// Why this song is passed over, with the page's words for one that can't play.
fn skipped(s: &State, track: &Track, refused: Option<&'static str>) -> Option<String> {
    let why = if let Some(refused) = refused {
        refused
    } else if s.following() {
        return None;
    } else {
        match s.filters.why(track)? {
            Filtered::Explicit => "Skipped: explicit",
            Filtered::Artist => "Skipped: you blocked this artist",
        }
    };
    Some(s.tr(why))
}

fn page_song(s: &State, track: &Track, width: f32, pick: Pick) -> El {
    use crate::ui::parts::{Glyph, Inks, Say, button as buttons};
    let b = &s.browse;
    let song = Song::Browse(pick);
    let list_page = s.library() == Page::List;
    let album = list_page && matches!(b.detail, Some(super::Detail::Album(_)));
    let wide = super::search_filter(s) == Some(super::SearchFilter::Videos);
    let videos = wide || super::showing_videos(s);
    let views = b.content.video_views.get(&track.id).filter(|_| {
        matches!(
            b.content.groups[pick.group].name,
            "Videos" | "Live performances"
        )
    });
    let albums = !album && width >= 656. && views.is_none() && !videos;
    let sought = Sought::of(s);
    let told = sought.song(track, albums && song.added(s).is_none());
    let name = told.title.text;
    let credit = &told.by.text;
    let mut label = format!("{name} · {credit}");
    let station = crate::radio::row_state(s, track, false, &mut label);
    let playing = song.playing(s, track);
    let liked = crate::menus::rating(s, track) == LikeStatus::Like;
    let selectable = playlist_rows(s).is_some();
    let key = song.row_key(s);
    let unavailable = s.refused.contains(&track.id);
    let skip = skipped(s, track, unavailable.then_some("Unavailable"));
    if let Some(reason) = &skip {
        label.push_str(" · ");
        label.push_str(reason);
    }
    if let Some(views) = views {
        label.push_str(" · ");
        label.push_str(views);
    }
    let columns = if album && b.content.plays.any() {
        let count = b.content.plays.at(pick.index).filter(|_| !unavailable);
        if let Some(count) = count {
            label.push_str(" · ");
            label.push_str(&count.full);
        }
        (width > 376.).then(|| {
            let mut area = row().w(84.).center_y().justify_end();
            if let Some(count) = count {
                let ink = if count.standout {
                    s.theme.text
                } else {
                    s.theme.dim
                };
                let weight = if count.standout { 700. } else { 400. };
                area = area.child(
                    line(&count.short, 13., weight, ink)
                        .max_w(84.)
                        .help(&count.full)
                        .a11y_hidden(),
                );
            }
            area
        })
    } else if let Some(views) = views {
        (width >= 656.).then(|| {
            let room = ((width - 180.) * 0.36).floor();
            crate::ui::muted(&s.theme, views)
                .w(room)
                .help_when_truncated(views)
        })
    } else if albums {
        Some(album_column(
            s,
            track,
            song,
            sought.in_albums(),
            ((width - 180.) * 0.36).floor(),
            1.,
        ))
    } else {
        None
    };
    if station.is_none() {
        crate::playing::tell(s, &mut label, playing);
    }
    let live = s.live().filter(|_| {
        station.is_some() && current(s, track) && crate::playing::matches_entry(s, pick.index)
    });
    let play_text = match live {
        Some(state) => s.tr(crate::radio::play(state)),
        None => crate::playing::press(s, crate::playing::state(playing)),
    };
    let play = target(
        &s.theme,
        &song.key("track"),
        &format!("{play_text} · {name} · {credit}"),
    )
    .press_group()
    .on_aimed_press(
        move |s| song.at(s),
        move |s: &mut State, _| pick.activate(s, Action::Cover),
    )
    .on_secondary_press(crate::menus::opener::secondary(move |s| {
        pick.activate(s, Action::Menu)
    }));
    let play = if station.is_some() {
        if crate::radio::finished(live).is_some() {
            play.disabled(true).help(s.theme.tooltip(&label))
        } else {
            play.help(s.theme.tooltip(&format!("{play_text} · {label}")))
        }
    } else {
        play
    };
    let play = prepare::Row::Song(song).press(play);
    let end = |part: &str, action: &'static str, glyph, on| {
        let text = s.tr(action);
        let key = song.key(part);
        let button = buttons::round(
            &s.look,
            Inks::plain(&s.look),
            buttons::Spot::Row,
            Say::new(&key, &format!("{text} · {name}")),
            glyph,
            on,
        );
        parts::keeps(button, &key).help(s.theme.tooltip(&text))
    };
    let add = end("add", "Add to playlist", Glyph::Plus, buttons::On::Never).on_aimed_press(
        move |s| song.at(s),
        move |s: &mut State, _| {
            if let Some((source, track)) = song.item(s) {
                let track = track.clone();
                crate::playlists::add(s, source, vec![track]);
            }
        },
    );
    let like = if s.following() {
        el().size(32., 32.)
    } else {
        let (word, glyph, on) = if liked {
            ("Remove like", Glyph::Liked, buttons::On::Icon)
        } else {
            ("Like", Glyph::Heart, buttons::On::Off)
        };
        song.likes(end("like", word, glyph, on))
    };
    let word = crate::menus::track_menu_label(track);
    let more = end("menu", word, Glyph::More, buttons::On::Never).on_aimed_press(
        move |s| song.at(s),
        crate::menus::opener::button(&song.key("menu"), move |s| pick.activate(s, Action::Menu)),
    );
    let time = track
        .duration
        .map(crate::ui::times::length)
        .unwrap_or_default();
    // Why it is passed over stands in for the artist, unless somebody looks for that.
    let hides = skip.is_some() && !told.kept || album && b.content.single_artist;
    let mut second = if hides { Line::default() } else { told.by };
    if let Some(why) = &skip {
        second = second.then(" · ", why, &[]);
    } else if let Some(views) = views.filter(|_| width < 656.) {
        second = second.then(" · ", views, &[]);
    }
    let said = crate::playing::says(s, playing);
    let of = list::Song {
        title: &name,
        by: &second.text,
        time: &time,
        number: album.then_some(pick.index as u32 + 1),
        playing,
        said: &said,
        chosen: selectable && crate::playlists::selected(s, pick.index),
        liked: liked && station.is_none(),
        held: song.held(s),
    };
    let mut tile = list::song_with(
        &s.look,
        Say::new(&key, &label),
        of,
        (!album).then(|| {
            if wide {
                s.video_cover(track, list::VIDEO_WIDTH, 40.)
            } else {
                s.cover(track, 40.)
            }
        }),
        more,
        list::SongSlots {
            play: Some(play),
            status: station.map(|state| crate::radio::badge(state, s.look.ink)),
            wide,
            columns,
            title: None,
            found: [&told.title.found, &second.found],
            actions: Some([add, like]),
        },
    )
    .role("listitem")
    .press_fill(s.theme.pressed())
    .on_secondary_press(crate::menus::opener::secondary(move |s| {
        pick.activate(s, Action::Menu)
    }))
    .on_double_press(move |s: &mut State| pick.activate(s, Action::Play));
    // Dragging sets the first press action. Selection comes after it.
    tile = song.lifts(s, tile);
    if selectable {
        let act = move |s: &mut State, tx: &mut Tx| {
            if s.browse.current(pick) {
                crate::playlists::pick(s, pick.index, pick.revision, tx.mods());
            }
        };
        tile = tile.on_aimed_press(move |s| song.at(s), act);
    }
    if s.theme.hover_held {
        tile = tile
            .hover_passes_below()
            .hover_fill(rune::Color::TRANSPARENT);
    }
    song.keys(tile, key, selectable)
}

impl Song {
    // Keep the focus targets of account and episode lists when picks are available.
    fn row_key(self, s: &State) -> String {
        match self {
            Self::Browse(p) if playlist(s).is_some() => format!("playlist-pick-{}", p.index),
            Self::Browse(_) => self.key("row"),
            _ => self.key("play"),
        }
    }

    /// When it came into the playlist, where the row says that and not the album.
    /// The source index keeps each date with its occurrence through Find and sorting.
    fn added(self, s: &State) -> Option<u64> {
        let Self::Browse(pick) = self else {
            return None;
        };
        let b = &s.browse;
        match &b.content.groups.get(pick.group)?.rows {
            Rows::Playlist(p) if b.order.sort == PlaylistSort::DateAdded => {
                p.added.get(pick.index).copied().flatten()
            }
            _ => None,
        }
    }

    pub(crate) fn view(self, s: &State, track: &Track, width: f32) -> El {
        let pick = self;
        let t = &s.theme;
        let episode = track.video_type == VideoType::Episode
            || matches!(self, Self::Browse(_)) && s.browse.content.podcast;
        let unavailable = s.refused.contains(&track.id);
        let skip = skipped(
            s,
            track,
            unavailable.then_some("This song isn't available."),
        );
        let show_row = matches!(self, Self::Browse(_))
            && s.browse.content.podcast
            && track.video_type == VideoType::Episode;
        let sought = match self {
            Self::Browse(_) => Sought::of(s),
            _ => Sought::default(),
        };
        let show_album = width >= 640.
            && !sought.show
            && !show_row
            && !matches!(s.browse.detail, Some(super::Detail::Album(_)) if s.library() == Page::List);
        let told = sought.song(track, show_album && self.added(s).is_none());
        let name = told.title.text;
        let mut by = told.by;
        if !sought.show
            && let Some(info) = &track.episode
        {
            let date = info.date.as_deref().unwrap_or_default();
            if matches!(self, Self::Browse(_)) && s.library() == Page::Search {
                let show = info.show.as_ref().map(|p| plain(&p.title));
                by = Line::of(date, &[]).then(" · ", show.as_deref().unwrap_or(&by.text), &[]);
            } else {
                by = by.then(" · ", date, &[]);
            }
        }
        let compact = show_row && width < 400.;
        let played = episode && s.browse.episodes.played(&track.id);
        let progress = if played {
            Some(s.tr("Played"))
        } else if episode {
            episode_left(s, track)
        } else {
            None
        };
        if let Some(text) = &progress {
            by = by.then(" · ", text, &[]);
        }
        // At high zoom keep room for the title. The complete second line
        // is still available on hover and in the row's accessible name.
        if compact && let Some(duration) = track.duration {
            by = by.then(" · ", &crate::ui::times::length(duration), &[]);
        }
        let mut label = if by.text.is_empty() {
            name.clone()
        } else {
            format!("{name} · {}", by.text)
        };
        if let Some(reason) = &skip {
            label.push_str(" · ");
            label.push_str(reason);
        }
        let playing = self.playing(s, track);
        crate::playing::tell(s, &mut label, playing);
        let (group, mut tile) = self.frame(s, &label);
        let narrow = width < 520.;
        let notes = if show_row {
            s.tr("Notes")
        } else {
            String::new()
        };
        let notes_width = if show_row {
            parts::slots::wide(&notes, Type::Button.style(), 8.)
        } else {
            0.
        };
        let right = if show_row {
            notes_width + list::ACTION + space::ROW_REACH + if compact { list::ACTION } else { 66. }
        } else if episode {
            116.
        } else if narrow {
            100.
        } else {
            156.
        };
        let alpha = if skip.is_some() { 0.45 } else { 1. };
        // Somebody looks for the artist, so why it is passed over comes after that.
        let instead = skip.as_ref().filter(|_| !told.kept);
        if let Some(why) = skip.as_ref().filter(|_| told.kept) {
            by = by.then(" · ", why, &[]);
        }
        // Preserve the full date and length for hover, focus and Find.
        let second = progress
            .as_deref()
            .filter(|_| compact && !told.kept && skip.is_none())
            .unwrap_or(&by.text);
        let artist = parts::say(second, Type::SecondLine, t.dim.alpha(alpha));
        let artist = if second == by.text {
            list::lit(&s.look, artist, &by.found).help_when_truncated(&by.text)
        } else {
            artist.help(&by.text)
        }
        .w_full();
        let ink = if played { t.dim } else { t.text };
        let name_line = parts::say(&name, Type::RowTitle, ink.alpha(alpha));
        let mut name_line =
            list::lit(&s.look, name_line, &told.title.found).help_when_truncated(&name);
        if !played || show_row {
            name_line = name_line.w_full();
        }
        if let Some(sign) = playing.filter(|_| skip.is_none()) {
            name_line = sign.title(name_line);
        }
        if played && !show_row {
            name_line = row()
                .w_full()
                .center_y()
                .gap(6.)
                .child(name_line.shrink().min_w(0.))
                .child(motion::answers(
                    Icon::Check.element(16., t.dim).key("episode-played"),
                    s.wheel.reduced.get(),
                ));
        }
        let mut details = col()
            .pl(12.)
            .pr(if show_album { 16. } else { 0. })
            .grow(1.)
            .min_w(0.)
            .child(name_line);
        if let Some(reason) = instead {
            details = details.child(
                row().w_full().child(artist.group_opacity(1., 0.)).child(
                    parts::say(reason, Type::SecondLine, t.dim)
                        .w_full()
                        .absolute(0., 0.)
                        .group_opacity(0., 1.)
                        .help_when_truncated(reason),
                ),
            );
        } else {
            let said = crate::playing::says(s, playing);
            details = details.child(match playing.filter(|_| skip.is_none()) {
                Some(sign) => sign.second(&s.look, &said, artist),
                None => artist,
            });
        }
        tile = tile.child(self.cover(s, track, &label)).child(details);
        // Keep the action slots even on a track with no duration.
        if show_album {
            let column = ((width - 60. - right) * 0.38).floor();
            let words = sought.in_albums();
            tile = tile.child(album_column(s, track, pick, words, column, alpha));
        }
        let rate = !episode && !s.following();
        let mut tools = row().w(right).h(ROW);
        if !compact && let Some(duration) = track.duration {
            let time = track_duration_at(t, duration, 14.).color(t.dim.alpha(alpha));
            let time = if self.held(s) {
                time.opacity(0.)
            } else {
                time.group_opacity(1., 0.)
            };
            tools = tools.child(
                row()
                    .w(right - space::ROW_REACH)
                    .h(ROW)
                    .justify_end()
                    .center_y()
                    .child(time),
            );
        }
        if track.video_type == VideoType::Episode {
            let key = self.key("details");
            let info = if show_row {
                face(
                    t,
                    target(t, &key, &format!("{notes} · {name}")),
                    16.,
                    0.96,
                    (t.hover, t.pressed()),
                )
                .size(notes_width, list::ACTION)
                .child(parts::say(&notes, Type::Button, t.dim).group_color(t.text))
                .absolute(0., 12.)
            } else {
                let label = s.tr("Episode details");
                list::tool(
                    &s.look,
                    parts::Say::new(&key, &label),
                    parts::Glyph::Info,
                    None,
                    false,
                )
                .label(format!("{label} · {name}"))
                .absolute((right - space::ROW_REACH - 66. - list::ACTION).max(0.), 12.)
            }
            .on_aimed_press(
                move |s| pick.at(s),
                move |s: &mut State, _| {
                    if let Some(track) = pick.track(s) {
                        super::episode_details(s, track.into_owned());
                    }
                },
            );
            tools = tools.child(info);
            if show_row {
                tools = tools.child(
                    self.played_button(s, &name, played)
                        .absolute(notes_width, 12.),
                );
            }
        }
        if rate {
            let liked = crate::menus::rating(s, track) == LikeStatus::Like;
            let liked_list = (s.library() == Page::Library && s.browse.tab == Tab::Liked)
                || matches!(self, Self::Browse(_))
                    && s.browse.content.list_id().is_some_and(|id| {
                        featherplay_ytm::convert::bare_playlist_id(&id.0) == "LM"
                    });
            let keep = liked && !narrow && !liked_list;
            let (action, glyph) = if liked {
                ("Remove like", Icon::Unlike)
            } else {
                ("Like", Icon::Like)
            };
            let key = self.key("like");
            let like = pick
                .likes(tool(t, &key, &s.tr(action), &name, glyph))
                .absolute(right - space::ROW_REACH - list::TIME - list::ACTION, 12.);
            tools = tools.child(if keep {
                like
            } else {
                parts::revealed(s, like, &key)
            });
        }
        let menu = s.tr(crate::menus::track_menu_label(track));
        tools = tools.child(self.menu(s, &menu, &name, right));
        group.child(tile.child(tools))
    }

    fn played_button(self, s: &State, name: &str, played: bool) -> El {
        let t = &s.theme;
        let action = s.tr(if played {
            "Mark as unplayed"
        } else {
            "Mark as played"
        });
        let enabled = s.browse.episodes.available && s.rooms.view.is_none();
        let circle = el().size(16., 16.).radius(8.).center();
        let circle = if played {
            circle
                .fill(t.solid)
                .child(Icon::Check.element(13., t.on_solid))
        } else {
            circle.border(1.5, t.dim)
        };
        let circle = motion::answers(
            circle.key(if played { "played" } else { "unplayed" }),
            s.wheel.reduced.get(),
        );
        let target =
            target(t, &self.key("played"), &format!("{action} · {name}")).help(t.tooltip(&action));
        let target = if s.rooms.view.is_some() {
            let why = s.tr(crate::rooms::PACED);
            target.aria_disabled(true).description(&why).help_row(why)
        } else {
            target.disabled(!enabled)
        };
        face(t, target, 16., 0.96, (t.hover, t.pressed()))
            .checked(played)
            .size(list::ACTION, list::ACTION)
            .child(circle.opacity(if enabled { 1. } else { 0.42 }))
            .on_aimed_press(
                move |s| self.at(s),
                move |s: &mut State, _| {
                    if s.browse.episodes.available
                        && s.rooms.view.is_none()
                        && let Some((source, track)) = self.item(s)
                        && track.video_type == VideoType::Episode
                        && s.browse.episodes.played(&track.id) == played
                    {
                        s.send(featherplay_controller::controller::Action::MarkEpisode(
                            track.id.clone(),
                            !played,
                            source,
                        ));
                    }
                },
            )
    }

    pub(crate) fn menu(self, s: &State, label: &str, name: &str, width: f32) -> El {
        let key = self.key("menu");
        let menu = tool(&s.theme, &key, label, name, Icon::More)
            .absolute(width - list::ACTION - space::ROW_REACH, 12.)
            .on_press(crate::menus::opener::button(&key, move |s| {
                self.activate(s, Action::Menu)
            }));
        parts::revealed(s, menu, &key)
    }

    /// What a drag of its row takes along: every song that is picked, if it is
    /// one of them.
    fn carry(self, s: &State) -> Option<Carry> {
        if let Self::Browse(p) = self
            && s.browse.current(p)
        {
            if playlist_rows(s).is_some() {
                return crate::playlists::lifted(s, p.index);
            }
            if s.library() == Page::Library {
                return super::view::carry_song(s, p.index);
            }
        }
        let (source, track) = self.item(s)?;
        let song = vec![HomeItem::Track(track.clone())];
        Some(Carry::new(song, source, Lifted::Elsewhere))
    }

    /// Its row can be dragged onto a playlist, and in one with an order of the
    /// person's own to another place.
    fn lifts(self, s: &State, tile: El) -> El {
        let row = prepare::Row::Song(self);
        let tile = row.hover(tile);
        let Some((_, track)) = self.item(s).filter(|_| s.signed_in) else {
            return row.press(tile);
        };
        // The row, and the song that stands in it now.
        let id = format!("{} {}", self.key("row"), track.id.0);
        let also = move |s: &mut State, on, tx: &mut Tx| row.pressed(s, on, tx);
        let tile = carry::lifts(tile, &id, move |s| self.carry(s), also);
        let menu = crate::menus::opener::secondary(move |s| self.activate(s, Action::Menu));
        match self {
            Self::Browse(p) if crate::playlists::moves(s) => {
                crate::playlists::movable(s, tile, &id, (p.index, p.revision), menu)
            }
            _ => carry::rests(carry::shows(tile), &id, menu),
        }
    }

    pub(crate) fn frame(self, s: &State, label: &str) -> (El, El) {
        let t = &s.theme;
        let pick = self;
        let selectable = match self {
            Self::Browse(p) if playlist_rows(s).is_some() => Some(p),
            _ => None,
        };
        let shelved = match self {
            Self::Browse(p) if s.library() == Page::Library && s.browse.tab.songs() => Some(p),
            _ => None,
        };
        let selected = selectable.is_some_and(|p| crate::playlists::selected(s, p.index))
            || shelved.is_some_and(|p| super::view::song_picked(s, p.index));
        let key = self.row_key(s);
        let mut tile = row()
            .w_full()
            .h(ROW)
            .center_y()
            .radius(radius::ROW)
            .pl(space::ROW_REACH)
            .role("listitem")
            .label(label)
            .hit()
            .press_fill(t.pressed())
            .on_secondary_press(crate::menus::opener::secondary(move |s| {
                pick.activate(s, Action::Menu)
            }))
            .on_double_press(move |s: &mut State| pick.activate(s, Action::Play));
        if let Some(pick) = selectable {
            tile = tile
                .a11y_selected(selected)
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    if s.browse.current(pick) {
                        crate::playlists::pick(s, pick.index, pick.revision, tx.mods());
                    }
                });
        } else if let Some(pick) = shelved {
            tile = tile
                .a11y_selected(selected)
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    if s.browse.current(pick) {
                        super::view::pick_song(s, pick.index, tx);
                    }
                });
        }
        tile = self.lifts(s, tile);
        tile = tile
            .key(key.clone())
            .focusable(true)
            .focus_ring(2., 2., s.look.ink);
        tile = self.keys(tile, key, selectable.is_some());
        // A descendant button owns its own press. Keep the whole row lit over
        // the cover and tools, but darken just the cover on a cover press.
        let mut group = row().w_full().h(ROW);
        if t.hover_held {
            group = group.hover_passes_below();
            tile = tile.hover_passes_below();
        } else {
            group = motion::row(group.hover_group());
            if !selected {
                tile = tile.group_fill(s.look.hover);
            }
        }
        if selected {
            tile = tile.fill(t.selected());
        }

        (group, motion::row(tile))
    }
}

fn day_label(at: u64, today: i64) -> String {
    let day = (at / 86_400) as i64;
    match today - day {
        ..=0 => tr!("Today").into(),
        1 => tr!("Yesterday").into(),
        n @ 2..=6 => trn!("{n} day ago" | "{n} days ago" % n),
        _ => crate::stats::date(day),
    }
}

fn album_column(
    s: &State,
    track: &Track,
    pick: Song,
    words: &[Vec<char>],
    width: f32,
    alpha: f32,
) -> El {
    let t = &s.theme;
    let column = row().key("album-column").w(width).h(ROW).center_y();
    if let Some(at) = pick.added(s) {
        let label = day_label(at, Now::current().today());
        return column.child(
            body(t, &label)
                .max_w(width)
                .color(t.dim.alpha(alpha))
                .help_when_truncated(&label),
        );
    }
    let Some(album) = track.album.as_ref().filter(|a| !a.title.is_empty()) else {
        return column;
    };
    let shown = Line::of(&plain(&album.title), words);
    let text = list::lit(&s.look, body(t, &album.title), &shown.found)
        .max_w(width)
        .color(t.dim.alpha(alpha))
        .help_when_truncated(&album.title);
    if album.id.0.is_empty() {
        return column.child(text);
    }
    // Keep the whitespace after the title available for picking the row.
    let link = target(t, &pick.key("album"), &album.title)
        .role("link")
        .h(32.)
        .max_w(width)
        .on_press(move |s: &mut State| {
            if let Some((_, track)) = pick.item(s)
                && let Some(album) = &track.album
            {
                let id = album.id.clone();
                super::open(s, super::Detail::Album(id));
            }
        });
    column.child(parts::button::name(s, link, text, t.text.alpha(alpha)))
}

fn tool(t: &Theme, id: &str, action: &str, name: &str, glyph: Icon) -> El {
    let base = target(t, id, &format!("{action} · {name}"));
    let ink = if glyph == Icon::Unlike { t.text } else { t.dim };
    face(t, base, 18., 0.96, (t.hover, t.pressed()))
        .size(list::ACTION, list::ACTION)
        .help(t.tooltip(action))
        .child(glyph.element(20., ink).group_color(t.text))
}

impl Song {
    pub(crate) fn cover(self, s: &State, track: &Track, label: &str) -> El {
        let pick = self;
        let t = &s.theme;
        // An episode among search's videos has their shape.
        let wide = matches!(self, Self::Browse(_))
            && super::search_filter(s) == Some(super::SearchFilter::Videos);
        let (width, picture) = if wide {
            let width = list::VIDEO_WIDTH;
            (width, s.video_cover(track, width, 40.))
        } else {
            (40., s.cover(track, 40.))
        };
        let playing = self.playing(s, track);
        let now = crate::playing::state(playing);
        let glyph = match now {
            list::Now::Starting | list::Now::Playing => Icon::Pause,
            _ => Icon::Play,
        };
        let action = crate::playing::press(s, now);
        let mut button = target(
            t,
            &self.key(if matches!(self, Self::Browse(_)) {
                "track"
            } else {
                "cover"
            }),
            &format!("{action} · {label}"),
        )
        .size(width, 40.)
        .radius(4.)
        .press_group()
        .on_press(move |s: &mut State| pick.activate(s, Action::Cover))
        .on_secondary_press(crate::menus::opener::secondary(move |s| {
            pick.activate(s, Action::Menu)
        }))
        .child(picture.radius(4.));
        if !t.hover_held {
            button = button.hover_group();
        }
        let veil = row()
            .absolute(0., 0.)
            .size(width, 40.)
            .radius(4.)
            .center()
            .group_press()
            .press_fill(Color::BLACK.alpha(224. / 255.))
            .fill(Color::BLACK.alpha(166. / 255.))
            .group_opacity(0., 1.);
        let veil = motion::row(veil).child(glyph.element(20., Color::WHITE));
        let button = motion::row(prepare::Row::Song(self).press(button));
        match playing {
            Some(sign) => button
                .child(
                    sign.over(&self.key("row"), &s.look, 40., 4., true)
                        .w(width)
                        .center(),
                )
                .child(sign.tool(40., veil).w(width)),
            None => button.child(veil),
        }
    }
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use super::*;
    use rune::{Cx, Env, Runtime, tooling::HeadlessScopeGuard};

    #[test]
    fn search_marks_a_broadcast_but_not_a_song_without_a_duration() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-search", true).unwrap();
        let mut song = s.current().unwrap().clone();
        song.duration = None;
        let mut station = song.clone();
        station.id.0 = "broadcast01".into();
        station.video_type = VideoType::Live;
        s.browse.content =
            crate::browse::data::Content::single(crate::browse::data::tracks(vec![station, song]));
        let rt = crate::probe::reduced(s, (480., 720.));
        assert!(rt.find_by_role_in("browse-row-0-0", "text", "Live").is_ok());
        assert!(rt.find("browse-add-0-0").is_none());
        assert!(rt.find("browse-add-0-1").is_some());
        assert!(
            rt.find_by_role_in("browse-row-0-1", "text", "Live")
                .is_err()
        );
    }

    #[test]
    fn an_ended_video_cover_says_so_once() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-video-search", true).unwrap();
        let mut player = s.player.clone().unwrap();
        let station = player.current.as_mut().unwrap();
        station.video_type = VideoType::Live;
        station.duration = None;
        s.browse.content = crate::browse::data::Content::single(crate::browse::data::tracks(vec![
            station.clone(),
        ]));
        player.queue.live = Some(featherplay_core::live::LiveState::Ended);
        player.playing = false;
        s.event(featherplay_controller::controller::UiEvent::Player(player));
        let rt = crate::probe::reduced(s, (1100., 800.));
        let cover = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("browse-track-0-0"))
            .unwrap();
        assert!(cover.disabled);
        assert_eq!(cover.help.unwrap().matches("Station ended").count(), 1);
    }

    fn first_song(s: &State, cx: &mut Cx<State>) -> El {
        let width = cx.window_size().0;
        let track = &playlist(s).unwrap().tracks[0];
        let pick = Pick {
            generation: s.browse.generation,
            revision: s.browse.order.revision,
            group: 0,
            index: 0,
        };
        col().w(width).child(song(s, track, width, pick))
    }

    #[test]
    fn an_episode_among_the_videos_has_their_shape() {
        use super::super::{SearchFilter, perf_ready, select_filter};
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("search", true).unwrap();
        let f = s.transport.catalog.fixtures().unwrap();
        let mut music = f.search(SearchFilter::Videos).unwrap().songs;
        music[0].video_type = VideoType::Episode;
        f.answer_music_videos(Some(Ok(music)));
        select_filter(&mut s, SearchFilter::Videos);
        crate::probe::wait(&mut s, perf_ready).unwrap();
        let rt = super::super::tests::still(s, (1100., 760.));
        let cover = Song::Browse(rt.state.browse.pick(0, 0)).key("track");
        let (rect, _) = rt.presented(&cover).unwrap();
        assert_eq!(rect[2..], [list::VIDEO_WIDTH, 40.]);
    }

    #[test]
    fn an_album_at_the_shelf_edge_keeps_a_whole_keyboard_outline() {
        fn inset(el: &El, key: &str) -> bool {
            if let Some(style) = el.cold.get()
                && (el.key_ref() == Some(key) || style.focus.ring_for.as_deref() == Some(key))
                && let Some(ring) = style.focus.ring
                && ring.width > 0.
                && ring.width + ring.offset <= 0.
            {
                return true;
            }
            el.children.iter().any(|child| inset(child, key))
        }
        let _scope = HeadlessScopeGuard::enter();
        let s = crate::probe::start("still-artist", true).unwrap();
        let Rows::Cards(items) = &s.browse.content.groups[1].rows else {
            panic!("no album shelf")
        };
        let pick = Pick {
            generation: s.browse.generation,
            revision: s.browse.order.revision,
            group: 1,
            index: 0,
        };
        let cell = card(&s, &items[0], 148., pick, true);
        let key = format!("browse-card-1-0-{}", data::card_id(&items[0]));
        assert!(inset(&cell, &key), "outside the shelf clip");
    }

    #[test]
    fn zoom_keeps_the_focused_album_in_view_on_both_axes() {
        let _scope = HeadlessScopeGuard::enter();
        let s = crate::probe::start("still-artist", true).unwrap();
        let mut rt = crate::probe::reduced(s, (480., 600.));
        let key = "browse-card-1-2-demo-album-she-dreams-in-blue";
        rt.update(move |_, tx| {
            tx.scroll_into_view(key);
            tx.focus(key, true);
        });
        rt.step_headless(0.25);
        rt.update(|s, _| s.settings.zoom = 150);
        rt.step_headless(0.3);
        assert_eq!(rt.presented_focus_key(), Some(key));
        let card = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap();
        assert!(card.visible[2] >= card.rect[2] - 1. && card.visible[3] >= card.rect[3] - 1.);
    }

    #[test]
    fn the_album_name_opens_the_album_and_the_space_beside_it_picks_the_song() {
        use crate::browse::tests::{still, type_key};

        let _scope = HeadlessScopeGuard::enter();
        let s = crate::probe::start("still-playlist", true).unwrap();
        let album = playlist(&s).unwrap().tracks[0]
            .album
            .as_ref()
            .unwrap()
            .id
            .clone();
        let mut rt = still(s, (1568., 980.));
        let key = "browse-album-0-0";
        let [x, y, w, h] = rt.presented(key).unwrap().0;
        assert_eq!(h, 32.);
        let (after, mid) = (x + w + 6., y + h / 2.);
        rt.pointer_move(after, mid);
        rt.pointer_down(after, mid);
        rt.pointer_up(after, mid);
        rt.frame(0.1);
        assert!(crate::playlists::selected(&rt.state, 0));
        rt.secondary_down(after, mid);
        rt.secondary_up(after, mid);
        rt.frame(0.1);
        assert!(crate::menus::song_open(&rt.state));
        type_key(&mut rt, Key::Escape, Mods::NONE);
        rt.update(|_, tx| tx.focus(key, true));
        rt.frame(0.1);
        assert_eq!(rt.presented_focus_key(), Some(key));
        type_key(&mut rt, Key::Enter, Mods::NONE);
        assert!(
            matches!(&rt.state.browse.detail, Some(crate::browse::Detail::Album(id)) if *id == album)
        );
    }

    #[test]
    fn date_added_replaces_only_the_dated_album_links() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("playlist", true).unwrap();
        s.settings.queue_open = false;
        s.browse
            .edit_order(|p| {
                p.added = vec![None; p.tracks.len()];
                p.added[1] = Some(86_400);
                Some(())
            })
            .unwrap();
        s.browse.content.dated = true;
        let mut rt = crate::browse::tests::still(s, (1568., 980.));
        assert!(rt.find("browse-album-0-1").is_some());
        rt.click("browse-sort");
        rt.click("order-DateAdded");
        assert_eq!(rt.state.browse.order.index(0), Some(1));
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("2 January"))
        );
        assert!(rt.find("browse-album-0-1").is_none());
        assert!(rt.find("browse-album-0-0").is_some());
    }

    #[test]
    fn a_playlist_song_behind_the_bar_takes_no_command() {
        let _scope = HeadlessScopeGuard::enter();
        let s = crate::probe::start("long-playlist", true).unwrap();
        let mut rt = crate::browse::tests::still(s, (1100., 760.));
        let list = crate::scene::list(&rt.state);
        let name = "playlist-pick-20";
        let slot = format!("{}-0-20", rt.state.browse.generation);
        rt.update(|s, _| crate::playlists::pick(s, 20, s.browse.order.revision, Mods::NONE));
        rt.frame(0.);
        assert!(crate::playlists::moves(&rt.state));
        let bar = crate::browse::tests::behind_bar(&mut rt, &list, name, &slot);
        crate::browse::tests::type_key(&mut rt, Key::Function(10), Mods::SHIFT);
        assert!(!crate::menus::visible(&rt.state));
        let [_, y, _, h] = rt.presented(name).unwrap().0;
        assert!(y + h <= bar);
        crate::browse::tests::type_key(&mut rt, Key::ContextMenu, Mods::NONE);
        assert!(crate::menus::song_open(&rt.state));
    }

    #[test]
    fn picked_songs_move_at_once_and_come_into_view() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("long-playlist", true).unwrap();
        s.browse
            .edit_order(|p| {
                let entry = |i: usize| Some(featherplay_ytm::EntryId(i.to_string()));
                p.entries = (0..p.tracks.len()).map(entry).collect();
                Some(())
            })
            .unwrap();
        let mut rt = crate::browse::tests::still(s, (1280., 900.));
        let last = crate::browse::playlist(&rt.state).unwrap().tracks.len() - 1;
        rt.click("playlist-pick-2");
        rt.frame(0.);
        assert!(crate::playlists::selected(&rt.state, 2));
        // The shortcuts work even when the previous slot is far out of sight.
        for (key, to) in [
            (Key::End, last),
            (Key::Up, last - 1),
            (Key::Down, last),
            (Key::Home, 0),
            (Key::Down, 1),
            (Key::Up, 0),
        ] {
            crate::browse::tests::type_key(&mut rt, key.clone(), Mods::ALT);
            rt.frame(0.);
            rt.settle_all();
            let at = crate::browse::playlist(&rt.state).unwrap().entries[to].as_ref();
            assert_eq!(at.unwrap().0, "2", "{key:?} to {to}");
            assert!(crate::playlists::selected(&rt.state, to), "{key:?} to {to}");
            let bar = rt.presented("player-bar").unwrap().0[1];
            let row = rt.presented(&format!("playlist-pick-{to}"));
            let [_, y, _, h] = row.unwrap_or_else(|| panic!("{key:?} to {to}")).0;
            assert!(y >= 0. && y + h <= bar, "{key:?} to {to}: {y}, bar {bar}");
        }
    }

    #[test]
    fn song_row_enter_plays_and_shift_f10_opens_the_menu_without_selecting() {
        let _scope = HeadlessScopeGuard::enter();
        let s = crate::probe::start("long-playlist", true).unwrap();
        let mut rt = crate::browse::tests::still(s, (1280., 900.));
        rt.update(|_, tx| tx.focus("playlist-pick-0", true));
        rt.frame(0.);
        assert_eq!(rt.presented_focus_key(), Some("playlist-pick-0"));
        let mut actions = rt.state.transport.capture_actions();
        rt.key(Key::Enter.into());
        rt.key_up(Key::Enter.into());
        rt.frame(0.);
        assert!(!crate::menus::song_open(&rt.state));
        assert!(!crate::playlists::selected(&rt.state, 0));
        use featherplay_controller::controller::{Action, QueueAction};
        assert_eq!(
            std::iter::from_fn(|| actions.try_recv().ok())
                .filter(|a| matches!(
                    a,
                    Action::QueueFrom(QueueAction::PlayFrom { start: 0, .. }, ..)
                ))
                .count(),
            1
        );
        rt.state.transport.restore_actions();
        let menu = rune::KeyEvent {
            key: Key::Function(10),
            mods: Mods::SHIFT,
        };
        rt.key(menu.clone());
        rt.key_up(menu);
        rt.frame(0.);
        assert!(crate::menus::song_open(&rt.state));
        assert!(!crate::playlists::selected(&rt.state, 0));
    }

    fn song_gestures(page: &str) {
        use crate::browse::tests::wait_for;
        use featherplay_controller::controller::{Action, QueueAction, TogetherPhase, UiEvent};

        let _scope = HeadlessScopeGuard::enter();
        let s = crate::probe::start(page, true).unwrap();
        let mut rt = crate::browse::tests::still(s, (1280., 1280.));
        if page == "stats" {
            // The first morning of a month can have no plays yet.
            wait_for(&mut rt, "periods", |rt| rt.find("stats-all").is_some());
            rt.click("stats-all");
            // The month's rows take no presses while All time is counted.
            wait_for(&mut rt, "all time", |rt| rt.state.stats.counted());
        }
        let key = format!("{page}-play-1");
        wait_for(&mut rt, &key, |rt| rt.find(&key).is_some());
        let [left, y, width, h] = rt.presented(&key).unwrap().0;
        let edge = left + width - space::ROW_REACH;
        let menu = rt.presented(&format!("{page}-menu-1")).unwrap().0;
        assert_eq!([menu[0] + menu[2], menu[2]], [edge, list::ACTION], "{page}");
        if page == "history" {
            let like = rt.presented("history-like-1").unwrap().0;
            assert_eq!(like[0] + like[2], edge - list::TIME);
        }
        for e in rt.elements() {
            if let Some([_, height]) = e.text_size
                && e.rect[1] >= y
                && e.rect[1] < y + h
                && e.rect[0] >= left
                && e.rect[0] < left + width
            {
                assert!(
                    height <= e.rect[3] + 0.5,
                    "{page} text {height} in {:?}",
                    e.rect
                );
            }
        }
        let (x, y) = (left + 130., y + h / 2.);
        let mut actions = rt.state.transport.capture_actions();
        let mut edits = std::iter::from_fn(|| actions.try_recv().ok()).filter(|a| {
            matches!(
                a,
                Action::QueueFrom(..) | Action::RateFrom(..) | Action::Toggle
            )
        });
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.05);
        assert!(edits.next().is_none(), "a title click changed playback");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.);
        let Some(Action::QueueFrom(
            QueueAction::PlayFrom {
                tracks, start: 1, ..
            },
            ..,
        )) = edits.next()
        else {
            panic!("double-click should play from the second song");
        };
        if page == "history" {
            rt.click("history-like-1");
            assert!(matches!(edits.next(), Some(Action::RateFrom(id, ..)) if id == tracks[1].id));
        }
        let cover = format!("{page}-cover-1");
        rt.click(&cover);
        assert!(matches!(
            edits.next(),
            Some(Action::QueueFrom(
                QueueAction::PlayFrom { start: 1, .. },
                ..
            ))
        ));
        let mut player = rt.state.player.clone().unwrap();
        player.current = Some(tracks[1].clone());
        rt.update(|s, _| s.event(UiEvent::Player(player.clone())));
        rt.frame(0.);
        rt.click(&cover);
        assert!(matches!(edits.next(), Some(Action::Toggle)));
        let (x, y) = rt.find(&cover).unwrap();
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(0.);
        assert!(crate::menus::song_open(&rt.state));
        rt.key(Key::Escape.into());
        rt.key_up(Key::Escape.into());
        rt.update(|s, _| {
            s.event(UiEvent::Together(Some(crate::rooms::tests::room(
                false,
                TogetherPhase::Open,
            ))))
        });
        rt.frame(0.);
        rt.click(&format!("{page}-cover-0"));
        assert!(rt.find("room-details").is_some());
        assert!(edits.next().is_none());
        rt.state.transport.restore_actions();
    }

    #[test]
    fn songs_in_history_and_stats_take_every_gesture() {
        song_gestures("history");
        song_gestures("stats");
    }

    #[test]
    fn playlist_hover_reveals_tools_and_only_a_cover_hover_veils_the_art() {
        let _scope = HeadlessScopeGuard::enter();
        for width in [440., 536., 776.] {
            let s = crate::probe::start("long-playlist", true).unwrap();
            let mut rt = Runtime::new(s, first_song, (width, ROW), Env::new(true, 1.));
            rt.frame(0.);
            let row = "playlist-pick-0";
            let (_, y) = rt.find(row).unwrap();
            let x = 130.;
            let (cover, _) = rt.find("browse-track-0-0").unwrap();
            let reach = crate::ui::tokens::space::ROW_REACH;
            assert_eq!(cover, reach + crate::ui::tokens::width::ROW_COVER / 2.);
            let places = |rt: &Runtime<State>| {
                [
                    "song-title",
                    "browse-like-0-0",
                    "browse-menu-0-0",
                    "album-column",
                    "song-time",
                ]
                .map(|key| rt.presented(key).map(|p| p.0))
            };
            let rest = places(&rt);
            assert_eq!(rest[3].is_some(), width > 640.);
            let [left, _, w, _] = rest[2].unwrap();
            let [time, _, slot, _] = rest[4].unwrap();
            assert_eq!(time + slot, width - reach);
            assert_eq!([left + w, w], [width - reach, list::ACTION]);
            let heart = rest[1].unwrap();
            assert_eq!(heart[0] + heart[2], time);
            assert!(left >= time && left + w / 2. <= time + slot);
            assert!(rest[1].unwrap()[0] < time);
            let alpha = |rt: &Runtime<State>| {
                rt.elements()
                    .into_iter()
                    .find(|e| e.key.as_deref() == Some(row))
                    .and_then(|e| e.effective_fill)
                    .map_or(0., |c| c.a)
            };
            let menu = |rt: &Runtime<State>| {
                rt.elements()
                    .into_iter()
                    .find(|e| e.key.as_deref() == Some("song-more"))
                    .unwrap()
                    .opacity
            };
            let veil = |rt: &Runtime<State>| {
                rt.elements()
                    .into_iter()
                    .find(|e| (e.fill.a - 166. / 255.).abs() < 0.001)
                    .unwrap()
            };
            assert_eq!(menu(&rt), 0.);
            rt.pointer_move(x, y);
            rt.frame(0.);
            rt.frame(0.05);
            assert!((0.5..1.).contains(&menu(&rt)));
            rt.frame(0.06);
            assert!((alpha(&rt) - rt.state.look.hover.a).abs() < 0.005);
            assert_eq!(veil(&rt).opacity, 0.);
            assert_eq!(places(&rt), rest);
            assert_eq!(
                rt.elements()
                    .iter()
                    .find(|e| e.key.as_deref() == Some("song-time"))
                    .unwrap()
                    .opacity,
                0.
            );
            let (like_x, like_y) = rt.find("browse-like-0-0").unwrap();
            let mut writes = rt.state.transport.capture_actions();
            for _ in 0..2 {
                rt.pointer_down(like_x, like_y);
                rt.pointer_up(like_x, like_y);
            }
            rt.frame(0.);
            rt.state.transport.restore_actions();
            let mut ratings =
                std::iter::from_fn(|| writes.try_recv().ok()).filter_map(|a| match a {
                    featherplay_controller::controller::Action::RateFrom(_, status, _) => {
                        Some(status)
                    }
                    _ => None,
                });
            let first = ratings.next().expect("first row press");
            assert_ne!(first, ratings.next().expect("second row press"));
            assert_eq!(ratings.next(), None);
            assert_eq!(places(&rt), rest);
            rt.pointer_move(cover, y);
            rt.frame(0.);
            rt.frame(0.11);
            assert_eq!(menu(&rt), 1.);
            assert_eq!(veil(&rt).opacity, 1.);
            rt.pointer_down(cover, y);
            rt.frame(0.);
            rt.frame(0.11);
            assert!((veil(&rt).effective_fill.unwrap().a - 224. / 255.).abs() < 0.005);
            assert!((alpha(&rt) - rt.state.look.hover.a).abs() < 0.005);
            rt.pointer_up(x, y);
            rt.pointer_leave();
            // Like had the focus from its press until now.
            rt.frame(0.);
            rt.frame(0.5);
            rt.frame(0.11);
            assert_eq!(menu(&rt), 0.);
            assert!(!crate::playlists::selected(&rt.state, 0));
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.frame(0.);
            rt.frame(0.11);
            assert!(
                (alpha(&rt) - 0.2).abs() < 0.005,
                "press alpha {} at {width}",
                alpha(&rt)
            );
            rt.pointer_up(x, y);
            rt.frame(0.);
            assert!(crate::playlists::selected(&rt.state, 0));
            rt.pointer_leave();
            rt.update(|_, tx| tx.focus("browse-menu-0-0", true));
            rt.frame(0.);
            rt.frame(0.15);
            assert_eq!(rt.presented_focus_key(), Some("browse-menu-0-0"));
            assert_eq!(menu(&rt), 1.);
        }
    }

    #[test]
    fn select_all_is_scoped_to_the_current_filter_and_escape_clears_the_selection_once() {
        use crate::playlists::{retain_visible, selected, selection_key};
        use rune::{Key, KeyEvent, Mods};

        let mut s = crate::probe::start("long-playlist", true).unwrap();
        let all = KeyEvent {
            key: Key::Command('a'),
            mods: Mods::CMD,
        };
        let escape = Key::Escape.into();
        s.browse.order.shown = Some(vec![5, 2, 1]);
        assert!(selection_key(&mut s, &all));
        assert!(selected(&s, 5) && selected(&s, 2) && !selected(&s, 0));
        s.browse.order.shown = Some(vec![2]);
        retain_visible(&mut s);
        s.browse.order.shown = None;
        assert!(!selected(&s, 5) && selected(&s, 2));
        assert!(selection_key(&mut s, &escape));
        assert!(!selection_key(&mut s, &escape));
    }
}
