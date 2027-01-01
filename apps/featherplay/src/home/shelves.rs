use std::borrow::Cow;
use std::rc::Rc;

use featherplay_core::model::{ArtistRef, LikeStatus, Track, VideoType};
use featherplay_core::text::plain;
use featherplay_core::{tr, trn};
use featherplay_ytm::convert::podcast_playlist;
use featherplay_ytm::{HomeItem, HomeShelf};
use rune::{Align, Color, El, GrowthSpec, VirtualFill, col, el, row};

use super::{Tab, origin, rail::Rail};
use crate::State;
use crate::prepare;
use crate::ui::parts::list;
use crate::ui::parts::pop::Aimed as _;
use crate::ui::parts::{Glyph, Inks, Say, button as buttons};
use crate::ui::tokens::{Type, height, space, width};
use crate::ui::{Icon, hit, motion, parts, section, target, title};

fn subtitle<'a>(parts: impl Iterator<Item = &'a str>) -> String {
    parts.map(plain).collect::<Vec<_>>().join(", ")
}

pub(super) fn artists(artists: &[ArtistRef]) -> String {
    subtitle(artists.iter().map(|a| a.name.as_str()))
}

/// A stable local rail apart from the service's zero-based row indices.
pub(super) const LISTENING: usize = 998;

pub(crate) fn captions(item: &HomeItem) -> (String, String) {
    match item {
        HomeItem::Track(t) => (plain(&t.display_title()).into_owned(), artists(&t.artists)),
        HomeItem::Artist(a) => (plain(&a.name).into_owned(), tr!("Artist").to_owned()),
        HomeItem::Album(a) => {
            let names = a.artists.iter().map(|artist| artist.name.as_str());
            (
                plain(&a.title).into_owned(),
                subtitle(names.chain(a.year.as_deref())),
            )
        }
        HomeItem::Playlist(p) => {
            let count = p.count.map(|n| {
                if podcast_playlist(&p.id.0) {
                    trn!("{n} episode" | "{n} episodes" % n)
                } else {
                    trn!("{n} song" | "{n} songs" % n)
                }
            });
            let parts = [p.author.as_deref(), p.views.as_deref(), count.as_deref()];
            (
                crate::browse::list_name(&p.id, &p.title).into_owned(),
                subtitle(parts.into_iter().flatten()),
            )
        }
    }
}

pub(crate) fn cover_url(item: &HomeItem) -> Option<Cow<'_, str>> {
    let url = match item {
        HomeItem::Track(t) => return crate::art::track_url(t),
        HomeItem::Artist(a) => &a.thumbnail,
        HomeItem::Album(a) => &a.thumbnail,
        HomeItem::Playlist(p) => &p.thumbnail,
    };
    url.as_deref().map(Into::into)
}

/// With this corner, or the one of its size. An artist is round all the same.
pub(crate) fn artwork(s: &State, item: &HomeItem, size: f32, corner: Option<f32>) -> El {
    let url = cover_url(item);
    if let HomeItem::Artist(_) = item {
        return s.artist(url.as_deref(), size);
    }
    match corner {
        Some(corner) => s.image_in(url.as_deref(), size, corner),
        None => s.image(url.as_deref(), size),
    }
}

impl super::Home {
    pub(crate) fn prepare_generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn shelf_moving(&self, shelf: usize) -> bool {
        self.offsets()
            .borrow()
            .get(&shelf)
            .is_some_and(|pos| pos.moving())
    }

    pub(crate) fn rail_scrolling(&self) -> bool {
        self.wheel_rail
            .is_some_and(|rail| rail.generation == self.generation && self.shelf_moving(rail.index))
    }
}

impl State {
    pub(crate) fn home_song(&self, shelf: usize, index: usize) -> Option<&Track> {
        let home = &self.home;
        if self.library() != home.tab.page() || home.origin.is_none() {
            return None;
        }
        match home.shelf(shelf)?.items.get(index)? {
            HomeItem::Track(t) => Some(t),
            _ => None,
        }
    }
}

/// A local card can arrive before the first catalog response.
fn shelf_origin(
    s: &State,
    generation: u64,
    shelf: usize,
) -> Option<std::sync::Arc<featherplay_controller::catalog::Source>> {
    if shelf != LISTENING {
        return origin(s, generation);
    }
    let source = s.source();
    (s.library() == crate::Page::Home
        && s.home.generation == generation
        && crate::menus::current(s, &source))
    .then_some(source)
}

pub(super) fn open(s: &mut State, generation: u64, shelf: usize, index: usize) {
    if shelf_origin(s, generation, shelf).is_some()
        && let Some(item) = s.home.shelf(shelf).and_then(|row| row.items.get(index))
    {
        s.open_item(item.clone());
    }
}

/// A song as in every other list, but for what a press anywhere on it does.
fn song_row(
    s: &State,
    track: &Track,
    say: Say<'_>,
    menu: &str,
    opens: impl FnOnce(El) -> El,
) -> El {
    let look = &s.look;
    let name = plain(&track.display_title()).into_owned();
    let by = artists(&track.artists);
    let playing = crate::playing::song(s, track);
    let quiet = (!s.following() && s.filters.why(track).is_some())
        || crate::menus::rating(s, track) == LikeStatus::Dislike
        || track.ids().any(|id| s.refused.contains(id));
    let title = quiet.then(|| parts::say(&name, Type::RowTitle, look.ink2));
    let word = s.tr(crate::menus::track_menu_label(track));
    let more = buttons::round(
        look,
        Inks::plain(look),
        buttons::Spot::Row,
        Say::new(menu, &format!("{word} · {name}")),
        Glyph::More,
        buttons::On::Never,
    );
    let more = opens(parts::keeps(more, menu).help(s.theme.tooltip(&word)));
    let of = list::Song {
        title: &name,
        by: &by,
        playing,
        said: &crate::playing::says(s, playing),
        held: s.holds(menu),
        ..Default::default()
    };
    let slots = list::SongSlots {
        title,
        ..Default::default()
    };
    let cover = Some(s.cover(track, width::ROW_COVER));
    let tile = list::song_with(look, say, of, cover, more, slots).press_fill(s.theme.pressed());
    if s.theme.hover_held {
        tile.hover_passes_below().hover_fill(Color::TRANSPARENT)
    } else {
        tile
    }
}

/// The cover of a song in a list where a press anywhere plays it.
pub(super) fn signed(s: &State, at: &str, track: &Track) -> El {
    let sign = crate::playing::song(s, track).map(|sign| sign.over(at, &s.look, 40., 4., false));
    let cover = s.cover(track, 40.);
    el().size(40., 40.).child(cover).children(sign)
}

pub(super) fn list(s: &State, width: f32, full: f32, sheet: bool, edges: list::ShelfEdges) -> El {
    // Nothing may follow a growing list in its scroll viewport. Give the
    // continuation its own row so it travels with the last shelf.
    let count = s.home.shelf_count();
    // On the way back from the song, mount the shelf just past the viewport
    // with its neighbours. Otherwise it can cost a second layout in this frame.
    let rise = s.scene.rise();
    let fill = if s.home.tab == Tab::Feed && rise.moving() && !rise.open() {
        VirtualFill::Eager
    } else {
        VirtualFill::Budgeted
    };
    col()
        .key("home-shelves")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            count + usize::from(super::view::has_more(s)),
            296.,
            move |_: &State, i| {
                if i == count {
                    "home-end".into()
                } else {
                    format!("shelf-{i}").into()
                }
            },
            move |s: &State, i| {
                if i == count {
                    motion::still(col().pt(32.).child(super::view::more(s, width)))
                } else {
                    // The list can fade in as a whole. Its rows are made later and
                    // would take that on, so a changed shelf would fade too.
                    let block = motion::still(shelf(s, i, width, full, sheet, &edges));
                    if s.home.tab != Tab::Feed
                        || i < s.home.after_listen_again
                        || s.browse.episodes.recent.is_empty()
                        || s.wheel.reduced.get()
                    {
                        return block;
                    }
                    // The slot anchors the scroll. Only the shelf inside it
                    // changes when Continue listening is hidden or restored.
                    motion::still(col().w_full().child(motion::pane(block, false)))
                }
            },
        )
        // A shelf can replace "home-end" without changing the total row count.
        .virtual_rows_version(count)
        .virtual_fill(fill)
        // The first is how far shelves are mounted on either side, in windows,
        // the second how near the end of them may come. Covers are asked for
        // that far ahead, and every shelf more costs time in each frame.
        .virtual_overscan(0.4, 0.25)
}

const GAP: f32 = 20.;
/// Between songs side by side: their grounds reach into it from both sides.
const SONG_GAP: f32 = 2. * space::ROW_REACH + 8.;
const SONG_ROWS: usize = 4;
const ROW_HEIGHT: f32 = height::SONG;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Shape {
    Cards,
    Songs,
    Videos,
    Artists,
    Playlists,
}

impl Shape {
    fn of(items: &[HomeItem], feed: bool) -> Self {
        if items.iter().all(|i| matches!(i, HomeItem::Track(_))) {
            let videos = items
                .iter()
                .filter(|i| matches!(i, HomeItem::Track(t) if t.video_type != VideoType::Song))
                .count();
            if videos * 2 > items.len() {
                return Self::Videos;
            }
            if feed && items.len() >= 4 {
                return Self::Songs;
            }
        } else if items.iter().all(|i| matches!(i, HomeItem::Artist(_))) {
            return Self::Artists;
        } else if items.iter().all(|i| matches!(i, HomeItem::Playlist(_))) {
            return Self::Playlists;
        }
        Self::Cards
    }

    fn target(self, feed: bool) -> f32 {
        match self {
            Self::Videos => 300.,
            _ if feed => 168.,
            Self::Playlists => 160.,
            Self::Artists => 120.,
            _ => 192.,
        }
    }

    fn layout(self, width: f32, feed: bool, sheet: bool) -> Layout {
        let gap = if self == Self::Songs { SONG_GAP } else { GAP };
        let fit = |cell: f32| ((width + gap) / (cell + gap)).floor() as usize;
        let divided = |columns: usize| ((width + gap) / columns as f32 - gap).floor().max(1.);
        let (cell, per_page) = if self == Self::Songs {
            let columns = fit(320.).max(if sheet { 1 } else { 2 });
            let cell = if columns == 1 && width < 320. + GAP + 140. {
                width
            } else {
                divided(columns).min(320.)
            };
            (cell, columns)
        } else if feed {
            let cell = if self == Self::Videos {
                width * 0.8
            } else {
                (width - 2. * GAP) / 2.
            }
            .floor()
            .clamp(1., self.target(feed));
            (cell, fit(cell).max(1))
        } else {
            let target = self.target(feed);
            let columns = fit(target).max(2);
            (divided(columns).min(target), columns)
        };
        self.cells(cell, gap, per_page)
    }

    fn fitted(self, width: f32, feed: bool) -> Layout {
        if self == Self::Songs {
            let columns = if width < 480. {
                1.
            } else {
                ((width + SONG_GAP) / (320. + SONG_GAP)).round().max(2.)
            };
            return self.cells(
                (width + SONG_GAP) / columns - SONG_GAP,
                SONG_GAP,
                columns as usize,
            );
        }
        let (cell, columns) = crate::ui::size::fit_covers(width, GAP, self.target(feed));
        self.cells(cell, GAP, columns)
    }

    fn cells(self, cell: f32, gap: f32, per_page: usize) -> Layout {
        let art = if self == Self::Videos {
            (cell * 9. / 16.).round()
        } else {
            cell
        };
        let height = match self {
            Self::Songs => SONG_ROWS as f32 * ROW_HEIGHT,
            Self::Artists => art + 8. + 24.,
            _ => art + 8. + 40.,
        };
        Layout {
            shape: self,
            cell,
            gap,
            art,
            height,
            per_page,
        }
    }
}

#[derive(Clone, Copy)]
struct Layout {
    shape: Shape,
    cell: f32,
    gap: f32,
    art: f32,
    height: f32,
    per_page: usize,
}

/// A pending feed starts with the same strip as a row of albums. The
/// loading label covers the whole row, including the cut card at its end.
pub(super) fn loading(s: &State, width: f32, edges: &list::ShelfEdges) -> El {
    let feed = s.home.tab == Tab::Feed;
    let layout = if s.fit_shelves() {
        Shape::Cards.fitted(width, feed)
    } else {
        Shape::Cards.layout(width, feed, false)
    };
    let side = layout.cell;
    let count = ((width + edges.right + edges.extra) / (side + GAP)).ceil() as usize;
    let cards = row()
        .w(edges.span(width))
        .ml(-edges.left)
        .pl(edges.left)
        .gap(GAP)
        .children(
            (0..count).map(|_| list::card_place(&s.look, side, list::Frame::Square).shrink_by(0.)),
        );
    col()
        .key("loading-note")
        .w(width)
        .role("status")
        .label(s.tr("Loading"))
        .child(row().h(48.).pt(9.).child(list::bar(&s.look, 144., 14.)))
        .child(edges.window(cards, 0., count > layout.per_page))
}

fn shelf(
    s: &State,
    row: usize,
    width: f32,
    full: f32,
    sheet: bool,
    edges: &list::ShelfEdges,
) -> El {
    let i = s.home.shelf_index(row);
    let Some(shelf) = s.home.shelf(i) else {
        return col();
    };
    let feed = s.home.tab == Tab::Feed;
    let shape = if i == LISTENING {
        Shape::Cards
    } else {
        Shape::of(&shelf.items, feed)
    };
    let fit = s.fit_shelves();
    let mut layout = if fit {
        shape.fitted(width, feed)
    } else {
        shape.layout(full, feed, sheet)
    };
    // A short set of picks can use the columns already in view. Decide
    // before counting how many Up next covers, so it never shuffles the songs.
    let rows = if layout.shape == Shape::Songs {
        let columns = if fit && full != width {
            shape.fitted(full, feed).per_page
        } else {
            layout.per_page
        };
        let rows = shelf.items.len().div_ceil(columns).clamp(1, SONG_ROWS);
        layout.height = rows as f32 * ROW_HEIGHT;
        rows
    } else {
        1
    };
    // Change only how many whole columns are visible, keeping each song
    // on its row even for a short shelf.
    if !fit {
        layout.per_page = ((width + layout.gap) / (layout.cell + layout.gap))
            .floor()
            .max(1.) as usize;
        if shape == Shape::Songs && layout.per_page == 1 {
            let fitted = shape.fitted(width, feed);
            if fitted.per_page > 1 {
                layout.cell = fitted.cell;
                layout.per_page = fitted.per_page;
            }
        }
    }
    let rail = Rail {
        index: i,
        generation: s.home.generation,
        columns: shelf.items.len().div_ceil(rows),
        per_page: layout.per_page,
        step: layout.cell + layout.gap,
        pages: false,
        reach: if layout.shape == Shape::Songs {
            space::ROW_REACH
        } else {
            0.
        },
    };
    let moving = s.home.shelf_moving(i);
    let block = rail.view(
        s,
        (width, layout.height, layout.gap),
        edges,
        heading(s, i, shelf, width, layout.shape),
        |index, whole, reveal| {
            let start = index * rows;
            // One card is its own column.
            let alone = rows == 1 && i != LISTENING && layout.shape != Shape::Songs;
            let mut stack = col().key(format!("column-{index}")).w(layout.cell);
            for (row, item) in shelf.items[start..].iter().take(rows).enumerate() {
                let mut tile = card(s, item, i, start + row, layout, whole);
                if moving {
                    // A cover coming in under keyboard focus must keep it.
                    // Skip the passing cards in the tab order until they land.
                    tile = tile.focusable(true).tab_index(-1);
                } else if let Some(to) = reveal {
                    tile = tile
                        .focusable(true)
                        .on_focus_change(move |s: &mut State, on, tx| {
                            if on && tx.focus_visible() {
                                rail.show(s, to, tx);
                            } else {
                                tx.live_only();
                            }
                        });
                }
                if alone {
                    return tile;
                }
                stack = stack.child(if i == LISTENING && !s.wheel.reduced.get() {
                    // The current episode can change while this shelf stays.
                    let id = crate::browse::card_id(item);
                    motion::pane(col().key(id).w_full().child(tile), false)
                } else {
                    tile
                });
            }
            stack
        },
    );
    if row + 1 < s.home.shelf_count() {
        block.pb(32.)
    } else {
        block
    }
}

fn heading(s: &State, index: usize, shelf: &HomeShelf, width: f32, shape: Shape) -> El {
    let t = &s.theme;
    let name = if index == LISTENING {
        s.tr("Continue listening")
    } else if s.home.tab == Tab::Charts && shelf.title == "Top artists" {
        s.tr("Top artists")
    } else {
        plain(&shelf.title).into_owned()
    };
    let (gap, reserved) = if index == LISTENING {
        (4., 80.)
    } else {
        (8., 88.)
    };
    let mut line = row()
        .center_y()
        .gap(gap)
        .size((width - reserved).max(1.), 32.);
    if shelf.strapline.as_deref() == Some("SIMILAR TO") {
        line = line.child(title(t, &s.tr("Similar to"), 16.).color(t.dim).shrink());
    }
    line = line.child(
        section(t, &name)
            .min_w(0.)
            .shrink()
            .help_when_truncated(&name),
    );
    if index == LISTENING {
        let key = "listening-options";
        let label = s.tr("More");
        let more = hit(t, key, &label)
            .size(32., 32.)
            .ml(4.)
            .center()
            .radius(16.)
            .child(Icon::More.element(18., t.dim))
            .on_press(|s: &mut State| {
                let open = !s.home.listening_menu;
                super::close_menus(s);
                s.home.listening_menu = open;
            });
        line = line.child(more);
        if s.home.listening_menu {
            let name = s.tr("Hide from Home");
            let option = parts::menu::item(
                &s.look,
                Say::new("listening-hide", &name),
                Default::default(),
            )
            .on_press(|s: &mut State| {
                crate::preferences::save(
                    s,
                    featherplay_controller::controller::Change::ContinueListening(false),
                );
            });
            let menu = super::shortcuts::panel(s, "listening-menu", key, 224.).child(option);
            line = line.portal("home-popup", motion::pop(menu, s.wheel.reduced.get()));
        }
    }
    if shape == Shape::Songs && !s.following() {
        let generation = s.home.generation;
        let label = s.tr("Play all");
        let all = buttons::quiet(&s.look, Say::new(&format!("home-all-{index}"), &label))
            .h(height::TAB)
            .press_fill(t.pressed())
            .child(crate::ui::line(&label, 14., 600., t.dim))
            .on_aimed_press(
                move |_| generation,
                move |s: &mut State, _| {
                    if let Some(source) = origin(s, generation)
                        && let Some(shelf) = s.home.shelves().get(index)
                        && !s.following()
                    {
                        let tracks = shelf
                            .items
                            .iter()
                            .filter_map(|item| {
                                if let HomeItem::Track(t) = item {
                                    Some(t.clone())
                                } else {
                                    None
                                }
                            })
                            .collect();
                        let from =
                            featherplay_controller::controller::PlayingFrom::named(&shelf.title);
                        s.edit_queue(
                            featherplay_controller::controller::QueueAction::PlayFrom {
                                tracks,
                                start: 0,
                                radio: false,
                                from,
                            },
                            source,
                        );
                    }
                },
            );
        line = line.child(if t.hover_held {
            all.hover_passes_below().hover_fill(Color::TRANSPARENT)
        } else {
            all
        });
    }
    col().h(48.).child(line)
}

pub(super) fn veil(s: &State, size: (f32, f32), radius: f32) -> El {
    let veil = parts::cover::pressed(&s.look, size, radius);
    if s.theme.hover_held {
        veil
    } else {
        veil.group_fill(Color::BLACK.alpha(0.18))
    }
}

fn card(s: &State, item: &HomeItem, i: usize, j: usize, layout: Layout, whole: bool) -> El {
    let cell = layout.cell;
    let t = &s.theme;
    let (name, mut by) = captions(item);
    let mut progress = None;
    if i == LISTENING
        && let HomeItem::Track(track) = item
    {
        if let Some(show) = track.episode.as_ref().and_then(|e| e.show.as_ref()) {
            by = plain(&show.title).into_owned();
        }
        progress = crate::browse::rows::episode_left(s, track);
    }
    let spoken = match &progress {
        Some(time) if !by.is_empty() => Cow::Owned(format!("{by} · {time}")),
        Some(time) => Cow::Borrowed(time.as_str()),
        None => Cow::Borrowed(by.as_str()),
    };
    let generation = s.home.generation;
    let label = if matches!(item, HomeItem::Track(_)) {
        s.tr("Play {}").replace("{}", &name)
    } else {
        name.clone()
    };
    let mut label = if spoken.is_empty() {
        label
    } else {
        format!("{label} · {spoken}")
    };
    let playing = crate::playing::item(s, item);
    crate::playing::tell(s, &mut label, playing);
    let menu = move |s: &mut State| {
        if let Some(source) = shelf_origin(s, generation, i)
            && let Some(item) = s.home.shelf(i).and_then(|row| row.items.get(j))
        {
            crate::menus::open_card(s, item.clone(), source);
        }
    };
    // Home can be read again under the press, and another card stand here.
    let id: Rc<str> = crate::browse::card_id(item).into();
    let what = move |_: &State| id.clone();
    let key = format!("home-card-{i}-{j}");
    let more = format!("home-menu-{i}-{j}");
    let song = match item {
        HomeItem::Track(track) if layout.shape == Shape::Songs => Some(track),
        _ => None,
    };
    let tile = match song {
        Some(track) => song_row(s, track, Say::new(&key, &label), &more, {
            let (what, more) = (what.clone(), more.clone());
            move |button: El| {
                button
                    .focusable(whole)
                    .on_aimed_press(what, crate::menus::opener::button(&more, menu))
            }
        })
        .w(cell + 2. * space::ROW_REACH)
        .mx(-space::ROW_REACH),
        // The cover handles hover and press. Leave the captions on the page.
        None => motion::row(target(t, &key, &label).radius(8.).w(cell)),
    };
    let tile = crate::carry::cover(
        tile,
        item,
        move |s| {
            Some((
                shelf_origin(s, generation, i)?,
                s.home.shelf(i)?.items.get(j)?,
            ))
        },
        menu,
    );
    let mut tile = tile
        .on_secondary_press(crate::menus::opener::secondary(menu))
        .focusable(whole)
        .on_aimed_press(what.clone(), move |s: &mut State, _| {
            open(s, generation, i, j)
        });
    if i != LISTENING && matches!(item, HomeItem::Track(_)) {
        tile = prepare::Row::Home(generation, i, j).watch(tile);
        if song.is_some() {
            return prepare::song(tile, i, j);
        }
    }
    let round = matches!(item, HomeItem::Artist(_));
    let mut name_line = parts::say(&name, Type::RowTitle, t.text)
        .w_full()
        .help_when_truncated(&name);
    if let Some(sign) = playing {
        name_line = sign.title(name_line);
    }
    if round {
        name_line = name_line.align(Align::Center);
    }
    let mut second = None;
    if let Some(time) = &progress
        && let HomeItem::Track(track) = item
    {
        let role = Type::SecondLine;
        let wide = |text: &str| parts::slots::wide(text, role.style(), 0.);
        // Reserve the entire time. If even a short show name cannot fit,
        // keep it in the label and tip instead of showing a lone ellipsis.
        let compact = (wide(time) > cell)
            .then(|| crate::browse::rows::episode_progress(s, track, true))
            .flatten();
        let time = compact.as_deref().unwrap_or(time);
        let suffix = format!(" · {time}");
        let mut line = row().w_full().help(t.tooltip(&spoken));
        let text = |value: &str| parts::say(value, role, t.dim);
        if !by.is_empty() && wide(&suffix) + 32. <= cell {
            line = line
                .child(text(&by).shrink().min_w(0.))
                .child(text(&suffix).shrink_by(0.));
        } else {
            line = line.child(text(time));
        }
        second = Some(line);
    } else if layout.shape != Shape::Artists {
        let by = parts::say(&by, Type::SecondLine, t.dim)
            .w_full()
            .help_when_truncated(&by);
        second = Some(if round { by.align(Align::Center) } else { by });
    }
    let radius = if round { cell / 2. } else { 10. };
    let image = match item {
        HomeItem::Track(track) if layout.shape == Shape::Videos => {
            s.video_cover(track, cell, layout.art).radius(radius)
        }
        _ => artwork(s, item, cell, Some(radius)),
    };
    let play_key = format!("home-play-{i}-{j}");
    let can_play = !s.following() && layout.art >= 48.;
    let options = match item {
        HomeItem::Track(track) if i == LISTENING => Some((track, more)),
        _ => None,
    };
    let shade = if can_play || options.is_some() {
        let kept = can_play && playing.is_none() && s.holds(&play_key)
            || options.as_ref().is_some_and(|(_, key)| s.holds(key));
        parts::cover::veil((cell, layout.art), radius, kept)
    } else {
        veil(s, (cell, layout.art), radius)
    };
    let depth = s.look.low();
    // The veil's border is the cover's edge, so it lies above the picture.
    let cover = depth.cast(image.key("card-cover")).child(depth.rim(shade));
    let cover = if i == LISTENING
        && let HomeItem::Track(track) = item
        && let Some(at) = crate::browse::rows::episode_position(s, track)
        && let Some(end) = track.duration.filter(|d| !d.is_zero())
    {
        let bar = parts::setting::progress(&s.look, &name, at.as_secs_f32() / end.as_secs_f32())
            .key(format!("listening-progress-{j}"))
            .absolute(8., layout.art - 10.)
            .w(cell - 16.)
            .fill(if t.dark { Color::BLACK } else { Color::WHITE }.alpha(0.6));
        cover.child(bar)
    } else {
        cover
    };
    if !t.hover_held {
        tile = tile.hover_group();
    }
    tile = tile
        .press_group()
        .h(layout.height)
        // The gap under the cover is 8, and 2 between the lines.
        .child(
            col()
                .w(cell)
                .gap(2.)
                .child(cover.mb(6.))
                .child(name_line)
                .children(second),
        );
    let inset = if round { cell * 0.146 } else { 8. };
    let below = if i == LISTENING { 16. } else { inset };
    let d = if cell < 152. { 34. } else { 40. };
    let covers = playing.is_some_and(crate::playing::Seen::covers);
    let mut sign = playing.filter(|_| layout.art >= 48.).map(|sign| {
        sign.round(&play_key, d)
            .absolute(cell - d - inset, layout.art - d - below)
    });
    if !covers {
        tile = tile.children(sign.take());
    }
    if let Some((track, key)) = options {
        let word = s.tr(crate::menus::track_menu_label(track));
        let more = parts::cover::disc(target(t, &key, &format!("{word} · {name}")), 32.)
            .absolute(cell - 32. - inset, inset)
            .focusable(whole)
            .press_fill(Color::BLACK.alpha(0.88))
            .child(Icon::More.element(20., Color::WHITE))
            .help(t.tooltip(&word))
            .on_aimed_press(what.clone(), crate::menus::opener::button(&key, menu));
        tile = tile.child(parts::revealed(s, motion::row(more), &key));
    }
    if can_play {
        let play = target(t, &play_key, &s.tr("Play {}").replace("{}", &name));
        // It doesn't stay after a press, where the sign is.
        let play = match playing {
            Some(_) => parts::keeps(play, &play_key).group_opacity(0., 1.),
            None => parts::revealed(s, play, &play_key),
        };
        let mut play = parts::cover::disc(play, d)
            .absolute(cell - d - inset, layout.art - d - below)
            .focusable(whole)
            .press_fill(Color::BLACK.alpha(0.88))
            .child(Icon::Play.element(d / 2., Color::WHITE))
            .on_secondary_press(crate::menus::opener::secondary(menu))
            .on_aimed_press(what, move |s: &mut State, _| {
                if shelf_origin(s, generation, i).is_some()
                    && let Some(item) = s.home.shelf(i).and_then(|row| row.items.get(j)).cloned()
                {
                    crate::quick::play_item(s, &item);
                }
            });
        if i != LISTENING && matches!(item, HomeItem::Track(_)) {
            play = prepare::Row::Home(generation, i, j).press(play);
        }
        if !t.hover_held {
            play = play.hover_fill(Color::BLACK.alpha(0.8));
        }
        tile = tile.child(motion::press(motion::row(play), 0.96));
    }
    tile = tile.children(sign);
    if let HomeItem::Playlist(p) = item
        && let Some(url) = &p.avatar
        && layout.art >= 48.
    {
        tile = tile.child(
            row()
                .key("card-avatar")
                .absolute(8., layout.art - 40.)
                .size(32., 32.)
                .radius(16.)
                .fill(t.bg)
                .center()
                .child(s.artist(Some(url), 28.)),
        );
    }
    crate::browse::watch_card(s, tile, item)
}

#[cfg(test)]
mod tests {
    use super::{HomeItem, Shape, captions};

    /// A returning visitor's Home with 30 shelves of cards.
    #[cfg(feature = "probe")]
    fn long(height: f32) -> rune::Runtime<crate::State> {
        let mut s = crate::probe::start("still-home-returning", true).unwrap();
        crate::probe::wait(&mut s, crate::home::perf_ready).unwrap();
        crate::home::lengthen(&mut s);
        let shelves = &mut s.home.feed.shelves;
        shelves.retain(|shelf| Shape::of(&shelf.items, true) == Shape::Cards);
        *shelves = shelves.iter().cycle().take(30).cloned().collect();
        let mut rt = crate::probe::reduced(s, (1280., height));
        rt.frame(0.);
        rt.frame(0.25);
        rt
    }

    /// Home mounts well over a hundred cards, and each element costs time in every
    /// frame that scrolls.
    #[cfg(feature = "probe")]
    #[test]
    fn a_card_is_made_of_few_elements() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut rt = long(800.);
        // A cover on its way has a placeholder and a request until the next view.
        for _ in 0..1000 {
            if crate::art::perf_ready(&rt.state) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            rt.frame(0.);
        }
        assert!(crate::art::perf_ready(&rt.state), "covers");
        rt.update(|_, _| ());
        rt.frame(0.);
        let mut parts = rt.elements();
        parts.retain(|e| e.path.contains("/home-card-1-0"));
        // Itself, what stacks it, the cover and its edge, two lines, and Play with its icon.
        assert_eq!(parts.len(), 8, "{parts:?}");
        assert!(parts.iter().all(|e| !e.path.contains("/column-")));
    }

    #[cfg(feature = "probe")]
    #[test]
    fn home_keeps_few_shelves_out_of_sight_and_still_asks_ahead_for_covers() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut rt = long(1600.);
        // An answer that lands builds the page anew, and what is mounted then depends
        // on how far the wheel had come. So the covers it still asks for wait.
        crate::probe::journeys::desk::landed(&mut rt);
        let _covers = crate::art::Held::new();
        let [x, top, w, h] = rt.presented("home-feed").unwrap().0;
        let (mut most, mut least) = (0, f32::MAX);
        for _ in 0..60 {
            rt.wheel(x + w / 2., top + h / 2., -60.);
            rt.frame(0.);
            rt.frame(0.25);
            let mut rows = rt.elements();
            rows.retain(|e| {
                let key = e.key.as_deref().unwrap_or_default();
                key.starts_with("home-card-") && key.ends_with("-0")
            });
            let end = rows
                .iter()
                .map(|e| e.rect[1] + e.rect[3])
                .fold(0., f32::max);
            most = most.max(rows.len());
            least = least.min((end - top - h) / h);
        }
        assert!(rt.scroll_offset_f64("home-feed").unwrap().1 > 3000.);
        // Six fill the window. A reach of 0.65 mounts one more than this all the way down.
        assert!(most <= 10, "{most} shelves are mounted");
        assert!(least > 0.2, "the end is {least} of a window away");
    }

    #[cfg(feature = "probe")]
    #[test]
    fn small_shelves_fill_the_page_with_whole_covers() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        for page in ["still-home-returning", "still-explore"] {
            let mut s = crate::probe::start(page, true).unwrap();
            crate::probe::wait(&mut s, crate::home::perf_ready).unwrap();
            if page == "still-explore" {
                let shelf = &mut s.home.releases[0];
                shelf.items = vec![shelf.items[0].clone(); 17];
            } else {
                crate::home::lengthen(&mut s);
            }
            let mut rt = crate::probe::reduced(s, (808., 1000.));
            for width in [808., 480., 640., 852., 940., 980., 1100., 1199.] {
                rt.set_viewport((width, 1000.), 1.);
                for open in [false, true] {
                    rt.update(|s, _| {
                        if s.queue_visible() != open {
                            s.toggle_queue()
                        }
                    });
                    rt.step_headless(0.);
                    rt.step_headless(0.25);
                    let [x, _, w, _] = rt.presented("page-content").unwrap().0;
                    let pad = rt.state.class().inset();
                    let [left, _, side, _] = rt.presented("home-card-0-0").unwrap().0;
                    let [arrow, _, button, _] = rt.presented("shelf-next-0").unwrap().0;
                    let right = x + w - pad;
                    assert_eq!(left, x + pad, "{page} {width} {open}");
                    if page == "still-home-returning" && width == 808. && !open {
                        for key in ["home-feature", "home-shortcut-2"] {
                            let [x, _, w, _] = rt.presented(key).unwrap().0;
                            assert!((x + w - right).abs() < 0.1, "{key}");
                        }
                    }
                    assert!(
                        (arrow + button - 4. - right).abs() < 0.1,
                        "{page} {width} {open}: {arrow} + {button} vs {right}"
                    );
                    let count =
                        ((right - left + super::GAP) / (side + super::GAP)).round() as usize;
                    let last = format!("home-card-0-{}", count - 1);
                    let [x, _, w, _] = rt.presented(&last).unwrap().0;
                    assert!((x + w - right).abs() < 0.1, "{last} at {width}");
                }
            }
            if page == "still-home-returning" {
                // Up next is still open, now with the wide sidebar beside Home.
                rt.set_viewport((1333., 1400.), 1.);
                rt.step_headless(0.);
                rt.step_headless(0.25);
                let [x, _, w, _] = rt.presented("page-content").unwrap().0;
                let right = x + w - rt.state.class().inset();
                let [arrow, _, button, _] = rt.presented("shelf-next-1").unwrap().0;
                assert!(
                    (arrow + button - 4. - right).abs() < 0.1,
                    "{arrow} + {button} vs {right}"
                );
                let [_, first, _, _] = rt.presented("home-card-1-0").unwrap().0;
                let [left, second, width, _] = rt.presented("home-card-1-4").unwrap().0;
                assert_eq!(first, second);
                assert!((left + width - super::space::ROW_REACH - right).abs() < 0.1);
            }
        }
    }

    #[cfg(feature = "probe")]
    #[test]
    fn explore_pages_past_partial_covers_to_the_last_whole_one() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-explore", true).unwrap();
        crate::probe::wait(&mut s, crate::home::perf_ready).unwrap();
        let shelf = &mut s.home.releases[0];
        shelf.items = vec![shelf.items[0].clone(); 17];
        s.settings.queue_open = true;
        let mut rt = crate::probe::reduced(s, (1568., 960.));
        for _ in 0..30 {
            rt.frame(1. / 60.);
        }
        assert_eq!(rt.presented("shelf-next-0").unwrap().1, 1.);
        let (x, y) = rt.find("home-card-0-0").unwrap();
        rt.pointer_move(x, y);
        rt.wheel_event(rune::WheelEvent::new(-65., 0.).at(x, y).precise(true));
        for _ in 0..30 {
            rt.frame(1. / 60.);
        }
        assert_eq!(rt.find("home-card-0-1").unwrap().0, x);
        for _ in 0..17 {
            rt.frame(0.5);
            let all = rt.elements();
            let cards = all.iter().filter(|e| {
                e.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("home-card-0-"))
                    && e.visible[2] > 0.
            });
            let mut last = false;
            let mut partial = false;
            for card in cards {
                // Only the part over the page edge can be clipped.
                let end = card.visible[0] + card.visible[2];
                assert!(end <= 1568. - 400.);
                if card.visible[2] < card.rect[2] {
                    assert!(card.visible[0] == 232. || end == 1568. - 400.);
                    partial = true;
                }
                last |= card.key.as_deref() == Some("home-card-0-16")
                    && card.visible[2] == card.rect[2]
                    && end <= 1568. - 400. - 40.;
            }
            assert!(partial);
            if last {
                return;
            }
            rt.click("shelf-next-0");
        }
        panic!("last album never appeared");
    }

    #[cfg(feature = "probe")]
    #[test]
    fn song_cards_and_rows_drag_one_song_to_up_next_and_still_play_on_click() {
        use featherplay_controller::controller::{Action, QueueAction};
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("home", true).unwrap();
        crate::home::lengthen(&mut s);
        let mut song = s.home_song(1, 0).unwrap().clone();
        song.id.0 = "card-only".into();
        s.home.feed.shelves[0].items[0] = HomeItem::Track(song);
        let mut rt = crate::browse::tests::window(s, (1280., 1440.));
        // An answer that lands moves the shelves under it.
        crate::probe::journeys::desk::landed(&mut rt);
        let mut sent = rt.state.transport.capture_actions();
        let mut edits = || {
            std::iter::from_fn(|| sent.try_recv().ok())
                .filter_map(|a| match a {
                    Action::QueueFrom(edit, ..) => Some(edit),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        for shelf in [0, 1] {
            let key = &format!("home-card-{shelf}-0");
            let song = rt.state.home_song(shelf, 0).unwrap().clone();
            let (x, y) = rt.find(key).unwrap();
            let arrow = rt.find(&format!("shelf-next-{shelf}")).unwrap();
            let to = rt.find("queue").unwrap();
            rt.pointer_down(x, y);
            rt.frame(0.02);
            rt.pointer_move(x + 12., y);
            rt.frame(0.02);
            assert!(rt.active_app_drag().is_some(), "{key}");
            rt.pointer_move(arrow.0, arrow.1);
            rt.frame(0.5);
            assert_eq!(rt.find(key), Some((x, y)));
            rt.pointer_move(to.0, to.1);
            rt.frame(0.1);
            rt.pointer_up(to.0, to.1);
            rt.frame(0.1);
            assert!(
                matches!(
                    &edits()[..],
                    [QueueAction::Insert { tracks, gap: None }] if tracks.as_slice() == std::slice::from_ref(&song)
                ),
                "{key}"
            );
            rt.click(key);
            rt.frame(0.);
            assert!(
                matches!(
                    &edits()[..],
                    [QueueAction::PlayFrom { tracks, .. }] if tracks.as_slice() == std::slice::from_ref(&song)
                ),
                "{key}"
            );

            rt.secondary_down(x, y);
            rt.secondary_up(x, y);
            rt.frame(0.1);
            assert!(crate::menus::popup_open(&rt.state), "{key}");
            rt.key(rune::Key::Escape.into());
            rt.key_up(rune::Key::Escape.into());
            rt.frame(0.3);
            rt.wheel_event(rune::WheelEvent::new(-65., 0.).at(x, y).precise(true));
            rt.frame(0.2);
            rt.frame(0.4);
            assert_eq!(rt.state.home.offsets().borrow()[&shelf].page(), 1);
        }
    }

    #[cfg(feature = "probe")]
    #[test]
    fn only_a_rested_song_card_hints_and_only_the_grid_prepares() {
        use featherplay_controller::controller::Action;
        use rune::tooling::HeadlessScopeGuard;

        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("home", true).unwrap();
        let mut song = s.home_song(1, 0).unwrap().clone();
        song.id.0 = "card-only".into();
        s.home.feed.shelves[0].items[0] = HomeItem::Track(song.clone());
        let mut actions = s.transport.capture_actions();
        let mut rt = crate::browse::tests::window(s, (1440., 1440.));
        let (x, y) = rt.find("home-card-0-0").unwrap();
        let (other, _) = rt.find("home-card-0-1").unwrap();
        rt.pointer_move(x, y);
        rt.frame(0.);
        rt.frame(0.06);
        rt.pointer_move(other, y);
        rt.frame(0.);
        rt.frame(0.16);
        assert!(actions.is_empty());
        rt.pointer_move(x, y);
        rt.frame(0.);
        rt.frame(0.15);
        rt.frame(0.4);
        let mut hints = vec![];
        let mut screens = vec![];
        let mut wakes = 0;
        while let Ok(action) = actions.try_recv() {
            match action {
                Action::Prefetch { id, track } => hints.push((id, track)),
                Action::Prepare(rows) => screens.push(rows),
                Action::WakeOutput => wakes += 1,
                _ => panic!("unexpected action"),
            }
        }
        assert_eq!(hints, [(song.id.clone(), Some(song))]);
        assert_eq!((screens.len(), wakes), (1, 1));
        assert!(!screens[0].is_empty());
        for (i, (id, track)) in screens[0].iter().enumerate() {
            assert_eq!(track.as_ref(), rt.state.home_song(1, i));
            assert_eq!(id, &track.as_ref().unwrap().id);
        }
    }

    /// A shelf that is longer than the window runs on under the bar.
    #[cfg(feature = "probe")]
    #[test]
    fn a_long_shelf_does_not_show_in_the_gap_beside_the_bar() {
        let _scope = rune::tooling::HeadlessScopeGuard::enter();
        for (width, ends) in [
            (480., [true; 3]),
            (1280., [true, false, true]),
            (1568., [true, false, true]),
            (1920., [true, false, true]),
        ] {
            let mut s = crate::probe::start("home", true).unwrap();
            crate::home::lengthen(&mut s);
            let size = (width, 700.);
            let mut rt = crate::browse::tests::window(s, size);
            rt.settle_all();
            let [x, y, w, _] = crate::controls::outer(size);
            let there = ["over", "left", "right"];
            let there = there.map(|part| rt.presented(&format!("page-end-{part}")));
            assert_eq!(there.map(|end| end.is_some()), ends, "{width}");
            if let [Some((over, _)), _, Some(([left, top, wide, high], _))] = there {
                assert_eq!(over[1] + over[3], y, "{width}");
                assert!(over[0] + over[2] >= width, "{width}");
                assert!(left <= x + w && left + wide >= width, "{width}");
                assert_eq!((top, top + high), (y, 700.), "{width}");
            }
        }
    }

    /// Among playlists too, and while the picture is on its way.
    #[cfg(feature = "probe")]
    #[test]
    fn an_artist_is_round_in_any_shelf() {
        use featherplay_core::model::ArtistId;
        use featherplay_ytm::ArtistSummary;
        use rune::tooling::HeadlessScopeGuard;

        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("home", true).unwrap();
        let _held = crate::art::Held::new();
        let artist = HomeItem::Artist(ArtistSummary {
            id: ArtistId("someone".into()),
            name: "Someone".into(),
            thumbnail: Some("https://i.ytimg.com/vi/not-loaded/hqdefault.jpg".into()),
        });
        s.home.feed.shelves[0].items[1] = artist;
        let rt = crate::browse::tests::window(s, (1280., 1000.));
        for (card, round) in [("home-card-0-0", false), ("home-card-0-1", true)] {
            let all = rt.elements().into_iter();
            let mut parts: Vec<_> = all
                .filter(|e| e.path.contains(&format!("{card}/")) && e.rect[2..] == [168.; 2])
                .filter(|e| e.effective_fill.is_some() || e.radius > 0.)
                .map(|e| e.radius)
                .collect();
            parts.dedup();
            assert_eq!(parts, [if round { 84. } else { 10. }], "{card}");
        }
    }

    #[test]
    fn captions_include_years_and_playlist_details() {
        use featherplay_controller::fixtures::{FixtureSet, Fixtures};
        let feed = Fixtures::load_set(FixtureSet::Demo)
            .unwrap()
            .home()
            .unwrap();
        assert_eq!(captions(&feed.shelves[2].items[1]).1, "Josh Woodward, 2007");
        let mut mix = feed.shelves[0].items[0].clone();
        assert_eq!(captions(&mix).1, "6 songs");
        let HomeItem::Playlist(p) = &mut mix else {
            panic!()
        };
        p.author = Some("Listener".into());
        p.views = Some("10 views".into());
        p.id.0 = "SE".into();
        p.count = Some(1);
        assert_eq!(captions(&mix).1, "Listener, 10 views, 1 episode");
    }

    #[cfg(feature = "probe")]
    #[test]
    fn shelf_actions_wait_for_real_pointer_movement_after_scrolling() {
        use rune::{WheelEvent, tooling::HeadlessScopeGuard};
        let _scope = HeadlessScopeGuard::enter();
        let state = crate::probe::start("home", true).unwrap();
        let mut rt = crate::browse::tests::window(state, (980., 1440.));
        let (x, y) = rt.find("home-card-2-0").unwrap();
        let y = y - 30.;
        let actions = |rt: &rune::Runtime<crate::State>| {
            ["home-play-2-0", "shelf-next-2"].map(|key| rt.presented(key).unwrap().1)
        };
        rt.pointer_move(x, y);
        rt.frame(0.);
        rt.frame(0.2);
        assert_eq!(actions(&rt), [1., 1.]);
        let dimmed = |rt: &rune::Runtime<crate::State>| {
            rt.elements().iter().any(|e| {
                e.path.contains("/home-card-2-0/")
                    && e.rect[2] > 48.
                    && e.effective_fill
                        .is_some_and(|c| (0.30..=0.45).contains(&c.a))
                    && e.opacity > 0.99
            })
        };
        assert!(dimmed(&rt), "Play needs a dimmed cover");
        rt.wheel_event(
            WheelEvent::new(0., -60.)
                .at(x, y)
                .notch(true)
                .ticks(Some(-1.)),
        );
        rt.frame(0.);
        rt.frame(0.2);
        rt.pointer_move(x + 3., y);
        rt.frame(0.);
        rt.frame(0.2);
        assert_eq!(actions(&rt), [0., 1.]);
        assert!(!dimmed(&rt));
        rt.pointer_move(x + 4., y);
        rt.frame(0.);
        rt.frame(0.2);
        assert_eq!(actions(&rt), [1., 1.]);
        rt.pointer_move(1., 1.);
        rt.update(|_, tx| tx.focus("home-play-2-0", true));
        rt.step_headless(0.2);
        assert!(dimmed(&rt), "keyboard focus reveals the same cover");
        let play = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("home-play-2-0"))
            .unwrap();
        assert!(play.border_color.is_some_and(|rim| rim.a >= 0.35));
    }

    #[test]
    fn home_and_explore_use_their_own_tile_and_song_breakpoints() {
        let grid = |width, sheet| Shape::Songs.layout(width, true, sheet);
        assert_eq!(grid(479., true).cell, 479.);
        assert_eq!(grid(480., true).cell, 320.);
        assert_eq!(grid(500., false).cell, 236.);
        assert_eq!(grid(667., true).per_page, 1);
        assert_eq!(grid(668., true).per_page, 2);
        assert_eq!(grid(1000., false).per_page, 2);
        assert_eq!(grid(1016., false).per_page, 3);
        assert_eq!(grid(1000., false).height, 4. * super::ROW_HEIGHT);
        assert_eq!(Shape::Cards.layout(320., true, true).cell, 140.);
        assert_eq!(Shape::Cards.layout(828., true, false).per_page, 4);
        assert_eq!(Shape::Videos.layout(320., true, true).art, 144.);
        assert_eq!(Shape::Artists.layout(828., true, false).cell, 168.);
        assert_eq!(Shape::Artists.layout(828., false, false).cell, 120.);
        assert_eq!(Shape::Playlists.layout(828., false, false).cell, 160.);
        assert_eq!(Shape::Cards.layout(828., false, false).cell, 192.);
    }
}
